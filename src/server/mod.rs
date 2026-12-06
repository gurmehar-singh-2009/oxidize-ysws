//! Server-only subsystems. Compiled out entirely of the WASM bundle.

pub mod api;

#[cfg(feature = "ssr")]
pub mod auth;

#[cfg(feature = "ssr")]
pub mod auth_routes;

#[cfg(feature = "ssr")]
pub mod hackatime;

#[cfg(feature = "ssr")]
pub mod remote;

#[cfg(feature = "ssr")]
pub mod store;
