-- 0008_reference_identity_status.sql — filesystem identity columns and a
-- per-location status column on storage_locations (pure additions).
--
-- Scope (docs/audits/project-domain-readiness.md §5, 差异 #6/#8):
--   * volume_id     — stable identifier of the volume/device the location
--                     lives on. Nullable, NO global UNIQUE: the same volume
--                     id may legitimately appear on many location rows.
--   * fs_file_id    — filesystem-level file identity (inode / FILE_ID class).
--                     Nullable, NO global UNIQUE, and only meaningful in
--                     combination with volume_id (file ids are per-volume, so
--                     a bare fs_file_id is ambiguous). The pairing is a
--                     write-time domain rule enforced by the repository, not
--                     a table constraint.
--   * relative_path — the location path relative to the PROJECT ROOT
--                     (`project_roots.path`, the folder a project is rooted
--                     at). Chosen because relocation detection happens while
--                     walking a project root; the path is stored with forward
--                     slashes and no leading separator. Nullable: legacy rows
--                     and non-project locations stay NULL.
--   * status        — current state of THIS storage location. Lives on the
--                     location, never on Asset: one asset may have several
--                     locations with different states, so asset-level status
--                     would be a lie. Enumerated via CHECK:
--                       'verified'   — content hash confirmed; file is good.
--                       'unverified' — never confirmed (also the backfill for
--                                     pre-0008 rows: they WERE never checked).
--                       'changed'    — a check found the file differs.
--                       'missing'    — the volume is reachable but the file
--                                      itself is gone.
--                       'offline'    — the volume is not mounted/reachable.
--                     Missing and offline are deliberately distinct: "disk
--                     not mounted" is not "file lost".
--   * verified_at   — last SUCCESSFUL verification (RFC 3339 TEXT, house
--                     convention from 0001). NULL until first verified.
--   * checked_at    — last time the location was CHECKED at all (RFC 3339
--                     TEXT). Kept apart from verified_at because a check may
--                     end in 'changed'/'missing'/'offline', not success.
--
-- Idempotency: ALTER TABLE ADD COLUMN runs once under the runner's
-- schema_migrations ledger (0005/0006 precedent); the NOT NULL status column
-- carries DEFAULT 'unverified' so existing rows are backfilled honestly —
-- legacy rows were never verified by anything, which is exactly 'unverified'.
--
-- NOT changed: the existing `path` column keeps its identity semantics
-- (UNIQUE(mode, path) is still the upsert key; 0001/0004 untouched). The new
-- identity columns are additional hints, never replacements.

PRAGMA foreign_keys = ON;

ALTER TABLE storage_locations ADD COLUMN volume_id TEXT;
ALTER TABLE storage_locations ADD COLUMN fs_file_id TEXT;
ALTER TABLE storage_locations ADD COLUMN relative_path TEXT;
ALTER TABLE storage_locations ADD COLUMN status TEXT NOT NULL DEFAULT 'unverified'
    CHECK (status IN ('verified', 'unverified', 'changed', 'missing', 'offline'));
ALTER TABLE storage_locations ADD COLUMN verified_at TEXT;
ALTER TABLE storage_locations ADD COLUMN checked_at TEXT;