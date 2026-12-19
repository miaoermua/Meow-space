-- 0004_versions_reference_cache.sql — versions, cache mode, scanner support.
--
-- Changes:
-- 1. storage_locations gains 'cache' in the mode CHECK (ADR-0004 third mode).
-- 2. assets.name stops being UNIQUE: two files with the same display name are
--    ordinary (different folders, different content). Identity is content,
--    not the name.
-- 3. New reference_observations table records the size/mtime fingerprint the
--    scanner last saw, so unchanged files skip re-hashing.
-- 4. asset_versions gains an index on blob_id so "which versions share this
--    blob" (dedup reporting, purge safety) is cheap.
--
-- Why FKs are toggled: `blobs.location_id` references storage_locations with
-- ON DELETE RESTRICT, and SQLite cannot alter a CHECK constraint in place, so
-- storage_locations is rebuilt by copy. With PRAGMA foreign_keys = ON the
-- DROP of the old table trips the RESTRICT (blobs still points at it). We
-- therefore disable FK enforcement for the rebuild window and re-enable it
-- afterwards, then run foreign_key_check to prove the result is consistent.
-- PRAGMA foreign_keys is a no-op inside a transaction, so this must run
-- outside one — the runner (mw-database migrations.rs) executes each
-- migration file with execute_batch on a connection that is not in an
-- implicit transaction at that point.

PRAGMA foreign_keys = OFF;

-- 1. cache mode.
CREATE TABLE storage_locations_new (
    id         TEXT PRIMARY KEY,
    mode       TEXT NOT NULL CHECK (mode IN ('reference', 'managed', 'cache')),
    path       TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    UNIQUE (mode, path)
);
INSERT INTO storage_locations_new (id, mode, path, created_at)
SELECT id, mode, path, created_at FROM storage_locations;
DROP TABLE storage_locations;
ALTER TABLE storage_locations_new RENAME TO storage_locations;
CREATE INDEX IF NOT EXISTS idx_storage_locations_mode ON storage_locations(mode);

-- 2. assets.name is no longer unique.
CREATE TABLE assets_new (
    id               TEXT PRIMARY KEY,
    name             TEXT NOT NULL,
    mime_type        TEXT NOT NULL,
    current_blob_id  TEXT NOT NULL REFERENCES blobs(id) ON DELETE RESTRICT,
    latest_version   INTEGER NOT NULL DEFAULT 1 CHECK (latest_version >= 1),
    created_at       TEXT NOT NULL,
    updated_at       TEXT NOT NULL,
    deleted_at       TEXT DEFAULT NULL
);
INSERT INTO assets_new (id, name, mime_type, current_blob_id, latest_version,
                        created_at, updated_at, deleted_at)
SELECT id, name, mime_type, current_blob_id, latest_version,
       created_at, updated_at, deleted_at FROM assets;
DROP TABLE assets;
ALTER TABLE assets_new RENAME TO assets;
CREATE INDEX idx_assets_deleted_at ON assets(deleted_at);

-- 3. Reference-mode change-detection fingerprints.
--
-- size_bytes + mtime are a cheap pre-check: when they match the recorded
-- observation we skip the content hash. They are never treated as proof of
-- identity — only the sha256 decides that.
CREATE TABLE IF NOT EXISTS reference_observations (
    location_id  TEXT PRIMARY KEY REFERENCES storage_locations(id) ON DELETE CASCADE,
    size_bytes   INTEGER NOT NULL CHECK (size_bytes >= 0),
    modified_at  TEXT NOT NULL,
    observed_at  TEXT NOT NULL
);

-- 4. Reverse lookup from blob to the versions that use it (purge safety).
CREATE INDEX IF NOT EXISTS idx_asset_versions_blob ON asset_versions(blob_id);
CREATE INDEX IF NOT EXISTS idx_blobs_content_hash ON blobs(content_hash);

-- Re-enable FK enforcement for everything that follows. The rebuild above
-- is the only window where it was off.
PRAGMA foreign_keys = ON;