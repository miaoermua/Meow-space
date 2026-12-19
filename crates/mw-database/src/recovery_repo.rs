//! Persistence port and SQLite implementation for recovery candidates
//! (migration 0009).
//!
//! `record_candidate` has upsert semantics with an explicit verdict order,
//! because the states mean different things:
//!
//! 1. a `pending` row for the same `(source_location_id, candidate_path)` →
//!    refresh its discovery evidence (snapshots, hashes, match kind,
//!    discovered_at). The state stays `pending`.
//! 2. no pending row, but a `confirmed`/`rejected` history row for the pair →
//!    keep it exactly as it is: no update, no state change. A user decision
//!    is never overwritten by a later discovery.
//! 3. only `stale` history (or nothing) → insert a NEW row. A stale row is
//!    never revived; the rediscovery gets its own record.
//!
//! Each candidate write runs in its own transaction (the discovery commits
//! candidates one by one, so a cancellation keeps everything already
//! committed).

use mw_common::{Id, Result};
use mw_domain::{CandidateMatchKind, CandidateState, RecoveryCandidate};
use rusqlite::OptionalExtension as _;

use crate::SqliteDatabase;

/// Persistence port for recovery candidates.
pub trait RecoveryCandidateRepository: Send + Sync {
    /// Record one discovery with the upsert/verdict rules above. Returns the
    /// candidate id (the new row's id, or the pending row's id when its
    /// evidence was refreshed).
    fn record_candidate(&self, candidate: &RecoveryCandidate) -> Result<Id>;

    /// Candidates of one project, optionally filtered by state.
    fn candidates_for_project(
        &self,
        project_id: Id,
        state_filter: Option<CandidateState>,
    ) -> Result<Vec<RecoveryCandidate>>;

    /// Candidates of one source location, optionally filtered by state.
    fn candidates_for_location(
        &self,
        location_id: Id,
        state_filter: Option<CandidateState>,
    ) -> Result<Vec<RecoveryCandidate>>;
}

/// SQLite implementation of [`RecoveryCandidateRepository`].
#[derive(Clone)]
pub struct SqliteRecoveryCandidateRepository {
    db: std::sync::Arc<SqliteDatabase>,
}

impl SqliteRecoveryCandidateRepository {
    pub fn new(db: std::sync::Arc<SqliteDatabase>) -> Self {
        Self { db }
    }
}

const CANDIDATE_COLUMNS: &str = "id, source_location_id, project_id, candidate_path, \
     candidate_volume_id, candidate_fs_file_id, candidate_size, candidate_mtime, \
     candidate_hash, expected_blob_id, expected_hash, expected_relative_path, \
     source_path_at_discovery, source_status_at_discovery, expected_volume_id, \
     expected_fs_file_id, match_kind, discovered_at, state";

impl RecoveryCandidateRepository for SqliteRecoveryCandidateRepository {
    fn record_candidate(&self, candidate: &RecoveryCandidate) -> Result<Id> {
        candidate.validate()?;

        let conn = self.db.handle()?;
        // One transaction per candidate: discovery commits candidates
        // individually, so a cancelled run keeps everything already written.
        let tx = conn
            .unchecked_transaction()
            .map_err(crate::sqlite::db_err)?;

        // 1. A pending row for the same (source location, candidate path):
        //    refresh its evidence, never its state.
        let pending: Option<String> = tx
            .query_row(
                "SELECT id FROM recovery_candidates \
                 WHERE source_location_id = ?1 AND candidate_path = ?2 AND state = 'pending'",
                rusqlite::params![
                    candidate.source_location_id.to_string(),
                    candidate.candidate_path
                ],
                |row| row.get(0),
            )
            .optional()
            .map_err(crate::sqlite::db_err)?;
        if let Some(pending_id) = pending {
            tx.execute(
                "UPDATE recovery_candidates SET \
                    project_id = ?2, candidate_volume_id = ?3, candidate_fs_file_id = ?4, \
                    candidate_size = ?5, candidate_mtime = ?6, candidate_hash = ?7, \
                    expected_blob_id = ?8, expected_hash = ?9, expected_relative_path = ?10, \
                    source_path_at_discovery = ?11, source_status_at_discovery = ?12, \
                    expected_volume_id = ?13, expected_fs_file_id = ?14, match_kind = ?15, \
                    discovered_at = ?16 \
                 WHERE id = ?1 AND state = 'pending'",
                rusqlite::params![
                    pending_id,
                    candidate.project_id.to_string(),
                    candidate.candidate_volume_id.as_deref(),
                    candidate.candidate_fs_file_id.as_deref(),
                    candidate.candidate_size as i64,
                    candidate
                        .candidate_mtime
                        .as_ref()
                        .map(mw_common::DateTime::to_rfc3339),
                    candidate.candidate_hash,
                    candidate.expected_blob_id.to_string(),
                    candidate.expected_hash,
                    candidate.expected_relative_path.as_deref(),
                    candidate.source_path_at_discovery,
                    candidate.source_status_at_discovery,
                    candidate.expected_volume_id.as_deref(),
                    candidate.expected_fs_file_id.as_deref(),
                    candidate.match_kind.as_str(),
                    candidate.discovered_at.to_rfc3339(),
                ],
            )
            .map_err(crate::sqlite::db_err)?;
            tx.commit().map_err(crate::sqlite::db_err)?;
            return Id::parse(&pending_id);
        }

        // 2. A confirmed/rejected row for the same pair: keep it untouched.
        let decided: Option<String> = tx
            .query_row(
                "SELECT id FROM recovery_candidates \
                 WHERE source_location_id = ?1 AND candidate_path = ?2 \
                   AND state IN ('confirmed', 'rejected') LIMIT 1",
                rusqlite::params![
                    candidate.source_location_id.to_string(),
                    candidate.candidate_path
                ],
                |row| row.get(0),
            )
            .optional()
            .map_err(crate::sqlite::db_err)?;
        if decided.is_some() {
            tx.commit().map_err(crate::sqlite::db_err)?;
            return Ok(candidate.id);
        }

        // 3. Stale history (or nothing): insert a fresh row. The stale row
        //    stays exactly as it is — never revived.
        tx.execute(
            &format!(
                "INSERT INTO recovery_candidates ({CANDIDATE_COLUMNS}) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, \
                         ?16, ?17, ?18, ?19)"
            ),
            rusqlite::params![
                candidate.id.to_string(),
                candidate.source_location_id.to_string(),
                candidate.project_id.to_string(),
                candidate.candidate_path,
                candidate.candidate_volume_id.as_deref(),
                candidate.candidate_fs_file_id.as_deref(),
                candidate.candidate_size as i64,
                candidate
                    .candidate_mtime
                    .as_ref()
                    .map(mw_common::DateTime::to_rfc3339),
                candidate.candidate_hash,
                candidate.expected_blob_id.to_string(),
                candidate.expected_hash,
                candidate.expected_relative_path.as_deref(),
                candidate.source_path_at_discovery,
                candidate.source_status_at_discovery,
                candidate.expected_volume_id.as_deref(),
                candidate.expected_fs_file_id.as_deref(),
                candidate.match_kind.as_str(),
                candidate.discovered_at.to_rfc3339(),
                candidate.state.as_str(),
            ],
        )
        .map_err(crate::sqlite::db_err)?;
        tx.commit().map_err(crate::sqlite::db_err)?;
        Ok(candidate.id)
    }

    fn candidates_for_project(
        &self,
        project_id: Id,
        state_filter: Option<CandidateState>,
    ) -> Result<Vec<RecoveryCandidate>> {
        let (sql, args): (String, Vec<String>) = match state_filter {
            Some(state) => (
                format!(
                    "SELECT {CANDIDATE_COLUMNS} FROM recovery_candidates \
                     WHERE project_id = ?1 AND state = ?2 ORDER BY discovered_at DESC, id"
                ),
                vec![project_id.to_string(), state.as_str().to_string()],
            ),
            None => (
                format!(
                    "SELECT {CANDIDATE_COLUMNS} FROM recovery_candidates \
                     WHERE project_id = ?1 ORDER BY discovered_at DESC, id"
                ),
                vec![project_id.to_string()],
            ),
        };
        query_candidates(&self.db, &sql, &args)
    }

    fn candidates_for_location(
        &self,
        location_id: Id,
        state_filter: Option<CandidateState>,
    ) -> Result<Vec<RecoveryCandidate>> {
        let (sql, args): (String, Vec<String>) = match state_filter {
            Some(state) => (
                format!(
                    "SELECT {CANDIDATE_COLUMNS} FROM recovery_candidates \
                     WHERE source_location_id = ?1 AND state = ?2 ORDER BY discovered_at DESC, id"
                ),
                vec![location_id.to_string(), state.as_str().to_string()],
            ),
            None => (
                format!(
                    "SELECT {CANDIDATE_COLUMNS} FROM recovery_candidates \
                     WHERE source_location_id = ?1 ORDER BY discovered_at DESC, id"
                ),
                vec![location_id.to_string()],
            ),
        };
        query_candidates(&self.db, &sql, &args)
    }
}

fn query_candidates(
    db: &SqliteDatabase,
    sql: &str,
    args: &[String],
) -> Result<Vec<RecoveryCandidate>> {
    let conn = db.handle()?;
    let mut stmt = conn.prepare(sql).map_err(crate::sqlite::db_err)?;
    // The row mapper works in `mw_common::Error` throughout: rusqlite column
    // errors are converted once at entry, so every `?` below is uniform.
    let rows = stmt
        .query_map(rusqlite::params_from_iter(args.iter()), |row| {
            let mapped = (|| -> Result<RecoveryCandidate> {
                Ok(RecoveryCandidate {
                    id: Id::parse(&row.get::<_, String>(0).map_err(row_err)?)?,
                    source_location_id: Id::parse(&row.get::<_, String>(1).map_err(row_err)?)?,
                    project_id: Id::parse(&row.get::<_, String>(2).map_err(row_err)?)?,
                    candidate_path: row.get::<_, String>(3).map_err(row_err)?,
                    candidate_volume_id: row.get::<_, Option<String>>(4).map_err(row_err)?,
                    candidate_fs_file_id: row.get::<_, Option<String>>(5).map_err(row_err)?,
                    candidate_size: row.get::<_, i64>(6).map_err(row_err)? as u64,
                    candidate_mtime: row
                        .get::<_, Option<String>>(7)
                        .map_err(row_err)?
                        .as_deref()
                        .map(parse_ts)
                        .transpose()?,
                    candidate_hash: row.get::<_, String>(8).map_err(row_err)?,
                    expected_blob_id: Id::parse(&row.get::<_, String>(9).map_err(row_err)?)?,
                    expected_hash: row.get::<_, String>(10).map_err(row_err)?,
                    expected_relative_path: row.get::<_, Option<String>>(11).map_err(row_err)?,
                    source_path_at_discovery: row.get::<_, String>(12).map_err(row_err)?,
                    source_status_at_discovery: row.get::<_, String>(13).map_err(row_err)?,
                    expected_volume_id: row.get::<_, Option<String>>(14).map_err(row_err)?,
                    expected_fs_file_id: row.get::<_, Option<String>>(15).map_err(row_err)?,
                    match_kind: {
                        let raw = row.get::<_, String>(16).map_err(row_err)?;
                        CandidateMatchKind::parse(&raw).ok_or(mw_common::Error::InvalidParam {
                            message: format!("unknown match_kind '{raw}'"),
                        })?
                    },
                    discovered_at: parse_ts(&row.get::<_, String>(17).map_err(row_err)?)?,
                    state: {
                        let raw = row.get::<_, String>(18).map_err(row_err)?;
                        CandidateState::parse(&raw).ok_or(mw_common::Error::InvalidParam {
                            message: format!("unknown state '{raw}'"),
                        })?
                    },
                })
            })();
            mapped.map_err(|e| {
                let source: Box<dyn std::error::Error + Send + Sync> = e.into();
                rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, source)
            })
        })
        .map_err(crate::sqlite::db_err)?;
    rows.collect::<std::result::Result<Vec<RecoveryCandidate>, rusqlite::Error>>()
        .map_err(crate::sqlite::db_err)
}

/// Convert one column-read error into the `mw_common::Error` the row mapper
/// speaks, so the closure's `?` operator stays uniform.
fn row_err(e: rusqlite::Error) -> mw_common::Error {
    crate::sqlite::db_err(e)
}

fn parse_ts(s: &str) -> Result<mw_common::DateTime> {
    chrono::DateTime::parse_from_rfc3339(s)
        .map(|dt| mw_common::DateTime::from_utc(dt.with_timezone(&chrono::Utc)))
        .map_err(|e| mw_common::Error::InvalidParam {
            message: format!("bad timestamp '{s}': {e}"),
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn db() -> Arc<SqliteDatabase> {
        Arc::new(SqliteDatabase::open_in_memory().unwrap())
    }

    fn candidate(source: Id, path: &str) -> RecoveryCandidate {
        RecoveryCandidate {
            id: Id::new(),
            source_location_id: source,
            project_id: Id::new(),
            candidate_path: path.into(),
            candidate_volume_id: None,
            candidate_fs_file_id: None,
            candidate_size: 5,
            candidate_mtime: None,
            candidate_hash: "sha256:abc".into(),
            expected_blob_id: Id::new(),
            expected_hash: "sha256:abc".into(),
            expected_relative_path: Some("a.txt".into()),
            source_path_at_discovery: format!("/root/{path}"),
            source_status_at_discovery: "missing".into(),
            expected_volume_id: None,
            expected_fs_file_id: None,
            match_kind: CandidateMatchKind::PathAndHash,
            discovered_at: mw_common::DateTime::now(),
            state: CandidateState::Pending,
        }
    }

    #[test]
    fn record_inserts_pending_and_reads_back() {
        let repo = SqliteRecoveryCandidateRepository::new(db());
        let c = candidate(Id::new(), "/root/a.txt");
        let id = repo.record_candidate(&c).unwrap();
        let back = repo
            .candidates_for_project(c.project_id, Some(CandidateState::Pending))
            .unwrap();
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].id, id);
        assert_eq!(back[0].match_kind, CandidateMatchKind::PathAndHash);
        assert_eq!(back[0].state, CandidateState::Pending);
    }

    #[test]
    fn rediscovery_refreshes_pending_evidence() {
        let repo = SqliteRecoveryCandidateRepository::new(db());
        let source = Id::new();
        let c = candidate(source, "/root/a.txt");
        let id = repo.record_candidate(&c).unwrap();

        let mut again = candidate(source, "/root/a.txt");
        again.id = Id::new(); // a fresh id must not matter
        again.candidate_hash = "sha256:def".into();
        again.expected_hash = "sha256:def".into();
        again.match_kind = CandidateMatchKind::HashOnly;
        again.discovered_at = mw_common::DateTime::from_timestamp(2_000_000_000);
        let back_id = repo.record_candidate(&again).unwrap();

        // Same row: the pending pair is unique, evidence refreshed.
        assert_eq!(back_id, id);
        let list = repo.candidates_for_location(source, None).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].candidate_hash, "sha256:def");
        assert_eq!(list[0].match_kind, CandidateMatchKind::HashOnly);
    }

    /// Read one candidate row's (hash, state, discovered_at) with the lock
    /// acquired and released inside the call. Holding `handle()` across a
    /// `repo.record_candidate()` call would deadlock: both lock the same
    /// `Arc<Mutex<Connection>>`.
    fn row_snapshot(repo: &SqliteRecoveryCandidateRepository, id: &Id) -> (String, String, String) {
        let conn = repo.db.handle().unwrap();
        conn.query_row(
            "SELECT candidate_hash, state, discovered_at FROM recovery_candidates WHERE id = ?1",
            rusqlite::params![id.to_string()],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            },
        )
        .unwrap()
    }

    /// Force a candidate's state with the lock released before returning.
    fn force_state(repo: &SqliteRecoveryCandidateRepository, id: &Id, state: &str) {
        let conn = repo.db.handle().unwrap();
        conn.execute(
            "UPDATE recovery_candidates SET state = ?1 WHERE id = ?2",
            rusqlite::params![state, id.to_string()],
        )
        .unwrap();
    }

    #[test]
    fn confirmed_andRejected_are_never_overwritten() {
        let repo = SqliteRecoveryCandidateRepository::new(db());
        let source = Id::new();
        for (path, state) in [("/root/a.txt", "confirmed"), ("/root/b.txt", "rejected")] {
            let c = candidate(source, path);
            let id = repo.record_candidate(&c).unwrap();
            force_state(&repo, &id, state);
            // Rediscovery for the decided pair must not change anything.
            let again = candidate(source, path);
            let before = row_snapshot(&repo, &id);
            repo.record_candidate(&again).unwrap();
            let after = row_snapshot(&repo, &id);
            assert_eq!(before, after, "decided row '{state}' must be untouched");
        }
    }

    #[test]
    fn stale_rows_are_never_revived_but_allow_a_new_record() {
        let repo = SqliteRecoveryCandidateRepository::new(db());
        let source = Id::new();
        let c = candidate(source, "/root/a.txt");
        let first = repo.record_candidate(&c).unwrap();
        force_state(&repo, &first, "stale");

        // Rediscovery inserts a NEW pending row; the stale row stays stale.
        let again = candidate(source, "/root/a.txt");
        let second = repo.record_candidate(&again).unwrap();
        assert_ne!(second, first);
        let all = repo.candidates_for_location(source, None).unwrap();
        assert_eq!(all.len(), 2);
        let stale = all.iter().find(|c| c.id == first).unwrap();
        assert_eq!(stale.state, CandidateState::Stale);
        let pending = all.iter().find(|c| c.id == second).unwrap();
        assert_eq!(pending.state, CandidateState::Pending);
    }

    #[test]
    fn source_location_deletion_keeps_candidates_queryable() {
        // Snapshot references (no FK): deleting the location row does not
        // touch candidate rows.
        let d = db();
        let blobs = crate::sqlite::SqliteBlobRepository::new(d.clone());
        use crate::blob_repo::BlobRepository as _;
        let loc = mw_domain::StorageLocation::reference("/root/a.txt");
        let loc_id = blobs.upsert_storage_location(&loc).unwrap();
        let repo = SqliteRecoveryCandidateRepository::new(d.clone());
        let c = candidate(loc_id, "/root/a.txt");
        repo.record_candidate(&c).unwrap();

        // Deleting the location row (blobs FK is RESTRICT, so the blob row
        // goes first): the candidate must survive untouched.
        d.execute_batch(&format!(
            "DELETE FROM blobs WHERE location_id = '{loc_id}'; \
             DELETE FROM storage_locations WHERE id = '{loc_id}'"
        ))
        .unwrap();
        let back = repo
            .candidates_for_location(loc_id, Some(CandidateState::Pending))
            .unwrap();
        assert_eq!(back.len(), 1, "candidate must survive its source location");
    }

    #[test]
    fn state_filters_narrow_results() {
        let repo = SqliteRecoveryCandidateRepository::new(db());
        let source = Id::new();
        let id = repo
            .record_candidate(&candidate(source, "/root/a.txt"))
            .unwrap();
        force_state(&repo, &id, "stale");
        assert_eq!(
            repo.candidates_for_location(source, Some(CandidateState::Pending))
                .unwrap()
                .len(),
            0
        );
        assert_eq!(
            repo.candidates_for_location(source, Some(CandidateState::Stale))
                .unwrap()
                .len(),
            1
        );
        assert_eq!(repo.candidates_for_location(source, None).unwrap().len(), 1);
    }
}
