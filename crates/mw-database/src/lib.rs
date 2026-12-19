//! mw-database: SQLite-backed persistence.
//!
//! Business layers depend on the repository **traits**, never on rusqlite
//! types directly. Errors surface as `mw_common::Error`.
//!
//! Constructor names are plain: `Sqlite*Repository::new(Arc<SqliteDatabase>)`
//! hands out a repository that shares one connection with the rest of the
//! workspace, so two repositories in one process see the same rows (and one
//! in-memory database is not silently duplicated).

pub mod blob_repo;
pub mod integrity_query;
pub mod migrations;
pub mod project_repo;
pub mod recovery_query;
pub mod recovery_repo;
pub mod repository;
pub mod sqlite;
pub mod taxonomy_repo;

pub use blob_repo::{BlobRepository, ReferenceObservationRepository, StorageStatusRepository};
pub use migrations::{Migration, migrate};
pub use project_repo::{
    SqliteProjectAssetRepository, SqliteProjectRepository, SqliteProjectRootRepository,
};
#[cfg(test)]
pub use project_repo::{row_to_project, row_to_root};
pub use recovery_repo::{RecoveryCandidateRepository, SqliteRecoveryCandidateRepository};
pub use repository::{
    AssetFilter, AssetRepository, AssetVersionRepository, ProjectAssetRepository,
    ProjectRepository, ProjectRootRepository,
};
pub use sqlite::{
    SqliteAssetRepository, SqliteAssetVersionRepository, SqliteBlobRepository, SqliteDatabase,
    SqliteStorageStatusRepository,
};
pub use taxonomy_repo::{
    CategoryRepository, SqliteCategoryRepository, SqliteTagRepository, TagRepository,
};
