//! Round-2 acceptance: the user's stated final bar.
//!
//! "Meow 能够通过 Rust Core 将一个真实文件以 Reference 或 Managed 模式导入
//! SQLite，并正确建立 Asset、Blob、AssetVersion、StorageLocation 关系；
//! 重复文件能够识别，外部文件变化能够检测，原始文件不会被修改。"

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use mw_common::Id;
use mw_core::{Core, ImportFileCommand, ImportMode};
use mw_database::{BlobRepository, ReferenceObservationRepository};

fn unique_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("mw-accept-{tag}-{}", Id::new()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn core_in(dir: &Path) -> Core {
    Core::open(dir.join("mw.db"), dir.join("blobs")).unwrap()
}

fn write_source(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

/// The full four-table relationship chain must exist for a managed import.
#[test]
fn managed_import_builds_the_full_relationship_chain() {
    let dir = unique_dir("managed-chain");
    let core = core_in(&dir);
    let src = write_source(&dir, "photo.jpg", b"jpeg-please");

    let (asset, outcome) = core
        .import_file(
            &src,
            ImportFileCommand {
                mode: ImportMode::Managed,
                ..Default::default()
            },
        )
        .unwrap();
    assert!(matches!(outcome, mw_core::ImportOutcome::Stored { .. }));

    // Asset exists, version 1.
    let fetched = core.get_asset(asset.id).unwrap();
    assert_eq!(fetched.latest_version, 1);
    assert_eq!(fetched.mime_type, "image/jpeg");

    // Blob row exists with the right hash and size.
    let blob = core.blobs().get_blob(asset.current_blob_id).unwrap();
    assert_eq!(blob.size_bytes, b"jpeg-please".len() as u64);
    assert_eq!(
        blob.content_hash.as_deref(),
        Some(mw_common::hash::sha256_prefixed(b"jpeg-please").as_str())
    );

    // StorageLocation row exists and is managed mode.
    let location = core
        .blobs()
        .get_blob_location(asset.current_blob_id)
        .unwrap();
    assert_eq!(location.mode, mw_domain::StorageMode::Managed);

    // AssetVersion row exists (v1 → blob).
    let versions = core.versions().list_versions(asset.id).unwrap();
    assert_eq!(versions.len(), 1);
    assert_eq!(versions[0].version, 1);
    assert_eq!(versions[0].blob_id, asset.current_blob_id);
    assert_eq!(versions[0].size_bytes, b"jpeg-please".len() as u64);

    // The original file was not touched.
    assert_eq!(std::fs::read(&src).unwrap(), b"jpeg-please");

    std::fs::remove_dir_all(&dir).ok();
}

/// Reference import records the external path, never copies, and the original
/// stays byte-identical.
#[test]
fn reference_import_records_path_and_never_copies() {
    let dir = unique_dir("reference");
    let core = core_in(&dir);
    let src = write_source(&dir, "movie.mkv", b"reference-bytes");
    let before = std::fs::metadata(&src).unwrap().modified().unwrap();

    let (asset, outcome) = core
        .import_file(
            &src,
            ImportFileCommand {
                mode: ImportMode::Reference,
                ..Default::default()
            },
        )
        .unwrap();
    assert!(matches!(outcome, mw_core::ImportOutcome::Stored { .. }));

    // Location points at the external path and is reference mode.
    let location = core
        .blobs()
        .get_blob_location(asset.current_blob_id)
        .unwrap();
    assert_eq!(location.mode, mw_domain::StorageMode::Reference);
    assert_eq!(Path::new(&location.path), src.as_path());

    // No blob file was copied into the managed store for this content.
    let hash = mw_common::hash::sha256_prefixed(b"reference-bytes");
    let hex = hash.strip_prefix("sha256:").unwrap();
    let managed_copy = dir
        .join("blobs/blobs")
        .join(&hex[0..2])
        .join(&hex[2..4])
        .join(hex);
    assert!(
        !managed_copy.exists(),
        "reference import must not copy bytes into managed storage"
    );

    // The scanner fingerprint was recorded (size + mtime).
    let observations = core.blobs().list_observations().unwrap();
    assert_eq!(observations.len(), 1);
    assert_eq!(observations[0].size_bytes, b"reference-bytes".len() as u64);
    assert_eq!(
        observations[0].modified_at.inner().timestamp(),
        before
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64
    );

    // Original untouched, byte-for-byte and mtime.
    assert_eq!(std::fs::read(&src).unwrap(), b"reference-bytes");
    assert_eq!(std::fs::metadata(&src).unwrap().modified().unwrap(), before);

    std::fs::remove_dir_all(&dir).ok();
}

/// Same content at different paths dedups to one blob; same name with
/// different content becomes two blobs and two assets.
#[test]
fn dedup_follows_content_never_name() {
    let dir = unique_dir("dedup");
    let core = core_in(&dir);

    // Same bytes, different names and folders.
    let sub = dir.join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    let a = write_source(&dir, "one.png", b"shared-content");
    let b = write_source(&sub, "two.png", b"shared-content");

    let (asset_a, out_a) = core.import_file(&a, ImportFileCommand::default()).unwrap();
    let (asset_b, out_b) = core.import_file(&b, ImportFileCommand::default()).unwrap();
    assert!(matches!(out_a, mw_core::ImportOutcome::Stored { .. }));
    assert!(matches!(out_b, mw_core::ImportOutcome::Deduplicated { .. }));
    assert_eq!(asset_a.current_blob_id, asset_b.current_blob_id);
    assert_ne!(asset_a.id, asset_b.id);

    // Same name in different folders, different content: two assets, two
    // blobs — the display name never decides identity.
    let folder_one = dir.join("folder-one");
    let folder_two = dir.join("folder-two");
    std::fs::create_dir_all(&folder_one).unwrap();
    std::fs::create_dir_all(&folder_two).unwrap();
    let c1 = write_source(&folder_one, "same-name.bin", b"content-one");
    let c2 = write_source(&folder_two, "same-name.bin", b"content-two");
    let (asset1, _) = core.import_file(&c1, ImportFileCommand::default()).unwrap();
    let (asset2, _) = core.import_file(&c2, ImportFileCommand::default()).unwrap();
    assert_ne!(asset1.current_blob_id, asset2.current_blob_id);
    assert_ne!(asset1.id, asset2.id);
    assert_eq!(asset1.name, asset2.name);

    std::fs::remove_dir_all(&dir).ok();
}

/// Modifying an already-imported reference file changes its fingerprint, so a
/// re-scan can detect it — without Meow ever touching the file.
#[test]
fn reference_modification_is_detectable_via_fingerprint() {
    let dir = unique_dir("ref-change");
    let core = core_in(&dir);
    let src = write_source(&dir, "doc.txt", b"version one");

    let (asset, _) = core
        .import_file(
            &src,
            ImportFileCommand {
                mode: ImportMode::Reference,
                ..Default::default()
            },
        )
        .unwrap();
    let location = core
        .blobs()
        .get_blob_location(asset.current_blob_id)
        .unwrap();
    let recorded = core
        .blobs()
        .get_observation(location.id)
        .unwrap()
        .expect("reference import records an observation");

    // User edits the file behind Meow's back.
    std::fs::write(&src, b"version two, now longer").unwrap();

    // Fresh stat: same path, different size → fingerprint mismatch → the
    // scanner must re-hash rather than trust the old observation.
    let probed = mw_filesystem::inspect_path(&src);
    let present = match probed {
        mw_filesystem::Probed::Present(p) => p,
        other => panic!("edited file must still be present, got {other:?}"),
    };
    assert!(!recorded.likely_unchanged(
        present.len(),
        mw_common::DateTime::from_system_time(present.modified().unwrap()).unwrap()
    ));

    // Meow never wrote to the file: content is exactly what the user wrote.
    assert_eq!(std::fs::read(&src).unwrap(), b"version two, now longer");

    std::fs::remove_dir_all(&dir).ok();
}

/// A moved reference file reports absence (not an I/O error) and the asset
/// row survives — 失联不等于删除.
#[test]
fn moved_reference_file_is_absent_not_deleted() {
    let dir = unique_dir("ref-move");
    let core = core_in(&dir);
    let src = write_source(&dir, "moving.txt", b"will-move");

    let (asset, _) = core
        .import_file(
            &src,
            ImportFileCommand {
                mode: ImportMode::Reference,
                ..Default::default()
            },
        )
        .unwrap();

    // User moves the file.
    let moved_to = dir.join("elsewhere.txt");
    std::fs::rename(&src, &moved_to).unwrap();

    // Probe at the recorded path: definite absence.
    let probed = mw_filesystem::inspect_path(&src);
    assert!(
        matches!(probed, mw_filesystem::Probed::Absent),
        "a moved file must read as Absent, got {probed:?}"
    );

    // The asset row is untouched — 失联 ≠ 删除.
    assert!(core.get_asset(asset.id).is_ok());

    std::fs::remove_dir_all(&dir).ok();
}

/// A directory or an unreadable path must produce a *distinct* error, never a
/// silent "absent".
#[test]
fn inaccessible_and_directory_sources_are_distinct_errors() {
    let dir = unique_dir("errors");
    let core = core_in(&dir);

    // Directory where a file was expected.
    let as_dir = dir.join("i-am-a-dir");
    std::fs::create_dir_all(&as_dir).unwrap();
    let err = core
        .import_file(&as_dir, ImportFileCommand::default())
        .unwrap_err();
    assert!(matches!(err, mw_common::Error::FileNotAccessible { .. }));
    assert!(err.to_string().contains("directory"));

    // Definite absence.
    let ghost = dir.join("ghost.bin");
    let err = core
        .import_file(&ghost, ImportFileCommand::default())
        .unwrap_err();
    assert!(
        matches!(
            err,
            mw_common::Error::NotFound { .. } | mw_common::Error::FileNotAccessible { .. }
        ),
        "got: {err}"
    );

    // Permission denied (unix only) is its own variant, not absence.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let locked = write_source(&dir, "locked.bin", b"secret");
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
        // Restore no matter what, so cleanup works.
        let restore = || {
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o644)).unwrap();
        };
        let result = core.import_file(&locked, ImportFileCommand::default());
        restore();
        // Running as root would still read the file; only assert when denied.
        if let Err(err) = result {
            assert!(
                matches!(
                    err,
                    mw_common::Error::PermissionDenied { .. }
                        | mw_common::Error::FileNotAccessible { .. }
                ),
                "got: {err}"
            );
        }
    }

    std::fs::remove_dir_all(&dir).ok();
}

/// Repeat imports are idempotent: the second import of an unchanged file
/// dedups rather than duplicating storage.
#[test]
fn repeated_reference_import_is_idempotent() {
    let dir = unique_dir("ref-idem");
    let core = core_in(&dir);
    let src = write_source(&dir, "keep.txt", b"stable");

    let (a, out_a) = core
        .import_file(
            &src,
            ImportFileCommand {
                mode: ImportMode::Reference,
                ..Default::default()
            },
        )
        .unwrap();
    let (b, out_b) = core
        .import_file(
            &src,
            ImportFileCommand {
                mode: ImportMode::Reference,
                ..Default::default()
            },
        )
        .unwrap();

    assert!(matches!(out_a, mw_core::ImportOutcome::Stored { .. }));
    assert!(matches!(out_b, mw_core::ImportOutcome::Deduplicated { .. }));
    assert_eq!(a.current_blob_id, b.current_blob_id);
    // One location, one observation — the upsert keyed on (mode, path) worked.
    let location = core.blobs().get_blob_location(a.current_blob_id).unwrap();
    assert_eq!(core.blobs().list_observations().unwrap().len(), 1);
    assert_eq!(location.path, src.to_string_lossy());

    std::fs::remove_dir_all(&dir).ok();
}

/// Storage self-check after a mixed workload: every published blob is either
/// referenced or reported, no half files.
#[test]
fn storage_scan_reports_no_orphans_after_imports() {
    let dir = unique_dir("scan");
    let core = core_in(&dir);
    let a = write_source(&dir, "a.png", b"alpha");
    let b = write_source(&dir, "b.png", b"beta");
    core.import_file(&a, ImportFileCommand::default()).unwrap();
    core.import_file(&b, ImportFileCommand::default()).unwrap();

    // Both blobs referenced by their assets.
    let mut referenced = HashSet::new();
    for asset in core.list_assets(&Default::default()).unwrap() {
        let blob = core.blobs().get_blob(asset.current_blob_id).unwrap();
        referenced.insert(blob.content_hash.unwrap());
    }
    let scan = mw_storage::scan_storage(&dir.join("blobs"), &referenced).unwrap();
    let (referenced_count, orphans, missing) = scan.summary();
    assert_eq!((referenced_count, orphans, missing), (2, 0, 0));

    std::fs::remove_dir_all(&dir).ok();
}
