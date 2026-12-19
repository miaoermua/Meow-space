//! Desktop background task worker: the Scanner (phase 1) and its UI DTOs.
//!
//! The desktop process runs its own worker — it does not depend on the
//! server being online. The worker lives on a dedicated OS thread with its
//! own tokio runtime, so directory I/O and queue polling never touch the
//! GPUI main thread.
//!
//! Honesty rules the UI must keep:
//! - Task **status** and the scan **result** are separate things: a task can
//!   Succeed while individual entries were inaccessible. The counters come
//!   from the scan report DTO, never from the task status.
//! - Task results are process-memory (the worker's result store). After a
//!   restart the task row still says Succeeded, but there is no result to
//!   show — the UI must render that state honestly.

use std::sync::Arc;
use std::time::Duration;

use mw_common::Id;
use mw_core::{Core, TaskStatus, desktop_handler_registry};
use mw_task::worker::{Worker, WorkerConfig};

/// How often the desktop worker polls the queue. Small enough that a scan
/// feels immediate, large enough that idle polling is negligible.
const POLL_INTERVAL: Duration = Duration::from_millis(250);

// ---------------------------------------------------------------------------
// UI DTOs — the views never name mw_core/mw_task scan types
// ---------------------------------------------------------------------------

/// Task execution state (mirrors the persisted task row).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ScanTaskState {
    Queued,
    Running,
    Succeeded,
    Failed,
    Cancelled,
}

/// The task row as the UI sees it: state, progress, and the last error.
/// `progress` is the worker's asymptotic processed-entry fraction — there is
/// no fabricated total, so it never claims a percentage of "all files".
#[derive(Clone, Debug)]
pub struct ScanTaskInfo {
    pub task_id: Id,
    pub state: ScanTaskState,
    pub progress: f64,
    pub last_error: Option<String>,
}

/// The scan summary DTO: the counters the project view renders. A Succeeded
/// task can still carry inaccessible/failed counts — the UI shows them as-is.
#[derive(Clone, Debug)]
pub struct ScanSummary {
    pub visited_directories: u64,
    pub discovered_files: u64,
    pub inaccessible_entries: u64,
    pub skipped_entries: u64,
    pub failed_entries: u64,
    /// Anything could not be read (inaccessible or failed entries).
    pub has_errors: bool,
}

impl From<mw_core::ScanReport> for ScanSummary {
    fn from(report: mw_core::ScanReport) -> Self {
        let has_errors = report.has_errors();
        Self {
            visited_directories: report.visited_directories,
            discovered_files: report.discovered_files,
            inaccessible_entries: report.inaccessible_entries,
            skipped_entries: report.skipped_entries,
            failed_entries: report.failed_entries,
            has_errors,
        }
    }
}

/// One location's integrity-check detail, as the UI sees it.
///
/// `status` is `None` when the check errored and the location's recorded
/// status was deliberately left untouched (never a fabricated verdict).
#[derive(Clone, Debug)]
pub struct IntegrityLocationInfo {
    #[allow(dead_code)]
    pub asset_id: Id,
    pub path: String,
    /// The verdict as recorded: "verified"/"changed"/"missing"/"offline"/
    /// "unverified", or `None` for a check error.
    pub status: Option<String>,
    /// Why — what changed/went missing, or why the check errored/was skipped.
    pub reason: String,
}

/// The integrity-check summary DTO: counters the project view renders. Task
/// status and business result stay separate — a Succeeded task can still
/// carry changed/missing/error counts.
#[derive(Clone, Debug)]
pub struct IntegritySummary {
    pub checked_locations: u64,
    pub verified_locations: u64,
    pub changed_locations: u64,
    pub missing_locations: u64,
    pub offline_locations: u64,
    pub error_locations: u64,
    pub skipped_locations: u64,
    /// Anything needs attention (changed/missing/offline/error).
    pub has_attention: bool,
    pub details: Vec<IntegrityLocationInfo>,
}

impl From<mw_core::IntegrityReport> for IntegritySummary {
    fn from(report: mw_core::IntegrityReport) -> Self {
        let has_attention = report.has_attention();
        Self {
            checked_locations: report.checked_locations,
            verified_locations: report.verified_locations,
            changed_locations: report.changed_locations,
            missing_locations: report.missing_locations,
            offline_locations: report.offline_locations,
            error_locations: report.error_locations,
            skipped_locations: report.skipped_locations,
            has_attention,
            details: report
                .details
                .into_iter()
                .map(|d| IntegrityLocationInfo {
                    asset_id: d.asset_id,
                    path: d.path,
                    status: d.status,
                    reason: d.reason,
                })
                .collect(),
        }
    }
}

// ---------------------------------------------------------------------------
// Desktop worker
// ---------------------------------------------------------------------------

/// Start the desktop background worker on a dedicated thread.
///
/// Registers the desktop handler registry (built-ins + `project_scan`) on a
/// fresh tokio runtime and runs the worker loop (config keeps
/// `idle_exit_after: None` — desktop is resident). Crash recovery happens
/// before the loop claims anything. The returned handle lets the UI read
/// task rows and structured scan results without the main thread ever
/// touching the worker's runtime.
pub fn spawn_desktop_worker(core: &Arc<Core>) -> DesktopWorker {
    // One worker instance, shared: the thread runs the loop, the UI handle
    // reads results/cancellations through the same `Arc`.
    let worker = Arc::new(build_worker(Arc::clone(core)));
    let loop_worker = Arc::clone(&worker);

    std::thread::Builder::new()
        .name("meow-task-worker".to_string())
        .spawn(move || {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .enable_time()
                .worker_threads(2)
                .build()
                .expect("task worker runtime failed to start");
            runtime.block_on(async move {
                if let Err(e) = loop_worker.run().await {
                    // The loop exiting is not fatal for the app: task rows
                    // still live in the persistent store.
                    eprintln!("task worker loop exited: {e}");
                }
            });
        })
        .expect("task worker thread failed to spawn");

    DesktopWorker {
        worker,
        store: core.tasks().clone(),
    }
}

/// Build the worker exactly like the desktop composition root wires it:
/// the desktop registry (built-in blob tasks + project_scan) and a resident
/// config (`idle_exit_after: None`).
fn build_worker(core: Arc<Core>) -> Worker {
    let cache_root = core.storage().root().join("cache");
    let registry = desktop_handler_registry(Arc::clone(&core), cache_root);
    Worker::new(
        core.tasks().clone(),
        registry,
        WorkerConfig {
            poll_interval: POLL_INTERVAL,
            idle_exit_after: None,
            ..Default::default()
        },
    )
}

/// UI handle to the background worker. Cheap to clone; every read goes to
/// the persistent task store (DB) or the worker's in-memory result store.
#[derive(Clone)]
pub struct DesktopWorker {
    /// Shared with the worker thread (the loop runs on the same instance).
    worker: Arc<Worker>,
    /// The persistent task store — the same rows the worker reads/writes.
    /// Task status is persisted; only the structured results are in-memory.
    store: mw_task::TaskStore,
}

impl DesktopWorker {
    /// Crash recovery at startup: re-queue rows left `running` by a previous
    /// process. Must run before the worker loop claims anything.
    pub fn recover(&self) -> usize {
        self.worker.recover().unwrap_or(0)
    }

    /// The current task row for `task_id`, as a UI DTO.
    pub fn task_info(&self, task_id: Id) -> mw_common::Result<ScanTaskInfo> {
        let record = self
            .store
            .get(task_id)?
            .ok_or_else(|| mw_common::Error::not_found(format!("task {task_id}")))?;
        Ok(ScanTaskInfo {
            task_id: record.id,
            state: match record.status {
                TaskStatus::Queued => ScanTaskState::Queued,
                TaskStatus::Running => ScanTaskState::Running,
                TaskStatus::Succeeded => ScanTaskState::Succeeded,
                TaskStatus::Failed => ScanTaskState::Failed,
                TaskStatus::Cancelled => ScanTaskState::Cancelled,
            },
            progress: record.progress,
            last_error: record.last_error,
        })
    }

    /// The structured scan summary for `task_id` — or `None` while there is
    /// no result in *this* process (still queued/running, cancelled/failed,
    /// or produced before a restart).
    pub fn scan_summary(&self, task_id: Id) -> Option<ScanSummary> {
        mw_core::scanner::scan_result_of(&self.worker, task_id).map(ScanSummary::from)
    }

    /// The structured integrity summary for `task_id` — or `None` while
    /// there is no result in *this* process (same process-memory caveat).
    pub fn integrity_summary(&self, task_id: Id) -> Option<IntegritySummary> {
        mw_core::scanner::integrity_result_of(&self.worker, task_id).map(IntegritySummary::from)
    }

    /// Ask a task to stop. Only rows still `queued` are cancelled through
    /// the store — a definite, safe cancel the worker never executes. A
    /// running task gets a cancellation flag its handler observes; a
    /// finished task is honestly a no-op (`false`).
    pub fn cancel(&self, task_id: Id, reason: &str) -> mw_common::Result<bool> {
        let record = self
            .store
            .get(task_id)?
            .ok_or_else(|| mw_common::Error::not_found(format!("task {task_id}")))?;
        match record.status {
            TaskStatus::Queued => self.store.cancel_queued(task_id),
            TaskStatus::Running => {
                self.worker.cancel(task_id, reason)?;
                Ok(true)
            }
            TaskStatus::Succeeded | TaskStatus::Failed | TaskStatus::Cancelled => Ok(false),
        }
    }

    /// Build a worker on the current runtime (no dedicated thread, no run
    /// loop) — test seam for integration tests that drive it explicitly.
    #[cfg(test)]
    pub fn for_test(core: &Arc<Core>) -> Self {
        Self {
            worker: Arc::new(build_worker(Arc::clone(core))),
            store: core.tasks().clone(),
        }
    }

    /// Run the worker loop on the caller's runtime until it goes idle or
    /// errors — the test seam that drives the same loop the desktop thread
    /// runs.
    #[cfg(test)]
    pub async fn drive_for_test(&self) -> mw_common::Result<u64> {
        self.worker.run().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(std::path::PathBuf);
    impl TempDir {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("meow-scanner-{tag}-{}", Id::new()));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        fn path(&self) -> &std::path::Path {
            &self.0
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).ok();
        }
    }

    /// End-to-end: project + temp root + enqueue + drive the desktop worker
    /// wiring → the ScanSummary is retrievable through DesktopWorker.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn desktop_worker_runs_scan_and_exposes_summary() {
        let tmp = TempDir::new("e2e");
        let core =
            Arc::new(Core::open(tmp.path().join("scan.db"), tmp.path().join("blobs")).unwrap());
        let worker = DesktopWorker::for_test(&core);

        // Project linked to a temp folder with some files.
        let root = tmp.path().join("proj");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(root.join("a.txt"), b"a").unwrap();
        std::fs::write(root.join("sub/b.txt"), b"b").unwrap();
        let project = core
            .create_project(mw_core::CreateProjectCommand {
                name: "scan-e2e".to_string(),
                description: None,
                root_path: Some(root.to_string_lossy().to_string()),
            })
            .unwrap();

        let task = core.enqueue_project_scan(project.id).unwrap();
        assert_eq!(task.status, TaskStatus::Queued);

        // Drive the same loop the desktop thread runs.
        let w = Arc::clone(&worker.worker);
        tokio::spawn(async move {
            w.run().await.unwrap();
        });

        // Wait for the task to finish.
        let record = loop {
            let rec = core.tasks().get(task.id).unwrap().unwrap();
            if rec.status == TaskStatus::Succeeded || rec.status == TaskStatus::Failed {
                break rec;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        };
        assert_eq!(
            record.status,
            mw_task::TaskStatus::Succeeded,
            "scan failed: {:?}",
            record.last_error
        );

        // The result is retrievable through the UI handle; counters honest.
        let info = worker.task_info(task.id).unwrap();
        assert_eq!(info.state, ScanTaskState::Succeeded);
        let summary = worker.scan_summary(task.id).expect("scan summary present");
        assert_eq!(summary.discovered_files, 2);
        assert_eq!(summary.skipped_entries, 0);
        assert_eq!(summary.inaccessible_entries, 0);
        assert!(!summary.has_errors);
        assert_eq!(summary.visited_directories, 2); // root + sub

        // Cancel of a finished task is an honest no-op.
        assert!(!worker.cancel(task.id, "too late").unwrap());
    }

    /// Enqueue without a linked root: clear error, nothing queued.
    #[test]
    fn enqueue_without_root_does_not_queue() {
        let tmp = TempDir::new("noroot");
        let core = Core::open(tmp.path().join("scan.db"), tmp.path().join("blobs")).unwrap();
        let project = core
            .create_project(mw_core::CreateProjectCommand {
                name: "no-root".to_string(),
                description: None,
                root_path: None,
            })
            .unwrap();
        let err = core.enqueue_project_scan(project.id).unwrap_err();
        assert!(err.to_string().contains("no linked root folder"));
        assert!(core.tasks().list_recent(10).unwrap().is_empty());
    }

    /// Root that no longer exists: definite error, nothing queued.
    #[test]
    fn enqueue_with_vanished_root_does_not_queue() {
        let tmp = TempDir::new("vanished");
        let core = Core::open(tmp.path().join("scan.db"), tmp.path().join("blobs")).unwrap();
        let gone = tmp.path().join("gone");
        // The directory must exist at creation time (create_project checks
        // the root); it is removed afterwards to simulate a vanished root.
        std::fs::create_dir_all(&gone).unwrap();
        let project = core
            .create_project(mw_core::CreateProjectCommand {
                name: "vanished-root".to_string(),
                description: None,
                root_path: Some(gone.to_string_lossy().to_string()),
            })
            .unwrap();
        std::fs::remove_dir_all(&gone).unwrap();
        let err = core.enqueue_project_scan(project.id).unwrap_err();
        assert!(err.to_string().contains(gone.to_string_lossy().as_ref()));
        assert!(core.tasks().list_recent(10).unwrap().is_empty());
    }
}
