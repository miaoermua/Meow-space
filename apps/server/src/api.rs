//! HTTP API: router, handlers, DTOs, error mapping.
//!
//! # Positioning (Desktop-first, 2026-12-18)
//!
//! The server is a **connection and sync node**, not a second DAM workbench.
//! Its API surface serves three purposes only:
//!
//! 1. device connection and identity (health, capabilities),
//! 2. sync coordination (task/sync status today; Operation/Outbox later),
//! 3. remote *read* access to already-synced state — never a full asset
//!    management UI.
//!
//! The read-only asset endpoints below exist for remote clients to inspect
//! synced state; they are deliberately read-only and must not grow into a
//! parallel DAM workbench (no write/import/tag/collection routes here).
//! Full asset management lives in Desktop, which owns its local library
//! directly through the same Core.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path as AxPath, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use mw_common::Error;
use mw_core::{Core, ListAssetsQuery};

/// Wire up all routes.
pub fn router(core: Arc<Core>) -> axum::Router {
    axum::Router::new()
        .route("/health", get(health))
        .route("/api/v1/assets", get(list_assets))
        .route("/api/v1/assets/{id}", get(get_asset))
        .route("/api/v1/tasks", get(list_tasks))
        .route("/api/v1/tasks/{id}", get(get_task))
        .with_state(core)
}

/// JSON DTO for an asset.
#[derive(serde::Serialize)]
struct AssetDto {
    id: String,
    name: String,
    mime_type: String,
    latest_version: u32,
    created_at: String,
}

impl From<&mw_core::Asset> for AssetDto {
    fn from(a: &mw_core::Asset) -> Self {
        Self {
            id: a.id.to_string(),
            name: a.name.clone(),
            mime_type: a.mime_type.clone(),
            latest_version: a.latest_version,
            created_at: a.created_at.to_rfc3339(),
        }
    }
}

/// GET /health — liveness/readiness probe.
async fn health(State(core): State<Arc<Core>>) -> Response {
    match core.health() {
        Ok(()) => Json(HealthDto { status: "ok" }).into_response(),
        Err(err) => map_error(err),
    }
}

/// GET /api/v1/assets — list assets (soft-deleted excluded).
/// Optional query params: `limit`, `name_contains`.
#[derive(serde::Deserialize, Default)]
struct ListParams {
    limit: Option<u32>,
    name_contains: Option<String>,
}

async fn list_assets(State(core): State<Arc<Core>>, Query(params): Query<ListParams>) -> Response {
    let query = ListAssetsQuery {
        limit: params.limit,
        name_contains: params.name_contains,
        include_deleted: false,
    };
    match core.list_assets(&query) {
        Ok(assets) => {
            let dtos: Vec<AssetDto> = assets.iter().map(AssetDto::from).collect();
            Json(dtos).into_response()
        }
        Err(err) => map_error(err),
    }
}

/// GET /api/v1/assets/:id — single asset.
async fn get_asset(State(core): State<Arc<Core>>, AxPath(id): AxPath<String>) -> Response {
    match mw_common::Id::parse(&id) {
        Ok(id) => match core.get_asset(id) {
            Ok(asset) => Json(AssetDto::from(&asset)).into_response(),
            Err(err) => map_error(err),
        },
        Err(_) => (StatusCode::BAD_REQUEST, "invalid id".to_string()).into_response(),
    }
}

/// GET /api/v1/tasks — recent background task records.
async fn list_tasks(State(core): State<Arc<Core>>) -> Response {
    match core.tasks().list_recent(50) {
        Ok(tasks) => {
            let dtos: Vec<TaskDto> = tasks.iter().map(TaskDto::from).collect();
            Json(dtos).into_response()
        }
        Err(err) => map_error(err),
    }
}

/// GET /api/v1/tasks/:id — one task record.
async fn get_task(State(core): State<Arc<Core>>, AxPath(id): AxPath<String>) -> Response {
    // Task lookup is served from the recent list (small system, fine for now).
    match mw_common::Id::parse(&id) {
        Ok(id) => match core
            .tasks()
            .list_recent(500)
            .unwrap_or_default()
            .iter()
            .find(|t| t.id == id)
        {
            Some(task) => Json(TaskDto::from(task)).into_response(),
            None => (StatusCode::NOT_FOUND, "task not found".to_string()).into_response(),
        },
        Err(_) => (StatusCode::BAD_REQUEST, "invalid id".to_string()).into_response(),
    }
}

/// JSON DTO for a task record.
#[derive(serde::Serialize)]
struct TaskDto {
    id: String,
    kind: String,
    status: String,
    attempts: u32,
    max_attempts: u32,
    progress: f64,
    last_error: Option<String>,
}

impl From<&mw_core::TaskRecord> for TaskDto {
    fn from(t: &mw_core::TaskRecord) -> Self {
        Self {
            id: t.id.to_string(),
            kind: t.kind.clone(),
            status: t.status.as_str().to_string(),
            attempts: t.attempts,
            max_attempts: t.max_attempts,
            progress: t.progress,
            last_error: t.last_error.clone(),
        }
    }
}

#[derive(serde::Serialize)]
struct HealthDto {
    status: &'static str,
}

/// Map the unified error enum onto HTTP status codes.
fn map_error(err: Error) -> Response {
    let status = match err {
        Error::AssetNotFound { .. } | Error::NotFound { .. } => StatusCode::NOT_FOUND,
        Error::InvalidParam { .. } => StatusCode::BAD_REQUEST,
        Error::DataConflict { .. } => StatusCode::CONFLICT,
        Error::PermissionDenied { .. } => StatusCode::FORBIDDEN,
        Error::TaskCancelled { .. } => StatusCode::CONFLICT,
        Error::FileNotAccessible { .. } | Error::Database { .. } => {
            StatusCode::INTERNAL_SERVER_ERROR
        }
    };
    (status, err.to_string()).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use mw_common::Id;
    use mw_database::SqliteDatabase;
    use mw_storage::LocalFsStorage;

    fn test_core() -> Arc<Core> {
        let dir = std::env::temp_dir().join(format!("mw-server-test-{}", Id::new()));
        let storage = LocalFsStorage::new(dir).unwrap();
        Arc::new(Core::with_backend(
            SqliteDatabase::open_in_memory().unwrap(),
            storage,
        ))
    }

    #[tokio::test]
    async fn health_handler_returns_ok() {
        let resp = health(State(test_core())).await;
        assert_eq!(resp.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn list_assets_returns_json_array() {
        let core = test_core();
        let blob_id = Id::new();
        core.write_blob(blob_id, b"server test payload").unwrap();
        core.create_asset(mw_core::CreateAssetCommand {
            name: "server-test.png".into(),
            mime_type: "image/png".into(),
            blob_id,
        })
        .unwrap();

        let resp = list_assets(State(Arc::clone(&core)), Query(ListParams::default())).await;
        assert_eq!(resp.status(), StatusCode::OK);
    }
}
