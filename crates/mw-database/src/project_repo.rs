//! SQLite implementations of the project persistence ports
//! ([`ProjectRepository`], [`ProjectRootRepository`], [`ProjectAssetRepository`]).
//!
//! All writes return the row as the database read it back after the write —
//! never the in-memory input object. Duplicate links and the one-root rule
//! are enforced by the schema (migration 0007), and foreign-key errors are
//! surfaced as-is (never swallowed).

use std::sync::Arc;

use mw_common::{DateTime, Error, Id, Result};
use mw_domain::{Asset, Project, ProjectRoot};
use rusqlite::{OptionalExtension, params};

use crate::repository::{ProjectAssetRepository, ProjectRepository, ProjectRootRepository};
use crate::sqlite::{
    SqliteDatabase, col_err, db_err, parse_id_row, parse_ts_row, row_to_asset, to_param_ts,
};

const PROJECT_COLUMNS: &str = "id, name, description, created_at, updated_at";
const ROOT_COLUMNS: &str = "id, project_id, path, created_at, updated_at";

fn not_found_project(id: &Id) -> Error {
    Error::not_found(format!("project {id}"))
}

fn not_found_root(project_id: &Id) -> Error {
    Error::not_found(format!("project root for project {project_id}"))
}

/// Map a row of [`PROJECT_COLUMNS`].
pub fn row_to_project(row: &rusqlite::Row<'_>) -> rusqlite::Result<Project> {
    Ok(Project {
        id: parse_id_row(&row.get::<_, String>(0)?).map_err(col_err("id"))?,
        name: row.get(1)?,
        description: row.get(2)?,
        created_at: parse_ts_row(&row.get::<_, String>(3)?, "created_at")?,
        updated_at: parse_ts_row(&row.get::<_, String>(4)?, "updated_at")?,
    })
}

/// Map a row of [`ROOT_COLUMNS`].
pub fn row_to_root(row: &rusqlite::Row<'_>) -> rusqlite::Result<ProjectRoot> {
    Ok(ProjectRoot {
        id: parse_id_row(&row.get::<_, String>(0)?).map_err(col_err("id"))?,
        project_id: parse_id_row(&row.get::<_, String>(1)?).map_err(col_err("project_id"))?,
        path: row.get(2)?,
        created_at: parse_ts_row(&row.get::<_, String>(3)?, "created_at")?,
        updated_at: parse_ts_row(&row.get::<_, String>(4)?, "updated_at")?,
    })
}

/// SQLite implementation of [`ProjectRepository`].
#[derive(Clone)]
pub struct SqliteProjectRepository {
    db: Arc<SqliteDatabase>,
}

impl SqliteProjectRepository {
    pub fn new(db: Arc<SqliteDatabase>) -> Self {
        Self { db }
    }
}

impl ProjectRepository for SqliteProjectRepository {
    fn insert(&self, project: &Project) -> Result<()> {
        Project::validate_name(&project.name)?;
        self.db
            .handle()?
            .execute(
                &format!("INSERT INTO projects ({PROJECT_COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5)"),
                params![
                    project.id.to_string(),
                    project.name,
                    project.description.as_deref(),
                    to_param_ts(&project.created_at),
                    to_param_ts(&project.updated_at),
                ],
            )
            .map_err(|e| match e.sqlite_error_code() {
                Some(rusqlite::ffi::ErrorCode::ConstraintViolation) => Error::DataConflict {
                    reason: format!("project insert conflict for id '{}'", project.id),
                },
                // Everything else (including FK violations) surfaces as-is.
                _ => db_err(e),
            })?;
        Ok(())
    }

    fn get(&self, id: Id) -> Result<Project> {
        self.db
            .handle()?
            .query_row(
                &format!("SELECT {PROJECT_COLUMNS} FROM projects WHERE id = ?1"),
                params![id.to_string()],
                row_to_project,
            )
            .optional()
            .map_err(db_err)?
            .ok_or_else(|| not_found_project(&id))
    }

    fn list(&self) -> Result<Vec<Project>> {
        let conn = self.db.handle()?;
        let mut stmt = conn
            .prepare(&format!(
                "SELECT {PROJECT_COLUMNS} FROM projects ORDER BY created_at DESC, id"
            ))
            .map_err(db_err)?;
        let rows = stmt.query_map([], row_to_project).map_err(db_err)?;
        rows.collect::<rusqlite::Result<Vec<Project>>>()
            .map_err(db_err)
    }

    fn update(&self, project: &Project) -> Result<Project> {
        Project::validate_name(&project.name)?;
        let conn = self.db.handle()?;
        // One transaction: the UPDATE and the read-back are atomic, so the
        // returned project is exactly what the database committed.
        let tx = conn.unchecked_transaction().map_err(db_err)?;
        let changed = tx
            .execute(
                "UPDATE projects SET name = ?2, description = ?3, updated_at = ?4 WHERE id = ?1",
                params![
                    project.id.to_string(),
                    project.name,
                    project.description.as_deref(),
                    to_param_ts(&DateTime::now()),
                ],
            )
            .map_err(db_err)?;
        if changed == 0 {
            return Err(not_found_project(&project.id));
        }
        tx.query_row(
            &format!("SELECT {PROJECT_COLUMNS} FROM projects WHERE id = ?1"),
            params![project.id.to_string()],
            row_to_project,
        )
        .optional()
        .map_err(db_err)?
        .ok_or_else(|| not_found_project(&project.id))
    }

    fn delete(&self, id: Id) -> Result<()> {
        // Existence check first so a missing project is NotFound rather than
        // a silent no-op. Cascade to roots/project_assets is the schema's job;
        // assets and their blobs are untouched (FK direction is project-side).
        let conn = self.db.handle()?;
        let exists: bool = conn
            .query_row(
                "SELECT 1 FROM projects WHERE id = ?1",
                params![id.to_string()],
                |_| Ok(true),
            )
            .optional()
            .map_err(db_err)?
            .is_some();
        if !exists {
            return Err(not_found_project(&id));
        }
        conn.execute(
            "DELETE FROM projects WHERE id = ?1",
            params![id.to_string()],
        )
        .map_err(db_err)?;
        Ok(())
    }

    fn insert_with(&self, project: &Project, root: Option<&ProjectRoot>) -> Result<()> {
        // The atomic create step behind the CreateProject use case: the
        // project row and its optional root row share ONE transaction, so a
        // failing root insert rolls the project insert back — no
        // half-created project survives.
        let conn = self.db.handle()?;
        let tx = conn.unchecked_transaction().map_err(db_err)?;
        tx.execute(
            &format!("INSERT INTO projects ({PROJECT_COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5)"),
            params![
                project.id.to_string(),
                project.name,
                project.description.as_deref(),
                to_param_ts(&project.created_at),
                to_param_ts(&project.updated_at),
            ],
        )
        .map_err(|e| match e.sqlite_error_code() {
            Some(rusqlite::ffi::ErrorCode::ConstraintViolation) => Error::DataConflict {
                reason: format!("project insert conflict for id '{}'", project.id),
            },
            _ => db_err(e),
        })?;
        if let Some(root) = root {
            tx.execute(
                &format!("INSERT INTO project_roots ({ROOT_COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5)"),
                params![
                    root.id.to_string(),
                    root.project_id.to_string(),
                    root.path,
                    to_param_ts(&root.created_at),
                    to_param_ts(&root.updated_at),
                ],
            )
            .map_err(|e| match e.sqlite_error_code() {
                Some(rusqlite::ffi::ErrorCode::ConstraintViolation) => Error::DataConflict {
                    reason: format!(
                        "project {} already has a root (id '{}')",
                        root.project_id, root.id
                    ),
                },
                // FK violations surface as-is (and roll the tx back on drop).
                _ => db_err(e),
            })?;
        }
        tx.commit().map_err(db_err)?;
        Ok(())
    }
}

/// SQLite implementation of [`ProjectRootRepository`].
#[derive(Clone)]
pub struct SqliteProjectRootRepository {
    db: Arc<SqliteDatabase>,
}

impl SqliteProjectRootRepository {
    pub fn new(db: Arc<SqliteDatabase>) -> Self {
        Self { db }
    }
}

impl ProjectRootRepository for SqliteProjectRootRepository {
    fn insert(&self, root: &ProjectRoot) -> Result<()> {
        ProjectRoot::validate_path(&root.path)?;
        self.db
            .handle()?
            .execute(
                &format!("INSERT INTO project_roots ({ROOT_COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5)"),
                params![
                    root.id.to_string(),
                    root.project_id.to_string(),
                    root.path,
                    to_param_ts(&root.created_at),
                    to_param_ts(&root.updated_at),
                ],
            )
            .map_err(|e| match e.sqlite_error_code() {
                // The UNIQUE project_id constraint: one project, one root.
                Some(rusqlite::ffi::ErrorCode::ConstraintViolation) => Error::DataConflict {
                    reason: format!(
                        "project {} already has a root (id '{}')",
                        root.project_id, root.id
                    ),
                },
                // FK violations (unknown project) surface as-is.
                _ => db_err(e),
            })?;
        Ok(())
    }

    fn get_by_project(&self, project_id: Id) -> Result<ProjectRoot> {
        self.db
            .handle()?
            .query_row(
                &format!("SELECT {ROOT_COLUMNS} FROM project_roots WHERE project_id = ?1"),
                params![project_id.to_string()],
                row_to_root,
            )
            .optional()
            .map_err(db_err)?
            .ok_or_else(|| not_found_root(&project_id))
    }

    fn update_path(&self, project_id: Id, new_path: &str) -> Result<ProjectRoot> {
        ProjectRoot::validate_path(new_path)?;
        let conn = self.db.handle()?;
        let tx = conn.unchecked_transaction().map_err(db_err)?;
        let changed = tx
            .execute(
                "UPDATE project_roots SET path = ?2, updated_at = ?3 WHERE project_id = ?1",
                params![
                    project_id.to_string(),
                    new_path,
                    to_param_ts(&DateTime::now()),
                ],
            )
            .map_err(db_err)?;
        if changed == 0 {
            return Err(not_found_root(&project_id));
        }
        // Same row, new path — the root id is preserved by construction.
        tx.query_row(
            &format!("SELECT {ROOT_COLUMNS} FROM project_roots WHERE project_id = ?1"),
            params![project_id.to_string()],
            row_to_root,
        )
        .optional()
        .map_err(db_err)?
        .ok_or_else(|| not_found_root(&project_id))
    }

    fn delete(&self, project_id: Id) -> Result<()> {
        let changed = self
            .db
            .handle()?
            .execute(
                "DELETE FROM project_roots WHERE project_id = ?1",
                params![project_id.to_string()],
            )
            .map_err(db_err)?;
        if changed == 0 {
            return Err(not_found_root(&project_id));
        }
        Ok(())
    }
}

/// SQLite implementation of [`ProjectAssetRepository`].
#[derive(Clone)]
pub struct SqliteProjectAssetRepository {
    db: Arc<SqliteDatabase>,
}

impl SqliteProjectAssetRepository {
    pub fn new(db: Arc<SqliteDatabase>) -> Self {
        Self { db }
    }

    /// Shared query body: the asset must exist; its links are returned
    /// regardless of soft-delete state (callers decide the policy).
    fn list_projects_by_asset_inner(&self, asset_id: Id) -> Result<Vec<Project>> {
        let conn = self.db.handle()?;
        // Verify the asset exists so a bad id is NotFound, not an empty list.
        let exists: bool = conn
            .query_row(
                "SELECT 1 FROM assets WHERE id = ?1",
                params![asset_id.to_string()],
                |_| Ok(true),
            )
            .optional()
            .map_err(db_err)?
            .is_some();
        if !exists {
            return Err(Error::AssetNotFound {
                asset_id: asset_id.to_string(),
            });
        }
        let mut stmt = conn
            .prepare(
                "SELECT p.id, p.name, p.description, p.created_at, p.updated_at \
                 FROM project_assets pa \
                 JOIN projects p ON p.id = pa.project_id \
                 WHERE pa.asset_id = ?1 \
                 ORDER BY pa.created_at ASC, p.id",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![asset_id.to_string()], row_to_project)
            .map_err(db_err)?;
        rows.collect::<rusqlite::Result<Vec<Project>>>()
            .map_err(db_err)
    }
}

impl ProjectAssetRepository for SqliteProjectAssetRepository {
    fn add(&self, project_id: Id, asset_id: Id) -> Result<()> {
        let conn = self.db.handle()?;
        // One transaction: both existence checks and the insert are atomic,
        // so a half-linked pair can never survive an error.
        let tx = conn.unchecked_transaction().map_err(db_err)?;
        for (table, id, what) in [
            ("projects", &project_id, "project"),
            ("assets", &asset_id, "asset"),
        ] {
            let exists: bool = tx
                .query_row(
                    &format!("SELECT 1 FROM {table} WHERE id = ?1"),
                    params![id.to_string()],
                    |_| Ok(true),
                )
                .optional()
                .map_err(db_err)?
                .is_some();
            if !exists {
                return Err(Error::not_found(format!("{what} {id}")));
            }
        }
        // Idempotent by explicit design: ON CONFLICT DO NOTHING makes
        // re-linking an existing pair a no-op success. The composite PK is
        // the duplicate guard; FK errors surface as database errors, never
        // swallowed.
        tx.execute(
            "INSERT INTO project_assets (project_id, asset_id, created_at) \
             VALUES (?1, ?2, ?3) ON CONFLICT (project_id, asset_id) DO NOTHING",
            params![
                project_id.to_string(),
                asset_id.to_string(),
                to_param_ts(&DateTime::now()),
            ],
        )
        .map_err(db_err)?;
        tx.commit().map_err(db_err)?;
        Ok(())
    }

    fn remove(&self, project_id: Id, asset_id: Id) -> Result<()> {
        // Idempotent: deleting a link that is not there is a no-op success,
        // matching the UI semantic "unlink" (the asset itself is untouched).
        self.db
            .handle()?
            .execute(
                "DELETE FROM project_assets WHERE project_id = ?1 AND asset_id = ?2",
                params![project_id.to_string(), asset_id.to_string()],
            )
            .map_err(db_err)?;
        Ok(())
    }

    fn list_assets_by_project(&self, project_id: Id) -> Result<Vec<Asset>> {
        let conn = self.db.handle()?;
        // Verify the project exists so a bad id is NotFound, not an empty list.
        let exists: bool = conn
            .query_row(
                "SELECT 1 FROM projects WHERE id = ?1",
                params![project_id.to_string()],
                |_| Ok(true),
            )
            .optional()
            .map_err(db_err)?
            .is_some();
        if !exists {
            return Err(not_found_project(&project_id));
        }
        // Soft-deleted assets are excluded, mirroring AssetFilter::default().
        let mut stmt = conn
            .prepare(
                "SELECT a.id, a.name, a.mime_type, a.current_blob_id, a.latest_version, \
                 a.created_at, a.updated_at, a.deleted_at, \
                 a.display_name, a.description, a.notes, a.source, a.author, a.source_url, \
                 a.imported_at, a.uploader \
                 FROM project_assets pa \
                 JOIN assets a ON a.id = pa.asset_id \
                 WHERE pa.project_id = ?1 AND a.deleted_at IS NULL \
                 ORDER BY pa.created_at ASC, a.id",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![project_id.to_string()], row_to_asset)
            .map_err(db_err)?;
        rows.collect::<rusqlite::Result<Vec<Asset>>>()
            .map_err(db_err)
    }

    fn list_projects_by_asset(&self, asset_id: Id) -> Result<Vec<Project>> {
        // Decision B (2026-12-19): a soft-deleted asset keeps its historical
        // links, but the default query hides them. Deleted assets still
        // resolve (AssetNotFound only for a truly missing row); they simply
        // report no active membership.
        let deleted = self.asset_is_soft_deleted(asset_id)?;
        if deleted {
            return Ok(Vec::new());
        }
        self.list_projects_by_asset_inner(asset_id)
    }

    fn list_projects_by_asset_including_deleted(&self, asset_id: Id) -> Result<Vec<Project>> {
        // Historical view: links are reported even for a soft-deleted asset.
        self.list_projects_by_asset_inner(asset_id)
    }

    fn asset_is_soft_deleted(&self, asset_id: Id) -> Result<bool> {
        // Outer Option = row existence; inner Option = deleted_at value.
        let row: Option<Option<String>> = self
            .db
            .handle()?
            .query_row(
                "SELECT deleted_at FROM assets WHERE id = ?1",
                params![asset_id.to_string()],
                |r| r.get::<_, Option<String>>(0),
            )
            .optional()
            .map_err(db_err)?;
        match row {
            // Missing asset: AssetNotFound, never silently "not deleted".
            None => Err(Error::AssetNotFound {
                asset_id: asset_id.to_string(),
            }),
            Some(deleted_at) => Ok(deleted_at.is_some()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blob_repo::BlobRepository;
    use crate::repository::AssetRepository;
    use mw_domain::{NewProject, NewProjectRoot};

    fn db() -> Arc<SqliteDatabase> {
        Arc::new(SqliteDatabase::open_in_memory().unwrap())
    }

    fn projects(d: &Arc<SqliteDatabase>) -> SqliteProjectRepository {
        SqliteProjectRepository::new(Arc::clone(d))
    }

    fn roots(d: &Arc<SqliteDatabase>) -> SqliteProjectRootRepository {
        SqliteProjectRootRepository::new(Arc::clone(d))
    }

    fn links(d: &Arc<SqliteDatabase>) -> SqliteProjectAssetRepository {
        SqliteProjectAssetRepository::new(Arc::clone(d))
    }

    fn make_project(d: &Arc<SqliteDatabase>, name: &str) -> Project {
        let p = Project::new(NewProject {
            name: name.into(),
            description: None,
        })
        .unwrap();
        projects(d).insert(&p).unwrap();
        p
    }

    /// A minimal asset row (location + blob + asset) for link tests.
    fn make_asset(d: &Arc<SqliteDatabase>, name: &str) -> Id {
        use mw_domain::{Blob, StorageLocation};

        let repo = crate::sqlite::SqliteAssetRepository::new(Arc::clone(d));
        let blobs = crate::sqlite::SqliteBlobRepository::new(Arc::clone(d));
        let asset = Asset::new(mw_domain::NewAsset {
            name: name.into(),
            mime_type: "image/jpeg".into(),
            current_blob_id: Id::new(),
        })
        .unwrap();
        let loc_id = blobs
            .upsert_storage_location(&StorageLocation::managed(format!("/store/{}", Id::new())))
            .unwrap();
        blobs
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
        repo.insert(&asset).unwrap();
        asset.id
    }

    // ---- R01–R05: project CRUD ----

    /// R01: create + get roundtrip, description read back.
    #[test]
    fn r01_project_create_and_get() {
        let d = db();
        let p = Project::new(NewProject {
            name: "Trip".into(),
            description: Some("2026".into()),
        })
        .unwrap();
        projects(&d).insert(&p).unwrap();
        let back = projects(&d).get(p.id).unwrap();
        assert_eq!(back, p);
    }

    /// R02: blank name is rejected at the repository (domain rule).
    #[test]
    fn r02_blank_name_rejected() {
        let d = db();
        let mut p = Project::new(NewProject {
            name: "ok".into(),
            description: None,
        })
        .unwrap();
        p.name = "   ".into();
        assert!(projects(&d).insert(&p).is_err());
    }

    /// R03: get a missing project is NotFound.
    #[test]
    fn r03_missing_project_not_found() {
        let d = db();
        let err = projects(&d).get(Id::new()).unwrap_err();
        assert!(matches!(err, Error::NotFound { .. }));
    }

    /// R04: update returns the DB read-back (not the in-memory object),
    /// and a missing project is NotFound.
    #[test]
    fn r04_update_returns_persisted_state() {
        let d = db();
        let p = make_project(&d, "before");
        let mut edited = p.clone();
        edited.name = "after".into();
        edited.description = Some("new".into());
        let returned = projects(&d).update(&edited).unwrap();
        assert_eq!(returned.name, "after");
        assert_eq!(returned.description.as_deref(), Some("new"));
        assert!(returned.updated_at.inner() >= p.updated_at.inner());

        let mut ghost = p.clone();
        ghost.id = Id::new();
        assert!(matches!(
            projects(&d).update(&ghost).unwrap_err(),
            Error::NotFound { .. }
        ));
    }

    /// R05: duplicate names are allowed (no uniqueness on projects.name).
    #[test]
    fn r05_duplicate_names_allowed() {
        let d = db();
        make_project(&d, "same");
        make_project(&d, "same");
        assert_eq!(projects(&d).list().unwrap().len(), 2);
    }

    // ---- R06–R08: root CRUD ----

    /// R06: create + get-by-project roundtrip.
    #[test]
    fn r06_root_create_and_get() {
        let d = db();
        let p = make_project(&d, "rooted");
        let root = ProjectRoot::new(NewProjectRoot {
            project_id: p.id,
            path: "/tmp/rooted".into(),
        })
        .unwrap();
        roots(&d).insert(&root).unwrap();
        let back = roots(&d).get_by_project(p.id).unwrap();
        assert_eq!(back, root);
    }

    /// R07: a second root for the same project is a DataConflict (UNIQUE).
    #[test]
    fn r07_second_root_is_conflict() {
        let d = db();
        let p = make_project(&d, "one-root");
        let r1 = ProjectRoot::new(NewProjectRoot {
            project_id: p.id,
            path: "/tmp/one".into(),
        })
        .unwrap();
        roots(&d).insert(&r1).unwrap();
        let r2 = ProjectRoot::new(NewProjectRoot {
            project_id: p.id,
            path: "/tmp/two".into(),
        })
        .unwrap();
        let err = roots(&d).insert(&r2).unwrap_err();
        assert!(matches!(err, Error::DataConflict { .. }));
    }

    /// R08: update_path keeps the root id; missing root is NotFound.
    #[test]
    fn r08_update_path_keeps_id() {
        let d = db();
        let p = make_project(&d, "moved");
        let root = ProjectRoot::new(NewProjectRoot {
            project_id: p.id,
            path: "/tmp/before".into(),
        })
        .unwrap();
        roots(&d).insert(&root).unwrap();

        let returned = roots(&d).update_path(p.id, "/tmp/after").unwrap();
        assert_eq!(returned.id, root.id, "root id must be preserved");
        assert_eq!(returned.path, "/tmp/after");

        let err = roots(&d).update_path(Id::new(), "/tmp/x").unwrap_err();
        assert!(matches!(err, Error::NotFound { .. }));
    }

    // ---- R09–R14: asset links ----

    /// R09: add + bidirectional listing.
    #[test]
    fn r09_add_and_list_both_ways() {
        let d = db();
        let p = make_project(&d, "linked");
        let a1 = make_asset(&d, "one.jpg");
        let a2 = make_asset(&d, "two.jpg");
        links(&d).add(p.id, a1).unwrap();
        links(&d).add(p.id, a2).unwrap();

        let assets = links(&d).list_assets_by_project(p.id).unwrap();
        assert_eq!(assets.len(), 2);
        let back = links(&d).list_projects_by_asset(a1).unwrap();
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].id, p.id);
    }

    /// R10: adding the same pair twice is idempotent (one link row).
    #[test]
    fn r10_duplicate_link_is_idempotent() {
        let d = db();
        let p = make_project(&d, "dup");
        let a = make_asset(&d, "dup.jpg");
        links(&d).add(p.id, a).unwrap();
        links(&d).add(p.id, a).unwrap();
        let count: i64 = d
            .handle()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM project_assets WHERE project_id = ?1 AND asset_id = ?2",
                params![p.id.to_string(), a.to_string()],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, 1);
    }

    /// R11: linking an unknown project or asset is NotFound (FK not swallowed).
    #[test]
    fn r11_unknown_side_is_not_found() {
        let d = db();
        let p = make_project(&d, "half");
        let err = links(&d)
            .add(Id::new(), make_asset(&d, "ok.jpg"))
            .unwrap_err();
        assert!(matches!(err, Error::NotFound { .. }));
        let err = links(&d).add(p.id, Id::new()).unwrap_err();
        assert!(matches!(err, Error::NotFound { .. }));
    }

    /// R12: remove is idempotent and only deletes the link row.
    #[test]
    fn r12_remove_is_idempotent_and_link_only() {
        let d = db();
        let p = make_project(&d, "unlink");
        let a = make_asset(&d, "keep.jpg");
        links(&d).add(p.id, a).unwrap();
        links(&d).remove(p.id, a).unwrap();
        links(&d).remove(p.id, a).unwrap(); // second remove: no-op success
        assert!(links(&d).list_assets_by_project(p.id).unwrap().is_empty());
        // The asset itself survives.
        let repo = crate::sqlite::SqliteAssetRepository::new(Arc::clone(&d));
        assert_eq!(repo.get(a).unwrap().name, "keep.jpg");
    }

    /// R13: soft-deleting an asset hides it from project listings but the
    /// link row itself is not removed.
    #[test]
    fn r13_soft_deleted_asset_hidden_but_link_kept() {
        let d = db();
        let p = make_project(&d, "gone");
        let a = make_asset(&d, "gone.jpg");
        links(&d).add(p.id, a).unwrap();
        crate::sqlite::SqliteAssetRepository::new(Arc::clone(&d))
            .soft_delete(a)
            .unwrap();

        assert!(links(&d).list_assets_by_project(p.id).unwrap().is_empty());
        // The link row remains (soft delete must not delete links).
        let count: i64 = d
            .handle()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM project_assets", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 1);
        // And the repo reports it as soft-deleted.
        assert!(links(&d).asset_is_soft_deleted(a).unwrap());
    }

    /// R14: deleting a project cascades to its root and its links, but
    /// leaves assets untouched.
    #[test]
    fn r14_delete_project_cascades_but_spares_assets() {
        let d = db();
        let p = make_project(&d, "cascade");
        let root = ProjectRoot::new(NewProjectRoot {
            project_id: p.id,
            path: "/tmp/cascade".into(),
        })
        .unwrap();
        roots(&d).insert(&root).unwrap();
        let a = make_asset(&d, "spared.jpg");
        links(&d).add(p.id, a).unwrap();

        projects(&d).delete(p.id).unwrap();

        let count_roots: i64 = d
            .handle()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM project_roots WHERE project_id = ?1",
                params![p.id.to_string()],
                |row| row.get(0),
            )
            .unwrap();
        let count_links: i64 = d
            .handle()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM project_assets WHERE project_id = ?1",
                params![p.id.to_string()],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count_roots, 0);
        assert_eq!(count_links, 0);
        // Asset row untouched.
        let repo = crate::sqlite::SqliteAssetRepository::new(Arc::clone(&d));
        assert_eq!(repo.get(a).unwrap().id, a);
    }
}
