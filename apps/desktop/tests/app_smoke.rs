//! Smoke test replicating the desktop demo flow (headless), guarding the
//! same Core call chain the binary exercises on startup.

#[test]
fn app_flow_completes() {
    let dir = std::env::temp_dir().join(format!("mw-desktop-test-{}", mw_common::Id::new()));
    let core = mw_core::Core::open(dir.join("db.sqlite"), dir.join("blobs")).unwrap();
    core.health().unwrap();

    let blob = mw_common::Id::new();
    core.write_blob(blob, b"payload").unwrap();
    let asset = core
        .create_asset(mw_core::CreateAssetCommand {
            name: "desktop-smoke.png".into(),
            mime_type: "image/png".into(),
            blob_id: blob,
        })
        .unwrap();
    let fetched = core.get_asset(asset.id).unwrap();
    assert_eq!(fetched.name, "desktop-smoke.png");

    std::fs::remove_dir_all(&dir).ok();
}
