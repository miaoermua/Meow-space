//! mw-common: shared primitives for the whole workspace.
//!
//! - [`Id`]: newtype wrapper over a UUIDv7 (time-ordered) identifier.
//! - [`DateTime`]: timezone-aware timestamp wrapper (UTC).
//! - [`Error`]: unified error enum used across all layers.
//! - [`logging`]: tracing + tracing-subscriber initialization.

pub mod hash;
pub mod logging;
pub mod mime;

use chrono::{DateTime as ChronoDateTime, Utc};
use uuid::Uuid;

/// Newtype over UUIDv7 (time-ordered, good for database primary keys).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(transparent))]
pub struct Id(Uuid);

impl Id {
    /// Generate a new time-ordered id.
    pub fn new() -> Self {
        Self(Uuid::now_v7())
    }

    /// Wrap an existing UUID.
    pub fn from_uuid(uuid: Uuid) -> Self {
        Self(uuid)
    }

    /// The inner UUID.
    pub fn as_uuid(&self) -> Uuid {
        self.0
    }

    /// Parse from a string (any UUID format).
    pub fn parse(s: &str) -> Result<Self> {
        Uuid::parse_str(s)
            .map(Self)
            .map_err(|e| crate::Error::InvalidParam {
                message: format!("invalid id '{s}': {e}"),
            })
    }
}

impl Default for Id {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Display for Id {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl From<Uuid> for Id {
    fn from(uuid: Uuid) -> Self {
        Self(uuid)
    }
}

/// UTC timestamp wrapper.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DateTime(ChronoDateTime<Utc>);

impl DateTime {
    /// Current time.
    pub fn now() -> Self {
        Self(Utc::now())
    }

    /// Wrap an existing DateTime<Utc>.
    pub fn from_utc(dt: ChronoDateTime<Utc>) -> Self {
        Self(dt)
    }

    /// The inner chrono value.
    pub fn inner(&self) -> ChronoDateTime<Utc> {
        self.0
    }

    /// RFC 3339 representation.
    pub fn to_rfc3339(&self) -> String {
        self.0.to_rfc3339()
    }

    /// Seconds since epoch (useful for storage in INTEGER columns).
    pub fn timestamp(&self) -> i64 {
        self.0.timestamp()
    }

    /// Build from seconds since epoch.
    pub fn from_timestamp(secs: i64) -> Self {
        Self(ChronoDateTime::from_timestamp(secs, 0).expect("timestamp out of range"))
    }

    /// Build from a `std::time::SystemTime` (filesystem mtimes). Failure to
    /// represent (a clock before 1970) becomes `None`, not an error.
    pub fn from_system_time(t: std::time::SystemTime) -> Option<Self> {
        let dur = t.duration_since(std::time::UNIX_EPOCH).ok()?;
        Some(Self(ChronoDateTime::from_timestamp(
            dur.as_secs() as i64,
            dur.subsec_nanos(),
        )?))
    }
}

impl std::fmt::Display for DateTime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.to_rfc3339())
    }
}

/// Unified error enum for all layers. Business layers must return this type
/// instead of ad-hoc string errors.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("invalid parameter: {message}")]
    InvalidParam { message: String },

    #[error("asset not found: {asset_id}")]
    AssetNotFound { asset_id: String },

    /// A target that is expected to exist (an asset, a blob, a source file)
    /// was not found. Distinct from [`Error::FileNotAccessible`]: this is a
    /// definite "no", not an I/O problem.
    #[error("not found: {what}")]
    NotFound { what: String },

    /// The path could not be read, for a reason that is *not* a plain
    /// absence: a parent directory disappeared mid-walk, a network mount
    /// dropped, an I/O error occurred. Callers must not treat this as
    /// "the file is gone" — it means "we could not find out".
    #[error("file not accessible: {path}: {reason}")]
    FileNotAccessible { path: String, reason: String },

    #[error("permission denied: {reason}")]
    PermissionDenied { reason: String },

    #[error("data conflict: {reason}")]
    DataConflict { reason: String },

    #[error("database error: {source}")]
    Database {
        #[from]
        source: rusqlite_shim::DbError,
    },

    #[error("task cancelled: {reason}")]
    TaskCancelled { reason: String },
}

impl Error {
    /// Convenience constructor for [`Error::NotFound`].
    pub fn not_found(what: impl Into<String>) -> Self {
        Self::NotFound { what: what.into() }
    }

    /// True when the error means "we could not determine the state", as
    /// opposed to "the state is known and bad". Used by scanners to avoid
    /// turning transient I/O failures into permanent "missing" verdicts.
    pub fn is_indeterminate(&self) -> bool {
        matches!(self, Self::FileNotAccessible { .. })
    }
}

/// Result alias used across the workspace.
pub type Result<T> = std::result::Result<T, Error>;

/// Minimal shim so that `#[from] rusqlite_shim::DbError` works without
/// coupling mw-common directly to rusqlite. mw-database converts its own
/// errors into this type.
pub mod rusqlite_shim {
    /// Opaque database error carrier (message string). mw-database wraps
    /// rusqlite errors into this so that mw-common stays driver-agnostic.
    #[derive(Debug, Clone)]
    pub struct DbError(pub String);

    impl std::fmt::Display for DbError {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "{}", self.0)
        }
    }

    impl std::error::Error for DbError {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn id_is_unique_and_parses() {
        let id = Id::new();
        let id2 = Id::new();
        assert_ne!(id, id2);
        let parsed = Id::parse(&id.to_string()).unwrap();
        assert_eq!(parsed, id);
        assert!(Id::parse("not-a-uuid").is_err());
    }

    #[test]
    fn error_display_is_human_readable() {
        let err = Error::AssetNotFound {
            asset_id: "abc".into(),
        };
        assert_eq!(err.to_string(), "asset not found: abc");
    }
}
