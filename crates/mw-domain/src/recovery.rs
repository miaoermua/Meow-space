//! Recovery candidates: evidence that a missing reference file's content was
//! found again inside a project root (migration 0009).
//!
//! A candidate is **not** a repair. It records one discovery — "this file on
//! disk hashes to the hash that location expected" — and stays `pending`
//! until a user reviews it. Discovery never touches StorageLocations, Blobs,
//! AssetVersions or the original files.
//!
//! Two conventions the fields encode:
//!
//! - **Snapshot source reference (option B).** `source_location_id` and
//!   `project_id` are plain snapshots with no FK and no cascade: deleting the
//!   source location or the project does not silently destroy discovered
//!   evidence. The candidate survives and stays queryable.
//! - **Identity pairing.** `volume_id` + `fs_file_id` are stored together or
//!   not at all (a bare fs_file_id is per-volume, hence ambiguous). The rule
//!   is enforced at write time by the repository, not by a table constraint.

use mw_common::{DateTime, Id};

/// How strongly the discovery evidence says "this is the lost file".
///
/// Graded, strongest first. Every grade is still EVIDENCE only — all
/// candidates await the user's confirmation. An identity mismatch never
/// excludes a candidate; it only downgrades the grade.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CandidateMatchKind {
    /// Found at the recorded relative path under the project root AND hash
    /// equal: the file is back where it was.
    PathAndHash,
    /// Hash equal and the (volume_id, fs_file_id) identity pair matches the
    /// recorded identity: the same file object, moved elsewhere in the root.
    IdentityAndHash,
    /// Hash equal only — no path or identity evidence.
    HashOnly,
}

impl CandidateMatchKind {
    /// The database spelling (schema CHECK constraint).
    pub const fn as_str(&self) -> &'static str {
        match self {
            CandidateMatchKind::PathAndHash => "path_and_hash",
            CandidateMatchKind::IdentityAndHash => "identity_and_hash",
            CandidateMatchKind::HashOnly => "hash_only",
        }
    }

    /// Parse from the database spelling. `None` for unknown values.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "path_and_hash" => Some(CandidateMatchKind::PathAndHash),
            "identity_and_hash" => Some(CandidateMatchKind::IdentityAndHash),
            "hash_only" => Some(CandidateMatchKind::HashOnly),
            _ => None,
        }
    }

    /// Evidence strength ranking: path_and_hash > identity_and_hash >
    /// hash_only. Ordering helper for review lists, not a decision rule.
    pub fn rank(&self) -> u8 {
        match self {
            CandidateMatchKind::PathAndHash => 2,
            CandidateMatchKind::IdentityAndHash => 1,
            CandidateMatchKind::HashOnly => 0,
        }
    }
}

/// The lifecycle state of a candidate row (migration 0009 CHECK).
///
/// `pending` is the only state discovery writes. `confirmed` / `rejected`
/// are user decisions made by the later review phase; `stale` means the
/// evidence no longer holds — stale rows are history and are never revived
/// by a later discovery.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CandidateState {
    /// Discovered, awaiting user review.
    Pending,
    /// The user accepted it.
    Confirmed,
    /// The user declined it.
    Rejected,
    /// The evidence no longer holds (source resolved, candidate gone).
    Stale,
}

impl CandidateState {
    /// The database spelling (schema CHECK constraint).
    pub const fn as_str(&self) -> &'static str {
        match self {
            CandidateState::Pending => "pending",
            CandidateState::Confirmed => "confirmed",
            CandidateState::Rejected => "rejected",
            CandidateState::Stale => "stale",
        }
    }

    /// Parse from the database spelling. `None` for unknown values.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "pending" => Some(CandidateState::Pending),
            "confirmed" => Some(CandidateState::Confirmed),
            "rejected" => Some(CandidateState::Rejected),
            "stale" => Some(CandidateState::Stale),
            _ => None,
        }
    }
}

/// One discovered recovery candidate: the full snapshot of what was found
/// (the candidate file) and what was expected (the missing location's blob).
///
/// Every field is a snapshot taken at discovery time; nothing here is a live
/// reference into storage_locations, blobs or projects.
#[derive(Debug, Clone, PartialEq)]
pub struct RecoveryCandidate {
    pub id: Id,
    /// Snapshot of the missing source location id — no FK, no cascade.
    pub source_location_id: Id,
    /// Snapshot of the project id — no FK, no cascade.
    pub project_id: Id,
    /// Normalized absolute path of the candidate file (forward slashes are
    /// not forced on Unix; normalization is lexical and platform-consistent).
    pub candidate_path: String,
    /// Identity pair of the candidate file, stored together or not at all.
    pub candidate_volume_id: Option<String>,
    pub candidate_fs_file_id: Option<String>,
    pub candidate_size: u64,
    /// RFC 3339 mtime of the candidate file; `None` when unreported.
    pub candidate_mtime: Option<DateTime>,
    /// `sha256:<hex>` — the hash actually observed. NOT NULL.
    pub candidate_hash: String,
    /// Snapshot of the blob id the missing location pointed at.
    pub expected_blob_id: Id,
    /// The recorded content hash that was matched. NOT NULL.
    pub expected_hash: String,
    /// The recorded relative path under the project root, if any.
    pub expected_relative_path: Option<String>,
    /// The location's path at discovery time, kept verbatim for display.
    pub source_path_at_discovery: String,
    /// Always 'missing' (CHECK-enforced): discovery only processes missing
    /// locations.
    pub source_status_at_discovery: String,
    /// Identity pair of the expected location, stored together or not at all.
    pub expected_volume_id: Option<String>,
    pub expected_fs_file_id: Option<String>,
    /// Evidence grade (path_and_hash > identity_and_hash > hash_only).
    pub match_kind: CandidateMatchKind,
    /// When this discovery happened (RFC 3339).
    pub discovered_at: DateTime,
    /// Lifecycle state; discovery only ever writes `pending`.
    pub state: CandidateState,
}

impl RecoveryCandidate {
    /// Domain rule (migration 0009 conventions):
    /// - the identity pair on each side is all-or-nothing;
    /// - the hashes are the structural evidence and must be present;
    /// - a candidate discovered against a non-missing source is a bug.
    pub fn validate(&self) -> mw_common::Result<()> {
        if self.candidate_fs_file_id.is_some() && self.candidate_volume_id.is_none() {
            return Err(mw_common::Error::InvalidParam {
                message: "candidate fs_file_id requires candidate volume_id".into(),
            });
        }
        if self.expected_fs_file_id.is_some() && self.expected_volume_id.is_none() {
            return Err(mw_common::Error::InvalidParam {
                message: "expected fs_file_id requires expected volume_id".into(),
            });
        }
        if self.candidate_hash.trim().is_empty() {
            return Err(mw_common::Error::InvalidParam {
                message: "candidate needs a content hash".into(),
            });
        }
        if self.expected_hash.trim().is_empty() {
            return Err(mw_common::Error::InvalidParam {
                message: "expected side needs a content hash".into(),
            });
        }
        if self.source_status_at_discovery != "missing" {
            return Err(mw_common::Error::InvalidParam {
                message: format!(
                    "recovery candidates are only discovered against 'missing' locations, got '{}'",
                    self.source_status_at_discovery
                ),
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate() -> RecoveryCandidate {
        RecoveryCandidate {
            id: Id::new(),
            source_location_id: Id::new(),
            project_id: Id::new(),
            candidate_path: "/tmp/root/a.txt".into(),
            candidate_volume_id: None,
            candidate_fs_file_id: None,
            candidate_size: 5,
            candidate_mtime: None,
            candidate_hash: "sha256:abc".into(),
            expected_blob_id: Id::new(),
            expected_hash: "sha256:abc".into(),
            expected_relative_path: Some("a.txt".into()),
            source_path_at_discovery: "/tmp/root/a.txt".into(),
            source_status_at_discovery: "missing".into(),
            expected_volume_id: None,
            expected_fs_file_id: None,
            match_kind: CandidateMatchKind::PathAndHash,
            discovered_at: DateTime::now(),
            state: CandidateState::Pending,
        }
    }

    #[test]
    fn enums_roundtrip_through_db_spelling() {
        for kind in [
            CandidateMatchKind::PathAndHash,
            CandidateMatchKind::IdentityAndHash,
            CandidateMatchKind::HashOnly,
        ] {
            assert_eq!(CandidateMatchKind::parse(kind.as_str()), Some(kind));
        }
        for state in [
            CandidateState::Pending,
            CandidateState::Confirmed,
            CandidateState::Rejected,
            CandidateState::Stale,
        ] {
            assert_eq!(CandidateState::parse(state.as_str()), Some(state));
        }
        assert!(CandidateMatchKind::parse("bogus").is_none());
        assert!(CandidateState::parse("lost").is_none());
    }

    #[test]
    fn match_kind_ranking_orders_evidence_strength() {
        assert!(
            CandidateMatchKind::PathAndHash.rank() > CandidateMatchKind::IdentityAndHash.rank()
        );
        assert!(CandidateMatchKind::IdentityAndHash.rank() > CandidateMatchKind::HashOnly.rank());
    }

    #[test]
    fn identity_pair_is_all_or_nothing() {
        let mut c = candidate();
        c.candidate_fs_file_id = Some("inode-1".into());
        assert!(
            c.validate().is_err(),
            "bare candidate fs_file_id is ambiguous"
        );

        let mut ok = candidate();
        ok.candidate_volume_id = Some("dev-1".into());
        ok.candidate_fs_file_id = Some("inode-1".into());
        ok.validate().unwrap();
    }

    #[test]
    fn source_status_must_be_missing() {
        let mut c = candidate();
        c.source_status_at_discovery = "offline".into();
        assert!(c.validate().is_err());
    }

    #[test]
    fn empty_hashes_are_rejected() {
        let mut c = candidate();
        c.candidate_hash = "  ".into();
        assert!(c.validate().is_err());
        let mut c = candidate();
        c.expected_hash = String::new();
        assert!(c.validate().is_err());
    }
}
