//! Migration runner: executes SQL files from `sql/sqlite/migrations/`
//! (embedded via include_str! so the binary is self-contained), recording
//! applied versions in `schema_migrations` so re-running is idempotent.

use mw_common::{Error, Result};
use rusqlite::Connection;

/// A single migration: version (file prefix) + SQL body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Migration {
    pub version: u32,
    pub name: &'static str,
    pub sql: &'static str,
}

/// Embedded migrations, kept in version order.
pub const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        name: "0001_init",
        sql: include_str!("../../../sql/sqlite/migrations/0001_init.sql"),
    },
    Migration {
        version: 2,
        name: "0002_import_support",
        sql: include_str!("../../../sql/sqlite/migrations/0002_import_support.sql"),
    },
    Migration {
        version: 3,
        name: "0003_task_system",
        sql: include_str!("../../../sql/sqlite/migrations/0003_task_system.sql"),
    },
    Migration {
        version: 4,
        name: "0004_versions_reference_cache",
        sql: include_str!("../../../sql/sqlite/migrations/0004_versions_reference_cache.sql"),
    },
    Migration {
        version: 5,
        name: "0005_blob_lifecycle",
        sql: include_str!("../../../sql/sqlite/migrations/0005_blob_lifecycle.sql"),
    },
    Migration {
        version: 6,
        name: "0006_asset_metadata",
        sql: include_str!("../../../sql/sqlite/migrations/0006_asset_metadata.sql"),
    },
    Migration {
        version: 7,
        name: "0007_project_support",
        sql: include_str!("../../../sql/sqlite/migrations/0007_project_support.sql"),
    },
    Migration {
        version: 8,
        name: "0008_reference_identity_status",
        sql: include_str!("../../../sql/sqlite/migrations/0008_reference_identity_status.sql"),
    },
    Migration {
        version: 9,
        name: "0009_recovery_candidates",
        sql: include_str!("../../../sql/sqlite/migrations/0009_recovery_candidates.sql"),
    },
    Migration {
        version: 10,
        name: "0010_asset_version_source",
        sql: include_str!("../../../sql/sqlite/migrations/0010_asset_version_source.sql"),
    },
    Migration {
        version: 11,
        name: "0011_taxonomy",
        sql: include_str!("../../../sql/sqlite/migrations/0011_taxonomy.sql"),
    },
];

/// Run all pending migrations on the given connection. Idempotent: already
/// applied versions are skipped via the `schema_migrations` table.
pub fn migrate(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
            version    INTEGER PRIMARY KEY,
            name       TEXT NOT NULL,
            applied_at TEXT NOT NULL
        );",
    )
    .map_err(db_err)?;

    for m in MIGRATIONS {
        let applied: Option<i64> = match conn.query_row(
            "SELECT version FROM schema_migrations WHERE version = ?1",
            [m.version],
            |row| row.get(0),
        ) {
            Ok(v) => Some(v),
            Err(rusqlite::Error::QueryReturnedNoRows) => None,
            Err(e) => return Err(db_err(e)),
        };

        if applied.is_some() {
            continue;
        }

        conn.execute_batch(m.sql).map_err(db_err)?;
        conn.execute(
            "INSERT INTO schema_migrations (version, name, applied_at) VALUES (?1, ?2, ?3)",
            rusqlite::params![m.version, m.name, chrono_now()],
        )
        .map_err(db_err)?;
    }

    Ok(())
}

fn db_err(e: rusqlite::Error) -> Error {
    Error::Database {
        source: mw_common::rusqlite_shim::DbError(e.to_string()),
    }
}

fn chrono_now() -> String {
    mw_common::DateTime::now().to_rfc3339()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrate_is_idempotent() {
        let conn = Connection::open_in_memory().unwrap();
        migrate(&conn).unwrap();
        // Re-running must not fail nor duplicate rows.
        migrate(&conn).unwrap();
        migrate(&conn).unwrap();

        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM schema_migrations", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(count, MIGRATIONS.len() as i64);
    }

    #[test]
    fn initial_tables_exist_after_migration() {
        let conn = Connection::open_in_memory().unwrap();
        migrate(&conn).unwrap();
        for table in [
            "assets",
            "blobs",
            "asset_versions",
            "storage_locations",
            "projects",
            "project_roots",
            "project_assets",
        ] {
            let found: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
                    [table],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(found, 1, "table {table} missing");
        }
    }

    /// 0006 → 0007 upgrade: a database populated with 0001–0006 keeps every
    /// row readable after 0007 lands, and re-running the runner is idempotent.
    #[test]
    fn upgrade_from_0006_to_0007_preserves_legacy_data() {
        let conn = Connection::open_in_memory().unwrap();
        // The ledger table the runner expects (same DDL as migrate()).
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS schema_migrations (
                version    INTEGER PRIMARY KEY,
                name       TEXT NOT NULL,
                applied_at TEXT NOT NULL
            );",
        )
        .unwrap();
        // Apply only migrations 1..=6, simulating a pre-0007 database.
        for m in MIGRATIONS.iter().take(6) {
            conn.execute_batch(m.sql).unwrap();
            conn.execute(
                "INSERT INTO schema_migrations (version, name, applied_at) VALUES (?1, ?2, ?3)",
                rusqlite::params![m.version, m.name, chrono_now()],
            )
            .unwrap();
        }
        // Legacy rows written under the old schema.
        conn.execute_batch(
            "INSERT INTO storage_locations (id, mode, path) VALUES ('loc-1', 'managed', '/store/x');
             INSERT INTO blobs (id, size_bytes, mime_type, location_id) VALUES ('blob-1', 3, NULL, 'loc-1');
             INSERT INTO assets (id, name, mime_type, current_blob_id, latest_version, created_at, updated_at)
             VALUES ('asset-1', 'legacy.jpg', 'image/jpeg', 'blob-1', 1, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');",
        )
        .unwrap();

        // The runner applies 0007 and skips 1..=6.
        migrate(&conn).unwrap();
        migrate(&conn).unwrap(); // idempotent re-run.

        let assets: i64 = conn
            .query_row("SELECT COUNT(*) FROM assets", [], |row| row.get(0))
            .unwrap();
        assert_eq!(assets, 1, "legacy asset must survive the upgrade");
        let projects: i64 = conn
            .query_row("SELECT COUNT(*) FROM projects", [], |row| row.get(0))
            .unwrap();
        assert_eq!(projects, 0, "new tables start empty");
    }

    /// 0007 → 0008 upgrade: a database populated with 0001–0007 keeps every
    /// row readable after 0008 lands, legacy locations read back as
    /// 'unverified', and re-running the runner is idempotent.
    #[test]
    fn upgrade_from_0007_to_0008_backfills_unverified() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS schema_migrations (
                version    INTEGER PRIMARY KEY,
                name       TEXT NOT NULL,
                applied_at TEXT NOT NULL
            );",
        )
        .unwrap();
        // Apply only migrations 1..=7, simulating a pre-0008 database.
        for m in MIGRATIONS.iter().take(7) {
            conn.execute_batch(m.sql).unwrap();
            conn.execute(
                "INSERT INTO schema_migrations (version, name, applied_at) VALUES (?1, ?2, ?3)",
                rusqlite::params![m.version, m.name, chrono_now()],
            )
            .unwrap();
        }
        // Legacy rows written under the old schema.
        conn.execute_batch(
            "INSERT INTO storage_locations (id, mode, path) VALUES ('loc-1', 'reference', '/old/a.jpg');
             INSERT INTO blobs (id, size_bytes, mime_type, location_id) VALUES ('blob-1', 3, NULL, 'loc-1');",
        )
        .unwrap();

        // The runner applies 0008 and skips 1..=7.
        migrate(&conn).unwrap();
        migrate(&conn).unwrap(); // idempotent re-run.

        let status: String = conn
            .query_row(
                "SELECT status FROM storage_locations WHERE id = 'loc-1'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(status, "unverified", "legacy rows backfill to unverified");

        let (volume, verified): (Option<String>, Option<String>) = conn
            .query_row(
                "SELECT volume_id, verified_at FROM storage_locations WHERE id = 'loc-1'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert!(volume.is_none());
        assert!(verified.is_none());
    }

    /// The status CHECK rejects values outside the enum (tested on a fresh
    /// fully-migrated database).
    #[test]
    fn status_check_rejects_invalid_values() {
        let conn = Connection::open_in_memory().unwrap();
        migrate(&conn).unwrap();
        conn.execute_batch(
            "INSERT INTO storage_locations (id, mode, path) VALUES ('loc-1', 'managed', '/m/1');",
        )
        .unwrap();
        for bad in ["lost", "VERIFIED", "", "present"] {
            let res = conn.execute(
                "UPDATE storage_locations SET status = ?1 WHERE id = 'loc-1'",
                rusqlite::params![bad],
            );
            assert!(res.is_err(), "status '{bad}' must be rejected by the CHECK");
        }
        for good in ["verified", "unverified", "changed", "missing", "offline"] {
            let res = conn.execute(
                "UPDATE storage_locations SET status = ?1 WHERE id = 'loc-1'",
                rusqlite::params![good],
            );
            assert!(res.is_ok(), "status '{good}' must be accepted");
        }
    }
}
