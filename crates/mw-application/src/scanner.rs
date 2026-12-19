//! Scanner use case (phase 1): enqueue a project-root directory scan and
//! walk it in the background.
//!
//! Responsibilities split cleanly:
//! - [`enqueue_project_scan`] — the **business entry**: resolve the project
//!   and its linked root (explicit error when there is none), then submit a
//!   `"project_scan"` record to the existing task store. No new queue: a scan
//!   is one task in the general task system, like import or thumbnail.
//! - [`walk_project_root`] — the **background worker**: a read-only recursive
//!   walk collecting file metadata. It never creates Assets/Blobs/AssetVersions,
//!   never copies or modifies original files, never hashes contents, and
//!   never marks storage locations verified — those are later phases.
//!
//! Walk rules (phase 1 scope):
//! - Symlinks are **not followed** (not walked, not stat'ed through), so a
//!   scan can never step outside the project root. A symlink counts as a
//!   discovered file (the link itself is on disk); nothing is read through it.
//! - Hidden files (dot-prefixed names) are **kept**, like every other file.
//! - No extension filter: every regular file is a candidate.
//! - System litter exclusion — explicit and documented, each exclusion counted
//!   in `skipped_entries` rather than silently dropped:
//!   - every platform: `desktop.ini` (file), `$RECYCLE.BIN` (directory)
//!   - macOS: `.DS_Store` (file), `.Trashes` / `.Spotlight-V100` / `.fseventsd` /
//!     `.TemporaryItems` (directories)
//!   - Windows: `Thumbs.db` (file), `$RECYCLE.BIN` (directory)
//! - Inaccessible entries (permissions, vanished parents) are counted, never
//!   guessed at — one unreadable file never fails the whole scan.

use std::fs;
use std::path::{Path, PathBuf};

use mw_common::{DateTime, Error, Id, Result};

/// The task kind the scanner submits. Apps register a handler for this kind in
/// the existing handler registry; the constant keeps both sides in sync.
pub const PROJECT_SCAN_KIND: &str = "project_scan";

/// JSON payload of a scan task. The handler resolves `project_id` through the
/// same project use case the business entry used.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ScanPayload {
    pub project_id: Id,
}

/// One discovered file, as collected by the walk.
///
/// Identity fields (`volume_id` / `fs_file_id`) are best-effort and may be
/// `None`: a missing filesystem identity is a fact about the platform, not a
/// reason to skip the file.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ScannedFile {
    /// Absolute path of the file.
    pub absolute_path: String,
    /// Path relative to the scan's project root, forward slashes, no leading
    /// separator (matches the `storage_locations.relative_path` convention).
    pub relative_path: String,
    pub file_name: String,
    pub file_size: u64,
    /// RFC 3339 mtime; `None` when the platform did not report it.
    pub modified_at: Option<String>,
    pub volume_id: Option<String>,
    pub fs_file_id: Option<String>,
}

/// Aggregated result of one scan task.
///
/// Task status and business result stay separate: a scan can *succeed* while
/// individual entries were inaccessible — the counters record that honestly.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct ScanReport {
    pub project_id: Id,
    pub project_root: String,
    pub visited_directories: u64,
    pub discovered_files: u64,
    pub inaccessible_entries: u64,
    pub skipped_entries: u64,
    pub failed_entries: u64,
    pub started_at: String,
    pub finished_at: String,
    /// The discovered files. The app handler bounds what it persists (a task
    /// result carries a sample); the walk itself keeps everything it found.
    pub files: Vec<ScannedFile>,
}

impl ScanReport {
    /// True when anything could not be read (the UI renders this honestly).
    pub fn has_errors(&self) -> bool {
        self.inaccessible_entries > 0 || self.failed_entries > 0
    }
}

/// Build the task payload for a scan. Kept separate from [`enqueue_project_scan`]
/// so the queueing side lives in the composition root (Core), which owns the
/// task store, while this stays a pure use-case module.
pub fn build_scan_payload(project_id: Id) -> Result<String> {
    serde_json::to_string(&ScanPayload { project_id }).map_err(|e| Error::InvalidParam {
        message: format!("cannot encode scan payload: {e}"),
    })
}

/// Parse a task payload back into its project id.
pub fn parse_scan_payload(json: &str) -> Result<Id> {
    let payload: ScanPayload = serde_json::from_str(json).map_err(|e| Error::InvalidParam {
        message: format!("bad scan payload: {e}"),
    })?;
    Ok(payload.project_id)
}

/// Recursive read-only walk of `root`. Pure filesystem work: no database, no
/// task store, no asset creation. Called by the task handler on a background
/// thread.
///
/// `on_progress` fires with the number of entries processed so far (a count
/// that is exact — the walk never fabricates a total or a percentage).
/// `cancelled()` is checked between entries.
pub fn walk_project_root<F, C>(root: &Path, mut on_progress: F, cancelled: C) -> Result<ScanReport>
where
    F: FnMut(u64),
    C: Fn() -> bool,
{
    // Anchor on the normalized absolute path: relative_path is computed
    // against it, and the walk never escapes it (symlinks are not followed).
    let root = mw_filesystem::normalize_path(root).map_err(|e| Error::FileNotAccessible {
        path: root.display().to_string(),
        reason: format!("cannot resolve project root path: {e}"),
    })?;

    // The root must exist and be a directory — a definite answer from
    // mw-filesystem's probe, which separates absent from inaccessible.
    match mw_filesystem::inspect_path(&root) {
        mw_filesystem::Probed::Present(p) if p.is_dir() => {}
        mw_filesystem::Probed::Absent => {
            return Err(Error::not_found(format!(
                "project root directory {}",
                root.display()
            )));
        }
        mw_filesystem::Probed::Present(_) => {
            return Err(Error::InvalidParam {
                message: format!("project root path is not a directory: {}", root.display()),
            });
        }
        mw_filesystem::Probed::Inaccessible(problem) => {
            return Err(match problem {
                mw_filesystem::AccessProblem::PermissionDenied => Error::PermissionDenied {
                    reason: format!("project root {}", root.display()),
                },
                other => Error::FileNotAccessible {
                    path: root.display().to_string(),
                    reason: other.to_string(),
                },
            });
        }
    }

    let mut report = ScanReport {
        project_root: root.to_string_lossy().to_string(),
        // The root itself is visited once the walk starts inside it.
        visited_directories: 1,
        ..Default::default()
    };
    let mut processed = 0u64;

    let mut stack: Vec<PathBuf> = vec![root.clone()];
    while let Some(dir) = stack.pop() {
        if cancelled() {
            return Err(Error::TaskCancelled {
                reason: "scan cancelled".into(),
            });
        }
        // A failure to open a directory mid-walk is an inaccessible entry,
        // never "the whole subtree is gone".
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(_) => {
                report.inaccessible_entries += 1;
                continue;
            }
        };
        for entry in entries {
            if cancelled() {
                return Err(Error::TaskCancelled {
                    reason: "scan cancelled".into(),
                });
            }
            let entry = match entry {
                Ok(entry) => entry,
                Err(_) => {
                    report.inaccessible_entries += 1;
                    continue;
                }
            };
            processed += 1;
            if processed.is_multiple_of(64) {
                on_progress(processed);
            }

            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            // d_type is not available on every platform; fall back to a
            // no-follow stat (still never follows through to a target).
            let kind = match entry.file_type() {
                Ok(ft) => classify_entry(&ft),
                Err(_) => entry_kind_from_probe(mw_filesystem::inspect_with(
                    &path,
                    &mw_filesystem::ProbeOptions::new().no_follow(),
                )),
            };
            match kind {
                EntryKind::Symlink => {
                    // Discovered (the link exists on disk) but never followed.
                    report.discovered_files += 1;
                }
                EntryKind::Directory => {
                    if is_excluded_dir(&name) {
                        report.skipped_entries += 1;
                        continue;
                    }
                    report.visited_directories += 1;
                    stack.push(path);
                }
                EntryKind::File => {
                    if is_excluded_file(&name) {
                        report.skipped_entries += 1;
                        continue;
                    }
                    match collect_file(&path, &root, &name) {
                        Ok(file) => {
                            report.discovered_files += 1;
                            report.files.push(file);
                        }
                        Err(_) => {
                            // Metadata unreadable for this entry: count it,
                            // keep walking. One bad file never fails the scan.
                            report.inaccessible_entries += 1;
                        }
                    }
                }
                EntryKind::Other => {
                    // Sockets, FIFOs, device nodes, undetermined types.
                    report.inaccessible_entries += 1;
                }
            }
        }
    }

    // A final flush so the last partial batch is reflected.
    on_progress(processed);
    report.finished_at = DateTime::now().to_rfc3339();
    Ok(report)
}

/// Collect one regular file's metadata. Identity fields are best-effort.
fn collect_file(path: &Path, root: &Path, name: &str) -> Result<ScannedFile> {
    let meta = fs::metadata(path).map_err(|_| Error::FileNotAccessible {
        path: path.display().to_string(),
        reason: "metadata unavailable".to_string(),
    })?;
    let relative = path.strip_prefix(root).map_err(|_| Error::InvalidParam {
        message: format!("{} escaped the project root", path.display()),
    })?;
    let relative_path = relative
        .components()
        .map(|c| c.as_os_str().to_string_lossy().to_string())
        .collect::<Vec<_>>()
        .join("/");
    let modified_at = meta
        .modified()
        .ok()
        .and_then(DateTime::from_system_time)
        .map(|dt| dt.to_rfc3339());

    // Best-effort runtime identity from the metadata already fetched — the
    // same collection function the import flow uses (mw_filesystem::
    // identity::FileIdentity). The scanner never persists it; only a
    // formally registered Reference gets identity written to the database.
    let identity = mw_filesystem::FileIdentity::from_metadata(Some(&meta));
    Ok(ScannedFile {
        absolute_path: path.to_string_lossy().to_string(),
        relative_path,
        file_name: name.to_string(),
        file_size: meta.len(),
        modified_at,
        volume_id: identity.volume_id,
        fs_file_id: identity.fs_file_id,
    })
}

/// Documented litter exclusions (see module docs). Hidden files are kept.
fn is_excluded_file(name: &str) -> bool {
    matches!(name, "desktop.ini" | "Thumbs.db" | ".DS_Store")
}

fn is_excluded_dir(name: &str) -> bool {
    matches!(
        name,
        "$RECYCLE.BIN" | ".Trashes" | ".Spotlight-V100" | ".fseventsd" | ".TemporaryItems"
    )
}

/// Narrowed entry kind after the no-follow probe fallback.
enum EntryKind {
    Symlink,
    Directory,
    File,
    Other,
}

fn classify_entry(ft: &std::fs::FileType) -> EntryKind {
    if ft.is_symlink() {
        EntryKind::Symlink
    } else if ft.is_dir() {
        EntryKind::Directory
    } else if ft.is_file() {
        EntryKind::File
    } else {
        EntryKind::Other
    }
}

/// A probe result mapped into [`EntryKind`] without following symlinks.
fn entry_kind_from_probe(probed: mw_filesystem::Probed) -> EntryKind {
    match probed {
        mw_filesystem::Probed::Present(p) if p.is_symlink() => EntryKind::Symlink,
        mw_filesystem::Probed::Present(p) if p.is_dir() => EntryKind::Directory,
        mw_filesystem::Probed::Present(p) if p.is_file() => EntryKind::File,
        mw_filesystem::Probed::Present(_) => EntryKind::Other,
        mw_filesystem::Probed::Absent | mw_filesystem::Probed::Inaccessible(_) => EntryKind::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mwscan-{tag}-{}", Id::new()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn excludes_are_closed_lists() {
        assert!(is_excluded_file(".DS_Store"));
        assert!(is_excluded_file("Thumbs.db"));
        assert!(!is_excluded_file(".hidden"));
        assert!(is_excluded_dir("$RECYCLE.BIN"));
        assert!(!is_excluded_dir(".hidden"));
    }

    #[test]
    fn probe_fallback_never_follows_links() {
        let dir = tmp("probe");
        let real = dir.join("real.txt");
        fs::write(&real, b"x").unwrap();
        let link = dir.join("link.txt");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let probed =
            mw_filesystem::inspect_with(&link, &mw_filesystem::ProbeOptions::new().no_follow());
        assert!(matches!(entry_kind_from_probe(probed), EntryKind::Symlink));
    }

    #[test]
    fn missing_root_is_a_clear_error() {
        let dir = tmp("missing");
        let err = walk_project_root(&dir.join("nope"), |_| {}, || false).unwrap_err();
        assert!(matches!(err, Error::NotFound { .. }), "got {err}");
    }

    #[test]
    fn payload_roundtrips() {
        let id = Id::new();
        let json = build_scan_payload(id).unwrap();
        assert_eq!(parse_scan_payload(&json).unwrap(), id);
    }
}
