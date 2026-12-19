//! Read-only query for the integrity check: the registered Reference-mode
//! storage locations of a project's assets, joined with each blob's recorded
//! content hash.
//!
//! A query, not business logic — it lives here so mw-application only needs
//! its port trait (`ReferenceLocationSource`). Only *registered* reference
//! locations are returned: managed blobs live in Meow's own store, and
//! scanned-but-unregistered files have no rows here at all, so neither can
//! enter the check.

use mw_common::{Error, Id, Result};

use crate::SqliteDatabase;

/// One registered reference location with its blob's recorded hash.
///
/// Mirrors `mw_application::integrity::ReferenceLocation` (defined there as
/// the port's data type); duplicated as a plain row struct here so this
/// module does not depend on mw-application (the dependency runs the other
/// way). Callers map 1:1.
#[derive(Debug, Clone)]
pub struct ReferenceLocationRow {
    pub location_id: Id,
    pub asset_id: Id,
    pub path: String,
    /// The blob's `content_hash` (`sha256:<hex>`), `None` when unhashed.
    pub expected_hash: Option<String>,
}

/// Fetch every reference-mode location of a project's live assets' current
/// blobs. One row per (asset, location): an asset with several reference
/// locations appears once per location.
pub fn reference_locations_for_project(
    db: &SqliteDatabase,
    project_id: Id,
) -> Result<Vec<ReferenceLocationRow>> {
    let conn = db.handle()?;
    let mut stmt = conn
        .prepare(
            "SELECT s.id, pa.asset_id, s.path, b.content_hash \
             FROM project_assets pa \
             JOIN assets a ON a.id = pa.asset_id \
             JOIN blobs b ON b.id = a.current_blob_id \
             JOIN storage_locations s ON s.id = b.location_id \
             WHERE pa.project_id = ?1 AND s.mode = 'reference' AND a.deleted_at IS NULL \
             ORDER BY pa.asset_id, s.path",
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
            ))
        })
        .map_err(|e| Error::Database {
            source: mw_common::rusqlite_shim::DbError(e.to_string()),
        })?;
    let mut out = Vec::new();
    for row in rows {
        let (loc, asset, path, expected) = row.map_err(|e| Error::Database {
            source: mw_common::rusqlite_shim::DbError(e.to_string()),
        })?;
        out.push(ReferenceLocationRow {
            location_id: Id::parse(&loc)?,
            asset_id: Id::parse(&asset)?,
            path,
            expected_hash: expected,
        });
    }
    Ok(out)
}
