//! Minimal desktop entry point.
//!
//! Round 1 scope: no GPUI yet (POC pending). This binary boots the app,
//! drives one full Core call chain (create asset → query it back), prints
//! the result, and exits.
//!
//! Layer directories `views/ components/ state/ commands/` will be filled
//! when the GPUI POC lands; today everything routes through `app.rs`.

mod app;
mod commands;
mod components;
mod state;
mod views;

fn main() {
    mw_common::logging::init(true);
    if let Err(err) = app::run() {
        eprintln!("desktop error: {err}");
        std::process::exit(1);
    }
}
