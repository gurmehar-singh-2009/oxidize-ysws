//! Signed-in identity for the dashboard, backed by Hack Club Auth.
//!
//! The session lives in an httpOnly cookie set by the server, so the browser
//! cannot read or forge it. This module only asks the server who is signed in
//! (`current_user`) and exposes that as a reactive signal.
//!
//! Hydration note: `current` starts as `None` on *both* the server and the
//! client. The server can't know the session during the initial render, so it
//! renders the signed-out gate; the client starts from the same state (so the
//! first hydration pass matches exactly) and then calls `current_user` to swap
//! in the real identity if one is present. Never branch the initial render on
//! anything that differs between SSR and hydration — that caused an "expected a
//! text node" hydration panic before.

use crate::models::Identity;
use crate::server::api::current_user;
use leptos::prelude::*;
use leptos::task::spawn_local;

/// Reactive identity signal shared across the dashboard.
#[derive(Clone, Copy)]
pub struct IdentityStore {
    /// `None` until resolved, then `None` (signed out) or `Some` (signed in).
    pub current: RwSignal<Option<Identity>>,
    /// `true` once the server has been asked at least once. For post-hydration
    /// UI only — never used to branch the first render.
    pub resolved: RwSignal<bool>,
}

impl IdentityStore {
    /// Create the store. On the client this kicks off the first `current_user`
    /// fetch; on the server it does nothing, leaving `current = None` so the
    /// rendered HTML matches what the client hydrates.
    pub fn load() -> Self {
        let store = Self {
            current: RwSignal::new(None),
            resolved: RwSignal::new(false),
        };
        #[cfg(feature = "hydrate")]
        store.refresh();
        store
    }

    /// Re-read the session from the server.
    pub fn refresh(&self) {
        let current = self.current;
        let resolved = self.resolved;
        spawn_local(async move {
            match current_user().await {
                Ok(who) => current.set(who),
                // A failed call is treated as "not signed in" so the UI shows
                // the sign-in button rather than hanging on a spinner.
                Err(_) => current.set(None),
            }
            resolved.set(true);
        });
    }

    /// Navigate to the HCA login flow. A full navigation is required because
    /// the round trip ends in a redirect with a Set-Cookie header.
    pub fn sign_in(&self) {
        #[cfg(feature = "hydrate")]
        {
            navigate("/auth/login");
        }
    }

    /// Clear the session and reload.
    pub fn sign_out(&self) {
        #[cfg(feature = "hydrate")]
        {
            let current = self.current;
            let resolved = self.resolved;
            spawn_local(async move {
                use gloo_net::http::Request;
                let _ = Request::post("/auth/logout").send().await;
                current.set(None);
                resolved.set(true);
                navigate("/dashboard");
            });
        }
        #[cfg(not(feature = "hydrate"))]
        {
            self.current.set(None);
        }
    }
}

/// Full-page navigation by setting the document location. Uses `gloo-utils`
/// (already in the tree) so this needs no direct `web-sys` dependency.
#[cfg(feature = "hydrate")]
fn navigate(href: &str) {
    let _ = gloo_utils::window().location().set_href(href);
}

/// Provide the identity store to the component tree.
pub fn provide_identity() -> IdentityStore {
    let store = IdentityStore::load();
    provide_context(store);
    store
}

/// Fetch the identity store from context.
pub fn use_identity() -> IdentityStore {
    expect_context::<IdentityStore>()
}
