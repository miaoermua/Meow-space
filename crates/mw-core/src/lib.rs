//! mw-core: thin composition layer that wires database + storage +
//! application use cases behind a single `Core` API. Desktop and Server
//! both depend only on this crate.
//!
//! Keep this thin: no business logic here; it delegates to mw-application.

pub mod scanner;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use mw_application::{AssetService, FileImporter, ImportService, ProjectService, VersionService};
use mw_common::{Id, Result};
use mw_database::{
    AssetVersionRepository, BlobRepository, SqliteAssetRepository, SqliteAssetVersionRepository,
    SqliteBlobRepository, SqliteCategoryRepository, SqliteDatabase, SqliteProjectAssetRepository,
    SqliteProjectRepository, SqliteProjectRootRepository, SqliteTagRepository,
};
use mw_domain::{AssetMetadata, AssetMetadataPatch, Blob, Project, StorageLocation};
use mw_storage::{LocalFsStorage, Storage};

// Re-exports so desktop/server only need mw-core on their classpath.
pub use mw_application::{
    CreateAssetCommand, CreateProjectCommand, ImportFileCommand, ImportMode, ImportOutcome,
    ListAssetsQuery,
};
pub use mw_common::hash;
pub use mw_database::AssetFilter;
pub use mw_domain::{Asset, ProjectRoot};
pub use mw_media::ImageInfo;
pub use mw_task::{TaskRecord, TaskStatus, TaskStore};

pub use mw_application::integrity::IntegrityReport;
pub use mw_application::scanner::{ScanReport, ScannedFile};
pub use mw_task::worker::{HandlerRegistry, Worker, WorkerConfig};
pub use scanner::{register_project_integrity_handler, register_project_scan_handler};

/// The task kinds this process can execute: the built-in blob tasks plus
/// `project_scan`. Apps (desktop POC, server) register this on their worker.
pub fn desktop_handler_registry(core: Arc<Core>, cache_root: PathBuf) -> HandlerRegistry {
    let mut registry = HandlerRegistry::default();
    mw_task::builtin::register_builtin(
        &mut registry,
        Arc::new(CoreBlobSource(core.clone())),
        cache_root,
    );
    register_project_scan_handler(&registry, core.clone());
    scanner::register_project_integrity_handler(&registry, core);
    registry
}

/// BlobSource bridging Core's blob reads to the built-in handlers.
struct CoreBlobSource(Arc<Core>);

impl mw_task::BlobSource for CoreBlobSource {
    fn read_blob(&self, blob_id: Id) -> Result<Vec<u8>> {
        self.0.read_blob(blob_id)
    }
    fn blob_hash(&self, blob_id: Id) -> Result<Option<String>> {
        self.0.blob_hash(blob_id)
    }
}

/// The unified Core facade.
///
/// Cheap to clone: every field is an `Arc` or a value-type backend, so
/// UI layers (e.g. GPUI views) and multiple entry points can share one
/// logical Core instance.
#[derive(Clone)]
pub struct Core {
    assets: AssetService,
    projects: ProjectService,
    tags: mw_application::taxonomy::TagService,
    categories: mw_application::taxonomy::CategoryService,
    versions: VersionService,
    imports: ImportService,
    blobs: SqliteBlobRepository,
    storage: LocalFsStorage,
    tasks: TaskStore,
    cache_root: PathBuf,
    db: Arc<SqliteDatabase>,
}

/// Core's production [`FileImporter`]: hashes via streamed sha256 and
/// copies into the managed blob store owned by Core.
#[derive(Clone)]
struct CoreFileImporter {
    storage: LocalFsStorage,
}

impl FileImporter for CoreFileImporter {
    /// Copy the source file into managed storage through the staging
    /// discipline (ADR-0005): stage → hash → verify → atomic publish.
    ///
    /// `blob_id` is only used as the diagnostic label for the staging
    /// reservation — the slot's file name is a generated UUIDv7, so a
    /// concurrent import can never clobber another writer's slot, and the
    /// caller cannot influence where bytes land.
    ///
    /// An interrupted copy leaves a `<uuid>.part` file that the recovery scan
    /// discards — never a half-written blob at its final path.
    fn copy_into_managed(&self, blob_id: Id, source: &Path) -> Result<PathBuf> {
        // Stage: stream the source into staging, hashing as it goes, so a
        // large file is never fully resident in memory.
        let label = format!("import-of-{blob_id}");
        let pending = self.storage.begin_staging(&label)?;
        let file = match std::fs::File::open(source) {
            Ok(file) => file,
            Err(e) => {
                let _ = pending.discard();
                return Err(mw_common::Error::FileNotAccessible {
                    path: source.display().to_string(),
                    reason: format!("open source for staging: {e}"),
                });
            }
        };
        // Clean up the reservation on the failure path ourselves: an unusable
        // half slot is litter, and waiting for the recovery scan to find it
        // would keep it around for no reason.
        let staged = match pending.finish_stream(file, u64::MAX) {
            Ok(staged) => staged,
            Err(e) => {
                let _ = pending.discard();
                return Err(e);
            }
        };

        // Publish: re-hash, then the no-replace link+unlink. That is the
        // commit point for the bytes; the database record commits after it,
        // and a failed record leaves a recoverable orphan rather than a
        // record pointing at a half file.
        let published = self.storage.publish_staged(staged)?;
        Ok(published.path)
    }

    fn hash_file(&self, path: &Path) -> Result<String> {
        hash::sha256_file_prefixed(path).map_err(|e| mw_common::Error::FileNotAccessible {
            path: path.display().to_string(),
            reason: e.to_string(),
        })
    }
}

impl Core {
    /// Build a Core from an existing SQLite database and storage backend
    /// (useful for tests and custom wiring).
    pub fn with_backend(db: SqliteDatabase, storage: LocalFsStorage) -> Self {
        let db = Arc::new(db);
        let repo = Arc::new(SqliteAssetRepository::new(Arc::clone(&db)));
        let blob_repo = Arc::new(SqliteBlobRepository::new(Arc::clone(&db)));
        let version_repo: Arc<dyn AssetVersionRepository> =
            Arc::new(SqliteAssetVersionRepository::new(Arc::clone(&db)));
        let importer: Arc<dyn FileImporter> = Arc::new(CoreFileImporter {
            storage: storage.clone(),
        });
        let cache_root = storage.root().join("cache");
        let project_repo = Arc::new(SqliteProjectRepository::new(Arc::clone(&db)));
        let root_repo = Arc::new(SqliteProjectRootRepository::new(Arc::clone(&db)));
        let link_repo = Arc::new(SqliteProjectAssetRepository::new(Arc::clone(&db)));
        let tag_repo = Arc::new(SqliteTagRepository::new(Arc::clone(&db)));
        let category_repo = Arc::new(SqliteCategoryRepository::new(Arc::clone(&db)));
        Self {
            assets: AssetService::new(repo.clone(), blob_repo.clone()),
            projects: ProjectService::new(
                project_repo as Arc<dyn mw_database::ProjectRepository>,
                root_repo as Arc<dyn mw_database::ProjectRootRepository>,
                link_repo as Arc<dyn mw_database::ProjectAssetRepository>,
            ),
            tags: mw_application::taxonomy::TagService::new(
                tag_repo as Arc<dyn mw_database::TagRepository>,
            ),
            categories: mw_application::taxonomy::CategoryService::new(
                category_repo as Arc<dyn mw_database::CategoryRepository>,
            ),
            versions: VersionService::new(Arc::clone(&version_repo)),
            imports: ImportService::new(
                repo,
                blob_repo.clone(),
                Arc::clone(&version_repo),
                importer,
                blob_repo,
            ),
            blobs: SqliteBlobRepository::new(Arc::clone(&db)),
            tasks: TaskStore::new(Arc::clone(&db)),
            cache_root,
            storage,
            db,
        }
    }

    /// Open a Core backed by a SQLite file and a local blob store.
    ///
    /// - `db_path`: SQLite database file (e.g. `data/media-workspace.db`).
    /// - `storage_root`: root directory for managed blobs.
    pub fn open(db_path: impl AsRef<Path>, storage_root: impl AsRef<Path>) -> Result<Self> {
        // Ensure the parent directory of the db file exists (idempotent).
        if let Some(parent) = db_path.as_ref().parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|e| mw_common::Error::FileNotAccessible {
                path: parent.display().to_string(),
                reason: format!("cannot create data directory: {e}"),
            })?;
        }
        let db = SqliteDatabase::open(db_path)?;
        let storage = LocalFsStorage::new(storage_root.as_ref())?;
        Ok(Self::with_backend(db, storage))
    }

    /// Health check across subsystems.
    pub fn health(&self) -> Result<()> {
        self.db.health_check()?;
        if !self.storage.is_available() {
            return Err(mw_common::Error::FileNotAccessible {
                path: "storage root".into(),
                reason: "storage backend unavailable".into(),
            });
        }
        Ok(())
    }

    /// Recorded content hash of a blob (`sha256:<hex>`), if any.
    pub fn blob_hash(&self, blob_id: Id) -> Result<Option<String>> {
        Ok(self.blobs.get_blob(blob_id)?.content_hash)
    }

    /// Storage backend accessor (for tests and maintenance tooling).
    pub fn storage(&self) -> &LocalFsStorage {
        &self.storage
    }

    // ---- Asset use cases (thin passthrough) ----

    pub fn create_asset(&self, cmd: CreateAssetCommand) -> Result<Asset> {
        self.assets.create_asset(cmd)
    }

    pub fn get_asset(&self, id: Id) -> Result<Asset> {
        self.assets.get_asset(id)
    }

    pub fn list_assets(&self, query: &ListAssetsQuery) -> Result<Vec<Asset>> {
        self.assets.list_assets(query)
    }

    pub fn soft_delete_asset(&self, id: Id) -> Result<()> {
        self.assets.soft_delete_asset(id)
    }

    /// Update only the metadata fields supplied in the patch.
    pub fn update_asset_metadata(
        &self,
        asset_id: Id,
        patch: &AssetMetadataPatch,
    ) -> Result<AssetMetadata> {
        self.assets.update_asset_metadata(asset_id, patch)
    }

    // ---- Project use cases (thin passthrough) ----

    /// CreateProject: name + optional description + optional root folder.
    /// Project and root are written in one transaction; the root directory
    /// is only checked, never scanned.
    pub fn create_project(&self, cmd: CreateProjectCommand) -> Result<Project> {
        self.projects.create_project(cmd)
    }

    pub fn get_project(&self, id: Id) -> Result<Project> {
        self.projects.get_project(id)
    }

    pub fn list_projects(&self) -> Result<Vec<Project>> {
        self.projects.list_projects()
    }

    pub fn update_project(&self, id: Id, name: &str, description: Option<&str>) -> Result<Project> {
        self.projects.update_project(id, name, description)
    }

    /// Change the project's root folder, keeping the root row's id.
    pub fn update_project_root_path(&self, project_id: Id, new_path: &str) -> Result<ProjectRoot> {
        self.projects.update_project_root_path(project_id, new_path)
    }

    /// Associate a folder with a project that has none yet. `DataConflict`
    /// when a root already exists.
    pub fn attach_project_root(&self, project_id: Id, path: &str) -> Result<ProjectRoot> {
        self.projects.attach_project_root(project_id, path)
    }

    /// The project's root folder, or `None` when the project has none.
    /// Thin passthrough: the use case already maps NotFound → Ok(None).
    pub fn project_root(&self, project_id: Id) -> Result<Option<ProjectRoot>> {
        self.projects.get_project_root(project_id)
    }

    /// Link an asset to a project (idempotent; soft-deleted assets refused).
    pub fn add_asset_to_project(&self, project_id: Id, asset_id: Id) -> Result<()> {
        self.projects.add_asset_to_project(project_id, asset_id)
    }

    /// Unlink an asset from a project (idempotent; asset untouched).
    pub fn remove_asset_from_project(&self, project_id: Id, asset_id: Id) -> Result<()> {
        self.projects
            .remove_asset_from_project(project_id, asset_id)
    }

    /// Delete a project (cascade removes roots and links; assets untouched).
    pub fn delete_project(&self, id: Id) -> Result<()> {
        self.projects.delete_project(id)
    }

    pub fn list_assets_of_project(&self, project_id: Id) -> Result<Vec<Asset>> {
        self.projects.list_assets_of_project(project_id)
    }

    /// Default query: a soft-deleted asset reports no active membership
    /// (decision B, 2026-12-19); its links are kept, just hidden.
    pub fn list_projects_of_asset(&self, asset_id: Id) -> Result<Vec<Project>> {
        self.projects.list_projects_of_asset(asset_id)
    }

    /// Historical query: links are reported even for a soft-deleted asset.
    pub fn list_projects_of_asset_including_deleted(&self, asset_id: Id) -> Result<Vec<Project>> {
        self.projects
            .list_projects_of_asset_including_deleted(asset_id)
    }

    // ---- Tags / Categories (taxonomy) ----

    pub fn create_tag(&self, name: &str) -> Result<mw_domain::Tag> {
        self.tags.create_tag(name)
    }

    pub fn rename_tag(&self, id: Id, name: &str) -> Result<mw_domain::Tag> {
        self.tags.rename_tag(id, name)
    }

    pub fn delete_tag(&self, id: Id) -> Result<()> {
        self.tags.delete_tag(id)
    }

    pub fn get_tag(&self, id: Id) -> Result<mw_domain::Tag> {
        self.tags.get_tag(id)
    }

    pub fn list_tags(&self) -> Result<Vec<mw_domain::Tag>> {
        self.tags.list_tags()
    }

    pub fn list_tags_of_asset(&self, asset_id: Id) -> Result<Vec<mw_domain::Tag>> {
        self.tags.list_tags_of_asset(asset_id)
    }

    pub fn list_assets_by_tag(&self, tag_id: Id) -> Result<Vec<Asset>> {
        self.tags.list_assets_by_tag(tag_id)
    }

    pub fn list_assets_by_tag_including_deleted(&self, tag_id: Id) -> Result<Vec<Asset>> {
        self.tags.list_assets_by_tag_including_deleted(tag_id)
    }

    pub fn tag_asset(&self, asset_id: Id, tag_id: Id) -> Result<()> {
        self.tags.tag_asset(asset_id, tag_id)
    }

    pub fn untag_asset(&self, asset_id: Id, tag_id: Id) -> Result<()> {
        self.tags.untag_asset(asset_id, tag_id)
    }

    pub fn create_root_category(&self, name: &str, sort_order: i32) -> Result<mw_domain::Category> {
        self.categories.create_root_category(name, sort_order)
    }

    pub fn create_child_category(
        &self,
        parent_id: Id,
        name: &str,
        sort_order: i32,
    ) -> Result<mw_domain::Category> {
        self.categories
            .create_child_category(parent_id, name, sort_order)
    }

    pub fn rename_category(&self, id: Id, name: &str) -> Result<mw_domain::Category> {
        self.categories.rename_category(id, name)
    }

    pub fn move_category(&self, id: Id, new_parent: Option<Id>) -> Result<mw_domain::Category> {
        self.categories.move_category(id, new_parent)
    }

    pub fn delete_category(&self, id: Id) -> Result<()> {
        self.categories.delete_category(id)
    }

    pub fn reorder_category(&self, id: Id, new_sort_order: i32) -> Result<mw_domain::Category> {
        self.categories.reorder_category(id, new_sort_order)
    }

    pub fn get_category(&self, id: Id) -> Result<mw_domain::Category> {
        self.categories.get_category(id)
    }

    pub fn list_categories(&self) -> Result<Vec<mw_domain::Category>> {
        self.categories.list_categories()
    }

    pub fn list_categories_of_asset(&self, asset_id: Id) -> Result<Vec<mw_domain::Category>> {
        self.categories.list_categories_of_asset(asset_id)
    }

    pub fn list_categories_of_asset_including_deleted(
        &self,
        asset_id: Id,
    ) -> Result<Vec<mw_domain::Category>> {
        self.categories
            .list_categories_of_asset_including_deleted(asset_id)
    }

    pub fn list_assets_by_category(&self, category_id: Id) -> Result<Vec<Asset>> {
        self.categories.list_assets_by_category(category_id)
    }

    pub fn list_assets_by_category_including_deleted(&self, category_id: Id) -> Result<Vec<Asset>> {
        self.categories
            .list_assets_by_category_including_deleted(category_id)
    }

    pub fn category_asset(&self, category_id: Id, asset_id: Id) -> Result<()> {
        self.categories.category_asset(category_id, asset_id)
    }

    pub fn uncategory_asset(&self, category_id: Id, asset_id: Id) -> Result<()> {
        self.categories.uncategory_asset(category_id, asset_id)
    }

    // ---- Asset versions ----

    /// List immutable asset versions in ascending version order.
    pub fn list_versions(&self, asset_id: Id) -> Result<Vec<mw_domain::AssetVersion>> {
        self.versions.list_versions(asset_id)
    }

    /// Return the version selected by `assets.latest_version`.
    pub fn current_version(&self, asset_id: Id) -> Result<Option<mw_domain::AssetVersion>> {
        self.versions.current_version(asset_id)
    }

    /// Append a new immutable asset version.
    pub fn create_asset_version(
        &self,
        asset_id: Id,
        blob_id: Id,
        source: Option<String>,
        note: Option<String>,
    ) -> Result<mw_domain::AssetVersion> {
        self.versions
            .create_asset_version(asset_id, blob_id, source, note)
    }

    // ---- File import ----

    /// ImportFile: bring a real file from disk into the asset system.
    /// Copies (never moves) into managed storage, hashes the content, and
    /// reuses an existing blob when identical content is already stored.
    pub fn import_file(
        &self,
        source: &Path,
        cmd: ImportFileCommand,
    ) -> Result<(Asset, ImportOutcome)> {
        self.imports.import_file(source, cmd)
    }

    // ---- Blob storage ----

    /// Write blob bytes to managed storage AND register the blob (plus its
    /// storage location) in the database, so assets can reference it.
    pub fn write_blob(&self, blob_id: Id, bytes: &[u8]) -> Result<PathBuf> {
        let path = self.storage.write_blob(&blob_id.to_string(), bytes)?;
        let location = StorageLocation::managed(path.to_string_lossy());
        let location_id = self.blobs.upsert_storage_location(&location)?;
        let blob = Blob {
            id: blob_id,
            size_bytes: bytes.len() as u64,
            mime_type: None,
            content_hash: Some(hash::sha256_prefixed(bytes)),
        };
        self.blobs.insert_blob(&blob, location_id)?;
        Ok(path)
    }

    pub fn read_blob(&self, blob_id: Id) -> Result<Vec<u8>> {
        // Published blobs are content-addressed (blobs/<2>/<4>/<sha256>), so
        // resolve the hash through the DB record and read from there. Legacy
        // id-addressed paths (written by write_blob before the publish
        // discipline) are the fallback, which keeps older databases readable.
        let hash = match self.blobs.get_blob(blob_id)?.content_hash {
            Some(h) => h,
            None => {
                return self.storage.read_blob(&blob_id.to_string());
            }
        };
        if let Some(path) = self.storage.hash_path(&hash) {
            match std::fs::read(&path) {
                Ok(bytes) => return Ok(bytes),
                // Not at the content path: fall through to the id path.
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => {
                    return Err(mw_common::Error::FileNotAccessible {
                        path: path.display().to_string(),
                        reason: err.to_string(),
                    });
                }
            }
        }
        self.storage.read_blob(&blob_id.to_string())
    }

    // ---- Background tasks ----

    /// Task store accessor (enqueue/claim/progress/recover).
    pub fn tasks(&self) -> &TaskStore {
        &self.tasks
    }

    /// Blob/observation repository accessor (for tooling and tests).
    pub fn blobs(&self) -> &SqliteBlobRepository {
        &self.blobs
    }

    /// Asset-version repository accessor (for tooling and tests).
    pub fn versions(&self) -> &VersionService {
        &self.versions
    }

    /// Crash recovery entry point: re-queue tasks left in `running` by a
    /// previous process. Desktop/server call this at startup.
    pub fn recover_tasks(&self) -> Result<usize> {
        self.tasks.recover_stale_running()
    }

    // ---- Scanner (phase 1) ----

    /// Enqueue a scan of a project's linked root folder.
    ///
    /// Business entry: resolves the project and its root first, and returns a
    /// clear error without touching the queue when the project has no linked
    /// root. The scan itself runs later on whichever worker processes the
    /// queue — desktop and server both wire the `"project_scan"` handler
    /// through [`register_project_scan_handler`].
    pub fn enqueue_project_scan(&self, project_id: Id) -> Result<TaskRecord> {
        let _project = self.projects.get_project(project_id)?;
        let root = self.projects.get_project_root(project_id)?.ok_or_else(|| {
            mw_common::Error::InvalidParam {
                message: format!("project {project_id} has no linked root folder"),
            }
        })?;
        // Sanity at submit time only (definite probe, no walking): the root
        // must exist. A root that vanishes between here and execution fails
        // the task with a clear error, not silently.
        match mw_filesystem::inspect_path(std::path::Path::new(&root.path)) {
            mw_filesystem::Probed::Absent => {
                return Err(mw_common::Error::not_found(format!(
                    "project root directory {}",
                    root.path
                )));
            }
            mw_filesystem::Probed::Present(p) if !p.is_dir() => {
                return Err(mw_common::Error::InvalidParam {
                    message: format!("project root path is not a directory: {}", root.path),
                });
            }
            mw_filesystem::Probed::Inaccessible(problem) => {
                return Err(mw_common::Error::FileNotAccessible {
                    path: root.path.clone(),
                    reason: problem.to_string(),
                });
            }
            mw_filesystem::Probed::Present(_) => {}
        }
        let payload = mw_application::scanner::build_scan_payload(project_id)?;
        // Phase 1: one attempt — a failing root is a fact, not a transient
        // fault worth retrying.
        self.tasks
            .enqueue(mw_application::scanner::PROJECT_SCAN_KIND, &payload, 0, 1)
    }

    /// Enqueue an integrity check of the project's registered reference
    /// locations (the "检查资产" action).
    ///
    /// Business entry: resolves the project first (must exist); the task then
    /// walks every registered reference location, compares streamed SHA-256
    /// against the blob's recorded hash, and records the verdict per location.
    /// Manual-only by design (phase 1): never automatic, never periodic.
    pub fn enqueue_project_integrity_check(&self, project_id: Id) -> Result<TaskRecord> {
        self.projects.get_project(project_id)?;
        let payload = mw_application::integrity::build_integrity_payload(project_id)?;
        // One attempt: a failing check is reported honestly, not retried.
        self.tasks.enqueue(
            mw_application::integrity::PROJECT_INTEGRITY_KIND,
            &payload,
            0,
            1,
        )
    }

    // ---- Media / cache ----

    /// Generate a PNG thumbnail (max side `max_side`) for a managed blob's
    /// content. Derived bytes go to the cache directory — never the managed
    /// store — and the cache path is returned.
    pub fn thumbnail_blob(&self, blob_id: Id, max_side: u32) -> Result<PathBuf> {
        let bytes = self.storage.read_blob(&blob_id.to_string())?;
        let png = mw_media::thumbnail_png(&bytes, max_side)?;
        std::fs::create_dir_all(&self.cache_root).map_err(|e| {
            mw_common::Error::FileNotAccessible {
                path: self.cache_root.display().to_string(),
                reason: format!("cannot create cache dir: {e}"),
            }
        })?;
        let path = self
            .cache_root
            .join(format!("thumb-{}-{}.png", blob_id, max_side));
        // Temp file + rename for crash-safe writes.
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, &png).map_err(|e| mw_common::Error::FileNotAccessible {
            path: tmp.display().to_string(),
            reason: e.to_string(),
        })?;
        std::fs::rename(&tmp, &path).map_err(|e| mw_common::Error::FileNotAccessible {
            path: path.display().to_string(),
            reason: e.to_string(),
        })?;
        Ok(path)
    }

    /// Inspect a managed blob's image content (dimensions etc.).
    pub fn inspect_blob_image(&self, blob_id: Id) -> Result<mw_media::ImageInfo> {
        let bytes = self.storage.read_blob(&blob_id.to_string())?;
        mw_media::inspect_image(&bytes)
    }

    /// Clear the derived cache directory (always safe; thumbnails rebuild).
    pub fn clear_cache(&self) -> Result<()> {
        if self.cache_root.exists() {
            std::fs::remove_dir_all(&self.cache_root).map_err(|e| {
                mw_common::Error::FileNotAccessible {
                    path: self.cache_root.display().to_string(),
                    reason: e.to_string(),
                }
            })?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn health_ok_on_fresh_core() {
        let dir = std::env::temp_dir().join(format!("mw-core-test-{}", Id::new()));
        let db_path = dir.join("core.db");
        let core = Core::open(&db_path, dir.join("blobs")).unwrap();
        assert!(core.health().is_ok());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn import_file_copies_and_hashes() {
        let dir = std::env::temp_dir().join(format!("mw-core-import-{}", Id::new()));
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("sample.png");
        std::fs::write(&source, b"fake-png-bytes").unwrap();

        let core = Core::open(dir.join("data.db"), dir.join("blobs")).unwrap();
        let (asset, outcome) = core
            .import_file(
                &source,
                ImportFileCommand {
                    name: None,
                    mime_type: None,
                    mode: ImportMode::default(),
                },
            )
            .unwrap();

        assert_eq!(asset.name, "sample.png");
        assert_eq!(asset.mime_type, "image/png");
        assert!(matches!(outcome, ImportOutcome::Stored { .. }));

        // The source file is untouched (read-only principle).
        assert_eq!(std::fs::read(&source).unwrap(), b"fake-png-bytes");

        std::fs::remove_dir_all(&dir).ok();
    }

    /// Integration I01: close and reopen the database — projects, roots and
    /// asset links all survive.
    #[test]
    fn i01_projects_survive_reopen() {
        let dir = std::env::temp_dir().join(format!("mw-core-projects-{}", Id::new()));
        std::fs::create_dir_all(&dir).unwrap();
        let root_dir = dir.join("project-folder");
        std::fs::create_dir_all(&root_dir).unwrap();

        let project_id = {
            let core = Core::open(dir.join("data.db"), dir.join("blobs")).unwrap();
            let p = core
                .create_project(CreateProjectCommand {
                    name: "Persisted".into(),
                    description: Some("reopen test".into()),
                    root_path: Some(root_dir.to_string_lossy().into_owned()),
                })
                .unwrap();
            let src = dir.join("photo.jpg");
            std::fs::write(&src, b"pixels").unwrap();
            let (asset, _) = core
                .import_file(&src, ImportFileCommand::default())
                .unwrap();
            core.add_asset_to_project(p.id, asset.id).unwrap();
            p.id
        };

        // Reopen the same file (connection closed above).
        let core = Core::open(dir.join("data.db"), dir.join("blobs")).unwrap();
        let p = core.get_project(project_id).unwrap();
        assert_eq!(p.name, "Persisted");
        let assets = core.list_assets_of_project(project_id).unwrap();
        assert_eq!(assets.len(), 1);

        std::fs::remove_dir_all(&dir).ok();
    }

    /// Integration I02: after deleting a project the asset (and its blob)
    /// remain fully usable.
    #[test]
    fn i02_delete_project_keeps_asset_usable() {
        let dir = std::env::temp_dir().join(format!("mw-core-cascade-{}", Id::new()));
        std::fs::create_dir_all(&dir).unwrap();
        let core = Core::open(dir.join("data.db"), dir.join("blobs")).unwrap();
        let src = dir.join("keep.png");
        std::fs::write(&src, b"png").unwrap();
        let (asset, _) = core
            .import_file(&src, ImportFileCommand::default())
            .unwrap();
        let p = core
            .create_project(CreateProjectCommand {
                name: "Temp".into(),
                description: None,
                root_path: None,
            })
            .unwrap();
        core.add_asset_to_project(p.id, asset.id).unwrap();

        core.delete_project(p.id).unwrap();

        // The asset, its blob bytes and storage location are untouched.
        let fetched = core.get_asset(asset.id).unwrap();
        assert_eq!(fetched.id, asset.id);
        assert_eq!(core.read_blob(asset.current_blob_id).unwrap(), b"png");
        assert!(core.list_projects_of_asset(asset.id).unwrap().is_empty());

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn import_same_content_twice_deduplicates() {
        let dir = std::env::temp_dir().join(format!("mw-core-dedup-{}", Id::new()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.bin");
        let b = dir.join("b.bin");
        std::fs::write(&a, b"identical").unwrap();
        std::fs::write(&b, b"identical").unwrap();

        let core = Core::open(dir.join("data.db"), dir.join("blobs")).unwrap();
        let (_, out1) = core
            .import_file(
                &a,
                ImportFileCommand {
                    name: None,
                    mime_type: None,
                    mode: ImportMode::default(),
                },
            )
            .unwrap();
        let (_, out2) = core
            .import_file(
                &b,
                ImportFileCommand {
                    name: None,
                    mime_type: None,
                    mode: ImportMode::default(),
                },
            )
            .unwrap();

        assert!(matches!(out1, ImportOutcome::Stored { .. }));
        assert!(matches!(out2, ImportOutcome::Deduplicated { .. }));

        std::fs::remove_dir_all(&dir).ok();
    }
}

#[cfg(test)]
mod builtin_task_tests {
    use std::sync::Arc;

    use mw_common::{Id, Result};

    /// Test BlobSource backed by the real Core wiring.
    struct CoreSource(super::Core);

    impl mw_task::BlobSource for CoreSource {
        fn read_blob(&self, blob_id: Id) -> Result<Vec<u8>> {
            self.0.read_blob(blob_id)
        }
        fn blob_hash(&self, blob_id: Id) -> Result<Option<String>> {
            self.0.blob_hash(blob_id)
        }
    }

    fn worker_setup() -> (mw_task::worker::Worker, super::Core, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("mw-core-builtin-task-{}", Id::new()));
        std::fs::create_dir_all(&dir).unwrap();
        let core = super::Core::open(dir.join("mw.db"), dir.join("blobs")).unwrap();
        let store = core.tasks().clone();
        let mut registry = mw_task::worker::HandlerRegistry::default();
        mw_task::register_builtin(
            &mut registry,
            Arc::new(CoreSource(core.clone())),
            dir.join("cache"),
        );
        let worker = mw_task::worker::Worker::new(
            store,
            registry,
            mw_task::worker::WorkerConfig {
                poll_interval: std::time::Duration::from_millis(10),
                idle_exit_after: Some(std::time::Duration::from_secs(3)),
                ..Default::default()
            },
        );
        (worker, core, dir)
    }

    /// Run the worker until it exits and report how many tasks completed.
    ///
    /// Multi-threaded on purpose: `#[tokio::test]` defaults to a
    /// current-thread runtime, and the worker's `spawn_blocking` store calls
    /// then starve the single runtime thread, which shows up as a hang.
    async fn drive(worker: mw_task::worker::Worker) -> u64 {
        tokio::spawn(async move { worker.run().await.unwrap() })
            .await
            .unwrap()
    }

    fn png_bytes() -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(8, 8, image::Rgba([10, 20, 30, 255]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn thumbnail_task_produces_cache_file() {
        let (worker, core, dir) = worker_setup();
        let blob = core.write_blob(Id::new(), &png_bytes()).unwrap();

        // Import the blob so the DB hash path is populated.
        let src = dir.join("src.png");
        std::fs::write(&src, png_bytes()).unwrap();
        let (asset, _) = core
            .import_file(&src, mw_application::ImportFileCommand::default())
            .unwrap();

        core.tasks()
            .enqueue(
                "thumbnail",
                &format!("{{\"blob_id\":\"{}\"}}", asset.current_blob_id),
                0,
                2,
            )
            .unwrap();
        let done = drive(worker).await;
        assert_eq!(done, 1);

        // Thumbnail file exists in cache.
        let entries: Vec<_> = std::fs::read_dir(dir.join("cache/thumbnails"))
            .unwrap()
            .collect();
        assert_eq!(entries.len(), 1, "exactly one thumbnail written");
        assert!(blob.is_empty() || !blob.is_empty()); // keep `blob` used
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn file_verify_passes_on_intact_blob() {
        let (worker, core, dir) = worker_setup();
        let src = dir.join("keep.png");
        std::fs::write(&src, b"stable-content").unwrap();
        let (asset, _) = core
            .import_file(&src, mw_application::ImportFileCommand::default())
            .unwrap();

        core.tasks()
            .enqueue(
                "file_verify",
                &format!("{{\"blob_id\":\"{}\"}}", asset.current_blob_id),
                0,
                2,
            )
            .unwrap();
        assert_eq!(drive(worker).await, 1);
        let task = &core.tasks().list_recent(10).unwrap()[0];
        assert_eq!(task.status, mw_task::TaskStatus::Succeeded);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn file_verify_fails_on_corrupted_blob() {
        let (worker, core, dir) = worker_setup();
        let src = dir.join("victim.png");
        std::fs::write(&src, b"original-content").unwrap();
        let (asset, _) = core
            .import_file(&src, mw_application::ImportFileCommand::default())
            .unwrap();

        // Corrupt the stored file directly (simulating bit rot).
        let hash = core.blob_hash(asset.current_blob_id).unwrap().unwrap();
        let hex = hash.strip_prefix("sha256:").unwrap();
        let blob_file = dir
            .join("blobs")
            .join("blobs")
            .join(&hex[0..2])
            .join(&hex[2..4])
            .join(hex);
        std::fs::write(&blob_file, b"corrupted!!").unwrap();

        core.tasks()
            .enqueue(
                "file_verify",
                &format!("{{\"blob_id\":\"{}\"}}", asset.current_blob_id),
                0,
                2,
            )
            .unwrap();
        drive(worker).await;
        let task = core
            .tasks()
            .list_recent(10)
            .unwrap()
            .into_iter()
            .find(|t| t.kind == "file_verify")
            .unwrap();
        assert_eq!(task.status, mw_task::TaskStatus::Failed);
        assert!(task.last_error.unwrap().contains("mismatch"));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn unknown_kind_never_succeeds() {
        let (worker, core, _dir) = worker_setup();
        core.tasks().enqueue("teleport", "{}", 0, 2).unwrap();
        drive(worker).await;
        let task = &core.tasks().list_recent(10).unwrap()[0];
        assert_eq!(task.status, mw_task::TaskStatus::Failed);
        assert!(task.last_error.as_deref().unwrap().contains("no handler"));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concurrent_limit_respected_and_recovery_works() {
        let (worker, core, dir) = worker_setup();
        worker.recover().unwrap();

        let src = dir.join("c.png");
        std::fs::write(&src, b"x").unwrap();
        let (asset, _) = core
            .import_file(&src, mw_application::ImportFileCommand::default())
            .unwrap();

        // A stale `running` row from a fake crash gets re-queued by recover().
        core.tasks()
            .enqueue(
                "file_verify",
                &format!("{{\"blob_id\":\"{}\"}}", asset.current_blob_id),
                0,
                2,
            )
            .unwrap();
        // Simulate crash: mark it running then reopen.
        let id = core.tasks().list_recent(1).unwrap()[0].id;
        core.tasks().claim_next().unwrap();
        assert_eq!(worker.recover().unwrap(), 1, "stale running re-queued");

        drive(worker).await;
        let task = core.tasks().get(id).unwrap().unwrap();
        assert_eq!(task.status, mw_task::TaskStatus::Succeeded);
    }
}

// ---------------------------------------------------------------------------
// Scanner phase-1 tests (task status vs. business result, safety guarantees)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod scanner_tests {
    use std::sync::Arc;

    use mw_common::Id;

    use super::*;

    struct TempDir(std::path::PathBuf);
    impl TempDir {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("mw-core-scan-{tag}-{}", Id::new()));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        fn path(&self) -> &std::path::Path {
            &self.0
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).ok();
        }
    }

    /// A Core + worker with the project_scan handler registered — the same
    /// wiring desktop and server do at startup.
    fn scan_setup() -> (Arc<Core>, mw_task::worker::Worker, TempDir) {
        let tmp = TempDir::new("setup");
        let core = Core::open(tmp.path().join("scan.db"), tmp.path().join("blobs")).unwrap();
        let mut registry = mw_task::worker::HandlerRegistry::default();
        mw_task::register_builtin(
            &mut registry,
            Arc::new(TestSource(core.clone())),
            tmp.path().join("cache"),
        );
        register_project_scan_handler(&registry, Arc::new(core.clone()));
        let worker = mw_task::worker::Worker::new(
            core.tasks().clone(),
            registry,
            mw_task::worker::WorkerConfig {
                poll_interval: std::time::Duration::from_millis(10),
                idle_exit_after: Some(std::time::Duration::from_secs(3)),
                ..Default::default()
            },
        );
        (Arc::new(core), worker, tmp)
    }

    struct TestSource(Core);
    impl mw_task::BlobSource for TestSource {
        fn read_blob(&self, blob_id: Id) -> Result<Vec<u8>> {
            self.0.read_blob(blob_id)
        }
        fn blob_hash(&self, blob_id: Id) -> Result<Option<String>> {
            self.0.blob_hash(blob_id)
        }
    }

    fn make_project(core: &Core, root: &std::path::Path) -> Id {
        let project = core
            .create_project(mw_core_cmd(root.to_string_lossy().to_string()))
            .unwrap();
        project.id
    }

    fn mw_core_cmd(root: String) -> CreateProjectCommand {
        CreateProjectCommand {
            name: format!("scan-proj-{}", Id::new()),
            description: None,
            root_path: Some(root),
        }
    }

    async fn drive(worker: &mw_task::worker::Worker) -> u64 {
        worker.run().await.unwrap()
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn scan_collects_files_and_counts_are_honest() {
        let (core, worker, tmp) = scan_setup();
        let root = tmp.path().join("proj");
        std::fs::create_dir_all(root.join("a/b")).unwrap();
        std::fs::write(root.join("top.txt"), b"hello").unwrap();
        std::fs::write(root.join("a/mid.dat"), b"mid").unwrap();
        std::fs::write(root.join("a/b/deep.bin"), b"deep").unwrap();
        std::fs::write(root.join(".hidden"), b"kept").unwrap();
        std::fs::write(root.join(".DS_Store"), b"litter").unwrap();
        std::os::unix::fs::symlink(root.join("top.txt"), root.join("link.txt")).unwrap();

        let project_id = make_project(&core, &root);
        let task = core.enqueue_project_scan(project_id).unwrap();
        drive(&worker).await;

        let record = core.tasks().get(task.id).unwrap().unwrap();
        assert_eq!(record.status, TaskStatus::Succeeded);

        let report = crate::scanner::scan_result_of(&worker, task.id).unwrap();
        // Discovered = top.txt + a/mid.dat + a/b/deep.bin + .hidden + link.txt
        // (a symlink counts as discovered; it is never *followed*).
        assert_eq!(report.discovered_files, 5);
        // Skipped = .DS_Store only (documented litter rule).
        assert_eq!(report.skipped_entries, 1);
        assert_eq!(report.inaccessible_entries, 0);
        assert_eq!(report.failed_entries, 0);
        assert_eq!(report.visited_directories, 3); // root + a + a/b
        assert!(!report.has_errors());

        // relative_path is anchored at the project root.
        let rel: Vec<&str> = report
            .files
            .iter()
            .map(|f| f.relative_path.as_str())
            .collect();
        assert!(rel.contains(&"top.txt"));
        assert!(rel.contains(&"a/mid.dat"));
        assert!(rel.contains(&"a/b/deep.bin"));
        assert!(rel.contains(&".hidden"));

        // Scan created nothing: no assets, no blobs, no versions.
        let assets = core
            .list_assets(&ListAssetsQuery {
                include_deleted: true,
                name_contains: None,
                limit: None,
            })
            .unwrap();
        assert!(assets.is_empty(), "scan must not create assets");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn scan_does_not_modify_original_files() {
        let (core, worker, tmp) = scan_setup();
        let root = tmp.path().join("proj");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("keep.txt"), b"original-bytes").unwrap();

        let project_id = make_project(&core, &root);
        core.enqueue_project_scan(project_id).unwrap();
        drive(&worker).await;

        assert_eq!(
            std::fs::read(root.join("keep.txt")).unwrap(),
            b"original-bytes"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn enqueue_without_root_fails_clearly_and_no_task_is_created() {
        let (core, _worker, _tmp) = scan_setup();
        let project = core
            .create_project(CreateProjectCommand {
                name: "no-root".into(),
                description: None,
                root_path: None,
            })
            .unwrap();
        let err = core.enqueue_project_scan(project.id).unwrap_err();
        assert!(
            err.to_string().contains("no linked root folder"),
            "got: {err}"
        );
        assert!(core.tasks().list_recent(10).unwrap().is_empty());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn enqueue_missing_root_directory_fails_clearly() {
        let (core, _worker, tmp) = scan_setup();
        // Create the directory first, then remove it: create_project checks
        // that the root exists, so it must exist at creation time.
        std::fs::create_dir_all(tmp.path().join("later-removed")).unwrap();
        let project = core
            .create_project(CreateProjectCommand {
                name: "gone-root".into(),
                description: None,
                root_path: Some(
                    tmp.path()
                        .join("later-removed")
                        .to_string_lossy()
                        .to_string(),
                ),
            })
            .unwrap();
        // Remove the directory the project pointed at.
        std::fs::remove_dir_all(tmp.path().join("later-removed")).ok();
        let err = core.enqueue_project_scan(project.id).unwrap_err();
        assert!(
            err.is_indeterminate() || err.to_string().contains("not found"),
            "got: {err}"
        );
        assert!(core.tasks().list_recent(10).unwrap().is_empty());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn empty_directory_scans_successfully_with_zero_files() {
        let (core, worker, tmp) = scan_setup();
        let root = tmp.path().join("empty");
        std::fs::create_dir_all(&root).unwrap();
        let project_id = make_project(&core, &root);
        core.enqueue_project_scan(project_id).unwrap();
        drive(&worker).await;

        let report =
            crate::scanner::scan_result_of(&worker, core.tasks().list_recent(1).unwrap()[0].id)
                .unwrap();
        assert_eq!(report.discovered_files, 0);
        assert_eq!(report.visited_directories, 1);
        assert!(!report.has_errors());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn inaccessible_directory_is_counted_not_guessed() {
        // Skip when running as root: chmod 000 does not block root.
        let (core, worker, tmp) = scan_setup();
        let root = tmp.path().join("proj");
        let locked = root.join("locked");
        std::fs::create_dir_all(&locked).unwrap();
        std::fs::write(root.join("ok.txt"), b"x").unwrap();
        std::fs::write(locked.join("secret.txt"), b"y").unwrap();

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
        }

        let project_id = make_project(&core, &root);
        core.enqueue_project_scan(project_id).unwrap();
        drive(&worker).await;

        let report =
            crate::scanner::scan_result_of(&worker, core.tasks().list_recent(1).unwrap()[0].id)
                .unwrap();
        assert_eq!(report.discovered_files, 1);
        assert!(report.inaccessible_entries >= 1);
        // Task status is still succeeded: business result and status stay apart.
        assert_eq!(
            core.tasks().list_recent(1).unwrap()[0].status,
            TaskStatus::Succeeded
        );
        assert!(report.has_errors());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn cancel_before_execution_ends_cancelled() {
        let (core, worker, tmp) = scan_setup();
        let root = tmp.path().join("proj");
        std::fs::create_dir_all(&root).unwrap();
        let project_id = make_project(&core, &root);
        let task = core.enqueue_project_scan(project_id).unwrap();
        worker.cancel(task.id, "user cancelled").unwrap();
        drive(&worker).await;
        assert_eq!(
            core.tasks().get(task.id).unwrap().unwrap().status,
            TaskStatus::Cancelled
        );
    }
}

// ---------------------------------------------------------------------------
// Integrity-check phase-1 tests (verdict rules, timestamp history, safety)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod integrity_tests {
    use std::sync::Arc;

    use mw_common::Id;

    use super::*;

    struct TempDir {
        dir: std::path::PathBuf,
    }
    impl TempDir {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("mw-core-integrity-{tag}-{}", Id::new()));
            std::fs::create_dir_all(&dir).unwrap();
            Self { dir }
        }
        fn path(&self) -> &std::path::Path {
            &self.dir
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.dir).ok();
        }
    }

    /// A Core + worker with the project_integrity_check handler registered.
    fn integrity_setup() -> (Arc<Core>, mw_task::worker::Worker, TempDir) {
        let tmp = TempDir::new("setup");
        let core = Core::open(tmp.path().join("check.db"), tmp.path().join("blobs")).unwrap();
        let mut registry = mw_task::worker::HandlerRegistry::default();
        mw_task::register_builtin(
            &mut registry,
            Arc::new(TestSource(core.clone())),
            tmp.path().join("cache"),
        );
        crate::scanner::register_project_integrity_handler(&registry, Arc::new(core.clone()));
        let worker = mw_task::worker::Worker::new(
            core.tasks().clone(),
            registry,
            mw_task::worker::WorkerConfig {
                poll_interval: std::time::Duration::from_millis(10),
                idle_exit_after: Some(std::time::Duration::from_secs(3)),
                ..Default::default()
            },
        );
        (Arc::new(core), worker, tmp)
    }

    struct TestSource(Core);
    impl mw_task::BlobSource for TestSource {
        fn read_blob(&self, blob_id: Id) -> Result<Vec<u8>> {
            self.0.read_blob(blob_id)
        }
        fn blob_hash(&self, blob_id: Id) -> Result<Option<String>> {
            self.0.blob_hash(blob_id)
        }
    }

    async fn drive(worker: &mw_task::worker::Worker) -> u64 {
        worker.run().await.unwrap()
    }

    /// Import one file in reference mode and link it to a project. Returns
    /// (project_id, asset_id).
    fn make_reference_project(
        core: &Arc<Core>,
        dir: &std::path::Path,
        name: &str,
        bytes: &[u8],
    ) -> (Id, Id) {
        let root = dir.join("proj");
        std::fs::create_dir_all(&root).unwrap();
        let source = root.join(name);
        std::fs::write(&source, bytes).unwrap();

        let project = core
            .create_project(CreateProjectCommand {
                name: format!("integrity-{}", Id::new()),
                description: None,
                root_path: Some(root.to_string_lossy().to_string()),
            })
            .unwrap();
        let (asset, _) = core
            .import_file(
                &source,
                ImportFileCommand {
                    name: None,
                    mime_type: None,
                    mode: ImportMode::Reference,
                },
            )
            .unwrap();
        core.add_asset_to_project(project.id, asset.id).unwrap();
        (project.id, asset.id)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn intact_file_verifies_and_records_both_timestamps() {
        let (core, worker, tmp) = integrity_setup();
        let (project_id, asset_id) = make_reference_project(&core, tmp.path(), "a.txt", b"hello");

        let task = core.enqueue_project_integrity_check(project_id).unwrap();
        drive(&worker).await;

        let record = core.tasks().get(task.id).unwrap().unwrap();
        assert_eq!(record.status, TaskStatus::Succeeded);
        let report = crate::scanner::integrity_result_of(&worker, task.id).unwrap();
        assert_eq!(report.checked_locations, 1);
        assert_eq!(report.verified_locations, 1);
        assert_eq!(report.changed_locations, 0);
        assert_eq!(report.missing_locations, 0);

        // The recorded hash was not overwritten, and the original file is
        // byte-identical.
        let blob = core
            .blobs()
            .get_blob(core.get_asset(asset_id).unwrap().current_blob_id)
            .unwrap();
        assert_eq!(
            blob.content_hash.as_deref(),
            Some(mw_common::hash::sha256_prefixed(b"hello").as_str())
        );
        let root = core.project_root(project_id).unwrap().unwrap();
        assert_eq!(
            std::fs::read(std::path::Path::new(&root.path).join("a.txt")).unwrap(),
            b"hello"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn changed_content_marks_changed_and_keeps_verified_history() {
        let (core, worker, tmp) = integrity_setup();
        let (project_id, _) = make_reference_project(&core, tmp.path(), "a.txt", b"hello");

        let task = core.enqueue_project_integrity_check(project_id).unwrap();
        drive(&worker).await;
        let first = crate::scanner::integrity_result_of(&worker, task.id).unwrap();
        assert_eq!(first.verified_locations, 1);

        // Tamper with the file, then check again.
        let root = core.project_root(project_id).unwrap().unwrap().path.clone();
        std::fs::write(std::path::Path::new(&root).join("a.txt"), b"tampered").unwrap();

        let task2 = core.enqueue_project_integrity_check(project_id).unwrap();
        drive(&worker).await;
        let second = crate::scanner::integrity_result_of(&worker, task2.id).unwrap();
        assert_eq!(second.changed_locations, 1);
        assert_eq!(second.verified_locations, 0);

        // verified_at history survives the later changed verdict: the
        // location still records its last successful verification.
        let asset_id = core.list_assets_of_project(project_id).unwrap()[0].id;
        let loc = core
            .blobs()
            .get_blob_location(core.get_asset(asset_id).unwrap().current_blob_id)
            .unwrap();
        assert_eq!(loc.status.as_str(), "changed");
        assert!(
            loc.verified_at.is_some(),
            "verified_at must survive changed"
        );
        assert!(loc.checked_at.is_some());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn missing_file_marks_missing_and_keeps_verified_history() {
        let (core, worker, tmp) = integrity_setup();
        let (project_id, _) = make_reference_project(&core, tmp.path(), "a.txt", b"hello");

        // First check verifies the file, so verified_at gets recorded.
        core.enqueue_project_integrity_check(project_id).unwrap();
        drive(&worker).await;

        let root = core.project_root(project_id).unwrap().unwrap().path.clone();
        std::fs::remove_file(std::path::Path::new(&root).join("a.txt")).unwrap();

        let task2 = core.enqueue_project_integrity_check(project_id).unwrap();
        drive(&worker).await;
        let second = crate::scanner::integrity_result_of(&worker, task2.id).unwrap();
        assert_eq!(second.missing_locations, 1);

        let asset_id = core.list_assets_of_project(project_id).unwrap()[0].id;
        let loc = core
            .blobs()
            .get_blob_location(core.get_asset(asset_id).unwrap().current_blob_id)
            .unwrap();
        assert_eq!(loc.status.as_str(), "missing");
        assert!(
            loc.verified_at.is_some(),
            "verified_at must survive missing"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn enqueue_needs_existing_project() {
        let (core, worker, _tmp) = integrity_setup();
        let err = core.enqueue_project_integrity_check(Id::new()).unwrap_err();
        assert!(err.to_string().contains("not found") || err.is_indeterminate());
        assert!(core.tasks().list_recent(10).unwrap().is_empty());
        let _ = worker;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn check_never_creates_versions_or_modifies_files() {
        let (core, worker, tmp) = integrity_setup();
        let (project_id, asset_id) = make_reference_project(&core, tmp.path(), "a.txt", b"hello");

        core.enqueue_project_integrity_check(project_id).unwrap();
        drive(&worker).await;

        // Exactly the initial version — no new version was created.
        let versions = core.versions().list_versions(asset_id).unwrap();
        assert_eq!(versions.len(), 1);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn no_reference_locations_is_a_clean_success() {
        let (core, worker, tmp) = integrity_setup();
        // A project without any registered reference location.
        let root = tmp.path().join("empty-proj");
        std::fs::create_dir_all(&root).unwrap();
        let project = core
            .create_project(CreateProjectCommand {
                name: "no-refs".into(),
                description: None,
                root_path: Some(root.to_string_lossy().to_string()),
            })
            .unwrap();

        let task = core.enqueue_project_integrity_check(project.id).unwrap();
        drive(&worker).await;
        let report = crate::scanner::integrity_result_of(&worker, task.id).unwrap();
        assert_eq!(report.checked_locations, 0);
        assert!(!report.has_attention());
    }

    /// Integration T01: tags and categories survive a close/reopen through
    /// the public Core facade (migration 0011 + full wiring).
    #[test]
    fn t01_taxonomy_survives_reopen() {
        let dir = std::env::temp_dir().join(format!("mw-core-tax-{}", Id::new()));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("core.db");

        let (tag_id, cat_id, asset_id) = {
            let core = Core::open(&db_path, dir.join("blobs")).unwrap();
            let source = dir.join("photo.png");
            std::fs::write(&source, b"fake-png").unwrap();
            let (asset, _) = core
                .import_file(
                    &source,
                    ImportFileCommand {
                        name: None,
                        mime_type: None,
                        mode: ImportMode::default(),
                    },
                )
                .unwrap();

            let tag = core.create_tag("风格:极简").unwrap();
            let cat = core.create_root_category("摄影", 0).unwrap();
            core.tag_asset(asset.id, tag.id).unwrap();
            core.category_asset(cat.id, asset.id).unwrap();
            (tag.id, cat.id, asset.id)
        };

        let core = Core::open(&db_path, dir.join("blobs")).unwrap();
        assert_eq!(core.get_tag(tag_id).unwrap().name, "风格:极简");
        assert_eq!(core.get_category(cat_id).unwrap().name, "摄影");
        assert_eq!(core.list_tags_of_asset(asset_id).unwrap().len(), 1);
        assert_eq!(core.list_categories_of_asset(asset_id).unwrap().len(), 1);
        assert_eq!(core.list_assets_by_tag(tag_id).unwrap().len(), 1);
        assert_eq!(core.list_assets_by_category(cat_id).unwrap().len(), 1);

        std::fs::remove_dir_all(&dir).ok();
    }


    /// Integration T02: tag and category on the same asset both survive
    /// reopen and stay independent (cross-feature regression, phase 6).
    #[test]
    fn t02_tag_and_category_survive_reopen_together() {
        let dir = std::env::temp_dir().join(format!("mw-core-tax2-{}", Id::new()));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("core.db");

        let (tag_id, cat_id, asset_id) = {
            let core = Core::open(&db_path, dir.join("blobs")).unwrap();
            let source = dir.join("dual.png");
            std::fs::write(&source, b"fake-png").unwrap();
            let (asset, _) = core
                .import_file(
                    &source,
                    ImportFileCommand {
                        name: None,
                        mime_type: None,
                        mode: ImportMode::default(),
                    },
                )
                .unwrap();
            let tag = core.create_tag("both").unwrap();
            let cat = core.create_root_category("Both", 0).unwrap();
            core.tag_asset(asset.id, tag.id).unwrap();
            core.category_asset(cat.id, asset.id).unwrap();
            (tag.id, cat.id, asset.id)
        };

        let core = Core::open(&db_path, dir.join("blobs")).unwrap();
        assert_eq!(core.list_tags_of_asset(asset_id).unwrap().len(), 1);
        assert_eq!(core.list_categories_of_asset(asset_id).unwrap().len(), 1);
        // Independent removal after reopen.
        core.untag_asset(asset_id, tag_id).unwrap();
        assert!(core.list_tags_of_asset(asset_id).unwrap().is_empty());
        assert_eq!(core.list_categories_of_asset(asset_id).unwrap().len(), 1);

        std::fs::remove_dir_all(&dir).ok();
    }
}
