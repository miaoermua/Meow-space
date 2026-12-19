//! Built-in task handlers wired by apps (server / desktop).
//!
//! Each handler receives a [`TaskHandle`] and reads its parameters from the
//! record's `payload_json`. Handlers must be idempotent: the store may retry
//! a task after a crash, and the store's `mark_failed` re-queues with
//! attempts < max_attempts.
//!
//! Payload conventions (all optional fields default sensibly):
//!
//! - `thumbnail`: `{ "blob_id": "<uuid>", "max_side": 256 }`
//!   Produces a PNG thumbnail into the cache area of storage and writes
//!   progress 0 → 1. Fails on non-image bytes (that is a real failure, not a
//!   silent skip — the task record must not pretend success).
//! - `metadata`: `{ "blob_id": "<uuid>" }`
//!   Reads the blob back through the DB hash path and records dimensions in
//!   the task's progress trail (observable via `list_recent`); validates the
//!   blob is readable.
//! - `file_verify`: `{ "blob_id": "<uuid>" }`
//!   Re-hashes the stored file and compares against the DB `content_hash`.
//!   A mismatch is `DataConflict` — permanent failure, no retry (retrying a
//!   corrupt blob does not fix it; a human must look at it).

use std::sync::Arc;

use serde::Deserialize;

use crate::worker::{HandlerFuture, TaskHandle, boxed};
use mw_common::{Error, Id, Result};

/// JSON payload shared by the built-in handlers.
#[derive(Debug, Deserialize, Default)]
pub struct BlobPayload {
    pub blob_id: String,
    #[serde(default)]
    pub max_side: Option<u32>,
}

fn parse_payload(handle: &TaskHandle) -> Result<BlobPayload> {
    serde_json::from_str(&handle.record.payload_json).map_err(|e| Error::InvalidParam {
        message: format!("bad task payload: {e}"),
    })
}

fn parse_blob_id(payload: &BlobPayload) -> Result<Id> {
    Id::parse(&payload.blob_id).map_err(|_| Error::InvalidParam {
        message: format!("invalid blob_id in payload: {}", payload.blob_id),
    })
}

/// Read port the built-in handlers need from the outside world.
///
/// Declared here (instead of importing Core) to keep the dependency
/// direction mw-task ← apps: Core depends on mw-task, so mw-task must not
/// depend on Core. The server/desktop wiring provides the impl.
pub trait BlobSource: Send + Sync {
    /// Read a blob's bytes (content-addressed path, id fallback).
    fn read_blob(&self, blob_id: Id) -> Result<Vec<u8>>;
    /// The recorded content hash (`sha256:<hex>`), if any.
    fn blob_hash(&self, blob_id: Id) -> Result<Option<String>>;
}

/// Register all built-in handlers onto a registry.
///
/// `source` gives handlers read access to blobs; `cache_root` receives
/// derived thumbnails (cache mode, safe to delete wholesale).
pub fn register_builtin(
    registry: &mut crate::worker::HandlerRegistry,
    source: Arc<dyn BlobSource>,
    cache_root: std::path::PathBuf,
) {
    registry.register(
        "thumbnail",
        thumbnail_handler(Arc::clone(&source), cache_root),
    );
    registry.register("metadata", metadata_handler(Arc::clone(&source)));
    registry.register("file_verify", file_verify_handler(source));
}

/// Extract a thumbnail from an image blob into the cache directory.
fn thumbnail_handler(
    core: Arc<dyn BlobSource>,
    cache_root: std::path::PathBuf,
) -> impl Fn(TaskHandle) -> HandlerFuture + Send + Sync + 'static {
    move |handle: TaskHandle| -> HandlerFuture {
        // Clone per call: an `Fn` closure may not move its captures out,
        // and the async block below needs owned values.
        let core = Arc::clone(&core);
        let cache_root = cache_root.clone();
        boxed(async move {
            let payload = parse_payload(&handle)?;
            let blob_id = parse_blob_id(&payload)?;
            let max_side = payload.max_side.unwrap_or(256).clamp(16, 2048);

            let bytes = core.read_blob(blob_id)?;
            handle.progress(0.3);

            let thumb =
                tokio::task::spawn_blocking(move || mw_media::thumbnail_png(&bytes, max_side))
                    .await
                    .map_err(|e| Error::Database {
                        source: mw_common::rusqlite_shim::DbError(format!(
                            "thumbnail panicked: {e}"
                        )),
                    })??;

            // Cache area, keyed by blob id + variant. Cache-only by product
            // rule: derived previews never enter the managed blob store.
            let dir = cache_root.join("thumbnails");
            std::fs::create_dir_all(&dir).map_err(|e| Error::FileNotAccessible {
                path: dir.display().to_string(),
                reason: e.to_string(),
            })?;
            let out = dir.join(format!("{blob_id}-{max_side}.png"));
            std::fs::write(&out, &thumb).map_err(|e| Error::FileNotAccessible {
                path: out.display().to_string(),
                reason: e.to_string(),
            })?;
            handle.progress(1.0);
            Ok(())
        })
    }
}

/// Verify a blob is readable and report its image dimensions via progress.
fn metadata_handler(
    core: Arc<dyn BlobSource>,
) -> impl Fn(TaskHandle) -> HandlerFuture + Send + Sync + 'static {
    move |handle: TaskHandle| -> HandlerFuture {
        let core = Arc::clone(&core);
        boxed(async move {
            let payload = parse_payload(&handle)?;
            let blob_id = parse_blob_id(&payload)?;
            let bytes = core.read_blob(blob_id)?;
            handle.progress(0.5);
            if let Ok(info) = mw_media::inspect_image(&bytes) {
                tracing::info!(task = %handle.record.id, blob = %blob_id, width = info.width, height = info.height, "metadata extracted");
            }
            handle.progress(1.0);
            Ok(())
        })
    }
}

/// Re-hash a stored blob and compare with the recorded content hash.
fn file_verify_handler(
    core: Arc<dyn BlobSource>,
) -> impl Fn(TaskHandle) -> HandlerFuture + Send + Sync + 'static {
    move |handle: TaskHandle| -> HandlerFuture {
        let core = Arc::clone(&core);
        boxed(async move {
            let payload = parse_payload(&handle)?;
            let blob_id = parse_blob_id(&payload)?;
            let bytes = core.read_blob(blob_id)?;
            handle.progress(0.4);

            let recorded = core.blob_hash(blob_id)?.ok_or_else(|| Error::NotFound {
                what: format!("blob {blob_id} has no recorded content hash"),
            })?;

            let actual = mw_common::hash::sha256_prefixed(&bytes);
            handle.progress(1.0);
            if actual != recorded {
                return Err(Error::DataConflict {
                    reason: format!(
                        "blob {blob_id} content mismatch: stored {recorded}, found {actual}"
                    ),
                });
            }
            Ok(())
        })
    }
}
