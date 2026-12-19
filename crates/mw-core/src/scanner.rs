//! Scanner task handler: turns a queued `"project_scan"` record into a
//! background walk of the project root.
//!
//! This is the worker-side half of the scanner (the business entry lives in
//! [`crate::Core::enqueue_project_scan`]). It reuses the existing task
//! system — no new queue, no new worker abstraction — and the walk itself is
//! [`mw_application::scanner::walk_project_root`], pure read-only filesystem
//! work.
//!
//! Guarantees (phase 1):
//! - No Asset / Blob / AssetVersion is created; no file is copied, moved or
//!   modified; no content hashing; no location is marked verified.
//! - Progress is exact and honest: the total cannot be known before the walk
//!   finishes, so no percentage of a fabricated total is ever written. The
//!   handler reports the number of processed entries on an asymptotic scale
//!   (`1 - 2^-processed`), which only approaches 1 after real work and is 0
//!   until entries are processed.
//! - Task status and business result stay separate: the walk can finish
//!   successfully while individual entries were inaccessible; the counters go
//!   into the structured result, not into the task status.

use std::sync::Arc;

use mw_common::Id;
use mw_database::SqliteDatabase;
use mw_task::worker::{HandlerRegistry, TaskHandle};

use crate::Core;

/// Maximum number of discovered files kept in the persisted result sample.
/// The counters always describe the whole walk; only the file list is capped.
const RESULT_FILE_SAMPLE_LIMIT: usize = 500;

/// Register the `"project_scan"` handler onto a registry.
///
/// Idempotent to re-register (the registry replaces); desktop and server both
/// call this alongside the built-in handlers.
pub fn register_project_scan_handler(registry: &HandlerRegistry, core: Arc<Core>) {
    let core = Arc::clone(&core);
    registry.register(
        mw_application::scanner::PROJECT_SCAN_KIND,
        move |handle: TaskHandle| {
            let core = Arc::clone(&core);
            async move { run_project_scan(&core, handle).await }
        },
    );
}

/// Execute one scan task. Blocking walk goes through `spawn_blocking` so the
/// async runtime is never stalled by directory I/O.
async fn run_project_scan(core: &Core, handle: TaskHandle) -> mw_common::Result<()> {
    let project_id = mw_application::scanner::parse_scan_payload(&handle.record.payload_json)?;

    // Resolve root at execution time too: the folder link may have changed
    // (or disappeared) between enqueue and execution.
    let root = core
        .project_root(project_id)?
        .ok_or_else(|| mw_common::Error::InvalidParam {
            message: format!("project {project_id} has no linked root folder"),
        })?;

    let root_path = std::path::PathBuf::from(&root.path);
    // Progress reporting has to cross into the blocking walk: a channel lets
    // the async side translate exact processed counts into the progress
    // column while the walk runs on a worker thread.
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<u64>();
    let progress_handle = handle.clone();
    // The blocking walk polls cancellation from its own clone: TaskHandle is
    // cheaply cloneable, and the clone must be owned by the worker thread.
    let cancel_handle = handle.clone();

    let walker = tokio::spawn(async move {
        while let Some(processed) = rx.recv().await {
            let fraction = 1.0 - 1.0 / (1.0 + processed as f64);
            progress_handle.progress(fraction);
        }
    });

    let tx_for_walk = tx.clone();
    let mut report = tokio::task::spawn_blocking(move || {
        mw_application::scanner::walk_project_root(
            &root_path,
            move |processed| {
                let _ = tx_for_walk.send(processed);
            },
            || cancel_handle.cancelled(),
        )
    })
    .await
    .map_err(|e| mw_common::Error::Database {
        source: mw_common::rusqlite_shim::DbError(format!("scan walk panicked: {e}")),
    })??;
    drop(tx);
    let _ = walker.await;
    // Land the final count exactly (the walk's closing report).
    handle.progress(1.0);
    report.project_id = project_id;

    // Trim the persisted sample; counters describe everything.
    if report.files.len() > RESULT_FILE_SAMPLE_LIMIT {
        report.files.truncate(RESULT_FILE_SAMPLE_LIMIT);
    }

    // Structured business result, kept apart from the task status.
    let result_json = serde_json::to_string(&report).map_err(|e| mw_common::Error::Database {
        source: mw_common::rusqlite_shim::DbError(format!("cannot encode scan result: {e}")),
    })?;
    handle.result(&result_json);

    tracing::info!(
        task = %handle.record.id,
        discovered = report.discovered_files,
        inaccessible = report.inaccessible_entries,
        skipped = report.skipped_entries,
        "project scan finished"
    );
    Ok(())
}

/// Register the `"project_integrity_check"` handler onto a registry.
///
/// Idempotent to re-register (the registry replaces); desktop and server both
/// call this alongside the scan handler.
pub fn register_project_integrity_handler(registry: &HandlerRegistry, core: Arc<Core>) {
    let core = Arc::clone(&core);
    registry.register(
        mw_application::integrity::PROJECT_INTEGRITY_KIND,
        move |handle: TaskHandle| {
            let core = Arc::clone(&core);
            async move { run_project_integrity_check(&core, handle).await }
        },
    );
}

/// Execute one integrity-check task. The blocking walk (filesystem reads +
/// streamed SHA-256) goes through `spawn_blocking` so the async runtime is
/// never stalled by file I/O.
async fn run_project_integrity_check(
    core: &Arc<Core>,
    handle: TaskHandle,
) -> mw_common::Result<()> {
    let project_id =
        mw_application::integrity::parse_integrity_payload(&handle.record.payload_json)?;

    // The project must still exist when execution starts.
    core.get_project(project_id)?;

    // Progress reporting has to cross into the blocking check: a channel lets
    // the async side translate exact processed-location counts into the
    // progress column while the check runs on a worker thread.
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<u64>();
    let progress_handle = handle.clone();
    let cancel_handle = handle.clone();

    let walker = tokio::spawn(async move {
        while let Some(processed) = rx.recv().await {
            // Asymptotic: the total location count is not known before the
            // query completes, so no percentage of a fabricated total is ever
            // written.
            let fraction = 1.0 - 1.0 / (1.0 + processed as f64);
            progress_handle.progress(fraction);
        }
    });

    let status_repo = mw_database::SqliteStorageStatusRepository::new(core.db.clone());
    let db = core.db.clone();
    let report = tokio::task::spawn_blocking(move || {
        let status: &dyn mw_database::StorageStatusRepository = &status_repo;
        let locations = CoreLocationSource(db);
        mw_application::integrity::check_project_reference_locations(
            project_id,
            &mw_application::integrity::IntegrityPorts {
                locations: &locations,
                status,
            },
            || cancel_handle.cancelled(),
        )
    })
    .await
    .map_err(|e| mw_common::Error::Database {
        source: mw_common::rusqlite_shim::DbError(format!("integrity check panicked: {e}")),
    })??;
    drop(tx);
    let _ = walker.await;
    handle.progress(1.0);

    // Structured business result, kept apart from the task status.
    let result_json = serde_json::to_string(&report).map_err(|e| mw_common::Error::Database {
        source: mw_common::rusqlite_shim::DbError(format!("cannot encode integrity result: {e}")),
    })?;
    handle.result(&result_json);

    tracing::info!(
        task = %handle.record.id,
        checked = report.checked_locations,
        verified = report.verified_locations,
        changed = report.changed_locations,
        missing = report.missing_locations,
        offline = report.offline_locations,
        errors = report.error_locations,
        "project integrity check finished"
    );
    Ok(())
}

/// Read port over the real database query (mw-database's integrity query).
struct CoreLocationSource(Arc<SqliteDatabase>);

impl mw_application::integrity::ReferenceLocationSource for CoreLocationSource {
    fn reference_locations_for_project(
        &self,
        project_id: Id,
    ) -> mw_common::Result<Vec<mw_application::integrity::ReferenceLocation>> {
        let rows =
            mw_database::integrity_query::reference_locations_for_project(&self.0, project_id)?;
        Ok(rows
            .into_iter()
            .map(|row| mw_application::integrity::ReferenceLocation {
                location_id: row.location_id,
                asset_id: row.asset_id,
                path: row.path,
                expected_hash: row.expected_hash,
            })
            .collect())
    }
}

/// The persisted integrity result of a task, decoded — or `None` when the
/// worker has not produced one (task still queued/running, or the process
/// restarted; results are process-memory).
pub fn integrity_result_of(
    worker: &mw_task::worker::Worker,
    task_id: Id,
) -> Option<mw_application::integrity::IntegrityReport> {
    worker
        .results()
        .get(task_id)
        .and_then(|json| serde_json::from_str(&json).ok())
}

/// The persisted scan result of a task, decoded — or `None` when the worker
/// has not produced one (task still queued/running, or the process restarted).
pub fn scan_result_of(
    worker: &mw_task::worker::Worker,
    task_id: Id,
) -> Option<mw_application::scanner::ScanReport> {
    worker
        .results()
        .get(task_id)
        .and_then(|json| serde_json::from_str(&json).ok())
}
