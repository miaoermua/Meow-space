//! Blob persistence port, plus the reference-observation port used by the
//! scanner.
//!
//! Blobs reference a storage location, and the FK from
//! `assets.current_blob_id` → `blobs(id)` requires blob rows to exist
//! before asset rows are inserted.

use mw_common::{Id, Result};
use mw_domain::{Blob, ReferenceObservation, StorageLocation, StorageStatus};

/// Persistence port for blobs and their storage locations.
pub trait BlobRepository: Send + Sync {
    /// Insert (or reuse) a storage location row. Returns its id.
    ///
    /// Reuse is keyed on `(mode, path)`, so registering the same external
    /// file twice returns the same location id instead of duplicating rows.
    fn upsert_storage_location(&self, location: &StorageLocation) -> Result<Id>;

    /// Insert a blob row pointing at the given storage location.
    fn insert_blob(&self, blob: &Blob, location_id: Id) -> Result<()>;

    /// Fetch a registered blob (size + mime + hash).
    fn get_blob(&self, id: Id) -> Result<Blob>;

    /// Look up an existing blob by content hash (content-addressed dedup).
    ///
    /// `Ok(None)` when no blob with this hash is registered. This is the
    /// only legitimate way to decide "same content": name, size and mtime
    /// are never sufficient.
    fn find_blob_by_hash(&self, content_hash: &str) -> Result<Option<Blob>>;

    /// Fetch the storage location a blob points at.
    ///
    /// The returned `StorageLocation.id` is the real row id, so callers can
    /// round-trip it into observation queries.
    fn get_blob_location(&self, blob_id: Id) -> Result<StorageLocation>;
}

/// Persistence port for the location-level status columns (migration 0008).
///
/// Status lives on the *location*, never on the asset: one asset may have
/// several locations with different states. `missing` and `offline` are
/// distinct values — "volume not mounted" is not "file lost".
pub trait StorageStatusRepository: Send + Sync {
    /// Set a location's status inside a single transaction and return the
    /// location as the database read it back after the write (never the
    /// in-memory struct). Plain status write: touches neither timestamp.
    /// `NotFound` if the location does not exist.
    fn update_status(&self, location_id: Id, status: StorageStatus) -> Result<StorageLocation>;

    /// Mark a location verified: `status = 'verified'`, `verified_at` and
    /// `checked_at` set to now, all in one transaction; returns the database
    /// read-back. `NotFound` if the location does not exist.
    fn mark_verified(&self, location_id: Id) -> Result<StorageLocation>;

    /// Record that a location was checked without claiming success:
    /// `checked_at` set to now, `status` set as given; returns the database
    /// read-back. `NotFound` if the location does not exist.
    fn mark_checked(&self, location_id: Id, status: StorageStatus) -> Result<StorageLocation>;
}

/// The fingerprint the scanner last observed for a reference-mode file.
///
/// Kept apart from the asset/blob ports because it belongs to the scanning
/// use case, which is the only thing that writes it, and because it must be
/// storable even for files whose blob row does not exist yet.
pub trait ReferenceObservationRepository: Send + Sync {
    /// Record (or replace) the fingerprint for a location.
    fn upsert_observation(&self, observation: &ReferenceObservation) -> Result<()>;

    /// Fetch the recorded fingerprint, or `None` when never observed.
    fn get_observation(&self, location_id: Id) -> Result<Option<ReferenceObservation>>;

    /// Every location that has an observation, for a full re-scan pass.
    ///
    /// Locations whose row disappears return nothing: an observation for a
    /// deleted location is meaningless, not an error.
    fn list_observations(&self) -> Result<Vec<ReferenceObservation>>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sqlite::{SqliteBlobRepository, SqliteDatabase};
    use std::sync::Arc;

    /// Compile-time guard: the observation port takes the domain type.
    #[test]
    fn observation_port_signature_compiles() {
        fn takes<T: ReferenceObservationRepository>(_: &T) {}
        // Concrete call keeps the generic bound resolvable at compile time.
        let db = Arc::new(SqliteDatabase::open_in_memory().unwrap());
        let repo = SqliteBlobRepository::new(db);
        takes(&repo);
        let _: Option<&dyn ReferenceObservationRepository> = None;
    }
}
