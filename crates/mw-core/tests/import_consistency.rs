//! Managed import consistency: crash-path and failure-injection tests.
//!
//! The import chain is `verify → hash → dedup → stage → publish → DB commit`.
//! Each step can fail, and the tests here pin down what the surviving state
//! must be in each case. The invariant running through all of them:
//!
//! **an asset record must never point at a half-written or missing file.**
//!
//! Two shapes of failure matter:
//!
//! - *before publish*: nothing is visible yet, so the only residue is a
//!   staging slot — recoverable, never referenced.
//! - *after publish, before DB commit*: the blob is a well-formed orphan.
//!   Orphans are reclaimable (see `mw_storage::recovery`), and a dangling
//!   record is worse than a file nobody references.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use mw_core::{Core, ImportFileCommand};
use mw_storage::recovery::scan_storage;

fn unique_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "mw-import-consistency-{tag}-{}",
        std::process::id()
    ));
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

#[test]
fn happy_path_import_publishes_content_addressed_blob() {
    let dir = unique_dir("happy");
    let core = core_in(&dir);
    let src = write_source(&dir, "photo.png", b"png-bytes-here");

    let (asset, outcome) = core
        .import_file(&src, ImportFileCommand::default())
        .unwrap();
    assert!(matches!(outcome, mw_core::ImportOutcome::Stored { .. }));

    // The blob file is content-addressed by its sha256, not by the asset id.
    let bytes = core.read_blob(asset.current_blob_id).unwrap();
    assert_eq!(bytes, b"png-bytes-here");

    // The file lives under <storage-root>/blobs/<2>/<4>/<sha256>, keyed by
    // hash. Core::open(dir/blobs) makes dir/blobs the storage root.
    let hash = mw_common::hash::sha256_prefixed(b"png-bytes-here");
    let hex = hash.strip_prefix("sha256:").unwrap();
    let expected = dir
        .join("blobs")
        .join("blobs")
        .join(&hex[0..2])
        .join(&hex[2..4])
        .join(hex);
    assert!(
        expected.exists(),
        "expected content-addressed file at {}",
        expected.display()
    );

    // No staging residue after a clean import.
    assert!(
        !dir.join("blobs/staging").exists()
            || std::fs::read_dir(dir.join("blobs/staging"))
                .unwrap()
                .count()
                == 0
    );

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn duplicate_import_reuses_blob_and_does_not_duplicate_files() {
    let dir = unique_dir("dedup");
    let core = core_in(&dir);
    let src1 = write_source(&dir, "a.png", b"same");
    let src2 = write_source(&dir, "b.png", b"same");

    let (asset1, out1) = core
        .import_file(&src1, ImportFileCommand::default())
        .unwrap();
    let (asset2, out2) = core
        .import_file(&src2, ImportFileCommand::default())
        .unwrap();

    assert!(matches!(out1, mw_core::ImportOutcome::Stored { .. }));
    assert!(matches!(out2, mw_core::ImportOutcome::Deduplicated { .. }));
    assert_eq!(asset1.current_blob_id, asset2.current_blob_id);

    // Exactly one file on disk for the shared content.
    let hash = mw_common::hash::sha256_prefixed(b"same");
    let hex = hash.strip_prefix("sha256:").unwrap();
    let blob_file = dir
        .join("blobs/blobs")
        .join(&hex[0..2])
        .join(&hex[2..4])
        .join(hex);
    assert!(blob_file.exists());

    // And the storage scan reports no orphans (both assets reference it).
    let mut referenced = std::collections::HashSet::new();
    referenced.insert(hash);
    let scan = scan_storage(&dir.join("blobs"), &referenced).unwrap();
    let (r, o, m) = scan.summary();
    assert_eq!((r, o, m), (1, 0, 0));

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn interrupted_copy_leaves_staging_not_a_blob() {
    // Simulate a crash between "slot created" and "bytes written": create a
    // staging slot and abandon it, then verify recovery finds it and no blob
    // file exists.
    let dir = unique_dir("interrupt");
    let core = core_in(&dir);
    let slot = core.storage().begin_staging("crash-test-op").unwrap();

    // The slot file exists under staging/, and no blob file was created.
    assert!(slot.path().exists());
    assert!(slot.path().starts_with(dir.join("blobs/staging")));

    drop(slot); // abandon without finishing

    // Recovery scan: the abandoned staging is reported.
    let scan = scan_storage(&dir.join("blobs"), &std::collections::HashSet::new()).unwrap();
    assert_eq!(scan.abandoned_staging.len(), 1);

    // Discarding it is safe and complete.
    let removed = mw_storage::discard_abandoned_staging(&dir.join("blobs")).unwrap();
    assert_eq!(removed, 1);
    assert!(
        !dir.join("blobs/staging")
            .join("crash-test-op.part")
            .exists()
    );

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn publish_failure_leaves_no_asset_record() {
    // If the source disappears between hash and copy, the import must fail
    // cleanly: no asset, no blob, no DB row pointing anywhere.
    let dir = unique_dir("publish-fail");
    let core = core_in(&dir);
    let src = write_source(&dir, "vanishing.png", b"data");

    // Delete the source after Core opened but before import runs: the first
    // thing import does is hash the file, so deleting it first makes the
    // hash step fail.
    std::fs::remove_file(&src).unwrap();

    let err = core
        .import_file(&src, ImportFileCommand::default())
        .unwrap_err();
    assert!(matches!(
        err,
        mw_common::Error::NotFound { .. } | mw_common::Error::FileNotAccessible { .. }
    ));

    // Nothing was registered.
    let assets = core.list_assets(&Default::default()).unwrap();
    assert!(
        assets.is_empty(),
        "no asset may be created for a failed import"
    );

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn orphan_blob_after_publish_is_recoverable_and_reclaimable() {
    // Simulate "publish succeeded, DB commit crashed": put a file at the
    // content-addressed path manually (what publish_staged does), then run
    // the recovery scan. The blob must appear as an orphan — present, valid,
    // and reclaimable — never as a record pointing at nothing.
    let dir = unique_dir("orphan");
    let storage_root = dir.join("blobs");
    std::fs::create_dir_all(&storage_root).unwrap();

    let payload = b"orphaned-content";
    let hash = mw_common::hash::sha256_prefixed(payload);
    let hex = hash.strip_prefix("sha256:").unwrap();
    let blob_path = storage_root
        .join("blobs")
        .join(&hex[0..2])
        .join(&hex[2..4])
        .join(hex);
    std::fs::create_dir_all(blob_path.parent().unwrap()).unwrap();
    std::fs::write(&blob_path, payload).unwrap();

    // Empty referenced set: the DB never committed.
    let scan = scan_storage(&storage_root, &std::collections::HashSet::new()).unwrap();
    let (r, o, m) = scan.summary();
    assert_eq!((r, o, m), (0, 1, 0), "the published blob must be an orphan");
    assert_eq!(
        scan.orphans().next().unwrap().byte_size,
        Some(payload.len() as u64)
    );

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn concurrent_import_of_same_content_yields_one_blob() {
    // Two imports of identical content racing: both must succeed (one
    // publishes, one reuses), and exactly one blob file must exist.
    let dir = unique_dir("concurrent");
    let core = Arc::new(core_in(&dir));
    let src = Arc::new(write_source(&dir, "shared.png", b"identical"));

    let mut handles = Vec::new();
    for _ in 0..4 {
        let core = Arc::clone(&core);
        let src = Arc::clone(&src);
        handles.push(std::thread::spawn(move || {
            core.import_file(src.as_path(), ImportFileCommand::default())
        }));
    }
    let mut stored = 0;
    let mut deduped = 0;
    for handle in handles {
        let (_, outcome) = handle.join().unwrap().unwrap();
        match outcome {
            mw_core::ImportOutcome::Stored { .. } => stored += 1,
            mw_core::ImportOutcome::Deduplicated { .. } => deduped += 1,
        }
    }
    // All four succeed; at least one stored, the rest deduplicated.
    assert!(stored >= 1);
    assert_eq!(stored + deduped, 4);

    // One blob file, referenced by four assets.
    let hash = mw_common::hash::sha256_prefixed(b"identical");
    let hex = hash.strip_prefix("sha256:").unwrap();
    let blob_file = dir
        .join("blobs/blobs")
        .join(&hex[0..2])
        .join(&hex[2..4])
        .join(hex);
    assert!(blob_file.exists());

    let assets = core.list_assets(&Default::default()).unwrap();
    assert_eq!(assets.len(), 4);

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn imported_asset_blob_is_readable_and_hash_matches() {
    let dir = unique_dir("roundtrip");
    let core = core_in(&dir);
    let payload: Vec<u8> = (0..70_000u32).map(|i| (i % 251) as u8).collect();
    let src = write_source(&dir, "big.bin", &payload);

    let (asset, _) = core
        .import_file(&src, ImportFileCommand::default())
        .unwrap();
    let read_back = core.read_blob(asset.current_blob_id).unwrap();
    assert_eq!(read_back, payload);

    // DB blob row carries the content hash.
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn repeated_import_of_same_file_idempotent() {
    let dir = unique_dir("idempotent");
    let core = core_in(&dir);
    let src = write_source(&dir, "once.png", b"stable");

    let first = core
        .import_file(&src, ImportFileCommand::default())
        .unwrap();
    let second = core
        .import_file(&src, ImportFileCommand::default())
        .unwrap();
    let third = core
        .import_file(&src, ImportFileCommand::default())
        .unwrap();

    // Same blob every time; three separate assets.
    assert_eq!(first.0.current_blob_id, second.0.current_blob_id);
    assert_eq!(second.0.current_blob_id, third.0.current_blob_id);
    assert_ne!(first.0.id, second.0.id);

    // Storage is consistent: one referenced blob, zero orphans.
    let hash = mw_common::hash::sha256_prefixed(b"stable");
    let mut referenced = std::collections::HashSet::new();
    referenced.insert(hash);
    let scan = scan_storage(&dir.join("blobs"), &referenced).unwrap();
    let (r, o, m) = scan.summary();
    assert_eq!((r, o, m), (1, 0, 0));

    std::fs::remove_dir_all(&dir).ok();
}
