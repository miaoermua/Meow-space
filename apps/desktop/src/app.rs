//! Desktop application bootstrap. Opens a Core rooted at `data/desktop/`,
//! creates a demo asset, reads it back, prints results.

use mw_common::Id;
use mw_core::{Core, CreateAssetCommand, ListAssetsQuery};

/// Run the round-1 demo flow. Returns `Err` if the Core chain fails.
pub fn run() -> mw_common::Result<()> {
    let data_dir = std::path::Path::new("data/desktop");
    let core = Core::open(data_dir.join("media-workspace.db"), data_dir.join("blobs"))?;

    core.health()?;

    // Create a demo blob + asset through the Core chain.
    let blob_id = Id::new();
    core.write_blob(blob_id, b"desktop demo payload")?;
    let asset = core.create_asset(CreateAssetCommand {
        name: "desktop-demo.png".into(),
        mime_type: "image/png".into(),
        blob_id,
    })?;
    tracing::info!(asset_id = %asset.id, name = %asset.name, "created demo asset");

    // Query it back to prove persistence works.
    let fetched = core.get_asset(asset.id)?;
    println!("Created asset : {} ({})", fetched.name, fetched.mime_type);
    println!("Asset id      : {}", fetched.id);
    println!("Version       : {}", fetched.latest_version);

    let all = core.list_assets(&ListAssetsQuery::default())?;
    println!("Assets in db  : {}", all.len());

    println!("Desktop demo finished OK.");
    Ok(())
}
