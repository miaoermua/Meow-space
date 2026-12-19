//! mw-application: use-case layer.
//!
//! Each use case is a small struct holding the repository **trait** (not a
//! concrete database), so this layer is database-agnostic. Only domain types
//! and `mw_common::Error` cross its boundaries.

pub mod assets;
pub mod import;
pub mod integrity;
pub mod projects;
pub mod scanner;
pub mod taxonomy;
pub mod versions;

pub use assets::{AssetService, CreateAssetCommand, ListAssetsQuery};
pub use import::{FileImporter, ImportFileCommand, ImportMode, ImportOutcome, ImportService};
pub use integrity::{
    IntegrityPayload, IntegrityReport, LocationDetail, check_project_reference_locations,
};
pub use projects::{CreateProjectCommand, ProjectService};
pub use scanner::{ScanReport, walk_project_root};
pub use versions::VersionService;
