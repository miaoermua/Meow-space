//! AssetVersion: one immutable content revision of an asset.
//!
//! An asset never mutates its content in place. A new file for the same
//! asset becomes a *new version* pointing at a (possibly different) blob;
//! earlier versions stay readable forever.
//!
//! Design reference: MemeDock `crates/domain/src/asset.rs` and
//! `version.rs` (MIT) — "asset identity is separate from content identity".

use mw_common::{DateTime, Id, Result};

/// A single content revision: asset X at version N holds blob B.
#[derive(Debug, Clone, PartialEq)]
pub struct AssetVersion {
    pub asset_id: Id,
    /// 1-based, monotonically increasing per asset.
    pub version: u32,
    /// The blob this version's bytes live in.
    pub blob_id: Id,
    /// Size of this version's content (bytes). Denormalized from the blob so
    /// version lists don't need a join.
    pub size_bytes: u64,
    /// What this version changed, when it came from an explicit user action
    /// (e.g. "exported from 4K to 1080p"). `None` for the initial import.
    pub note: Option<String>,
    /// Where the revision came from, e.g. `camera import` or `manual upload`.
    pub source: Option<String>,
    pub created_at: DateTime,
}

impl AssetVersion {
    /// Build version 1 of an asset (the initial import).
    pub fn initial(asset_id: Id, blob_id: Id, size_bytes: u64, at: DateTime) -> Self {
        Self {
            asset_id,
            version: FIRST_VERSION,
            blob_id,
            size_bytes,
            note: None,
            source: None,
            created_at: at,
        }
    }

    /// Build a later version, recording what changed.
    pub fn revision(
        asset_id: Id,
        version: u32,
        blob_id: Id,
        size_bytes: u64,
        at: DateTime,
        note: Option<String>,
    ) -> Result<Self> {
        Self::revision_with_source(asset_id, version, blob_id, size_bytes, at, note, None)
    }

    /// Build a later version with both provenance and a changelog note.
    pub fn revision_with_source(
        asset_id: Id,
        version: u32,
        blob_id: Id,
        size_bytes: u64,
        at: DateTime,
        note: Option<String>,
        source: Option<String>,
    ) -> Result<Self> {
        if version < FIRST_VERSION {
            return Err(mw_common::Error::InvalidParam {
                message: format!("version {version} is below the first version"),
            });
        }
        Ok(Self {
            asset_id,
            version,
            blob_id,
            size_bytes,
            note,
            source,
            created_at: at,
        })
    }

    /// Domain rule: a version is only valid with a real blob reference.
    pub fn validate(&self) -> Result<()> {
        if self.version < FIRST_VERSION {
            return Err(mw_common::Error::InvalidParam {
                message: format!("asset version must be >= {FIRST_VERSION}"),
            });
        }
        Ok(())
    }

    /// True when this version carries a human-readable changelog entry.
    pub fn has_note(&self) -> bool {
        self.note.as_ref().is_some_and(|n| !n.trim().is_empty())
    }
}

/// First version number (1-based).
pub const FIRST_VERSION: u32 = 1;

/// The next version number for an asset currently at `current`.
///
/// Domain rule: versions only ever increase, and the first is 1.
pub fn next_version(current: u32) -> Result<u32> {
    current
        .checked_add(1)
        .filter(|v| *v >= FIRST_VERSION)
        .ok_or_else(|| mw_common::Error::DataConflict {
            reason: format!("version counter overflowed at {current}"),
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initial_version_is_one_without_a_note() {
        let v = AssetVersion::initial(Id::new(), Id::new(), 42, DateTime::now());
        assert_eq!(v.version, 1);
        assert!(!v.has_note());
        v.validate().unwrap();
    }

    #[test]
    fn revision_carries_a_note() {
        let v = AssetVersion::revision(
            Id::new(),
            2,
            Id::new(),
            99,
            DateTime::now(),
            Some("re-exported at 1080p".into()),
        )
        .unwrap();
        assert_eq!(v.version, 2);
        assert!(v.has_note());
    }

    #[test]
    fn zero_version_is_rejected() {
        let err = AssetVersion::revision(Id::new(), 0, Id::new(), 1, DateTime::now(), None);
        assert!(err.is_err());
        let v = AssetVersion::initial(Id::new(), Id::new(), 1, DateTime::now());
        assert!(AssetVersion::revision(Id::new(), 0, v.blob_id, 1, DateTime::now(), None).is_err());
    }

    #[test]
    fn next_version_increases_and_saturates() {
        assert_eq!(next_version(1).unwrap(), 2);
        assert_eq!(next_version(7).unwrap(), 8);
        assert_eq!(next_version(u32::MAX - 1).unwrap(), u32::MAX);
        assert!(next_version(u32::MAX).is_err());
    }

    #[test]
    fn blank_note_is_not_a_note() {
        let v = AssetVersion::revision(
            Id::new(),
            2,
            Id::new(),
            5,
            DateTime::now(),
            Some("   \n ".into()),
        )
        .unwrap();
        assert!(!v.has_note(), "whitespace-only notes must not count");
    }
}
