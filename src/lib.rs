// The home page's view tree is deeply nested; in release builds rustc's query
// depth limit is exceeded while laying out the generated `view!` types. The
// compiler's own suggested fix is to raise the recursion limit.
#![recursion_limit = "512"]

pub mod app;
pub mod models;
pub mod pages;
pub mod server;
pub mod validation;

#[cfg(feature = "hydrate")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn hydrate() {
    use crate::app::*;
    console_error_panic_hook::set_once();
    leptos::mount::hydrate_body(App);
}
