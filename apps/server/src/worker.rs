//! Task worker wiring: the server process owns a long-running [`Worker`]
//! backed by the same database as [`Core`].
//!
//! Responsibilities (round 3, Task 2 — worker wiring):
//! 1. Startup recovery: rows stuck in `running` from a previous crash are
//!    re-queued once, before any handler claims work (`recover`).
//! 2. Handler registration: every kind the server can execute is registered
//!    here; a queued kind without a handler must fail, never fake success
//!    (that behaviour lives in the worker itself and is tested there).
//! 3. Concurrency: bounded by `WorkerConfig::max_concurrent` (default 2).
//! 4. Graceful shutdown: `shutdown()` stops claiming; the loop drains
//!    in-flight tasks up to the grace period, then the future resolves.

use std::path::PathBuf;
use std::sync::Arc;

use mw_core::Core;
use mw_task::TaskStore;
use mw_task::worker::{HandlerRegistry, Worker, WorkerConfig};

/// A started worker: shared handle for shutdown plus the loop task.
pub struct WorkerRuntime {
    worker: Arc<Worker>,
    loop_task: tokio::task::JoinHandle<mw_common::Result<u64>>,
}

impl WorkerRuntime {
    /// Ask the loop to stop claiming; in-flight tasks drain gracefully.
    pub fn shutdown(&self) {
        self.worker.shutdown();
    }

    /// Request a specific task's cancellation (queued → never run;
    /// running → handler observes via its TaskHandle).
    pub fn cancel(&self, id: mw_common::Id, reason: impl Into<String>) -> mw_common::Result<()> {
        self.worker.cancel(id, reason)
    }

    /// Wait for the loop to finish. Resolves after `shutdown()` (or never,
    /// for a server that runs until the process exits).
    pub async fn join(self) -> mw_common::Result<u64> {
        match self.loop_task.await {
            Ok(result) => result,
            Err(e) => Err(mw_common::Error::Database {
                source: mw_common::rusqlite_shim::DbError(format!("worker loop panicked: {e}")),
            }),
        }
    }
}

/// Adapter: expose Core's blob reads as the [`mw_task::builtin::BlobSource`]
/// port the built-in handlers consume (dependency direction: server → both,
/// because mw-task must not depend on mw-core).
struct CoreBlobSource(Arc<Core>);

impl mw_task::builtin::BlobSource for CoreBlobSource {
    fn read_blob(&self, blob_id: mw_common::Id) -> mw_common::Result<Vec<u8>> {
        self.0.read_blob(blob_id)
    }
    fn blob_hash(&self, blob_id: mw_common::Id) -> mw_common::Result<Option<String>> {
        self.0.blob_hash(blob_id)
    }
}

/// Build the registry of kinds this server can execute.
pub fn handler_registry(core: &Arc<Core>, cache_root: PathBuf) -> HandlerRegistry {
    let mut registry = HandlerRegistry::default();
    mw_task::builtin::register_builtin(
        &mut registry,
        Arc::new(CoreBlobSource(Arc::clone(core))),
        cache_root,
    );
    // Scanner phase 1: background project-root walk (read-only).
    mw_core::scanner::register_project_scan_handler(&registry, Arc::clone(core));
    // Integrity phase 1: background registered-location checks (read-only).
    mw_core::scanner::register_project_integrity_handler(&registry, Arc::clone(core));
    registry
}

/// Start the background worker: recover stale rows, then run the loop.
///
/// `db` is the same database file Core uses; TaskStore opens its own
/// connection, which SQLite handles concurrently (WAL-free journaling is
/// acceptable at this scale; writes are short).
pub fn start_worker(
    core: &Arc<Core>,
    db: Arc<mw_database::SqliteDatabase>,
    cache_root: PathBuf,
    config: WorkerConfig,
) -> mw_common::Result<WorkerRuntime> {
    let store = TaskStore::new(db);
    let registry = handler_registry(core, cache_root);
    let worker = Arc::new(Worker::new(store, registry, config));

    // Crash recovery MUST happen before the loop claims anything.
    let recovered = worker.recover()?;
    if recovered > 0 {
        tracing::info!(
            recovered,
            "re-queued tasks left running by a previous crash"
        );
    }

    let loop_worker = Arc::clone(&worker);
    let loop_task = tokio::spawn(async move { loop_worker.run().await });

    Ok(WorkerRuntime { worker, loop_task })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (Arc<Core>, PathBuf) {
        let dir = std::env::temp_dir().join(format!("mw-server-worker-{}", mw_common::Id::new()));
        std::fs::create_dir_all(&dir).unwrap();
        let core = Arc::new(Core::open(dir.join("mw.db"), dir.join("blobs")).unwrap());
        (core, dir)
    }

    #[tokio::test]
    async fn worker_processes_enqueued_verify_task() {
        let (core, dir) = setup();
        let db = Arc::new(mw_database::SqliteDatabase::open(dir.join("mw.db")).unwrap());

        // A real imported asset: its blob is content-addressed and hashed.
        let src = dir.join("w.png");
        std::fs::write(&src, b"worker-test-bytes").unwrap();
        let (asset, _) = core
            .import_file(&src, mw_core::ImportFileCommand::default())
            .unwrap();

        let rt = start_worker(
            &core,
            db,
            dir.join("cache"),
            WorkerConfig {
                poll_interval: std::time::Duration::from_millis(10),
                idle_exit_after: Some(std::time::Duration::from_secs(3)),
                ..Default::default()
            },
        )
        .unwrap();

        core.tasks()
            .enqueue(
                "file_verify",
                &format!("{{\"blob_id\":\"{}\"}}", asset.current_blob_id),
                0,
                2,
            )
            .unwrap();

        // The loop exits by itself when idle; joining proves clean shutdown.
        let completed = rt.join().await.unwrap();
        assert!(completed >= 1);

        let task = &core.tasks().list_recent(10).unwrap()[0];
        assert_eq!(task.status, mw_task::TaskStatus::Succeeded);
    }

    #[tokio::test]
    async fn registry_contains_builtin_kinds_plus_project_scan_and_integrity() {
        let (core, dir) = setup();
        let registry = handler_registry(&core, dir.join("cache"));
        let mut kinds = registry.kinds();
        kinds.sort();
        assert_eq!(
            kinds,
            vec![
                "file_verify",
                "metadata",
                "project_integrity_check",
                "project_scan",
                "thumbnail",
            ]
        );
    }
}
