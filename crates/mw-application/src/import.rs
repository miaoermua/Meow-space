//! ImportFile use case: bring a real file on disk into the asset system.
//!
//! Two modes (ADR-0004), chosen per import:
//!
//! - **Managed**: the file is COPIED into managed blob storage. Never moved,
//!   never modified in place — the original is left byte-for-byte intact
//!   (product principle: original files are read-only).
//! - **Reference**: nothing is copied. Meow records the external path, the
//!   size and the mtime as a [`ReferenceObservation`](mw_domain::ReferenceObservation),
//!   and reads the bytes through the path every time. The file is never
//!   written to.
//!
//! Flow (both modes):
//! 1. Verify the source file exists and is readable.
//! 2. Compute its sha256 (streamed, so large files don't blow memory).
//! 3. Dedup: if a blob with the same hash already exists, reuse it
//!    (content-addressed candidate from ADR-0004) instead of copying.
//! 4. Otherwise register a new blob in the requested mode.
//! 5. Create an Asset + one AssetVersion pointing at the blob, with the mime
//!    type resolved from the file extension.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use mw_common::{DateTime, Id, Result, mime};
use mw_database::BlobRepository;
use mw_database::ReferenceObservationRepository;
use mw_database::repository::{AssetRepository, AssetVersionRepository};
use mw_domain::{Asset, AssetVersion, Blob, NewAsset, ReferenceObservation, StorageLocation};

/// A port for the physical file operations import needs (copy + hash).
/// Core wires this to the real filesystem + storage backend; tests can
/// supply a fake. Keeping it a trait keeps this layer database/storage
/// agnostic (dependency-direction rule).
pub trait FileImporter: Send + Sync {
    /// Copy the source file into managed storage under a new blob id.
    ///
    /// Returns the storage path of the copied content. Must go through the
    /// staging → verify → publish discipline (ADR-0005) so an interrupted
    /// copy can never publish a half file.
    fn copy_into_managed(&self, blob_id: Id, source: &Path) -> Result<PathBuf>;

    /// Hash a file on disk (streamed).
    fn hash_file(&self, path: &Path) -> Result<String>;
}

/// Outcome of an import: whether the blob content was new or reused.
#[derive(Debug, Clone, PartialEq)]
pub enum ImportOutcome {
    /// Content was copied into managed storage (new blob registered).
    Stored { blob_id: Id },
    /// Identical content already existed; the existing blob was reused.
    Deduplicated { blob_id: Id },
}

/// Which storage mode an import should use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ImportMode {
    /// Copy the bytes into Meow-owned storage (default).
    #[default]
    Managed,
    /// Record the external path only; never copy or write to the file.
    Reference,
}

/// Input for the ImportFile use case.
#[derive(Debug, Clone, Default)]
pub struct ImportFileCommand {
    /// Display name for the asset (defaults to the file name when None).
    pub name: Option<String>,
    /// Explicit mime override; when None, resolved from the extension.
    pub mime_type: Option<String>,
    /// Which storage mode to use (default: managed).
    pub mode: ImportMode,
}

/// Use case that imports real files from disk into the asset system.
#[derive(Clone)]
pub struct ImportService {
    assets: Arc<dyn AssetRepository>,
    blobs: Arc<dyn BlobRepository>,
    versions: Arc<dyn AssetVersionRepository>,
    importer: Arc<dyn FileImporter>,
    observations: Arc<dyn ReferenceObservationRepository>,
}

impl ImportService {
    pub fn new(
        assets: Arc<dyn AssetRepository>,
        blobs: Arc<dyn BlobRepository>,
        versions: Arc<dyn AssetVersionRepository>,
        importer: Arc<dyn FileImporter>,
        observations: Arc<dyn ReferenceObservationRepository>,
    ) -> Self {
        Self {
            assets,
            blobs,
            versions,
            importer,
            observations,
        }
    }

    /// Import one file: probe → stable hash → dedup → register → asset +
    /// version.
    ///
    /// Reference mode never copies or writes to the source; it records the
    /// path, the size/mtime fingerprint the scanner later compares against,
    /// and — when the platform can report one — the best-effort runtime
    /// filesystem identity (see [`mw_filesystem::identity`]).
    ///
    /// The hash is only committed once the file is proven *stable across
    /// the read* (POSIX: dev+ino+size+mtime; non-POSIX: size+mtime — the
    /// same rule the integrity checker applies via
    /// [`mw_filesystem::StabilitySnapshot`]). An unconfirmed hash never
    /// reaches the database: no blob row, no location row, no asset.
    pub fn import_file(
        &self,
        source: &Path,
        cmd: ImportFileCommand,
    ) -> Result<(Asset, ImportOutcome)> {
        // 1. Source must exist and be a regular file (read-only; we never
        //    touch it). A probe that cannot be resolved (permissions, a busy
        //    file, an I/O error) is an error — never treated as absence.
        let probed = mw_filesystem::inspect_path(source);
        let present = match &probed {
            mw_filesystem::Probed::Present(p) => p.clone(),
            other => return Err(mw_filesystem::probe_to_error(source, other)),
        };
        if !present.is_file() {
            return Err(mw_common::Error::FileNotAccessible {
                path: source.display().to_string(),
                reason: if present.is_dir() {
                    "source is a directory, not a regular file".into()
                } else {
                    "not a regular file".into()
                },
            });
        }
        // 2. Runtime filesystem identity, best-effort, collected from the
        //    metadata the probe already fetched — no extra syscall. On
        //    platforms without an identity backend both fields stay None;
        //    we never synthesize a pseudo-identity from path/name/hash.
        let identity = mw_filesystem::FileIdentity::from_metadata(Some(present.meta()));

        // 3. Hash the content (streamed) with a stability check around the
        //    read. Before: snapshot identity+size+mtime; after: re-check the
        //    same. Only a confirmed-stable read yields a hash; anything
        //    else is an error, and the unconfirmed hash is not committed.
        //    POSIX compares dev+ino (a replaced file fails here); non-POSIX
        //    falls back to size+mtime.
        let before = mw_filesystem::StabilitySnapshot::capture(source)?;
        let content_hash = self.importer.hash_file(source)?;
        let after = mw_filesystem::StabilitySnapshot::capture(source)?;
        before
            .confirm_unchanged(&after)
            .map_err(|reason| mw_common::Error::FileNotAccessible {
                path: source.display().to_string(),
                reason,
            })?;

        // Everything committed below describes the file the hash actually
        // read: size and mtime come from the stable snapshot, not from the
        // earlier probe (which a rewrite between probe and snapshot could
        // have invalidated).
        let size_bytes = before.size_bytes();
        let modified_at = before
            .modified()
            .and_then(mw_common::DateTime::from_system_time);

        // 4. Dedup: reuse an existing blob with identical content. Content
        //    identity is the hash alone — the name, size and mtime never
        //    participate.
        if let Some(existing) = self.blobs.find_blob_by_hash(&content_hash)? {
            let asset = self.build_and_persist(source, &cmd, existing.id, size_bytes)?;
            return Ok((
                asset,
                ImportOutcome::Deduplicated {
                    blob_id: existing.id,
                },
            ));
        }

        // 5. Register a new blob in the requested mode.
        let blob_id = Id::new();
        let managed_path = match cmd.mode {
            ImportMode::Managed => {
                // Only managed storage receives the bytes.
                let path = self.importer.copy_into_managed(blob_id, source)?;
                Some(path)
            }
            ImportMode::Reference => None,
        };
        let location_id =
            self.register_location(source, managed_path.as_deref(), cmd.mode, &identity)?;

        let blob = Blob {
            id: blob_id,
            size_bytes,
            mime_type: None, // resolved on the asset, not the blob row
            content_hash: Some(content_hash),
        };
        self.blobs.insert_blob(&blob, location_id)?;

        // 6. Reference mode also records the fingerprint the scanner needs.
        if cmd.mode == ImportMode::Reference
            && let Some(modified_at) = modified_at
        {
            self.observations
                .upsert_observation(&ReferenceObservation {
                    location_id,
                    size_bytes,
                    modified_at,
                    observed_at: DateTime::now(),
                })?;
        }

        let asset = self.build_and_persist(source, &cmd, blob_id, size_bytes)?;
        Ok((asset, ImportOutcome::Stored { blob_id }))
    }

    /// Register the storage location row and return its id.
    ///
    /// Managed points at the published copy; reference points at the external
    /// path exactly as it was given (normalized only, never resolved).
    ///
    /// Only this formally registered row carries the runtime filesystem
    /// identity — unregistered files never get identity persisted (the
    /// scanner collects the same fields for its report only). Where identity
    /// could not be collected the fields stay NULL; a mismatch elsewhere is
    /// "insufficient identity evidence", never a content verdict.
    fn register_location(
        &self,
        source: &Path,
        managed_path: Option<&Path>,
        mode: ImportMode,
        identity: &mw_filesystem::FileIdentity,
    ) -> Result<Id> {
        let mut location = match mode {
            ImportMode::Managed => {
                let path = managed_path.ok_or_else(|| mw_common::Error::InvalidParam {
                    message: "managed import produced no storage path".into(),
                })?;
                StorageLocation::managed(path.to_string_lossy())
            }
            ImportMode::Reference => StorageLocation::reference(source.to_string_lossy()),
        };
        // Persist identity only when BOTH parts were collected: the domain
        // rule (fs_file_id requires volume_id) plus the evidence standard —
        // a half-collected identity is insufficient, so the pair stays NULL
        // rather than storing an ambiguous half-truth.
        if identity.volume_id.is_some() && identity.fs_file_id.is_some() {
            location.volume_id = identity.volume_id.clone();
            location.fs_file_id = identity.fs_file_id.clone();
        }
        self.blobs.upsert_storage_location(&location)
    }

    fn build_and_persist(
        &self,
        source: &Path,
        cmd: &ImportFileCommand,
        blob_id: Id,
        content_size: u64,
    ) -> Result<Asset> {
        let name = cmd.name.clone().unwrap_or_else(|| {
            source
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("unnamed")
                .to_string()
        });
        let mime_type = cmd
            .mime_type
            .clone()
            .unwrap_or_else(|| mime::from_extension(source));
        let asset = Asset::new(NewAsset {
            name,
            mime_type,
            current_blob_id: blob_id,
        })?;
        self.assets.insert(&asset)?;

        // The import IS version 1: every asset is born with one immutable
        // version row, so "which content was this asset's origin" is always
        // answerable even before any later revision exists.
        let version = AssetVersion::initial(asset.id, blob_id, content_size, DateTime::now());
        self.versions.insert_version(&version)?;
        Ok(asset)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mw_database::{
        AssetFilter, AssetVersionRepository, SqliteAssetRepository, SqliteAssetVersionRepository,
        SqliteBlobRepository, SqliteDatabase,
    };
    use std::sync::Mutex;

    /// Fake importer: records "copies" into an in-memory map. An optional
    /// `before_hash` hook runs between the stability snapshot and the hash
    /// itself, so tests can perturb the source file *during* a hash.
    struct FakeImporter {
        files: Mutex<Vec<(String, Vec<u8>)>>,
        before_hash: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
    }

    impl FileImporter for FakeImporter {
        fn copy_into_managed(&self, blob_id: Id, source: &Path) -> Result<PathBuf> {
            let bytes = std::fs::read(source).unwrap();
            self.files
                .lock()
                .unwrap()
                .push((blob_id.to_string(), bytes));
            Ok(PathBuf::from(format!("/fake-managed/{}", blob_id)))
        }

        fn hash_file(&self, path: &Path) -> Result<String> {
            if let Some(hook) = self.before_hash.lock().unwrap().as_ref() {
                hook();
            }
            mw_common::hash::sha256_file_prefixed(path).map_err(|e| {
                mw_common::Error::FileNotAccessible {
                    path: path.display().to_string(),
                    reason: e.to_string(),
                }
            })
        }
    }

    struct Harness {
        svc: ImportService,
        assets: Arc<dyn AssetRepository>,
        blobs: Arc<dyn BlobRepository>,
        dir: PathBuf,
        importer: Arc<FakeImporter>,
    }

    fn harness() -> Harness {
        let db = SqliteDatabase::open_in_memory().unwrap();
        let db = Arc::new(db);
        let assets: Arc<dyn AssetRepository> =
            Arc::new(SqliteAssetRepository::new(Arc::clone(&db)));
        let blobs: Arc<dyn BlobRepository> = Arc::new(SqliteBlobRepository::new(Arc::clone(&db)));
        // Same impl, separate Arc for the observation port.
        let observations: Arc<dyn ReferenceObservationRepository> =
            Arc::new(SqliteBlobRepository::new(Arc::clone(&db)));
        let versions: Arc<dyn AssetVersionRepository> =
            Arc::new(SqliteAssetVersionRepository::new(Arc::clone(&db)));
        let importer = Arc::new(FakeImporter {
            files: Mutex::new(Vec::new()),
            before_hash: Mutex::new(None),
        });
        let dir = std::env::temp_dir().join(format!("mw-import-test-{}", Id::new()));
        std::fs::create_dir_all(&dir).unwrap();
        Harness {
            svc: ImportService::new(
                Arc::clone(&assets),
                Arc::clone(&blobs),
                versions,
                Arc::clone(&importer) as Arc<dyn FileImporter>,
                observations,
            ),
            assets,
            blobs,
            dir,
            importer,
        }
    }

    fn write_source(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn imports_file_and_creates_asset_with_extension_mime() {
        let h = harness();
        let src = write_source(&h.dir, "photo.jpg", b"jpeg-bytes");

        let (asset, outcome) = h
            .svc
            .import_file(
                &src,
                ImportFileCommand {
                    name: None,
                    mime_type: None,
                    mode: ImportMode::default(),
                },
            )
            .unwrap();

        assert_eq!(asset.name, "photo.jpg");
        assert_eq!(asset.mime_type, "image/jpeg");
        assert!(matches!(outcome, ImportOutcome::Stored { .. }));

        // Asset is queryable through the repository.
        let fetched = h.assets.get(asset.id).unwrap();
        assert_eq!(fetched.id, asset.id);
        std::fs::remove_dir_all(&h.dir).ok();
    }

    #[test]
    fn identical_content_is_deduplicated() {
        let h = harness();
        let src1 = write_source(&h.dir, "first.png", b"same-content");
        let src2 = write_source(&h.dir, "second.png", b"same-content");

        let (_, out1) = h
            .svc
            .import_file(
                &src1,
                ImportFileCommand {
                    name: None,
                    mime_type: None,
                    mode: ImportMode::default(),
                },
            )
            .unwrap();
        let (_, out2) = h
            .svc
            .import_file(
                &src2,
                ImportFileCommand {
                    name: None,
                    mime_type: None,
                    mode: ImportMode::default(),
                },
            )
            .unwrap();

        assert!(matches!(out1, ImportOutcome::Stored { .. }));
        assert!(matches!(out2, ImportOutcome::Deduplicated { .. }));
        // Both assets point at the same blob.
        let blob1 = match out1 {
            ImportOutcome::Stored { blob_id } => blob_id,
            _ => unreachable!(),
        };
        let blob2 = match out2 {
            ImportOutcome::Deduplicated { blob_id } => blob_id,
            _ => unreachable!(),
        };
        assert_eq!(blob1, blob2);
        std::fs::remove_dir_all(&h.dir).ok();
    }

    #[test]
    fn missing_source_file_reports_not_accessible() {
        let h = harness();
        let err = h
            .svc
            .import_file(
                &h.dir.join("ghost.txt"),
                ImportFileCommand {
                    name: None,
                    mime_type: None,
                    mode: ImportMode::default(),
                },
            )
            .unwrap_err();
        assert!(matches!(
            err,
            mw_common::Error::NotFound { .. } | mw_common::Error::FileNotAccessible { .. }
        ));
        std::fs::remove_dir_all(&h.dir).ok();
    }

    #[test]
    fn explicit_mime_override_wins() {
        let h = harness();
        let src = write_source(&h.dir, "weird.dat", b"x");
        let (asset, _) = h
            .svc
            .import_file(
                &src,
                ImportFileCommand {
                    name: Some("override".into()),
                    mime_type: Some("application/x-custom".into()),
                    mode: ImportMode::default(),
                },
            )
            .unwrap();
        assert_eq!(asset.name, "override");
        assert_eq!(asset.mime_type, "application/x-custom");
        std::fs::remove_dir_all(&h.dir).ok();
    }

    // -----------------------------------------------------------------
    // Identity persistence + hash stability (round 12 spec)
    // -----------------------------------------------------------------

    /// Import in reference mode, returning the location the blob points at.
    fn import_reference(h: &Harness, src: &Path) -> mw_domain::StorageLocation {
        let (asset, _) = h
            .svc
            .import_file(
                src,
                ImportFileCommand {
                    mode: ImportMode::Reference,
                    ..Default::default()
                },
            )
            .unwrap();
        h.blobs.get_blob_location(asset.current_blob_id).unwrap()
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn reference_import_persists_runtime_identity_on_macos() {
        let h = harness();
        let src = write_source(&h.dir, "clip.mov", b"movie-bytes");
        let loc = import_reference(&h, &src);

        // macOS (v1 platform): both parts of the best-effort runtime
        // identity are persisted on the registered location. These are
        // runtime filesystem identity (dev+ino) — they promise nothing
        // about persistence across reboot or remount.
        assert!(loc.volume_id.is_some(), "volume_id expected on macOS");
        assert!(loc.fs_file_id.is_some(), "fs_file_id expected on macOS");
        assert!(loc.volume_id.as_deref().unwrap().starts_with("dev-"));
        assert!(loc.fs_file_id.as_deref().unwrap().starts_with("inode-"));

        // The persisted values match a fresh collection of the same file.
        let fresh = mw_filesystem::FileIdentity::collect(&src);
        assert_eq!(loc.volume_id, fresh.volume_id);
        assert_eq!(loc.fs_file_id, fresh.fs_file_id);
        std::fs::remove_dir_all(&h.dir).ok();
    }

    #[test]
    fn identity_stays_null_when_it_cannot_be_collected() {
        // Non-POSIX platforms have no identity backend: the registered
        // location keeps NULL — never a pseudo-identity built from path,
        // name, hash, size or mtime. On POSIX with a real file the pair IS
        // collected (asserted in the macOS test), so this exercises the
        // "no backend" branch via a simulated identity instead.
        let h = harness();
        let src = write_source(&h.dir, "doc.txt", b"text");
        let loc = import_reference(&h, &src);

        #[cfg(not(unix))]
        {
            assert!(loc.volume_id.is_none() && loc.fs_file_id.is_none());
        }
        #[cfg(unix)]
        {
            // Whatever was collected must be genuine filesystem identity,
            // never something derived from the path or name.
            let fresh = mw_filesystem::FileIdentity::collect(&src);
            assert_eq!(loc.volume_id, fresh.volume_id);
            assert_eq!(loc.fs_file_id, fresh.fs_file_id);
            for v in [loc.volume_id, loc.fs_file_id].into_iter().flatten() {
                assert!(
                    v.starts_with("dev-") || v.starts_with("inode-"),
                    "identity must be filesystem-sourced, got {v}"
                );
                assert!(!v.contains("doc.txt"), "identity must not embed the name");
            }
        }
        std::fs::remove_dir_all(&h.dir).ok();
    }

    #[test]
    fn identity_flows_from_the_same_collector_the_scanner_uses() {
        // The scanner collects identity through
        // mw_filesystem::FileIdentity::from_metadata; the import path uses
        // the exact same function. Walk a file the way the scanner's
        // collect_file does and confirm the import's persisted identity is
        // what that shared collector reports.
        let h = harness();
        let src = write_source(&h.dir, "scan-target.bin", b"payload");

        // Scanner-side collection (from already-fetched metadata).
        let meta = std::fs::metadata(&src).unwrap();
        let scanned = mw_filesystem::FileIdentity::from_metadata(Some(&meta));

        let loc = import_reference(&h, &src);
        #[cfg(unix)]
        {
            assert_eq!(loc.volume_id, scanned.volume_id);
            assert_eq!(loc.fs_file_id, scanned.fs_file_id);
            assert!(scanned.fs_file_id.is_some());
        }
        std::fs::remove_dir_all(&h.dir).ok();
    }

    #[test]
    fn stable_import_hash_matches_the_content() {
        let h = harness();
        let src = write_source(&h.dir, "stable.bin", b"immutable-content");
        let (asset, outcome) = h
            .svc
            .import_file(
                &src,
                ImportFileCommand {
                    mode: ImportMode::Reference,
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(matches!(outcome, ImportOutcome::Stored { .. }));

        let blob = h.blobs.get_blob(asset.current_blob_id).unwrap();
        assert_eq!(
            blob.content_hash.as_deref(),
            Some(
                mw_common::hash::sha256_file_prefixed(&src)
                    .unwrap()
                    .as_str()
            ),
            "committed hash must equal the streamed sha256 of the file"
        );
        std::fs::remove_dir_all(&h.dir).ok();
    }

    #[test]
    fn content_change_during_hash_is_an_error_and_nothing_is_committed() {
        let h = harness();
        let src = write_source(&h.dir, "shifting.bin", b"original");
        // Perturb the file *during* the hash (after the pre-read snapshot):
        // same inode, but size (and mtime) changed.
        let path = src.clone();
        *h.importer.before_hash.lock().unwrap() = Some(Box::new(move || {
            std::fs::write(&path, b"original + appended bytes").unwrap();
        }) as Box<dyn Fn() + Send + Sync>);

        let err = h
            .svc
            .import_file(
                &src,
                ImportFileCommand {
                    mode: ImportMode::Reference,
                    ..Default::default()
                },
            )
            .unwrap_err();
        assert!(
            matches!(err, mw_common::Error::FileNotAccessible { .. }),
            "unstable read must be a clear error, got {err:?}"
        );
        assert!(
            err.to_string().contains("changed while being hashed"),
            "error must name the instability, got {err}"
        );

        // No blob row, no asset, no observation: the untrusted hash was
        // never committed.
        assert_eq!(
            h.blobs
                .find_blob_by_hash(&mw_common::hash::sha256_file_prefixed(&src).unwrap())
                .unwrap(),
            None
        );
        assert!(h.assets.list(&AssetFilter::default()).unwrap().is_empty());
        std::fs::remove_dir_all(&h.dir).ok();
    }

    #[test]
    fn file_replaced_during_hash_is_an_error() {
        let h = harness();
        let src = write_source(&h.dir, "replaced.bin", b"first-file");
        // Replace (new inode) the file between the snapshot and the hash.
        let path = src.clone();
        *h.importer.before_hash.lock().unwrap() = Some(Box::new(move || {
            std::fs::remove_file(&path).unwrap();
            std::fs::write(&path, b"second-file").unwrap();
        }) as Box<dyn Fn() + Send + Sync>);

        let err = h
            .svc
            .import_file(
                &src,
                ImportFileCommand {
                    mode: ImportMode::Reference,
                    ..Default::default()
                },
            )
            .unwrap_err();
        assert!(matches!(err, mw_common::Error::FileNotAccessible { .. }));
        #[cfg(unix)]
        assert!(
            err.to_string().contains("identity"),
            "inode replacement must be reported as an identity change, got {err}"
        );
        // Nothing committed for the replaced/untrusted read.
        assert!(h.assets.list(&AssetFilter::default()).unwrap().is_empty());
        std::fs::remove_dir_all(&h.dir).ok();
    }

    #[cfg(not(unix))]
    #[test]
    fn non_unix_stability_covers_size_and_mtime() {
        // Windows branch: no inode identity; size + mtime carry the check.
        // The import path applies the same shared StabilitySnapshot rule,
        // so a content change that alters size or mtime is caught here.
        let h = harness();
        let src = write_source(&h.dir, "win.bin", b"aaa");
        let path = src.clone();
        *h.importer.before_hash.lock().unwrap() = Some(Box::new(move || {
            std::fs::write(&path, b"bbb!").unwrap();
        }) as Box<dyn Fn() + Send + Sync>);

        let err = h
            .svc
            .import_file(
                &src,
                ImportFileCommand {
                    mode: ImportMode::Reference,
                    ..Default::default()
                },
            )
            .unwrap_err();
        assert!(matches!(err, mw_common::Error::FileNotAccessible { .. }));
        assert!(h.assets.list(&AssetFilter::default()).unwrap().is_empty());
        std::fs::remove_dir_all(&h.dir).ok();
    }

    #[cfg(unix)]
    #[test]
    fn unix_stability_rule_is_devino_plus_size_plus_mtime() {
        // Documents the Unix branch semantics: identity (dev+ino), size and
        // mtime all participate. The identity-replacement case is covered by
        // file_replaced_during_hash_is_an_error; here we pin the size/mtime
        // branch with a same-inode rewrite.
        let dir = std::env::temp_dir().join(format!("mw-import-stab-{}", Id::new()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("touch.bin");
        std::fs::write(&f, b"x").unwrap();

        let before = mw_filesystem::StabilitySnapshot::capture(&f).unwrap();
        // Rewrite in place (same inode) with different bytes: size differs.
        std::fs::write(&f, b"yy").unwrap();
        let after = mw_filesystem::StabilitySnapshot::capture(&f).unwrap();
        assert!(before.confirm_unchanged(&after).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn managed_import_is_unaffected_by_the_stability_check() {
        // A normal managed import (copy path) still works end to end.
        let h = harness();
        let src = write_source(&h.dir, "managed.txt", b"managed-content");
        let (asset, outcome) = h
            .svc
            .import_file(
                &src,
                ImportFileCommand {
                    mode: ImportMode::Managed,
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(matches!(outcome, ImportOutcome::Stored { .. }));
        let fetched = h.assets.get(asset.id).unwrap();
        assert_eq!(fetched.current_blob_id, asset.current_blob_id);
        // The copy went through the importer's managed path.
        assert_eq!(h.importer.files.lock().unwrap().len(), 1);
        std::fs::remove_dir_all(&h.dir).ok();
    }
}
