//! Blob: physical content unit. Content-addressed candidate; hashing is out
//! of scope for the first round (see docs/decisions/0004-file-storage-model.md).

use mw_common::Id;

/// A physical binary object stored in some [`StorageLocation`](crate::StorageLocation).
#[derive(Debug, Clone, PartialEq)]
pub struct Blob {
    pub id: Id,
    /// Byte size of the content.
    pub size_bytes: u64,
    /// MIME type of the content. May be `None` when a blob is registered
    /// before its type is resolved (import resolves the type on the asset).
    pub mime_type: Option<String>,
    /// Content hash (`sha256:<hex>`). `None` until the content has been hashed.
    pub content_hash: Option<String>,
}

/// Reference to a version of an asset's content (links asset version -> blob).
#[derive(Debug, Clone, PartialEq)]
pub struct BlobVersionRef {
    pub asset_id: Id,
    pub version: u32,
    pub blob_id: Id,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blob_carries_size_and_mime() {
        let blob = Blob {
            id: Id::new(),
            size_bytes: 1024,
            mime_type: Some("image/jpeg".into()),
            content_hash: None,
        };
        assert_eq!(blob.size_bytes, 1024);
        assert!(blob.content_hash.is_none());
    }
}
