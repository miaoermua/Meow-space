//! Local filesystem blob storage.
//!
//! Blobs are laid out as `<root>/<aa>/<bb>/<id>` where aa/bb are the first
//! two hex chars of the id, keeping directories small.

use std::fs;
use std::path::PathBuf;

use mw_common::{Error, Id, Result};

use crate::Storage;

#[derive(Clone)]
pub struct LocalFsStorage {
    root: PathBuf,
}

impl LocalFsStorage {
    /// Create (if needed) and return a filesystem-backed store rooted at `root`.
    pub fn new(root: impl Into<PathBuf>) -> Result<Self> {
        let root = root.into();
        fs::create_dir_all(&root).map_err(|e| Error::FileNotAccessible {
            path: root.display().to_string(),
            reason: format!("cannot create root: {e}"),
        })?;
        Ok(Self { root })
    }

    /// Path where a blob with the given id is (or would be) stored.
    pub fn blob_path(&self, blob_id: &str) -> PathBuf {
        let hex = Self::normalize_hex(blob_id);
        self.root.join(&hex[0..2]).join(&hex[2..4]).join(&hex[4..])
    }

    /// Store root (used by Core to derive the cache directory).
    pub fn root(&self) -> PathBuf {
        self.root.clone()
    }

    /// Normalize any id-ish string to a 32-char hex string (pad deterministically
    /// so non-uuid ids still map to a valid path).
    fn normalize_hex(blob_id: &str) -> String {
        let compact: String = blob_id
            .chars()
            .filter(|c| c.is_ascii_hexdigit())
            .collect::<String>()
            .to_lowercase();
        // FNV-1a style spread so short/weird ids still yield 32 hex chars.
        let mut h1: u64 = 0xcbf29ce484222325;
        for b in blob_id.as_bytes() {
            h1 ^= u64::from(*b);
            h1 = h1.wrapping_mul(0x100000001b3);
        }
        let mut out = compact;
        while out.len() < 32 {
            out.push(char::from_digit((h1 % 16) as u32, 16).unwrap());
            h1 = h1
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
        }
        out.truncate(32);
        out
    }

    // ---------------------------------------------------------------------
    // Publish discipline (ADR-0005): stage → verify → atomic publish.
    // ---------------------------------------------------------------------

    /// Reserve an exclusive staging slot under `<root>/staging`.
    ///
    /// `operation` is only carried as a label for diagnostics (e.g.
    /// "import-of-blob-<id>"). The file name is always a freshly generated
    /// UUIDv7, never the caller's string: the slot is a writer-owned name, so
    /// it must not be guessable, must not let a caller choose the path, and
    /// must be unique per reservation. Abandonment is recognised by the
    /// `<uuid>.part` shape, so a random name is what makes recovery safe.
    ///
    /// See [`crate::staging`] for the full protocol.
    pub fn begin_staging(
        &self,
        operation: &str,
    ) -> mw_common::Result<crate::staging::PendingStaging> {
        let dir = crate::staging::staging_dir(&self.root);
        fs::create_dir_all(&dir).map_err(|e| Error::FileNotAccessible {
            path: dir.display().to_string(),
            reason: format!("cannot create staging dir: {e}"),
        })?;

        // `create_new` refuses an existing name, so a freshly generated UUIDv7
        // makes the reservation exactly-once. Retry on the (astronomically
        // unlikely) collision rather than trusting a caller-supplied name.
        let mut attempts = 0;
        let (path, id) = loop {
            attempts += 1;
            let id = Id::new().to_string();
            let path = dir.join(format!("{id}.part"));
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                // Create the file now, so the reservation survives a crash
                // even before any bytes are written.
                Ok(_) => break (path, id),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    if attempts > 8 {
                        return Err(mw_common::Error::DataConflict {
                            reason: format!(
                                "cannot reserve a unique staging slot starting with {id}: {e}"
                            ),
                        });
                    }
                }
                Err(e) => {
                    return Err(Error::FileNotAccessible {
                        path: path.display().to_string(),
                        reason: format!("cannot reserve staging slot: {e}"),
                    });
                }
            }
        };

        Ok(crate::staging::PendingStaging::new(path, operation.to_string()).with_slot_id(id))
    }

    /// Atomically publish a staged file to its content-addressed location.
    ///
    /// Steps, in order:
    /// 1. Re-hash the staged bytes and compare against the recorded hash. This
    ///    catches a staging directory that was tampered with or corrupted after
    ///    validation.
    /// 2. Create the shard directory (`blobs/<2>/<4>/`).
    /// 3. **NOREPLACE** rename into place. The rename is the commit point: it
    ///    either lands the whole file or does not happen.
    /// 4. `fsync` the new file, then the shard directory, then the staging
    ///    directory (to record the removal).
    ///
    /// If the destination already exists the content is already stored (dedup):
    /// we verify it and report [`PublishDisposition::Reused`] instead of failing.
    ///
    /// After this returns, the caller may commit the database record. If that
    /// commit fails the file is left as an orphan, which is recoverable — a
    /// dangling record pointing at a half file is not. See [`crate::recovery`].
    pub fn publish_staged(
        &self,
        staged: crate::staging::StagedFile,
    ) -> mw_common::Result<PublishedBlob> {
        // 1. Integrity: the bytes must still match what we hashed.
        let actual =
            mw_common::hash::hash_file(staged.path()).map_err(|e| Error::FileNotAccessible {
                path: staged.path().display().to_string(),
                reason: format!("re-hash before publish: {e}"),
            })?;
        if actual != *staged.hash() {
            return Err(Error::DataConflict {
                reason: format!(
                    "staged file changed after validation ({} != {})",
                    actual,
                    staged.hash()
                ),
            });
        }

        let hash_hex = staged.hash().to_hex();
        let dest = crate::recovery::blob_file_path(&self.root, &format!("sha256:{hash_hex}"))
            .ok_or_else(|| Error::InvalidParam {
                message: "cannot derive blob path from hash".into(),
            })?;

        // 2. Shard directory.
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).map_err(|e| Error::FileNotAccessible {
                path: parent.display().to_string(),
                reason: format!("cannot create shard dir: {e}"),
            })?;
        }

        // 3. Atomic publish, never replacing an existing blob.
        let disposition = match atomic_publish(staged.path(), &dest) {
            Ok(()) => PublishDisposition::Created,
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                // Dedup: same content already stored. Verify before trusting it.
                let existing =
                    mw_common::hash::hash_file(&dest).map_err(|e| Error::FileNotAccessible {
                        path: dest.display().to_string(),
                        reason: format!("verify existing blob: {e}"),
                    })?;
                if existing != *staged.hash() {
                    return Err(Error::DataConflict {
                        reason: format!(
                            "blob path {} exists with different content ({})",
                            dest.display(),
                            existing.to_prefixed()
                        ),
                    });
                }
                PublishDisposition::Reused
            }
            Err(err) => {
                return Err(Error::FileNotAccessible {
                    path: dest.display().to_string(),
                    reason: format!("publish rename: {err}"),
                });
            }
        };

        // 4. Durability. The file first, then the directories that record it.
        sync_file(&dest)?;
        if let Some(parent) = dest.parent() {
            sync_dir(parent)?;
        }
        // Staging cleanup: with the link in place the staged name is just a
        // second name for the same inode (Created) or a leftover copy (Reused);
        // either way it goes away. A failure here is not fatal — the blob is
        // already published — but the slot would linger until the recovery
        // scan, so report it rather than swallowing.
        if let Err(err) = fs::remove_file(staged.path())
            && err.kind() != std::io::ErrorKind::NotFound
        {
            return Err(crate::staging::io_err(
                staged.path(),
                "unlink staged after publish",
                err,
            ));
        }
        sync_dir(&crate::staging::staging_dir(&self.root))?;

        Ok(PublishedBlob {
            hash: staged.hash().to_prefixed(),
            byte_size: staged.byte_size(),
            path: dest,
            disposition,
        })
    }

    /// Content-addressed path for a hash (see [`crate::recovery::blob_file_path`]).
    pub fn hash_path(&self, hash: &str) -> Option<std::path::PathBuf> {
        crate::recovery::blob_file_path(&self.root, hash)
    }
}

/// The outcome of a publish.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PublishDisposition {
    /// The file was newly placed at its content-addressed path.
    Created,
    /// Identical content was already stored; the existing file is reused.
    Reused,
}

/// A blob successfully published to storage.
#[derive(Debug, Clone)]
pub struct PublishedBlob {
    /// `sha256:<hex>` identity.
    pub hash: String,
    /// Size in bytes.
    pub byte_size: u64,
    /// Where the bytes now live.
    pub path: std::path::PathBuf,
    /// Whether this publish created the file or reused an existing one.
    pub disposition: PublishDisposition,
}

/// Place `src` at `dst`, failing if `dst` exists, without ever exposing a
/// partial file at `dst`.
///
/// # Why not `create_new` + `rename`
///
/// Reserving `dst` with an empty file and renaming over it has two defects:
/// concurrent readers can observe the zero-byte reservation, and a crash
/// between the two calls leaves a zero-byte file that later dedup would
/// wrongly trust (the hash check does catch it, but only after paying for a
/// confusing conflict error).
///
/// # What we do instead
///
/// `hard_link(src, dst)`: the kernel creates the `dst` name only if it does not
/// exist, and the name atomically points at the *staged inode* — full bytes,
/// never a placeholder. `EEXIST` means someone published the same content
/// first (dedup). Afterwards the staged file is unlinked, leaving one name.
///
/// Cross-device staging would break `link`, so staging must live inside the
/// same filesystem as the blob store — which it does (`<root>/staging`).
fn atomic_publish(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        std::fs::hard_link(src, dst)
    }
    #[cfg(not(unix))]
    {
        // Windows: std has no CreateHardLink wrapper. Fall back to
        // create-then-rename and accept the documented window: the reservation
        // is verified (re-hashed) by the caller before any reader trusts it.
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(dst)
        {
            Ok(_) => {}
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => return Err(err),
            Err(err) => return Err(err),
        }
        std::fs::rename(src, dst)
    }
}

/// `fsync` a file so its bytes survive a crash.
fn sync_file(path: &std::path::Path) -> mw_common::Result<()> {
    use std::fs::File;
    File::open(path)
        .and_then(|f| f.sync_all())
        .map_err(|e| Error::FileNotAccessible {
            path: path.display().to_string(),
            reason: format!("fsync blob: {e}"),
        })
}

/// `fsync` a directory so a rename entry survives a crash (Unix only; Windows
/// publication relies on write-through semantics instead).
fn sync_dir(dir: &std::path::Path) -> mw_common::Result<()> {
    #[cfg(unix)]
    {
        use std::fs::File;
        File::open(dir)
            .and_then(|f| f.sync_all())
            .map_err(|e| Error::FileNotAccessible {
                path: dir.display().to_string(),
                reason: format!("fsync dir: {e}"),
            })?;
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
    }
    Ok(())
}

impl Storage for LocalFsStorage {
    fn read_blob(&self, blob_id: &str) -> Result<Vec<u8>> {
        let id = Id::parse(blob_id).map_err(|_| Error::FileNotAccessible {
            path: blob_id.to_string(),
            reason: "invalid blob id".into(),
        })?;
        let path = self.blob_path(&id.to_string());
        fs::read(&path).map_err(|e| Error::FileNotAccessible {
            path: path.display().to_string(),
            reason: e.to_string(),
        })
    }

    fn write_blob(&self, blob_id: &str, bytes: &[u8]) -> Result<PathBuf> {
        let id = Id::parse(blob_id).map_err(|_| Error::FileNotAccessible {
            path: blob_id.to_string(),
            reason: "invalid blob id".into(),
        })?;
        let path = self.blob_path(&id.to_string());
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| Error::FileNotAccessible {
                path: parent.display().to_string(),
                reason: format!("cannot create directory: {e}"),
            })?;
        }
        fs::write(&path, bytes).map_err(|e| Error::FileNotAccessible {
            path: path.display().to_string(),
            reason: e.to_string(),
        })?;
        Ok(path)
    }

    fn is_available(&self) -> bool {
        self.root.is_dir()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_then_read_roundtrip() {
        let dir = std::env::temp_dir().join(format!("mw-storage-test-{}", Id::new()));
        let store = LocalFsStorage::new(&dir).unwrap();
        assert!(store.is_available());

        let blob_id = Id::new();
        let payload = b"fake-jpeg-bytes".to_vec();
        let path = store.write_blob(&blob_id.to_string(), &payload).unwrap();
        assert!(path.exists());

        let read = store.read_blob(&blob_id.to_string()).unwrap();
        assert_eq!(read, payload);

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn missing_blob_reports_not_accessible() {
        let dir = std::env::temp_dir().join(format!("mw-storage-test-{}", Id::new()));
        let store = LocalFsStorage::new(&dir).unwrap();
        let err = store.read_blob(&Id::new().to_string()).unwrap_err();
        assert!(matches!(err, Error::FileNotAccessible { .. }));
        fs::remove_dir_all(&dir).ok();
    }
}
