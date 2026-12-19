//! Integrity check use case (phase 1): check the registered Reference
//! storage locations of a project's assets.
//!
//! Change detection here is a **location-integrity check of already-registered
//! assets**, not another scan of project directories. The two entries stay
//! apart: "扫描文件夹" discovers which files a folder holds
//! ([`crate::scanner`]); this checks whether the files assets were registered
//! against still exist and still match their recorded content hash. Only
//! registered Reference StorageLocations are checked — unregistered files are
//! never checked and never hashed.
//!
//! Responsibilities split cleanly:
//! - [`enqueue_project_integrity_check`] — the **business entry**: resolve the
//!   project (must exist), then submit one `"project_integrity_check"` record
//!   to the existing task store. One project = one task; the task walks the
//!   project's registered reference locations internally, never per-file
//!   queue entries.
//! - [`check_project_reference_locations`] — the **background worker body**:
//!   filesystem reads plus repository-trait writes. Never copies, moves or
//!   modifies original files; never creates AssetVersions; never overwrites
//!   the recorded hash; no automatic relocations or repairs.
//!
//! Verdict rules (per location, checked independently — an asset with several
//! reference locations is checked at every one, and each records its own
//! state):
//! - location path empty / not absolute → error, status unchanged
//! - location not accessible (permission, structural, undetermined I/O) →
//!   error, status unchanged — never a Missing/Offline misjudgement
//! - file absent while the location is reachable → `missing` (`checked_at`
//!   set; historical `verified_at` kept)
//! - file present, no recorded hash to compare → `unverified` (`checked_at`
//!   set) — a skip, distinct from a permission error in the reason text
//! - file present, streamed SHA-256 with a stability check around the read:
//!   - stable and equal to the blob's recorded `sha256:` hash →
//!     `verified` (`verified_at` + `checked_at` set)
//!   - stable and different → `changed` (`checked_at` set; `verified_at`
//!     history kept; the original blob and AssetVersions stay untouched)
//!   - the file changed during hashing → error, status unchanged
//!
//! `verified_at` only ever records the most recent *successful* verification;
//! a later missing/changed result never clears it
//! ([`StorageStatusRepository::mark_checked`] touches only `checked_at`).

use mw_common::{Error, Id, Result};
use mw_database::StorageStatusRepository;
use mw_domain::StorageStatus;

/// The task kind the integrity check submits. Apps register a handler for
/// this kind in the existing handler registry; the constant keeps both sides
/// in sync.
pub const PROJECT_INTEGRITY_KIND: &str = "project_integrity_check";

/// JSON payload of an integrity-check task. One task per project; the worker
/// enumerates registered reference locations internally.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct IntegrityPayload {
    pub project_id: Id,
}

/// Build the task payload for an integrity check. Kept separate from the
/// enqueue side (composition root) so this stays a pure use-case module.
pub fn build_integrity_payload(project_id: Id) -> Result<String> {
    serde_json::to_string(&IntegrityPayload { project_id }).map_err(|e| Error::InvalidParam {
        message: format!("cannot encode integrity payload: {e}"),
    })
}

/// Parse a task payload back into its project id.
pub fn parse_integrity_payload(json: &str) -> Result<Id> {
    let payload: IntegrityPayload =
        serde_json::from_str(json).map_err(|e| Error::InvalidParam {
            message: format!("bad integrity payload: {e}"),
        })?;
    Ok(payload.project_id)
}

/// Read port: every registered Reference-mode storage location in a project,
/// joined with the hash recorded for it.
///
/// Deliberately narrow — only reference locations enter the check. Managed
/// blobs live in Meow's own store and are not location-integrity concerns;
/// scanned-but-unregistered files never appear here.
///
/// `expected_hash` is the blob's `content_hash` (`sha256:<hex>`), `None` when
/// the blob has no recorded hash — there is then nothing to compare against,
/// so a check can conclude `unverified` but never `verified`.
#[derive(Debug, Clone)]
pub struct ReferenceLocation {
    pub location_id: Id,
    pub asset_id: Id,
    pub path: String,
    pub expected_hash: Option<String>,
}

/// The ports the check needs: where locations come from, and where verdicts
/// are written. Both are trait objects so the worker body stays free of any
/// concrete database type.
pub struct IntegrityPorts<'a> {
    pub locations: &'a dyn ReferenceLocationSource,
    pub status: &'a dyn StorageStatusRepository,
}

/// Read port: reference-mode locations of a project's assets.
pub trait ReferenceLocationSource: Send + Sync {
    /// Every registered reference location of the project's assets, each
    /// paired with its blob's recorded content hash. An asset with several
    /// reference locations appears once per location.
    fn reference_locations_for_project(&self, project_id: Id) -> Result<Vec<ReferenceLocation>>;
}

/// Aggregate result of one integrity check.
///
/// Task status and business result stay separate: a check can *succeed* while
/// individual locations ended changed/missing/error — the counters record
/// that honestly. `cancelled` distinguishes "stopped early, completed results
/// kept" from a full run; un-checked locations are never bulk-marked.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct IntegrityReport {
    pub project_id: Id,
    pub checked_locations: u64,
    pub verified_locations: u64,
    pub changed_locations: u64,
    pub missing_locations: u64,
    pub offline_locations: u64,
    pub error_locations: u64,
    /// Locations that could not be compared because nothing was recorded —
    /// counted separately from `error_locations` (no hash ≠ permission error).
    pub skipped_locations: u64,
    /// Per-location details (capped by the handler before persistence).
    pub details: Vec<LocationDetail>,
    pub cancelled: bool,
    pub started_at: String,
    pub finished_at: String,
}

impl IntegrityReport {
    /// True when anything needs the user's attention (the UI renders this
    /// monochrome — no colour decoration, but prominent).
    pub fn has_attention(&self) -> bool {
        self.changed_locations > 0
            || self.missing_locations > 0
            || self.offline_locations > 0
            || self.error_locations > 0
    }
}

/// One location's check outcome, for the persisted result and the UI list.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct LocationDetail {
    pub location_id: Id,
    pub asset_id: Id,
    pub path: String,
    /// The verdict as recorded (the database read-back), `None` when the
    /// check errored and the status was deliberately left untouched.
    pub status: Option<String>,
    /// Why: what changed/went missing, or why the check errored or was
    /// skipped. "no recorded hash" stays distinct from permission/I/O
    /// errors — the UI must be able to tell them apart.
    pub reason: String,
}

/// Check one project's registered reference locations end to end.
///
/// Orchestration over the ports + filesystem reads. Called by the task handler
/// on a background thread. `cancelled` is checked between locations:
/// cancellation stops the walk and keeps every verdict already committed
/// (writes happen per location as it completes); the remaining locations are
/// left exactly as they were, never bulk-marked Missing/Offline.
pub fn check_project_reference_locations(
    project_id: Id,
    ports: &IntegrityPorts<'_>,
    cancelled: impl Fn() -> bool,
) -> Result<IntegrityReport> {
    let locations = ports
        .locations
        .reference_locations_for_project(project_id)?;

    let mut report = IntegrityReport {
        project_id,
        started_at: mw_common::DateTime::now().to_rfc3339(),
        ..Default::default()
    };

    for loc in locations {
        if cancelled() {
            report.cancelled = true;
            break;
        }
        let outcome = check_one_location(&loc, ports.status);
        report.checked_locations += 1;
        match outcome.verdict {
            Some(StorageStatus::Verified) => report.verified_locations += 1,
            Some(StorageStatus::Changed) => report.changed_locations += 1,
            Some(StorageStatus::Missing) => report.missing_locations += 1,
            Some(StorageStatus::Offline) => report.offline_locations += 1,
            Some(StorageStatus::Unverified) => report.skipped_locations += 1,
            None => report.error_locations += 1,
        }
        report.details.push(outcome.detail);
    }

    report.finished_at = mw_common::DateTime::now().to_rfc3339();
    Ok(report)
}

/// The per-location outcome: what verdict was written, and why.
struct OneCheck {
    verdict: Option<StorageStatus>,
    detail: LocationDetail,
}

/// Check a single location and persist its state. Never propagates a panic;
/// every failure becomes an error detail with the status untouched.
fn check_one_location(loc: &ReferenceLocation, status: &dyn StorageStatusRepository) -> OneCheck {
    let detail_for = |status: Option<String>, reason: String| LocationDetail {
        location_id: loc.location_id,
        asset_id: loc.asset_id,
        path: loc.path.clone(),
        status,
        reason,
    };
    let errored = |reason: String| OneCheck {
        verdict: None,
        detail: detail_for(None, reason),
    };
    let recorded = |back: mw_common::Result<mw_domain::StorageLocation>, reason: String| match back
    {
        Ok(back) => OneCheck {
            verdict: Some(back.status),
            detail: detail_for(Some(back.status.as_str().to_string()), reason),
        },
        Err(e) => errored(format!("could not record verdict: {e}")),
    };

    // 1. Path sanity: empty or relative is a record problem, not a state.
    let path = std::path::Path::new(&loc.path);
    if loc.path.trim().is_empty() || !path.is_absolute() {
        return errored(format!(
            "invalid path (expected an absolute registered path): '{}'",
            loc.path
        ));
    }

    // 2. Reachability. Permission / structural / undetermined failures keep
    //    the status untouched — never Missing, never Offline.
    let probed = mw_filesystem::inspect_path(path);
    if let mw_filesystem::Probed::Inaccessible(problem) = &probed {
        return errored(problem.to_string());
    }

    // 3. The file is gone while the location is reachable → Missing.
    //    `mark_checked` sets checked_at and leaves verified_at history alone.
    if matches!(probed, mw_filesystem::Probed::Absent) {
        return recorded(
            status.mark_checked(loc.location_id, StorageStatus::Missing),
            "file no longer exists at the registered path".to_string(),
        );
    }

    // 4. Nothing to compare against → unverified, checked_at updated.
    let Some(expected) = &loc.expected_hash else {
        return recorded(
            status.mark_checked(loc.location_id, StorageStatus::Unverified),
            "no recorded hash to compare against".to_string(),
        );
    };

    // 5. Present with an expected hash: stable streamed SHA-256, compare.
    //    The stability rule (POSIX dev+ino+size+mtime, non-POSIX
    //    size+mtime) is shared with the import flow via mw-filesystem, so
    //    both places apply exactly one definition of "stable".
    match mw_filesystem::hash_file_stably(path) {
        Err(Error::FileNotAccessible { reason, .. }) => errored(reason),
        Err(Error::PermissionDenied { reason }) => errored(format!("permission denied: {reason}")),
        Err(other) => errored(other.to_string()),
        Ok(actual) => {
            if actual == *expected {
                recorded(
                    status.mark_verified(loc.location_id),
                    "content hash matches the recorded hash".to_string(),
                )
            } else {
                recorded(
                    status.mark_checked(loc.location_id, StorageStatus::Changed),
                    format!(
                        "content differs from recorded hash (expected {expected}, found {actual})"
                    ),
                )
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mw_common::DateTime;
    use mw_database::{
        AssetRepository, AssetVersionRepository, BlobRepository, SqliteAssetRepository,
        SqliteAssetVersionRepository, SqliteBlobRepository, SqliteDatabase,
        SqliteStorageStatusRepository,
    };
    use mw_domain::{Asset, AssetVersion, Blob, StorageLocation};
    use std::sync::Arc;

    /// In-memory fixture: db + repositories, plus a temp directory.
    struct Fixture {
        dir: std::path::PathBuf,
        db: Arc<SqliteDatabase>,
        blobs: SqliteBlobRepository,
        status: SqliteStorageStatusRepository,
        assets: SqliteAssetRepository,
    }

    impl Fixture {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("mwintegrity-{tag}-{}", Id::new()));
            std::fs::create_dir_all(&dir).unwrap();
            let db = Arc::new(SqliteDatabase::open_in_memory().unwrap());
            let blobs = SqliteBlobRepository::new(Arc::clone(&db));
            let assets = SqliteAssetRepository::new(Arc::clone(&db));
            Self {
                blobs,
                status: SqliteStorageStatusRepository::new(Arc::clone(&db)),
                assets,
                db,
                dir,
            }
        }

        /// Register a reference location pointing at `path`, plus a blob with
        /// the given recorded hash. Returns (asset_id, location_id).
        fn register(&self, path: &str, hash: Option<&str>) -> (Id, Id) {
            let loc_id = self
                .blobs
                .upsert_storage_location(&StorageLocation::reference(path))
                .unwrap();
            let asset = Asset::new(mw_domain::NewAsset {
                name: format!("asset-{}", Id::new()),
                mime_type: "text/plain".into(),
                current_blob_id: Id::new(),
            })
            .unwrap();
            let blob = Blob {
                id: asset.current_blob_id,
                size_bytes: 0,
                mime_type: None,
                content_hash: hash.map(str::to_string),
            };
            self.blobs.insert_blob(&blob, loc_id).unwrap();
            self.assets.insert(&asset).unwrap();
            let version = AssetVersion::initial(asset.id, blob.id, 0, DateTime::now());
            SqliteAssetVersionRepository::new(Arc::clone(&self.db))
                .insert_version(&version)
                .unwrap();
            (asset.id, loc_id)
        }

        /// Read one location back through the read-only accessor (no writes —
        /// `update_status` would clobber timestamps).
        fn location(&self, loc_id: Id) -> mw_domain::StorageLocation {
            self.status.read_location(loc_id).unwrap()
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.dir).ok();
        }
    }

    /// Static port over a prebuilt list (the SQL source is covered in
    /// mw-database/mw-core tests; here the walk logic is what matters).
    struct StaticLocations(Vec<ReferenceLocation>);
    impl ReferenceLocationSource for StaticLocations {
        fn reference_locations_for_project(
            &self,
            _project_id: Id,
        ) -> Result<Vec<ReferenceLocation>> {
            Ok(self.0.clone())
        }
    }

    fn write_file(dir: &std::path::Path, name: &str, bytes: &[u8]) -> std::path::PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn payload_roundtrips_and_bad_payload_is_clear() {
        let id = Id::new();
        let json = build_integrity_payload(id).unwrap();
        assert_eq!(parse_integrity_payload(&json).unwrap(), id);
        assert!(parse_integrity_payload("{not json").is_err());
    }

    #[test]
    fn intact_file_verifies_and_stamps_both_timestamps() {
        let fx = Fixture::new("verified");
        let path = write_file(&fx.dir, "a.txt", b"hello");
        let hash = mw_common::hash::sha256_prefixed(b"hello");
        let (_asset, loc_id) = fx.register(&path.to_string_lossy(), Some(&hash));

        let ports = IntegrityPorts {
            locations: &StaticLocations(vec![ReferenceLocation {
                location_id: loc_id,
                asset_id: _asset,
                path: path.to_string_lossy().to_string(),
                expected_hash: Some(hash),
            }]),
            status: &fx.status,
        };
        let report = check_project_reference_locations(Id::new(), &ports, || false).unwrap();
        assert_eq!(report.verified_locations, 1);
        assert_eq!(report.error_locations, 0);

        let back = fx.location(loc_id);
        assert_eq!(back.status, StorageStatus::Verified);
        assert!(back.verified_at.is_some());
        assert!(back.checked_at.is_some());
    }

    #[test]
    fn changed_content_marks_changed_not_verified() {
        let fx = Fixture::new("changed");
        let path = write_file(&fx.dir, "a.txt", b"hello");
        let stale = mw_common::hash::sha256_prefixed(b"goodbye");
        let (asset, loc_id) = fx.register(&path.to_string_lossy(), Some(&stale));

        let ports = IntegrityPorts {
            locations: &StaticLocations(vec![ReferenceLocation {
                location_id: loc_id,
                asset_id: asset,
                path: path.to_string_lossy().to_string(),
                expected_hash: Some(stale),
            }]),
            status: &fx.status,
        };
        let report = check_project_reference_locations(Id::new(), &ports, || false).unwrap();
        assert_eq!(report.changed_locations, 1);
        assert_eq!(report.verified_locations, 0);

        let back = fx.location(loc_id);
        assert_eq!(back.status, StorageStatus::Changed);
        // verified_at history is untouched by a changed verdict... (nothing
        // was ever verified here, so it stays None — the retention property
        // is asserted in verified_at_survives_later_missing_and_changed).
        assert!(back.checked_at.is_some());
    }

    #[test]
    fn missing_file_is_missing_when_location_reachable() {
        let fx = Fixture::new("missing");
        let gone = fx.dir.join("gone.txt"); // never created
        let hash = mw_common::hash::sha256_prefixed(b"x");
        let (asset, loc_id) = fx.register(&gone.to_string_lossy(), Some(&hash));

        let ports = IntegrityPorts {
            locations: &StaticLocations(vec![ReferenceLocation {
                location_id: loc_id,
                asset_id: asset,
                path: gone.to_string_lossy().to_string(),
                expected_hash: Some(hash),
            }]),
            status: &fx.status,
        };
        let report = check_project_reference_locations(Id::new(), &ports, || false).unwrap();
        assert_eq!(report.missing_locations, 1);
        assert_eq!(fx.location(loc_id).status, StorageStatus::Missing);
    }

    #[test]
    fn permission_denied_is_an_error_not_missing() {
        let fx = Fixture::new("permission");
        // Locked parent directory: probing the child is Inaccessible, never
        // Absent — the verdict must be an error with the status untouched.
        let locked = fx.dir.join("locked");
        std::fs::create_dir_all(&locked).unwrap();
        let inside = locked.join("secret.txt");
        std::fs::write(&inside, b"s").unwrap();
        std::fs::set_permissions(&locked, {
            use std::os::unix::fs::PermissionsExt;
            std::fs::Permissions::from_mode(0o000)
        })
        .unwrap();

        let hash = mw_common::hash::sha256_prefixed(b"s");
        let (asset, loc_id) = fx.register(&inside.to_string_lossy(), Some(&hash));
        let ports = IntegrityPorts {
            locations: &StaticLocations(vec![ReferenceLocation {
                location_id: loc_id,
                asset_id: asset,
                path: inside.to_string_lossy().to_string(),
                expected_hash: Some(hash),
            }]),
            status: &fx.status,
        };
        let report = check_project_reference_locations(Id::new(), &ports, || false).unwrap();
        assert_eq!(report.error_locations, 1);
        assert_eq!(report.missing_locations, 0);
        assert_eq!(report.offline_locations, 0);

        // Status untouched by the check: still unverified.
        let back = fx
            .blobs
            .get_blob_location(
                SqliteAssetRepository::new(Arc::clone(&fx.db))
                    .get(asset)
                    .unwrap()
                    .current_blob_id,
            )
            .unwrap();
        assert_eq!(back.status, StorageStatus::Unverified);
        std::fs::set_permissions(&locked, {
            use std::os::unix::fs::PermissionsExt;
            std::fs::Permissions::from_mode(0o755)
        })
        .unwrap();
    }

    #[test]
    fn no_recorded_hash_skips_as_unverified_not_verified() {
        let fx = Fixture::new("nohash");
        let path = write_file(&fx.dir, "a.txt", b"hello");
        let (asset, loc_id) = fx.register(&path.to_string_lossy(), None);

        let ports = IntegrityPorts {
            locations: &StaticLocations(vec![ReferenceLocation {
                location_id: loc_id,
                asset_id: asset,
                path: path.to_string_lossy().to_string(),
                expected_hash: None,
            }]),
            status: &fx.status,
        };
        let report = check_project_reference_locations(Id::new(), &ports, || false).unwrap();
        assert_eq!(report.skipped_locations, 1);
        assert_eq!(report.verified_locations, 0);
        assert_eq!(report.error_locations, 0);

        let back = fx.location(loc_id);
        assert_eq!(back.status, StorageStatus::Unverified);
        assert!(back.verified_at.is_none());
        assert!(back.checked_at.is_some());
        // The skip reason is distinct from an error's reason.
        assert_eq!(
            report.details[0].reason,
            "no recorded hash to compare against"
        );
    }

    #[test]
    fn empty_path_is_an_error_with_status_untouched() {
        let fx = Fixture::new("emptypath");
        let (asset, loc_id) = fx.register("/placeholder", None);
        let ports = IntegrityPorts {
            locations: &StaticLocations(vec![ReferenceLocation {
                location_id: loc_id,
                asset_id: asset,
                path: String::new(),
                expected_hash: Some(mw_common::hash::sha256_prefixed(b"x")),
            }]),
            status: &fx.status,
        };
        let report = check_project_reference_locations(Id::new(), &ports, || false).unwrap();
        assert_eq!(report.error_locations, 1);
        assert!(report.details[0].status.is_none());
    }

    #[test]
    fn multiple_locations_are_checked_independently() {
        let fx = Fixture::new("multi");
        let good = write_file(&fx.dir, "good.txt", b"hello");
        let bad = write_file(&fx.dir, "bad.txt", b"hello");
        let gone = fx.dir.join("gone.txt");
        let hash = mw_common::hash::sha256_prefixed(b"hello");

        let (asset, loc_good) = fx.register(&good.to_string_lossy(), Some(&hash));
        let (asset2, loc_changed) = fx.register(&bad.to_string_lossy(), None);
        let _ = asset2;
        let (asset3, loc_missing) = fx.register(&gone.to_string_lossy(), Some(&hash));

        // Force loc_changed's expected hash to something wrong by re-checking
        // through a mismatching recorded hash: simplest is registering with a
        // stale hash instead — redo it cleanly.
        let stale = mw_common::hash::sha256_prefixed(b"stale");
        let ports = IntegrityPorts {
            locations: &StaticLocations(vec![
                ReferenceLocation {
                    location_id: loc_good,
                    asset_id: asset,
                    path: good.to_string_lossy().to_string(),
                    expected_hash: Some(hash.clone()),
                },
                ReferenceLocation {
                    location_id: loc_changed,
                    asset_id: asset2,
                    path: bad.to_string_lossy().to_string(),
                    expected_hash: Some(stale),
                },
                ReferenceLocation {
                    location_id: loc_missing,
                    asset_id: asset3,
                    path: gone.to_string_lossy().to_string(),
                    expected_hash: Some(hash),
                },
            ]),
            status: &fx.status,
        };
        let report = check_project_reference_locations(Id::new(), &ports, || false).unwrap();
        assert_eq!(report.checked_locations, 3);
        assert_eq!(report.verified_locations, 1);
        assert_eq!(report.changed_locations, 1);
        assert_eq!(report.missing_locations, 1);

        // Each location recorded its own state independently.
        assert_eq!(fx.location(loc_good).status, StorageStatus::Verified);
        assert_eq!(fx.location(loc_changed).status, StorageStatus::Changed);
        assert_eq!(fx.location(loc_missing).status, StorageStatus::Missing);
    }

    #[test]
    fn cancellation_keeps_completed_results_and_touches_nothing_pending() {
        let fx = Fixture::new("cancel");
        let first = write_file(&fx.dir, "first.txt", b"hello");
        let second = write_file(&fx.dir, "second.txt", b"world");
        let hash1 = mw_common::hash::sha256_prefixed(b"hello");
        let hash2 = mw_common::hash::sha256_prefixed(b"world");
        let (a1, loc1) = fx.register(&first.to_string_lossy(), Some(&hash1));
        let (a2, loc2) = fx.register(&second.to_string_lossy(), Some(&hash2));

        let counting = CountingLocations {
            inner: StaticLocations(vec![
                ReferenceLocation {
                    location_id: loc1,
                    asset_id: a1,
                    path: first.to_string_lossy().to_string(),
                    expected_hash: Some(hash1),
                },
                ReferenceLocation {
                    location_id: loc2,
                    asset_id: a2,
                    path: second.to_string_lossy().to_string(),
                    expected_hash: Some(hash2),
                },
            ]),
            calls: std::sync::atomic::AtomicUsize::new(0),
        };
        let ports = IntegrityPorts {
            locations: &counting,
            status: &fx.status,
        };
        // Cancel flips once the location list has been served: the walk
        // stops before the first location. Completed results (none yet)
        // are kept; pending locations are never bulk-marked.
        let report =
            check_project_reference_locations(Id::new(), &ports, || counting.call_count() >= 1)
                .unwrap();
        assert!(report.cancelled);
        assert_eq!(report.checked_locations, 0);
        assert_eq!(fx.location(loc1).status, StorageStatus::Unverified);
        assert_eq!(fx.location(loc2).status, StorageStatus::Unverified);
        assert_eq!(fx.location(loc1).checked_at, None);
        assert_eq!(fx.location(loc2).checked_at, None);

        // The stronger property — mid-run cancellation keeps completed
        // results — is exercised end-to-end in mw-core (cancel through the
        // task system with real handler polling).
    }

    /// A location source that counts how often it was called, so the cancel
    /// closure above can observe the walk's progress.
    struct CountingLocations {
        inner: StaticLocations,
        calls: std::sync::atomic::AtomicUsize,
    }
    impl CountingLocations {
        fn call_count(&self) -> usize {
            self.calls.load(std::sync::atomic::Ordering::SeqCst)
        }
    }
    impl ReferenceLocationSource for CountingLocations {
        fn reference_locations_for_project(
            &self,
            project_id: Id,
        ) -> Result<Vec<ReferenceLocation>> {
            self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            self.inner.reference_locations_for_project(project_id)
        }
    }

    #[test]
    fn verified_at_survives_later_missing_and_changed() {
        let fx = Fixture::new("history");
        let path = write_file(&fx.dir, "a.txt", b"hello");
        let hash = mw_common::hash::sha256_prefixed(b"hello");
        let (asset, loc_id) = fx.register(&path.to_string_lossy(), Some(&hash));
        let check = |expected: Option<String>| {
            let ports = IntegrityPorts {
                locations: &StaticLocations(vec![ReferenceLocation {
                    location_id: loc_id,
                    asset_id: asset,
                    path: path.to_string_lossy().to_string(),
                    expected_hash: expected,
                }]),
                status: &fx.status,
            };
            check_project_reference_locations(Id::new(), &ports, || false).unwrap();
        };

        // First check verifies.
        check(Some(hash.clone()));
        let verified = fx.location(loc_id);
        assert_eq!(verified.status, StorageStatus::Verified);
        let verified_at = verified.verified_at.expect("verified_at set");

        // Second check: content changed → changed, verified_at history kept.
        std::fs::write(&path, b"tampered").unwrap();
        check(Some(hash.clone()));
        let after_changed = fx.location(loc_id);
        assert_eq!(after_changed.status, StorageStatus::Changed);
        assert_eq!(after_changed.verified_at, Some(verified_at));

        // Third check: file removed → missing, verified_at still kept.
        std::fs::remove_file(&path).unwrap();
        check(Some(hash));
        let after_missing = fx.location(loc_id);
        assert_eq!(after_missing.status, StorageStatus::Missing);
        assert_eq!(after_missing.verified_at, Some(verified_at));
    }

    #[test]
    fn repeated_check_is_stable_and_refreshes_checked_at() {
        let fx = Fixture::new("repeat");
        let path = write_file(&fx.dir, "a.txt", b"hello");
        let hash = mw_common::hash::sha256_prefixed(b"hello");
        let (asset, loc_id) = fx.register(&path.to_string_lossy(), Some(&hash));
        let ports = IntegrityPorts {
            locations: &StaticLocations(vec![ReferenceLocation {
                location_id: loc_id,
                asset_id: asset,
                path: path.to_string_lossy().to_string(),
                expected_hash: Some(hash),
            }]),
            status: &fx.status,
        };

        check_project_reference_locations(Id::new(), &ports, || false).unwrap();
        let first = fx.location(loc_id);
        check_project_reference_locations(Id::new(), &ports, || false).unwrap();
        let second = fx.location(loc_id);

        assert_eq!(first.status, StorageStatus::Verified);
        assert_eq!(second.status, StorageStatus::Verified);
        assert!(second.checked_at.is_some());
        assert!(second.verified_at.is_some());
        // DateTime is not PartialOrd; compare via the RFC3339 strings (the
        // timestamps the database actually stores).
        assert!(second.checked_at.unwrap().to_rfc3339() >= first.checked_at.unwrap().to_rfc3339());
        assert!(
            second.verified_at.unwrap().to_rfc3339() >= first.verified_at.unwrap().to_rfc3339()
        );
    }

    #[test]
    fn check_never_creates_versions_or_modifies_files() {
        let fx = Fixture::new("untouched");
        let original = b"hello";
        let path = write_file(&fx.dir, "a.txt", original);
        let hash = mw_common::hash::sha256_prefixed(original);
        let (asset, loc_id) = fx.register(&path.to_string_lossy(), Some(&hash));

        let ports = IntegrityPorts {
            locations: &StaticLocations(vec![ReferenceLocation {
                location_id: loc_id,
                asset_id: asset,
                path: path.to_string_lossy().to_string(),
                expected_hash: Some(hash.clone()),
            }]),
            status: &fx.status,
        };
        check_project_reference_locations(Id::new(), &ports, || false).unwrap();

        // The original file is byte-identical.
        assert_eq!(std::fs::read(&path).unwrap(), original);
        // No new asset version was created (exactly the initial one).
        let versions = SqliteAssetVersionRepository::new(Arc::clone(&fx.db))
            .list_versions(asset)
            .unwrap();
        assert_eq!(versions.len(), 1);
        // The recorded hash was not overwritten.
        let blob = fx
            .blobs
            .get_blob(
                SqliteAssetRepository::new(Arc::clone(&fx.db))
                    .get(asset)
                    .unwrap()
                    .current_blob_id,
            )
            .unwrap();
        assert_eq!(blob.content_hash.as_deref(), Some(hash.as_str()));
    }
}
