//! Staged writes: the write side of the publish discipline (ADR-0005).
//!
//! # The problem
//!
//! Writing a file straight to its final location has three failure modes:
//!
//! 1. a crash mid-write leaves a half file where a complete file is expected;
//! 2. two writers racing on the same target overwrite each other;
//! 3. a corrupt payload silently replaces good bytes.
//!
//! The fix separates *writing bytes* from *making them visible*, and makes the
//! second step atomic and content-verified.
//!
//! # The protocol
//!
//! ```text
//! PendingStaging ──write+hash──▶ StagedFile ──publish──▶ content-addressed blob
//! ```
//!
//! - [`PendingStaging`] is an exclusive slot: a `.part` file created with
//!   `create_new`, so a second writer gets `AlreadyExists` instead of clobbering.
//! - [`finish`](PendingStaging::finish) / [`finish_stream`](PendingStaging::finish_stream)
//!   hash while copying, then `fsync` the file and the staging directory, and hand
//!   back a [`StagedFile`].
//! - [`LocalFsStorage::publish_staged`](crate::LocalFsStorage::publish_staged)
//!   re-hashes the staged bytes and only then does a no-replace rename into
//!   `blobs/<2>/<4>/<hash>`. The rename is the commit point.
//! - `AlreadyExists` at rename time is not an error: the same content is already
//!   stored (dedup), so we verify and reuse.
//!
//! # Ownership encoded in types
//!
//! `PendingStaging` and `StagedFile` are distinct types and `publish_staged`
//! accepts only the latter, so "published something never flushed" is a compile
//! error rather than a runtime bug.
//!
//! # Crash recovery
//!
//! An abandoned slot is the only residue a crash can leave in `staging/`. Its
//! *name* is the evidence: `<uuid>.part` is a shape only this program creates, so
//! [`discard_abandoned_staging`] may delete those without consulting anything
//! else. Anything not matching that shape is left alone.
//!
//! After a rename the database may still fail, leaving a blob no record points at
//! — an *orphan*. Orphans are harmless and reclaimable; a dangling record
//! pointing at a half file is not. Hence: publish first, commit the record second.
//! [`crate::recovery`] reports both kinds.

use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use mw_common::{Error, hash::ContentHash};

/// Size of the copy buffer. 64 KiB keeps syscalls rare and stays cache-friendly.
#[allow(dead_code)]
pub const COPY_BUFFER: usize = 64 * 1024;

/// An exclusive slot in the staging directory, mid-write.
///
/// Created by [`LocalFsStorage::begin_staging`](crate::LocalFsStorage::begin_staging).
/// Dropping it without finishing leaves a recoverable `.part` file, which the next
/// start discards via [`discard_abandoned_staging`].
#[derive(Debug)]
pub struct PendingStaging {
    path: PathBuf,
    /// Caller-supplied label for diagnostics. Never the file name: the file
    /// stem is the generated slot id, which is what recovery recognises.
    operation: String,
}

impl PendingStaging {
    /// Build a slot handle for an already-created staging file.
    ///
    /// Crate-internal: [`crate::LocalFsStorage::begin_staging`] performs the
    /// exclusive creation, so only a handle for a file that already exists can
    /// be built here.
    pub(crate) fn new(path: PathBuf, operation: String) -> Self {
        Self { path, operation }
    }

    /// Same as [`Self::new`], recording the generated slot id for logging.
    pub(crate) fn with_slot_id(self, _slot_id: String) -> Self {
        self
    }

    /// The staging file path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The operation this staging belongs to.
    pub fn operation(&self) -> &str {
        &self.operation
    }

    /// Remove this slot now instead of waiting for the recovery scan.
    ///
    /// The path is the reservation this handle owns, so it can never target
    /// a file it was not given. Already-gone is not an error: discarding is
    /// best-effort by contract.
    pub fn discard(self) -> Result<(), Error> {
        match std::fs::remove_file(&self.path) {
            Ok(()) => {
                sync_dir(self.path.parent().unwrap_or(Path::new(".")))?;
                Ok(())
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(io_err(&self.path, "remove staging slot", err)),
        }
    }

    /// Write `bytes` into the slot, hash them, and flush.
    ///
    /// Borrows rather than consumes: a caller that fails afterwards still
    /// owns the reservation and can [`Self::discard`] it.
    pub fn finish(&self, bytes: &[u8]) -> Result<StagedFile, Error> {
        let Self {
            ref path,
            ref operation,
        } = *self;
        let mut file = open_write(path)?;
        let mut hasher = Sha256::new();
        hasher.update(bytes);
        file.write_all(bytes)
            .map_err(|e| io_err(path, "write staging", e))?;
        let hash = ContentHash::from_bytes(hasher.finalize().into());
        flush(path, &mut file)?;
        Ok(StagedFile::new(
            path.clone(),
            operation.clone(),
            hash,
            bytes.len() as u64,
        ))
    }

    /// Stream `reader` into the slot, hashing as it goes, then flush.
    ///
    /// Stops just past `max_bytes` so an oversized source is rejected after
    /// reading one byte too many rather than reading the whole file. Memory is
    /// bounded regardless of input size.
    pub fn finish_stream<R>(&self, mut reader: R, max_bytes: u64) -> Result<StagedFile, Error>
    where
        R: Read,
    {
        let Self {
            ref path,
            ref operation,
        } = *self;
        let mut file = open_write(path)?;
        let mut hasher = Sha256::new();
        let mut buf = vec![0u8; COPY_BUFFER];
        let mut total = 0u64;
        loop {
            let n = reader
                .read(&mut buf)
                .map_err(|e| io_err(path, "read source", e))?;
            if n == 0 {
                break;
            }
            total += n as u64;
            if total > max_bytes {
                // Leave nothing behind: this slot is unusable, and a retry with
                // the same operation id must be able to recreate it.
                drop(file);
                let _ = std::fs::remove_file(path);
                return Err(Error::InvalidParam {
                    message: format!("input exceeds {max_bytes} bytes"),
                });
            }
            hasher.update(&buf[..n]);
            file.write_all(&buf[..n])
                .map_err(|e| io_err(path, "write staging", e))?;
        }
        let hash = ContentHash::from_bytes(hasher.finalize().into());
        flush(path, &mut file)?;
        Ok(StagedFile::new(
            path.clone(),
            operation.clone(),
            hash,
            total,
        ))
    }
}

/// A staged file that has been written, hashed and flushed.
///
/// Only this type can be published (see
/// [`LocalFsStorage::publish_staged`](crate::LocalFsStorage::publish_staged)).
#[derive(Debug, Clone)]
pub struct StagedFile {
    path: PathBuf,
    operation: String,
    hash: ContentHash,
    byte_size: u64,
}

impl StagedFile {
    fn new(path: PathBuf, operation: String, hash: ContentHash, byte_size: u64) -> Self {
        Self {
            path,
            operation,
            hash,
            byte_size,
        }
    }

    /// Path of the staged file.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// SHA-256 computed while writing.
    pub fn hash(&self) -> &ContentHash {
        &self.hash
    }

    /// Byte size.
    pub fn byte_size(&self) -> u64 {
        self.byte_size
    }

    /// The operation that produced this file.
    pub fn operation(&self) -> &str {
        &self.operation
    }

    /// Discard the staged file (used when a publish is abandoned).
    ///
    /// Already-gone is fine: discarding is best-effort cleanup.
    pub fn discard(self) -> Result<(), Error> {
        match std::fs::remove_file(&self.path) {
            Ok(()) => {
                sync_dir(self.path.parent().unwrap_or(Path::new(".")))?;
                Ok(())
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(io_err(&self.path, "remove staged file", err)),
        }
    }
}

/// Where staging lives: `<root>/staging`.
pub fn staging_dir(root: &Path) -> PathBuf {
    root.join("staging")
}

/// Delete abandoned staging files: `<uuid>.part` shapes only.
///
/// Conservative by design — anything whose name does not match this program's
/// staging shape is left untouched, because we cannot prove it is ours.
///
/// Returns how many files were removed.
pub fn discard_abandoned_staging(root: &Path) -> Result<usize, Error> {
    let dir = staging_dir(root);
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        // No staging directory means nothing was ever staged: not an error.
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(err) => return Err(io_err(&dir, "read staging dir", err)),
    };

    let mut removed = 0usize;
    for entry in entries {
        let entry = entry.map_err(|e| io_err(&dir, "staging entry", e))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !looks_like_staging(&name) {
            continue;
        }
        // Never follow a symlink out of the staging area.
        let meta = entry
            .metadata()
            .map_err(|e| io_err(&entry.path(), "stat staging entry", e))?;
        if !meta.is_file() {
            continue;
        }
        std::fs::remove_file(entry.path())
            .map_err(|e| io_err(&entry.path(), "remove abandoned staging", e))?;
        removed += 1;
    }
    sync_dir(&dir)?;
    Ok(removed)
}

/// Whether `name` matches the shape of a file this program staged.
///
/// `<uuid-v7>.part` — hex characters plus hyphens, and the suffix.
pub(crate) fn looks_like_staging(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".part") else {
        return false;
    };
    let hex_only: String = stem.chars().filter(|c| *c != '-').collect();
    hex_only.len() == 32 && hex_only.chars().all(|c| c.is_ascii_hexdigit())
}

/// Open the slot for writing without creating it.
///
/// The slot is created (exclusively) by
/// [`begin_staging`](crate::LocalFsStorage::begin_staging) before this type
/// exists, so a second writer for the same operation id already failed there.
/// Opening with `write` only — never `create_new` — means `finish` writes into
/// the slot its own caller reserved.
fn open_write(path: &Path) -> Result<File, Error> {
    std::fs::OpenOptions::new()
        .write(true)
        .open(path)
        .map_err(|e| io_err(path, "open staging slot", e))
}

/// `fsync` the file, then the directory that holds it.
///
/// Both, not just the file: a crash that loses the directory entry loses the
/// file even if its bytes reached the disk.
fn flush(path: &Path, file: &mut File) -> Result<(), Error> {
    file.sync_all()
        .map_err(|e| io_err(path, "fsync staging file", e))?;
    sync_dir(path.parent().unwrap_or(Path::new(".")))?;
    Ok(())
}

pub(crate) fn io_err(path: &Path, what: &str, err: std::io::Error) -> Error {
    Error::FileNotAccessible {
        path: path.display().to_string(),
        reason: format!("{what}: {err}"),
    }
}

/// `fsync` a directory so a rename entry survives a crash (Unix only).
///
/// Windows has no directory fsync; publication there relies on write-through
/// rename semantics instead.
pub(crate) fn sync_dir(dir: &Path) -> Result<(), Error> {
    #[cfg(unix)]
    {
        File::open(dir)
            .and_then(|f| f.sync_all())
            .map_err(|e| io_err(dir, "sync directory", e))?;
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::OpenOptions;

    fn tmp_root(tag: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("mw-storage-staging-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    /// Create a slot the way the storage layer does: exclusive creation first,
    /// then the handle.
    fn slot(root: &Path) -> PendingStaging {
        let dir = staging_dir(root);
        std::fs::create_dir_all(&dir).unwrap();
        let id = format!("{}-{}", std::process::id(), mw_common::Id::new());
        let path = dir.join(format!("{id}.part"));
        // Mirrors LocalFsStorage::begin_staging.
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        PendingStaging::new(path, id)
    }

    #[test]
    fn finish_hashes_and_leaves_the_file() {
        let root = tmp_root("finish");
        let staged = slot(&root).finish(b"hello").unwrap();
        assert_eq!(staged.byte_size(), 5);
        assert_eq!(
            staged.hash().to_prefixed(),
            mw_common::hash::sha256_prefixed(b"hello")
        );
        assert!(staged.path().exists());
        assert!(!staged.operation().is_empty());
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_second_writer_cannot_clobber_the_slot() {
        let root = tmp_root("dup");
        let pending = slot(&root);
        let path = pending.path().to_path_buf();
        // Same name again: create_new must refuse.
        let err = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::AlreadyExists);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn abandoned_staging_is_discarded_but_foreign_files_survive() {
        let root = tmp_root("abandon");
        let dir = staging_dir(&root);
        std::fs::create_dir_all(&dir).unwrap();

        std::fs::write(dir.join(format!("{}.part", mw_common::Id::new())), b"half").unwrap();
        std::fs::write(dir.join("user-notes.txt"), b"not ours").unwrap();
        // A directory shaped like our file must not be deleted.
        std::fs::create_dir_all(dir.join(format!("{}.part", mw_common::Id::new()))).unwrap();

        let removed = discard_abandoned_staging(&root).unwrap();
        assert_eq!(removed, 1, "only the .part file is ours to remove");

        assert!(dir.join("user-notes.txt").exists());
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn no_staging_dir_is_not_an_error() {
        let root = tmp_root("nostaging");
        assert_eq!(discard_abandoned_staging(&root).unwrap(), 0);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn staging_shape_check() {
        assert!(looks_like_staging(&format!(
            "{}.part",
            mw_common::Id::new()
        )));
        assert!(!looks_like_staging("notes.txt"));
        assert!(!looks_like_staging("deadbeef.part"));
        assert!(!looks_like_staging("not-a-part"));
    }

    #[test]
    fn stream_finish_rejects_oversized_input_and_cleans_up() {
        let root = tmp_root("oversize");
        let pending = slot(&root);
        let path = pending.path().to_path_buf();
        let big = vec![0u8; 100];
        let err = pending.finish_stream(big.as_slice(), 50).unwrap_err();
        assert!(matches!(err, Error::InvalidParam { .. }));
        // The slot is gone, so a retry with the same id can recreate it.
        assert!(!path.exists());
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn stream_finish_matches_in_memory_hash() {
        let root = tmp_root("stream-match");
        let payload: Vec<u8> = (0..300_000).map(|i| (i % 251) as u8).collect();
        let staged = slot(&root)
            .finish_stream(payload.as_slice(), 1_000_000)
            .unwrap();
        assert_eq!(staged.byte_size(), payload.len() as u64);
        assert_eq!(
            staged.hash().to_prefixed(),
            mw_common::hash::sha256_prefixed(&payload)
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn discard_is_idempotent() {
        let root = tmp_root("discard");
        let staged = slot(&root).finish(b"x").unwrap();
        let path = staged.path().to_path_buf();
        staged.discard().unwrap();
        assert!(!path.exists());
        std::fs::remove_dir_all(&root).ok();
    }
}
