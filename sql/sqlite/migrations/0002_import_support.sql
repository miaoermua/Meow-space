-- 0002_import_support.sql — minimal additions for the real-file import loop.
--
-- Changes:
-- 1. blobs.mime_type becomes nullable (import decides the final mime type;
--    blob rows may be registered before a type is known).
-- 2. blobs.content_hash gets an index so content-addressed lookup
--    (dedup candidate) is cheap.
-- 3. assets.mime_type stays NOT NULL: an asset always has a resolved type.

PRAGMA foreign_keys = ON;

CREATE TABLE blobs_new (
    id           TEXT PRIMARY KEY,
    size_bytes   INTEGER NOT NULL CHECK (size_bytes >= 0),
    mime_type    TEXT,
    content_hash TEXT,
    location_id  TEXT NOT NULL REFERENCES storage_locations(id) ON DELETE RESTRICT,
    created_at   TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

INSERT INTO blobs_new (id, size_bytes, mime_type, content_hash, location_id, created_at)
SELECT id, size_bytes, mime_type, content_hash, location_id, created_at FROM blobs;

DROP TABLE blobs;

ALTER TABLE blobs_new RENAME TO blobs;

CREATE INDEX idx_blobs_location ON blobs(location_id);
CREATE INDEX idx_blobs_content_hash ON blobs(content_hash);