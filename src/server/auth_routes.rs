//! Axum routes for Hack Club Auth (OIDC).
//!
//! - `GET /auth/login` -> set signed {state, nonce} cookie, redirect to HCA
//! - `GET /auth/callback` -> verify state, exchange code, verify ID token and
//!   set the session cookie
//! - `POST /auth/logout` -> clear the session cookie
//!
//! These are plain Axum handlers registered next to the Leptos routes in
//! `main.rs`, because a redirect + Set-Cookie flow does not fit a server
//! function.

use axum::{
    extract::State,
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Router,
};
use std::time::{SystemTime, UNIX_EPOCH};

use super::auth::{
    self, HcaConfig, OAuthState, SESSION_COOKIE, SESSION_TTL_SECS, STATE_COOKIE, STATE_TTL_SECS,
};

/// Shared state for the auth routes.
#[derive(Clone)]
pub struct AuthState {
    pub config: Option<HcaConfig>,
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Whether a cookie should carry `Secure`.
///
/// `Secure` cookies are *silently dropped* by the browser over plain HTTP, which
/// forces a re-login on every request. So we set `Secure` only when the request
/// really is HTTPS:
///
/// 1. `OXIDIZE_INSECURE_COOKIES` forces it off (explicit local HTTP).
/// 2. `X-Forwarded-Proto` from a TLS-terminating proxy decides (http/https).
/// 3. No proxy header: `localhost`/`127.0.0.1` is treated as HTTP (development),
///    anything else as HTTPS (a real deployment is expected to be behind TLS).
fn is_https(headers: &HeaderMap) -> bool {
    let insecure_override = std::env::var("OXIDIZE_INSECURE_COOKIES").is_ok();
    is_https_with(headers, insecure_override)
}

/// The pure decision, with the env override passed in so it's unit-testable
/// without mutating process-wide env vars.
fn is_https_with(headers: &HeaderMap, insecure_override: bool) -> bool {
    if insecure_override {
        return false;
    }
    if let Some(proto) = headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
    {
        return proto.eq_ignore_ascii_case("https");
    }
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    // Strip the port. For IPv6 the host is bracketed (`[::1]:3000`), so split on
    // the last colon only when the host isn't bracketed.
    let hostname = if host.starts_with('[') {
        host.split(']')
            .next()
            .map(|h| format!("{h}]"))
            .unwrap_or_default()
    } else {
        host.split(':').next().unwrap_or("").to_string()
    };
    !matches!(hostname.as_str(), "localhost" | "127.0.0.1" | "[::1]" | "")
}

fn secure_suffix(headers: &HeaderMap) -> &'static str {
    if is_https(headers) {
        "; Secure"
    } else {
        ""
    }
}

fn cookie(headers: &HeaderMap, name: &str, value: &str, max_age: i64) -> String {
    format!(
        "{name}={value}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age}{}",
        secure_suffix(headers)
    )
}

fn clear_cookie(headers: &HeaderMap, name: &str) -> String {
    format!(
        "{name}=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0{}",
        secure_suffix(headers)
    )
}

fn html_page(heading: &str, detail: &str) -> Response {
    let body = format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>{heading}</title>\
         <style>body{{font-family:system-ui,sans-serif;background:#232323;color:#fff;\
         text-align:center;margin-top:4rem;padding:0 1rem}}\
         a{{color:#ff7a33}}</style></head><body>\
         <h1>{heading}</h1><p>{detail}</p>\
         <p><a href=\"/dashboard\">Back to the dashboard</a></p></body></html>"
    );
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        body,
    )
        .into_response()
}

/// Escape text for interpolation into the small error pages.
fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// `GET /auth/login` — start the OAuth round trip.
async fn login(State(state): State<AuthState>, headers: HeaderMap) -> Response {
    let Some(cfg) = state.config.as_ref() else {
        return html_page(
            "Hack Club Auth isn't configured",
            "Set HCA_CLIENT_ID, HCA_CLIENT_SECRET and HCA_REDIRECT_URI, then restart the server. \
             See SETUP_TODO.md.",
        );
    };

    let oauth = OAuthState {
        state: random_token(),
        nonce: random_token(),
    };
    let signed_state = auth::encode_state(&cfg.session_secret, &oauth);
    let url = auth::authorize_url(cfg, &oauth);

    let mut res = (StatusCode::FOUND, [(header::LOCATION, url.as_str())]).into_response();
    res.headers_mut().append(
        header::SET_COOKIE,
        HeaderValue::from_str(&cookie(
            &headers,
            STATE_COOKIE,
            &signed_state,
            STATE_TTL_SECS,
        ))
        .unwrap_or_else(|_| HeaderValue::from_static("")),
    );
    res
}

/// `GET /auth/callback?code&state` — finish the round trip.
async fn callback(
    State(state): State<AuthState>,
    headers: HeaderMap,
    axum::extract::Query(params): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> Response {
    let Some(cfg) = state.config.as_ref() else {
        return html_page("Hack Club Auth isn't configured", "See SETUP_TODO.md.");
    };

    // HCA may report a failure directly (e.g. the user denied consent).
    if let Some(err) = params.get("error") {
        let detail = params
            .get("error_description")
            .map(|d| format!("{}: {}", esc(err), esc(d)))
            .unwrap_or_else(|| esc(err));
        return html_page("Sign-in was cancelled", &detail);
    }

    let Some(code) = params.get("code").filter(|c| !c.is_empty()) else {
        return html_page(
            "Login failed",
            "Hack Club Auth didn't send an authorization code.",
        );
    };
    let Some(returned_state) = params.get("state") else {
        return html_page("Login failed", "Missing OAuth state.");
    };

    // The returned state must match the signed cookie this browser was given.
    // The cookie holds the *signed* `{state, nonce}` blob, so decode it first
    // and compare the inner `state` — comparing the blob to the raw query
    // param directly can never match.
    let cookie_header = headers
        .get(header::COOKIE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    let Some(cookie_state) = auth::read_cookie(cookie_header, STATE_COOKIE) else {
        return html_page("Login failed", "Your login session expired. Try again.");
    };
    let Some(pending) = auth::decode_state(&cfg.session_secret, &cookie_state) else {
        return html_page("Login failed", "The login state was invalid or forged.");
    };
    if pending.state != *returned_state {
        return html_page("Login failed", "The login state didn't match. Try again.");
    }

    let tokens = match auth::exchange_code(cfg, code).await {
        Ok(t) => t,
        Err(e) => return html_page("Login failed", &esc(&e)),
    };

    // Verify the ID token: signature, issuer, audience, expiry and nonce.
    // This is what makes the identity trustworthy.
    let claims = match auth::verify_id_token(cfg, &tokens.id_token, Some(&pending.nonce)).await {
        Ok(c) => c,
        Err(e) => return html_page("Login failed", &esc(&e)),
    };

    let session_cookie = auth::encode_session(&cfg.session_secret, &claims.to_identity(), now());

    let mut res = (StatusCode::FOUND, [(header::LOCATION, "/dashboard")]).into_response();
    let hdrs = res.headers_mut();
    hdrs.append(
        header::SET_COOKIE,
        HeaderValue::from_str(&cookie(
            &headers,
            SESSION_COOKIE,
            &session_cookie,
            SESSION_TTL_SECS,
        ))
        .unwrap_or_else(|_| HeaderValue::from_static("")),
    );
    // The state cookie is single-use.
    hdrs.append(
        header::SET_COOKIE,
        HeaderValue::from_str(&clear_cookie(&headers, STATE_COOKIE))
            .unwrap_or_else(|_| HeaderValue::from_static("")),
    );
    res
}

/// `POST /auth/logout` — drop the session.
async fn logout(headers: HeaderMap) -> Response {
    let mut res = (StatusCode::FOUND, [(header::LOCATION, "/dashboard")]).into_response();
    res.headers_mut().append(
        header::SET_COOKIE,
        HeaderValue::from_str(&clear_cookie(&headers, SESSION_COOKIE))
            .unwrap_or_else(|_| HeaderValue::from_static("")),
    );
    res
}

fn random_token() -> String {
    // 32 bytes from the OS RNG, hex-encoded.
    let mut bytes = [0u8; 32];
    if getrandom::fill(&mut bytes).is_err() {
        // Extremely unlikely; a timestamp is not cryptographic but the value is
        // still HMAC-signed, so a failure degrades unpredictability, not
        // integrity.
        let t = now();
        bytes[..8].copy_from_slice(&t.to_le_bytes());
    }
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Build the auth router, merged into the main Axum app.
pub fn router(config: Option<HcaConfig>) -> Router {
    Router::new()
        .route("/auth/login", get(login))
        .route("/auth/callback", get(callback))
        .route("/auth/logout", post(logout))
        .route("/hackatime/connect", get(hackatime_connect))
        .route("/hackatime/callback", get(hackatime_callback))
        .with_state(AuthState { config })
}

/// `GET /hackatime/connect` — start connecting a Hackatime account.
///
/// Requires an existing Oxidize session (so we know whose token to store), then
/// redirects to Hackatime's consent screen. The round trip ends at
/// `/hackatime/callback`, which sends the player back to `/dashboard` with
/// `?hackatime=connected|failed`.
async fn hackatime_connect(State(state): State<AuthState>, headers: HeaderMap) -> Response {
    let Some(hca) = state.config.as_ref() else {
        return html_page("Sign-in isn't configured", "See SETUP_TODO.md.");
    };
    let Some(ht) = super::hackatime::HackatimeConfig::from_env() else {
        return html_page(
            "Hackatime isn't configured",
            "Set HACKATIME_CLIENT_ID and HACKATIME_CLIENT_SECRET. See SETUP_TODO.md.",
        );
    };

    // Must be signed in — otherwise there is no owner to attach the token to.
    let cookie_header = headers
        .get(header::COOKIE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    let Some(identity) = identity_from_cookie_header(cookie_header) else {
        return (StatusCode::FOUND, [(header::LOCATION, "/dashboard")]).into_response();
    };

    // Bind the round trip to this player with a signed cookie, same pattern as
    // the HCA login (state is CSRF protection and carries the owner id).
    let pending = super::auth::OAuthState {
        state: format!("ht:{}", identity.id),
        nonce: random_token(),
    };
    let signed = super::auth::encode_state(&hca.session_secret, &pending);
    let url = super::hackatime::authorize_url(&ht, &signed);

    let mut res = (StatusCode::FOUND, [(header::LOCATION, url.as_str())]).into_response();
    res.headers_mut().append(
        header::SET_COOKIE,
        HeaderValue::from_str(&cookie(
            &headers,
            super::auth::HACKATIME_STATE_COOKIE,
            &signed,
            STATE_TTL_SECS,
        ))
        .unwrap_or_else(|_| HeaderValue::from_static("")),
    );
    res
}

/// `GET /hackatime/callback?code&state` — finish the Hackatime connection.
async fn hackatime_callback(
    State(state): State<AuthState>,
    headers: HeaderMap,
    axum::extract::Query(params): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> Response {
    let Some(hca) = state.config.as_ref() else {
        return html_page("Sign-in isn't configured", "See SETUP_TODO.md.");
    };

    let back = |outcome: &str| -> Response {
        (
            StatusCode::FOUND,
            [(header::LOCATION, format!("/dashboard?hackatime={outcome}"))],
        )
            .into_response()
    };

    if params.contains_key("error") {
        return back("failed");
    }
    let (Some(code), Some(returned_state)) = (params.get("code"), params.get("state")) else {
        return back("failed");
    };

    // Verify the signed state cookie, exactly like the login callback.
    let cookie_header = headers
        .get(header::COOKIE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    let Some(cookie_state) =
        super::auth::read_cookie(cookie_header, super::auth::HACKATIME_STATE_COOKIE)
    else {
        return back("failed");
    };
    if cookie_state != *returned_state {
        return back("failed");
    }
    let Some(pending) = super::auth::decode_state(&hca.session_secret, &cookie_state) else {
        return back("failed");
    };
    // The state carries `ht:<owner id>` so a tampered/foreign state can't
    // attach a token to the wrong account.
    let Some(owner_id) = pending.state.strip_prefix("ht:") else {
        return back("failed");
    };

    let Some(ht) = super::hackatime::HackatimeConfig::from_env() else {
        return back("failed");
    };

    let token = match super::hackatime::exchange_code(&ht, code).await {
        Ok(t) => t.access_token,
        Err(e) => {
            eprintln!("[oxidize] hackatime token exchange failed: {e}");
            return back("failed");
        }
    };

    // Refuse a token that belongs to somebody else (e.g. a forwarded consent
    // link): it must match the signed-in player's Slack id. If we can't read
    // the identity at all, we also refuse rather than guess.
    let expected = identity_from_cookie_header(cookie_header).and_then(|i| i.slack_id);
    match (
        expected.as_deref(),
        super::hackatime::slack_id_for_token(&token).await,
    ) {
        (Some(want), Some(got)) if want == got => {}
        (None, _) => {
            eprintln!("[oxidize] hackatime connect: player has no Slack id on file");
            return back("failed");
        }
        (Some(_), Some(_)) => {
            eprintln!("[oxidize] hackatime connect: token belongs to a different account");
            return back("failed");
        }
        (Some(_), None) => {
            eprintln!("[oxidize] hackatime connect: couldn't confirm token identity");
            return back("failed");
        }
    }

    super::store::set_hackatime_token(owner_id, &token);

    let mut res = back("connected");
    res.headers_mut().append(
        header::SET_COOKIE,
        HeaderValue::from_str(&clear_cookie(&headers, super::auth::HACKATIME_STATE_COOKIE))
            .unwrap_or_else(|_| HeaderValue::from_static("")),
    );
    res
}

/// Extract the signed-in identity from a raw `Cookie` header, if any. Shared
/// by the server functions so they all read the owner from the same place.
pub fn identity_from_cookie_header(header: &str) -> Option<crate::models::Identity> {
    let cfg = HcaConfig::from_env()?;
    let value = auth::read_cookie(header, SESSION_COOKIE)?;
    auth::decode_session(&cfg.session_secret, &value, now()).map(|s| s.identity)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers_with_proto(proto: &str) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert("x-forwarded-proto", proto.parse().unwrap());
        h
    }

    fn headers_with_host(host: &str) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert(header::HOST, host.parse().unwrap());
        h
    }

    #[test]
    fn proxy_https_means_secure() {
        assert!(is_https_with(&headers_with_proto("https"), false));
        assert!(is_https_with(&headers_with_proto("HTTPS"), false)); // case-insensitive
    }

    #[test]
    fn proxy_http_means_not_secure() {
        // A `Secure` cookie is dropped over HTTP — which would silently sign the
        // user out every request. Behind a plain-HTTP proxy it must not be set.
        assert!(!is_https_with(&headers_with_proto("http"), false));
    }

    #[test]
    fn localhost_without_proxy_header_is_not_secure() {
        assert!(!is_https_with(&headers_with_host("localhost:3000"), false));
        assert!(!is_https_with(&headers_with_host("127.0.0.1:3000"), false));
        assert!(!is_https_with(&headers_with_host("[::1]:3000"), false));
    }

    #[test]
    fn real_host_without_proxy_header_is_secure() {
        assert!(is_https_with(
            &headers_with_host("oxidize.example.com"),
            false
        ));
    }

    #[test]
    fn env_override_forces_insecure() {
        assert!(!is_https_with(&headers_with_proto("https"), true));
    }

    #[test]
    fn cookie_has_the_security_flags() {
        assert!(is_https_with(&headers_with_proto("https"), false));
        let c = cookie(&headers_with_proto("https"), SESSION_COOKIE, "abc", 100);
        assert!(c.contains("; Secure"));
        assert!(c.contains("HttpOnly"));
        assert!(c.contains("SameSite=Lax"));
        assert!(c.contains("Max-Age=100"));

        let cleared = clear_cookie(&headers_with_proto("https"), SESSION_COOKIE);
        assert!(cleared.contains("Max-Age=0"));
        assert!(cleared.contains("; Secure"));
        assert!(cleared.contains("HttpOnly"));
    }
}
