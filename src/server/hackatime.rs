//! Hackatime integration: OAuth connect + tracked-hours lookup.
//!
//! Ported from Pixl's `apps/server/src/routes/hackatime.ts` and
//! `apps/server/src/hackatime/api.ts`, reshaped for this app's JSON store.
//!
//! Two OAuth apps are involved and they are **not** interchangeable:
//! - Hack Club Auth identifies the player (already wired up).
//! - Hackatime grants read access to that player's tracked coding time.
//!   We exchange its code for an access token, verify the token belongs to the
//!   same person (via the `profile` scope's `slack_id`), and store it.
//!
//! Once a token is stored, ship-time hour checks become *verified* instead of
//! self-attested: we sum the tracked seconds for the project's linked Hackatime
//! project names and compare against the program minimum.
//!
//! Configuration (environment / `.env`):
//! - `HACKATIME_CLIENT_ID`
//! - `HACKATIME_CLIENT_SECRET`
//! - `HACKATIME_REDIRECT_URI` (defaults to `<public>/hackatime/callback`)
//! - `HACKATIME_BASE` (defaults to <https://hackatime.hackclub.com>)

use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Hackatime's public base URL.
pub fn base_url() -> String {
    std::env::var("HACKATIME_BASE")
        .ok()
        .filter(|s| !s.is_empty())
        .map(|s| s.trim_end_matches('/').to_string())
        .unwrap_or_else(|| "https://hackatime.hackclub.com".to_string())
}

/// Scopes: `profile` gives the Slack id we bind the token to; `read` gives
/// access to heartbeats/spans. Both are required.
pub const SCOPES: &str = "profile read";

#[derive(Clone, Debug)]
pub struct HackatimeConfig {
    pub client_id: String,
    pub client_secret: String,
    pub redirect_uri: String,
}

impl HackatimeConfig {
    pub fn from_env() -> Option<Self> {
        let client_id = std::env::var("HACKATIME_CLIENT_ID")
            .ok()
            .filter(|s| !s.is_empty())?;
        let client_secret = std::env::var("HACKATIME_CLIENT_SECRET")
            .ok()
            .filter(|s| !s.is_empty())?;
        let redirect_uri = std::env::var("HACKATIME_REDIRECT_URI")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                let public = std::env::var("OXIDIZE_PUBLIC_URL")
                    .unwrap_or_else(|_| "http://127.0.0.1:3000".to_string());
                format!("{}/hackatime/callback", public.trim_end_matches('/'))
            });
        Some(Self {
            client_id,
            client_secret,
            redirect_uri,
        })
    }
}

/// Build the Hackatime consent URL for a `state`.
pub fn authorize_url(cfg: &HackatimeConfig, state: &str) -> String {
    let mut url = url::Url::parse(&format!("{}/oauth/authorize", base_url()))
        .expect("static Hackatime URL is valid");
    url.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", &cfg.client_id)
        .append_pair("redirect_uri", &cfg.redirect_uri)
        .append_pair("scope", SCOPES)
        .append_pair("state", state);
    url.to_string()
}

/// The token endpoint response.
#[derive(Debug, serde::Deserialize)]
pub struct TokenResponse {
    pub access_token: String,
}

/// Exchange an authorization code for an access token. Hackatime takes
/// form-encoded bodies (unlike HCA, which takes JSON).
pub async fn exchange_code(cfg: &HackatimeConfig, code: &str) -> Result<TokenResponse, String> {
    let body = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("grant_type", "authorization_code")
        .append_pair("code", code)
        .append_pair("client_id", &cfg.client_id)
        .append_pair("client_secret", &cfg.client_secret)
        .append_pair("redirect_uri", &cfg.redirect_uri)
        .finish();

    let res = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| format!("http client: {e}"))?
        .post(format!("{}/oauth/token", base_url()))
        .header(
            reqwest::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .header(reqwest::header::ACCEPT, "application/json")
        .body(body)
        .send()
        .await
        .map_err(|e| format!("token request failed: {e}"))?;

    if !res.status().is_success() {
        return Err(format!(
            "Hackatime rejected the connection ({})",
            res.status()
        ));
    }
    res.json::<TokenResponse>()
        .await
        .map_err(|e| format!("token response: {e}"))
}

/// The Slack id a Hackatime token belongs to, or `None` if it can't be read.
/// Used to refuse a token that belongs to someone other than the signed-in
/// player (e.g. a consent link forwarded to a friend).
pub async fn slack_id_for_token(token: &str) -> Option<String> {
    let res = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .ok()?
        .get(format!("{}/api/v1/authenticated/me", base_url()))
        .bearer_auth(token)
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .await
        .ok()?;
    if !res.status().is_success() {
        return None;
    }
    let body: serde_json::Value = res.json().await.ok()?;
    // The identity fields have moved around between Hackatime versions, so
    // look in every documented place rather than trusting one shape.
    for candidate in [
        body.get("slack_id"),
        body.get("slack_uid"),
        body.get("user").and_then(|u| u.get("slack_id")),
        body.get("user").and_then(|u| u.get("slack_uid")),
        body.get("data").and_then(|d| d.get("slack_id")),
        body.get("data").and_then(|d| d.get("slack_uid")),
    ]
    .into_iter()
    .flatten()
    {
        if let Some(s) = candidate.as_str() {
            if is_slack_id(s) {
                return Some(s.to_string());
            }
        }
    }
    None
}

fn is_slack_id(s: &str) -> bool {
    let len = s.len();
    (6..=20).contains(&len)
        && s.chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
}

/// One Hackatime project with its total tracked time.
pub use crate::models::HackatimeProject;

/// The player's Hackatime connection status and projects.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct HackatimeStats {
    pub connected: bool,
    #[serde(default)]
    pub projects: Vec<HackatimeProject>,
    pub total_seconds: i64,
    /// Set when the fetch failed, so the UI can explain instead of showing 0.
    #[serde(default)]
    pub error: Option<String>,
}

/// Fetch the authenticated project list (used to show "connected" and offer
/// projects to link).
pub async fn fetch_stats(token: Option<&str>) -> HackatimeStats {
    let Some(token) = token.filter(|t| !t.is_empty()) else {
        return HackatimeStats::default();
    };

    let client = match reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
    {
        Ok(c) => c,
        Err(e) => {
            return HackatimeStats {
                error: Some(format!("http client: {e}")),
                ..Default::default()
            }
        }
    };

    let res = match client
        .get(format!("{}/api/v1/authenticated/projects", base_url()))
        .bearer_auth(token)
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => {
            return HackatimeStats {
                error: Some(format!("couldn't reach Hackatime: {e}")),
                ..Default::default()
            }
        }
    };

    if res.status() == reqwest::StatusCode::UNAUTHORIZED {
        return HackatimeStats {
            error: Some("Hackatime rejected the saved token; reconnect.".into()),
            ..Default::default()
        };
    }
    if !res.status().is_success() {
        return HackatimeStats {
            error: Some(format!("Hackatime returned {}", res.status())),
            ..Default::default()
        };
    }

    let body: serde_json::Value = match res.json().await {
        Ok(b) => b,
        Err(e) => {
            return HackatimeStats {
                error: Some(format!("bad Hackatime response: {e}")),
                ..Default::default()
            }
        }
    };

    // Accept either `{projects: [...]}` or `{data: {projects: [...]}}`.
    let raw = body
        .get("projects")
        .or_else(|| body.get("data").and_then(|d| d.get("projects")))
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    let projects: Vec<HackatimeProject> = raw
        .iter()
        .filter_map(|p| {
            let name = p.get("name")?.as_str()?.to_string();
            if name.is_empty() {
                return None;
            }
            let seconds = p
                .get("total_seconds")
                .or_else(|| p.get("seconds"))
                .and_then(|v| v.as_i64())
                .unwrap_or(0);
            Some(HackatimeProject { name, seconds })
        })
        .collect();

    let total_seconds = projects.iter().map(|p| p.seconds).sum();
    HackatimeStats {
        connected: true,
        projects,
        total_seconds,
        error: None,
    }
}

/// Seconds tracked on the given project names, summed. This is the number that
/// decides whether a project has met the hours minimum.
pub async fn tracked_seconds(token: &str, project_names: &[String]) -> Result<i64, String> {
    let stats = fetch_stats(Some(token)).await;
    if let Some(err) = stats.error {
        return Err(err);
    }
    let wanted: std::collections::HashSet<&str> =
        project_names.iter().map(|s| s.as_str()).collect();
    Ok(stats
        .projects
        .iter()
        .filter(|p| wanted.contains(p.name.as_str()))
        .map(|p| p.seconds)
        .sum())
}

/// A minimal per-user stats cache so the dashboard doesn't hit Hackatime on
/// every render. Keyed by owner id; refreshed when a connect happens.
struct CacheEntry {
    at: Instant,
    stats: HackatimeStats,
}

const CACHE_TTL: Duration = Duration::from_secs(60);

static CACHE: OnceLock<Mutex<std::collections::HashMap<String, CacheEntry>>> = OnceLock::new();

fn cache() -> &'static Mutex<std::collections::HashMap<String, CacheEntry>> {
    CACHE.get_or_init(|| Mutex::new(std::collections::HashMap::new()))
}

/// Stats for a user, from cache when fresh.
pub async fn cached_stats(owner_id: &str, token: Option<&str>) -> HackatimeStats {
    if let Some(hit) = cache()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(owner_id)
        .filter(|e| e.at.elapsed() < CACHE_TTL)
    {
        return hit.stats.clone();
    }

    let stats = fetch_stats(token).await;
    // Only cache a real answer; failures should be retried.
    if stats.connected {
        cache().lock().unwrap_or_else(|p| p.into_inner()).insert(
            owner_id.to_string(),
            CacheEntry {
                at: Instant::now(),
                stats: stats.clone(),
            },
        );
    }
    stats
}

/// Drop a user's cached stats (after connecting or disconnecting).
pub fn forget(owner_id: &str) {
    cache()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .remove(owner_id);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authorize_url_has_required_params() {
        let cfg = HackatimeConfig {
            client_id: "cid".into(),
            client_secret: "secret".into(),
            redirect_uri: "https://example.com/hackatime/callback".into(),
        };
        let url = authorize_url(&cfg, "state123");
        assert!(url.contains("/oauth/authorize?"));
        assert!(url.contains("client_id=cid"));
        assert!(url.contains("state=state123"));
        assert!(url.contains("response_type=code"));
        assert!(url.contains("scope=profile+read"));
    }

    #[test]
    fn recognises_slack_ids() {
        assert!(is_slack_id("U0ABC123"));
        assert!(!is_slack_id("short"));
        assert!(!is_slack_id("lowercaseid"));
        assert!(!is_slack_id(""));
    }

    #[test]
    fn stats_report_not_connected_without_a_token() {
        let stats = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(fetch_stats(None));
        assert!(!stats.connected);
        assert!(stats.projects.is_empty());
        assert!(stats.error.is_none());
    }

    /// The exact sum `tracked_seconds` computes, over a known project set.
    /// Kept separate so the arithmetic is testable without the network.
    fn sum_seconds_for(stats: &HackatimeStats, names: &[String]) -> i64 {
        let wanted: std::collections::HashSet<&str> = names.iter().map(|s| s.as_str()).collect();
        stats
            .projects
            .iter()
            .filter(|p| wanted.contains(p.name.as_str()))
            .map(|p| p.seconds)
            .sum()
    }

    #[test]
    fn sums_only_linked_projects() {
        let stats = HackatimeStats {
            connected: true,
            projects: vec![
                HackatimeProject {
                    name: "thing".into(),
                    seconds: 12 * 3600,
                },
                HackatimeProject {
                    name: "side-project".into(),
                    seconds: 3 * 3600,
                },
            ],
            total_seconds: 15 * 3600,
            error: None,
        };

        // Linking the 12h project clears the minimum.
        let ok = sum_seconds_for(&stats, &["thing".to_string()]);
        assert!((ok as f64 / 3600.0) >= crate::validation::MIN_SHIP_HOURS);

        // Linking only the 3h project does not.
        let short = sum_seconds_for(&stats, &["side-project".to_string()]);
        assert!((short as f64 / 3600.0) < crate::validation::MIN_SHIP_HOURS);

        // An unlinked/typo name contributes nothing — the usual "0 hours" bug.
        assert_eq!(sum_seconds_for(&stats, &["thign".to_string()]), 0);

        // Linking both sums them.
        assert_eq!(
            sum_seconds_for(&stats, &["thing".to_string(), "side-project".to_string()]),
            15 * 3600
        );
    }
}
