//! Port of Pixl's project validation rules (`apps/server/src/routes/projects.ts`,
//! `projectUrlSafety.ts`, `gitRepoUrl.ts`, `imageUrls.ts`, `journalRules.ts`,
//! `precheck/readmeLength.ts`) to plain Rust.
//!
//! Everything here is pure and compiles for both the server and the browser,
//! so the dashboard runs exactly the checks the server will enforce. Where
//! Pixl returns a single error string, these helpers collect field-tagged
//! [`ValidationIssue`]s so the form can point at the right input.
//!
//! This program is software-only: there is no hardware track, no funding, and
//! no self-assessed tier, so those Pixl branches are intentionally absent.

use crate::models::{ProjectInput, ProjectType, ValidationIssue};
use serde::{Deserialize, Serialize};
use url::Url;

/// Longest project name Pixl keeps (it truncates to 120 chars).
pub const MAX_NAME: usize = 120;
/// Description is truncated to 2000 chars when saved.
pub const MAX_DESCRIPTION: usize = 2000;
/// Repo links are capped at 500 chars.
pub const MAX_URL: usize = 500;
/// Demo links get a much larger cap because some demos encode their state in
/// the URL (e.g. strudel.cc), same as `MAX_DEMO_URL_LENGTH` in Pixl.
pub const MAX_DEMO_URL: usize = 10_000;
/// AI notes cap.
pub const MAX_AI_NOTES: usize = 2000;
/// Other-YSWS disclosure notes cap.
pub const MAX_OTHER_YSWS_NOTES: usize = 2000;
/// Most Hackatime project names a single project can link.
pub const MAX_LINKED_PROJECTS: usize = 50;
/// Longest a single linked Hackatime project name may be (Pixl caps each at
/// 200). Without this, a client could send 50 huge strings; the count cap alone
/// doesn't bound total size.
pub const MAX_HACKATIME_NAME: usize = 200;
/// Minimum characters of AI-usage notes when the player says they used AI.
pub const MIN_AI_NOTES: usize = 10;
/// Minimum prose words in the README before a project can ship
/// (`MIN_README_WORDS` in Pixl's `precheck/readmeLength.ts`).
pub const MIN_README_WORDS: usize = 100;
/// Description must be at least this long to ship, so reviewers get context.
pub const MIN_DESCRIPTION: usize = 50;

/// Hosts allowed to serve player-supplied images. Any other host would let
/// someone log the IP of everyone who views the project, or swap the image
/// after review. Identical to `CDN_IMAGE_HOSTS` in Pixl.
pub const CDN_IMAGE_HOSTS: &[&str] = &[
    "cdn.hackclub.com",
    "hc-cdn.hel1.your-objectstorage.com",
    "assets.hackclub.com",
];

/// Well-known forges that skip the network "is this a git repo" probe.
pub const KNOWN_FORGE_HOSTS: &[&str] = &[
    "github.com",
    "gitlab.com",
    "codeberg.org",
    "bitbucket.org",
    "gitea.com",
    "git.sr.ht",
];

/// Whether `s` already starts with `scheme://` (case-insensitive).
///
/// Mirrors Pixl's `HAS_SCHEME` regex: a literal `scheme://` only, so
/// `example.com:8080/path` (colon but no scheme) still gets `https://`
/// prepended rather than being parsed as a weird scheme.
fn has_scheme(s: &str) -> bool {
    let b = s.as_bytes();
    if b.is_empty() || !b[0].is_ascii_alphabetic() {
        return false;
    }
    let mut i = 1;
    while i < b.len() {
        let c = b[i];
        if c == b':' {
            return b.get(i + 1) == Some(&b'/') && b.get(i + 2) == Some(&b'/');
        }
        if !(c.is_ascii_alphanumeric() || c == b'+' || c == b'.' || c == b'-') {
            return false;
        }
        i += 1;
    }
    false
}

fn truncate(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

/// Normalize a player-entered project link (`repo_url`/`demo_url`).
///
/// Returns `None` for any scheme other than http/https, which is what stops a
/// `javascript:` / `vbscript:` / `file:` / `data:` link from being stored and
/// later rendered into an `<a href>`.
pub fn normalize_project_url(raw: &str, max_len: usize) -> Option<String> {
    let s = raw.trim();
    if s.is_empty() {
        return Some(String::new());
    }

    if !has_scheme(s) {
        // No scheme at all: prepending https:// can never be reinterpreted as
        // a different scheme, so this is always safe.
        return Some(truncate(&format!("https://{s}"), max_len));
    }

    let parsed = Url::parse(s).ok()?;
    match parsed.scheme() {
        "http" | "https" => Some(truncate(s, max_len)),
        _ => None,
    }
}

/// A safe player image URL, or `None` if it is not a plain https URL on one
/// of the Hack Club CDN hosts.
///
/// Rejects credentials, explicit ports, and characters that could break out
/// of an HTML attribute.
pub fn allowed_image_url(raw: &str) -> Option<String> {
    let s = raw.trim();
    if s.is_empty() || s.chars().count() > MAX_URL {
        return None;
    }
    if s.chars()
        .any(|c| matches!(c, '"' | '\'' | '<' | '>' | '\\') || c.is_whitespace())
    {
        return None;
    }
    let u = Url::parse(s).ok()?;
    if u.scheme() != "https"
        || !u.username().is_empty()
        || u.password().is_some()
        || u.port().is_some()
    {
        return None;
    }
    let host = u.host_str()?.to_ascii_lowercase();
    if !CDN_IMAGE_HOSTS.contains(&host.as_str()) {
        return None;
    }
    let href = u.to_string();
    (href.chars().count() <= MAX_URL).then_some(href)
}

fn host_of(u: &Url) -> Option<String> {
    Some(
        u.host_str()?
            .trim_start_matches("www.")
            .to_ascii_lowercase(),
    )
}

/// Normalize a demo URL and reject "that's just the source" links.
///
/// A bare `github.com/<user>/<repo>` demo is refused unless it points at a
/// releases page (which hosts builds).
pub fn normalize_demo_url(raw: &str) -> Result<String, &'static str> {
    let s = normalize_project_url(raw, MAX_DEMO_URL).ok_or("demo_invalid")?;
    if s.is_empty() {
        return Ok(String::new());
    }
    let u = Url::parse(&s).map_err(|_| "demo_invalid")?;
    if u.scheme() != "http" && u.scheme() != "https" {
        return Err("demo_invalid");
    }
    if let Some(host) = host_of(&u) {
        let path = u.path();
        let is_release = path == "/releases"
            || path.starts_with("/releases/")
            || path.contains("/releases/")
            || path.ends_with("/releases");
        if host == "github.com" && !is_release {
            return Err("demo_is_repo");
        }
    }
    Ok(u.to_string())
}

/// Parse a repo URL and require http(s) plus at least one path segment. A bare
/// origin is never a repository.
pub fn parse_repo_url(raw: &str) -> Option<Url> {
    let u = Url::parse(raw.trim()).ok()?;
    if u.scheme() != "https" && u.scheme() != "http" {
        return None;
    }
    let segments = u.path().split('/').filter(|s| !s.is_empty()).count();
    (segments >= 1).then_some(u)
}

/// The `owner/repo` pair of a GitHub repository URL, if this is one.
pub fn github_owner_repo(raw: &str) -> Option<(String, String)> {
    let u = parse_repo_url(raw)?;
    if host_of(&u)? != "github.com" {
        return None;
    }
    let mut parts = u.path().split('/').filter(|s| !s.is_empty());
    let owner = parts.next()?.to_string();
    let repo = parts.next()?.trim_end_matches(".git").to_string();
    if owner.is_empty() || repo.is_empty() {
        return None;
    }
    Some((owner, repo))
}

/// A syntactic check that a repo link points at a Git repository.
///
/// Well-known forges only need `host/<owner>/<repo>`; unknown hosts get the
/// same one-segment shape check. The live Git smart-HTTP probe Pixl runs for
/// unknown hosts lives in `server::remote` (it needs a network call).
pub fn repo_looks_like_git(raw: &str) -> bool {
    let Some(u) = parse_repo_url(raw) else {
        return false;
    };
    let host = u
        .host_str()
        .unwrap_or_default()
        .trim_start_matches("www.")
        .to_ascii_lowercase();
    let segments = u.path().split('/').filter(|s| !s.is_empty()).count();
    if KNOWN_FORGE_HOSTS.contains(&host.as_str()) {
        return segments >= 2;
    }
    segments >= 1
}

/// Whether a host is a recognized forge (no network probe needed).
pub fn is_known_forge_host(host: &str) -> bool {
    KNOWN_FORGE_HOSTS.contains(
        &host
            .trim_start_matches("www.")
            .to_ascii_lowercase()
            .as_str(),
    )
}

/// Deduplicate and cap linked Hackatime project names.
///
/// Each name is trimmed and length-capped, then duplicates and empties are
/// dropped, and the list is capped at [`MAX_LINKED_PROJECTS`]. This runs on the
/// server for every write, so the caps hold regardless of what the client sent.
pub fn normalize_hackatime_projects(raw: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for name in raw {
        let name = truncate(name.trim(), MAX_HACKATIME_NAME);
        if name.is_empty() || out.iter().any(|n| n == &name) {
            continue;
        }
        out.push(name);
        if out.len() >= MAX_LINKED_PROJECTS {
            break;
        }
    }
    out
}

/// The normalized fields plus any blocking format issues.
#[derive(Clone, Debug)]
pub struct ParsedInput {
    pub fields: ProjectInput,
    pub issues: Vec<ValidationIssue>,
}

impl ParsedInput {
    pub fn is_valid(&self) -> bool {
        self.issues.is_empty()
    }
}

/// Parse and normalize a raw project payload, collecting every format issue
/// instead of stopping at the first one.
///
/// Mirrors `parseProjectBody` in Pixl, minus the hardware branches:
/// - `name` is required (and truncated to [`MAX_NAME`]).
/// - `repo_url`/`demo_url` must be http(s) or empty.
/// - AI notes are required when `used_ai` is set.
/// - `project_type` falls back to `other` for unknown values.
/// - `image_url` must be a Hack Club CDN URL (or empty).
pub fn parse_project_input(raw: &ProjectInput) -> ParsedInput {
    let mut issues = Vec::new();

    let name = truncate(raw.name.trim(), MAX_NAME);
    if name.is_empty() {
        issues.push(ValidationIssue::new("name", "Give your project a name."));
    }

    let repo_url = match normalize_project_url(&raw.repo_url, MAX_URL) {
        Some(u) => u,
        None => {
            issues.push(ValidationIssue::new(
                "repo_url",
                "That repo link isn't a valid http(s) URL.",
            ));
            String::new()
        }
    };

    let demo_url = match normalize_project_url(&raw.demo_url, MAX_DEMO_URL) {
        Some(u) => u,
        None => {
            issues.push(ValidationIssue::new(
                "demo_url",
                "That demo link isn't a valid http(s) URL.",
            ));
            String::new()
        }
    };

    let used_ai = raw.used_ai;
    let ai_notes = truncate(raw.ai_notes.trim(), MAX_AI_NOTES);
    if used_ai && ai_notes.chars().count() < MIN_AI_NOTES {
        issues.push(ValidationIssue::new(
            "ai_notes",
            format!("Tell us how you used AI (at least {MIN_AI_NOTES} characters)."),
        ));
    }

    let project_type = ProjectType::parse(raw.project_type.as_str()).unwrap_or(ProjectType::Other);

    let image_url = if raw.image_url.trim().is_empty() {
        String::new()
    } else {
        match allowed_image_url(&raw.image_url) {
            Some(u) => u,
            None => {
                issues.push(ValidationIssue::new(
                    "image_url",
                    "Images must be uploaded to the Hack Club CDN (https://cdn.hackclub.com).",
                ));
                String::new()
            }
        }
    };

    let other_ysws = raw.other_ysws;
    let other_ysws_notes = truncate(raw.other_ysws_notes.trim(), MAX_OTHER_YSWS_NOTES);

    ParsedInput {
        fields: ProjectInput {
            name,
            description: truncate(raw.description.trim(), MAX_DESCRIPTION),
            repo_url,
            demo_url,
            image_url,
            project_type,
            is_game: raw.is_game,
            used_ai,
            ai_notes: if used_ai { ai_notes } else { String::new() },
            other_ysws,
            other_ysws_notes: if other_ysws {
                other_ysws_notes
            } else {
                String::new()
            },
            hackatime_projects: normalize_hackatime_projects(&raw.hackatime_projects),
        },
        issues,
    }
}

/// Extra info the player confirms at submit time.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub struct SubmitAttestation {
    /// Not a school assignment or paid Hack Club work (Hack Club's project
    /// exceptions), same attestation Pixl requires.
    pub eligibility_attested: bool,
    /// Has logged at least the program minimum in Hackatime.
    pub hours_confirmed: bool,
    /// The README has been read and meets the length rule.
    pub readme_confirmed: bool,
}

/// Minimum tracked hours before a project can be submitted, matching the
/// "spend 10 hours" rule on the landing page.
pub const MIN_SHIP_HOURS: f64 = 10.0;

/// Count prose words in a README, mirroring Pixl's `readmeProseWordCount`:
/// strip comments, code fences, indented code, inline code, images, link
/// definitions, URLs and HTML, then count letter-bearing tokens.
pub fn readme_prose_word_count(markdown: &str) -> usize {
    let mut out = String::new();
    let mut in_fence = false;
    let mut in_comment = false;

    for line in markdown.lines() {
        let trimmed = line.trim_start();

        // HTML comments can span lines.
        if in_comment {
            if let Some(end) = trimmed.find("-->") {
                in_comment = false;
                out.push_str(&trimmed[end + 3..]);
                out.push('\n');
            }
            continue;
        }
        if trimmed.starts_with("<!--") {
            match trimmed.find("-->") {
                Some(end) => {
                    out.push_str(&trimmed[end + 3..]);
                    out.push('\n');
                }
                None => in_comment = true,
            }
            continue;
        }

        // Fenced code blocks (``` or ~~~), including the fence lines.
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        // Indented code blocks.
        if line.starts_with("    ") || line.starts_with('\t') {
            continue;
        }

        // Link definitions: `[id]: https://...`
        if trimmed.starts_with('[') && trimmed.contains("]:") {
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }

    // Strip inline code, images, links (keeping link text), URLs, HTML tags
    // and markdown punctuation before counting.
    let words = strip_inline(&out);
    words
        .split(|c: char| !c.is_alphanumeric() && c != '\'' && c != '-' && c != '\u{2019}')
        .filter(|w| w.chars().any(|c| c.is_alphabetic()))
        .count()
}

fn strip_inline(s: &str) -> String {
    let mut result = String::with_capacity(s.len());
    let bytes: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];

        // Inline code `...`
        if c == '`' {
            i += 1;
            while i < bytes.len() && bytes[i] != '`' {
                i += 1;
            }
            i += 1;
            result.push(' ');
            continue;
        }

        // Image ![alt](url) -> drop entirely
        if c == '!' && bytes.get(i + 1) == Some(&'[') {
            i += 2;
            let mut depth = 1;
            while i < bytes.len() && depth > 0 {
                if bytes[i] == '[' {
                    depth += 1;
                } else if bytes[i] == ']' {
                    depth -= 1;
                }
                i += 1;
            }
            if bytes.get(i) == Some(&'(') {
                i += 1;
                while i < bytes.len() && bytes[i] != ')' {
                    i += 1;
                }
                i += 1;
            }
            result.push(' ');
            continue;
        }

        // Link [text](url) -> keep text
        if c == '[' {
            let mut j = i + 1;
            let mut depth = 1;
            while j < bytes.len() && depth > 0 {
                if bytes[j] == '[' {
                    depth += 1;
                } else if bytes[j] == ']' {
                    depth -= 1;
                }
                if depth > 0 {
                    j += 1;
                }
            }
            let text: String = bytes[i + 1..j.min(bytes.len())].iter().collect();
            // Skip the (url) part if present.
            let mut k = j + 1;
            if bytes.get(k) == Some(&'(') {
                while k < bytes.len() && bytes[k] != ')' {
                    k += 1;
                }
                k += 1;
            }
            result.push_str(&text);
            i = k;
            continue;
        }

        // HTML tags
        if c == '<' {
            if let Some(close) = bytes[i..].iter().position(|&x| x == '>') {
                i += close + 1;
                result.push(' ');
                continue;
            }
        }

        // URLs
        if (c == 'h' || c == 'H') && i + 4 < bytes.len() {
            let tail: String = bytes[i..(i + 8).min(bytes.len())].iter().collect();
            let lower = tail.to_lowercase();
            if lower.starts_with("http://") || lower.starts_with("https://") {
                while i < bytes.len() && !bytes[i].is_whitespace() {
                    i += 1;
                }
                result.push(' ');
                continue;
            }
        }

        // Markdown punctuation
        if matches!(
            c,
            '#' | '*' | '_' | '~' | '>' | '|' | '{' | '}' | '\\' | '[' | ']'
        ) {
            result.push(' ');
            i += 1;
            continue;
        }

        result.push(c);
        i += 1;
    }
    result
}

/// All ship-time checks this dashboard enforces, translated from Pixl's
/// `POST /api/projects/:id/ship`.
///
/// Network-dependent checks live in `server::remote` and run in
/// `store::submit` on the server only; this function covers everything that
/// can be decided from the fields the player typed, so the browser can show
/// them live.
pub fn validate_for_submission(
    fields: &ProjectInput,
    attestation: SubmitAttestation,
) -> Vec<ValidationIssue> {
    let mut issues = Vec::new();

    if fields.repo_url.trim().is_empty() {
        issues.push(ValidationIssue::new(
            "repo_url",
            "A repository link is required to submit.",
        ));
    } else if !repo_looks_like_git(&fields.repo_url) {
        issues.push(ValidationIssue::new(
            "repo_url",
            "That link doesn't look like a Git repository (need at least an owner and a repo).",
        ));
    }

    if fields.demo_url.trim().is_empty() {
        issues.push(ValidationIssue::new(
            "demo_url",
            "A demo link is required so people can try it.",
        ));
    } else {
        match normalize_demo_url(&fields.demo_url) {
            Ok(_) => {}
            Err("demo_is_repo") => issues.push(ValidationIssue::new(
                "demo_url",
                "That's a source repo, not a demo. Link a releases page or something playable.",
            )),
            Err(_) => issues.push(ValidationIssue::new(
                "demo_url",
                "That demo link isn't a valid http(s) URL.",
            )),
        }
    }

    let description_len = fields.description.trim().chars().count();
    if description_len == 0 {
        issues.push(ValidationIssue::new(
            "description",
            "Add a description so reviewers know what you built.",
        ));
    } else if description_len < MIN_DESCRIPTION {
        issues.push(ValidationIssue::new(
            "description",
            format!(
                "Describe your project in at least {MIN_DESCRIPTION} characters (you have {description_len})."
            ),
        ));
    }

    if fields.image_url.trim().is_empty() {
        issues.push(ValidationIssue::new(
            "image_url",
            "Add a thumbnail uploaded to the Hack Club CDN.",
        ));
    }

    if fields.hackatime_projects.is_empty() {
        issues.push(ValidationIssue::new(
            "hackatime_projects",
            "Link at least one Hackatime project so your hours can be counted.",
        ));
    }

    if fields.used_ai && fields.ai_notes.trim().chars().count() < MIN_AI_NOTES {
        issues.push(ValidationIssue::new(
            "ai_notes",
            "Explain how you used AI before submitting.",
        ));
    }

    if !attestation.eligibility_attested {
        issues.push(ValidationIssue::new(
            "eligibility_attested",
            "Confirm this isn't schoolwork or paid Hack Club work.",
        ));
    }

    if !attestation.hours_confirmed {
        issues.push(ValidationIssue::new(
            "hours_confirmed",
            format!("Confirm you've logged at least {MIN_SHIP_HOURS:.0} hours in Hackatime."),
        ));
    }

    if !attestation.readme_confirmed {
        issues.push(ValidationIssue::new(
            "readme_confirmed",
            format!(
                "Confirm your README has at least {MIN_README_WORDS} words describing the project."
            ),
        ));
    }

    issues
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> ProjectInput {
        ProjectInput {
            name: "My Thing".into(),
            ..Default::default()
        }
    }

    fn attested() -> SubmitAttestation {
        SubmitAttestation {
            eligibility_attested: true,
            hours_confirmed: true,
            readme_confirmed: true,
        }
    }

    fn shippable() -> ProjectInput {
        ProjectInput {
            name: "Thing".into(),
            description: "A little tool that does one useful thing well, and is described here in enough detail for reviewers.".into(),
            repo_url: "https://github.com/me/thing".into(),
            demo_url: "https://me.itch.io/thing".into(),
            image_url: "https://cdn.hackclub.com/a.png".into(),
            hackatime_projects: vec!["thing".into()],
            ..Default::default()
        }
    }

    #[test]
    fn scheme_detection_matches_pixl() {
        assert!(has_scheme("https://a.com"));
        assert!(has_scheme("HTTP://a.com"));
        assert!(has_scheme("git+ssh://x"));
        assert!(!has_scheme("a.com:8080/x"));
        assert!(!has_scheme("//a.com"));
        assert!(!has_scheme(""));
    }

    #[test]
    fn normalizes_bare_host() {
        assert_eq!(
            normalize_project_url("foo.itch.io/game", MAX_URL).unwrap(),
            "https://foo.itch.io/game"
        );
        assert_eq!(normalize_project_url("  ", MAX_URL).unwrap(), "");
        assert_eq!(
            normalize_project_url("localhost:3000/game", MAX_URL).unwrap(),
            "https://localhost:3000/game"
        );
    }

    #[test]
    fn rejects_dangerous_schemes() {
        for bad in [
            "javascript://alert(1)",
            "vbscript://x",
            "file:///etc/passwd",
            "data://text/plain,hi",
        ] {
            assert!(
                normalize_project_url(bad, MAX_URL).is_none(),
                "{bad} should be rejected"
            );
        }
        assert_eq!(
            normalize_project_url("javascript:alert(1)", MAX_URL).unwrap(),
            "https://javascript:alert(1)"
        );
    }

    #[test]
    fn keeps_http_and_https() {
        assert_eq!(
            normalize_project_url("http://example.com/a", MAX_URL).unwrap(),
            "http://example.com/a"
        );
        assert_eq!(
            normalize_project_url("https://example.com/a", MAX_URL).unwrap(),
            "https://example.com/a"
        );
    }

    #[test]
    fn truncates_long_urls() {
        let long = format!("https://example.com/{}", "a".repeat(2000));
        assert!(
            normalize_project_url(&long, MAX_URL)
                .unwrap()
                .chars()
                .count()
                <= MAX_URL
        );
    }

    #[test]
    fn image_urls_are_cdn_only() {
        assert_eq!(
            allowed_image_url("https://cdn.hackclub.com/a.png").as_deref(),
            Some("https://cdn.hackclub.com/a.png")
        );
        for bad in [
            "https://evil.example/t.png",
            "javascript:alert(1)",
            "data:image/png;base64,AA",
            "http://cdn.hackclub.com/a.png",
            "https://cdn.hackclub.com:8443/a.png",
            "https://user:pass@cdn.hackclub.com/a.png",
            "https://cdn.hackclub.com/a\".png",
        ] {
            assert!(allowed_image_url(bad).is_none(), "{bad} should be rejected");
        }
    }

    #[test]
    fn demo_rejects_bare_github_repo() {
        assert_eq!(
            normalize_demo_url("https://github.com/me/thing"),
            Err("demo_is_repo")
        );
        assert!(normalize_demo_url("https://github.com/me/thing/releases").is_ok());
        assert!(normalize_demo_url("https://github.com/me/thing/releases/tag/v1").is_ok());
        assert!(normalize_demo_url("https://me.itch.io/game").is_ok());
    }

    #[test]
    fn repo_shape_checks() {
        assert!(repo_looks_like_git("https://github.com/me/thing"));
        assert!(!repo_looks_like_git("https://github.com/me"));
        assert!(!repo_looks_like_git("https://github.com"));
        assert!(!repo_looks_like_git("ftp://github.com/me/thing"));
        assert!(repo_looks_like_git("https://git.example.com/thing"));
    }

    #[test]
    fn parses_github_owner_repo() {
        assert_eq!(
            github_owner_repo("https://github.com/me/thing"),
            Some(("me".into(), "thing".into()))
        );
        assert_eq!(
            github_owner_repo("https://github.com/me/thing.git"),
            Some(("me".into(), "thing".into()))
        );
        assert_eq!(github_owner_repo("https://gitlab.com/me/thing"), None);
        assert_eq!(github_owner_repo("https://github.com/me"), None);
    }

    #[test]
    fn name_is_required_and_truncated() {
        let mut raw = base();
        raw.name = "   ".into();
        let p = parse_project_input(&raw);
        assert!(p.issues.iter().any(|i| i.field == "name"));

        raw.name = "x".repeat(500);
        let p = parse_project_input(&raw);
        assert_eq!(p.fields.name.chars().count(), MAX_NAME);
    }

    #[test]
    fn ai_notes_required_when_used() {
        let mut raw = base();
        raw.used_ai = true;
        raw.ai_notes = "short".into();
        assert!(parse_project_input(&raw)
            .issues
            .iter()
            .any(|i| i.field == "ai_notes"));

        raw.ai_notes = "I used it for boilerplate and tests.".into();
        let p = parse_project_input(&raw);
        assert!(!p.issues.iter().any(|i| i.field == "ai_notes"));
        assert_eq!(p.fields.ai_notes, "I used it for boilerplate and tests.");
    }

    #[test]
    fn hackatime_is_deduped_and_capped() {
        let raw: Vec<String> = std::iter::once("a".to_string())
            .chain(std::iter::once("a".to_string()))
            .chain((0..100).map(|i| format!("p{i}")))
            .collect();
        let out = normalize_hackatime_projects(&raw);
        assert_eq!(out.len(), MAX_LINKED_PROJECTS);
        assert_eq!(out[0], "a");
        assert_eq!(out.iter().filter(|n| *n == "a").count(), 1);
    }

    #[test]
    fn submission_requires_core_fields() {
        let raw = base();
        let issues = validate_for_submission(&raw, SubmitAttestation::default());
        let fields: Vec<&str> = issues.iter().map(|i| i.field.as_str()).collect();
        assert!(fields.contains(&"repo_url"));
        assert!(fields.contains(&"demo_url"));
        assert!(fields.contains(&"description"));
        assert!(fields.contains(&"image_url"));
        assert!(fields.contains(&"hackatime_projects"));
        assert!(fields.contains(&"eligibility_attested"));
        assert!(fields.contains(&"hours_confirmed"));
        assert!(fields.contains(&"readme_confirmed"));
    }

    #[test]
    fn submission_passes_with_good_data() {
        let issues = validate_for_submission(&shippable(), attested());
        assert!(issues.is_empty(), "unexpected issues: {issues:?}");
    }

    #[test]
    fn short_description_is_refused() {
        let mut raw = shippable();
        raw.description = "todo".into();
        let issues = validate_for_submission(&raw, attested());
        assert!(issues.iter().any(|i| i.field == "description"));
    }

    #[test]
    fn missing_hackatime_link_is_refused() {
        let mut raw = shippable();
        raw.hackatime_projects.clear();
        let issues = validate_for_submission(&raw, attested());
        assert!(issues.iter().any(|i| i.field == "hackatime_projects"));
    }

    #[test]
    fn readme_word_count_ignores_code_and_badges() {
        let md = r#"
# My Project

This is a small tool that helps you do one thing. It has words in it and
some more words so that the count goes up a bit.

```rust
fn main() { println!("this code should not count at all"); }
```

[![badge](https://img.shields.io/x.svg)](https://example.com)
"#;
        let count = readme_prose_word_count(md);
        assert!(count >= 15, "expected real prose to count, got {count}");
        assert!(
            count < 40,
            "code/badges should not inflate the count, got {count}"
        );
    }

    #[test]
    fn readme_word_count_handles_indented_code() {
        let md = "Some prose here.\n\n    code_in_indented_block_not_counted\n\nMore prose.";
        let count = readme_prose_word_count(md);
        // "Some prose here." (3 words) + "More prose." (2 words). The
        // indented block is skipped entirely.
        assert_eq!(count, 5, "got {count}");
    }
}
