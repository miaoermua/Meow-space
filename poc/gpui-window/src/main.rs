//! Meow — GPUI desktop entry point.
//!
//! Wires the real window skeleton: Core smoke check → settings global →
//! theme resolution → sidebar / topbar / browser / inspector layout, with
//! the system light/dark appearance observed for the whole window lifetime.
//!
//! Run: cargo run  (from poc/gpui-window)
//! Data lives in ./poc-data/ (db + blob store), separate from the apps.

mod adapter;
mod app_state;
mod format;
mod icons;
mod main_loop;
mod scanner;
mod settings;
mod settings_view;
mod theme;
mod tokens;
mod views;
mod widgets;

use gpui::{App, Bounds, TaskExt, WindowBounds, WindowOptions, px, size};
use gpui_platform::application;
use mw_common::Id;
use mw_core::Core;

fn main() {
    mw_common::logging::init(true);

    let db_dir = std::path::PathBuf::from("poc-data");
    std::fs::create_dir_all(&db_dir).expect("cannot create poc-data");
    let core = Core::open(db_dir.join("poc.db"), db_dir.join("blobs"))
        .expect("failed to open Core (db + storage)");
    core.health().expect("Core health check failed");

    // Smoke: prove the GUI process can read+write through Core before the
    // window even opens (the seeded asset appears in the grid on first
    // render — "第一眼看到素材").
    let smoke_blob = Id::new();
    core.write_blob(smoke_blob, b"meow-gpui-smoke")
        .expect("Core write_blob failed in GUI process");
    let smoke = core
        .create_asset(mw_core::CreateAssetCommand {
            name: format!("poc-smoke-{}", Id::new()),
            mime_type: "text/plain".into(),
            blob_id: smoke_blob,
        })
        .expect("Core create_asset failed in GUI process");
    println!("Core smoke ok: asset {} created", smoke.id);

    // Desktop background worker: own thread + own tokio runtime, so scans
    // and blob tasks never depend on the server and never block the UI.
    // Crash recovery first: rows left running by a previous process.
    let core = std::sync::Arc::new(core);
    let worker = scanner::spawn_desktop_worker(&core);
    let recovered = worker.recover();
    if recovered > 0 {
        println!("task recovery re-queued {} stale running tasks", recovered);
    }

    application().run(move |cx: &mut App| {
        // 1180×760, centered: enough room for sidebar + browser + inspector
        // without hitting the responsive collapse breakpoints (§7.8).
        let bounds = Bounds::centered(None, size(px(1180.), px(760.0)), cx);
        let root = main_loop::build_app((*core).clone(), worker.clone(), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                // Native macOS titlebar: no titlebar override here.
                ..Default::default()
            },
            move |window, cx| {
                // Track system light/dark for the whole window lifetime.
                // Detached: live as long as the window does.
                let state = root.read(cx).state.clone();
                app_state::observe_appearance(&state, window, cx).detach();
                root.clone()
            },
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
