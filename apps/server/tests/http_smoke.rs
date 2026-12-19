//! Real HTTP-level smoke test: drives the axum router through the tower
//! service (no socket needed), asserting status codes and JSON bodies for
//! every public endpoint.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use mw_common::Id;
use mw_core::Core;
use mw_database::SqliteDatabase;
use mw_storage::LocalFsStorage;
use tower::ServiceExt;

fn test_core() -> Arc<Core> {
    let dir = std::env::temp_dir().join(format!("mw-http-smoke-{}", Id::new()));
    let storage = LocalFsStorage::new(dir).expect("storage");
    Arc::new(Core::with_backend(
        SqliteDatabase::open_in_memory().expect("db"),
        storage,
    ))
}

async fn get(app: &axum::Router, uri: &str) -> (StatusCode, String) {
    let response = app
        .clone()
        .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
        .await
        .expect("router response");
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&bytes).to_string())
}

#[tokio::test]
async fn health_returns_ok() {
    let core = test_core();
    let app = mw_server::api::router(core);
    let (status, body) = get(&app, "/health").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("ok"), "body was: {body}");
}

#[tokio::test]
async fn assets_list_is_json_array() {
    let core = test_core();
    let app = mw_server::api::router(core);
    let (status, body) = get(&app, "/api/v1/assets").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.trim_start().starts_with('['), "body was: {body}");
}

#[tokio::test]
async fn asset_detail_rejects_invalid_id_with_400() {
    let core = test_core();
    let app = mw_server::api::router(core);
    let (status, _) = get(&app, "/api/v1/assets/not-a-uuid").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn missing_asset_returns_404() {
    let core = test_core();
    let app = mw_server::api::router(core);
    let missing = Id::new();
    let (status, _) = get(&app, &format!("/api/v1/assets/{missing}")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn tasks_list_works() {
    let core = test_core();
    let app = mw_server::api::router(core);
    let (status, body) = get(&app, "/api/v1/tasks").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.trim_start().starts_with('['), "body was: {body}");
}
