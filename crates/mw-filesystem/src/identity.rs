//! Runtime filesystem identity: best-effort volume/file identity, and the
//! shared "was this file stable while we read it?" check.
//!
//! # What this identity is — and is not
//!
//! The identity collected here is a **runtime filesystem identity**: on POSIX
//! it is `(st_dev, st_ino)`, taken from whatever volume the path currently
//! resolves to. It answers "is this still the same file object on the same
//! volume I just saw?" *within one runtime session*. It makes **no promise
//! of persistence across reboots, remounts, or inode reuse** — a fresh boot,
//! a remount, or a filesystem that recycles inode numbers can legitimately
//! report different values for the same bytes at the same path.
//!
//! Consequences the callers must respect:
//!
//! - When the identity cannot be collected reliably, the fields stay `None`.
//!   **Never synthesize a pseudo-identity** from path, file name, hash, size
//!   or mtime — those are different kinds of facts and must not impersonate
//!   a filesystem id.
//! - An identity **mismatch** says only "identity evidence is insufficient".
//!   It must never be interpreted as the file's *content* changing, nor as
//!   the asset's identity changing — content identity is SHA-256
//!   ([`mw_common::hash`]), decided elsewhere.
//! - Only formally registered records (a `storage_locations` row written by
//!   the import flow) persist identity. The scanner collects the same fields
//!   for its report but never writes them anywhere.
//!
//! # Platform capability (first edition)
//!
//! - macOS: `(dev, ino)` via `MetadataExt` — the v1 supported case; both
//!   `volume_id` and `fs_file_id` are collected.
//! - Linux: keeps its existing capability — inode-based `fs_file_id` only,
//!   no volume backend. No cross-platform backend work has been done or
//!   validated for it; callers needing a complete identity (import
//!   persistence) only fill it where the full pair is available, and a
//!   half-collected identity is treated as insufficient evidence.
//! - Windows: no identity backend — fields stay `None`.
//!
//! # Shared stability check
//!
//! [`StabilitySnapshot`] implements the single stability rule used by both
//! the import flow (hash before committing a blob) and the integrity
//! checker. On POSIX (Unix) the check compares `(dev, ino)` plus size and
//! mtime — an inode change means the path was replaced by a different file
//! object. On non-POSIX there is no inode identity, so size + mtime carry
//! the check. Keeping one implementation avoids two divergent notions of
//! "stable".

use std::fs::Metadata;
use std::path::Path;

use mw_common::{Error, Result};

/// Best-effort runtime filesystem identity of a location.
///
/// See the [module docs](self) for what these fields do and do not promise.
/// `None` on both fields whenever the platform has no identity backend or
/// the metadata cannot be read — absence is a fact about the platform,
/// never a reason to fail or to substitute another signal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileIdentity {
    /// Stable identifier of the volume/device this location lives on.
    /// macOS only in the first edition (POSIX `st_dev`).
    pub volume_id: Option<String>,
    /// Filesystem-level file identity (inode class). Only meaningful
    /// together with `volume_id` — file ids are per-volume. POSIX only.
    pub fs_file_id: Option<String>,
}

impl FileIdentity {
    /// Collect the identity of `path`, best-effort.
    pub fn collect(path: &Path) -> Self {
        Self::from_metadata(std::fs::metadata(path).ok().as_ref())
    }

    /// Collect the identity from already-fetched metadata (no extra syscall).
    pub fn from_metadata(meta: Option<&Metadata>) -> Self {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let inode = meta.map(|m| format!("inode-{}", m.ino()));
            // Volume id: POSIX `st_dev`, but the volume backend is only a
            // committed capability on macOS (first edition). Other POSIX
            // platforms (e.g. Linux) keep their existing inode-only ability.
            #[cfg(target_os = "macos")]
            let volume = meta.map(|m| format!("dev-{}", m.dev()));
            #[cfg(not(target_os = "macos"))]
            let volume = None;
            Self {
                volume_id: volume,
                fs_file_id: inode,
            }
        }
        // Windows (and any other non-POSIX platform): no identity backend in
        // the first edition. NULL stays NULL — no pseudo-identity.
        #[cfg(not(unix))]
        {
            let _ = meta;
            Self {
                volume_id: None,
                fs_file_id: None,
            }
        }
    }
}

/// A point-in-time snapshot of a file's identity + size + mtime, used to
/// decide whether a read happened while the file was stable.
///
/// Capture one snapshot **before** and one **after** a streamed hash, then
/// [`confirm_unchanged`](Self::confirm_unchanged). The check is the single
/// stability rule shared by the import flow and the integrity checker.
#[derive(Debug, Clone)]
pub struct StabilitySnapshot {
    #[cfg(unix)]
    devino: (u64, u64),
    size: u64,
    mtime: Option<std::time::SystemTime>,
}

impl StabilitySnapshot {
    /// Stat `path` and capture the snapshot.
    pub fn capture(path: &Path) -> Result<Self> {
        let meta = std::fs::metadata(path).map_err(|e| Error::FileNotAccessible {
            path: path.display().to_string(),
            reason: format!("stat failed: {e}"),
        })?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            Ok(Self {
                devino: (meta.dev(), meta.ino()),
                size: meta.len(),
                mtime: meta.modified().ok(),
            })
        }
        #[cfg(not(unix))]
        Ok(Self {
            size: meta.len(),
            mtime: meta.modified().ok(),
        })
    }

    /// Size in bytes at capture time. Callers that commit a hashed blob use
    /// this, so the recorded size always belongs to the file the hash
    /// actually read — not to an earlier probe that a rewrite could have
    /// invalidated.
    pub fn size_bytes(&self) -> u64 {
        self.size
    }

    /// Last modification time at capture time, if the platform reports it.
    pub fn modified(&self) -> Option<std::time::SystemTime> {
        self.mtime
    }

    /// Compare this (pre-read) snapshot against a post-read one.
    ///
    /// `Ok(())` means the read observed a stable file. `Err(String)` names
    /// exactly what became uncertain — an evidence gap, not a claim that
    /// the file's *content identity* changed (that is decided by the hash
    /// alone, elsewhere).
    pub fn confirm_unchanged(&self, after: &Self) -> std::result::Result<(), String> {
        #[cfg(unix)]
        {
            if self.devino != after.devino {
                return Err("file identity (dev/ino) changed while being hashed".to_string());
            }
        }
        // Non-POSIX: no inode identity available — size+mtime carry the check.
        if self.size != after.size {
            return Err("file size changed while being hashed".to_string());
        }
        if self.mtime != after.mtime {
            return Err("file mtime changed while being hashed".to_string());
        }
        Ok(())
    }
}

/// Streamed SHA-256 of `path` with a stability check around the read, so a
/// file modified *during* hashing never yields a committed hash — an
/// unstable read is an error, not a verdict.
///
/// Shared by the integrity checker and (via [`StabilitySnapshot`]) by the
/// import flow, so both apply exactly one stability rule.
pub fn hash_file_stably(path: &Path) -> Result<String> {
    let before = StabilitySnapshot::capture(path)?;
    let hashed = mw_common::hash::hash_file(path)
        .map(|h| h.to_prefixed())
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::PermissionDenied => Error::PermissionDenied {
                reason: e.to_string(),
            },
            _ => Error::FileNotAccessible {
                path: path.display().to_string(),
                reason: e.to_string(),
            },
        })?;
    let after = StabilitySnapshot::capture(path)?;
    before
        .confirm_unchanged(&after)
        .map_err(|reason| Error::FileNotAccessible {
            path: path.display().to_string(),
            reason,
        })?;
    Ok(hashed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_file(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "mwfs-identity-{tag}-{}-{}",
            std::process::id(),
            mw_common::Id::new()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("a.bin");
        std::fs::write(&f, b"hello").unwrap();
        f
    }

    #[cfg(unix)]
    #[test]
    fn identity_is_collected_on_posix() {
        let f = unique_file("collect");
        let id = FileIdentity::collect(&f);
        assert!(id.fs_file_id.is_some(), "inode-based file id expected");
        #[cfg(target_os = "macos")]
        assert!(id.volume_id.is_some(), "dev-based volume id expected");

        // Same file: identity is stable across repeated collection.
        assert_eq!(id, FileIdentity::collect(&f));
        std::fs::remove_dir_all(f.parent().unwrap()).ok();
    }

    #[cfg(unix)]
    #[test]
    fn replaced_file_gets_a_different_identity() {
        let f = unique_file("replace");
        let before = FileIdentity::collect(&f);
        // Replace (not overwrite): a new inode at the same path.
        std::fs::remove_file(&f).unwrap();
        std::fs::write(&f, b"hello").unwrap();
        let after = FileIdentity::collect(&f);
        assert_ne!(before.fs_file_id, after.fs_file_id);
        std::fs::remove_dir_all(f.parent().unwrap()).ok();
    }

    #[test]
    fn missing_file_yields_no_identity_never_a_pseudo_one() {
        let ghost =
            std::env::temp_dir().join(format!("mwfs-identity-ghost-{}", mw_common::Id::new()));
        let id = FileIdentity::collect(&ghost);
        assert_eq!(
            id,
            FileIdentity {
                volume_id: None,
                fs_file_id: None
            },
            "identity must stay NULL when it cannot be collected"
        );
    }

    #[test]
    fn stable_hash_is_returned_and_prefixed() {
        let f = unique_file("stable");
        let hashed = hash_file_stably(&f).unwrap();
        assert!(hashed.starts_with("sha256:"));
        assert_eq!(hashed, mw_common::hash::sha256_file_prefixed(&f).unwrap());
        std::fs::remove_dir_all(f.parent().unwrap()).ok();
    }

    #[test]
    fn missing_file_hash_stably_is_an_error() {
        let ghost = std::path::Path::new("/definitely-not-here/mwfs.bin");
        let err = hash_file_stably(ghost).unwrap_err();
        assert!(matches!(
            err,
            Error::FileNotAccessible { .. } | Error::NotFound { .. }
        ));
    }

    #[cfg(unix)]
    #[test]
    fn stability_check_reports_size_mtime_and_inode_changes() {
        let f = unique_file("snapshot");
        let before = StabilitySnapshot::capture(&f).unwrap();

        // Rewrite with a different size: unstable (size branch).
        std::fs::write(&f, b"hello! longer").unwrap();
        let after = StabilitySnapshot::capture(&f).unwrap();
        assert!(before.confirm_unchanged(&after).is_err());

        // Replace the file (new inode, same content): unstable (identity
        // branch) — identity evidence is insufficient, nothing more.
        let before = StabilitySnapshot::capture(&f).unwrap();
        std::fs::remove_file(&f).unwrap();
        std::fs::write(&f, b"hello! longer").unwrap();
        let after = StabilitySnapshot::capture(&f).unwrap();
        let err = before.confirm_unchanged(&after).unwrap_err();
        assert!(err.contains("identity"));
        std::fs::remove_dir_all(f.parent().unwrap()).ok();
    }

    #[cfg(not(unix))]
    #[test]
    fn non_unix_stability_falls_back_to_size_and_mtime() {
        // Windows branch: no inode identity; size + mtime carry the check.
        // The rule is exercised by the same confirm_unchanged call sites;
        // platform-specific behaviour is documented in the module docs.
        let f = unique_file("nonunix");
        let before = StabilitySnapshot::capture(&f).unwrap();
        std::fs::write(&f, b"changed").unwrap();
        let after = StabilitySnapshot::capture(&f).unwrap();
        assert!(before.confirm_unchanged(&after).is_err());
        std::fs::remove_dir_all(f.parent().unwrap()).ok();
    }
}
