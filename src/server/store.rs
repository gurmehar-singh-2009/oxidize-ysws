//! Server-only project persistence.
//!
//! A tiny JSON-file-backed store: the whole dashboard is a single process, the
//! data volume is small, and keeping it dependency-free means `cargo leptos
//! watch` works without a database. Swap this module for Postgres/Drizzle when
//! the reviewer system lands (see `HACKCLUB_INTEGRATION.md`).

use crate::models::{Project, ProjectInput, ProjectStatus, SaveOutcome, ValidationIssue};
use crate::validation::{parse_project_input, validate_for_submission, SubmitAttestation};
use std::io;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

/// Path to the JSON file. Overridable with `OXIDIZE_DATA_FILE`.
fn data_path() -> PathBuf {
    std::env::var("OXIDIZE_DATA_FILE")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("data/projects.json"))
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Db {
    #[serde(default)]
    projects: Vec<Project>,
    /// Hackatime OAuth access tokens, keyed by owner id. Sensitive: this file
    /// is already gitignored, but treat it like a credential store.
    #[serde(default)]
    hackatime_tokens: std::collections::BTreeMap<String, String>,
}

impl Db {
    fn load(path: &PathBuf) -> io::Result<Db> {
        match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Db::default()),
            Err(e) => Err(e),
        }
    }

    /// Write via a temp file + rename so a crash mid-write can't truncate the
    /// real file. The file holds Hackatime access tokens, so on Unix it is
    /// created 0600 (owner-only) — never world-readable.
    fn save(&self, path: &PathBuf) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let bytes = serde_json::to_vec_pretty(self)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        let tmp = path.with_extension("json.tmp");

        #[cfg(unix)]
        {
            use std::io::Write as _;
            use std::os::unix::fs::OpenOptionsExt as _;
            // Create the temp file with 0600 from the start, so the secret is
            // never briefly readable by other users.
            let mut f = std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&tmp)?;
            f.write_all(&bytes)?;
            f.sync_all()?;
        }
        #[cfg(not(unix))]
        {
            std::fs::write(&tmp, &bytes)?;
        }

        std::fs::rename(&tmp, path)
    }
}

static STORE: OnceLock<Mutex<Db>> = OnceLock::new();

fn store() -> &'static Mutex<Db> {
    STORE.get_or_init(|| {
        // A corrupt data file is logged and treated as empty rather than
        // panicking the whole server at first use.
        let db = match Db::load(&data_path()) {
            Ok(db) => db,
            Err(e) => {
                eprintln!("[oxidize] could not read project data: {e}");
                Db::default()
            }
        };
        Mutex::new(db)
    })
}

fn lock() -> std::sync::MutexGuard<'static, Db> {
    store()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn new_id() -> String {
    // Not security-sensitive: just needs to be unique within one store.
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("p{}-{}", now_ms(), n)
}

fn sorted_for_owner(db: &Db, owner_id: &str) -> Vec<Project> {
    let mut mine: Vec<Project> = db
        .projects
        .iter()
        .filter(|p| p.owner_id == owner_id)
        .cloned()
        .collect();
    mine.sort_by_key(|p| std::cmp::Reverse(p.created_at));
    mine
}

fn persist(db: &Db) {
    if let Err(e) = db.save(&data_path()) {
        // Losing a write should be visible, not silent.
        eprintln!("[oxidize] failed to save project data: {e}");
    }
}

/// Store a player's Hackatime access token.
pub fn set_hackatime_token(owner_id: &str, token: &str) {
    let mut db = lock();
    db.hackatime_tokens
        .insert(owner_id.to_string(), token.to_string());
    persist(&db);
    crate::server::hackatime::forget(owner_id);
}

/// The player's stored Hackatime token, if they've connected.
pub fn hackatime_token(owner_id: &str) -> Option<String> {
    lock().hackatime_tokens.get(owner_id).cloned()
}

/// Forget the player's Hackatime connection.
pub fn clear_hackatime_token(owner_id: &str) {
    let mut db = lock();
    db.hackatime_tokens.remove(owner_id);
    persist(&db);
    crate::server::hackatime::forget(owner_id);
}

/// Projects belonging to one identity, newest first.
pub fn list(owner_id: &str) -> Vec<Project> {
    let db = lock();
    sorted_for_owner(&db, owner_id)
}

/// Check linked Hackatime project names against the player's real account.
///
/// Only runs when the player has a stored token; without one we can't verify,
/// so we allow the names (they'll be checked at submit time too). A Hackatime
/// outage is a soft pass. Returns an issue per name the account doesn't have,
/// which is almost always a typo.
async fn verify_linked_hackatime_names(
    owner_id: &str,
    names: &[String],
) -> Vec<crate::models::ValidationIssue> {
    if names.is_empty() {
        return Vec::new();
    }
    let Some(token) = hackatime_token(owner_id) else {
        return Vec::new();
    };
    let stats = crate::server::hackatime::fetch_stats(Some(&token)).await;
    if !stats.connected {
        // Can't reach Hackatime / token rejected: don't block a save on it.
        return Vec::new();
    }
    let known: std::collections::HashSet<&str> =
        stats.projects.iter().map(|p| p.name.as_str()).collect();
    let unknown: Vec<&String> = names
        .iter()
        .filter(|n| !known.contains(n.as_str()))
        .collect();
    if unknown.is_empty() {
        return Vec::new();
    }
    let list = unknown
        .iter()
        .map(|s| format!("\"{s}\""))
        .collect::<Vec<_>>()
        .join(", ");
    vec![crate::models::ValidationIssue::new(
        "hackatime_projects",
        format!(
            "These Hackatime projects aren't in your account: {list}. \
             Use the exact names from the suggestions, or connect Hackatime first."
        ),
    )]
}

/// Create a project from raw input. Runs the full format validation; a
/// project that fails it is not stored. Linked Hackatime names are verified
/// against the player's account when one is connected.
pub async fn create(owner_id: &str, input: ProjectInput) -> SaveOutcome {
    let parsed = parse_project_input(&input);
    if !parsed.is_valid() {
        return SaveOutcome::invalid(parsed.issues);
    }

    let mut issues =
        verify_linked_hackatime_names(owner_id, &parsed.fields.hackatime_projects).await;
    if !issues.is_empty() {
        return SaveOutcome::invalid(std::mem::take(&mut issues));
    }

    let mut db = lock();
    let ts = now_ms();
    let project = Project {
        id: new_id(),
        owner_id: owner_id.to_string(),
        name: parsed.fields.name.clone(),
        description: parsed.fields.description.clone(),
        repo_url: parsed.fields.repo_url.clone(),
        demo_url: parsed.fields.demo_url.clone(),
        image_url: parsed.fields.image_url.clone(),
        project_type: parsed.fields.project_type,
        is_game: parsed.fields.is_game,
        used_ai: parsed.fields.used_ai,
        ai_notes: parsed.fields.ai_notes.clone(),
        other_ysws: parsed.fields.other_ysws,
        other_ysws_notes: parsed.fields.other_ysws_notes.clone(),
        hackatime_projects: parsed.fields.hackatime_projects.clone(),
        status: ProjectStatus::Draft,
        eligibility_attested: false,
        ship_note: String::new(),
        created_at: ts,
        updated_at: ts,
        submitted_at: None,
    };
    db.projects.push(project.clone());
    persist(&db);

    SaveOutcome {
        ok: true,
        project: Some(project),
        projects: sorted_for_owner(&db, owner_id),
        issues: Vec::new(),
        error: None,
    }
}

/// Update an owned project. Only editable while it is a draft or was sent
/// back for changes, matching Pixl's `mayEditProjectAtStatus`. Linked Hackatime
/// names are verified against the player's account when one is connected.
pub async fn update(owner_id: &str, id: &str, input: ProjectInput) -> SaveOutcome {
    let parsed = parse_project_input(&input);
    if !parsed.is_valid() {
        return SaveOutcome::invalid(parsed.issues);
    }

    let issues = verify_linked_hackatime_names(owner_id, &parsed.fields.hackatime_projects).await;
    if !issues.is_empty() {
        return SaveOutcome::invalid(issues);
    }

    let mut db = lock();
    let Some(index) = db
        .projects
        .iter()
        .position(|p| p.owner_id == owner_id && p.id == id)
    else {
        return SaveOutcome::failure("Project not found.");
    };

    match db.projects[index].status {
        ProjectStatus::Draft | ProjectStatus::NeedsChanges => {}
        _ => {
            return SaveOutcome::failure(
                "This project is locked while it's in review. Remove it from review first.",
            )
        }
    }

    let project = &mut db.projects[index];
    let f = parsed.fields;
    project.name = f.name;
    project.description = f.description;
    project.repo_url = f.repo_url;
    project.demo_url = f.demo_url;
    project.image_url = f.image_url;
    project.project_type = f.project_type;
    project.is_game = f.is_game;
    project.used_ai = f.used_ai;
    project.ai_notes = f.ai_notes;
    project.other_ysws = f.other_ysws;
    project.other_ysws_notes = f.other_ysws_notes;
    project.hackatime_projects = f.hackatime_projects;
    project.updated_at = now_ms();

    let updated = project.clone();
    persist(&db);

    SaveOutcome {
        ok: true,
        project: Some(updated),
        projects: sorted_for_owner(&db, owner_id),
        issues: Vec::new(),
        error: None,
    }
}

/// Submit an owned draft for review.
///
/// Runs the pure field checks first, then the network-dependent ones Pixl
/// performs at ship time (repo is a live git repo, demo is reachable, README
/// meets the length rule). A network *failure* (as opposed to a definite
/// "no") does not block the ship — a flaky connection should never stop a
/// legitimate submission. `trusted` skips the network checks entirely, for
/// tests and offline development.
pub async fn submit(
    owner_id: &str,
    id: &str,
    attestation: SubmitAttestation,
    trusted: bool,
) -> SaveOutcome {
    use crate::server::remote::{self, Alive, ReadmeStatus};

    // Snapshot what we need before any await so the lock is never held across
    // a network call.
    let (input, status) = {
        let db = lock();
        let Some(project) = db
            .projects
            .iter()
            .find(|p| p.owner_id == owner_id && p.id == id)
        else {
            return SaveOutcome::failure("Project not found.");
        };
        (project.input(), project.status)
    };

    if status != ProjectStatus::Draft && status != ProjectStatus::NeedsChanges {
        return SaveOutcome::failure("This project has already been submitted.");
    }

    let mut issues = validate_for_submission(&input, attestation);

    if !trusted {
        // Repo: must be a real Git repository.
        if !input.repo_url.trim().is_empty() {
            match remote::is_git_repo(&input.repo_url).await {
                Alive::Yes | Alive::Unavailable => {}
                Alive::No => issues.push(crate::models::ValidationIssue::new(
                    "repo_url",
                    "We couldn't confirm that link is a Git repository. Check the URL and that the repo is public.",
                )),
            }
        }

        // Demo: must answer.
        if !input.demo_url.trim().is_empty() {
            match remote::url_alive(&input.demo_url).await {
                Alive::Yes | Alive::Unavailable => {}
                Alive::No => issues.push(crate::models::ValidationIssue::new(
                    "demo_url",
                    "Your demo link didn't load. Make sure it's publicly reachable, then try again.",
                )),
            }
        }

        // README: GitHub repos must have enough prose. Other hosts are left to
        // human review, and an unreachable fetch is not a rejection.
        let readme = remote::check_readme(&input.repo_url).await;
        match readme.status {
            ReadmeStatus::Passed | ReadmeStatus::Unavailable | ReadmeStatus::Unsupported => {}
            ReadmeStatus::Missing => issues.push(crate::models::ValidationIssue::new(
                "readme_confirmed",
                "Add a README.md to your repo — reviewers read it to judge the project.",
            )),
            ReadmeStatus::TooShort => issues.push(crate::models::ValidationIssue::new(
                "readme_confirmed",
                format!(
                    "Your README has {} words; it needs at least {}. Describe what you built and how it works.",
                    readme.words.unwrap_or(0),
                    readme.min_words
                ),
            )),
        }
    }

    // Hours verification is deliberately OUTSIDE the `trusted` guard above:
    // `trusted` (OXIDIZE_SKIP_REMOTE_CHECKS) exists to skip flaky *liveness*
    // probes, not to weaken payout integrity. This check already soft-fails on
    // a network error, so it's safe to run whenever a token is stored.
    if let Some(token) = hackatime_token(owner_id) {
        if !input.hackatime_projects.is_empty() {
            match crate::server::hackatime::tracked_seconds(&token, &input.hackatime_projects).await
            {
                Ok(seconds) => {
                    let hours = seconds as f64 / 3600.0;
                    if hours < crate::validation::MIN_SHIP_HOURS {
                        issues.push(crate::models::ValidationIssue::new(
                            "hackatime_projects",
                            format!(
                                "Hackatime shows {hours:.1}h tracked for the linked projects; \
                                 you need at least {:.0}h. Check that the project names match exactly.",
                                crate::validation::MIN_SHIP_HOURS
                            ),
                        ));
                    }
                }
                // Couldn't reach Hackatime: fall back to the attestation rather
                // than blocking a legitimate ship on a network blip.
                Err(e) => eprintln!("[oxidize] hackatime check skipped: {e}"),
            }
        }
    }

    if !issues.is_empty() {
        return SaveOutcome::invalid(issues);
    }

    let mut db = lock();
    // Re-find: the lock was released during the awaits above.
    let Some(index) = db
        .projects
        .iter()
        .position(|p| p.owner_id == owner_id && p.id == id)
    else {
        return SaveOutcome::failure("Project not found.");
    };

    let ts = now_ms();
    let project = &mut db.projects[index];
    project.status = ProjectStatus::Submitted;
    project.eligibility_attested = attestation.eligibility_attested;
    project.submitted_at = Some(ts);
    project.updated_at = ts;

    let updated = project.clone();
    persist(&db);

    SaveOutcome {
        ok: true,
        project: Some(updated),
        projects: sorted_for_owner(&db, owner_id),
        issues: Vec::new(),
        error: None,
    }
}

/// Withdraw a submitted project back to a draft, allowed only while it is
/// untouched in review.
pub fn unship(owner_id: &str, id: &str) -> SaveOutcome {
    let mut db = lock();
    let Some(index) = db
        .projects
        .iter()
        .position(|p| p.owner_id == owner_id && p.id == id)
    else {
        return SaveOutcome::failure("Project not found.");
    };

    if db.projects[index].status != ProjectStatus::Submitted {
        return SaveOutcome::failure("This project isn't in review.");
    }

    let project = &mut db.projects[index];
    project.status = ProjectStatus::Draft;
    project.submitted_at = None;
    project.eligibility_attested = false;
    project.updated_at = now_ms();

    let updated = project.clone();
    persist(&db);

    SaveOutcome {
        ok: true,
        project: Some(updated),
        projects: sorted_for_owner(&db, owner_id),
        issues: Vec::new(),
        error: None,
    }
}

/// Delete an owned project.
pub fn delete(owner_id: &str, id: &str) -> SaveOutcome {
    let mut db = lock();
    let before = db.projects.len();
    db.projects
        .retain(|p| !(p.owner_id == owner_id && p.id == id));
    if db.projects.len() == before {
        return SaveOutcome::failure("Project not found.");
    }
    persist(&db);
    SaveOutcome {
        ok: true,
        project: None,
        projects: sorted_for_owner(&db, owner_id),
        issues: Vec::new(),
        error: None,
    }
}

/// Validation-only check used by the form's live preview.
pub fn preview(input: ProjectInput) -> Vec<ValidationIssue> {
    parse_project_input(&input).issues
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::ProjectType;

    /// Test-only lock so the process-global store is never shared between
    /// concurrent tests. Uses a `tokio` mutex so the guard is `Send` and can be
    /// held across `.await` (the store calls are async), which the std mutex
    /// cannot do safely.
    async fn test_lock() -> tokio::sync::MutexGuard<'static, ()> {
        static TEST_LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
        TEST_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await
    }

    /// Point the store at a fresh temp file and clear it. The caller must hold
    /// [`test_lock`] for as long as it touches the store.
    fn reset_store() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("oxidize-test-{}", new_id()));
        let file = dir.join("projects.json");
        std::env::set_var("OXIDIZE_DATA_FILE", &file);
        if let Ok(mut db) = store().lock() {
            db.projects.clear();
            let _ = db.save(&file);
        }
        dir
    }

    /// Run a synchronous test body under the lock on a fresh store.
    fn with_temp_db<T>(f: impl FnOnce() -> T) -> T {
        // The sync helper can't hold an async guard, so it uses a tiny current-
        // thread runtime just to acquire/release the async lock around `f`.
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("test runtime");
        rt.block_on(async {
            let _guard = test_lock().await;
            let dir = reset_store();
            let out = f();
            let _ = std::fs::remove_dir_all(&dir);
            out
        })
    }

    fn input(name: &str) -> ProjectInput {
        ProjectInput {
            name: name.into(),
            description: "A thing that does something useful and is described here.".into(),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn create_list_update_delete_roundtrip() {
        let _guard = test_lock().await;
        let _dir = reset_store();

        let created = create("alice", input("First")).await;
        assert!(created.ok, "{:?}", created.issues);
        let id = created.project.unwrap().id;
        assert_eq!(list("alice").len(), 1);
        assert_eq!(list("bob").len(), 0);

        let mut edit = input("Renamed");
        edit.project_type = ProjectType::Web;
        let updated = update("alice", &id, edit).await;
        assert!(updated.ok, "{:?}", updated.issues);
        assert_eq!(updated.project.unwrap().name, "Renamed");

        let deleted = delete("alice", &id);
        assert!(deleted.ok);
        assert!(list("alice").is_empty());
    }

    #[tokio::test]
    async fn create_rejects_invalid_input() {
        let _guard = test_lock().await;
        let _dir = reset_store();

        let bad = ProjectInput::default();
        let out = create("alice", bad).await;
        assert!(!out.ok);
        assert!(out.issues.iter().any(|i| i.field == "name"));
        assert!(list("alice").is_empty());
    }

    #[tokio::test]
    async fn cannot_edit_someone_elses_project() {
        let _guard = test_lock().await;
        let _dir = reset_store();

        let created = create("alice", input("Mine")).await.project.unwrap();
        let out = update("bob", &created.id, input("Theirs")).await;
        assert!(!out.ok);
    }

    #[tokio::test]
    async fn submit_enforces_checks_and_locks_edits() {
        // Hold the test lock across the awaits so no other test touches the
        // shared store while this one is mid-flight. `std::sync::MutexGuard`
        // isn't `Send`, but this is a current-thread test, so it's fine; the
        // allow silences clippy's conservative "held across await" lint.
        let _guard = test_lock().await;
        let dir = reset_store();

        run_submit_scenario().await;

        let _ = std::fs::remove_dir_all(&dir);
    }

    async fn run_submit_scenario() {
        let created = create("alice", input("Ship me")).await.project.unwrap();
        let blocked = submit("alice", &created.id, SubmitAttestation::default(), true).await;
        assert!(!blocked.ok);
        assert!(!blocked.issues.is_empty());

        let mut good = created.input();
        good.repo_url = "https://github.com/me/thing".into();
        good.demo_url = "https://me.itch.io/thing".into();
        good.image_url = "https://cdn.hackclub.com/a.png".into();
        good.hackatime_projects = vec!["thing".into()];
        good.description =
            "A small tool that does one useful thing, described in enough detail.".into();
        assert!(update("alice", &created.id, good).await.ok);

        let shipped = submit(
            "alice",
            &created.id,
            SubmitAttestation {
                eligibility_attested: true,
                hours_confirmed: true,
                readme_confirmed: true,
            },
            true,
        )
        .await;
        assert!(shipped.ok, "{:?}", shipped.issues);
        assert_eq!(shipped.project.unwrap().status, ProjectStatus::Submitted);

        let edit_while_locked = update("alice", &created.id, input("Sneaky")).await;
        assert!(!edit_while_locked.ok);

        let back = unship("alice", &created.id);
        assert!(back.ok);
        assert_eq!(back.project.unwrap().status, ProjectStatus::Draft);
    }

    #[tokio::test]
    async fn persists_across_reloads() {
        let _guard = test_lock().await;
        let _dir = reset_store();

        let created = create("alice", input("Durable")).await;
        assert!(created.ok);
        // Reload from disk into a fresh Db, exactly as startup does.
        let reloaded = Db::load(&data_path()).unwrap();
        assert_eq!(reloaded.projects.len(), 1);
        assert_eq!(reloaded.projects[0].name, "Durable");
    }

    #[test]
    fn hackatime_tokens_round_trip_and_persist() {
        with_temp_db(|| {
            assert!(hackatime_token("alice").is_none());

            set_hackatime_token("alice", "tok-abc");
            assert_eq!(hackatime_token("alice").as_deref(), Some("tok-abc"));
            // Another player doesn't see alice's token.
            assert!(hackatime_token("bob").is_none());

            // Tokens must survive a restart, like project data does.
            let reloaded = Db::load(&data_path()).unwrap();
            assert_eq!(
                reloaded.hackatime_tokens.get("alice").map(String::as_str),
                Some("tok-abc")
            );

            clear_hackatime_token("alice");
            assert!(hackatime_token("alice").is_none());
        });
    }

    #[tokio::test]
    async fn server_rejects_malicious_input_from_a_forged_client() {
        // A client that skips the browser checks entirely and posts straight to
        // the store must still be stopped by server-side validation.
        let _guard = test_lock().await;
        let _dir = reset_store();

        let hostile = ProjectInput {
            name: "x".into(),
            // A dangerous scheme with `//` is rejected; `javascript:alert(1)`
            // (no `//`) is inert and gets normalized to https:// instead.
            repo_url: "javascript://alert(1)".into(),
            demo_url: "file:///etc/passwd".into(),
            // Off-CDN image host.
            image_url: "https://evil.example/x.png".into(),
            used_ai: true,
            ai_notes: "x".into(), // too short
            ..Default::default()
        };
        let out = create("alice", hostile).await;
        assert!(!out.ok);
        let fields: Vec<&str> = out.issues.iter().map(|i| i.field.as_str()).collect();
        assert!(fields.contains(&"repo_url"), "{:?}", out.issues);
        assert!(fields.contains(&"demo_url"), "{:?}", out.issues);
        assert!(fields.contains(&"image_url"), "{:?}", out.issues);
        assert!(fields.contains(&"ai_notes"), "{:?}", out.issues);
        // Nothing was stored.
        assert!(list("alice").is_empty());

        // Over-long Hackatime name list is capped, and per-name length capped.
        let mut big = input("Big");
        big.hackatime_projects = (0..500).map(|i| format!("p{i}")).collect();
        let out = create("alice", big).await;
        assert!(out.ok, "{:?}", out.issues);
        let stored = out.project.unwrap();
        assert_eq!(
            stored.hackatime_projects.len(),
            crate::validation::MAX_LINKED_PROJECTS
        );
    }

    #[tokio::test]
    async fn submit_cannot_be_faked_by_an_api_caller() {
        // Even with every attestation flag set true, a project missing its
        // required evidence is refused server-side.
        let _guard = test_lock().await;
        let _dir = reset_store();

        let created = create("alice", input("No evidence")).await.project.unwrap();
        let out = submit(
            "alice",
            &created.id,
            SubmitAttestation {
                eligibility_attested: true,
                hours_confirmed: true,
                readme_confirmed: true,
            },
            true,
        )
        .await;
        assert!(!out.ok);
        let fields: Vec<&str> = out.issues.iter().map(|i| i.field.as_str()).collect();
        assert!(fields.contains(&"repo_url"));
        assert!(fields.contains(&"demo_url"));
        assert!(fields.contains(&"image_url"));
        // Still a draft.
        assert_eq!(list("alice")[0].status, ProjectStatus::Draft);
    }
}
