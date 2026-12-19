//! Meow Desktop UI skeleton entry point.
//!
//! This binary only validates the GPUI layout and interactions with mock data.

mod app;
mod components;
mod mock;
mod state;
mod theme;

fn main() {
    app::run();
}
