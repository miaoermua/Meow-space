//! Filesystem access probing: the boundary between "gone" and "could not tell".
//!
//! # Why this module exists
//!
//! A media library that tracks files it does not own (Reference mode) answers
//! one question thousands of times: *does this location still exist?* Getting
//! that answer wrong is destructive — if a scanner turns "permission denied"
//! into "missing", the library deletes records for files sitting right there.
//!
//! So every probe here returns one of exactly three outcomes, and the
//! distinction is the whole contract:
//!
//! - [`Probed::Present`] — the file is there and we can see it.
//! - [`Probed::Absent`] — the kernel said *no*: the name is not in the
//!   directory. The **only** outcome that justifies declaring a file gone.
//! - [`Probed::Inaccessible`] — we could not find out (no permission, an
//!   untraversable directory, a dropped network mount, a file held by another
//!   process). Silence. Never a deletion signal.
//!
//! # What "absent" means per platform
//!
//! On POSIX, `ENOENT` from `stat` means the name is not in the parent
//! directory. The corollary matters: a missing *parent* also yields `ENOENT`,
//! while a parent that exists but lacks search permission yields `EACCES`.
//! First is absence, second is inaccessibility, and they stay apart here.
//!
//! On Windows the mapping is not 1:1. `ERROR_FILE_NOT_FOUND` /
//! `ERROR_PATH_NOT_FOUND` are absence; `ERROR_ACCESS_DENIED`,
//! `ERROR_SHARING_VIOLATION` and `ERROR_LOCK_VIOLATION` are inaccessibility —
//! a file open by another process is very much *not* gone. `std::io::ErrorKind`
//! already folds these into `NotFound` / `PermissionDenied` / `Other`, which is
//! the right shape, and [`classify`] recovers the busy/shared distinction from
//! the raw OS error code.
//!
//! # Symlinks
//!
//! [`inspect_path`] follows a symlink by default: a dangling link reports
//! `Absent`, which is correct because the bytes it names are unreachable. Use
//! [`ProbeOptions::no_follow`] to stat the link itself, which lets a scanner
//! tell "points at a real file" from "points nowhere".
//!
//! # TOCTOU
//!
//! [`Probed`] is a snapshot; nothing stops the file changing after the probe
//! returns. Consumers that must not race should use [`open_read`], which hands
//! back a handle and its metadata together so the size recorded is the size of
//! the file actually opened.

use std::fs::{File, Metadata};
use std::io;
use std::path::Path;

use mw_common::Error;

/// Chunk size used by [`stream_read`]. 64 KiB keeps syscalls rare and stays
/// cache-friendly for the common case.
const STREAM_CHUNK: usize = 64 * 1024;

/// What a probe concluded about a location.
///
/// Deliberately not `PartialEq`: the present case carries a `Metadata`, which
/// is not comparable. Match on the variants (`matches!`) instead.
#[derive(Debug, Clone)]
pub enum Probed {
    /// The entry exists and its metadata could be read.
    Present(ProbedPresent),
    /// The kernel reports the name is not in its directory. The only state
    /// that may be treated as "gone".
    Absent,
    /// The state could not be determined. Callers must not infer absence.
    Inaccessible(AccessProblem),
}

/// Details of a [`Probed::Present`].
#[derive(Debug, Clone)]
pub struct ProbedPresent {
    meta: Metadata,
}

impl ProbedPresent {
    /// Raw metadata of the probed entry.
    pub fn meta(&self) -> &Metadata {
        &self.meta
    }

    /// Size in bytes.
    pub fn len(&self) -> u64 {
        self.meta.len()
    }

    /// Whether the size is zero.
    pub fn is_empty(&self) -> bool {
        self.meta.len() == 0
    }

    /// Last modification time, if the platform reports it. `None` means "the
    /// filesystem did not tell us", never "no mtime".
    pub fn modified(&self) -> Option<std::time::SystemTime> {
        self.meta.modified().ok()
    }

    /// Creation time where available (APFS/NTFS/ext4 with statx; not every
    /// Linux filesystem exposes it). `None` is normal, not an error.
    pub fn created(&self) -> Option<std::time::SystemTime> {
        self.meta.created().ok()
    }

    /// Whether the entry is a directory.
    pub fn is_dir(&self) -> bool {
        self.meta.is_dir()
    }

    /// Whether the entry is a regular file.
    pub fn is_file(&self) -> bool {
        self.meta.is_file()
    }

    /// Whether the entry is a symbolic link. With
    /// [`ProbeOptions::no_follow`] this is the link itself; otherwise it
    /// describes the resolved target.
    pub fn is_symlink(&self) -> bool {
        self.meta.file_type().is_symlink()
    }
}

/// Why a probe could not conclude anything.
///
/// A named set so callers branch on the *kind* of failure instead of
/// string-matching messages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccessProblem {
    /// No permission on this path or one of its parents.
    PermissionDenied,
    /// A path component is not a directory where one is required, the path is
    /// too long, or another structural problem.
    NotADirectory,
    /// Exists but cannot be opened right now (Windows sharing/lock violations,
    /// POSIX EBUSY).
    BusyOrShared,
    /// Anything else that is not absence, including unclear I/O errors.
    Other(String),
}

impl std::fmt::Display for AccessProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::PermissionDenied => write!(f, "permission denied"),
            Self::NotADirectory => write!(f, "path is not a directory"),
            Self::BusyOrShared => write!(f, "file busy or shared"),
            Self::Other(msg) => write!(f, "{msg}"),
        }
    }
}

/// Options controlling how a probe reads the entry.
#[derive(Debug, Clone, Copy, Default)]
pub struct ProbeOptions {
    follow_symlinks: bool,
}

impl ProbeOptions {
    /// Explicit constructor: follow symlinks (report the target).
    pub fn new() -> Self {
        Self {
            follow_symlinks: true,
        }
    }

    /// Do not follow the final symlink; stat the link itself.
    pub fn no_follow(mut self) -> Self {
        self.follow_symlinks = false;
        self
    }
}

/// Probe a location, resolving the three outcomes.
///
/// Never fails: every I/O error becomes [`Probed::Inaccessible`]. Deliberate —
/// a scanner walking a large tree should not handle a fallible probe per entry.
pub fn inspect_path(path: &Path) -> Probed {
    inspect_with(path, &ProbeOptions::new())
}

/// Probe with explicit options (see [`ProbeOptions`]).
pub fn inspect_with(path: &Path, opts: &ProbeOptions) -> Probed {
    let meta = if opts.follow_symlinks {
        std::fs::metadata(path)
    } else {
        std::fs::symlink_metadata(path)
    };
    match meta {
        Ok(meta) => Probed::Present(ProbedPresent { meta }),
        Err(err) => match classify(&err) {
            None => Probed::Absent,
            Some(problem) => Probed::Inaccessible(problem),
        },
    }
}

/// Map an `io::Error` to an [`AccessProblem`], or `None` when it means absence.
fn classify(err: &io::Error) -> Option<AccessProblem> {
    match err.kind() {
        // ENOENT / ERROR_FILE_NOT_FOUND / ERROR_PATH_NOT_FOUND: a real "no".
        io::ErrorKind::NotFound => None,
        io::ErrorKind::PermissionDenied => Some(AccessProblem::PermissionDenied),
        // NotADirectory / InvalidInput: a path component where a directory was
        // needed. Structural, so never absence.
        io::ErrorKind::InvalidInput => Some(AccessProblem::NotADirectory),
        other => {
            let raw = err.raw_os_error().unwrap_or_default();
            // Windows: ERROR_SHARING_VIOLATION (32) / ERROR_LOCK_VIOLATION (33).
            // POSIX: EBUSY (16 on Linux/macOS). All mean "exists, cannot open".
            let busy = matches!(raw, 32 | 33) || raw == 16;
            if busy {
                Some(AccessProblem::BusyOrShared)
            } else {
                Some(AccessProblem::Other(format!("{other:?}: {err}")))
            }
        }
    }
}

/// Convert a probe result into the library's error vocabulary.
///
/// - absent → [`Error::NotFound`]
/// - permission → [`Error::PermissionDenied`]
/// - anything else → [`Error::FileNotAccessible`]
pub fn probe_to_error(path: &Path, probed: &Probed) -> Error {
    match probed {
        Probed::Present(_) => Error::InvalidParam {
            message: format!("{} is present", path.display()),
        },
        Probed::Absent => Error::not_found(format!("path {}", path.display())),
        Probed::Inaccessible(AccessProblem::PermissionDenied) => Error::PermissionDenied {
            reason: format!("cannot access {}", path.display()),
        },
        Probed::Inaccessible(problem) => Error::FileNotAccessible {
            path: path.display().to_string(),
            reason: problem.to_string(),
        },
    }
}

/// Open a file for reading and return its metadata in one step.
///
/// Collapses the open+stat race: the size returned belongs to the file this
/// handle refers to, not to a version that replaced it in between.
pub fn open_read(path: &Path) -> Result<(File, Metadata), Error> {
    match File::open(path) {
        Ok(file) => match file.metadata() {
            Ok(meta) => Ok((file, meta)),
            Err(err) => Err(Error::FileNotAccessible {
                path: path.display().to_string(),
                reason: err.to_string(),
            }),
        },
        // On Unix opening a directory succeeds and reading it errors later;
        // treat that as structural rather than absent.
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            Err(Error::not_found(format!("path {}", path.display())))
        }
        Err(err) => match classify(&err) {
            Some(AccessProblem::PermissionDenied) => Err(Error::PermissionDenied {
                reason: format!("cannot open {}", path.display()),
            }),
            _ => Err(Error::FileNotAccessible {
                path: path.display().to_string(),
                reason: err.to_string(),
            }),
        },
    }
}

/// Read a file in bounded chunks, streaming.
///
/// For large media this avoids materialising the whole file. The callback gets
/// each chunk and returning `false` stops early — used to abort a hash
/// computation when a task is cancelled.
///
/// A read failure mid-file is never reported as absence.
pub fn stream_read<F>(path: &Path, mut on_chunk: F) -> Result<u64, Error>
where
    F: FnMut(&[u8]) -> bool,
{
    let (mut file, _meta) = open_read(path)?;
    use std::io::Read;

    let mut buf = vec![0u8; STREAM_CHUNK];
    let mut total = 0u64;
    loop {
        match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if !on_chunk(&buf[..n]) {
                    return Ok(total);
                }
                total += n as u64;
            }
            Err(err) => {
                return Err(Error::FileNotAccessible {
                    path: path.display().to_string(),
                    reason: err.to_string(),
                });
            }
        }
    }
    Ok(total)
}

/// Whether `path` is a directory a scanner should walk.
///
/// `Ok(true/false)` for a definite answer, `Err(AccessProblem)` when unknown.
/// A scanner must treat `Err` as "skip" and never as "delete everything inside".
pub fn is_walkable_dir(path: &Path) -> Result<bool, AccessProblem> {
    match inspect_path(path) {
        Probed::Present(p) => Ok(p.is_dir()),
        Probed::Absent => Ok(false),
        Probed::Inaccessible(problem) => Err(problem),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    fn unique_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("mwfs-access-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn existing_file_is_present() {
        let dir = unique_dir("present");
        let f = dir.join("cat.png");
        std::fs::write(&f, b"hello").unwrap();

        match inspect_path(&f) {
            Probed::Present(p) => {
                assert_eq!(p.len(), 5);
                assert!(p.is_file());
                assert!(!p.is_dir());
            }
            other => panic!("expected Present, got {other:?}"),
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn missing_file_is_absent_not_inaccessible() {
        let dir = unique_dir("absent");
        let ghost = dir.join("definitely-not-here.png");

        assert!(
            matches!(inspect_path(&ghost), Probed::Absent),
            "ghost must be Absent"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    #[cfg(unix)]
    fn inaccessible_parent_is_not_absent() {
        let dir = unique_dir("locked");
        let inner = dir.join("vault");
        std::fs::create_dir_all(&inner).unwrap();
        let f = inner.join("cat.png");
        std::fs::write(&f, b"x").unwrap();
        // Remove search permission from the parent so the file exists but
        // cannot be probed. This is the case a scanner must never read as
        // "missing".
        std::fs::set_permissions(&inner, std::fs::Permissions::from_mode(0o000)).unwrap();

        let probed = inspect_path(&f);
        // Restore so cleanup can work even on exotic filesystems.
        std::fs::set_permissions(&inner, std::fs::Permissions::from_mode(0o755)).unwrap();

        assert!(
            matches!(probed, Probed::Inaccessible(_)),
            "locked parent must be Inaccessible, got {probed:?}"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn directory_is_present_and_walkable() {
        let dir = unique_dir("dir");
        assert!(matches!(inspect_path(&dir), Probed::Present(_)));
        assert!(is_walkable_dir(&dir).unwrap());
        // A file is not walkable, but it is still "present".
        let f = dir.join("a.txt");
        std::fs::write(&f, b"x").unwrap();
        assert!(!is_walkable_dir(&f).unwrap());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn absent_dir_is_not_walkable() {
        let dir = unique_dir("nodir");
        assert!(!is_walkable_dir(&dir.join("ghost")).unwrap());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[cfg(unix)]
    #[test]
    fn dangling_symlink_is_absent_when_followed() {
        let dir = unique_dir("dangling");
        let link = dir.join("link.png");
        std::os::unix::fs::symlink(dir.join("nope.png"), &link).unwrap();

        // Following the link: the bytes are unreachable.
        assert!(
            matches!(inspect_path(&link), Probed::Absent),
            "dangling link must be Absent when followed"
        );
        // Not following: the link itself exists.
        match inspect_with(&link, &ProbeOptions::new().no_follow()) {
            Probed::Present(p) => assert!(p.is_symlink()),
            other => panic!("expected Present(symlink), got {other:?}"),
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn stream_read_counts_bytes_and_stops_early() {
        let dir = unique_dir("stream");
        let f = dir.join("big.bin");
        let payload: Vec<u8> = (0..200_000).map(|i| (i % 251) as u8).collect();
        std::fs::write(&f, &payload).unwrap();

        let total = stream_read(&f, |_| true).unwrap();
        assert_eq!(total, payload.len() as u64);

        // Stop after the first chunk: early return is honoured.
        let partial = stream_read(&f, |_| false).unwrap();
        assert_eq!(partial, 0);

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn stream_read_missing_file_is_not_found() {
        let dir = unique_dir("stream-missing");
        let err = stream_read(&dir.join("ghost.bin"), |_| true).unwrap_err();
        assert!(matches!(err, Error::NotFound { .. }));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn probe_to_error_maps_each_state() {
        let dir = unique_dir("errs");
        let f = dir.join("a.bin");
        std::fs::write(&f, b"x").unwrap();

        assert!(matches!(
            probe_to_error(&f, &inspect_path(&dir.join("ghost"))),
            Error::NotFound { .. }
        ));
        assert!(matches!(
            probe_to_error(&dir.join("ghost"), &inspect_path(&dir.join("ghost"))),
            Error::NotFound { .. }
        ));
        assert!(matches!(
            probe_to_error(&f, &inspect_path(&f)),
            Error::InvalidParam { .. }
        ));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn open_read_returns_matching_metadata() {
        let dir = unique_dir("open");
        let f = dir.join("a.bin");
        std::fs::write(&f, b"12345").unwrap();
        let (_file, meta) = open_read(&f).unwrap();
        assert_eq!(meta.len(), 5);
        std::fs::remove_dir_all(&dir).ok();
    }
}
