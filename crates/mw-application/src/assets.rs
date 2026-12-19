//! Asset use cases: create, get, list, soft-delete.

use std::sync::Arc;

use mw_common::{Id, Result};
use mw_database::BlobRepository;
use mw_database::repository::{AssetFilter, AssetRepository};
use mw_domain::{Asset, AssetMetadata, AssetMetadataPatch, NewAsset};

/// Input for the CreateAsset use case.
#[derive(Debug, Clone)]
pub struct CreateAssetCommand {
    pub name: String,
    pub mime_type: String,
    /// Blob id for the initial content version. The blob must already be
    /// registered via [`BlobRepository::insert_blob`] (e.g. by Core's
    /// write_blob step); its storage location and size are read back here.
    pub blob_id: Id,
}

/// Query parameters for the ListAssets use case.
pub type ListAssetsQuery = AssetFilter;

/// Use-case facade over the [`AssetRepository`] and [`BlobRepository`] traits.
#[derive(Clone)]
pub struct AssetService {
    repo: Arc<dyn AssetRepository>,
    blobs: Arc<dyn BlobRepository>,
}

impl AssetService {
    pub fn new(repo: Arc<dyn AssetRepository>, blobs: Arc<dyn BlobRepository>) -> Self {
        Self { repo, blobs }
    }

    /// CreateAsset: validate → verify the blob is registered → build the
    /// domain object → persist. Blob registration happens in the storage
    /// step (Core::write_blob), so the FK chain stays valid.
    pub fn create_asset(&self, cmd: CreateAssetCommand) -> Result<Asset> {
        Asset::validate_name(&cmd.name)?;
        // Fails with AssetNotFound when the blob was never written.
        let _blob = self.blobs.get_blob(cmd.blob_id)?;

        let asset = Asset::new(NewAsset {
            name: cmd.name,
            mime_type: cmd.mime_type,
            current_blob_id: cmd.blob_id,
        })?;
        self.repo.insert(&asset)?;
        Ok(asset)
    }

    /// GetAsset: fetch by id; soft-deleted assets surface as not-found.
    pub fn get_asset(&self, id: Id) -> Result<Asset> {
        self.repo.get(id)
    }

    /// ListAssets: filtered listing (deleted excluded by default).
    pub fn list_assets(&self, query: &ListAssetsQuery) -> Result<Vec<Asset>> {
        self.repo.list(query)
    }

    /// SoftDeleteAsset: mark deleted (business rule lives in the domain).
    pub fn soft_delete_asset(&self, id: Id) -> Result<()> {
        self.repo.soft_delete(id)
    }

    /// Update only the metadata fields supplied by the patch.
    ///
    /// The repository applies the patch inside one transaction (None = leave
    /// untouched, Some(Some(v)) = set, Some(None) = NULL) and returns the
    /// metadata as read back from the database, so the caller always sees
    /// the persisted state rather than the in-memory patch.
    pub fn update_asset_metadata(
        &self,
        asset_id: Id,
        patch: &AssetMetadataPatch,
    ) -> Result<AssetMetadata> {
        self.repo.update_metadata(asset_id, patch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mw_database::{SqliteAssetRepository, SqliteBlobRepository, SqliteDatabase};
    use mw_domain::{Blob, StorageMode};

    /// Build a test service backed by a private in-memory SQLite database,
    /// with one helper to register a blob (mirrors what Core::write_blob does).
    struct TestHarness {
        svc: AssetService,
        blobs: Arc<mw_database::SqliteBlobRepository>,
    }

    impl TestHarness {
        fn new() -> Self {
            let db = Arc::new(SqliteDatabase::open_in_memory().unwrap());
            let repo = Arc::new(SqliteAssetRepository::new(Arc::clone(&db)));
            let blobs: Arc<dyn BlobRepository> =
                Arc::new(SqliteBlobRepository::new(Arc::clone(&db)));
            let svc = AssetService::new(repo, Arc::clone(&blobs));
            // Concrete handle kept separately for blob registration.
            let concrete = SqliteBlobRepository::new(db);
            TestHarness {
                svc,
                blobs: Arc::new(concrete),
            }
        }

        /// Register a blob + managed storage location (like Core::write_blob).
        fn register_blob(&self, blob_id: Id, size: u64) {
            let mut counter = 0;
            loop {
                counter += 1;
                let location = mw_domain::StorageLocation::managed(format!("/store/{}", Id::new()));
                match self.blobs.upsert_storage_location(&location) {
                    Ok(loc_id) => {
                        let blob = Blob {
                            id: blob_id,
                            size_bytes: size,
                            mime_type: None,
                            content_hash: None,
                        };
                        self.blobs.insert_blob(&blob, loc_id).unwrap();
                        return;
                    }
                    Err(mw_common::Error::DataConflict { .. }) if counter < 10 => continue,
                    Err(e) => panic!("unexpected: {e}"),
                }
            }
        }
    }

    #[test]
    fn create_then_get_returns_same_asset() {
        let h = TestHarness::new();
        let blob_id = Id::new();
        h.register_blob(blob_id, 128);
        let created = h
            .svc
            .create_asset(CreateAssetCommand {
                name: "hero.jpg".into(),
                mime_type: "image/jpeg".into(),
                blob_id,
            })
            .unwrap();
        let fetched = h.svc.get_asset(created.id).unwrap();
        assert_eq!(fetched.id, created.id);
        assert_eq!(fetched.latest_version, 1);
    }

    #[test]
    fn create_with_unregistered_blob_is_not_found() {
        let h = TestHarness::new();
        let err = h
            .svc
            .create_asset(CreateAssetCommand {
                name: "ghost.jpg".into(),
                mime_type: "image/jpeg".into(),
                blob_id: Id::new(),
            })
            .unwrap_err();
        assert!(matches!(err, mw_common::Error::NotFound { .. }));
    }

    #[test]
    fn empty_name_is_invalid_param() {
        let h = TestHarness::new();
        let blob_id = Id::new();
        h.register_blob(blob_id, 0);
        let err = h
            .svc
            .create_asset(CreateAssetCommand {
                name: "   ".into(),
                mime_type: "image/png".into(),
                blob_id,
            })
            .unwrap_err();
        assert!(matches!(err, mw_common::Error::InvalidParam { .. }));
    }

    #[test]
    fn list_excludes_soft_deleted_by_default() {
        let h = TestHarness::new();
        let a_blob = Id::new();
        h.register_blob(a_blob, 1);
        let b_blob = Id::new();
        h.register_blob(b_blob, 1);
        let a = h
            .svc
            .create_asset(CreateAssetCommand {
                name: "to-delete.png".into(),
                mime_type: "image/png".into(),
                blob_id: a_blob,
            })
            .unwrap();
        let _b = h
            .svc
            .create_asset(CreateAssetCommand {
                name: "keep.png".into(),
                mime_type: "image/png".into(),
                blob_id: b_blob,
            })
            .unwrap();
        h.svc.soft_delete_asset(a.id).unwrap();

        let visible = h.svc.list_assets(&ListAssetsQuery::default()).unwrap();
        assert_eq!(visible.len(), 1);
        assert_eq!(visible[0].name, "keep.png");
    }

    #[test]
    fn storage_modes_are_distinct() {
        assert_ne!(StorageMode::Reference, StorageMode::Managed);
    }

    /// Create a small asset via the use case and return its id.
    fn make_asset(h: &TestHarness) -> Id {
        let blob_id = Id::new();
        h.register_blob(blob_id, 1);
        h.svc
            .create_asset(CreateAssetCommand {
                name: "meta.jpg".into(),
                mime_type: "image/jpeg".into(),
                blob_id,
            })
            .unwrap()
            .id
    }

    /// UpdateAssetMetadata: the returned value is the persisted state.
    #[test]
    fn update_asset_metadata_persists_and_returns_stored_values() {
        let h = TestHarness::new();
        let id = make_asset(&h);

        let returned = h
            .svc
            .update_asset_metadata(
                id,
                &AssetMetadataPatch {
                    display_name: Some(Some("Hero".into())),
                    author: Some(Some("miaoer".into())),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(returned.display_name.as_deref(), Some("Hero"));
        assert_eq!(returned.author.as_deref(), Some("miaoer"));

        // The stored asset carries the same metadata.
        let fetched = h.svc.get_asset(id).unwrap();
        assert_eq!(fetched.metadata, returned);
    }

    /// Unsupplied fields survive; Some(None) clears.
    #[test]
    fn update_asset_metadata_respects_patch_semantics() {
        let h = TestHarness::new();
        let id = make_asset(&h);
        h.svc
            .update_asset_metadata(
                id,
                &AssetMetadataPatch {
                    notes: Some(Some("keep me".into())),
                    description: Some(Some("old text".into())),
                    ..Default::default()
                },
            )
            .unwrap();

        let after = h
            .svc
            .update_asset_metadata(
                id,
                &AssetMetadataPatch {
                    description: Some(None), // explicit clear
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(after.notes.as_deref(), Some("keep me")); // untouched
        assert!(after.description.is_none()); // cleared
    }

    /// A missing asset surfaces as AssetNotFound, not a silent success.
    #[test]
    fn update_asset_metadata_unknown_asset_is_not_found() {
        let h = TestHarness::new();
        let err = h
            .svc
            .update_asset_metadata(
                Id::new(),
                &AssetMetadataPatch {
                    source: Some(Some("camera".into())),
                    ..Default::default()
                },
            )
            .unwrap_err();
        assert!(matches!(err, mw_common::Error::AssetNotFound { .. }));
    }
}
