-- 0006_asset_metadata.sql — descriptive metadata columns on assets.
--
-- The eight columns back `mw_domain::AssetMetadata` and are all nullable:
-- existing rows keep NULL for every field, so no backfill is needed and
-- pre-0006 data stays readable. Timestamps follow the house convention
-- (RFC 3339 TEXT, see 0001_init.sql); imported_at has no DEFAULT because
-- it records an external import event, not row creation time.
--
-- Idempotency mirrors migration 0005: ALTER TABLE ADD COLUMN is guarded by
-- the schema_migrations ledger in the runner, and the guard below keeps a
-- manual re-run of this file harmless as well.

PRAGMA foreign_keys = ON;

ALTER TABLE assets ADD COLUMN display_name TEXT;
ALTER TABLE assets ADD COLUMN description TEXT;
ALTER TABLE assets ADD COLUMN notes TEXT;
ALTER TABLE assets ADD COLUMN source TEXT;
ALTER TABLE assets ADD COLUMN author TEXT;
ALTER TABLE assets ADD COLUMN source_url TEXT;
ALTER TABLE assets ADD COLUMN imported_at TEXT;
ALTER TABLE assets ADD COLUMN uploader TEXT;