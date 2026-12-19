//! Persistence ports for the asset aggregate and its versions.
//!
//! Business layers depend on these traits, never on rusqlite types. Errors
//! surface as `mw_common::Error`.

use mw_common::{Id, Result};
use mw_domain::{Asset, AssetMetadataPatch, AssetVersion, Project, ProjectRoot};

/// Filtering options for listing assets.
#[derive(Debug, Clone, Default)]
pub struct AssetFilter {
    /// Include soft-deleted assets (default: exclude).
    pub include_deleted: bool,
    /// Case-insensitive substring match on name; `None` = no filter.
    pub name_contains: Option<String>,
    /// Max rows to return.
    pub limit: Option<u32>,
}

/// Persistence port for the Asset aggregate.
pub trait AssetRepository: Send + Sync {
    /// Insert a new asset. Returns `DataConflict` if the id already exists.
    fn insert(&self, asset: &Asset) -> Result<()>;

    /// Fetch a non-deleted asset by id, or `AssetNotFound`.
    fn get(&self, id: Id) -> Result<Asset>;

    /// List assets according to `filter` (soft-deleted excluded by default).
    fn list(&self, filter: &AssetFilter) -> Result<Vec<Asset>>;

    /// Update the mutable fields of an existing asset.
    fn update(&self, asset: &Asset) -> Result<()>;

    /// Soft delete: set deleted_at. `AssetNotFound` if missing.
    fn soft_delete(&self, id: Id) -> Result<()>;

    /// Apply a metadata patch to an existing asset inside a single
    /// transaction and return the metadata as the database read it back
    /// after the write (never the in-memory patch). Patch semantics:
    /// `None` = leave untouched, `Some(Some(v))` = set, `Some(None)` = NULL.
    /// `AssetNotFound` if the asset does not exist.
    fn update_metadata(
        &self,
        id: Id,
        patch: &AssetMetadataPatch,
    ) -> Result<mw_domain::AssetMetadata>;

    /// Version bookkeeping: record a version and advance `latest_version`
    /// and `current_blob_id`. The insert is refused when the version number
    /// already exists for the asset, so a retried import cannot silently
    /// overwrite a version.
    fn record_version(&self, asset: &Asset, version: &AssetVersion) -> Result<()>;
}

/// Persistence port for asset versions.
///
/// Separate from [`AssetRepository`] because versions have their own
/// lifecycle: they are written on every import, read on every version list,
/// and never mutated afterwards.
pub trait AssetVersionRepository: Send + Sync {
    /// Insert a version. `DataConflict` when (asset_id, version) exists.
    fn insert_version(&self, version: &AssetVersion) -> Result<()>;

    /// All versions of one asset, oldest first.
    fn list_versions(&self, asset_id: Id) -> Result<Vec<AssetVersion>>;

    /// One specific version, or `AssetNotFound`.
    fn get_version(&self, asset_id: Id, version: u32) -> Result<AssetVersion>;
}

/// Persistence port for the Project aggregate (migration 0007).
pub trait ProjectRepository: Send + Sync {
    /// Insert a new project. `DataConflict` if the id already exists.
    fn insert(&self, project: &Project) -> Result<()>;

    /// Fetch a project by id, or `NotFound`.
    fn get(&self, id: Id) -> Result<Project>;

    /// List all projects (duplicate names allowed, no soft delete).
    fn list(&self) -> Result<Vec<Project>>;

    /// Update name/description of an existing project.
    /// Returns the project as the database read it back after the write.
    /// `NotFound` if the project does not exist.
    fn update(&self, project: &Project) -> Result<Project>;

    /// Delete a project. Foreign keys cascade to its roots and its
    /// project_assets links; assets themselves are untouched.
    /// `NotFound` if the project does not exist.
    fn delete(&self, id: Id) -> Result<()>;

    /// Atomic create step for the CreateProject use case: the project row
    /// and its optional root row share ONE transaction, so a failing root
    /// insert rolls the project insert back — no half-created project
    /// survives. On any error, neither row is left behind.
    fn insert_with(&self, project: &Project, root: Option<&ProjectRoot>) -> Result<()>;
}

/// Persistence port for a project's single root folder.
pub trait ProjectRootRepository: Send + Sync {
    /// Insert a root. `DataConflict` when the project already has a root
    /// (project_roots.project_id is UNIQUE — one project, one root).
    fn insert(&self, root: &ProjectRoot) -> Result<()>;

    /// Fetch the root of a project, or `NotFound`.
    fn get_by_project(&self, project_id: Id) -> Result<ProjectRoot>;

    /// Update the root's path, keeping the root's id. Returns the row as
    /// read back from the database. `NotFound` when there is no root.
    fn update_path(&self, project_id: Id, new_path: &str) -> Result<ProjectRoot>;

    /// Delete the root row of a project. `NotFound` when there is none.
    fn delete(&self, project_id: Id) -> Result<()>;
}

/// Persistence port for the project↔asset link table.
pub trait ProjectAssetRepository: Send + Sync {
    /// Link an asset to a project. Idempotent: re-linking an existing pair
    /// succeeds. `NotFound` when the project or asset does not exist.
    fn add(&self, project_id: Id, asset_id: Id) -> Result<()>;

    /// Unlink an asset from a project, leaving the asset itself untouched.
    /// Idempotent: unlinking a non-linked pair succeeds.
    fn remove(&self, project_id: Id, asset_id: Id) -> Result<()>;

    /// Assets linked to a project (asset rows joined; soft-deleted assets
    /// are excluded, mirroring the normal asset listing).
    fn list_assets_by_project(&self, project_id: Id) -> Result<Vec<Asset>>;

    /// Projects an asset is linked to (soft-deleted projects cannot exist;
    /// projects have no soft delete in phase 1).
    ///
    /// Soft-deleted assets follow decision B (2026-12-19): a soft-deleted
    /// asset keeps its historical links; the DEFAULT query returns an empty
    /// list (the asset is hidden from ordinary callers), and the explicit
    /// historical variant still reports the links.
    fn list_projects_by_asset(&self, asset_id: Id) -> Result<Vec<Project>>;

    /// Historical variant of [`Self::list_projects_by_asset`]: returns the
    /// links even when the asset is soft-deleted. Used for history views;
    /// ordinary callers must use the default method.
    fn list_projects_by_asset_including_deleted(&self, asset_id: Id) -> Result<Vec<Project>>;

    /// Whether an asset row is soft-deleted (`deleted_at IS NOT NULL`).
    /// Used by the link use case to refuse adding deleted assets; a missing
    /// asset is `AssetNotFound`, not `false`.
    fn asset_is_soft_deleted(&self, asset_id: Id) -> Result<bool>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_filter_excludes_deleted_and_has_no_limit() {
        let f = AssetFilter::default();
        assert!(!f.include_deleted);
        assert!(f.name_contains.is_none());
        assert_eq!(f.limit, None);
    }

    /// Compile-time guard: the version port exists and is object-safe, so a
    /// service can be built against it without knowing the driver.
    #[test]
    fn version_port_is_object_safe() {
        let _: Option<&dyn AssetVersionRepository> = None;
    }
}
