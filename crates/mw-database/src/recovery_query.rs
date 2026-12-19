//! Read-only query for recovery-candidate discovery: every Reference-mode
//! storage location of a project's live assets that is currently `missing`,
//! joined with its blob's recorded hash and recorded identity.
//!
//! One query, one consistent read: the discovery process takes a single
//! snapshot of each source before touching the filesystem, so the location
//! row, its blob and the hash can never disagree mid-scan.

use mw_common::{Error, Id, Result};

use crate::SqliteDatabase;

/// One missing reference location with everything discovery needs, read in a
/// single consistent query.
#[derive(Debug, Clone)]
pub struct MissingSourceRow {
    pub location_id: Id,
    pub project_id: Id,
    /// The location's path at discovery time (verbatim).
    pub path: String,
    /// Recorded relative path under the project root, if any.
    pub relative_path: Option<String>,
    /// Recorded identity pair of the location (all-or-nothing).
    pub volume_id: Option<String>,
    pub fs_file_id: Option<String>,
    /// The blob whose content the location is expected to hold.
    pub blob_id: Id,
    /// The blob's `content_hash`; `None` when nothing was ever recorded —
    /// discovery skips these locations.
    pub expected_hash: Option<String>,
    /// The blob's recorded size — candidate files must match it to be hashed.
    pub blob_size: i64,
}

/// Fetch every reference-mode `missing` location of a project's live
/// assets, joined with its blob's recorded hash/size/identity.
pub fn missing_reference_locations_for_project(
    db: &SqliteDatabase,
    project_id: Id,
) -> Result<Vec<MissingSourceRow>> {
    let conn = db.handle()?;
    let mut stmt = conn
        .prepare(
            "SELECT s.id, ?1, s.path, s.relative_path, s.volume_id, s.fs_file_id, \
                    b.id, b.content_hash, b.size_bytes \
             FROM project_assets pa \
             JOIN assets a ON a.id = pa.asset_id \
             JOIN blobs b ON b.id = a.current_blob_id \
             JOIN storage_locations s ON s.id = b.location_id \
             WHERE pa.project_id = ?1 AND s.mode = 'reference' \
               AND s.status = 'missing' AND a.deleted_at IS NULL \
             ORDER BY s.path, s.id",
        )
        .map_err(|e| Error::Database {
            source: mw_common::rusqlite_shim::DbError(e.to_string()),
        })?;
    let rows = stmt
        .query_map(rusqlite::params![project_id.to_string()], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, String>(6)?,
                row.get::<_, Option<String>>(7)?,
                row.get::<_, i64>(8)?,
            ))
        })
        .map_err(|e| Error::Database {
            source: mw_common::rusqlite_shim::DbError(e.to_string()),
        })?;
    let mut out = Vec::new();
    for row in rows {
        let (loc, project, path, relative, volume, fs_file, blob, expected, size) =
            row.map_err(|e| Error::Database {
                source: mw_common::rusqlite_shim::DbError(e.to_string()),
            })?;
        out.push(MissingSourceRow {
            location_id: Id::parse(&loc)?,
            project_id: Id::parse(&project)?,
            path,
            relative_path: relative,
            volume_id: volume,
            fs_file_id: fs_file,
            blob_id: Id::parse(&blob)?,
            expected_hash: expected,
            blob_size: size,
        });
    }
    Ok(out)
}
