//! Library surface of the Meow HTTP server.
//!
//! Exposing the router as a library target lets integration tests drive the
//! real axum app (tower `oneshot`) without binding a socket, while the
//! `mw-server` binary stays a thin runtime wrapper.

pub mod api;
pub mod config;
pub mod worker;
