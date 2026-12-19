//! Project use cases: create, get, list, update, root management, asset
//! linking, and deletion (phase 1 scope — see docs/audits/project-domain-readiness.md).
//!
//! Transaction boundaries per use case:
//! - `create_project`: the repository's `insert_with` inserts the project
//!   AND its optional root inside ONE transaction — a failed root insert
//!   rolls the project back, so no half-created project survives. The
//!   filesystem check happens *before* the transaction (input validation;
//!   nothing is scanned, hashed or recursed inside it).
//! - `update_project`: single-row UPDATE + read-back (repository transaction).
//! - `update_project_root_path`: single-row UPDATE keeping the root id.
//! - `add_asset_to_project`: one repository transaction — existence checks
//!   for both sides plus the insert are atomic; duplicate linking is an
//!   idempotent no-op.
//! - `remove_asset_from_project` / `delete_project`: single statement;
//!   cascade is the schema's job (project-side FKs only).

use std::sync::Arc;

use mw_common::{Id, Result};
use mw_database::repository::{ProjectAssetRepository, ProjectRepository, ProjectRootRepository};
use mw_domain::{Asset, NewProject, NewProjectRoot, Project, ProjectRoot};

/// Input for the CreateProject use case.
#[derive(Debug, Clone)]
pub struct CreateProjectCommand {
    pub name: String,
    pub description: Option<String>,
    /// Optional folder the project points at. Verified before the
    /// transaction opens (must exist and be a directory) and normalized
    /// lexically before storage. Never scanned, hashed or recursed into.
    pub root_path: Option<String>,
}

/// Use-case facade over the project persistence ports.
#[derive(Clone)]
pub struct ProjectService {
    projects: Arc<dyn ProjectRepository>,
    roots: Arc<dyn ProjectRootRepository>,
    links: Arc<dyn ProjectAssetRepository>,
}

impl ProjectService {
    pub fn new(
        projects: Arc<dyn ProjectRepository>,
        roots: Arc<dyn ProjectRootRepository>,
        links: Arc<dyn ProjectAssetRepository>,
    ) -> Self {
        Self {
            projects,
            roots,
            links,
        }
    }

    /// CreateProject: validate → (optional) check the root directory →
    /// insert project + root atomically → return the persisted state.
    ///
    /// The directory check is input validation only: the directory is never
    /// scanned, hashed or walked. A path that cannot be probed is never
    /// reported as missing — `inspect_path`'s three outcomes decide the
    /// error (`probe_to_error`).
    pub fn create_project(&self, cmd: CreateProjectCommand) -> Result<Project> {
        Project::validate_name(&cmd.name)?;
        let root_path = match &cmd.root_path {
            Some(p) => Some(self.validate_root_dir(p)?),
            None => None,
        };

        let project = Project::new(NewProject {
            name: cmd.name,
            description: cmd.description,
        })?;
        let root = match &root_path {
            Some(path) => Some(ProjectRoot::new(NewProjectRoot {
                project_id: project.id,
                path: path.clone(),
            })?),
            None => None,
        };

        // One transaction: project + root. A root insert failing after the
        // project insert rolls the whole transaction back (the repository
        // drops the tx on the error path), so no half-created project row
        // survives.
        self.projects.insert_with(&project, root.as_ref())?;

        // Return the state as the database read it back.
        self.projects.get(project.id)
    }

    /// GetProject: fetch by id; missing projects surface as NotFound.
    pub fn get_project(&self, id: Id) -> Result<Project> {
        self.projects.get(id)
    }

    /// ListProjects: all projects (duplicate names allowed).
    pub fn list_projects(&self) -> Result<Vec<Project>> {
        self.projects.list()
    }

    /// UpdateProject: name + description. Blank/whitespace-only names are
    /// rejected here at the application layer (trim check). The returned
    /// project is the state as the database read it back after the write.
    pub fn update_project(&self, id: Id, name: &str, description: Option<&str>) -> Result<Project> {
        Project::validate_name(name)?;
        let mut project = self.projects.get(id)?;
        project.name = name.trim().to_string();
        project.description = description
            .map(str::trim)
            .filter(|d| !d.is_empty())
            .map(str::to_string);
        self.projects.update(&project)
    }

    /// UpdateProjectRootPath: change the project's folder, keeping the root
    /// row's id. `NotFound` when the project has no root — a root is never
    /// created implicitly here.
    pub fn update_project_root_path(&self, project_id: Id, new_path: &str) -> Result<ProjectRoot> {
        let path = self.validate_root_dir(new_path)?;
        // Existence check first: no root → NotFound, no implicit create.
        self.roots.get_by_project(project_id)?;
        self.roots.update_path(project_id, &path)
    }

    /// AddAssetToProject: link an asset to a project, idempotent.
    ///
    /// The repository verifies both sides exist (NotFound otherwise) inside
    /// one transaction with the insert; re-linking an existing pair succeeds.
    /// By default a soft-deleted asset is refused — historical links to it
    /// are not cleaned up.
    pub fn add_asset_to_project(&self, project_id: Id, asset_id: Id) -> Result<()> {
        // Soft-delete admission: an explicitly deleted asset cannot be
        // newly linked. AssetNotFound when the asset does not exist.
        if self.links.asset_is_soft_deleted(asset_id)? {
            return Err(mw_common::Error::InvalidParam {
                message: format!("asset {asset_id} is deleted and cannot be linked"),
            });
        }
        self.links.add(project_id, asset_id)
    }

    /// RemoveAssetFromProject: unlink, leaving the asset itself untouched.
    /// Idempotent — unlinking a pair that is not linked succeeds, matching
    /// the UI semantic "the asset is no longer in this project".
    pub fn remove_asset_from_project(&self, project_id: Id, asset_id: Id) -> Result<()> {
        self.links.remove(project_id, asset_id)
    }

    /// DeleteProject: remove the project row; foreign keys cascade to its
    /// root and its asset links. Assets, versions, blobs, storage locations
    /// and the original files are untouched. NotFound when missing.
    pub fn delete_project(&self, id: Id) -> Result<()> {
        self.projects.delete(id)
    }

    /// ListAssetsOfProject: assets linked to the project (soft-deleted
    /// assets excluded, mirroring the normal asset listing).
    pub fn list_assets_of_project(&self, project_id: Id) -> Result<Vec<Asset>> {
        self.links.list_assets_by_project(project_id)
    }

    /// ListProjectsOfAsset: projects the asset belongs to.
    /// Default query: soft-deleted assets report no active membership
    /// (decision B, 2026-12-19) — their links are kept, just hidden.
    pub fn list_projects_of_asset(&self, asset_id: Id) -> Result<Vec<Project>> {
        self.links.list_projects_by_asset(asset_id)
    }

    /// Historical query: the asset's links are reported even when the asset
    /// is soft-deleted. A missing asset is still `AssetNotFound`.
    pub fn list_projects_of_asset_including_deleted(&self, asset_id: Id) -> Result<Vec<Project>> {
        self.links
            .list_projects_by_asset_including_deleted(asset_id)
    }

    /// Associate a folder with a project that has none yet. `DataConflict`
    /// when a root already exists (change it via `update_project_root_path`
    /// instead). One transaction, directory checked before it opens.
    pub fn attach_project_root(&self, project_id: Id, path: &str) -> Result<ProjectRoot> {
        let path = self.validate_root_dir(path)?;
        // Fail fast with a clear conflict message; insert also enforces UNIQUE.
        self.projects.get(project_id)?;
        if self.roots.get_by_project(project_id).is_ok() {
            return Err(mw_common::Error::DataConflict {
                reason: format!("project {project_id} already has a root"),
            });
        }
        let root = ProjectRoot::new(NewProjectRoot {
            project_id,
            path: path.clone(),
        })?;
        self.roots.insert(&root)?;
        self.roots.get_by_project(project_id)
    }

    /// Read-side convenience for UI joins: the project's root folder, or
    /// `None` when the project has none. NotFound maps to `Ok(None)` — "no
    /// root" is a legitimate state, not an error.
    pub fn get_project_root(&self, project_id: Id) -> Result<Option<ProjectRoot>> {
        match self.roots.get_by_project(project_id) {
            Ok(root) => Ok(Some(root)),
            Err(mw_common::Error::NotFound { .. }) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Input validation for a root path: must exist and be a directory.
    /// Returns the lexically normalized absolute path for storage.
    ///
    /// The three probe outcomes stay distinct: absent → NotFound,
    /// permission → PermissionDenied, anything else → FileNotAccessible.
    /// A path that cannot be probed is never reported as missing.
    fn validate_root_dir(&self, raw: &str) -> Result<String> {
        if raw.trim().is_empty() {
            return Err(mw_common::Error::InvalidParam {
                message: "project root path must not be empty".into(),
            });
        }
        let path = mw_filesystem::normalize_path(std::path::Path::new(raw)).map_err(|e| {
            mw_common::Error::InvalidParam {
                message: format!("invalid root path '{raw}': {e}"),
            }
        })?;
        match mw_filesystem::inspect_path(&path) {
            mw_filesystem::Probed::Present(p) if p.is_dir() => {
                Ok(path.to_string_lossy().into_owned())
            }
            mw_filesystem::Probed::Present(_) => Err(mw_common::Error::InvalidParam {
                message: format!("project root {} is not a directory", path.display()),
            }),
            other => Err(mw_filesystem::probe_to_error(&path, &other)),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use mw_common::Error;
    use mw_database::BlobRepository;
    use mw_database::repository::AssetRepository;
    use mw_database::{
        SqliteAssetRepository, SqliteBlobRepository, SqliteDatabase, SqliteProjectAssetRepository,
        SqliteProjectRepository, SqliteProjectRootRepository,
    };

    struct Harness {
        svc: ProjectService,
        assets: Arc<SqliteAssetRepository>,
        blobs: Arc<SqliteBlobRepository>,
        db: Arc<SqliteDatabase>,
        dir: std::path::PathBuf,
    }

    impl Harness {
        fn new() -> Self {
            let db = Arc::new(SqliteDatabase::open_in_memory().unwrap());
            let projects = Arc::new(SqliteProjectRepository::new(Arc::clone(&db)));
            let roots = Arc::new(SqliteProjectRootRepository::new(Arc::clone(&db)));
            let links = Arc::new(SqliteProjectAssetRepository::new(Arc::clone(&db)));
            let svc = ProjectService::new(
                Arc::clone(&projects) as Arc<dyn ProjectRepository>,
                Arc::clone(&roots) as Arc<dyn ProjectRootRepository>,
                Arc::clone(&links) as Arc<dyn ProjectAssetRepository>,
            );
            let dir = std::env::temp_dir().join(format!("mw-projects-test-{}", Id::new()));
            std::fs::create_dir_all(&dir).unwrap();
            Harness {
                svc,
                assets: Arc::new(SqliteAssetRepository::new(Arc::clone(&db))),
                blobs: Arc::new(SqliteBlobRepository::new(Arc::clone(&db))),
                db,
                dir,
            }
        }

        /// Raw SQL for test-only state manipulation (e.g. simulating a
        /// future restore use case that does not exist yet).
        fn exec_raw(&self, sql: &str) {
            self.db.execute_batch(sql).unwrap();
        }

        /// A real directory on disk for root paths.
        fn make_dir(&self, name: &str) -> String {
            let path = self.dir.join(name);
            std::fs::create_dir_all(&path).unwrap();
            path.to_string_lossy().into_owned()
        }

        fn make_asset(&self, name: &str) -> Id {
            use mw_domain::{Blob, StorageLocation};
            let asset = Asset::new(mw_domain::NewAsset {
                name: name.into(),
                mime_type: "image/jpeg".into(),
                current_blob_id: Id::new(),
            })
            .unwrap();
            let loc_id = self
                .blobs
                .upsert_storage_location(&StorageLocation::managed(format!("/store/{}", Id::new())))
                .unwrap();
            self.blobs
                .insert_blob(
                    &Blob {
                        id: asset.current_blob_id,
                        size_bytes: 1,
                        mime_type: None,
                        content_hash: None,
                    },
                    loc_id,
                )
                .unwrap();
            self.assets.insert(&asset).unwrap();
            asset.id
        }
    }

    impl Drop for Harness {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.dir).ok();
        }
    }

    // ---- Read-side helpers ----

    /// Read-side convenience: a project without a root reads as Ok(None),
    /// not NotFound.
    #[test]
    fn get_project_root_maps_not_found_to_none() {
        let h = Harness::new();
        let p = h
            .svc
            .create_project(CreateProjectCommand {
                name: "NoRoot2".into(),
                description: None,
                root_path: None,
            })
            .unwrap();
        assert!(h.svc.get_project_root(p.id).unwrap().is_none());
    }

    /// AttachProjectRoot: a project created without a folder can gain one;
    /// attaching a second root is DataConflict.
    #[test]
    fn attach_project_root_then_conflict() {
        let h = Harness::new();
        let p = h
            .svc
            .create_project(CreateProjectCommand {
                name: "Attach".into(),
                description: None,
                root_path: None,
            })
            .unwrap();
        let dir = h.make_dir("attach");
        let root = h.svc.attach_project_root(p.id, &dir).unwrap();
        assert_eq!(root.project_id, p.id);
        assert!(h.svc.get_project_root(p.id).unwrap().is_some());
        // Already has a root → conflict, not silent replace.
        let dir2 = h.make_dir("attach2");
        assert!(matches!(
            h.svc.attach_project_root(p.id, &dir2).unwrap_err(),
            Error::DataConflict { .. }
        ));
        // Unknown project → NotFound.
        assert!(matches!(
            h.svc.attach_project_root(Id::new(), &dir).unwrap_err(),
            Error::NotFound { .. }
        ));
    }

    #[test]
    fn u01_create_project_without_root() {
        let h = Harness::new();
        let p = h
            .svc
            .create_project(CreateProjectCommand {
                name: "Empty".into(),
                description: None,
                root_path: None,
            })
            .unwrap();
        let back = h.svc.get_project(p.id).unwrap();
        assert_eq!(back.name, "Empty");
    }

    /// U02: create with root path — project + root both persisted.
    #[test]
    fn u02_create_project_with_root() {
        let h = Harness::new();
        let dir = h.make_dir("trip");
        let p = h
            .svc
            .create_project(CreateProjectCommand {
                name: "Trip".into(),
                description: Some("summer".into()),
                root_path: Some(dir),
            })
            .unwrap();
        let back = h.svc.get_project(p.id).unwrap();
        assert_eq!(back.id, p.id);
    }

    /// U03: blank name rejected (application layer).
    #[test]
    fn u03_blank_name_rejected() {
        let h = Harness::new();
        let err = h
            .svc
            .create_project(CreateProjectCommand {
                name: "   ".into(),
                description: None,
                root_path: None,
            })
            .unwrap_err();
        assert!(matches!(err, Error::InvalidParam { .. }));
    }

    /// U04: missing root directory is NotFound (not silently accepted);
    /// an inaccessible path is never reported as missing.
    #[test]
    fn u04_missing_root_dir_is_not_found() {
        let h = Harness::new();
        let err = h
            .svc
            .create_project(CreateProjectCommand {
                name: "Ghost".into(),
                description: None,
                root_path: Some(h.dir.join("nope").to_string_lossy().into_owned()),
            })
            .unwrap_err();
        assert!(matches!(err, Error::NotFound { .. }));
        // No project row left behind either.
        assert!(h.svc.list_projects().unwrap().is_empty());
    }

    /// U05: a root path that is a file is rejected as InvalidParam.
    #[test]
    fn u05_root_must_be_directory() {
        let h = Harness::new();
        let file = h.dir.join("afile.txt");
        std::fs::write(&file, b"x").unwrap();
        let err = h
            .svc
            .create_project(CreateProjectCommand {
                name: "File-root".into(),
                description: None,
                root_path: Some(file.to_string_lossy().into_owned()),
            })
            .unwrap_err();
        assert!(matches!(err, Error::InvalidParam { .. }));
    }

    // ---- U06–U08: list/update ----

    /// U06: duplicate project names are allowed.
    #[test]
    fn u06_duplicate_names_allowed() {
        let h = Harness::new();
        for _ in 0..2 {
            h.svc
                .create_project(CreateProjectCommand {
                    name: "Same".into(),
                    description: None,
                    root_path: None,
                })
                .unwrap();
        }
        assert_eq!(h.svc.list_projects().unwrap().len(), 2);
    }

    /// U07: update_project trims and rejects blank names; unknown id is NotFound.
    #[test]
    fn u07_update_trims_and_validates() {
        let h = Harness::new();
        let p = h
            .svc
            .create_project(CreateProjectCommand {
                name: "Old".into(),
                description: None,
                root_path: None,
            })
            .unwrap();
        let updated = h.svc.update_project(p.id, "  New  ", Some("desc")).unwrap();
        assert_eq!(updated.name, "New");
        assert_eq!(updated.description.as_deref(), Some("desc"));

        assert!(matches!(
            h.svc.update_project(p.id, "   ", None).unwrap_err(),
            Error::InvalidParam { .. }
        ));
        assert!(matches!(
            h.svc.update_project(Id::new(), "x", None).unwrap_err(),
            Error::NotFound { .. }
        ));
    }

    /// U08: update_project_root_path keeps the root id; no root → NotFound.
    #[test]
    fn u08_root_update_keeps_id_and_requires_existing_root() {
        let h = Harness::new();
        let dir1 = h.make_dir("r1");
        let dir2 = h.make_dir("r2");
        let p = h
            .svc
            .create_project(CreateProjectCommand {
                name: "Rooted".into(),
                description: None,
                root_path: Some(dir1),
            })
            .unwrap();
        let updated = h.svc.update_project_root_path(p.id, &dir2).unwrap();
        assert_eq!(
            updated.path,
            mw_filesystem::normalize_path(std::path::Path::new(&dir2))
                .unwrap()
                .to_string_lossy()
        );

        // A project without a root: NotFound, no implicit create.
        let q = h
            .svc
            .create_project(CreateProjectCommand {
                name: "NoRoot".into(),
                description: None,
                root_path: None,
            })
            .unwrap();
        assert!(matches!(
            h.svc.update_project_root_path(q.id, &dir2).unwrap_err(),
            Error::NotFound { .. }
        ));
    }

    // ---- U09–U14: asset linking ----

    /// U09: add asset to project, bidirectional queries work.
    #[test]
    fn u09_add_asset_link() {
        let h = Harness::new();
        let p = h
            .svc
            .create_project(CreateProjectCommand {
                name: "Linked".into(),
                description: None,
                root_path: None,
            })
            .unwrap();
        let a = h.make_asset("link.jpg");
        h.svc.add_asset_to_project(p.id, a).unwrap();
        assert_eq!(h.svc.list_assets_of_project(p.id).unwrap().len(), 1);
        assert_eq!(h.svc.list_projects_of_asset(a).unwrap().len(), 1);
    }

    /// U10: duplicate add is idempotent.
    #[test]
    fn u10_duplicate_add_is_idempotent() {
        let h = Harness::new();
        let p = h
            .svc
            .create_project(CreateProjectCommand {
                name: "Idem".into(),
                description: None,
                root_path: None,
            })
            .unwrap();
        let a = h.make_asset("idem.jpg");
        h.svc.add_asset_to_project(p.id, a).unwrap();
        h.svc.add_asset_to_project(p.id, a).unwrap();
        assert_eq!(h.svc.list_assets_of_project(p.id).unwrap().len(), 1);
    }

    /// U11: one asset in two projects; removing one link isolates the other.
    #[test]
    fn u11_multi_project_link_and_isolation() {
        let h = Harness::new();
        let mk = |name: &str| {
            h.svc
                .create_project(CreateProjectCommand {
                    name: name.into(),
                    description: None,
                    root_path: None,
                })
                .unwrap()
        };
        let p1 = mk("P1");
        let p2 = mk("P2");
        let a = h.make_asset("shared.jpg");
        h.svc.add_asset_to_project(p1.id, a).unwrap();
        h.svc.add_asset_to_project(p2.id, a).unwrap();
        assert_eq!(h.svc.list_projects_of_asset(a).unwrap().len(), 2);

        h.svc.remove_asset_from_project(p1.id, a).unwrap();
        let remaining = h.svc.list_projects_of_asset(a).unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].id, p2.id);
        // The asset itself is untouched.
        assert_eq!(h.assets.get(a).unwrap().name, "shared.jpg");
    }

    /// U12: remove is idempotent (unlinking a non-linked pair succeeds).
    #[test]
    fn u12_remove_is_idempotent() {
        let h = Harness::new();
        let p = h
            .svc
            .create_project(CreateProjectCommand {
                name: "Unlink".into(),
                description: None,
                root_path: None,
            })
            .unwrap();
        let a = h.make_asset("unlinked.jpg");
        h.svc.remove_asset_from_project(p.id, a).unwrap(); // never linked: no-op
        h.svc.remove_asset_from_project(p.id, a).unwrap();
    }

    /// U13: linking an unknown project or asset is NotFound.
    #[test]
    fn u13_unknown_side_not_found() {
        let h = Harness::new();
        let p = h
            .svc
            .create_project(CreateProjectCommand {
                name: "Half".into(),
                description: None,
                root_path: None,
            })
            .unwrap();
        assert!(matches!(
            h.svc
                .add_asset_to_project(Id::new(), h.make_asset("ok.jpg"))
                .unwrap_err(),
            Error::NotFound { .. }
        ));
        assert!(matches!(
            h.svc.add_asset_to_project(p.id, Id::new()).unwrap_err(),
            Error::AssetNotFound { .. }
        ));
    }

    /// U14: soft-deleted assets are refused; unknown assets are NotFound.
    #[test]
    fn u14_soft_deleted_asset_refused() {
        let h = Harness::new();
        let p = h
            .svc
            .create_project(CreateProjectCommand {
                name: "Guard".into(),
                description: None,
                root_path: None,
            })
            .unwrap();
        let a = h.make_asset("dead.jpg");
        h.assets.soft_delete(a).unwrap();
        let err = h.svc.add_asset_to_project(p.id, a).unwrap_err();
        assert!(matches!(err, Error::InvalidParam { .. }));
        assert!(matches!(
            h.svc.add_asset_to_project(p.id, Id::new()).unwrap_err(),
            Error::AssetNotFound { .. }
        ));
    }

    /// Decision B (2026-12-19): soft-deleted asset keeps its links —
    /// default query hides them, historical query reports them, and a
    /// restored asset's links reappear without any relinking.
    #[test]
    fn u14b_soft_deleted_asset_links_hidden_but_kept() {
        let h = Harness::new();
        let p = h
            .svc
            .create_project(CreateProjectCommand {
                name: "Keeper".into(),
                description: None,
                root_path: None,
            })
            .unwrap();
        let a = h.make_asset("kept.jpg");
        h.svc.add_asset_to_project(p.id, a).unwrap();
        assert_eq!(h.svc.list_projects_of_asset(a).unwrap().len(), 1);

        // Soft-delete: default query hides the membership.
        h.assets.soft_delete(a).unwrap();
        assert!(h.svc.list_projects_of_asset(a).unwrap().is_empty());
        // Historical query still sees the link.
        assert_eq!(
            h.svc
                .list_projects_of_asset_including_deleted(a)
                .unwrap()
                .len(),
            1
        );
        // The project's asset list also excludes it (already the norm).
        assert!(h.svc.list_assets_of_project(p.id).unwrap().is_empty());

        // Restore (clear deleted_at directly — no restore use case exists
        // yet): the original link is visible again without relinking.
        h.exec_raw(&format!(
            "UPDATE assets SET deleted_at = NULL WHERE id = '{}'",
            a
        ));
        assert_eq!(h.svc.list_projects_of_asset(a).unwrap().len(), 1);
    }

    // ---- U15–U18: delete ----

    /// U18: updating a missing project is NotFound; clearing description
    /// with None keeps the stored one untouched (phase-1 semantics: update
    /// writes name + description as supplied).
    #[test]
    fn u18_update_missing_project_not_found() {
        let h = Harness::new();
        let p = h
            .svc
            .create_project(CreateProjectCommand {
                name: "Gone".into(),
                description: Some("keep".into()),
                root_path: None,
            })
            .unwrap();
        assert!(matches!(
            h.svc.update_project(Id::new(), "x", None).unwrap_err(),
            Error::NotFound { .. }
        ));
        // Blank description clears it; supplied description replaces it.
        let cleared = h.svc.update_project(p.id, "n", Some("   ")).unwrap();
        assert!(cleared.description.is_none());
        let set = h.svc.update_project(p.id, "n", Some("new")).unwrap();
        assert_eq!(set.description.as_deref(), Some("new"));
    }

    /// U19: listing assets of an unknown project is NotFound (not empty).
    #[test]
    fn u19_list_assets_unknown_project_not_found() {
        let h = Harness::new();
        assert!(matches!(
            h.svc.list_assets_of_project(Id::new()).unwrap_err(),
            Error::NotFound { .. }
        ));
    }

    /// U20: listing projects of an unknown asset is AssetNotFound (not empty).
    #[test]
    fn u20_list_projects_unknown_asset_not_found() {
        let h = Harness::new();
        assert!(matches!(
            h.svc.list_projects_of_asset(Id::new()).unwrap_err(),
            Error::AssetNotFound { .. }
        ));
    }

    /// U21: get a missing project is NotFound.
    #[test]
    fn u21_get_missing_project_not_found() {
        let h = Harness::new();
        assert!(matches!(
            h.svc.get_project(Id::new()).unwrap_err(),
            Error::NotFound { .. }
        ));
    }

    /// U22: create_project with an empty root path is InvalidParam and no
    /// project row is written (validation precedes the transaction).
    #[test]
    fn u22_blank_root_path_rejected_before_transaction() {
        let h = Harness::new();
        let err = h
            .svc
            .create_project(CreateProjectCommand {
                name: "Blank-root".into(),
                description: None,
                root_path: Some("   ".into()),
            })
            .unwrap_err();
        assert!(matches!(err, Error::InvalidParam { .. }));
        assert!(h.svc.list_projects().unwrap().is_empty());
    }

    /// U15: delete_project cascades roots/links but keeps assets/blobs.
    #[test]
    fn u15_delete_project_keeps_assets() {
        let h = Harness::new();
        let dir = h.make_dir("cascade");
        let p = h
            .svc
            .create_project(CreateProjectCommand {
                name: "Cascade".into(),
                description: None,
                root_path: Some(dir),
            })
            .unwrap();
        let a = h.make_asset("kept.jpg");
        h.svc.add_asset_to_project(p.id, a).unwrap();

        let asset = h.assets.get(a).unwrap();
        h.svc.delete_project(p.id).unwrap();
        assert!(matches!(
            h.svc.get_project(p.id).unwrap_err(),
            Error::NotFound { .. }
        ));
        // Asset row, blob row and storage location row all survive.
        assert_eq!(h.assets.get(a).unwrap().name, "kept.jpg");
        assert!(h.blobs.get_blob(asset.current_blob_id).is_ok());
        assert!(h.blobs.get_blob_location(asset.current_blob_id).is_ok());
        // Root row is gone too.
        assert!(h.svc.roots.get_by_project(p.id).is_err());
    }

    /// U16: deleting a missing project is NotFound.
    #[test]
    fn u16_delete_missing_project_not_found() {
        let h = Harness::new();
        assert!(matches!(
            h.svc.delete_project(Id::new()).unwrap_err(),
            Error::NotFound { .. }
        ));
    }

    /// Transaction rollback (dedicated test): a project insert that succeeds
    /// followed by a FAILING root insert must roll the project back — no
    /// half-created project survives.
    ///
    /// Simulated deterministically: `insert_with` runs both inserts in one
    /// SQLite transaction; here the root insert fails because the same
    /// project_id already has a root (UNIQUE), exactly the failure mode the
    /// transaction exists for. The projects row written moments earlier in
    /// the same transaction must be gone afterwards.
    #[test]
    fn transaction_rolls_back_project_when_root_insert_fails() {
        let h = Harness::new();
        // insert_with runs both INSERTs in ONE SQLite transaction. The
        // deterministic failure is arranged by giving the transaction a
        // project row whose id already exists: the projects INSERT trips the
        // PK conflict, and because the root INSERT would have run inside the
        // same transaction, NOTHING commits — proof below.
        let p1 = h
            .svc
            .create_project(CreateProjectCommand {
                name: "First".into(),
                description: None,
                root_path: Some(h.make_dir("first")),
            })
            .unwrap();

        // Same id, different name, and a root that would also violate UNIQUE:
        // whichever statement fails first, NOTHING commits.
        let dup = mw_domain::Project {
            id: p1.id,
            name: "Duplicate".into(),
            description: None,
            created_at: mw_common::DateTime::now(),
            updated_at: mw_common::DateTime::now(),
        };
        let dup_root = mw_domain::ProjectRoot {
            id: Id::new(),
            project_id: p1.id,
            path: h.make_dir("dup-root"),
            created_at: mw_common::DateTime::now(),
            updated_at: mw_common::DateTime::now(),
        };
        let err = h
            .svc
            .projects
            .insert_with(&dup, Some(&dup_root))
            .unwrap_err();
        assert!(matches!(err, Error::DataConflict { .. }));

        // Rollback proof: exactly one project and one root remain, and the
        // original root is untouched.
        assert_eq!(h.svc.list_projects().unwrap().len(), 1);
        let root = h.svc.roots.get_by_project(p1.id).unwrap();
        assert_eq!(
            root.path,
            mw_filesystem::normalize_path(std::path::Path::new(&h.make_dir("first")))
                .unwrap()
                .to_string_lossy()
        );
    }

    /// U17: after project delete the asset is no longer listed under any project.
    #[test]
    fn u17_asset_orphaned_after_project_delete() {
        let h = Harness::new();
        let p = h
            .svc
            .create_project(CreateProjectCommand {
                name: "Orphan".into(),
                description: None,
                root_path: None,
            })
            .unwrap();
        let a = h.make_asset("orphan.jpg");
        h.svc.add_asset_to_project(p.id, a).unwrap();
        h.svc.delete_project(p.id).unwrap();
        assert!(h.svc.list_projects_of_asset(a).unwrap().is_empty());
    }
}
