//! mw-task: persistent background task records.
//!
//! Two layers:
//!
//! - [`TaskStore`] — the *record* layer: enqueue, claim, progress, retry
//!   counting, crash recovery. Survives restarts; rows found in `running` when
//!   the process re-opens the DB are stale (see
//!   [`TaskStore::recover_stale_running`]).
//! - [`worker`] — the *execution* layer: handler registry, concurrency limit,
//!   progress reporting, bounded retry, cancellation and graceful shutdown.
//!   Apps (desktop/server) build a `Worker` from the same store; nothing here
//!   starts a runtime on its own.

pub mod builtin;
pub mod worker;

/// Re-exported so apps can name the read port the built-in handlers need
/// without depending on the `builtin` module's internals.
pub use builtin::{BlobSource, register_builtin};

use std::collections::HashMap;
use std::sync::Arc;

use mw_common::{DateTime, Id};
use mw_database::SqliteDatabase;
use rusqlite::params;

/// Structured business results of finished tasks (succeeded / cancelled /
/// permanently failed), keyed by task id.
///
/// Minimal extension for phase 1: results live in process memory, NOT in a
/// database — a scan's file list is a diagnostic snapshot for the UI, not a
/// scan-session record (docs/database/schema.md, 待办). Task *status* stays in
/// the `tasks` table; this only carries the business payload that goes with
/// it, and entries disappear with the process.
#[derive(Default)]
pub struct TaskResultStore {
    inner: Arc<std::sync::Mutex<HashMap<Id, String>>>,
}

impl TaskResultStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Store the JSON result for a task, replacing any previous one.
    pub fn put(&self, id: Id, result_json: &str) {
        if let Ok(mut map) = self.inner.lock() {
            map.insert(id, result_json.to_string());
        }
    }

    /// The stored result for a task, if any.
    pub fn get(&self, id: Id) -> Option<String> {
        self.inner.lock().ok().and_then(|map| map.get(&id).cloned())
    }
}

/// Task execution status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskStatus {
    Queued,
    Running,
    Succeeded,
    Failed,
    Cancelled,
}

impl TaskStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            TaskStatus::Queued => "queued",
            TaskStatus::Running => "running",
            TaskStatus::Succeeded => "succeeded",
            TaskStatus::Failed => "failed",
            TaskStatus::Cancelled => "cancelled",
        }
    }

    fn from_str(s: &str) -> Self {
        match s {
            "running" => TaskStatus::Running,
            "succeeded" => TaskStatus::Succeeded,
            "failed" => TaskStatus::Failed,
            "cancelled" => TaskStatus::Cancelled,
            _ => TaskStatus::Queued,
        }
    }
}

/// A persisted background task record.
#[derive(Debug, Clone, PartialEq)]
pub struct TaskRecord {
    pub id: Id,
    /// Machine-readable job type, e.g. "import", "thumbnail", "scan".
    pub kind: String,
    /// JSON payload for the worker (kept opaque here).
    pub payload_json: String,
    pub status: TaskStatus,
    /// Higher runs first.
    pub priority: u32,
    pub attempts: u32,
    pub max_attempts: u32,
    /// 0.0..=1.0
    pub progress: f64,
    pub last_error: Option<String>,
    pub created_at: DateTime,
    pub updated_at: DateTime,
}

/// Parse an RFC3339 timestamp back into a DateTime (task rows store text).
fn parse_dt(s: &str) -> Result<DateTime, mw_common::Error> {
    chrono::DateTime::parse_from_rfc3339(s)
        .map(|dt| DateTime::from_utc(dt.with_timezone(&chrono::Utc)))
        .map_err(|e| mw_common::Error::InvalidParam {
            message: format!("bad task timestamp '{s}': {e}"),
        })
}

/// Error converting mw-database errors.
fn db_err(e: rusqlite::Error) -> mw_common::Error {
    mw_common::Error::Database {
        source: mw_common::rusqlite_shim::DbError(e.to_string()),
    }
}

/// Persistence port for task records, backed by the shared SQLite handle.
#[derive(Clone)]
pub struct TaskStore {
    db: std::sync::Arc<SqliteDatabase>,
}

impl TaskStore {
    pub fn new(db: std::sync::Arc<SqliteDatabase>) -> Self {
        Self { db }
    }

    /// Enqueue a new task (status=queued, attempts=0).
    pub fn enqueue(
        &self,
        kind: &str,
        payload_json: &str,
        priority: u32,
        max_attempts: u32,
    ) -> Result<TaskRecord, mw_common::Error> {
        let record = TaskRecord {
            id: Id::new(),
            kind: kind.to_string(),
            payload_json: payload_json.to_string(),
            status: TaskStatus::Queued,
            priority,
            attempts: 0,
            max_attempts: max_attempts.max(1),
            progress: 0.0,
            last_error: None,
            created_at: DateTime::now(),
            updated_at: DateTime::now(),
        };
        self.db.handle()?.execute(
            "INSERT INTO tasks (id, kind, payload_json, status, priority, max_attempts, created_at, updated_at)
             VALUES (?1, ?2, ?3, 'queued', ?4, ?5, ?6, ?7)",
            params![
                record.id.to_string(),
                record.kind,
                record.payload_json,
                record.priority,
                record.max_attempts,
                record.created_at.to_rfc3339(),
                record.updated_at.to_rfc3339(),
            ],
        ).map_err(db_err)?;
        Ok(record)
    }

    /// Atomically claim the highest-priority queued task for execution.
    /// `Ok(None)` when the queue is empty.
    pub fn claim_next(&self) -> Result<Option<TaskRecord>, mw_common::Error> {
        let mut conn = self.db.handle()?;
        let tx = conn.transaction().map_err(db_err)?;
        let claimed: Option<(String, String, String, u32, u32, u32, String)> = tx
            .query_row(
                "SELECT id, kind, payload_json, priority, attempts, max_attempts, created_at
                 FROM tasks WHERE status = 'queued'
                 ORDER BY priority DESC, created_at ASC LIMIT 1",
                [],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                        row.get(5)?,
                        row.get(6)?,
                    ))
                },
            )
            .map(Some)
            .or_else(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                other => Err(other),
            })
            .map_err(db_err)?;

        let Some((id_str, kind, payload_json, priority, attempts, max_attempts, created_at)) =
            claimed
        else {
            return Ok(None);
        };

        let attempts = attempts + 1;
        tx.execute(
            "UPDATE tasks SET status = 'running', attempts = ?2, started_at = ?3, updated_at = ?3
             WHERE id = ?1",
            params![id_str, attempts, DateTime::now().to_rfc3339()],
        )
        .map_err(db_err)?;
        tx.commit().map_err(db_err)?;

        Ok(Some(TaskRecord {
            id: Id::parse(&id_str)?,
            kind,
            payload_json,
            status: TaskStatus::Running,
            priority,
            attempts,
            max_attempts,
            progress: 0.0,
            last_error: None,
            created_at: parse_dt(&created_at)?,
            updated_at: DateTime::now(),
        }))
    }

    /// Update progress (0.0..=1.0) on a running task.
    pub fn set_progress(&self, id: Id, progress: f64) -> Result<(), mw_common::Error> {
        let progress = progress.clamp(0.0, 1.0);
        self.db.handle()?.execute(
            "UPDATE tasks SET progress = ?2, updated_at = ?3 WHERE id = ?1 AND status = 'running'",
            params![id.to_string(), progress, DateTime::now().to_rfc3339()],
        )
        .map_err(db_err)?;
        Ok(())
    }

    /// Mark a task succeeded.
    pub fn mark_succeeded(&self, id: Id) -> Result<(), mw_common::Error> {
        let now = DateTime::now().to_rfc3339();
        self.db.handle()?.execute(
            "UPDATE tasks SET status = 'succeeded', progress = 1.0, finished_at = ?2, updated_at = ?2 WHERE id = ?1",
            params![id.to_string(), now],
        )
        .map_err(db_err)?;
        Ok(())
    }

    /// Mark a task failed. Re-queues it automatically when attempts remain.
    /// Returns the resulting status so the caller knows whether to retry.
    pub fn mark_failed(&self, id: Id, error: &str) -> Result<TaskStatus, mw_common::Error> {
        let now = DateTime::now().to_rfc3339();
        let conn = self.db.handle()?;
        let (attempts, max_attempts): (u32, u32) = conn
            .query_row(
                "SELECT attempts, max_attempts FROM tasks WHERE id = ?1",
                params![id.to_string()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .map_err(db_err)?;
        let status = if attempts >= max_attempts {
            TaskStatus::Failed
        } else {
            TaskStatus::Queued
        };
        conn.execute(
            "UPDATE tasks SET status = ?2, last_error = ?3, updated_at = ?4 WHERE id = ?1",
            params![id.to_string(), status.as_str(), error, now],
        )
        .map_err(db_err)?;
        Ok(status)
    }

    /// Mark a queued task cancelled without executing it.
    ///
    /// Only touches rows still `queued`: a task already running (or finished) is
    /// left alone, because a worker may be mid-flight and the handler reports its
    /// own cancellation through [`crate::worker::TaskHandle`].
    pub fn cancel_queued(&self, id: Id) -> Result<bool, mw_common::Error> {
        let changed = self
            .db
            .handle()?
            .execute(
                "UPDATE tasks SET status = 'cancelled', finished_at = ?2, updated_at = ?2
             WHERE id = ?1 AND status = 'queued'",
                params![id.to_string(), DateTime::now().to_rfc3339()],
            )
            .map_err(db_err)?;
        Ok(changed > 0)
    }

    /// Record a cancellation observed while the task was running.
    ///
    /// Cancellation is terminal and never retried: unlike [`Self::mark_failed`]
    /// this does not re-queue on remaining attempts.
    pub fn mark_cancelled(&self, id: Id, reason: &str) -> Result<(), mw_common::Error> {
        let now = DateTime::now().to_rfc3339();
        self.db.handle()?.execute(
            "UPDATE tasks SET status = 'cancelled', last_error = ?2, finished_at = ?3, updated_at = ?3
             WHERE id = ?1",
            params![id.to_string(), reason, now],
        )
        .map_err(db_err)?;
        Ok(())
    }

    /// Look up one task by id. `Ok(None)` when no such row exists.
    pub fn get(&self, id: Id) -> Result<Option<TaskRecord>, mw_common::Error> {
        let conn = self.db.handle()?;
        let mut stmt = conn
            .prepare(
                "SELECT id, kind, payload_json, status, priority, attempts, max_attempts,
                        progress, last_error, created_at, updated_at
                 FROM tasks WHERE id = ?1",
            )
            .map_err(db_err)?;
        let mut rows = stmt
            .query_map(params![id.to_string()], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, u32>(4)?,
                    row.get::<_, u32>(5)?,
                    row.get::<_, u32>(6)?,
                    row.get::<_, f64>(7)?,
                    row.get::<_, Option<String>>(8)?,
                    row.get::<_, String>(9)?,
                    row.get::<_, String>(10)?,
                ))
            })
            .map_err(db_err)?;
        let row = match rows.next() {
            Some(Ok(tuple)) => Some(tuple),
            Some(Err(e)) => return Err(db_err(e)),
            None => None,
        };
        let Some((
            id_s,
            kind,
            payload_json,
            status,
            priority,
            attempts,
            max_attempts,
            progress,
            last_error,
            created_at,
            updated_at,
        )) = row
        else {
            return Ok(None);
        };
        Ok(Some(TaskRecord {
            id: Id::parse(&id_s)?,
            kind,
            payload_json,
            status: TaskStatus::from_str(&status),
            priority,
            attempts,
            max_attempts,
            progress,
            last_error,
            created_at: parse_dt(&created_at)?,
            updated_at: parse_dt(&updated_at)?,
        }))
    }

    /// Crash recovery: rows still `running` from a previous process cannot
    /// make progress; re-queue them (attempts already counted the claim).
    /// Returns how many were re-queued.
    pub fn recover_stale_running(&self) -> Result<usize, mw_common::Error> {
        let now = DateTime::now().to_rfc3339();
        let changed = self
            .db
            .handle()?
            .execute(
                "UPDATE tasks SET status = 'queued', updated_at = ?1 WHERE status = 'running'",
                params![now],
            )
            .map_err(db_err)?;
        Ok(changed)
    }

    /// List the most recent tasks (any status), newest first.
    pub fn list_recent(&self, limit: u32) -> Result<Vec<TaskRecord>, mw_common::Error> {
        let conn = self.db.handle()?;
        let mut stmt = conn
            .prepare(
                "SELECT id, kind, payload_json, status, priority, attempts, max_attempts,
                        progress, last_error, created_at, updated_at
                 FROM tasks ORDER BY created_at DESC, id LIMIT ?1",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![limit], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, u32>(4)?,
                    row.get::<_, u32>(5)?,
                    row.get::<_, u32>(6)?,
                    row.get::<_, f64>(7)?,
                    row.get::<_, Option<String>>(8)?,
                    row.get::<_, String>(9)?,
                    row.get::<_, String>(10)?,
                ))
            })
            .map_err(db_err)?;
        let mut out = Vec::new();
        for r in rows {
            let (
                id,
                kind,
                payload_json,
                status,
                priority,
                attempts,
                max_attempts,
                progress,
                last_error,
                created_at,
                updated_at,
            ) = r.map_err(db_err)?;
            out.push(TaskRecord {
                id: Id::parse(&id)?,
                kind,
                payload_json,
                status: TaskStatus::from_str(&status),
                priority,
                attempts,
                max_attempts,
                progress,
                last_error,
                created_at: parse_dt(&created_at)?,
                updated_at: parse_dt(&updated_at)?,
            });
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> TaskStore {
        TaskStore::new(std::sync::Arc::new(
            SqliteDatabase::open_in_memory().unwrap(),
        ))
    }

    #[test]
    fn enqueue_claim_succeed_flow() {
        let s = store();
        let task = s.enqueue("import", r#"{"path":"/tmp/x"}"#, 1, 3).unwrap();
        assert_eq!(task.status, TaskStatus::Queued);

        let claimed = s.claim_next().unwrap().unwrap();
        assert_eq!(claimed.id, task.id);
        assert_eq!(claimed.status, TaskStatus::Running);
        assert_eq!(claimed.attempts, 1);

        s.set_progress(task.id, 0.5).unwrap();
        s.mark_succeeded(task.id).unwrap();

        let recent = s.list_recent(10).unwrap();
        assert_eq!(recent[0].status, TaskStatus::Succeeded);
        assert_eq!(recent[0].progress, 1.0);
    }

    #[test]
    fn failure_requeues_until_max_attempts() {
        let s = store();
        let task = s.enqueue("scan", "{}", 0, 2).unwrap();

        let _ = s.claim_next().unwrap().unwrap();
        // First failure: attempts (1) < max (2) → re-queued.
        assert_eq!(s.mark_failed(task.id, "boom").unwrap(), TaskStatus::Queued);

        let _ = s.claim_next().unwrap().unwrap();
        // Second failure: attempts (2) >= max (2) → failed for good.
        assert_eq!(
            s.mark_failed(task.id, "boom again").unwrap(),
            TaskStatus::Failed
        );

        // Queue is now empty.
        assert!(s.claim_next().unwrap().is_none());
    }

    #[test]
    fn higher_priority_claims_first() {
        let s = store();
        let low = s.enqueue("low", "{}", 0, 1).unwrap();
        let high = s.enqueue("high", "{}", 10, 1).unwrap();

        let first = s.claim_next().unwrap().unwrap();
        assert_eq!(first.id, high.id);
        let second = s.claim_next().unwrap().unwrap();
        assert_eq!(second.id, low.id);
    }

    #[test]
    fn stale_running_recovered_on_reopen() {
        let s = store();
        let task = s.enqueue("import", "{}", 0, 3).unwrap();
        let _ = s.claim_next().unwrap().unwrap();
        // Simulate a crash: claim left the row in `running`.
        let recovered = s.recover_stale_running().unwrap();
        assert_eq!(recovered, 1);

        let recent = s.list_recent(1).unwrap();
        assert_eq!(recent[0].id, task.id);
        assert_eq!(recent[0].status, TaskStatus::Queued);
    }

    #[test]
    fn empty_queue_returns_none() {
        let s = store();
        assert!(s.claim_next().unwrap().is_none());
    }
}
