//! mw-storage: physical blob storage.
//!
//! The [`Storage`] trait abstracts read/write; [`LocalFsStorage`] is the
//! round-1 implementation. Reference vs managed mode is a domain-level
//! distinction (`mw_domain::StorageMode`); storage never modifies
//! reference-mode files.

pub mod local_fs;
pub mod recovery;
pub mod staging;

use std::path::PathBuf;

use mw_common::Result;

/// Read/write operations on blob content.
pub trait Storage: Send + Sync {
    /// Read all bytes of a blob.
    fn read_blob(&self, blob_id: &str) -> Result<Vec<u8>>;

    /// Write blob content. For managed mode the backend copies content into
    /// its store; returns the location path where content was written.
    fn write_blob(&self, blob_id: &str, bytes: &[u8]) -> Result<PathBuf>;

    /// Whether the backend is usable (writable and reachable).
    fn is_available(&self) -> bool;
}

pub use local_fs::LocalFsStorage;
pub use recovery::{BlobDisposition, RecoveryScan, scan_storage};
pub use staging::{PendingStaging, StagedFile, discard_abandoned_staging};

#[cfg(test)]
mod tests {
    #[test]
    fn storage_mode_types_exist() {
        // Compile-time guard: reference and managed are distinct variants.
        let r = mw_domain::StorageLocation::reference("/x");
        let m = mw_domain::StorageLocation::managed("/y");
        assert_ne!(r.mode, m.mode);
    }
}
