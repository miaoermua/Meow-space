//! Integration test: full chain through Core.
//!
//! Create Asset → write blob to local storage → insert into (in-memory)
//! SQLite → query it back through Core, verifying the whole wiring works.

use mw_common::Id;
use mw_core::{CreateAssetCommand, ListAssetsQuery};
use mw_database::SqliteDatabase;
use mw_storage::LocalFsStorage;

fn test_core() -> (mw_core::Core, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("mw-core-it-{}", Id::new()));
    std::fs::create_dir_all(&dir).unwrap();
    // In-memory SQLite: no file left behind.
    let db = SqliteDatabase::open_in_memory().unwrap();
    let storage = LocalFsStorage::new(dir.join("blobs")).unwrap();
    (mw_core::Core::with_backend(db, storage), dir)
}

#[test]
fn create_asset_persists_to_sqlite_and_reads_back() {
    let (core, dir) = test_core();

    // 1. Write blob content to storage first.
    let blob_id = Id::new();
    let payload = b"minimal-jpeg-payload".to_vec();
    let blob_path = core.write_blob(blob_id, &payload).unwrap();
    assert!(blob_path.exists());

    // 2. Create an asset referencing the blob (via Core → Application → DB).
    let created = core
        .create_asset(CreateAssetCommand {
            name: "integration/cover.jpg".into(),
            mime_type: "image/jpeg".into(),
            blob_id,
        })
        .unwrap();

    // 3. Query it back through Core and verify identity + fields.
    let fetched = core.get_asset(created.id).unwrap();
    assert_eq!(fetched.id, created.id);
    assert_eq!(fetched.name, "integration/cover.jpg");
    assert_eq!(fetched.mime_type, "image/jpeg");
    assert_eq!(fetched.current_blob_id, blob_id);
    assert_eq!(fetched.latest_version, 1);
    assert!(!fetched.is_deleted());

    // 4. Blob content round-trips through storage.
    let read_back = core.read_blob(blob_id).unwrap();
    assert_eq!(read_back, payload);

    // 5. List includes it.
    let listed = core.list_assets(&ListAssetsQuery::default()).unwrap();
    assert!(listed.iter().any(|a| a.id == created.id));

    // 6. Soft delete hides it from normal queries.
    core.soft_delete_asset(created.id).unwrap();
    assert!(core.get_asset(created.id).is_err());
    let after = core.list_assets(&ListAssetsQuery::default()).unwrap();
    assert!(after.iter().all(|a| a.id != created.id));

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn duplicate_asset_names_are_allowed() {
    let (core, dir) = test_core();
    let blob1 = Id::new();
    core.write_blob(blob1, b"first").unwrap();
    core.create_asset(CreateAssetCommand {
        name: "dup.png".into(),
        mime_type: "image/png".into(),
        blob_id: blob1,
    })
    .unwrap();

    // Since migration 0004, `assets.name` is no longer UNIQUE: two files with
    // the same display name are ordinary (different folders / content).
    // Identity is content, not the name.
    let blob2 = Id::new();
    core.write_blob(blob2, b"second").unwrap();
    let second = core
        .create_asset(CreateAssetCommand {
            name: "dup.png".into(),
            mime_type: "image/png".into(),
            blob_id: blob2,
        })
        .expect("same display name must be allowed");
    // Both rows exist as distinct assets; the list returns both, not one.
    let listed = core.list_assets(&Default::default()).unwrap();
    assert_eq!(
        listed.len(),
        2,
        "two assets with the same display name must both persist"
    );
    assert!(listed.iter().any(|a| a.id == second.id));
    assert!(listed.iter().all(|a| a.name == "dup.png"));

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn creating_with_unregistered_blob_is_not_found() {
    let (core, dir) = test_core();
    let err = core
        .create_asset(CreateAssetCommand {
            name: "ghost.png".into(),
            mime_type: "image/png".into(),
            blob_id: Id::new(),
        })
        .unwrap_err();
    assert!(matches!(
        err,
        mw_common::Error::AssetNotFound { .. } | mw_common::Error::NotFound { .. }
    ));
    std::fs::remove_dir_all(&dir).ok();
}
