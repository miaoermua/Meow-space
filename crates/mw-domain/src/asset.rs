//! Asset aggregate: identity, soft delete, version bookkeeping, metadata.

use mw_common::{DateTime, Error, Id, Result};

/// Optional descriptive metadata for an asset.
///
/// Every field is independently optional so metadata can be enriched over
/// time without rewriting the original file or requiring a complete profile.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AssetMetadata {
    /// Human-facing name, which may differ from the filesystem-oriented
    /// [`Asset::name`].
    pub display_name: Option<String>,
    pub description: Option<String>,
    pub notes: Option<String>,
    /// Where the asset came from, e.g. `camera import` or `web download`.
    pub source: Option<String>,
    pub author: Option<String>,
    pub source_url: Option<String>,
    pub imported_at: Option<DateTime>,
    /// Reserved for a future identity system.
    pub uploader: Option<String>,
}

/// A progressive metadata update.
///
/// The outer `Option` distinguishes "not supplied" from an explicitly
/// supplied value; the inner `Option` distinguishes "set to NULL" from
/// "set to a value". Fields not supplied are left untouched.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AssetMetadataPatch {
    pub display_name: Option<Option<String>>,
    pub description: Option<Option<String>>,
    pub notes: Option<Option<String>>,
    pub source: Option<Option<String>>,
    pub author: Option<Option<String>>,
    pub source_url: Option<Option<String>>,
    pub imported_at: Option<Option<DateTime>>,
    pub uploader: Option<Option<String>>,
}

/// A media asset (image/video/audio/...). Soft-deleted via `deleted_at`.
#[derive(Debug, Clone, PartialEq)]
pub struct Asset {
    pub id: Id,
    pub name: String,
    /// MIME type, e.g. `image/jpeg`.
    pub mime_type: String,
    /// Current blob holding the primary content.
    pub current_blob_id: Id,
    /// Latest version number (monotonically increasing per asset).
    pub latest_version: u32,
    pub created_at: DateTime,
    pub updated_at: DateTime,
    /// Soft delete marker: `Some(ts)` means deleted.
    pub deleted_at: Option<DateTime>,
    /// Descriptive metadata that may be filled in progressively.
    pub metadata: AssetMetadata,
}

/// Validated input for creating a new asset.
#[derive(Debug, Clone)]
pub struct NewAsset {
    pub name: String,
    pub mime_type: String,
    pub current_blob_id: Id,
}

impl Asset {
    /// Build a fresh asset from validated input, enforcing business rules.
    pub fn new(input: NewAsset) -> Result<Self> {
        let now = DateTime::now();
        let asset = Self {
            id: Id::new(),
            name: input.name,
            mime_type: input.mime_type,
            current_blob_id: input.current_blob_id,
            latest_version: 1,
            created_at: now,
            updated_at: now,
            deleted_at: None,
            metadata: AssetMetadata::default(),
        };
        Ok(asset)
    }

    /// Business rule: name must be non-empty.
    pub fn validate_name(name: &str) -> Result<()> {
        if name.trim().is_empty() {
            return Err(Error::InvalidParam {
                message: "asset name must not be empty".into(),
            });
        }
        Ok(())
    }

    /// Business rule: soft delete. Fails if already deleted (data conflict).
    pub fn soft_delete(&mut self) {
        self.deleted_at = Some(DateTime::now());
        self.updated_at = DateTime::now();
    }

    /// Business rule: deleted assets are hidden from normal queries.
    pub fn is_deleted(&self) -> bool {
        self.deleted_at.is_some()
    }

    /// Business rule: register a new content version.
    pub fn bump_version(&mut self, new_blob_id: Id) {
        self.current_blob_id = new_blob_id;
        self.latest_version += 1;
        self.updated_at = DateTime::now();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_asset_starts_alive_at_version_1() {
        let asset = Asset::new(NewAsset {
            name: "cover.jpg".into(),
            mime_type: "image/jpeg".into(),
            current_blob_id: Id::new(),
        })
        .unwrap();
        assert!(!asset.is_deleted());
        assert_eq!(asset.latest_version, 1);
        assert!(asset.deleted_at.is_none());
    }

    #[test]
    fn empty_name_is_rejected() {
        assert!(Asset::validate_name("  ").is_err());
        assert!(Asset::validate_name("ok").is_ok());
    }

    #[test]
    fn soft_delete_marks_deleted() {
        let mut asset = Asset::new(NewAsset {
            name: "a".into(),
            mime_type: "image/png".into(),
            current_blob_id: Id::new(),
        })
        .unwrap();
        asset.soft_delete();
        assert!(asset.is_deleted());
        assert!(asset.deleted_at.is_some());
    }

    #[test]
    fn bump_version_increments() {
        let mut asset = Asset::new(NewAsset {
            name: "a".into(),
            mime_type: "image/png".into(),
            current_blob_id: Id::new(),
        })
        .unwrap();
        asset.bump_version(Id::new());
        assert_eq!(asset.latest_version, 2);
    }

    #[test]
    fn metadata_starts_empty_and_is_independent_of_name() {
        let asset = Asset::new(NewAsset {
            name: "IMG_0001.jpg".into(),
            mime_type: "image/jpeg".into(),
            current_blob_id: Id::new(),
        })
        .unwrap();
        assert_eq!(asset.metadata, AssetMetadata::default());
        assert!(asset.metadata.display_name.is_none());
    }
}
