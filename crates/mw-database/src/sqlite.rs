//! SQLite connection management and the repository implementations.
//!
//! Every repository below borrows the shared connection guarded by a mutex.
//! Writes go through `transaction()` (see `mw_application`) so a failed
//! import leaves no partial asset/blob/version rows.

use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

use mw_common::{DateTime, Error, Id, Result};
use mw_domain::{
    Asset, AssetMetadata, AssetMetadataPatch, AssetVersion, Blob, ReferenceObservation,
    StorageLocation, StorageMode, StorageStatus,
};
use rusqlite::{Connection, OptionalExtension, params};

use crate::blob_repo::{BlobRepository, ReferenceObservationRepository, StorageStatusRepository};
use crate::migrations::migrate;
use crate::repository::{AssetFilter, AssetRepository, AssetVersionRepository};

/// Owns the SQLite connection and applies pending migrations on open.
/// Cloning shares the same underlying connection (Arc<Mutex<Connection>>).
pub struct SqliteDatabase {
    conn: Arc<Mutex<Connection>>,
}

impl Clone for SqliteDatabase {
    fn clone(&self) -> Self {
        Self {
            conn: Arc::clone(&self.conn),
        }
    }
}

impl SqliteDatabase {
    /// Open (or create) a database file and apply pending migrations.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let conn = Connection::open(path).map_err(db_err)?;
        Self::with_connection(conn)
    }

    /// Open a purely in-memory database with migrations applied.
    /// Each call gets its own private database — handy for tests.
    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory().map_err(db_err)?;
        Self::with_connection(conn)
    }

    fn with_connection(conn: Connection) -> Result<Self> {
        conn.execute_batch("PRAGMA foreign_keys = ON;")
            .map_err(db_err)?;
        let db = Self {
            conn: Arc::new(Mutex::new(conn)),
        };
        // Migration 0004 toggles PRAGMA foreign_keys itself; re-assert the
        // invariant here so every later statement on this connection is FK-checked.
        db.execute_batch("PRAGMA foreign_keys = ON;")?;
        migrate(&db.handle_unchecked())?;
        db.execute_batch("PRAGMA foreign_keys = ON;")?;
        Ok(db)
    }

    /// Borrow the underlying connection (for tests / health checks).
    pub fn handle(&self) -> Result<MutexGuard<'_, Connection>> {
        self.conn.lock().map_err(|e| Error::Database {
            source: mw_common::rusqlite_shim::DbError(format!("connection poisoned: {e}")),
        })
    }

    /// Run a batch of SQL outside of any transaction. Used for the FK pragma
    /// re-assert above, which is a no-op inside a transaction.
    pub fn execute_batch(&self, sql: &str) -> Result<()> {
        self.handle()?.execute_batch(sql).map_err(db_err)
    }

    /// Raw handle without the Result wrapper (used while constructing, where
    /// a poisoned lock cannot yet occur).
    pub(crate) fn handle_unchecked(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Health check: verify the connection answers a trivial query.
    pub fn health_check(&self) -> Result<()> {
        let ok: i64 = self
            .handle()?
            .query_row("SELECT 1", [], |row| row.get(0))
            .map_err(db_err)?;
        if ok == 1 {
            Ok(())
        } else {
            Err(Error::Database {
                source: mw_common::rusqlite_shim::DbError("unexpected health result".into()),
            })
        }
    }
}

pub(crate) fn db_err(e: rusqlite::Error) -> Error {
    Error::Database {
        source: mw_common::rusqlite_shim::DbError(e.to_string()),
    }
}

pub(crate) fn to_param_ts(dt: &DateTime) -> String {
    dt.to_rfc3339()
}

pub(crate) fn parse_ts(s: &str) -> Result<DateTime> {
    chrono::DateTime::parse_from_rfc3339(s)
        .map(|dt| DateTime::from_utc(dt.with_timezone(&chrono::Utc)))
        .map_err(|e| Error::InvalidParam {
            message: format!("bad timestamp '{s}': {e}"),
        })
}

pub(crate) fn parse_id(s: &str) -> Result<Id> {
    Id::parse(s)
}

/// Parse a UUID stored by another repository module (rusqlite-flavoured).
pub(crate) fn parse_id_row(s: &str) -> rusqlite::Result<Id> {
    uuid_row(s).map(Id::from_uuid).ok_or_else(|| {
        let source: Box<dyn std::error::Error + Send + Sync> = format!("invalid uuid '{s}'").into();
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, source)
    })
}

fn uuid_row(s: &str) -> Option<uuid::Uuid> {
    uuid::Uuid::parse_str(s).ok()
}

const ASSET_COLUMNS: &str = "id, name, mime_type, current_blob_id, latest_version, \
     created_at, updated_at, deleted_at, \
     display_name, description, notes, source, author, source_url, imported_at, uploader";

// ---------------------------------------------------------------------------
// Assets
// ---------------------------------------------------------------------------

/// SQLite implementation of [`AssetRepository`].
#[derive(Clone)]
pub struct SqliteAssetRepository {
    db: Arc<SqliteDatabase>,
}

impl SqliteAssetRepository {
    pub fn new(db: Arc<SqliteDatabase>) -> Self {
        Self { db }
    }
}

impl AssetRepository for SqliteAssetRepository {
    fn insert(&self, asset: &Asset) -> Result<()> {
        // Domain rule check (empty names are invalid parameters).
        Asset::validate_name(&asset.name)?;

        self.db
            .handle()?
            .execute(
                &format!(
                    "INSERT INTO assets ({ASSET_COLUMNS}) VALUES \
                     (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)"
                ),
                params![
                    asset.id.to_string(),
                    asset.name,
                    asset.mime_type,
                    asset.current_blob_id.to_string(),
                    asset.latest_version as i64,
                    to_param_ts(&asset.created_at),
                    to_param_ts(&asset.updated_at),
                    asset.deleted_at.as_ref().map(to_param_ts),
                    asset.metadata.display_name.as_deref(),
                    asset.metadata.description.as_deref(),
                    asset.metadata.notes.as_deref(),
                    asset.metadata.source.as_deref(),
                    asset.metadata.author.as_deref(),
                    asset.metadata.source_url.as_deref(),
                    asset.metadata.imported_at.as_ref().map(to_param_ts),
                    asset.metadata.uploader.as_deref(),
                ],
            )
            .map_err(|e| match e.sqlite_error_code() {
                // The primary key is the only uniqueness constraint on assets
                // (a duplicate name is allowed — see migration 0004), so any
                // constraint violation here is a genuine id conflict.
                Some(rusqlite::ffi::ErrorCode::ConstraintViolation) => Error::DataConflict {
                    reason: format!("asset insert conflict for id '{}'", asset.id),
                },
                _ => db_err(e),
            })?;
        Ok(())
    }

    fn get(&self, id: Id) -> Result<Asset> {
        let conn = self.db.handle()?;
        let row = conn
            .query_row(
                &format!("SELECT {ASSET_COLUMNS} FROM assets WHERE id = ?1"),
                params![id.to_string()],
                row_to_asset,
            )
            .optional()
            .map_err(db_err)?;
        match row {
            Some(asset) if asset.is_deleted() => Err(not_found_asset(&id)),
            Some(asset) => Ok(asset),
            None => Err(not_found_asset(&id)),
        }
    }

    fn list(&self, filter: &AssetFilter) -> Result<Vec<Asset>> {
        let mut sql = format!("SELECT {ASSET_COLUMNS} FROM assets");
        let mut clauses: Vec<&str> = Vec::new();
        if !filter.include_deleted {
            clauses.push("deleted_at IS NULL");
        }
        if filter.name_contains.is_some() {
            clauses.push("name LIKE ?1");
        }
        if !clauses.is_empty() {
            sql.push_str(" WHERE ");
            sql.push_str(&clauses.join(" AND "));
        }
        sql.push_str(" ORDER BY created_at DESC, id");
        if let Some(limit) = filter.limit {
            sql.push_str(&format!(" LIMIT {limit}"));
        }

        let conn = self.db.handle()?;
        let mut stmt = conn.prepare(&sql).map_err(db_err)?;
        let rows = match &filter.name_contains {
            Some(needle) => stmt
                .query_map(params![format!("%{needle}%")], row_to_asset)
                .map_err(db_err)?,
            None => stmt.query_map([], row_to_asset).map_err(db_err)?,
        };
        rows.collect::<rusqlite::Result<Vec<Asset>>>()
            .map_err(db_err)
    }

    fn update(&self, asset: &Asset) -> Result<()> {
        Asset::validate_name(&asset.name)?;
        let changed = self
            .db
            .handle()?
            .execute(
                "UPDATE assets SET name = ?2, mime_type = ?3, current_blob_id = ?4, \
             latest_version = ?5, updated_at = ?6, deleted_at = ?7 WHERE id = ?1",
                params![
                    asset.id.to_string(),
                    asset.name,
                    asset.mime_type,
                    asset.current_blob_id.to_string(),
                    asset.latest_version as i64,
                    to_param_ts(&asset.updated_at),
                    asset.deleted_at.as_ref().map(to_param_ts),
                ],
            )
            .map_err(db_err)?;
        if changed == 0 {
            return Err(not_found_asset(&asset.id));
        }
        Ok(())
    }

    fn soft_delete(&self, id: Id) -> Result<()> {
        let now = to_param_ts(&DateTime::now());
        let changed = self
            .db
            .handle()?
            .execute(
                "UPDATE assets SET deleted_at = ?2, updated_at = ?2 WHERE id = ?1 \
                    AND deleted_at IS NULL",
                params![id.to_string(), now],
            )
            .map_err(db_err)?;
        if changed == 0 {
            return Err(not_found_asset(&id));
        }
        Ok(())
    }

    fn update_metadata(&self, id: Id, patch: &AssetMetadataPatch) -> Result<AssetMetadata> {
        let conn = self.db.handle()?;
        // A single transaction: the UPDATE and the read-back are atomic, so
        // the returned metadata is exactly what the database committed.
        let tx = conn.unchecked_transaction().map_err(db_err)?;

        // Verify existence first so a missing asset surfaces as AssetNotFound
        // instead of a silent no-op write.
        let exists: bool = tx
            .query_row(
                "SELECT 1 FROM assets WHERE id = ?1",
                params![id.to_string()],
                |_| Ok(true),
            )
            .optional()
            .map_err(db_err)?
            .is_some();
        if !exists {
            return Err(not_found_asset(&id));
        }

        // Build the SET list dynamically: only patch-supplied fields appear,
        // so untouched fields keep their stored value. Semantics per field:
        // outer None = skip, Some(Some(v)) = write the value, Some(None) =
        // write NULL.
        // Explicit `?N` placeholders: a bare `?` in the SET list would be
        // treated as an anonymous autoincrement parameter and the numbered
        // bindings (?1 for the id, ?N for updated_at) would land wrong.
        let mut sets: Vec<String> = Vec::new();
        let mut values: Vec<Option<String>> = Vec::new();
        let mut next_index = 2usize;
        for (col, value) in [
            ("display_name", &patch.display_name),
            ("description", &patch.description),
            ("notes", &patch.notes),
            ("source", &patch.source),
            ("author", &patch.author),
            ("source_url", &patch.source_url),
        ] {
            if let Some(inner) = value {
                sets.push(format!("{col} = ?{next_index}"));
                values.push(inner.clone());
                next_index += 1;
            }
        }
        if let Some(inner) = &patch.imported_at {
            sets.push(format!("imported_at = ?{next_index}"));
            values.push(inner.as_ref().map(to_param_ts));
            next_index += 1;
        }
        if let Some(inner) = &patch.uploader {
            sets.push(format!("uploader = ?{next_index}"));
            values.push(inner.clone());
            next_index += 1;
        }

        let metadata = if sets.is_empty() {
            // Nothing supplied: read the stored metadata back unchanged.
            tx.query_row(
                "SELECT display_name, description, notes, source, author, source_url, \
                 imported_at, uploader FROM assets WHERE id = ?1",
                params![id.to_string()],
                row_to_metadata,
            )
            .optional()
            .map_err(db_err)?
            .ok_or_else(|| not_found_asset(&id))?
        } else {
            // ?1 = id, then the per-field placeholders collected above;
            // updated_at binds to the next index (next_index after the loop).
            let sql = format!(
                "UPDATE assets SET {}, updated_at = ?{} WHERE id = ?1",
                sets.join(", "),
                next_index
            );
            let mut stmt = tx.prepare(&sql).map_err(db_err)?;
            let args: Vec<Option<String>> = std::iter::once(Some(id.to_string()))
                .chain(values)
                .chain(Some(Some(to_param_ts(&DateTime::now()))))
                .collect();
            stmt.execute(rusqlite::params_from_iter(args.iter().cloned()))
                .map_err(db_err)?;
            drop(stmt);

            // Read the metadata back from inside the transaction — the
            // committed state, never the in-memory patch.
            let mut stmt = tx
                .prepare(
                    "SELECT display_name, description, notes, source, author, source_url, \
                     imported_at, uploader FROM assets WHERE id = ?1",
                )
                .map_err(db_err)?;
            stmt.query_row(params![id.to_string()], row_to_metadata)
                .optional()
                .map_err(db_err)?
                .ok_or_else(|| not_found_asset(&id))?
        };

        tx.commit().map_err(db_err)?;
        Ok(metadata)
    }

    fn record_version(&self, asset: &Asset, version: &AssetVersion) -> Result<()> {
        version.validate()?;
        if version.version != asset.latest_version {
            return Err(Error::DataConflict {
                reason: format!(
                    "version {} does not match asset's latest_version {}",
                    version.version, asset.latest_version
                ),
            });
        }
        if version.asset_id != asset.id {
            return Err(Error::DataConflict {
                reason: format!(
                    "version belongs to asset {}, not {}",
                    version.asset_id, asset.id
                ),
            });
        }
        // Insert the version row first: if it collides we must not have
        // advanced the asset pointer. (SqliteAssetRepository does not own a
        // version repo; the insert is duplicated here as the shared write.)
        version.validate()?;
        self.db
            .handle()?
            .execute(
                "INSERT INTO asset_versions (asset_id, version, blob_id, size_bytes, \
                 note, source, created_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    version.asset_id.to_string(),
                    version.version as i64,
                    version.blob_id.to_string(),
                    version.size_bytes as i64,
                    version.note,
                    version.source,
                    to_param_ts(&version.created_at),
                ],
            )
            .map_err(|e| match e.sqlite_error_code() {
                Some(rusqlite::ffi::ErrorCode::ConstraintViolation) => Error::DataConflict {
                    reason: format!(
                        "asset {} version {} already exists",
                        version.asset_id, version.version
                    ),
                },
                _ => db_err(e),
            })?;
        let changed = self
            .db
            .handle()?
            .execute(
                "UPDATE assets SET current_blob_id = ?2, latest_version = ?3, \
                 updated_at = ?4 WHERE id = ?1",
                params![
                    asset.id.to_string(),
                    asset.current_blob_id.to_string(),
                    asset.latest_version as i64,
                    to_param_ts(&DateTime::now()),
                ],
            )
            .map_err(db_err)?;
        if changed == 0 {
            return Err(not_found_asset(&asset.id));
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Asset versions
// ---------------------------------------------------------------------------

/// SQLite implementation of [`AssetVersionRepository`].
#[derive(Clone)]
pub struct SqliteAssetVersionRepository {
    db: Arc<SqliteDatabase>,
}

impl SqliteAssetVersionRepository {
    pub fn new(db: Arc<SqliteDatabase>) -> Self {
        Self { db }
    }
}

impl AssetVersionRepository for SqliteAssetVersionRepository {
    fn insert_version(&self, version: &AssetVersion) -> Result<()> {
        version.validate()?;
        self.db
            .handle()?
            .execute(
                "INSERT INTO asset_versions (asset_id, version, blob_id, size_bytes, \
                 note, source, created_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    version.asset_id.to_string(),
                    version.version as i64,
                    version.blob_id.to_string(),
                    version.size_bytes as i64,
                    version.note,
                    version.source,
                    to_param_ts(&version.created_at),
                ],
            )
            .map_err(|e| match e.sqlite_error_code() {
                // PRIMARY KEY (asset_id, version) already existed: a retried
                // import must not silently become a different revision.
                Some(rusqlite::ffi::ErrorCode::ConstraintViolation) => Error::DataConflict {
                    reason: format!(
                        "asset {} version {} already exists",
                        version.asset_id, version.version
                    ),
                },
                _ => db_err(e),
            })?;
        Ok(())
    }

    fn list_versions(&self, asset_id: Id) -> Result<Vec<AssetVersion>> {
        read_versions(
            &self.db,
            "SELECT asset_id, version, blob_id, size_bytes, note, source, created_at \
             FROM asset_versions WHERE asset_id = ?1 ORDER BY version ASC",
            params![asset_id.to_string()],
        )
    }

    fn get_version(&self, asset_id: Id, version: u32) -> Result<AssetVersion> {
        read_versions(
            &self.db,
            "SELECT asset_id, version, blob_id, size_bytes, note, source, created_at \
             FROM asset_versions WHERE asset_id = ?1 AND version = ?2",
            params![asset_id.to_string(), version as i64],
        )?
        .into_iter()
        .next()
        .ok_or_else(|| Error::AssetNotFound {
            asset_id: format!("{asset_id} v{version}"),
        })
    }
}

fn read_versions(
    db: &SqliteDatabase,
    sql: &str,
    args: impl rusqlite::Params,
) -> Result<Vec<AssetVersion>> {
    let conn = db.handle()?;
    let mut stmt = conn.prepare(sql).map_err(db_err)?;
    let rows = stmt
        .query_map(args, |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<i64>>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, String>(6)?,
            ))
        })
        .map_err(db_err)?;

    let mut out = Vec::new();
    for row in rows {
        let (asset_id, version, blob_id, size, note, source, created) = row.map_err(db_err)?;
        let asset_id = parse_id(&asset_id)?;
        let created = parse_ts(&created)?;
        let size = size.map_or(0, |v| v as u64);
        out.push(AssetVersion::revision_with_source(
            asset_id,
            version as u32,
            parse_id(&blob_id)?,
            size,
            created,
            note,
            source,
        )?);
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Blobs
// ---------------------------------------------------------------------------

/// SQLite implementation of [`BlobRepository`] and the observation port.
#[derive(Clone)]
pub struct SqliteBlobRepository {
    db: Arc<SqliteDatabase>,
}

impl SqliteBlobRepository {
    pub fn new(db: Arc<SqliteDatabase>) -> Self {
        Self { db }
    }
}

impl BlobRepository for SqliteBlobRepository {
    fn upsert_storage_location(&self, location: &StorageLocation) -> Result<Id> {
        location.validate()?;
        let conn = self.db.handle()?;
        let existing: Option<String> = conn
            .query_row(
                "SELECT id FROM storage_locations WHERE mode = ?1 AND path = ?2",
                params![location.mode.as_str(), location.path],
                |row| row.get(0),
            )
            .optional()
            .map_err(db_err)?;
        if let Some(id) = existing {
            return parse_id(&id);
        }

        // Migration 0008 columns ride along: identity hints + status. The
        // timestamps default NULL and status defaults to the caller-supplied
        // value (constructors default to 'unverified', matching legacy rows).
        conn.execute(
            "INSERT INTO storage_locations \
             (id, mode, path, volume_id, fs_file_id, relative_path, status) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                location.id.to_string(),
                location.mode.as_str(),
                location.path,
                location.volume_id.as_deref(),
                location.fs_file_id.as_deref(),
                location.relative_path.as_deref(),
                location.status.as_str(),
            ],
        )
        .map_err(db_err)?;
        Ok(location.id)
    }

    fn insert_blob(&self, blob: &Blob, location_id: Id) -> Result<()> {
        self.db
            .handle()?
            .execute(
                "INSERT INTO blobs (id, size_bytes, mime_type, content_hash, location_id) \
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    blob.id.to_string(),
                    blob.size_bytes as i64,
                    blob.mime_type.as_deref(),
                    blob.content_hash.as_deref(),
                    location_id.to_string(),
                ],
            )
            .map_err(|e| match e.sqlite_error_code() {
                Some(rusqlite::ffi::ErrorCode::ConstraintViolation) => Error::DataConflict {
                    reason: format!("blob '{}' already exists", blob.id),
                },
                _ => db_err(e),
            })?;
        Ok(())
    }

    fn get_blob(&self, id: Id) -> Result<Blob> {
        let row = self
            .db
            .handle()?
            .query_row(
                "SELECT size_bytes, mime_type, content_hash, location_id FROM blobs \
                 WHERE id = ?1",
                params![id.to_string()],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)? as u64,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, String>(3)?,
                    ))
                },
            )
            .optional()
            .map_err(db_err)?
            .ok_or_else(|| Error::not_found(format!("blob {id}")))?;
        let (size_bytes, mime_type, content_hash, _location_id) = row;
        Ok(Blob {
            id,
            size_bytes,
            mime_type,
            content_hash,
        })
    }

    fn find_blob_by_hash(&self, content_hash: &str) -> Result<Option<Blob>> {
        let row = self
            .db
            .handle()?
            .query_row(
                "SELECT id, size_bytes, mime_type, content_hash FROM blobs \
                 WHERE content_hash = ?1 ORDER BY created_at ASC LIMIT 1",
                params![content_hash],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, i64>(1)? as u64,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, Option<String>>(3)?,
                    ))
                },
            )
            .optional()
            .map_err(db_err)?;
        match row {
            Some((id, size_bytes, mime_type, content_hash)) => Ok(Some(Blob {
                id: parse_id(&id)?,
                size_bytes,
                mime_type,
                content_hash,
            })),
            None => Ok(None),
        }
    }

    fn get_blob_location(&self, blob_id: Id) -> Result<StorageLocation> {
        let row = self
            .db
            .handle()?
            .query_row(
                "SELECT s.id, s.mode, s.path, s.volume_id, s.fs_file_id, s.relative_path, \
                        s.status, s.verified_at, s.checked_at \
                 FROM storage_locations s \
                 JOIN blobs b ON b.location_id = s.id WHERE b.id = ?1",
                params![blob_id.to_string()],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, Option<String>>(3)?,
                        row.get::<_, Option<String>>(4)?,
                        row.get::<_, Option<String>>(5)?,
                        row.get::<_, String>(6)?,
                        row.get::<_, Option<String>>(7)?,
                        row.get::<_, Option<String>>(8)?,
                    ))
                },
            )
            .optional()
            .map_err(db_err)?;
        let row = row.ok_or_else(|| Error::not_found(format!("location for blob {blob_id}")))?;
        row_to_storage_location(&row)
    }
}

/// The nine storage_locations columns as fetched by one row, in order:
/// id, mode, path, volume_id, fs_file_id, relative_path, status,
/// verified_at, checked_at.
type LocationRow = (
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    String,
    Option<String>,
    Option<String>,
);

/// Map a [`LocationRow`] to a domain [`StorageLocation`]. Shared by the
/// blob-location read and the status read-backs.
pub(crate) fn row_to_storage_location(row: &LocationRow) -> Result<StorageLocation> {
    let (id, mode, path, volume_id, fs_file_id, relative_path, status, verified_at, checked_at) =
        row;
    let mode = StorageMode::parse(mode).ok_or_else(|| Error::InvalidParam {
        message: format!("unknown storage mode '{mode}'"),
    })?;
    let status = StorageStatus::parse(status).ok_or_else(|| Error::InvalidParam {
        message: format!("unknown storage status '{status}'"),
    })?;
    Ok(StorageLocation {
        id: parse_id(id)?,
        mode,
        path: path.clone(),
        volume_id: volume_id.clone(),
        fs_file_id: fs_file_id.clone(),
        relative_path: relative_path.clone(),
        status,
        verified_at: verified_at.as_deref().map(parse_ts).transpose()?,
        checked_at: checked_at.as_deref().map(parse_ts).transpose()?,
    })
}

impl ReferenceObservationRepository for SqliteBlobRepository {
    fn upsert_observation(&self, observation: &ReferenceObservation) -> Result<()> {
        observation.validate()?;
        self.db
            .handle()?
            .execute(
                "INSERT INTO reference_observations (location_id, size_bytes, modified_at, \
                 observed_at) VALUES (?1, ?2, ?3, ?4) \
                 ON CONFLICT (location_id) DO UPDATE SET \
                     size_bytes = excluded.size_bytes, \
                     modified_at = excluded.modified_at, \
                     observed_at = excluded.observed_at",
                params![
                    observation.location_id.to_string(),
                    observation.size_bytes as i64,
                    to_param_ts(&observation.modified_at),
                    to_param_ts(&observation.observed_at),
                ],
            )
            .map_err(db_err)?;
        Ok(())
    }

    fn get_observation(&self, location_id: Id) -> Result<Option<ReferenceObservation>> {
        self.db
            .handle()?
            .query_row(
                "SELECT size_bytes, modified_at, observed_at FROM reference_observations \
                 WHERE location_id = ?1",
                params![location_id.to_string()],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)? as u64,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                },
            )
            .optional()
            .map_err(db_err)?
            .map(
                |(size, modified, observed)| -> Result<ReferenceObservation> {
                    Ok(ReferenceObservation {
                        location_id,
                        size_bytes: size,
                        modified_at: parse_ts(&modified)?,
                        observed_at: parse_ts(&observed)?,
                    })
                },
            )
            .transpose()
    }

    fn list_observations(&self) -> Result<Vec<ReferenceObservation>> {
        let conn = self.db.handle()?;
        let mut stmt = conn
            .prepare(
                "SELECT location_id, size_bytes, modified_at, observed_at \
                 FROM reference_observations",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)? as u64,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                ))
            })
            .map_err(db_err)?;

        let mut out = Vec::new();
        for row in rows {
            let (location_id, size, modified, observed) = row.map_err(db_err)?;
            out.push(ReferenceObservation {
                location_id: parse_id(&location_id)?,
                size_bytes: size,
                modified_at: parse_ts(&modified)?,
                observed_at: parse_ts(&observed)?,
            });
        }
        Ok(out)
    }
}

/// SQLite implementation of the location status port (migration 0008).
#[derive(Clone)]
pub struct SqliteStorageStatusRepository {
    db: Arc<SqliteDatabase>,
}

impl SqliteStorageStatusRepository {
    pub fn new(db: Arc<SqliteDatabase>) -> Self {
        Self { db }
    }

    /// Fetch one location by id as the full nine-column row tuple, or
    /// `NotFound`.
    fn fetch_location(conn: &rusqlite::Connection, id: &Id) -> Result<StorageLocation> {
        let row = conn
            .query_row(
                "SELECT id, mode, path, volume_id, fs_file_id, relative_path, \
                        status, verified_at, checked_at \
                 FROM storage_locations WHERE id = ?1",
                params![id.to_string()],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, Option<String>>(3)?,
                        row.get::<_, Option<String>>(4)?,
                        row.get::<_, Option<String>>(5)?,
                        row.get::<_, String>(6)?,
                        row.get::<_, Option<String>>(7)?,
                        row.get::<_, Option<String>>(8)?,
                    ))
                },
            )
            .optional()
            .map_err(db_err)?;
        let row = row.ok_or_else(|| Error::not_found(format!("storage location {id}")))?;
        row_to_storage_location(&row)
    }

    /// Read one location back WITHOUT writing anything — the read-only
    /// companion of the trait methods (tests and UI joins need to observe
    /// state without clobbering timestamps). `NotFound` when missing.
    pub fn read_location(&self, location_id: Id) -> Result<StorageLocation> {
        let conn = self.db.handle()?;
        Self::fetch_location(&conn, &location_id)
    }
}

impl StorageStatusRepository for SqliteStorageStatusRepository {
    fn update_status(&self, location_id: Id, status: StorageStatus) -> Result<StorageLocation> {
        let conn = self.db.handle()?;
        // One transaction: the UPDATE and the read-back are atomic, so the
        // returned location is exactly what the database committed.
        let tx = conn.unchecked_transaction().map_err(db_err)?;
        let changed = tx
            .execute(
                "UPDATE storage_locations SET status = ?2 WHERE id = ?1",
                params![location_id.to_string(), status.as_str()],
            )
            .map_err(db_err)?;
        if changed == 0 {
            return Err(Error::not_found(format!("storage location {location_id}")));
        }
        let back = Self::fetch_location(&tx, &location_id)?;
        tx.commit().map_err(db_err)?;
        Ok(back)
    }

    fn mark_verified(&self, location_id: Id) -> Result<StorageLocation> {
        let conn = self.db.handle()?;
        let now = to_param_ts(&DateTime::now());
        let tx = conn.unchecked_transaction().map_err(db_err)?;
        let changed = tx
            .execute(
                "UPDATE storage_locations \
                 SET status = 'verified', verified_at = ?2, checked_at = ?2 WHERE id = ?1",
                params![location_id.to_string(), now],
            )
            .map_err(db_err)?;
        if changed == 0 {
            return Err(Error::not_found(format!("storage location {location_id}")));
        }
        let back = Self::fetch_location(&tx, &location_id)?;
        tx.commit().map_err(db_err)?;
        Ok(back)
    }

    fn mark_checked(&self, location_id: Id, status: StorageStatus) -> Result<StorageLocation> {
        let conn = self.db.handle()?;
        let now = to_param_ts(&DateTime::now());
        let tx = conn.unchecked_transaction().map_err(db_err)?;
        let changed = tx
            .execute(
                "UPDATE storage_locations SET checked_at = ?2, status = ?3 WHERE id = ?1",
                params![location_id.to_string(), now, status.as_str()],
            )
            .map_err(db_err)?;
        if changed == 0 {
            return Err(Error::not_found(format!("storage location {location_id}")));
        }
        let back = Self::fetch_location(&tx, &location_id)?;
        tx.commit().map_err(db_err)?;
        Ok(back)
    }
}

// ---------------------------------------------------------------------------
// Shared row mapping
// ---------------------------------------------------------------------------

pub(crate) fn row_to_asset(row: &rusqlite::Row<'_>) -> rusqlite::Result<Asset> {
    Ok(Asset {
        id: parse_id_row(&row.get::<_, String>(0)?).map_err(col_err("id"))?,
        name: row.get(1)?,
        mime_type: row.get(2)?,
        current_blob_id: parse_id_row(&row.get::<_, String>(3)?)
            .map_err(col_err("current_blob_id"))?,
        latest_version: row.get::<_, i64>(4)? as u32,
        created_at: parse_ts_row(&row.get::<_, String>(5)?, "created_at")?,
        updated_at: parse_ts_row(&row.get::<_, String>(6)?, "updated_at")?,
        deleted_at: match row.get::<_, Option<String>>(7)? {
            Some(s) => Some(parse_ts_row(&s, "deleted_at")?),
            None => None,
        },
        metadata: AssetMetadata {
            display_name: row.get(8)?,
            description: row.get(9)?,
            notes: row.get(10)?,
            source: row.get(11)?,
            author: row.get(12)?,
            source_url: row.get(13)?,
            imported_at: match row.get::<_, Option<String>>(14)? {
                Some(s) => Some(parse_ts_row(&s, "imported_at")?),
                None => None,
            },
            uploader: row.get(15)?,
        },
    })
}

/// Map a row of the eight metadata columns (in ASSET_COLUMNS order,
/// columns 8..=15) to [`AssetMetadata`].
pub(crate) fn row_to_metadata(row: &rusqlite::Row<'_>) -> rusqlite::Result<AssetMetadata> {
    Ok(AssetMetadata {
        display_name: row.get(0)?,
        description: row.get(1)?,
        notes: row.get(2)?,
        source: row.get(3)?,
        author: row.get(4)?,
        source_url: row.get(5)?,
        imported_at: match row.get::<_, Option<String>>(6)? {
            Some(s) => Some(parse_ts_row(&s, "imported_at")?),
            None => None,
        },
        uploader: row.get(7)?,
    })
}

/// Turn a parse failure into the rusqlite conversion error the row mapper is
/// expected to return, so `query_map` surfaces it as a normal error.
pub(crate) fn col_err(col: &'static str) -> impl Fn(rusqlite::Error) -> rusqlite::Error + 'static {
    move |_| {
        let source: Box<dyn std::error::Error + Send + Sync> =
            format!("invalid value in column '{col}'").into();
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, source)
    }
}

/// Same, for RFC 3339 timestamp columns.
pub(crate) fn parse_ts_row(
    value: &str,
    col: &'static str,
) -> rusqlite::Result<mw_common::DateTime> {
    let dt = chrono::DateTime::parse_from_rfc3339(value).map_err(|e| {
        let source: Box<dyn std::error::Error + Send + Sync> = format!("{col}: {e}").into();
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, source)
    })?;
    Ok(mw_common::DateTime::from_utc(
        dt.with_timezone(&chrono::Utc),
    ))
}

fn not_found_asset(id: &Id) -> Error {
    Error::AssetNotFound {
        asset_id: id.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each call opens a private in-memory database; tests share it through
    /// one Arc so every repository sees the same rows.
    fn db() -> Arc<SqliteDatabase> {
        Arc::new(SqliteDatabase::open_in_memory().unwrap())
    }

    /// Create the storage location + blob rows an asset must point at.
    fn location_and_blob(blobs: &SqliteBlobRepository, blob_id: &Id) {
        let loc_id = blobs
            .upsert_storage_location(&StorageLocation::managed("/tmp/blob"))
            .unwrap();
        blobs
            .insert_blob(
                &Blob {
                    id: *blob_id,
                    size_bytes: 1,
                    mime_type: None,
                    content_hash: Some(format!("sha256:{}", "a".repeat(64))),
                },
                loc_id,
            )
            .unwrap();
    }

    #[test]
    fn health_check_passes_on_fresh_db() {
        db().health_check().unwrap();
    }

    #[test]
    fn asset_roundtrip() {
        let d = db();
        let repo = SqliteAssetRepository::new(d.clone());
        let mut asset = Asset::new(mw_domain::NewAsset {
            name: "a.jpg".into(),
            mime_type: "image/jpeg".into(),
            current_blob_id: Id::new(),
        })
        .unwrap();
        // The FK requires the blob row first.
        let blobs = SqliteBlobRepository::new(d.clone());
        location_and_blob(&blobs, &asset.current_blob_id);
        repo.insert(&asset).unwrap();
        assert_eq!(repo.get(asset.id).unwrap().name, "a.jpg");

        asset.name = "renamed.jpg".into();
        repo.update(&asset).unwrap();
        assert_eq!(repo.get(asset.id).unwrap().name, "renamed.jpg");

        // Duplicate display names are allowed (migration 0004 dropped UNIQUE).
        let other = Asset::new(mw_domain::NewAsset {
            name: "renamed.jpg".into(),
            mime_type: "image/jpeg".into(),
            current_blob_id: asset.current_blob_id,
        })
        .unwrap();
        repo.insert(&other).unwrap();
        assert_eq!(repo.list(&AssetFilter::default()).unwrap().len(), 2);
    }

    #[test]
    fn soft_delete_hides_from_get_and_list() {
        let d = db();
        let repo = SqliteAssetRepository::new(d.clone());
        let asset = Asset::new(mw_domain::NewAsset {
            name: "gone.jpg".into(),
            mime_type: "image/jpeg".into(),
            current_blob_id: Id::new(),
        })
        .unwrap();
        let blobs = SqliteBlobRepository::new(d.clone());
        location_and_blob(&blobs, &asset.current_blob_id);
        repo.insert(&asset).unwrap();
        repo.soft_delete(asset.id).unwrap();
        assert!(repo.get(asset.id).is_err());
        assert!(repo.list(&AssetFilter::default()).unwrap().is_empty());
        assert_eq!(
            repo.list(&AssetFilter {
                include_deleted: true,
                ..Default::default()
            })
            .unwrap()
            .len(),
            1
        );
    }

    /// A version row plus the asset pointer must move together, and a
    /// duplicate version number is a conflict rather than a silent overwrite.
    #[test]
    fn version_rows_are_recorded_and_guarded() {
        let d = db();
        let versions = SqliteAssetVersionRepository::new(d.clone());
        let repo = SqliteAssetRepository::new(d.clone());
        let blobs = SqliteBlobRepository::new(d.clone());
        let asset = Asset::new(mw_domain::NewAsset {
            name: "v.jpg".into(),
            mime_type: "image/jpeg".into(),
            current_blob_id: Id::new(),
        })
        .unwrap();
        location_and_blob(&blobs, &asset.current_blob_id);
        repo.insert(&asset).unwrap();

        let v1 = AssetVersion::initial(asset.id, asset.current_blob_id, 7, DateTime::now());
        repo.record_version(&asset, &v1).unwrap();
        assert_eq!(versions.list_versions(asset.id).unwrap().len(), 1);
        assert_eq!(versions.list_versions(asset.id).unwrap()[0].size_bytes, 7);

        // Recording version 1 again is a data conflict.
        let dup =
            AssetVersion::revision(asset.id, 1, asset.current_blob_id, 8, DateTime::now(), None)
                .unwrap();
        assert!(versions.insert_version(&dup).is_err());
    }

    /// Migration 0010: `source` survives write → read → reopen.
    #[test]
    fn version_source_persists_across_reopen() {
        let dir = std::env::temp_dir().join(format!("mw-vsource-{}", Id::new()));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("vsource.db");

        let asset_id = {
            let d = Arc::new(SqliteDatabase::open(&db_path).unwrap());
            let repo = SqliteAssetRepository::new(d.clone());
            let blobs = SqliteBlobRepository::new(d.clone());
            let asset = Asset::new(mw_domain::NewAsset {
                name: "vsource.jpg".into(),
                mime_type: "image/jpeg".into(),
                current_blob_id: Id::new(),
            })
            .unwrap();
            location_and_blob(&blobs, &asset.current_blob_id);
            repo.insert(&asset).unwrap();

            let versions = SqliteAssetVersionRepository::new(d.clone());
            let v1 = AssetVersion::revision_with_source(
                asset.id,
                1,
                asset.current_blob_id,
                7,
                DateTime::now(),
                Some("exported from 4K".into()),
                Some("camera import".into()),
            )
            .unwrap();
            versions.insert_version(&v1).unwrap();
            asset.id
        };

        // Reopen the same file: source must still be there.
        let d = Arc::new(SqliteDatabase::open(&db_path).unwrap());
        let versions = SqliteAssetVersionRepository::new(d.clone());
        let back = versions.list_versions(asset_id).unwrap();
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].source.as_deref(), Some("camera import"));
        assert_eq!(back[0].note.as_deref(), Some("exported from 4K"));

        std::fs::remove_dir_all(&dir).ok();
    }

    /// Migration 0010: rows written before the column exist read back with
    /// source = None (no fabricated provenance).
    #[test]
    fn legacy_version_rows_read_with_null_source() {
        let d = db();
        let repo = SqliteAssetRepository::new(d.clone());
        let blobs = SqliteBlobRepository::new(d.clone());
        let asset = Asset::new(mw_domain::NewAsset {
            name: "legacy-v.jpg".into(),
            mime_type: "image/jpeg".into(),
            current_blob_id: Id::new(),
        })
        .unwrap();
        location_and_blob(&blobs, &asset.current_blob_id);
        repo.insert(&asset).unwrap();

        // Simulate a pre-0010 writer: insert without the source column.
        let conn = d.handle().unwrap();
        conn.execute(
            "INSERT INTO asset_versions (asset_id, version, blob_id, size_bytes, note, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                asset.id.to_string(),
                1i64,
                asset.current_blob_id.to_string(),
                7i64,
                Option::<String>::None,
                DateTime::now().to_rfc3339(),
            ],
        )
        .unwrap();
        drop(conn);

        let versions = SqliteAssetVersionRepository::new(d.clone());
        let back = versions.list_versions(asset.id).unwrap();
        assert_eq!(back.len(), 1);
        assert!(back[0].source.is_none(), "legacy row must keep NULL source");
    }

    #[test]
    fn reference_observations_roundtrip() {
        let d = db();
        let repo = SqliteBlobRepository::new(d);
        let loc = StorageLocation::reference("/tmp/not-a-real-file.bin");
        let loc_id = repo.upsert_storage_location(&loc).unwrap();
        // Second upsert of the same (mode, path) is the same row.
        assert_eq!(repo.upsert_storage_location(&loc).unwrap(), loc_id);

        let now = DateTime::now();
        let obs = ReferenceObservation {
            location_id: loc_id,
            size_bytes: 12,
            modified_at: now,
            observed_at: now,
        };
        repo.upsert_observation(&obs).unwrap();
        let back = repo.get_observation(loc_id).unwrap().unwrap();
        assert_eq!(back.size_bytes, 12);
        assert!(back.likely_unchanged(12, now));
        assert!(!back.likely_unchanged(13, now));
        assert_eq!(repo.list_observations().unwrap().len(), 1);

        repo.upsert_observation(&ReferenceObservation {
            size_bytes: 99,
            ..obs.clone()
        })
        .unwrap();
        assert_eq!(
            repo.get_observation(loc_id).unwrap().unwrap().size_bytes,
            99
        );
    }

    // ---- Asset metadata (migration 0006) ----

    /// A fresh asset row with the blob prerequisite in place.
    fn seed_asset(d: &Arc<SqliteDatabase>, name: &str) -> Asset {
        let repo = SqliteAssetRepository::new(d.clone());
        let asset = Asset::new(mw_domain::NewAsset {
            name: name.into(),
            mime_type: "image/jpeg".into(),
            current_blob_id: Id::new(),
        })
        .unwrap();
        let blobs = SqliteBlobRepository::new(d.clone());
        location_and_blob(&blobs, &asset.current_blob_id);
        repo.insert(&asset).unwrap();
        asset
    }

    /// Test 1: a new asset reads back with all eight metadata fields NULL.
    #[test]
    fn new_asset_metadata_is_all_null() {
        let d = db();
        let asset = seed_asset(&d, "meta-fresh.jpg");
        let back = SqliteAssetRepository::new(d.clone()).get(asset.id).unwrap();
        assert_eq!(back.metadata, AssetMetadata::default());
    }

    /// Test 2: updating a single field writes it and leaves others NULL.
    #[test]
    fn metadata_update_single_field() {
        let d = db();
        let repo = SqliteAssetRepository::new(d.clone());
        let asset = seed_asset(&d, "meta-one.jpg");

        let returned = repo
            .update_metadata(
                asset.id,
                &AssetMetadataPatch {
                    display_name: Some(Some("Cover shot".into())),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(returned.display_name.as_deref(), Some("Cover shot"));
        assert!(returned.description.is_none());

        let back = repo.get(asset.id).unwrap().metadata;
        assert_eq!(back.display_name.as_deref(), Some("Cover shot"));
        assert!(back.description.is_none());
        assert!(back.author.is_none());
    }

    /// Test 3: several fields can be updated in one patch.
    #[test]
    fn metadata_update_multiple_fields() {
        let d = db();
        let repo = SqliteAssetRepository::new(d.clone());
        let asset = seed_asset(&d, "meta-multi.jpg");
        let imported = DateTime::from_timestamp(1_700_000_000);

        let returned = repo
            .update_metadata(
                asset.id,
                &AssetMetadataPatch {
                    description: Some(Some("A sunset".into())),
                    author: Some(Some("miaoer".into())),
                    imported_at: Some(Some(imported)),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(returned.description.as_deref(), Some("A sunset"));
        assert_eq!(returned.author.as_deref(), Some("miaoer"));
        assert_eq!(returned.imported_at, Some(imported));

        let back = repo.get(asset.id).unwrap().metadata;
        assert_eq!(back, returned);
    }

    /// Test 4: Some(None) explicitly clears a field back to NULL.
    #[test]
    fn metadata_update_explicit_clear_sets_null() {
        let d = db();
        let repo = SqliteAssetRepository::new(d.clone());
        let asset = seed_asset(&d, "meta-clear.jpg");
        repo.update_metadata(
            asset.id,
            &AssetMetadataPatch {
                notes: Some(Some("draft note".into())),
                ..Default::default()
            },
        )
        .unwrap();

        let returned = repo
            .update_metadata(
                asset.id,
                &AssetMetadataPatch {
                    notes: Some(None),
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(returned.notes.is_none());
        assert!(repo.get(asset.id).unwrap().metadata.notes.is_none());
    }

    /// Test 5: outer None leaves the stored value untouched.
    #[test]
    fn metadata_update_unsupplied_field_is_unchanged() {
        let d = db();
        let repo = SqliteAssetRepository::new(d.clone());
        let asset = seed_asset(&d, "meta-keep.jpg");
        repo.update_metadata(
            asset.id,
            &AssetMetadataPatch {
                source: Some(Some("camera import".into())),
                author: Some(Some("miaoer".into())),
                ..Default::default()
            },
        )
        .unwrap();

        // Patch supplies only source; author must survive.
        let returned = repo
            .update_metadata(
                asset.id,
                &AssetMetadataPatch {
                    source: Some(Some("web download".into())),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(returned.source.as_deref(), Some("web download"));
        assert_eq!(returned.author.as_deref(), Some("miaoer"));
    }

    /// Test 6: a freshly built repository instance reads the same values.
    #[test]
    fn metadata_survives_a_new_repository_instance() {
        let d = db();
        let asset = seed_asset(&d, "meta-repo.jpg");
        SqliteAssetRepository::new(d.clone())
            .update_metadata(
                asset.id,
                &AssetMetadataPatch {
                    source_url: Some(Some("https://example.com/x".into())),
                    ..Default::default()
                },
            )
            .unwrap();

        let back = SqliteAssetRepository::new(Arc::clone(&d))
            .get(asset.id)
            .unwrap();
        assert_eq!(
            back.metadata.source_url.as_deref(),
            Some("https://example.com/x")
        );
    }

    /// Test 7: metadata persists across a reopen of the same database file.
    #[test]
    fn metadata_persists_across_reopen() {
        let dir = std::env::temp_dir().join(format!("mw-meta-persist-{}", Id::new()));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("meta.db");

        let asset = {
            let d = Arc::new(SqliteDatabase::open(&db_path).unwrap());
            let a = seed_asset(&d, "meta-persist.jpg");
            SqliteAssetRepository::new(d.clone())
                .update_metadata(
                    a.id,
                    &AssetMetadataPatch {
                        author: Some(Some("miaoer".into())),
                        ..Default::default()
                    },
                )
                .unwrap();
            a.id
        };

        // Close and reopen the same file: the row must still carry the value.
        let d = Arc::new(SqliteDatabase::open(&db_path).unwrap());
        let back = SqliteAssetRepository::new(d.clone()).get(asset).unwrap();
        assert_eq!(back.metadata.author.as_deref(), Some("miaoer"));

        std::fs::remove_dir_all(&dir).ok();
    }

    /// Test 8: rows written before migration 0006 still read back cleanly,
    /// with the new columns NULL.
    #[test]
    fn legacy_rows_without_metadata_columns_read_cleanly() {
        let d = db();
        // Simulate a pre-0006 writer: insert using only the 0001-era columns.
        let asset = {
            let a = Asset::new(mw_domain::NewAsset {
                name: "meta-legacy.jpg".into(),
                mime_type: "image/jpeg".into(),
                current_blob_id: Id::new(),
            })
            .unwrap();
            let blobs = SqliteBlobRepository::new(d.clone());
            location_and_blob(&blobs, &a.current_blob_id);
            d.handle()
                .unwrap()
                .execute(
                    "INSERT INTO assets (id, name, mime_type, current_blob_id, latest_version, \
                     created_at, updated_at, deleted_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    params![
                        a.id.to_string(),
                        a.name,
                        a.mime_type,
                        a.current_blob_id.to_string(),
                        a.latest_version as i64,
                        to_param_ts(&a.created_at),
                        to_param_ts(&a.updated_at),
                        Option::<String>::None,
                    ],
                )
                .unwrap();
            a
        };

        let back = SqliteAssetRepository::new(d.clone()).get(asset.id).unwrap();
        assert_eq!(back.metadata, AssetMetadata::default());
        assert_eq!(back.name, "meta-legacy.jpg");

        // The legacy row can still be patched through the new path.
        let patched = SqliteAssetRepository::new(d.clone())
            .update_metadata(
                asset.id,
                &AssetMetadataPatch {
                    notes: Some(Some("backfilled".into())),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(patched.notes.as_deref(), Some("backfilled"));
    }

    // ---- Reference identity + location status (migration 0008) ----

    /// A location written with the new identity columns reads back exactly.
    #[test]
    fn storage_location_identity_columns_roundtrip() {
        let d = db();
        let blobs = SqliteBlobRepository::new(d.clone());
        let loc = StorageLocation {
            volume_id: Some("vol-abc".into()),
            fs_file_id: Some("inode-42".into()),
            relative_path: Some("photos/a.jpg".into()),
            ..StorageLocation::reference("/mnt/photos/a.jpg")
        };
        let loc_id = blobs.upsert_storage_location(&loc).unwrap();
        // Re-upsert of the same (mode, path) still hits the existing row.
        assert_eq!(blobs.upsert_storage_location(&loc).unwrap(), loc_id);

        let back = {
            let conn = d.handle().unwrap();
            let row = conn
                .query_row(
                    "SELECT id, mode, path, volume_id, fs_file_id, relative_path, \
                             status, verified_at, checked_at \
                     FROM storage_locations WHERE id = ?1",
                    params![loc_id.to_string()],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, String>(2)?,
                            row.get::<_, Option<String>>(3)?,
                            row.get::<_, Option<String>>(4)?,
                            row.get::<_, Option<String>>(5)?,
                            row.get::<_, String>(6)?,
                            row.get::<_, Option<String>>(7)?,
                            row.get::<_, Option<String>>(8)?,
                        ))
                    },
                )
                .unwrap();
            row_to_storage_location(&row).unwrap()
        };
        assert_eq!(back.volume_id.as_deref(), Some("vol-abc"));
        assert_eq!(back.fs_file_id.as_deref(), Some("inode-42"));
        assert_eq!(back.relative_path.as_deref(), Some("photos/a.jpg"));
        assert_eq!(back.status, StorageStatus::Unverified);
        assert!(back.verified_at.is_none());
        assert!(back.checked_at.is_none());
    }

    /// fs_file_id without volume_id is rejected by the domain rule.
    #[test]
    fn fs_file_id_requires_volume_id() {
        let d = db();
        let blobs = SqliteBlobRepository::new(d.clone());
        let orphan = StorageLocation {
            fs_file_id: Some("inode-1".into()),
            ..StorageLocation::reference("/x/y.bin")
        };
        assert!(blobs.upsert_storage_location(&orphan).is_err());
    }

    /// mark_verified sets both timestamps and the status, read back from the
    /// database inside the same transaction.
    #[test]
    fn mark_verified_sets_status_and_timestamps() {
        let d = db();
        let blobs = SqliteBlobRepository::new(d.clone());
        let loc_id = blobs
            .upsert_storage_location(&StorageLocation::reference("/tmp/ok.bin"))
            .unwrap();
        let repo = SqliteStorageStatusRepository::new(d.clone());

        let back = repo.mark_verified(loc_id).unwrap();
        assert_eq!(back.status, StorageStatus::Verified);
        assert!(back.verified_at.is_some());
        assert!(back.checked_at.is_some());
        assert_eq!(back.verified_at, back.checked_at);

        // A fresh read agrees with the transaction read-back.
        let again = repo.update_status(loc_id, StorageStatus::Verified).unwrap();
        assert_eq!(again.verified_at, back.verified_at);
    }

    /// mark_checked records a check that did NOT succeed: verified_at stays
    /// NULL while checked_at moves.
    #[test]
    fn mark_checked_does_not_verify() {
        let d = db();
        let blobs = SqliteBlobRepository::new(d.clone());
        let loc_id = blobs
            .upsert_storage_location(&StorageLocation::reference("/tmp/gone.bin"))
            .unwrap();
        let repo = SqliteStorageStatusRepository::new(d.clone());

        let back = repo.mark_checked(loc_id, StorageStatus::Missing).unwrap();
        assert_eq!(back.status, StorageStatus::Missing);
        assert!(back.checked_at.is_some());
        assert!(back.verified_at.is_none());
    }

    /// missing and offline are distinct status values, both persisting.
    #[test]
    fn missing_and_offline_are_distinct_statuses() {
        let d = db();
        let blobs = SqliteBlobRepository::new(d.clone());
        let a = blobs
            .upsert_storage_location(&StorageLocation::reference("/tmp/vol/a.bin"))
            .unwrap();
        let b = blobs
            .upsert_storage_location(&StorageLocation::reference("/tmp/vol/b.bin"))
            .unwrap();
        let repo = SqliteStorageStatusRepository::new(d.clone());

        assert_ne!(StorageStatus::Missing, StorageStatus::Offline);
        repo.update_status(a, StorageStatus::Missing).unwrap();
        repo.update_status(b, StorageStatus::Offline).unwrap();
        assert_eq!(
            repo.update_status(a, StorageStatus::Missing)
                .unwrap()
                .status,
            StorageStatus::Missing
        );
        assert_eq!(
            repo.update_status(b, StorageStatus::Offline)
                .unwrap()
                .status,
            StorageStatus::Offline
        );
    }

    /// Status updates on an unknown location are NotFound, not silent.
    #[test]
    fn status_updates_missing_location_are_not_found() {
        let d = db();
        let repo = SqliteStorageStatusRepository::new(d.clone());
        assert!(
            repo.update_status(Id::new(), StorageStatus::Verified)
                .is_err()
        );
        assert!(repo.mark_verified(Id::new()).is_err());
        assert!(
            repo.mark_checked(Id::new(), StorageStatus::Changed)
                .is_err()
        );
    }

    /// A location read through the legacy blob path still works after the
    /// upgrade, and legacy rows keep status 'unverified'.
    #[test]
    fn legacy_blob_location_read_path_unbroken() {
        let d = db();
        let blobs = SqliteBlobRepository::new(d.clone());
        let loc_id = blobs
            .upsert_storage_location(&StorageLocation::managed("/store/ab/cd"))
            .unwrap();
        let blob_id = Id::new();
        blobs
            .insert_blob(
                &Blob {
                    id: blob_id,
                    size_bytes: 4,
                    mime_type: None,
                    content_hash: None,
                },
                loc_id,
            )
            .unwrap();
        let back = blobs.get_blob_location(blob_id).unwrap();
        assert_eq!(back.id, loc_id);
        assert_eq!(back.path, "/store/ab/cd");
        assert_eq!(back.status, StorageStatus::Unverified);
    }

    /// Status and identity columns survive closing and reopening the file.
    #[test]
    fn status_and_identity_columns_persist_across_reopen() {
        let dir = std::env::temp_dir().join(format!("mw-0008-persist-{}.db", Id::new()));
        let loc_id;
        {
            let d = Arc::new(SqliteDatabase::open(&dir).unwrap());
            let blobs = SqliteBlobRepository::new(d.clone());
            let loc = StorageLocation {
                volume_id: Some("vol-p".into()),
                fs_file_id: Some("fid-p".into()),
                relative_path: Some("keep/c.bin".into()),
                ..StorageLocation::reference("/mnt/p/c.bin")
            };
            loc_id = blobs.upsert_storage_location(&loc).unwrap();
            SqliteStorageStatusRepository::new(d.clone())
                .mark_verified(loc_id)
                .unwrap();
            // Drop the database handle so the file is fully closed.
        }
        // Reopen from disk: migrations are idempotent, rows persist.
        let d2 = Arc::new(SqliteDatabase::open(&dir).unwrap());
        let back = SqliteStorageStatusRepository::new(d2.clone())
            .update_status(loc_id, StorageStatus::Verified)
            .unwrap();
        assert_eq!(back.status, StorageStatus::Verified);
        assert!(back.verified_at.is_some());
        assert_eq!(back.volume_id.as_deref(), Some("vol-p"));
        assert_eq!(back.fs_file_id.as_deref(), Some("fid-p"));
        assert_eq!(back.relative_path.as_deref(), Some("keep/c.bin"));
        std::fs::remove_file(&dir).ok();
    }
}
