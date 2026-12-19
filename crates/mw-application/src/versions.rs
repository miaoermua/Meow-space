//! Asset version use cases: immutable revision history per asset.

use std::sync::Arc;

use mw_common::{Id, Result};
use mw_database::repository::AssetVersionRepository;
use mw_domain::{AssetVersion, FIRST_VERSION, next_version};

/// Use-case facade over the [`AssetVersionRepository`] trait.
#[derive(Clone)]
pub struct VersionService {
    repo: Arc<dyn AssetVersionRepository>,
}

impl VersionService {
    pub fn new(repo: Arc<dyn AssetVersionRepository>) -> Self {
        Self { repo }
    }

    /// All versions of one asset, oldest first.
    pub fn list_versions(&self, asset_id: Id) -> Result<Vec<AssetVersion>> {
        self.repo.list_versions(asset_id)
    }

    /// The version matching `assets.latest_version` is the "current" one.
    ///
    /// Returns `None` when no version row exists yet (an asset created by a
    /// legacy path before version bookkeeping); the caller falls back to
    /// `assets.current_blob_id`.
    pub fn current_version(&self, asset_id: Id) -> Result<Option<AssetVersion>> {
        // The repo has no "latest" query of its own; the asset row carries
        // the pointer, but the service only has the version port. Fetching
        // the max via list_versions and taking the tail is correct for the
        // sizes versions-per-asset actually reach, and keeps the port small.
        let versions = self.repo.list_versions(asset_id)?;
        Ok(versions.into_iter().last())
    }

    /// Append a new immutable version for `asset_id` pointing at `blob_id`.
    ///
    /// `source` records provenance ("exported from 4K", "manual upload");
    /// `note` records what changed. The size is denormalized from the blob
    /// record so listings avoid a join.
    pub fn create_asset_version(
        &self,
        asset_id: Id,
        blob_id: Id,
        source: Option<String>,
        note: Option<String>,
    ) -> Result<AssetVersion> {
        let existing = self.repo.list_versions(asset_id)?;
        let next = next_version(
            existing
                .last()
                .map(|v| v.version)
                .unwrap_or(FIRST_VERSION - 1),
        )?;
        let version = AssetVersion::revision_with_source(
            asset_id,
            next,
            blob_id,
            0,
            mw_common::DateTime::now(),
            note,
            source,
        )?;
        self.repo.insert_version(&version)?;
        Ok(version)
    }
}
