//! StorageLocation and the three storage modes.
//!
//! Modes are part of the type system (ADR-0004):
//!
//! - **Reference**: the file stays where the user put it. Meow records the
//!   path only. It never copies, moves, or modifies the original.
//! - **Managed**: Meow copied the bytes into its own store and owns them.
//! - **Cache**: derived data (thumbnails, previews, transcodes). Fully
//!   disposable, never backed up, never mistaken for a real blob.
//!
//! Change-detection bookkeeping lives alongside the path so the scanner can
//! decide cheaply whether a reference file needs re-hashing.

use mw_common::{DateTime, Id};

/// How the workspace relates to the underlying file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StorageMode {
    /// Reference mode: the workspace only records an external path; the file
    /// stays where it is and the workspace never modifies it.
    Reference,
    /// Managed mode: the workspace copies the content into its own store and
    /// owns it.
    Managed,
    /// Cache mode: derived, fully disposable content (thumbnails, previews,
    /// transcodes). Always safe to delete and rebuild from managed/reference
    /// content; lives outside backups.
    Cache,
}

impl StorageMode {
    /// The database spelling (schema CHECK constraint).
    pub const fn as_str(&self) -> &'static str {
        match self {
            StorageMode::Reference => "reference",
            StorageMode::Managed => "managed",
            StorageMode::Cache => "cache",
        }
    }

    /// Parse from the database spelling. `None` for unknown values.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "reference" => Some(StorageMode::Reference),
            "managed" => Some(StorageMode::Managed),
            "cache" => Some(StorageMode::Cache),
            _ => None,
        }
    }

    /// True when content in this mode may be deleted without user consent
    /// (only derived data qualifies).
    pub const fn is_disposable(&self) -> bool {
        matches!(self, StorageMode::Cache)
    }

    /// True when Meow holds the authoritative copy of the bytes.
    pub const fn is_owned(&self) -> bool {
        matches!(self, StorageMode::Managed)
    }
}

/// The state a storage location is in (migration 0008, CHECK-constrained).
///
/// `Missing` and `Offline` are deliberately distinct: a disk that is not
/// mounted (`Offline`) is not the same thing as a file that is gone
/// (`Missing`). Status lives on the *location*, never on the asset — one
/// asset may have several locations with different states.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StorageStatus {
    /// Content hash confirmed at some point; the file is good.
    Verified,
    /// Never confirmed. Also the backfill for pre-0008 rows, which were
    /// indeed never checked.
    Unverified,
    /// A check found the file differs from what was recorded.
    Changed,
    /// The volume is reachable but the file itself is gone.
    Missing,
    /// The volume is not mounted / not reachable.
    Offline,
}

impl StorageStatus {
    /// The database spelling (schema CHECK constraint).
    pub const fn as_str(&self) -> &'static str {
        match self {
            StorageStatus::Verified => "verified",
            StorageStatus::Unverified => "unverified",
            StorageStatus::Changed => "changed",
            StorageStatus::Missing => "missing",
            StorageStatus::Offline => "offline",
        }
    }

    /// Parse from the database spelling. `None` for unknown values.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "verified" => Some(StorageStatus::Verified),
            "unverified" => Some(StorageStatus::Unverified),
            "changed" => Some(StorageStatus::Changed),
            "missing" => Some(StorageStatus::Missing),
            "offline" => Some(StorageStatus::Offline),
            _ => None,
        }
    }
}

/// A physical storage location for a blob.
///
/// The path is the *only* source of identity for reference-mode files; the
/// primary key `(mode, path)` makes re-registration of the same external
/// file idempotent. The filesystem-identity fields below (migration 0008)
/// are additional relocation hints — they never replace the path identity.
#[derive(Debug, Clone, PartialEq)]
pub struct StorageLocation {
    pub id: Id,
    pub mode: StorageMode,
    /// Filesystem path (external for Reference, managed store path for
    /// Managed, cache path for Cache).
    pub path: String,
    /// Stable identifier of the volume/device this location lives on.
    /// No uniqueness: one volume hosts many locations.
    pub volume_id: Option<String>,
    /// Filesystem-level file identity (inode / FILE_ID class). Only
    /// meaningful together with `volume_id` — file ids are per-volume.
    pub fs_file_id: Option<String>,
    /// The location path relative to the PROJECT ROOT (`project_roots.path`),
    /// stored with forward slashes and no leading separator. Relocation
    /// detection walks a project root, so the root is the stable anchor.
    pub relative_path: Option<String>,
    /// Current state of this location (migration 0008).
    pub status: StorageStatus,
    /// Last *successful* verification (RFC 3339), `None` until verified.
    pub verified_at: Option<DateTime>,
    /// Last time the location was checked at all — a check may end in
    /// changed/missing/offline, which is NOT a verification.
    pub checked_at: Option<DateTime>,
}

impl StorageLocation {
    /// Reference-mode location pointing at an external file.
    pub fn reference(path: impl Into<String>) -> Self {
        Self {
            id: Id::new(),
            mode: StorageMode::Reference,
            path: path.into(),
            volume_id: None,
            fs_file_id: None,
            relative_path: None,
            status: StorageStatus::Unverified,
            verified_at: None,
            checked_at: None,
        }
    }

    /// Reference-mode location with a stable id (used when rehydrating).
    pub fn reference_with_id(id: Id, path: impl Into<String>) -> Self {
        Self {
            id,
            mode: StorageMode::Reference,
            path: path.into(),
            volume_id: None,
            fs_file_id: None,
            relative_path: None,
            status: StorageStatus::Unverified,
            verified_at: None,
            checked_at: None,
        }
    }

    /// Managed-mode location inside the workspace store.
    pub fn managed(path: impl Into<String>) -> Self {
        Self {
            id: Id::new(),
            mode: StorageMode::Managed,
            path: path.into(),
            volume_id: None,
            fs_file_id: None,
            relative_path: None,
            status: StorageStatus::Unverified,
            verified_at: None,
            checked_at: None,
        }
    }

    /// Managed-mode location with a stable id.
    pub fn managed_with_id(id: Id, path: impl Into<String>) -> Self {
        Self {
            id,
            mode: StorageMode::Managed,
            path: path.into(),
            volume_id: None,
            fs_file_id: None,
            relative_path: None,
            status: StorageStatus::Unverified,
            verified_at: None,
            checked_at: None,
        }
    }

    /// Cache-mode location (derived content, disposable).
    pub fn cache(path: impl Into<String>) -> Self {
        Self {
            id: Id::new(),
            mode: StorageMode::Cache,
            path: path.into(),
            volume_id: None,
            fs_file_id: None,
            relative_path: None,
            status: StorageStatus::Unverified,
            verified_at: None,
            checked_at: None,
        }
    }

    /// Domain rule: a location is only meaningful with a non-empty path,
    /// and an fs_file_id without a volume_id is rejected: file ids are
    /// per-volume, so one alone is ambiguous (migration 0008 rule).
    pub fn validate(&self) -> mw_common::Result<()> {
        if self.path.trim().is_empty() {
            return Err(mw_common::Error::InvalidParam {
                message: format!("{} storage location needs a path", self.mode.as_str()),
            });
        }
        if self.fs_file_id.is_some() && self.volume_id.is_none() {
            return Err(mw_common::Error::InvalidParam {
                message: "fs_file_id requires volume_id (file ids are per-volume)".into(),
            });
        }
        Ok(())
    }
}

/// The observed fingerprint of a reference-mode file, recorded so the
/// scanner can tell "unchanged" from "changed" without re-hashing every
/// asset every time.
///
/// Never a claim about the file's *identity* (that is the content hash);
/// only a cheap pre-check to decide when a hash is worth computing.
#[derive(Debug, Clone, PartialEq)]
pub struct ReferenceObservation {
    /// Storage location this observation belongs to.
    pub location_id: Id,
    /// Observed size in bytes.
    pub size_bytes: u64,
    /// Observed modification time (mtime), UTC.
    pub modified_at: DateTime,
    /// Last time we actually reached the file and confirmed the above.
    pub observed_at: DateTime,
}

impl ReferenceObservation {
    /// True when a fresh stat matches the recorded fingerprint closely
    /// enough that a content hash is probably unnecessary.
    ///
    /// Size *and* mtime both matching is a strong (not absolute) signal:
    /// a tool could rewrite the same bytes at the same second. Callers
    /// treat it as "skip the expensive hash", never as "content proven
    /// identical".
    pub fn likely_unchanged(&self, size_bytes: u64, modified_at: DateTime) -> bool {
        self.size_bytes == size_bytes && self.modified_at == modified_at
    }

    /// Domain rule: an observation with a future timestamp is meaningless.
    pub fn validate(&self) -> mw_common::Result<()> {
        if self.observed_at.inner() < self.modified_at.inner() {
            return Err(mw_common::Error::InvalidParam {
                message: "observation predates the file's mtime".into(),
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_are_distinct_in_the_type() {
        let r = StorageLocation::reference("/tmp/a.jpg");
        let m = StorageLocation::managed("store/blobs/ab/cd.jpg");
        let c = StorageLocation::cache("cache/thumbs/ab/cd.png");
        assert_ne!(r.mode, m.mode);
        assert_ne!(r.mode, c.mode);
        assert_ne!(m.mode, c.mode);
    }

    #[test]
    fn mode_roundtrips_through_db_spelling() {
        for mode in [
            StorageMode::Reference,
            StorageMode::Managed,
            StorageMode::Cache,
        ] {
            assert_eq!(StorageMode::parse(mode.as_str()), Some(mode));
        }
        assert_eq!(StorageMode::parse("bogus"), None);
    }

    #[test]
    fn only_cache_is_disposable() {
        assert!(!StorageMode::Reference.is_disposable());
        assert!(!StorageMode::Managed.is_disposable());
        assert!(StorageMode::Cache.is_disposable());
    }

    #[test]
    fn only_managed_is_owned() {
        assert!(!StorageMode::Reference.is_owned());
        assert!(StorageMode::Managed.is_owned());
        assert!(!StorageMode::Cache.is_owned());
    }

    #[test]
    fn empty_path_is_rejected() {
        let loc = StorageLocation::reference("   ");
        assert!(loc.validate().is_err());
        StorageLocation::reference("/x").validate().unwrap();
    }

    #[test]
    fn identity_helpers_keep_the_supplied_id() {
        let id = Id::new();
        assert_eq!(StorageLocation::reference_with_id(id, "/a").id, id);
        assert_eq!(StorageLocation::managed_with_id(id, "/b").id, id);
    }

    #[test]
    fn matching_fingerprint_means_probably_unchanged() {
        let now = DateTime::now();
        let obs = ReferenceObservation {
            location_id: Id::new(),
            size_bytes: 10,
            modified_at: now,
            observed_at: now,
        };
        obs.validate().unwrap();
        assert!(obs.likely_unchanged(10, now));
        // Same bytes, different size or a later edit: must re-hash.
        assert!(!obs.likely_unchanged(11, now));
        assert!(!obs.likely_unchanged(10, DateTime::from_timestamp(now.timestamp() + 1)));
    }

    #[test]
    fn observation_cannot_predate_the_file() {
        let older = DateTime::from_timestamp(1000);
        let newer = DateTime::from_timestamp(2000);
        let obs = ReferenceObservation {
            location_id: Id::new(),
            size_bytes: 1,
            modified_at: newer,
            observed_at: older,
        };
        assert!(obs.validate().is_err());
    }
}
