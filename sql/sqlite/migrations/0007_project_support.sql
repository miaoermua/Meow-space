-- 0007_project_support.sql — Project domain tables (pure additions).
--
-- Phase 1 scope (docs/audits/project-domain-readiness.md §5):
--   * projects      — name + description only. No status/archived columns,
--     no path on the project row (the folder is project_roots).
--   * project_roots — one root per project (UNIQUE project_id). No
--     volume_id/fs_file_id/relative_path columns: those belong to the
--     relocation work (0008), not here.
--   * project_assets — many-to-many link between projects and assets.
--     Composite PK (project_id, asset_id) makes duplicate linking a
--     constraint violation; both FKs are ON DELETE CASCADE so deleting a
--     project (or an asset row) removes the links but never touches the
--     assets/blobs/asset_versions/storage_locations rows themselves.
--
-- Deliberately NOT added: no global UNIQUE on project_roots.path (the same
-- folder may belong to more than one project), no UNIQUE on projects.name
-- (duplicate project names are allowed, mirroring assets.name since 0004).
--
-- Idempotency follows 0005: CREATE TABLE/INDEX IF NOT EXISTS is harmless on
-- a manual re-run, and the schema_migrations ledger in the runner skips
-- already-applied versions entirely. No existing table is modified, so
-- pre-0007 data stays readable with zero backfill. Timestamps and ids keep
-- the house convention (RFC 3339 TEXT, UUIDv7 TEXT — see 0001_init.sql).

PRAGMA foreign_keys = ON;

-- The name CHECK enforces non-blank at the schema level too (the domain
-- and application layers validate first; this is the last line of defense).
CREATE TABLE IF NOT EXISTS projects (
    id          TEXT PRIMARY KEY,
    name        TEXT NOT NULL CHECK (TRIM(name) <> ''),
    description TEXT DEFAULT NULL,
    created_at  TEXT NOT NULL,
    updated_at  TEXT NOT NULL
);

-- One project has exactly one root. The UNIQUE project_id index provides
-- both the per-project lookup and the one-root rule; a second plain index
-- on project_id would be redundant.
CREATE TABLE IF NOT EXISTS project_roots (
    id         TEXT PRIMARY KEY,
    project_id TEXT NOT NULL UNIQUE REFERENCES projects(id) ON DELETE CASCADE,
    path       TEXT NOT NULL CHECK (TRIM(path) <> ''),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS project_assets (
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    asset_id   TEXT NOT NULL REFERENCES assets(id) ON DELETE CASCADE,
    created_at TEXT NOT NULL,
    PRIMARY KEY (project_id, asset_id)
);

-- Reverse lookup: "which projects use this asset" (the composite PK already
-- covers "which assets does this project use").
CREATE INDEX IF NOT EXISTS idx_project_assets_asset ON project_assets(asset_id);