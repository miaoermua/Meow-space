//! mw-domain: pure domain structures and business rules.
//!
//! No dependencies on HTTP, UI, or database drivers. Only `mw-common`
//! primitives (Id, DateTime, Error).

pub mod asset;
pub mod blob;
pub mod projects;
pub mod recovery;
pub mod storage;
pub mod taxonomy;
pub mod version;

pub use asset::{Asset, AssetMetadata, AssetMetadataPatch, NewAsset};
pub use blob::{Blob, BlobVersionRef};
pub use projects::{NewProject, NewProjectRoot, Project, ProjectRoot};
pub use recovery::{CandidateMatchKind, CandidateState, RecoveryCandidate};
pub use storage::{ReferenceObservation, StorageLocation, StorageMode, StorageStatus};
pub use taxonomy::{Category, Tag, normalize_name_key};
pub use version::{AssetVersion, FIRST_VERSION, next_version};
