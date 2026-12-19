//! DesktopAdapter — the thinnest possible seam between the UI and Core.
//!
//! One plain module + one struct holding a Core reference. No crate, no trait
//! abstraction, no Repository/UseCase wrapping, no dependency injection: the
//! UI stops calling `core.xxx` directly and calls these methods instead.
//!
//! Conventions:
//! - Mutation/query methods return `AdapterResult<T>` so the UI does not name
//!   mw_core/mw_common error types. [`AdapterError`] is a transparent newtype
//!   over `mw_common::Error` (which Display already covers every variant).
//! - Read-side helpers that the UI treats as "best effort, degrade quietly"
//!   (sizes, dimensions, paths) return plain `Option`s / `String`s — the UI
//!   never shows those errors, so there is nothing for it to catch.
//! - DTOs are only introduced where there is real conversion logic:
//!   [`AssetRow`] joins asset + blob size + image dimensions + thumbnail
//!   availability; [`VersionNote`] carries the one field the Inspector needs.

use std::path::PathBuf;
#[cfg(test)]
use std::sync::Arc;

use mw_common::Id;
use mw_core::{Core, CreateProjectCommand, ListAssetsQuery};
use mw_database::BlobRepository;
use mw_domain::{Asset, AssetMetadata, AssetMetadataPatch, Project, ProjectRoot};

use crate::scanner::{DesktopWorker, IntegritySummary, ScanSummary, ScanTaskInfo};

/// UI-facing error type: transparent wrapper over the unified `mw_common::Error`.
/// Hand-rolled Display/Error so the poc keeps its dependency list untouched.
#[derive(Debug)]
pub struct AdapterError(pub mw_common::Error);

impl std::fmt::Display for AdapterError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::error::Error for AdapterError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.0)
    }
}

pub type AdapterResult<T> = Result<T, AdapterError>;

/// A view snapshot of one asset with its derived display data. Built entirely
/// from Core reads — this is the DTO the grid/list/inspector render over.
#[derive(Clone)]
pub struct AssetRow {
    pub asset: Asset,
    /// Human size from the blob record (e.g. "1.2MB").
    pub size_label: String,
    /// "2048×1536" when the blob is an inspectable image, else None.
    pub dimensions: Option<String>,
    /// True when a PNG thumbnail can be produced for the current blob.
    pub has_thumbnail: bool,
}

impl AssetRow {
    pub fn id(&self) -> Id {
        self.asset.id
    }

    pub fn meta_line(&self) -> String {
        match &self.dimensions {
            Some(dims) => format!("{} · {}", self.size_label, dims),
            None => self.size_label.clone(),
        }
    }

    /// Lucide icon derived purely from the existing `mime_type` string.
    ///
    /// No new classification business logic — just a view-layer mapping to
    /// the six neutral Lucide file glyphs.
    pub fn kind_icon(&self) -> &'static str {
        let mime = &self.asset.mime_type;
        if mime.starts_with("image/") {
            "file-image"
        } else if mime.starts_with("video/") {
            "file-video"
        } else if mime.starts_with("audio/") {
            "file-audio"
        } else if mime.starts_with("text/")
            || mime.contains("json")
            || mime.contains("xml")
            || mime.contains("pdf")
        {
            "file-text"
        } else if mime.contains("zip")
            || mime.contains("tar")
            || mime.contains("gzip")
            || mime.contains("rar")
            || mime.contains("7z")
        {
            "file-archive"
        } else {
            "file"
        }
    }

    /// Short human-readable type label derived from `mime_type` (view only).
    pub fn kind_label(&self) -> &'static str {
        let mime = &self.asset.mime_type;
        if mime.starts_with("image/") {
            "图片"
        } else if mime.starts_with("video/") {
            "视频"
        } else if mime.starts_with("audio/") {
            "音频"
        } else if mime.starts_with("text/")
            || mime.contains("json")
            || mime.contains("xml")
            || mime.contains("pdf")
        {
            "文本"
        } else if mime.contains("zip")
            || mime.contains("tar")
            || mime.contains("gzip")
            || mime.contains("rar")
            || mime.contains("7z")
        {
            "压缩包"
        } else {
            "文件"
        }
    }
}

/// The version-note DTO: the Inspector only renders `v{N} · {note}`, so the
/// adapter hands over exactly that and nothing else.
#[derive(Clone)]
pub struct VersionNote {
    pub version: u32,
    pub note: String,
}

/// Sidebar/project-view snapshot of one project: the persisted project plus
/// its root path when a folder is linked. Built from Core reads only.
#[derive(Clone)]
pub struct ProjectRow {
    pub project: Project,
    /// Filesystem path of the linked folder, `None` when no root exists.
    pub root_path: Option<String>,
}

impl ProjectRow {
    pub fn id(&self) -> Id {
        self.project.id
    }
}

/// The one service the UI holds. All Core access from views/state goes
/// through here; Core stays the single source of truth.
pub struct DesktopAdapter {
    core: Core,
    /// The desktop's own background worker (scanner + built-in tasks),
    /// running on a dedicated thread — independent of the server.
    worker: DesktopWorker,
}

impl DesktopAdapter {
    pub fn new(core: Core, worker: DesktopWorker) -> Self {
        Self { core, worker }
    }

    // ---- Paths (read-only, degraded quietly) ----

    /// Real content hash of the current blob as a display string, straight
    /// from Core. `None` when the blob has no hash — the Inspector omits the
    /// row rather than inventing a placeholder.
    pub fn blob_hash_label(&self, blob_id: Id) -> Option<String> {
        self.core.blob_hash(blob_id).ok().flatten()
    }

    /// Storage root as a display string (settings/storage tab, status line).
    pub fn storage_root_label(&self) -> String {
        self.core.storage().root().to_string_lossy().to_string()
    }

    /// File path of the current blob (UI-layer join, no Core change; spec
    /// §7.5 says the path comes from `storage().root()` + relative path).
    /// Returns None when the hash is missing or not content-addressed —
    /// the Inspector shows "（路径不可用）" in that case.
    pub fn blob_path(&self, blob_id: Id) -> Option<PathBuf> {
        let hash = self.core.blob_hash(blob_id).ok()??;
        // Content-addressed: blobs/<2>/<4>/<sha256> — mirroring
        // mw-storage::recovery::blob_file_path without touching Core.
        let hex = hash.strip_prefix("sha256:")?;
        if hex.len() != 64 {
            return None;
        }
        Some(
            self.core
                .storage()
                .root()
                .join("blobs")
                .join(&hex[0..2])
                .join(&hex[2..4])
                .join(hex),
        )
    }

    // ---- Asset queries ----

    /// Live assets for the browser (errors surface as AdapterError; the UI
    /// renders them on the status line).
    pub fn list_assets(&self, query: &ListAssetsQuery) -> AdapterResult<Vec<Asset>> {
        self.core.list_assets(query).map_err(AdapterError)
    }

    /// Rows after the asset → display join (size label, dimensions,
    /// thumbnail availability). Blob size / image inspection are best
    /// effort: failures degrade to "—" / None, never an error row.
    pub fn asset_rows(&self, assets: &[Asset]) -> Vec<AssetRow> {
        assets.iter().map(|a| self.describe(a)).collect()
    }

    fn describe(&self, asset: &Asset) -> AssetRow {
        let size_label = self
            .core
            .blobs()
            .get_blob(asset.current_blob_id)
            .map(|b| crate::format::human_size(b.size_bytes))
            .unwrap_or_else(|_| "—".to_string());
        let dimensions = self
            .core
            .inspect_blob_image(asset.current_blob_id)
            .ok()
            .map(|info| format!("{}×{}", info.width, info.height));
        let has_thumbnail = dimensions.is_some();
        AssetRow {
            asset: asset.clone(),
            size_label,
            dimensions,
            has_thumbnail,
        }
    }

    /// The current version's note for the Inspector, when there is a
    /// version beyond the initial import that carries a non-empty note.
    /// Best effort: None renders nothing (spec §7.5 skips the whole item).
    pub fn current_version_note(&self, asset: &Asset) -> Option<VersionNote> {
        if asset.latest_version <= 1 {
            return None;
        }
        let version = self.core.current_version(asset.id).ok()??;
        let note = version.note.filter(|n| !n.is_empty())?;
        Some(VersionNote {
            version: version.version,
            note,
        })
    }

    /// PNG thumbnail path for the grid cell / inspector preview (512px).
    /// Errors surface as AdapterError; callers fall back to a placeholder.
    pub fn thumbnail(&self, blob_id: Id, max_side: u32) -> AdapterResult<PathBuf> {
        self.core
            .thumbnail_blob(blob_id, max_side)
            .map_err(AdapterError)
    }

    // ---- Project queries ----

    /// All projects for the sidebar / project view, each joined with its
    /// root path (read via the same use case the project view uses).
    pub fn list_projects(&self) -> AdapterResult<Vec<ProjectRow>> {
        let projects = self.core.list_projects().map_err(AdapterError)?;
        projects
            .into_iter()
            .map(|p| {
                let root_path = self
                    .core
                    .project_root(p.id)
                    .map_err(AdapterError)?
                    .map(|r| r.path);
                Ok(ProjectRow {
                    project: p,
                    root_path,
                })
            })
            .collect()
    }

    /// Rows after the asset → display join, for a project's linked assets.
    /// Same DTO/grid/list pipeline as the browser (no second renderer).
    pub fn list_project_assets(&self, project_id: Id) -> AdapterResult<Vec<AssetRow>> {
        let assets = self
            .core
            .list_assets_of_project(project_id)
            .map_err(AdapterError)?;
        Ok(self.asset_rows(&assets))
    }

    // ---- Project mutations ----

    /// CreateProject through Core (name + optional description + optional
    /// root folder). Returns the persisted project.
    pub fn create_project(
        &self,
        name: &str,
        description: Option<&str>,
        root_path: Option<&str>,
    ) -> AdapterResult<Project> {
        self.core
            .create_project(CreateProjectCommand {
                name: name.to_string(),
                description: description.map(str::to_string),
                root_path: root_path.map(str::to_string),
            })
            .map_err(AdapterError)
    }

    /// UpdateProject: whole-row semantics (name + description as supplied).
    pub fn update_project(
        &self,
        id: Id,
        name: &str,
        description: Option<&str>,
    ) -> AdapterResult<Project> {
        self.core
            .update_project(id, name, description)
            .map_err(AdapterError)
    }

    /// UpdateProjectRootPath: change the folder of an existing root.
    pub fn update_project_root(&self, id: Id, path: &str) -> AdapterResult<ProjectRoot> {
        self.core
            .update_project_root_path(id, path)
            .map_err(AdapterError)
    }

    /// AttachProjectRoot: associate a folder with a project that has none.
    pub fn attach_project_root(&self, id: Id, path: &str) -> AdapterResult<ProjectRoot> {
        self.core
            .attach_project_root(id, path)
            .map_err(AdapterError)
    }

    /// AddAssetToProject: link an existing asset (idempotent).
    pub fn add_asset_to_project(&self, project_id: Id, asset_id: Id) -> AdapterResult<()> {
        self.core
            .add_asset_to_project(project_id, asset_id)
            .map_err(AdapterError)
    }

    /// RemoveAssetFromProject: unlink only — the asset itself is untouched.
    pub fn remove_asset_from_project(&self, project_id: Id, asset_id: Id) -> AdapterResult<()> {
        self.core
            .remove_asset_from_project(project_id, asset_id)
            .map_err(AdapterError)
    }

    /// DeleteProject: cascade removes the project's root and asset links;
    /// assets, blobs and original files are untouched.
    pub fn delete_project(&self, id: Id) -> AdapterResult<()> {
        self.core.delete_project(id).map_err(AdapterError)
    }

    // ---- Mutations ----

    /// Metadata edit for the Inspector (only supplied fields are patched).
    pub fn update_asset_metadata(
        &self,
        asset_id: Id,
        patch: &AssetMetadataPatch,
    ) -> AdapterResult<AssetMetadata> {
        self.core
            .update_asset_metadata(asset_id, patch)
            .map_err(AdapterError)
    }

    /// Import one file from disk. Returns the created asset plus whether the
    /// blob content was new or reused — the UI reports both.
    pub fn import_file(
        &self,
        source: &std::path::Path,
        cmd: mw_core::ImportFileCommand,
    ) -> AdapterResult<(Asset, ImportOutcome)> {
        self.core.import_file(source, cmd).map_err(AdapterError)
    }

    // ---- Scanner (background tasks — never user-facing Task rows) ----

    /// Enqueue a background scan of the project's linked root folder. The
    /// worker (this process, dedicated thread) picks it up; nothing here
    /// walks the filesystem. Core rejects (without queueing) when the
    /// project has no linked root or the root is missing.
    pub fn enqueue_project_scan(&self, project_id: Id) -> AdapterResult<ScanTaskInfo> {
        let record = self
            .core
            .enqueue_project_scan(project_id)
            .map_err(AdapterError)?;
        self.scan_task_status(record.id)
    }

    /// Current state of a scan task (queued/running/succeeded/failed/cancelled).
    pub fn scan_task_status(&self, task_id: Id) -> AdapterResult<ScanTaskInfo> {
        self.worker.task_info(task_id).map_err(AdapterError)
    }

    /// The structured scan summary of a finished task — `Ok(None)` when
    /// this process has no result for it (still running, or produced before
    /// a restart; task results are process-memory).
    pub fn scan_result(&self, task_id: Id) -> AdapterResult<Option<ScanSummary>> {
        Ok(self.worker.scan_summary(task_id))
    }

    /// Cancel a scan task. Only queued tasks get the definite store-cancel;
    /// a running task gets a cancellation the handler observes; finished
    /// tasks are an honest no-op (`false`).
    pub fn cancel_scan(&self, task_id: Id) -> AdapterResult<bool> {
        self.worker.cancel(task_id, "已取消").map_err(AdapterError)
    }

    // ---- Integrity check (background tasks — never user-facing Task rows) ----

    /// Enqueue an integrity check ("检查资产") of the project's registered
    /// reference locations. Core resolves the project first; the worker walks
    /// every registered location, compares streamed SHA-256 against the
    /// blob's recorded hash, and records the verdict per location. Manual
    /// only — never automatic or periodic.
    pub fn enqueue_integrity_check(&self, project_id: Id) -> AdapterResult<ScanTaskInfo> {
        let record = self
            .core
            .enqueue_project_integrity_check(project_id)
            .map_err(AdapterError)?;
        self.scan_task_status(record.id)
    }

    /// The structured integrity summary of a finished check task — `Ok(None)`
    /// when this process has no result for it (results are process-memory).
    pub fn integrity_result(&self, task_id: Id) -> AdapterResult<Option<IntegritySummary>> {
        Ok(self.worker.integrity_summary(task_id))
    }

    // ---- Taxonomy (tags / categories — synchronous Core pass-through) ----
    //
    // Pure seam: no UI-side domain rules (normalization, cycle detection,
    // delete guards all live in Core/repositories). Business rejections
    // (DataConflict reasons) travel through AdapterError so the UI can show
    // them verbatim.

    pub fn list_tags(&self) -> AdapterResult<Vec<mw_domain::Tag>> {
        self.core.list_tags().map_err(AdapterError)
    }

    pub fn create_tag(&self, name: &str) -> AdapterResult<mw_domain::Tag> {
        self.core.create_tag(name).map_err(AdapterError)
    }

    pub fn rename_tag(&self, id: Id, name: &str) -> AdapterResult<mw_domain::Tag> {
        self.core.rename_tag(id, name).map_err(AdapterError)
    }

    pub fn delete_tag(&self, id: Id) -> AdapterResult<()> {
        self.core.delete_tag(id).map_err(AdapterError)
    }

    /// Tags of one asset (default: soft-deleted assets report none).
    pub fn list_tags_of_asset(&self, asset_id: Id) -> AdapterResult<Vec<mw_domain::Tag>> {
        self.core.list_tags_of_asset(asset_id).map_err(AdapterError)
    }

    /// Assets carrying a tag (default excludes soft-deleted).
    pub fn list_assets_by_tag(&self, tag_id: Id) -> AdapterResult<Vec<Asset>> {
        self.core.list_assets_by_tag(tag_id).map_err(AdapterError)
    }

    pub fn tag_asset(&self, asset_id: Id, tag_id: Id) -> AdapterResult<()> {
        self.core.tag_asset(asset_id, tag_id).map_err(AdapterError)
    }

    /// Removes the link only — the tag itself survives (Core rule).
    pub fn untag_asset(&self, asset_id: Id, tag_id: Id) -> AdapterResult<()> {
        self.core.untag_asset(asset_id, tag_id).map_err(AdapterError)
    }

    pub fn list_categories(&self) -> AdapterResult<Vec<mw_domain::Category>> {
        self.core.list_categories().map_err(AdapterError)
    }

    pub fn create_root_category(&self, name: &str, sort_order: i32) -> AdapterResult<mw_domain::Category> {
        self.core.create_root_category(name, sort_order).map_err(AdapterError)
    }

    pub fn create_child_category(
        &self,
        parent_id: Id,
        name: &str,
        sort_order: i32,
    ) -> AdapterResult<mw_domain::Category> {
        self.core.create_child_category(parent_id, name, sort_order).map_err(AdapterError)
    }

    pub fn rename_category(&self, id: Id, name: &str) -> AdapterResult<mw_domain::Category> {
        self.core.rename_category(id, name).map_err(AdapterError)
    }

    /// Re-parent; Core/repository enforces the cycle check and sibling
    /// uniqueness in one transaction — the UI never re-implements them.
    pub fn move_category(&self, id: Id, new_parent: Option<Id>) -> AdapterResult<mw_domain::Category> {
        self.core.move_category(id, new_parent).map_err(AdapterError)
    }

    /// Refused (DataConflict) while children or asset links exist; the
    /// reason string is shown to the user verbatim.
    pub fn delete_category(&self, id: Id) -> AdapterResult<()> {
        self.core.delete_category(id).map_err(AdapterError)
    }

    /// Sibling reorder: sort_order only, parent unchanged (repo-enforced).
    pub fn reorder_category(&self, id: Id, new_sort_order: i32) -> AdapterResult<mw_domain::Category> {
        self.core.reorder_category(id, new_sort_order).map_err(AdapterError)
    }

    pub fn list_categories_of_asset(&self, asset_id: Id) -> AdapterResult<Vec<mw_domain::Category>> {
        self.core
            .list_categories_of_asset(asset_id)
            .map_err(AdapterError)
    }

    pub fn list_assets_by_category(&self, category_id: Id) -> AdapterResult<Vec<Asset>> {
        self.core
            .list_assets_by_category(category_id)
            .map_err(AdapterError)
    }

    pub fn category_asset(&self, category_id: Id, asset_id: Id) -> AdapterResult<()> {
        self.core.category_asset(category_id, asset_id).map_err(AdapterError)
    }

    pub fn uncategory_asset(&self, category_id: Id, asset_id: Id) -> AdapterResult<()> {
        self.core.uncategory_asset(category_id, asset_id).map_err(AdapterError)
    }
}

/// Import outcome re-exported so the UI does not name mw_core items.
pub use mw_core::ImportOutcome;

#[cfg(test)]
mod tests {
    use super::*;

    fn test_core() -> Core {
        let dir = std::env::temp_dir().join(format!("meow-adapter-{}", Id::new()));
        std::fs::create_dir_all(&dir).unwrap();
        Core::open(dir.join("test.db"), dir.join("blobs")).unwrap()
    }

    /// Adapter over a test worker (no thread, no run loop — scanner tests
    /// drive it explicitly).
    fn test_adapter() -> (Core, DesktopAdapter) {
        let core = test_core();
        let worker = crate::scanner::DesktopWorker::for_test(&Arc::new(core.clone()));
        (core.clone(), DesktopAdapter::new(core, worker))
    }

    #[test]
    fn adapter_lists_and_describes_rows() {
        let core = test_core();
        let worker = crate::scanner::DesktopWorker::for_test(&Arc::new(core.clone()));
        let adapter = DesktopAdapter::new(core.clone(), worker);
        let blob = Id::new();
        core.write_blob(blob, b"not-an-image").unwrap();
        core.create_asset(mw_core::CreateAssetCommand {
            name: "row-test".into(),
            mime_type: "image/png".into(),
            blob_id: blob,
        })
        .unwrap();

        let assets = adapter.list_assets(&ListAssetsQuery::default()).unwrap();
        let rows = adapter.asset_rows(&assets);
        assert_eq!(rows.len(), 1);
        // Non-image blob: no dimensions, no thumbnail, size still rendered.
        assert!(rows[0].dimensions.is_none());
        assert!(!rows[0].has_thumbnail);
        assert_eq!(rows[0].size_label, crate::format::human_size(12));
        assert_eq!(rows[0].kind_icon(), "file-image");
    }

    #[test]
    fn adapter_blob_path_is_none_for_missing_hash() {
        let core = test_core();
        let worker = crate::scanner::DesktopWorker::for_test(&Arc::new(core.clone()));
        let adapter = DesktopAdapter::new(core, worker);
        assert!(adapter.blob_path(Id::new()).is_none());
    }

    #[test]
    fn adapter_project_crud_roundtrip() {
        let core = test_core();
        let worker = crate::scanner::DesktopWorker::for_test(&Arc::new(core.clone()));
        let adapter = DesktopAdapter::new(core.clone(), worker);
        let dir = std::env::temp_dir().join(format!("meow-adapter-proj-{}", Id::new()));
        std::fs::create_dir_all(&dir).unwrap();

        let p = adapter
            .create_project("Trip", Some("summer"), Some(&dir.to_string_lossy()))
            .unwrap();
        assert_eq!(p.name, "Trip");

        let rows = adapter.list_projects().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id(), p.id);
        assert!(rows[0].root_path.is_some());

        let updated = adapter.update_project(p.id, "  Trip2  ", None).unwrap();
        assert_eq!(updated.name, "Trip2");

        // Link an asset, list it through the project view, unlink.
        let blob = Id::new();
        core.write_blob(blob, b"x").unwrap();
        let asset = core
            .create_asset(mw_core::CreateAssetCommand {
                name: "proj-asset".into(),
                mime_type: "image/png".into(),
                blob_id: blob,
            })
            .unwrap();
        adapter.add_asset_to_project(p.id, asset.id).unwrap();
        let linked = adapter.list_project_assets(p.id).unwrap();
        assert_eq!(linked.len(), 1);
        adapter.remove_asset_from_project(p.id, asset.id).unwrap();
        assert!(adapter.list_project_assets(p.id).unwrap().is_empty());

        // Delete cascades links/root; the asset survives.
        adapter.delete_project(p.id).unwrap();
        assert!(adapter.list_projects().unwrap().is_empty());
        assert!(core.get_asset(asset.id).is_ok());

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn adapter_blank_project_name_is_rejected() {
        let (core, adapter) = test_adapter();
        let _ = core;
        assert!(adapter.create_project("   ", None, None).is_err());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn adapter_scan_roundtrip_through_worker() {
        let dir = std::env::temp_dir().join(format!("meow-adapter-scan-{}", Id::new()));
        std::fs::create_dir_all(dir.join("proj/sub")).unwrap();
        std::fs::write(dir.join("proj/f.txt"), b"f").unwrap();
        let core = Arc::new(Core::open(dir.join("test.db"), dir.join("blobs")).unwrap());
        let worker = crate::scanner::DesktopWorker::for_test(&core);
        let adapter = DesktopAdapter::new((*core).clone(), worker.clone());

        let project = adapter
            .create_project("ScanProj", None, Some(&dir.join("proj").to_string_lossy()))
            .unwrap();

        let info = adapter.enqueue_project_scan(project.id).unwrap();
        assert_eq!(info.state, crate::scanner::ScanTaskState::Queued);

        // Drive the worker's own loop (same wiring the desktop thread runs).
        let w = worker.clone();
        tokio::spawn(async move { w.drive_for_test().await.unwrap() });

        let record = loop {
            let rec = core.tasks().get(info.task_id).unwrap().unwrap();
            if !matches!(
                rec.status,
                mw_core::TaskStatus::Queued | mw_core::TaskStatus::Running
            ) {
                break rec;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        };
        assert_eq!(record.status, mw_core::TaskStatus::Succeeded);

        let info = adapter.scan_task_status(info.task_id).unwrap();
        assert_eq!(info.state, crate::scanner::ScanTaskState::Succeeded);
        let summary = adapter.scan_result(info.task_id).unwrap().unwrap();
        assert_eq!(summary.discovered_files, 1);
        assert_eq!(summary.visited_directories, 2); // root + sub
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn adapter_integrity_check_roundtrip_through_worker() {
        let dir = std::env::temp_dir().join(format!("meow-adapter-check-{}", Id::new()));
        std::fs::create_dir_all(dir.join("proj")).unwrap();
        let source = dir.join("proj/a.txt");
        std::fs::write(&source, b"hello").unwrap();
        let core = Arc::new(Core::open(dir.join("test.db"), dir.join("blobs")).unwrap());
        let worker = crate::scanner::DesktopWorker::for_test(&core);
        let adapter = DesktopAdapter::new((*core).clone(), worker.clone());

        let project = adapter
            .create_project("CheckProj", None, Some(&dir.join("proj").to_string_lossy()))
            .unwrap();

        // Import in reference mode and link to the project (the location the
        // check walks).
        let (asset, _) = core
            .import_file(
                &source,
                mw_core::ImportFileCommand {
                    name: None,
                    mime_type: None,
                    mode: mw_core::ImportMode::Reference,
                },
            )
            .unwrap();
        core.add_asset_to_project(project.id, asset.id).unwrap();

        let info = adapter.enqueue_integrity_check(project.id).unwrap();
        assert_eq!(info.state, crate::scanner::ScanTaskState::Queued);

        // Drive the worker's own loop (same wiring the desktop thread runs).
        let w = worker.clone();
        tokio::spawn(async move { w.drive_for_test().await.unwrap() });

        let record = loop {
            let rec = core.tasks().get(info.task_id).unwrap().unwrap();
            if !matches!(
                rec.status,
                mw_core::TaskStatus::Queued | mw_core::TaskStatus::Running
            ) {
                break rec;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        };
        assert_eq!(record.status, mw_core::TaskStatus::Succeeded);

        let info = adapter.scan_task_status(info.task_id).unwrap();
        assert_eq!(info.state, crate::scanner::ScanTaskState::Succeeded);
        let summary = adapter.integrity_result(info.task_id).unwrap().unwrap();
        assert_eq!(summary.checked_locations, 1);
        assert_eq!(summary.verified_locations, 1);
        assert!(!summary.has_attention);

        // Tamper, then check again: changed verdict, verified_at history kept.
        std::fs::write(&source, b"tampered").unwrap();
        let info2 = adapter.enqueue_integrity_check(project.id).unwrap();
        let w = worker.clone();
        tokio::spawn(async move { w.drive_for_test().await.unwrap() });
        loop {
            let rec = core.tasks().get(info2.task_id).unwrap().unwrap();
            if !matches!(
                rec.status,
                mw_core::TaskStatus::Queued | mw_core::TaskStatus::Running
            ) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        let summary2 = adapter.integrity_result(info2.task_id).unwrap().unwrap();
        assert_eq!(summary2.changed_locations, 1);
        assert!(summary2.has_attention);
        assert!(
            summary2
                .details
                .iter()
                .any(|d| d.status.as_deref() == Some("changed"))
        );

        // The original file was never modified by the check itself beyond
        // our own tamper, and no extra versions exist.
        let versions = core.versions().list_versions(asset.id).unwrap();
        assert_eq!(versions.len(), 1);
    }

    #[test]
    fn adapter_error_is_transparent_string() {
        let err = AdapterError(mw_common::Error::not_found("widget"));
        assert_eq!(err.to_string(), "not found: widget");
    }
}
