//! Leptos server functions backing the dashboard.
//!
//! The owner is **never** taken from an argument. Every function reads the
//! signed session cookie via [`current_identity`] and uses that identity's HCA
//! id, so a client cannot act as another user. If there is no valid session,
//! the call fails.
//!
//! Validation issues travel back as data so the client can render them inline.

use crate::models::{
    HackatimeStatus as HackatimeStatusModel, Identity, Project, ProjectInput, SaveOutcome,
    ValidationIssue,
};
use leptos::prelude::*;
use server_fn::codec::Json;

#[cfg(feature = "ssr")]
use crate::validation::SubmitAttestation;

/// Resolve the caller's identity from the request cookies. Server-only.
#[cfg(feature = "ssr")]
async fn current_identity() -> Result<Identity, ServerFnError> {
    let cookie_header = cookie_header().await;
    crate::server::auth_routes::identity_from_cookie_header(&cookie_header)
        .ok_or_else(|| ServerFnError::new("Not signed in. Sign in with Hack Club Auth first."))
}

/// Who is signed in right now, or `None`.
#[server(input = Json)]
pub async fn current_user() -> Result<Option<Identity>, ServerFnError> {
    Ok(crate::server::auth_routes::identity_from_cookie_header(
        &cookie_header().await,
    ))
}

/// The HCA login URL for a "Sign in" button, or an error if unconfigured.
#[server(input = Json)]
pub async fn login_url() -> Result<String, ServerFnError> {
    Ok("/auth/login".to_string())
}

/// Reject a project payload that is structurally too large before it reaches
/// the store. The store already truncates each field, but bounding the *input*
/// stops a client from making us allocate megabytes only to throw them away.
#[cfg(feature = "ssr")]
fn reject_oversized(input: &ProjectInput) -> Option<SaveOutcome> {
    const MAX_TOTAL: usize = 64 * 1024;
    let total = input.name.len()
        + input.description.len()
        + input.repo_url.len()
        + input.demo_url.len()
        + input.image_url.len()
        + input.ai_notes.len()
        + input.other_ysws_notes.len()
        + input
            .hackatime_projects
            .iter()
            .map(|s| s.len())
            .sum::<usize>();
    if total > MAX_TOTAL || input.hackatime_projects.len() > 200 {
        return Some(SaveOutcome::failure("That project payload is too large."));
    }
    None
}

/// List the caller's projects, newest first.
#[server(input = Json)]
pub async fn list_projects() -> Result<Vec<Project>, ServerFnError> {
    let who = current_identity().await?;
    Ok(crate::server::store::list(&who.id))
}

/// Create a new draft project.
#[server(input = Json)]
pub async fn create_project(input: ProjectInput) -> Result<SaveOutcome, ServerFnError> {
    let who = current_identity().await?;
    if let Some(out) = reject_oversized(&input) {
        return Ok(out);
    }
    Ok(crate::server::store::create(&who.id, input).await)
}

/// Update an existing draft project the caller owns.
#[server(input = Json)]
pub async fn update_project(id: String, input: ProjectInput) -> Result<SaveOutcome, ServerFnError> {
    let who = current_identity().await?;
    if let Some(out) = reject_oversized(&input) {
        return Ok(out);
    }
    Ok(crate::server::store::update(&who.id, &id, input).await)
}

/// Submit a project for review.
#[server(input = Json)]
pub async fn submit_project(
    id: String,
    eligibility_attested: bool,
    hours_confirmed: bool,
    readme_confirmed: bool,
) -> Result<SaveOutcome, ServerFnError> {
    let who = current_identity().await?;

    // HCA's `verification_status` scope tells us whether this account is
    // eligible for YSWS programs. If it explicitly says no, refuse — don't let
    // an ineligible account submit. `None` (claim not granted) is allowed
    // through, since we can't judge what we weren't told.
    if who.ysws_eligible == Some(false) {
        return Ok(SaveOutcome::failure(
            "Hack Club Auth marks this account as not eligible for YSWS programs, \
             so it can't submit projects. If you think that's wrong, ask the Hack Club team.",
        ));
    }

    let attestation = SubmitAttestation {
        eligibility_attested,
        hours_confirmed,
        readme_confirmed,
    };
    // `true` = skip the network probes when running under test/dev without
    // outbound access. In production these run.
    let trusted = std::env::var("OXIDIZE_SKIP_REMOTE_CHECKS").is_ok();
    Ok(crate::server::store::submit(&who.id, &id, attestation, trusted).await)
}

/// Withdraw a submitted project, returning it to a draft.
#[server(input = Json)]
pub async fn unship_project(id: String) -> Result<SaveOutcome, ServerFnError> {
    let who = current_identity().await?;
    Ok(crate::server::store::unship(&who.id, &id))
}

/// Delete an owned project.
#[server(input = Json)]
pub async fn delete_project(id: String) -> Result<SaveOutcome, ServerFnError> {
    let who = current_identity().await?;
    Ok(crate::server::store::delete(&who.id, &id))
}

/// Validate a draft without saving it. Backs the live "check" panel.
#[server(input = Json)]
pub async fn preview_project(input: ProjectInput) -> Result<Vec<ValidationIssue>, ServerFnError> {
    Ok(crate::server::store::preview(input))
}

/// Whether this player has connected Hackatime, plus their tracked projects.
#[server(input = Json)]
pub async fn hackatime_status() -> Result<HackatimeStatusModel, ServerFnError> {
    let who = current_identity().await?;
    let token = crate::server::store::hackatime_token(&who.id);
    let connected = token.is_some();
    let stats = crate::server::hackatime::cached_stats(&who.id, token.as_deref()).await;
    Ok(HackatimeStatusModel {
        configured: crate::server::hackatime::HackatimeConfig::from_env().is_some(),
        connected,
        // Total tracked hours across all of their Hackatime projects.
        total_hours: (stats.total_seconds as f64 / 3600.0 * 10.0).round() / 10.0,
        projects: stats.projects,
        error: stats.error,
    })
}

/// Drop the stored Hackatime token.
#[server(input = Json)]
pub async fn hackatime_disconnect() -> Result<(), ServerFnError> {
    let who = current_identity().await?;
    crate::server::store::clear_hackatime_token(&who.id);
    Ok(())
}

/// Read the raw cookie header. Server-only helper.
#[cfg(feature = "ssr")]
async fn cookie_header() -> String {
    use axum::http::header;
    use leptos_axum::extract;
    let Ok(parts) = extract::<axum::http::request::Parts>().await else {
        return String::new();
    };
    parts
        .headers
        .get(header::COOKIE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string()
}

#[cfg(not(feature = "ssr"))]
#[allow(dead_code)]
async fn cookie_header() -> String {
    String::new()
}
