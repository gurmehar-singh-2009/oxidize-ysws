//! Server-side network checks that Pixl runs at ship time but which can only
//! happen on the server: repo liveness / "is this really a git repo", demo
//! reachability, and the README length gate.
//!
//! These mirror `apps/server/src/routes/urlLiveness.ts`,
//! `routes/gitRepoUrl.ts` and `precheck/readmeLength.ts`. The SSRF rules are
//! the important part: every host is resolved and checked against private /
//! loopback / link-local ranges *before* connecting, and redirects are
//! followed by hand with the host re-validated at every hop. Never fetch an
//! arbitrary URL without going through [`safe_get`].

use crate::validation::readme_prose_word_count;

/// Result of a ship-time liveness check. `Unavailable` means we could not
/// reach the target (network/DNS failure, timeout) — treated as a soft
/// failure so a flaky network never blocks a legitimate ship.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Alive {
    Yes,
    No,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadmeStatus {
    Passed,
    TooShort,
    Missing,
    Unavailable,
    Unsupported,
}

#[derive(Clone, Copy, Debug)]
pub struct ReadmeCheck {
    pub status: ReadmeStatus,
    pub words: Option<usize>,
    pub min_words: usize,
}

/// One HTTP response reduced to what the checks need.
struct Response {
    status: u16,
    content_type: String,
    body_prefix: String,
}

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(8))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("Oxidize ship check")
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
}

/// Reject any host that resolves to a private / loopback / link-local /
/// otherwise non-public address.
async fn host_is_public(host: &str) -> bool {
    use std::net::IpAddr;

    // A literal IP needs no DNS.
    if let Ok(ip) = host.parse::<IpAddr>() {
        return is_public_ip(ip);
    }

    // Resolve through the system resolver, then require every address to be
    // public. (We deliberately do not pin the connection to the resolved IP —
    // reqwest does not expose that — but this still blocks the common SSRF
    // shapes: metadata endpoints, localhost, RFC1918.)
    let addrs = match tokio::net::lookup_host((host, 0u16)).await {
        Ok(a) => a.collect::<Vec<_>>(),
        Err(_) => return false,
    };
    !addrs.is_empty() && addrs.iter().all(|a| is_public_ip(a.ip()))
}

fn is_public_ip(ip: std::net::IpAddr) -> bool {
    use std::net::IpAddr;
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            !(o[0] == 0
                || o[0] == 10
                || o[0] == 127
                || (o[0] == 169 && o[1] == 254)
                || (o[0] == 172 && (16..=31).contains(&o[1]))
                || (o[0] == 192 && o[1] == 168)
                || (o[0] == 100 && (64..=127).contains(&o[1]))
                || (o[0] == 192 && o[1] == 0 && o[2] == 0)
                || (o[0] == 198 && (o[1] == 18 || o[1] == 19))
                || o[0] >= 224)
        }
        IpAddr::V6(v6) => {
            let seg = v6.segments();
            !(v6.is_loopback()
                || v6.is_unspecified()
                || (seg[0] & 0xfe00) == 0xfc00 // fc00::/7 unique local
                || (seg[0] & 0xffc0) == 0xfe80 // fe80::/10 link-local
                || (seg[0] & 0xff00) == 0xff00) // multicast
        }
    }
}

/// GET a URL with SSRF protections, following up to 5 redirects by hand and
/// re-checking the host at every hop. Returns `None` when the host is not
/// allowed (or cannot be resolved).
async fn safe_get(url: &url::Url, want_body: bool) -> Option<Response> {
    let client = client();
    let mut current = url.clone();

    for _ in 0..5 {
        if current.scheme() != "https" && current.scheme() != "http" {
            return None;
        }
        let host = current.host_str()?.to_string();
        if !host_is_public(&host).await {
            return None;
        }

        let res = client.get(current.as_str()).send().await.ok()?;
        let status = res.status().as_u16();
        let location = res
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_string());
        let content_type = res
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_string();

        if (300..400).contains(&status) {
            let loc = location?;
            current = current.join(&loc).ok()?;
            continue;
        }

        let body_prefix = if want_body {
            res.text()
                .await
                .unwrap_or_default()
                .chars()
                .take(4096)
                .collect()
        } else {
            String::new()
        };

        return Some(Response {
            status,
            content_type,
            body_prefix,
        });
    }
    None
}

/// Whether a URL answers like a live page. 2xx, 401 and 403 all count as
/// "alive" (a login wall or bot block is still a real deployment), matching
/// `urlAlive` in Pixl.
pub async fn url_alive(raw: &str) -> Alive {
    let Ok(url) = url::Url::parse(raw) else {
        return Alive::No;
    };
    match safe_get(&url, false).await {
        None => Alive::Unavailable,
        Some(r) => {
            if (200..300).contains(&r.status) || r.status == 401 || r.status == 403 {
                Alive::Yes
            } else {
                Alive::No
            }
        }
    }
}

/// Whether a known forge host needs no `info/refs` probe.
pub fn is_known_forge(host: &str) -> bool {
    crate::validation::is_known_forge_host(host)
}

/// Whether a repo URL is really a Git repository. Known forges pass on shape
/// alone; unknown hosts are probed over Git's smart-HTTP discovery endpoint,
/// exactly like `isGitRepoUrl` in Pixl.
pub async fn is_git_repo(raw: &str) -> Alive {
    let Some(url) = crate::validation::parse_repo_url(raw) else {
        return Alive::No;
    };
    let host = url.host_str().unwrap_or_default().to_string();
    if is_known_forge(&host) {
        let segments = url.path().split('/').filter(|s| !s.is_empty()).count();
        return if segments >= 2 { Alive::Yes } else { Alive::No };
    }

    let mut probe = url.clone();
    probe.set_fragment(None);
    let path = probe.path().trim_end_matches('/').to_string();
    probe.set_path(&format!("{path}/info/refs"));
    probe.set_query(Some("service=git-upload-pack"));

    match safe_get(&probe, true).await {
        None => Alive::Unavailable,
        Some(r) => {
            if !(200..300).contains(&r.status) {
                return Alive::No;
            }
            let looks_like_advertisement = r
                .content_type
                .to_lowercase()
                .contains("application/x-git-upload-pack-advertisement")
                || r.body_prefix.contains("# service=git-upload-pack")
                || r.body_prefix
                    .lines()
                    .next()
                    .map(|l| l.len() > 40 && l.chars().take(40).all(|c| c.is_ascii_hexdigit()))
                    .unwrap_or(false);
            if looks_like_advertisement {
                Alive::Yes
            } else {
                Alive::No
            }
        }
    }
}

/// Fetch and count the README prose words for a GitHub repo, matching
/// `checkReadmeLength` in Pixl. Non-GitHub hosts are `Unsupported` (their
/// README endpoints vary, and following arbitrary URLs would be an SSRF
/// risk); they still go to human review.
pub async fn check_readme(raw_repo: &str) -> ReadmeCheck {
    let min_words = crate::validation::MIN_README_WORDS;
    let unknown = |status| ReadmeCheck {
        status,
        words: None,
        min_words,
    };

    let Some((owner, repo)) = crate::validation::github_owner_repo(raw_repo) else {
        return unknown(ReadmeStatus::Unsupported);
    };

    // Try the conventional README names against the default branch.
    let names = [
        "README.md",
        "README.markdown",
        "Readme.md",
        "readme.md",
        "README",
    ];
    for name in names {
        let raw_url = format!("https://raw.githubusercontent.com/{owner}/{repo}/HEAD/{name}");
        let Ok(url) = url::Url::parse(&raw_url) else {
            continue;
        };
        match safe_get(&url, true).await {
            None => return unknown(ReadmeStatus::Unavailable),
            Some(r) if (200..300).contains(&r.status) => {
                let words = readme_prose_word_count(&r.body_prefix);
                return ReadmeCheck {
                    status: if words >= min_words {
                        ReadmeStatus::Passed
                    } else {
                        ReadmeStatus::TooShort
                    },
                    words: Some(words),
                    min_words,
                };
            }
            Some(_) => continue,
        }
    }
    unknown(ReadmeStatus::Missing)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_private_ipv4() {
        use std::net::IpAddr;
        for ip in [
            "127.0.0.1",
            "10.0.0.1",
            "192.168.1.1",
            "172.16.0.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
        ] {
            let parsed: IpAddr = ip.parse().unwrap();
            assert!(!is_public_ip(parsed), "{ip} should be blocked");
        }
    }

    #[test]
    fn allows_public_ipv4() {
        use std::net::IpAddr;
        for ip in ["1.1.1.1", "140.82.112.3", "8.8.8.8"] {
            let parsed: IpAddr = ip.parse().unwrap();
            assert!(is_public_ip(parsed), "{ip} should be allowed");
        }
    }

    #[test]
    fn blocks_ipv6_private() {
        use std::net::IpAddr;
        for ip in ["::1", "::", "fc00::1", "fe80::1", "ff02::1"] {
            let parsed: IpAddr = ip.parse().unwrap();
            assert!(!is_public_ip(parsed), "{ip} should be blocked");
        }
    }

    #[test]
    fn known_forges_skip_probe() {
        assert!(is_known_forge("github.com"));
        assert!(is_known_forge("gitlab.com"));
        assert!(!is_known_forge("evil.example"));
    }
}
