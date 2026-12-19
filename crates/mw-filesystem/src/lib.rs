//! mw-filesystem: cross-platform filesystem primitives.
//!
//! Two concerns, both needed before anything touches disk:
//!
//! - [`path`] — lexical normalization and path identity (no syscalls; safe for
//!   paths that do not exist or cannot be read).
//! - [`access`] — probing whether a location exists, and telling "gone" apart
//!   from "could not tell". The scanner depends on that distinction being
//!   correct, because guessing it wrong deletes records for files still on disk.
//!
//! Kept separate from `mw-storage` so path semantics are testable in isolation
//! and reusable by scanners, the UI and the database layer.

pub mod access;
pub mod identity;
pub mod path;

pub use access::{
    AccessProblem, ProbeOptions, Probed, ProbedPresent, inspect_path, inspect_with,
    is_walkable_dir, open_read, probe_to_error, stream_read,
};
pub use identity::{FileIdentity, StabilitySnapshot, hash_file_stably};
pub use path::{normalize_path, path_identity};
