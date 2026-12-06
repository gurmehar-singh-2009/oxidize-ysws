//! Mock Hack Club Auth server for end-to-end login testing.
//!
//! Serves the two endpoints the app calls during login:
//!   GET  /oauth/discovery/keys  -> a JWKS containing the mock public key
//!   POST /oauth/token           -> an RS256-signed ID token
//!
//! Run with `cargo run --example mock_hca --features ssr`, then start the app
//! with `HCA_BASE_URL=http://127.0.0.1:4310` so it trusts this issuer.
//!
//! This is a development helper, not shipped in the app.

#[cfg(feature = "ssr")]
fn main() {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    use jsonwebtoken::jwk::{
        AlgorithmParameters, CommonParameters, Jwk, JwkSet, RSAKeyParameters, RSAKeyType,
    };
    use jsonwebtoken::{encode, Algorithm, EncodingKey, Header};
    const KID: &str = "mock-kid";
    const CLIENT_ID: &str = "test-client";
    let issuer = std::env::var("MOCK_ISSUER").unwrap_or_else(|_| "http://127.0.0.1:4310".into());
    let port: u16 = std::env::var("MOCK_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(4310);

    // A fixed test keypair, shared with the unit tests. Not a secret — it only
    // signs tokens for this local mock. Using it avoids a runtime RSA keygen
    // dependency (and its advisories) in a dev-only example.
    const PEM: &str = include_str!("../testdata/test_key_1.pem");
    const JWK_N: &str = "3lhYCJSE8t-cISh2xq7SO-PeJN-lv6lFTgm1IRyoEeSsXgJvthJJ2jkhCRFWecHCv6scOOn23ufw9hdb6ytdoSCixicSPD_U1SJEKuZgyFj5iLJIX24XE9ppvZBvQOTIWsJV8jV7_lKuVT0uqKem7uhAZQCxIk2wDgxEi4VxcIa_ho1je7PF-kg3vYWGUNEYKIR7wfmM7Oi60TY6vkcPA7EZsahLR27PPcsN-lG1rz4CHgB7YfinHVocfPqD1B5iuhuhVgoXcRYBEoIbb8b_EtkcQZTABb7fcJMfkRu-ms_OBpZARQ_nid98csnq5HBk12wH_QmJ-bzJDD83vxos5Q";
    const JWK_E: &str = "AQAB";
    let encoding = EncodingKey::from_rsa_pem(PEM.as_bytes()).expect("test PEM is valid");

    let jwks = serde_json::json!({
        "keys": [{
            "kty": "RSA", "kid": KID, "use": "sig", "alg": "RS256",
            "n": JWK_N, "e": JWK_E,
        }]
    });

    let make_id_token = || {
        let now = jsonwebtoken::get_current_timestamp();
        let claims = serde_json::json!({
            "iss": issuer,
            "sub": "ident!mockuser1",
            "aud": CLIENT_ID,
            "exp": now + 600,
            "iat": now,
            "name": "Mock User",
            "email": "mock@example.com",
            "email_verified": true,
            "slack_id": "U0MOCK",
            "verification_status": "verified",
            "ysws_eligible": true,
        });
        let mut header = Header::new(Algorithm::RS256);
        header.kid = Some(KID.to_string());
        encode(&header, &claims, &encoding).expect("sign id token")
    };

    // Keep the JWK types referenced so the imports above are proven valid.
    let _typed = JwkSet {
        keys: vec![Jwk {
            common: CommonParameters {
                key_id: Some(KID.to_string()),
                ..Default::default()
            },
            algorithm: AlgorithmParameters::RSA(RSAKeyParameters {
                key_type: RSAKeyType::RSA,
                n: "n".into(),
                e: "e".into(),
            }),
        }],
    };

    let listener = TcpListener::bind(("127.0.0.1", port)).expect("bind mock HCA");
    println!("mock HCA listening on {issuer}");

    for stream in listener.incoming() {
        let mut stream = match stream {
            Ok(s) => s,
            Err(_) => continue,
        };
        let mut buf = [0u8; 4096];
        let n = stream.read(&mut buf).unwrap_or(0);
        let req = String::from_utf8_lossy(&buf[..n]).to_string();
        // First request line, e.g. "GET /oauth/authorize?... HTTP/1.1".
        // Keep only method + target so the HTTP version can't leak into params.
        let mut parts = req.lines().next().unwrap_or("").split_whitespace();
        let method = parts.next().unwrap_or("");
        let target = parts.next().unwrap_or("");
        let path = format!("{method} {target}");

        let (status, body, extra) = if path.contains("/oauth/discovery/keys") {
            ("200 OK", jwks.to_string(), String::new())
        } else if path.contains("/api/v1/authenticated/me") {
            // Hackatime identity: the Slack id the token belongs to. Matches the
            // HCA mock's `slack_id` claim (U0MOCK) so the connect flow accepts it.
            (
                "200 OK",
                serde_json::json!({ "slack_id": "U0MOCK" }).to_string(),
                String::new(),
            )
        } else if path.contains("/api/v1/authenticated/projects") {
            // Hackatime projects: give "thing" more than the 10h minimum so a
            // project linking it passes the verified-hours check. If
            // MOCK_MANY_PROJECTS is set, pad with many extra projects so the UI
            // can be checked against a large account (the "lots of projects"
            // layout bug).
            let mut projects = vec![
                serde_json::json!({ "name": "thing", "total_seconds": 12 * 3600 }),
                serde_json::json!({ "name": "side-project", "total_seconds": 3 * 3600 }),
            ];
            if std::env::var("MOCK_MANY_PROJECTS").is_ok() {
                for i in 0..150 {
                    projects.push(serde_json::json!({
                        "name": format!("bulk-project-{i}"),
                        "total_seconds": (i % 20) * 600,
                    }));
                }
            }
            (
                "200 OK",
                serde_json::json!({ "projects": projects }).to_string(),
                String::new(),
            )
        } else if path.starts_with("GET /oauth/authorize") {
            // Behave like the provider: bounce straight back to the app's
            // redirect_uri with a code and the same state. Real providers show
            // a consent screen first; the mock auto-approves.
            let query = path.split('?').nth(1).unwrap_or("");
            let param = |name: &str| -> String {
                query
                    .split('&')
                    .find_map(|kv| kv.strip_prefix(&format!("{name}=")))
                    .map(urlencoding_decode)
                    .unwrap_or_default()
            };
            let redirect = param("redirect_uri");
            let state = param("state");
            let location = format!("{redirect}?code=mock-code&state={}", urlencode(&state));
            (
                "302 Found",
                String::new(),
                format!("Location: {location}\r\n"),
            )
        } else if path.starts_with("POST /oauth/token") {
            // Both HCA and Hackatime post to /oauth/token, but with different
            // encodings: HCA sends JSON, Hackatime sends form-urlencoded. Use
            // that to decide which response shape to emit.
            let is_hackatime = req
                .to_ascii_lowercase()
                .contains("content-type: application/x-www-form-urlencoded");
            if is_hackatime {
                (
                    "200 OK",
                    serde_json::json!({
                        "access_token": "ht-mock-access-token",
                        "token_type": "Bearer",
                    })
                    .to_string(),
                    String::new(),
                )
            } else {
                let token = make_id_token();
                (
                    "200 OK",
                    serde_json::json!({
                        "access_token": "idntk.mock",
                        "token_type": "Bearer",
                        "id_token": token,
                    })
                    .to_string(),
                    String::new(),
                )
            }
        } else {
            (
                "404 Not Found",
                "{\"error\":\"not found\"}".to_string(),
                String::new(),
            )
        };

        let resp = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\n{extra}Content-Length: {}\r\n\r\n{}",
            body.len(),
            body
        );
        let _ = stream.write_all(resp.as_bytes());
    }

    /// Minimal percent-encoding for building the redirect Location.
    fn urlencode(s: &str) -> String {
        s.bytes()
            .map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                    (b as char).to_string()
                }
                _ => format!("%{b:02X}"),
            })
            .collect()
    }

    /// Minimal percent-decoding for reading the authorize query string.
    fn urlencoding_decode(s: &str) -> String {
        let bytes = s.as_bytes();
        let mut out = Vec::new();
        let mut i = 0;
        while i < bytes.len() {
            match bytes[i] {
                b'%' if i + 2 < bytes.len() => {
                    let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
                    if let Ok(v) = u8::from_str_radix(hex, 16) {
                        out.push(v);
                        i += 3;
                        continue;
                    }
                    out.push(bytes[i]);
                    i += 1;
                }
                b'+' => {
                    out.push(b' ');
                    i += 1;
                }
                c => {
                    out.push(c);
                    i += 1;
                }
            }
        }
        String::from_utf8_lossy(&out).to_string()
    }
}

#[cfg(not(feature = "ssr"))]
fn main() {
    eprintln!("run with --features ssr");
}
