-- 0005_blob_lifecycle.sql — asset_versions provenance, blob lifecycle
-- diagnostics, and an explicit purge-queue table.
--
-- Safety model:
--   * Blob reference counts are computed from live rows (assets.current_blob_id
--     and asset_versions.blob_id), never cached in blobs.ref_count. A cached
--     count can drift when rows are inserted by different code paths; a count
--     query is always consistent with the FK-protected references.
--   * blobs.last_referenced_at records when a blob last gained a reference;
--     it is diagnostic only and never decides whether a blob may be removed.
--   * purge_candidates is a queue, not a deletion table. There is
--     intentionally no automatic DELETE path in this migration.
--
-- Storage semantics:
--   * managed: bytes live in Meow-owned storage; physical deletion requires a
--     separately confirmed maintenance operation.
--   * reference: bytes live outside Meow and are never physically deleted by
--     Meow; only a database row may be retired.
--   * cache: bytes are rebuildable derived data, but a cached blob stays
--     protected while any asset/version references it or a task uses it.

PRAGMA foreign_keys = ON;

-- 1. Blob lifecycle diagnostics.
ALTER TABLE blobs ADD COLUMN last_referenced_at TEXT;

-- 2. Explicit purge queue.
--
-- Rows mean "a confirmed maintenance job may consider this blob". The unique
-- blob_id prevents one blob queued twice with conflicting reasons.
CREATE TABLE IF NOT EXISTS purge_candidates (
    id        TEXT PRIMARY KEY,
    blob_id   TEXT NOT NULL UNIQUE REFERENCES blobs(id) ON DELETE RESTRICT,
    reason    TEXT NOT NULL,
    queued_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_purge_candidates_queued_at ON purge_candidates(queued_at);

-- 3. Version fields.
--
-- size_bytes is denormalized from blobs for inexpensive version listings;
-- note explains how a revision came to exist.
ALTER TABLE asset_versions ADD COLUMN size_bytes INTEGER;
ALTER TABLE asset_versions ADD COLUMN note TEXT;

UPDATE asset_versions
SET size_bytes = (
    SELECT b.size_bytes FROM blobs b WHERE b.id = asset_versions.blob_id
)
WHERE size_bytes IS NULL;

-- Older databases created assets before version history was populated.
-- Preserve the current pointer as a version row so visible content never
-- appears to be an unreferenced blob. This records exactly the current
-- pointer the database knows — it does not invent older history.
INSERT INTO asset_versions (asset_id, version, blob_id, size_bytes, note, created_at)
SELECT a.id, a.latest_version, a.current_blob_id, b.size_bytes, NULL, a.created_at
FROM assets a
JOIN blobs b ON b.id = a.current_blob_id
WHERE NOT EXISTS (
    SELECT 1 FROM asset_versions v WHERE v.asset_id = a.id
);

-- 4. Initialise the diagnostic timestamp from existing references.
-- COALESCE handles assets without version rows in partially migrated data.
-- The value is informational; safety decisions still use live references.
UPDATE blobs
SET last_referenced_at = COALESCE(
    (SELECT MAX(v.created_at) FROM asset_versions v WHERE v.blob_id = blobs.id),
    (SELECT MAX(a.updated_at) FROM assets a WHERE a.current_blob_id = blobs.id)
)
WHERE EXISTS (
    SELECT 1 FROM asset_versions v WHERE v.blob_id = blobs.id
) OR EXISTS (
    SELECT 1 FROM assets a WHERE a.current_blob_id = blobs.id
);
