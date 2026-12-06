// The server binary monomorphizes the same deeply nested view tree as the lib,
// so it needs the same raised recursion limit for release builds.
#![recursion_limit = "512"]

#[cfg(feature = "ssr")]
#[tokio::main]
async fn main() {
    use axum::Router;
    use leptos::logging::log;
    use leptos::prelude::*;
    use leptos_axum::{generate_route_list, LeptosRoutes};
    use oxidize::app::*;
    use oxidize::server::auth::HcaConfig;

    // Load secrets from `.env` (if present) before anything reads the
    // environment. `dotenvy` never overrides variables already set in the real
    // environment, so production/systemd values always win. A missing `.env` is
    // fine — it just means everything comes from the environment.
    match dotenvy::dotenv() {
        Ok(path) => log!("loaded environment from {}", path.display()),
        Err(_) => log!("no .env file found; using the process environment"),
    }

    let conf = get_configuration(None).unwrap();
    let addr = conf.leptos_options.site_addr;
    let leptos_options = conf.leptos_options;
    // Generate the list of routes in your Leptos App
    let routes = generate_route_list(App);

    // Hack Club Auth routes live outside the Leptos router: the login flow is
    // a redirect + Set-Cookie round trip, which a server function can't do.
    let auth_config = HcaConfig::from_env();
    if auth_config.is_none() {
        log!("Hack Club Auth is not configured (HCA_CLIENT_ID/HCA_CLIENT_SECRET/HCA_REDIRECT_URI)");
    }
    let auth_routes = oxidize::server::auth_routes::router(auth_config);

    let leptos_router = Router::new()
        .leptos_routes(&leptos_options, routes, {
            let leptos_options = leptos_options.clone();
            move || shell(leptos_options.clone())
        })
        .fallback(leptos_axum::file_and_error_handler(shell))
        .with_state(leptos_options);

    // The auth routes carry their own state, so they are merged in after the
    // Leptos router has been given its `LeptosOptions` state.
    let app = leptos_router
        .merge(auth_routes)
        // Cap request bodies globally. Server functions are the only large
        // input, and 1 MiB is far above any legitimate project payload (the
        // store also caps field sizes). This stops oversized bodies from being
        // buffered at all. Normal HTML/form traffic is far smaller.
        .layer(axum::extract::DefaultBodyLimit::max(1024 * 1024));

    // run our app with hyper
    // `axum::Server` is a re-export of `hyper::Server`
    log!("listening on http://{}", &addr);
    let listener = tokio::net::TcpListener::bind(&addr).await.unwrap();
    axum::serve(listener, app.into_make_service())
        .await
        .unwrap();
}

#[cfg(not(feature = "ssr"))]
pub fn main() {
    // no client-side main function
    // unless we want this to work with e.g., Trunk for pure client-side testing
    // see lib.rs for hydration function instead
}
