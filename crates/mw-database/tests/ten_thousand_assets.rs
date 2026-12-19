//! Stage 0 POC test: 10,000 asset records — bulk insert, listing,
//! filtering, and soft-delete behaviour at scale (SQLite, in-memory).
//!
//! This is the "10000 条素材记录测试" item from the engineering plan.
//! It measures wall-clock time so future regressions are visible.

use std::sync::Arc;
use std::time::Instant;

use mw_common::Id;
use mw_database::repository::{AssetFilter, AssetRepository};
use mw_database::{BlobRepository, SqliteAssetRepository, SqliteBlobRepository, SqliteDatabase};
use mw_domain::{Asset, Blob, NewAsset, StorageLocation};

const N: u32 = 10_000;

fn seed(repo: &SqliteAssetRepository, blobs: &SqliteBlobRepository) {
    // One shared blob for all assets (content-addressed reuse).
    let blob_id = Id::new();
    let location = StorageLocation::managed(format!("/store/{blob_id}"));
    let location_id = blobs.upsert_storage_location(&location).unwrap();
    blobs
        .insert_blob(
            &Blob {
                id: blob_id,
                size_bytes: 1,
                mime_type: Some("image/png".into()),
                content_hash: None,
            },
            location_id,
        )
        .unwrap();

    for i in 0..N {
        let asset = Asset::new(NewAsset {
            name: format!("asset-{i:05}.png"),
            mime_type: "image/png".into(),
            current_blob_id: blob_id,
        })
        .unwrap();
        repo.insert(&asset).unwrap();
    }
}

#[test]
fn ten_thousand_assets_insert_list_and_filter() {
    let db = Arc::new(SqliteDatabase::open_in_memory().unwrap());
    let repo = SqliteAssetRepository::new(Arc::clone(&db));
    let blobs = SqliteBlobRepository::new(Arc::clone(&db));

    let start = Instant::now();
    seed(&repo, &blobs);
    let seed_dur = start.elapsed();

    // Full list.
    let start = Instant::now();
    let all = repo.list(&AssetFilter::default()).unwrap();
    let list_dur = start.elapsed();
    assert_eq!(all.len(), N as usize);

    // Limited list (pagination candidate).
    let start = Instant::now();
    let limited = repo
        .list(&AssetFilter {
            limit: Some(100),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(limited.len(), 100);
    let limit_dur = start.elapsed();

    // Name filter.
    let start = Instant::now();
    let filtered = repo
        .list(&AssetFilter {
            name_contains: Some("asset-000".into()),
            ..Default::default()
        })
        .unwrap();
    let filter_dur = start.elapsed();
    // Names asset-00000..asset-00099 all contain "asset-000" → 100 matches.
    assert_eq!(filtered.len(), 100);

    println!(
        "10k assets: seed {seed_dur:?}, full list {list_dur:?}, limit-100 {limit_dur:?}, name filter {filter_dur:?}"
    );
}

#[test]
fn soft_delete_at_scale_hides_rows() {
    let db = Arc::new(SqliteDatabase::open_in_memory().unwrap());
    let repo = SqliteAssetRepository::new(Arc::clone(&db));
    let blobs = SqliteBlobRepository::new(Arc::clone(&db));
    seed(&repo, &blobs);

    // Delete every 10th asset.
    let all = repo.list(&AssetFilter::default()).unwrap();
    for (i, asset) in all.iter().enumerate() {
        if i % 10 == 0 {
            repo.soft_delete(asset.id).unwrap();
        }
    }

    let visible = repo.list(&AssetFilter::default()).unwrap();
    assert_eq!(visible.len(), (N - N / 10) as usize);

    let with_deleted = repo
        .list(&AssetFilter {
            include_deleted: true,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(with_deleted.len(), N as usize);
}
