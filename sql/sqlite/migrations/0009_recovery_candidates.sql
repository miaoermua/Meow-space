-- 0009_recovery_candidates.sql — recovery candidate discovery (candidate
-- discovery only; no review UI, no apply, no automatic restore).
--
-- A candidate row is the record of one discovery: a file found inside a
-- project root whose content hash matches the hash a `missing` reference
-- location expected. Candidates are EVIDENCE, never action — every one still
-- needs the user's confirmation, whatever its match_kind.
--
-- Scope and rules:
--
--   * Source reference — snapshot (option B). `source_location_id` and
--     `project_id` are plain TEXT snapshots with NO foreign keys and NO
--     cascade. Deleting the storage location (or the project) must NOT
--     silently destroy discovered evidence: a candidate survives its source
--     row and stays queryable. That is why these columns are unconstrained.
--
--   * Identity pairing rule (migration 0008 convention). On both sides of
--     the row (the candidate file and the expected location) the identity
--     pair `volume_id` + `fs_file_id` is stored together or not at all: a
--     bare fs_file_id is per-volume and therefore ambiguous. The pairing is
--     a write-time domain rule enforced by the repository; here both members
--     are simply nullable.
--
--   * Evidence grading (match_kind, CHECK-constrained), strongest first:
--       'path_and_hash'     — found AT the recorded relative path under the
--                              project root AND hash equal. The file came
--                              back where it was.
--       'identity_and_hash' — hash equal and the (volume_id, fs_file_id)
--                              pair matches the recorded identity (the same
--                              file object, moved elsewhere inside the root).
--       'hash_only'         — hash equal only; no path or identity evidence.
--     An identity MISMATCH never excludes a candidate — it only downgrades
--     the evidence. All matches are kept as candidates.
--
--   * NOT NULL where the evidence is structural: `candidate_hash` and
--     `expected_hash` are required (a candidate exists precisely because a
--     comparison happened), `source_status_at_discovery` is CHECK-ed to
--     'missing' — discovery only ever processes missing locations, so any
--     other value is a bug, not a state.
--
--   * Pending uniqueness via a PARTIAL UNIQUE index instead of a table-level
--     UNIQUE(source_location_id, candidate_path): the history of stale rows
--     must be preservable, and a rediscovery after a stale verdict may insert
--     a fresh record for the same path. `WHERE state = 'pending'` enforces
--     "at most one live candidate per (location, path)" while stale/confirmed/
--     rejected rows coexist.
--
--   * state lifecycle (CHECK-constrained): 'pending' (awaiting user review)
--     → 'confirmed' (user accepted) / 'rejected' (user declined) / 'stale'
--     (no longer true — source resolved or candidate gone). Stale rows are
--     history and are NEVER revived by a later discovery; a rediscovery
--     inserts a new record. Transitions beyond 'pending' are applied by the
--     later review/apply phase, never by discovery.
--
-- Idempotency: plain CREATE runs once under the runner's schema_migrations
-- ledger (0005/0006 precedent); timestamps are RFC 3339 TEXT (house
-- convention from 0001).

PRAGMA foreign_keys = ON;

CREATE TABLE recovery_candidates (
    id          TEXT PRIMARY KEY,
    source_location_id TEXT NOT NULL,
    project_id  TEXT NOT NULL,
    candidate_path     TEXT NOT NULL,
    candidate_volume_id TEXT,
    candidate_fs_file_id TEXT,
    candidate_size     INTEGER NOT NULL,
    candidate_mtime    TEXT,
    candidate_hash     TEXT NOT NULL,
    expected_blob_id   TEXT NOT NULL,
    expected_hash      TEXT NOT NULL,
    expected_relative_path TEXT,
    source_path_at_discovery   TEXT NOT NULL,
    source_status_at_discovery TEXT NOT NULL CHECK (source_status_at_discovery = 'missing'),
    expected_volume_id TEXT,
    expected_fs_file_id TEXT,
    match_kind TEXT NOT NULL CHECK (match_kind IN ('path_and_hash','identity_and_hash','hash_only')),
    discovered_at TEXT NOT NULL,
    state TEXT NOT NULL DEFAULT 'pending' CHECK (state IN ('pending','confirmed','rejected','stale'))
);

-- At most one PENDING candidate per (source location, candidate path).
-- Stale history may keep rows for the same pair; a rediscovery after a stale
-- verdict inserts a new record instead of reviving the old one.
CREATE UNIQUE INDEX idx_recovery_candidates_pending_path
    ON recovery_candidates(source_location_id, candidate_path)
    WHERE state = 'pending';

-- Round-14 access patterns: review lists per location / per project.
CREATE INDEX idx_recovery_candidates_location ON recovery_candidates(source_location_id, state);
CREATE INDEX idx_recovery_candidates_project ON recovery_candidates(project_id, state);