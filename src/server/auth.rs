//! Hack Club Auth (HCA) via OpenID Connect.
//!
//! Flow:
//! 1. `GET /auth/login` sets a signed cookie holding `{state, nonce}` and
//!    redirects to HCA's `/oauth/authorize`.
//! 2. HCA redirects back to `GET /auth/callback?code&state`.
//! 3. We verify `state`, exchange `code` at `/oauth/token`, then **verify the
//!    returned `id_token`** (RS256 JWKS from `/oauth/discovery/keys`, checking
//!    audience, issuer, expiry and nonce) and store the resulting identity in a
//!    signed session cookie.
//!
//! We deliberately do not call Pixl's `/api/v1/me`: HCA's documented surface is
//! OIDC, and the `id_token` already carries every claim we need. Validating the
//! token is what makes the identity trustworthy — without it, anyone could
//! present a forged token.
//!
//! Configuration (environment):
//! - `HCA_CLIENT_ID`
//! - `HCA_CLIENT_SECRET`
//! - `HCA_REDIRECT_URI` (must be registered on the HCA app)
//! - `SESSION_SECRET` (optional; falls back to the client secret)
//!
//! If any required value is missing, HCA is "not configured": `/auth/login`
//! explains the problem instead of crashing, so local development still works.

use hmac::{Hmac, Mac};
use jsonwebtoken::jwk::JwkSet;
use jsonwebtoken::{decode, decode_header, Algorithm, DecodingKey, Validation};
use sha2::Sha256;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

type HmacSha256 = Hmac<Sha256>;

/// HCA's public base URL. Overridable with `HCA_BASE_URL` for staging or for
/// tests against a mock. Production leaves it unset and gets the real host.
pub fn base_url() -> String {
    env_nonempty("HCA_BASE_URL").unwrap_or_else(|| "https://auth.hackclub.com".to_string())
}

/// The issuer we require in ID tokens. Tied to [`base_url`] so a staging/mock
/// deployment validates tokens it actually issued.
pub fn issuer() -> String {
    base_url()
}

/// Scopes a **community app** may request. HCA restricts community apps to
/// `openid profile email name slack_id verification_status` (`birthdate`,
/// `address`, `phone` and `created_at` need HQ status). Requesting anything
/// outside this set makes HCA reject the whole authorize request.
pub const HCA_SCOPES: &str = "openid profile email slack_id verification_status";

pub const STATE_COOKIE: &str = "oxidize_oauth_state";
/// Distinct from [`STATE_COOKIE`] so starting a Hackatime connection can't
/// clobber an in-flight Hack Club Auth login in another tab (and vice versa).
pub const HACKATIME_STATE_COOKIE: &str = "oxidize_hackatime_state";
pub const SESSION_COOKIE: &str = "oxidize_session";
pub const STATE_TTL_SECS: i64 = 600;
pub const SESSION_TTL_SECS: i64 = 60 * 60 * 24 * 30;

/// How long a fetched JWKS is trusted before refetching.
const JWKS_TTL: Duration = Duration::from_secs(60 * 60);

/// HCA configuration, read from the environment.
#[derive(Clone, Debug)]
pub struct HcaConfig {
    pub client_id: String,
    pub client_secret: String,
    pub redirect_uri: String,
    pub session_secret: String,
}

impl HcaConfig {
    pub fn from_env() -> Option<Self> {
        let client_id = env_nonempty("HCA_CLIENT_ID")?;
        let client_secret = env_nonempty("HCA_CLIENT_SECRET")?;
        let redirect_uri = env_nonempty("HCA_REDIRECT_URI")?;
        let session_secret =
            env_nonempty("SESSION_SECRET").unwrap_or_else(|| client_secret.clone());
        Some(Self {
            client_id,
            client_secret,
            redirect_uri,
            session_secret,
        })
    }
}

fn env_nonempty(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|s| !s.is_empty())
}

/// Claims we read from the ID token. Every field is optional except `sub`,
/// because which claims appear depends on the granted scopes.
#[derive(Debug, Clone, Default, serde::Deserialize)]
pub struct IdTokenClaims {
    /// The user's public HCA id, e.g. `ident!abc123`.
    pub sub: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub given_name: Option<String>,
    #[serde(default)]
    pub family_name: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub email_verified: Option<bool>,
    #[serde(default)]
    pub slack_id: Option<String>,
    #[serde(default)]
    pub verification_status: Option<String>,
    #[serde(default)]
    pub ysws_eligible: Option<bool>,
    /// Present only if we sent a `nonce` to the authorize endpoint.
    #[serde(default)]
    pub nonce: Option<String>,
}

impl IdTokenClaims {
    /// Best display name: the `name` claim, else given+family, else the email
    /// local part, else a short id-derived placeholder.
    pub fn display_name(&self) -> String {
        if let Some(name) = self
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return name.to_string();
        }
        let combined = [self.given_name.as_deref(), self.family_name.as_deref()]
            .into_iter()
            .flatten()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        if !combined.is_empty() {
            return combined;
        }
        if let Some(email) = self.email.as_deref() {
            if let Some(local) = email.split('@').next() {
                if !local.is_empty() {
                    return local.to_string();
                }
            }
        }
        let cleaned: String = self
            .sub
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .take(8)
            .collect();
        format!("user_{cleaned}")
    }

    pub fn to_identity(&self) -> crate::models::Identity {
        crate::models::Identity {
            id: self.sub.clone(),
            name: self.display_name(),
            email: self.email.clone().unwrap_or_default(),
            slack_id: self.slack_id.clone(),
            avatar_url: None,
            ysws_eligible: self.ysws_eligible,
            verification_status: self.verification_status.clone(),
        }
    }

    /// Whether HCA marks this account as eligible for YSWS programs. `None`
    /// when the claim wasn't granted (so we never invent an answer).
    pub fn is_ysws_eligible(&self) -> Option<bool> {
        self.ysws_eligible
    }
}

/// The pending OAuth round trip, stored signed in a cookie: `state` guards
/// CSRF, `nonce` binds the ID token to this specific login.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct OAuthState {
    pub state: String,
    pub nonce: String,
}

/// Build the HCA authorize URL.
pub fn authorize_url(cfg: &HcaConfig, oauth: &OAuthState) -> String {
    let mut url = url::Url::parse(&format!("{}/oauth/authorize", base_url()))
        .expect("static HCA URL is valid");
    url.query_pairs_mut()
        .append_pair("client_id", &cfg.client_id)
        .append_pair("redirect_uri", &cfg.redirect_uri)
        .append_pair("response_type", "code")
        .append_pair("scope", HCA_SCOPES)
        .append_pair("state", &oauth.state)
        .append_pair("nonce", &oauth.nonce);
    url.to_string()
}

// ───────────── signed cookies (state + session) ─────────────

fn mac(secret: &str) -> HmacSha256 {
    HmacSha256::new_from_slice(secret.as_bytes()).expect("HMAC accepts any key length")
}

fn b64(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

fn unb64(s: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(s)
        .ok()
}

/// Sign a payload as `base64(payload).base64(hmac)`.
pub fn sign(secret: &str, payload: &str) -> String {
    let mut m = mac(secret);
    m.update(payload.as_bytes());
    let tag = m.finalize().into_bytes();
    format!("{}.{}", b64(payload.as_bytes()), b64(&tag))
}

/// Verify and return the payload of a value produced by [`sign`].
pub fn verify(secret: &str, signed: &str) -> Option<String> {
    let (body, tag) = signed.split_once('.')?;
    let body_bytes = unb64(body)?;
    let tag_bytes = unb64(tag)?;
    let mut m = mac(secret);
    m.update(&body_bytes);
    m.verify_slice(&tag_bytes).ok()?;
    String::from_utf8(body_bytes).ok()
}

/// The signed session payload.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SessionPayload {
    pub identity: crate::models::Identity,
    pub exp: i64,
}

impl SessionPayload {
    pub fn is_expired(&self, now: i64) -> bool {
        self.exp <= now
    }
}

pub fn encode_session(secret: &str, identity: &crate::models::Identity, now: i64) -> String {
    let payload = SessionPayload {
        identity: identity.clone(),
        exp: now + SESSION_TTL_SECS,
    };
    let json = serde_json::to_string(&payload).unwrap_or_default();
    sign(secret, &json)
}

pub fn decode_session(secret: &str, value: &str, now: i64) -> Option<SessionPayload> {
    let json = verify(secret, value)?;
    let payload: SessionPayload = serde_json::from_str(&json).ok()?;
    if payload.is_expired(now) {
        return None;
    }
    Some(payload)
}

/// Encode the pending OAuth state + nonce into a signed cookie value.
pub fn encode_state(secret: &str, oauth: &OAuthState) -> String {
    sign(secret, &serde_json::to_string(oauth).unwrap_or_default())
}

/// Decode a signed OAuth state cookie.
pub fn decode_state(secret: &str, value: &str) -> Option<OAuthState> {
    serde_json::from_str(&verify(secret, value)?).ok()
}

// ───────────── token exchange + ID-token verification ─────────────

/// The token endpoint response. We only need the `id_token`.
#[derive(Debug, serde::Deserialize)]
pub struct TokenResponse {
    #[serde(default)]
    pub access_token: String,
    pub id_token: String,
}

fn http() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| format!("http client: {e}"))
}

/// Exchange an authorization code for tokens.
pub async fn exchange_code(cfg: &HcaConfig, code: &str) -> Result<TokenResponse, String> {
    let body = serde_json::json!({
        "client_id": cfg.client_id,
        "client_secret": cfg.client_secret,
        "redirect_uri": cfg.redirect_uri,
        "code": code,
        "grant_type": "authorization_code",
    });

    let res = http()?
        .post(format!("{}/oauth/token", base_url()))
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("token request failed: {e}"))?;

    if !res.status().is_success() {
        let status = res.status();
        let text = res.text().await.unwrap_or_default();
        if status.as_u16() == 429 || text.contains("slow your roll") {
            return Err(
                "Hack Club Auth is rate limiting us. Wait a minute, then try again.".into(),
            );
        }
        return Err(format!("Hack Club Auth rejected the login ({status})."));
    }

    res.json::<TokenResponse>()
        .await
        .map_err(|e| format!("token response: {e}"))
}

/// A cached JWKS. Refetched when older than [`JWKS_TTL`] or when a token names
/// a `kid` we don't have (key rotation).
struct JwksCache {
    set: JwkSet,
    fetched_at: Instant,
}

static JWKS: OnceLock<Mutex<Option<JwksCache>>> = OnceLock::new();

fn jwks_lock() -> &'static Mutex<Option<JwksCache>> {
    JWKS.get_or_init(|| Mutex::new(None))
}

async fn fetch_jwks() -> Result<JwkSet, String> {
    let res = http()?
        .get(format!("{}/oauth/discovery/keys", base_url()))
        .send()
        .await
        .map_err(|e| format!("JWKS request failed: {e}"))?;
    if !res.status().is_success() {
        return Err(format!(
            "Hack Club Auth didn't publish its keys ({})",
            res.status()
        ));
    }
    res.json::<JwkSet>()
        .await
        .map_err(|e| format!("JWKS response: {e}"))
}

/// Get the JWKS, using the cache unless it's stale or `force_refresh` is set.
async fn get_jwks(force_refresh: bool) -> Result<JwkSet, String> {
    {
        let guard = jwks_lock().lock().unwrap_or_else(|p| p.into_inner());
        if let Some(cache) = guard.as_ref() {
            if !force_refresh && cache.fetched_at.elapsed() < JWKS_TTL {
                return Ok(cache.set.clone());
            }
        }
    }

    let fresh = fetch_jwks().await?;
    let mut guard = jwks_lock().lock().unwrap_or_else(|p| p.into_inner());
    *guard = Some(JwksCache {
        set: fresh.clone(),
        fetched_at: Instant::now(),
    });
    Ok(fresh)
}

/// Validate an ID token and return its claims.
///
/// This is the security-critical step. It verifies:
/// - the RS256 signature against HCA's published key for the token's `kid`,
/// - `iss` equals the configured HCA issuer,
/// - `aud` equals our `client_id`,
/// - `exp`/`nbf` (with a little leeway),
/// - and, when present, that `nonce` matches the value we sent.
///
/// If the token names a `kid` we don't know, the JWKS is refetched once to
/// handle key rotation before giving up.
pub async fn verify_id_token(
    cfg: &HcaConfig,
    id_token: &str,
    expected_nonce: Option<&str>,
) -> Result<IdTokenClaims, String> {
    let kid = decode_header(id_token)
        .map_err(|e| format!("malformed ID token: {e}"))?
        .kid
        .unwrap_or_default();

    let mut jwks = get_jwks(false).await?;
    if jwks.find(&kid).is_none() {
        jwks = get_jwks(true).await?;
    }
    verify_claims(cfg, id_token, expected_nonce, &issuer(), &jwks)
}

/// Pure token verification against a supplied JWKS — no network, so it can be
/// unit-tested with a locally generated keypair. `expected_issuer` is passed in
/// (rather than read from the environment) so tests are deterministic.
pub(crate) fn verify_claims(
    cfg: &HcaConfig,
    id_token: &str,
    expected_nonce: Option<&str>,
    expected_issuer: &str,
    jwks: &JwkSet,
) -> Result<IdTokenClaims, String> {
    let header = decode_header(id_token).map_err(|e| format!("malformed ID token: {e}"))?;
    if header.alg != Algorithm::RS256 {
        return Err("unexpected ID token signing algorithm".into());
    }

    let mut validation = Validation::new(Algorithm::RS256);
    validation.set_issuer(&[expected_issuer]);
    validation.set_audience(&[cfg.client_id.as_str()]);
    validation.required_spec_claims = ["exp", "iss", "aud"]
        .iter()
        .map(|s| s.to_string())
        .collect();

    let kid = header.kid.clone().unwrap_or_default();
    let jwk = jwks
        .find(&kid)
        .ok_or_else(|| "Hack Club Auth signed this token with an unknown key".to_string())?;
    let key = DecodingKey::from_jwk(jwk).map_err(|e| format!("unusable signing key: {e}"))?;

    let data = decode::<IdTokenClaims>(id_token, &key, &validation)
        .map_err(|e| format!("ID token failed verification: {e}"))?;
    let claims = data.claims;

    if claims.sub.is_empty() {
        return Err("ID token has no subject".into());
    }
    if let (Some(expected), Some(actual)) = (expected_nonce, claims.nonce.as_deref()) {
        if expected != actual {
            return Err("ID token nonce didn't match this login".into());
        }
    }

    Ok(claims)
}

/// Read one cookie out of a raw `Cookie` header.
pub fn read_cookie(header: &str, name: &str) -> Option<String> {
    for pair in header.split(';') {
        let pair = pair.trim();
        if let Some(rest) = pair.strip_prefix(name) {
            if let Some(value) = rest.strip_prefix('=') {
                return Some(value.to_string());
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::Identity;

    const SECRET: &str = "test-secret";

    #[test]
    fn signs_and_verifies() {
        let signed = sign(SECRET, "hello world");
        assert_eq!(verify(SECRET, &signed).as_deref(), Some("hello world"));
    }

    #[test]
    fn rejects_tampered_signature() {
        let signed = sign(SECRET, "hello");
        let tampered = format!("{}x", signed);
        assert_eq!(verify(SECRET, &tampered), None);
        assert_eq!(verify("other-secret", &signed), None);
    }

    #[test]
    fn session_round_trips() {
        let identity = Identity {
            id: "ident!abc".into(),
            name: "Ada".into(),
            email: "ada@example.com".into(),
            slack_id: Some("U123".into()),
            avatar_url: None,
            ysws_eligible: Some(true),
            verification_status: Some("verified".into()),
        };
        let now = 1_000_000;
        let cookie = encode_session(SECRET, &identity, now);
        let decoded = decode_session(SECRET, &cookie, now + 10).expect("valid session");
        assert_eq!(decoded.identity, identity);
    }

    #[test]
    fn expired_session_is_rejected() {
        let identity = Identity {
            id: "abc".into(),
            name: "Ada".into(),
            email: String::new(),
            slack_id: None,
            avatar_url: None,
            ysws_eligible: None,
            verification_status: None,
        };
        let cookie = encode_session(SECRET, &identity, 0);
        assert!(decode_session(SECRET, &cookie, SESSION_TTL_SECS + 1).is_none());
    }

    #[test]
    fn state_round_trips() {
        let oauth = OAuthState {
            state: "s1".into(),
            nonce: "n1".into(),
        };
        let cookie = encode_state(SECRET, &oauth);
        let decoded = decode_state(SECRET, &cookie).unwrap();
        assert_eq!(decoded.state, "s1");
        assert_eq!(decoded.nonce, "n1");
        assert!(decode_state("wrong", &cookie).is_none());
    }

    #[test]
    fn display_name_falls_back() {
        let named = IdTokenClaims {
            sub: "ident!x".into(),
            name: Some("Heidi Trashworth".into()),
            ..Default::default()
        };
        assert_eq!(named.display_name(), "Heidi Trashworth");

        let split = IdTokenClaims {
            sub: "ident!x".into(),
            given_name: Some("Ada".into()),
            family_name: Some("Lovelace".into()),
            ..Default::default()
        };
        assert_eq!(split.display_name(), "Ada Lovelace");

        let emailed = IdTokenClaims {
            sub: "ident!x".into(),
            email: Some("grace@example.com".into()),
            ..Default::default()
        };
        assert_eq!(emailed.display_name(), "grace");

        let bare = IdTokenClaims {
            sub: "ident!1234-5678".into(),
            ..Default::default()
        };
        assert_eq!(bare.display_name(), "user_ident123");
    }

    #[test]
    fn identity_maps_claims() {
        let claims = IdTokenClaims {
            sub: "ident!abc".into(),
            name: Some("Heidi".into()),
            email: Some("racc@garbagemail.biz".into()),
            slack_id: Some("U0ABC".into()),
            ysws_eligible: Some(true),
            verification_status: Some("verified".into()),
            ..Default::default()
        };
        let id = claims.to_identity();
        assert_eq!(id.id, "ident!abc");
        assert_eq!(id.name, "Heidi");
        assert_eq!(id.email, "racc@garbagemail.biz");
        assert_eq!(id.slack_id.as_deref(), Some("U0ABC"));
        assert_eq!(id.ysws_eligible, Some(true));
        assert_eq!(id.verification_status.as_deref(), Some("verified"));
    }

    #[test]
    fn reads_cookies() {
        let header = "a=1; oxidize_session=abc.def; b=2";
        assert_eq!(
            read_cookie(header, "oxidize_session").as_deref(),
            Some("abc.def")
        );
        assert_eq!(read_cookie(header, "missing"), None);
    }

    #[test]
    fn authorize_url_has_required_params() {
        let cfg = HcaConfig {
            client_id: "client".into(),
            client_secret: "secret".into(),
            redirect_uri: "https://example.com/auth/callback".into(),
            session_secret: "s".into(),
        };
        let oauth = OAuthState {
            state: "state123".into(),
            nonce: "nonce456".into(),
        };
        let url = authorize_url(&cfg, &oauth);
        assert!(url.contains("/oauth/authorize?"));
        assert!(url.contains("client_id=client"));
        assert!(url.contains("state=state123"));
        assert!(url.contains("nonce=nonce456"));
        assert!(url.contains("response_type=code"));
        assert!(url.contains("scope=openid+profile+email+slack_id+verification_status"));
    }

    #[test]
    fn scopes_are_community_safe() {
        // HCA rejects the whole authorize request if we ask for a scope a
        // community app isn't allowed, so this is a guard rail.
        let allowed = [
            "openid",
            "profile",
            "email",
            "name",
            "slack_id",
            "verification_status",
        ];
        for scope in HCA_SCOPES.split_whitespace() {
            assert!(
                allowed.contains(&scope),
                "{scope} is not a community-safe scope"
            );
        }
    }

    #[tokio::test]
    async fn rejects_malformed_id_token_without_network() {
        let cfg = HcaConfig {
            client_id: "client".into(),
            client_secret: "secret".into(),
            redirect_uri: "https://example.com/cb".into(),
            session_secret: "s".into(),
        };
        // Not even a JWT: must fail at header parsing, before any fetch.
        let err = verify_id_token(&cfg, "not-a-jwt", None).await.unwrap_err();
        assert!(err.contains("malformed"), "got: {err}");
    }

    // ── Real RS256 verification against a locally generated keypair ──

    /// A fixed issuer for the verification tests, so they don't depend on the
    /// `HCA_BASE_URL` environment variable.
    const TEST_ISSUER: &str = "https://auth.test.example";

    use jsonwebtoken::jwk::{
        AlgorithmParameters, CommonParameters, Jwk, JwkSet, RSAKeyParameters, RSAKeyType,
    };
    use jsonwebtoken::{encode, EncodingKey, Header};

    /// Two fixed RSA keypairs, committed so the tests need no runtime key
    /// generation (and therefore no crypto dependency that could carry
    /// advisories). Test keys are not secrets — they only sign throwaway
    /// tokens inside this module.
    ///
    /// Regenerate with any RSA tool if needed; the N/E values must match the
    /// PEM exactly.
    struct TestKeyPair {
        pem: &'static str,
        n: &'static str,
        e: &'static str,
    }

    const KEY_1: TestKeyPair = TestKeyPair {
        pem: TEST_KEY_1_PEM,
        n: TEST_KEY_1_N,
        e: TEST_KEY_1_E,
    };
    const KEY_2: TestKeyPair = TestKeyPair {
        pem: TEST_KEY_2_PEM,
        n: TEST_KEY_2_N,
        e: TEST_KEY_2_E,
    };

    /// A keypair plus the JWKS that publishes its public half.
    struct TestKey {
        encoding: EncodingKey,
        jwks: JwkSet,
        kid: String,
    }

    fn test_key_from(kp: &TestKeyPair, kid: &str) -> TestKey {
        let encoding = EncodingKey::from_rsa_pem(kp.pem.as_bytes()).expect("test PEM is valid");
        let jwk = Jwk {
            common: CommonParameters {
                key_id: Some(kid.to_string()),
                key_algorithm: Some(jsonwebtoken::jwk::KeyAlgorithm::RS256),
                ..Default::default()
            },
            algorithm: AlgorithmParameters::RSA(RSAKeyParameters {
                key_type: RSAKeyType::RSA,
                n: kp.n.to_string(),
                e: kp.e.to_string(),
            }),
        };
        TestKey {
            encoding,
            jwks: JwkSet { keys: vec![jwk] },
            kid: kid.to_string(),
        }
    }

    /// The default keypair for tests that don't care which one is used.
    fn test_key() -> TestKey {
        test_key_from(&KEY_1, "test-kid-1")
    }

    // Fixed test keypairs (not secrets). See testdata/README in the repo root.
    const TEST_KEY_1_PEM: &str = include_str!("../../testdata/test_key_1.pem");
    const TEST_KEY_1_N: &str = "3lhYCJSE8t-cISh2xq7SO-PeJN-lv6lFTgm1IRyoEeSsXgJvthJJ2jkhCRFWecHCv6scOOn23ufw9hdb6ytdoSCixicSPD_U1SJEKuZgyFj5iLJIX24XE9ppvZBvQOTIWsJV8jV7_lKuVT0uqKem7uhAZQCxIk2wDgxEi4VxcIa_ho1je7PF-kg3vYWGUNEYKIR7wfmM7Oi60TY6vkcPA7EZsahLR27PPcsN-lG1rz4CHgB7YfinHVocfPqD1B5iuhuhVgoXcRYBEoIbb8b_EtkcQZTABb7fcJMfkRu-ms_OBpZARQ_nid98csnq5HBk12wH_QmJ-bzJDD83vxos5Q";
    const TEST_KEY_1_E: &str = "AQAB";
    const TEST_KEY_2_PEM: &str = include_str!("../../testdata/test_key_2.pem");
    const TEST_KEY_2_N: &str = "1jmf3QP3tonPwTDCkl--b1iy5MtTEuIqzz1C-jrAO_1M2kScd0M1rUcKB-CF9VqCrkboe19pZ043cD2HbrvZo50-fywU2KvZbsoITbHPPIDvnSKnkTYxa2BPLUE_dLs0XIKw27GcQwl_NkhWo1HjMQikC9rVMvAnMO-YEJjK_wZhrcr1tkGNoLE-qKyK_16GtonI8NEOVL77b72s1rlq5KW5s-xPf8n9hysyQGBeFbVgpBtvvZJt41TYwJ_OhThiLSp4pzaryJGrOpHxCQVt8RaTwbdRU0EIoELXvDaAZbilMbNS4hYkIeksxKQMwlQf74jBW4LNdrnAjrmsFK4j3w";
    const TEST_KEY_2_E: &str = "AQAB";

    fn claims_json(cfg: &HcaConfig, nonce: Option<&str>) -> serde_json::Value {
        let now = jsonwebtoken::get_current_timestamp();
        serde_json::json!({
            "iss": TEST_ISSUER,
            "sub": "ident!sdfjksfjd",
            "aud": cfg.client_id,
            "exp": now + 600,
            "iat": now,
            "name": "Heidi Trashworth",
            "email": "racc@garbagemail.biz",
            "email_verified": true,
            "verification_status": "verified",
            "ysws_eligible": true,
            "nonce": nonce,
        })
    }

    fn sign_token(key: &TestKey, claims: &serde_json::Value) -> String {
        let mut header = Header::new(Algorithm::RS256);
        header.kid = Some(key.kid.clone());
        encode(&header, claims, &key.encoding).expect("sign")
    }

    fn cfg() -> HcaConfig {
        HcaConfig {
            client_id: "my-client-id".into(),
            client_secret: "secret".into(),
            redirect_uri: "https://example.com/cb".into(),
            session_secret: "s".into(),
        }
    }

    #[test]
    fn accepts_a_correctly_signed_token() {
        let key = test_key();
        let c = cfg();
        let token = sign_token(&key, &claims_json(&c, Some("n1")));

        let claims =
            verify_claims(&c, &token, Some("n1"), TEST_ISSUER, &key.jwks).expect("valid token");
        assert_eq!(claims.sub, "ident!sdfjksfjd");
        assert_eq!(claims.display_name(), "Heidi Trashworth");
        assert_eq!(claims.email.as_deref(), Some("racc@garbagemail.biz"));
        assert_eq!(claims.ysws_eligible, Some(true));
        assert_eq!(claims.to_identity().id, "ident!sdfjksfjd");
    }

    #[test]
    fn rejects_tampered_payload() {
        let key = test_key();
        let c = cfg();
        let token = sign_token(&key, &claims_json(&c, None));
        // Flip a character in the payload segment.
        let mut parts: Vec<&str> = token.split('.').collect();
        let mut payload = parts[1].to_string();
        let last = payload.pop().unwrap();
        payload.push(if last == 'A' { 'B' } else { 'A' });
        parts[1] = &payload;
        let tampered = parts.join(".");

        assert!(verify_claims(&c, &tampered, None, TEST_ISSUER, &key.jwks).is_err());
    }

    #[test]
    fn rejects_wrong_audience() {
        let key = test_key();
        let c = cfg();
        let mut claims = claims_json(&c, None);
        claims["aud"] = serde_json::json!("someone-else");
        let token = sign_token(&key, &claims);
        let err = verify_claims(&c, &token, None, TEST_ISSUER, &key.jwks).unwrap_err();
        assert!(err.contains("verification"), "got: {err}");
    }

    #[test]
    fn rejects_wrong_issuer() {
        let key = test_key();
        let c = cfg();
        let mut claims = claims_json(&c, None);
        claims["iss"] = serde_json::json!("https://evil.example");
        let token = sign_token(&key, &claims);
        assert!(verify_claims(&c, &token, None, TEST_ISSUER, &key.jwks).is_err());
    }

    #[test]
    fn rejects_expired_token() {
        let key = test_key();
        let c = cfg();
        let now = jsonwebtoken::get_current_timestamp();
        let mut claims = claims_json(&c, None);
        claims["exp"] = serde_json::json!(now - 3600);
        let token = sign_token(&key, &claims);
        assert!(verify_claims(&c, &token, None, TEST_ISSUER, &key.jwks).is_err());
    }

    #[test]
    fn rejects_nonce_mismatch() {
        let key = test_key();
        let c = cfg();
        let token = sign_token(&key, &claims_json(&c, Some("nonce-from-hca")));
        let err = verify_claims(&c, &token, Some("different"), TEST_ISSUER, &key.jwks).unwrap_err();
        assert!(err.contains("nonce"), "got: {err}");
    }

    #[test]
    fn rejects_token_signed_by_another_key() {
        // Sign with key 1 but verify against key 2's JWKS. Both use the same
        // kid, so this genuinely exercises signature checking (not kid lookup).
        let signer = test_key_from(&KEY_1, "shared-kid");
        let other = test_key_from(&KEY_2, "shared-kid");
        let c = cfg();
        let token = sign_token(&signer, &claims_json(&c, None));
        assert!(verify_claims(&c, &token, None, TEST_ISSUER, &other.jwks).is_err());
    }

    #[test]
    fn rejects_unknown_kid() {
        let key = test_key();
        let c = cfg();
        let token = sign_token(&key, &claims_json(&c, None));
        let empty = JwkSet { keys: vec![] };
        let err = verify_claims(&c, &token, None, TEST_ISSUER, &empty).unwrap_err();
        assert!(err.contains("unknown key"), "got: {err}");
    }
}
