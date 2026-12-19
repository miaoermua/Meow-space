//! Storage recovery: report what disk says when it disagrees with the database.
//!
//! Two kinds of disagreement exist, and they need opposite responses:
//!
//! - **Orphan** — a blob exists on disk but no record references it. Harmless.
//!   It wastes space and can be reclaimed later. The safe ordering that produces
//!   them (publish first, then commit the record) means this is the *expected*
//!   residue of a crash between the two steps.
//! - **Missing** — a record references a blob that is not on disk. Serious: the
//!   asset cannot be displayed. Needs re-import or an explicit user decision.
//!
//! # Why this only reports
//!
//! Deleting an orphan requires knowing the full set of referenced hashes, which
//! lives in the database — so this scan takes that set as input and never
//! touches files. [`crate::purge`] (or a future maintenance job) decides what to
//! reclaim, after checking references, version history and running tasks.
//!
//! Paths that match nothing we recognise are listed under
//! [`RecoveryScan::unexpected_paths`] and are never touched: a file we cannot
//! classify might be a user's own file sitting in our directory.
//!
//! # Symlinks
//!
//! Every entry is inspected with `symlink_metadata` and rejected unless it is a
//! regular file. Storage never follows symlinks, so a symlink inside `blobs/` is
//! evidence of tampering or a mistake, not data.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use mw_common::Error;

/// What a blob's disk state is, relative to the referenced set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlobDisposition {
    /// Present on disk and referenced: healthy.
    Referenced,
    /// Present on disk, not referenced: reclaimable (an orphan).
    Orphan,
    /// Referenced, absent on disk: needs attention.
    Missing,
}

/// One blob's report line.
#[derive(Debug, Clone)]
pub struct BlobReport {
    /// The `sha256:<hex>` identity of the blob.
    pub hash: String,
    pub disposition: BlobDisposition,
    /// Disk size, when the file is present.
    pub byte_size: Option<u64>,
    /// Why the entry was not classified normally (symlink, wrong shape, unreadable).
    pub anomaly: Option<String>,
}

/// Result of a recovery scan.
#[derive(Debug, Clone, Default)]
pub struct RecoveryScan {
    /// Every blob file found, classified.
    pub blobs: Vec<BlobReport>,
    /// Entries that do not match the expected layout. Never touched.
    pub unexpected_paths: Vec<PathBuf>,
    /// Leftover staging files (name-shaped as ours, so discardable).
    pub abandoned_staging: Vec<PathBuf>,
}

impl RecoveryScan {
    /// Blobs on disk that no record references.
    pub fn orphans(&self) -> impl Iterator<Item = &BlobReport> {
        self.blobs
            .iter()
            .filter(|b| b.disposition == BlobDisposition::Orphan)
    }

    /// Blobs a record references but whose file is absent.
    pub fn missing(&self) -> impl Iterator<Item = &BlobReport> {
        self.blobs
            .iter()
            .filter(|b| b.disposition == BlobDisposition::Missing)
    }

    /// Counts by disposition, for logs and CLI output.
    pub fn summary(&self) -> (usize, usize, usize) {
        let mut referenced = 0;
        let mut orphan = 0;
        let mut missing = 0;
        for blob in &self.blobs {
            match blob.disposition {
                BlobDisposition::Referenced => referenced += 1,
                BlobDisposition::Orphan => orphan += 1,
                BlobDisposition::Missing => missing += 1,
            }
        }
        (referenced, orphan, missing)
    }
}

/// Scan the storage root and classify against `referenced`.
///
/// `referenced` is the set of `sha256:<hex>` hashes the database points at. It
/// comes from the caller because only the database knows that.
pub fn scan_storage(root: &Path, referenced: &HashSet<String>) -> Result<RecoveryScan, Error> {
    let blobs_dir = root.join("blobs");
    let mut scan = RecoveryScan::default();

    scan_storage_dir(&blobs_dir, referenced, &mut scan)?;

    // Anything the database references that we did not see on disk. Copy the
    // seen set out first so `scan` can still be pushed to.
    let seen: HashSet<String> = scan.blobs.iter().map(|b| b.hash.clone()).collect();
    for hash in referenced {
        if !seen.contains(hash) {
            scan.blobs.push(BlobReport {
                hash: hash.clone(),
                disposition: BlobDisposition::Missing,
                byte_size: None,
                anomaly: None,
            });
        }
    }

    // Staging leftovers: name-shaped as ours, so they are safe to discard.
    let staging = root.join("staging");
    if let Ok(entries) = std::fs::read_dir(&staging) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if crate::staging::looks_like_staging(&name) {
                scan.abandoned_staging.push(entry.path());
            }
        }
    }

    Ok(scan)
}

fn scan_storage_dir(
    blobs_dir: &Path,
    referenced: &HashSet<String>,
    scan: &mut RecoveryScan,
) -> Result<(), Error> {
    // Two levels of 2-char shards: blobs/<aa>/<bb>/<full hash>.
    let shards = match std::fs::read_dir(blobs_dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(err) => {
            return Err(Error::FileNotAccessible {
                path: blobs_dir.display().to_string(),
                reason: err.to_string(),
            });
        }
    };

    for shard_a in shards {
        let shard_a = shard_a.map_err(|e| Error::FileNotAccessible {
            path: blobs_dir.display().to_string(),
            reason: e.to_string(),
        })?;
        let name_a = shard_a.file_name().to_string_lossy().into_owned();
        if !is_valid_shard(&name_a) {
            scan.unexpected_paths.push(shard_a.path());
            continue;
        }
        let shard_b_entries = match std::fs::read_dir(shard_a.path()) {
            Ok(entries) => entries,
            Err(err) => {
                scan.unexpected_paths.push(shard_a.path());
                scan.blobs.push(BlobReport {
                    hash: String::new(),
                    disposition: BlobDisposition::Orphan,
                    byte_size: None,
                    anomaly: Some(format!("unreadable shard: {err}")),
                });
                continue;
            }
        };
        for shard_b in shard_b_entries {
            let shard_b = shard_b.map_err(|e| Error::FileNotAccessible {
                path: shard_a.path().display().to_string(),
                reason: e.to_string(),
            })?;
            let name_b = shard_b.file_name().to_string_lossy().into_owned();
            if !is_valid_shard(&name_b) {
                scan.unexpected_paths.push(shard_b.path());
                continue;
            }
            let files = match std::fs::read_dir(shard_b.path()) {
                Ok(entries) => entries,
                Err(_) => {
                    scan.unexpected_paths.push(shard_b.path());
                    continue;
                }
            };
            for file in files {
                let file = file.map_err(|e| Error::FileNotAccessible {
                    path: shard_b.path().display().to_string(),
                    reason: e.to_string(),
                })?;
                let file_name: String = file.file_name().to_string_lossy().into_owned();
                // The file name must equal the expected path for its hash.
                if !is_valid_hash_name(&file_name) {
                    scan.unexpected_paths.push(file.path());
                    continue;
                }
                let hash = format!("sha256:{file_name}");
                let meta = match file.metadata() {
                    Ok(meta) => meta,
                    Err(err) => {
                        scan.blobs.push(BlobReport {
                            hash,
                            disposition: BlobDisposition::Orphan,
                            byte_size: None,
                            anomaly: Some(format!("unreadable: {err}")),
                        });
                        continue;
                    }
                };
                // Symlinks are rejected outright: storage never follows them.
                if meta.file_type().is_symlink() || !meta.is_file() {
                    scan.unexpected_paths.push(file.path());
                    continue;
                }
                // Clone for the lookup so `hash` can still move into the report.
                let disposition = if referenced.contains(&hash) {
                    BlobDisposition::Referenced
                } else {
                    BlobDisposition::Orphan
                };
                scan.blobs.push(BlobReport {
                    hash: hash.clone(),
                    disposition,
                    byte_size: Some(meta.len()),
                    anomaly: None,
                });
            }
        }
    }
    Ok(())
}

/// A 2-character lowercase hex shard name.
fn is_valid_shard(name: &str) -> bool {
    name.len() == 2
        && name
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

/// A 64-character lowercase hex hash file name.
fn is_valid_hash_name(name: &str) -> bool {
    name.len() == 64
        && name
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

/// The content-addressed path for a hash: `blobs/<2>/<4>/<full>`.
///
/// Shared by publish, read and scan so the layout is defined once.
pub fn blob_file_path(root: &Path, hash: &str) -> Option<PathBuf> {
    let hex = hash.strip_prefix("sha256:")?;
    if hex.len() != 64 {
        return None;
    }
    Some(
        root.join("blobs")
            .join(&hex[0..2])
            .join(&hex[2..4])
            .join(hex),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_root(tag: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("mw-storage-recovery-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    fn put_blob(root: &Path, hash_hex: &str, bytes: &[u8]) {
        let path = blob_file_path(root, &format!("sha256:{hash_hex}")).unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, bytes).unwrap();
    }

    #[test]
    fn classifies_referenced_and_orphan() {
        let root = tmp_root("classify");
        let h1 = "a".repeat(64);
        let h2 = "b".repeat(64);
        put_blob(&root, &h1, b"referenced");
        put_blob(&root, &h2, b"orphan");

        let mut referenced = HashSet::new();
        referenced.insert(format!("sha256:{h1}"));

        let scan = scan_storage(&root, &referenced).unwrap();
        let (r, o, m) = scan.summary();
        assert_eq!((r, o, m), (1, 1, 0));
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn missing_blob_is_reported() {
        let root = tmp_root("missing");
        let mut referenced = HashSet::new();
        referenced.insert(format!("sha256:{}", "c".repeat(64)));

        let scan = scan_storage(&root, &referenced).unwrap();
        let (r, o, m) = scan.summary();
        assert_eq!((r, o, m), (0, 0, 1));
        assert_eq!(scan.missing().count(), 1);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn foreign_and_malformed_paths_are_not_touched() {
        let root = tmp_root("foreign");
        let blobs = root.join("blobs");
        std::fs::create_dir_all(&blobs).unwrap();
        std::fs::create_dir_all(blobs.join("zz")).unwrap(); // invalid shard name
        std::fs::write(blobs.join("notes.txt"), b"mine").unwrap(); // invalid shard name

        let valid_shard = blobs.join("ab").join("cd");
        std::fs::create_dir_all(&valid_shard).unwrap();
        std::fs::write(valid_shard.join("short"), b"too short").unwrap(); // invalid hash name

        let scan = scan_storage(&root, &HashSet::new()).unwrap();
        assert!(!scan.unexpected_paths.is_empty());
        // Nothing was deleted.
        assert!(blobs.join("notes.txt").exists());
        assert!(blobs.join("zz").exists());
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn abandoned_staging_is_listed() {
        let root = tmp_root("staging");
        let staging = root.join("staging");
        std::fs::create_dir_all(&staging).unwrap();
        std::fs::write(
            staging.join(format!("{}.part", mw_common::Id::new())),
            b"half",
        )
        .unwrap();
        std::fs::write(staging.join("keep.txt"), b"not ours").unwrap();

        let scan = scan_storage(&root, &HashSet::new()).unwrap();
        assert_eq!(scan.abandoned_staging.len(), 1);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn blob_path_shape() {
        let root = PathBuf::from("/store");
        // Shards come from the first two and next two hex chars of the hash.
        let hex = "abcd".to_string() + &"0".repeat(60);
        assert_eq!(hex.len(), 64);
        let path = blob_file_path(&root, &format!("sha256:{hex}")).unwrap();
        assert_eq!(path, PathBuf::from("/store/blobs/ab/cd").join(&hex));
        // Wrong prefix, wrong length: not addressable.
        assert!(blob_file_path(&root, "not-a-hash").is_none());
        assert!(blob_file_path(&root, "sha256:short").is_none());
    }
}
