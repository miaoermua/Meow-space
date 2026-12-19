//! Minimal HTTP service entry point.
//!
//! Round 1 scope: GET /health and GET /api/v1/assets, both served through
//! the shared Core API.

use std::sync::Arc;

use mw_core::Core;
use mw_server::{api, config, worker};
use mw_task::worker::WorkerConfig;

#[tokio::main]
async fn main() -> Result<(), mw_common::Error> {
    mw_common::logging::init(false);

    let config = config::Config::from_env();
    let core = Arc::new(Core::open(config.db_path(), config.storage_root())?);
    core.health()?;

    // Background task worker: recover crash-interrupted rows, then poll.
    // Derived files (thumbnails etc.) go to the cache dir, never the blob store.
    let task_db = Arc::new(mw_database::SqliteDatabase::open(config.db_path())?);
    let worker_runtime =
        worker::start_worker(&core, task_db, config.cache_root(), WorkerConfig::default())?;

    let app = api::router(Arc::clone(&core));
    let addr = config.bind_address();
    tracing::info!(%addr, "mw-server listening");

    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .expect("failed to bind address");

    // Graceful shutdown: on ctrl_c stop claiming new tasks, drain in-flight
    // work, then exit. HTTP serving is cancelled once the worker finished.
    tokio::select! {
        result = axum::serve(listener, app) => {
            result.expect("server error");
        }
        _ = tokio::signal::ctrl_c() => {
            tracing::info!("shutdown signal received, draining task worker");
        }
    }
    worker_runtime.shutdown();
    worker_runtime.join().await?;
    Ok(())
}
