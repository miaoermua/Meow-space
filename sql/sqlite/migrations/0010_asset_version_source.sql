-- 0010_asset_version_source.sql — persist AssetVersion.source.
--
-- The domain model (mw-domain/src/version.rs) has carried `source:
-- Option<String>` since the beginning, but no migration ever created the
-- column, so every write silently dropped the value and every read returned
-- None. This migration adds the missing column.
--
-- Rules:
--   * NULLABLE — old rows keep NULL; we never fabricate a provenance.
--   * ADD COLUMN only — no table rebuild, no existing semantics changed.
--   * Idempotency follows the 0005/0008 convention: ALTER TABLE ADD COLUMN
--     runs once under the runner's schema_migrations guard, so a repeated
--     execution is harmless on a fresh database and a re-applied migration
--     on an existing one is a no-op (the runner skips applied versions).

ALTER TABLE asset_versions ADD COLUMN source TEXT;