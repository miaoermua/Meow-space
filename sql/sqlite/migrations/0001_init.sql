-- 0001_init.sql — initial schema for media-workspace (SQLite).
--
-- Tables: storage_locations, blobs, assets, asset_versions.
-- Timestamps are stored as RFC 3339 TEXT; ids are UUIDv7 TEXT.

PRAGMA foreign_keys = ON;

CREATE TABLE storage_locations (
    id         TEXT PRIMARY KEY,
    mode       TEXT NOT NULL CHECK (mode IN ('reference', 'managed')),
    path       TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    UNIQUE (mode, path)
);

CREATE TABLE blobs (
    id           TEXT PRIMARY KEY,
    size_bytes   INTEGER NOT NULL CHECK (size_bytes >= 0),
    mime_type    TEXT NOT NULL,
    content_hash TEXT,
    location_id  TEXT NOT NULL REFERENCES storage_locations(id) ON DELETE RESTRICT,
    created_at   TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE INDEX idx_blobs_location ON blobs(location_id);

CREATE TABLE assets (
    id               TEXT PRIMARY KEY,
    name             TEXT NOT NULL UNIQUE,
    mime_type        TEXT NOT NULL,
    current_blob_id  TEXT NOT NULL REFERENCES blobs(id) ON DELETE RESTRICT,
    latest_version   INTEGER NOT NULL DEFAULT 1 CHECK (latest_version >= 1),
    created_at       TEXT NOT NULL,
    updated_at       TEXT NOT NULL,
    deleted_at       TEXT DEFAULT NULL
);

CREATE INDEX idx_assets_deleted_at ON assets(deleted_at);

CREATE TABLE asset_versions (
    asset_id   TEXT NOT NULL REFERENCES assets(id) ON DELETE CASCADE,
    version    INTEGER NOT NULL CHECK (version >= 1),
    blob_id    TEXT NOT NULL REFERENCES blobs(id) ON DELETE RESTRICT,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    PRIMARY KEY (asset_id, version),
    UNIQUE (asset_id, blob_id)
);