use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::models::{
    format_date_ms, HackatimeStatus, Project, ProjectInput, ProjectStatus, ProjectType,
    ValidationIssue,
};
use crate::pages::identity::{use_identity, IdentityStore};
#[cfg(feature = "hydrate")]
use crate::server::api::list_projects;
use crate::server::api::{
    create_project, delete_project, hackatime_disconnect, hackatime_status, submit_project,
    unship_project, update_project,
};
use crate::validation::{
    parse_project_input, validate_for_submission, SubmitAttestation, MAX_DESCRIPTION,
};

/// localStorage key for the unsaved new-project draft.
#[cfg(feature = "hydrate")]
const DRAFT_KEY: &str = "oxidize.project_draft";

/// Load an unsaved new-project draft, if any. Client only.
#[cfg(feature = "hydrate")]
fn load_draft() -> Option<ProjectInput> {
    use gloo_storage::{LocalStorage, Storage};
    LocalStorage::get::<ProjectInput>(DRAFT_KEY).ok()
}

/// Persist the current form as a draft. Client only.
#[cfg(feature = "hydrate")]
fn save_draft(input: &ProjectInput) {
    use gloo_storage::{LocalStorage, Storage};
    let _ = LocalStorage::set(DRAFT_KEY, input);
}

/// Discard the draft (after saving or cancelling). Client only.
#[cfg(feature = "hydrate")]
fn clear_draft() {
    use gloo_storage::{LocalStorage, Storage};
    LocalStorage::delete(DRAFT_KEY);
}

/// The dashboard shell: an auth gate, then the project board.
#[component]
pub fn Dashboard() -> impl IntoView {
    let identity = use_identity();

    view! {
        <div class="dash">
            <header class="dash-top">
                <a class="dash-brand" href="/">
                    <img class="flag" src="/flag-orpheus-top.svg" alt="Hack Club" />
                    <span>"Oxidize"</span>
                </a>
                <div class="dash-actions">
                    {move || match identity.current.get() {
                        Some(who) => view! {
                            <span class="dash-who">{who.name.clone()}</span>
                            <button class="btn ghost sm" on:click=move |_| identity.sign_out()>
                                "Sign out"
                            </button>
                        }
                        .into_any(),
                        None => ().into_any(),
                    }}
                </div>
            </header>

            <main class="dash-main">
                // The first render must be identical on the server and the
                // client, or hydration panics. `resolved` starts `false` on
                // both, so both render the same neutral skeleton; once the
                // client has asked `current_user`, it swaps in the real board
                // or the sign-in gate. Never branch the first render on state
                // that differs between SSR and hydration.
                <Show
                    when=move || identity.resolved.get()
                    fallback=|| view! {
                        <section class="dash-card signin">
                            <p class="mu">"Loading…"</p>
                        </section>
                    }
                >
                    <Show
                        when=move || identity.current.get().is_some()
                        fallback=move || view! { <SignIn identity=identity /> }
                    >
                        <ProjectBoard identity=identity />
                    </Show>
                </Show>
            </main>
        </div>
    }
}

/// Sign-in prompt shown until Hack Club Auth resolves an identity.
#[component]
fn SignIn(identity: IdentityStore) -> impl IntoView {
    view! {
        <section class="dash-card signin">
            <p class="k">"Your projects"</p>
            <h1>"Sign in to start"</h1>
            <p class="mu">
                "Oxidize uses Hack Club Auth, the same login as the rest of Hack Club. "
                "We only use it to know whose projects these are."
            </p>
            <button class="btn primary" on:click=move |_| identity.sign_in()>
                "Sign in with Hack Club"
            </button>
        </section>
    }
}

/// Shows a one-off message after returning from the Hackatime connect flow
/// (`/dashboard?hackatime=connected|failed`). Client-only: it reads the URL,
/// which doesn't exist during SSR — so it renders nothing on the server and
/// fills in after hydration.
#[component]
fn HackatimeReturnNotice() -> impl IntoView {
    let message = RwSignal::new(Option::<(&'static str, &'static str)>::None);

    #[cfg(feature = "hydrate")]
    Effect::new(move |_| {
        let search = gloo_utils::window().location().search().unwrap_or_default();
        if let Some(value) = search
            .trim_start_matches('?')
            .split('&')
            .find_map(|kv| kv.strip_prefix("hackatime="))
        {
            message.set(Some(match value {
                "connected" => ("ok", "Hackatime connected — your tracked hours now count."),
                _ => (
                    "err",
                    "Couldn't connect Hackatime. Make sure it's the same account as your Hack Club login, then try again.",
                ),
            }));
        }
    });

    view! {
        {move || message.get().map(|(kind, text)| {
            let class = if kind == "ok" { "banner-ok" } else { "banner-err" };
            view! { <p class=class role="status">{text}</p> }
        })}
    }
}

/// Hackatime connection card: connect / disconnect, and (once connected) the
/// tracked hours that ship-time checks will verify against.
#[component]
fn HackatimePanel(status: RwSignal<HackatimeStatus>, revision: RwSignal<u32>) -> impl IntoView {
    let busy = RwSignal::new(false);

    let connect = move |_| {
        // Click handlers only run in the browser; the SSR build never fires
        // them, so this needs no non-hydrate stub.
        #[cfg(feature = "hydrate")]
        navigate_external("/hackatime/connect");
    };

    let disconnect = move |_| {
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        spawn_local(async move {
            let _ = hackatime_disconnect().await;
            // Re-read status so the panel flips back to "connect".
            if let Ok(s) = hackatime_status().await {
                status.set(s);
            }
            revision.update(|r| *r += 1);
            busy.set(false);
        });
    };

    view! {
        <section class="dash-card hackatime-card">
            <div class="card-top">
                <h2>"Hackatime"</h2>
                {move || {
                    let s = status.get();
                    if s.connected {
                        view! { <span class="status s-on">"Connected"</span> }.into_any()
                    } else {
                        view! { <span class="status s-off">"Not connected"</span> }.into_any()
                    }
                }}
            </div>

            {move || {
                let s = status.get();
                if !s.configured {
                    return view! {
                        <p class="mu">
                            "Hackatime isn't set up on this server yet (missing "
                            <code>"HACKATIME_CLIENT_ID"</code> " / " <code>"HACKATIME_CLIENT_SECRET"</code>
                            "). Hours stay self-reported until it is."
                        </p>
                    }.into_any();
                }

                if s.connected {
                    view! {
                        <p class="mu">
                            "Verified " <b>{format!("{:.1} h", s.total_hours)}</b>
                            " tracked across your Hackatime projects. Ship checks read these numbers directly."
                        </p>
                        {s.error.clone().map(|e| view! { <p class="banner-err" role="alert">{e}</p> })}
                        {(!s.projects.is_empty()).then(|| {
                            let mut top = s.projects.clone();
                            top.sort_by_key(|p| std::cmp::Reverse(p.seconds));
                            top.truncate(8);
                            view! {
                                <div class="tags">
                                    {top.into_iter().map(|p| view! {
                                        <span>{format!("{} · {:.1}h", p.name, p.hours())}</span>
                                    }).collect_view()}
                                </div>
                            }
                        })}
                        <button class="btn ghost sm danger" on:click=disconnect
                            disabled=move || busy.get()>
                            "Disconnect Hackatime"
                        </button>
                    }.into_any()
                } else {
                    view! {
                        <p class="mu">
                            "Connect Hackatime so your tracked hours count automatically — no need to
                             self-report. Takes a second, and you can disconnect any time."
                        </p>
                        <button class="btn primary sm" on:click=connect>"Connect Hackatime"</button>
                    }.into_any()
                }
            }}
        </section>
    }
}

/// Full-page navigation (the Hackatime flow ends in a redirect from the server).
#[cfg(feature = "hydrate")]
fn navigate_external(href: &str) {
    let _ = gloo_utils::window().location().set_href(href);
}

/// The signed-in view: project list plus the create/edit form.
#[component]
fn ProjectBoard(
    // Only the client does the initial fetch; on the server the store is
    // consulted directly, so the handle is unused there.
    #[allow(unused_variables)] identity: IdentityStore,
) -> impl IntoView {
    // None = closed, Some(None) = creating, Some(Some(p)) = editing.
    let editing = RwSignal::new(Option::<Option<Project>>::None);
    let projects = RwSignal::new(Vec::<Project>::new());
    let loading = RwSignal::new(true);
    let banner = RwSignal::new(Option::<String>::None);
    let revision = RwSignal::new(0u32);
    let hackatime = RwSignal::new(HackatimeStatus::default());

    // Reload whenever the identity resolves or a mutation bumps the revision.
    // Client-only: SSR has no session to read and no `LocalSet` for
    // `spawn_local`, and the board only becomes visible after hydration anyway.
    #[cfg(feature = "hydrate")]
    Effect::new(move |_| {
        let Some(who) = identity.current.get() else {
            return;
        };
        let _ = who;
        let _ = revision.get();
        loading.set(true);
        let ht = hackatime;
        spawn_local(async move {
            match list_projects().await {
                Ok(list) => projects.set(list),
                Err(e) => banner.set(Some(format!("Couldn't load your projects: {e}"))),
            }
            loading.set(false);
            // Hackatime status is independent; a failure here shouldn't block
            // the board, so ignore the error and leave the default state.
            if let Ok(status) = hackatime_status().await {
                ht.set(status);
            }
        });
    });

    view! {
        <div class="board-head">
            <div>
                <h1>"Your projects"</h1>
                <p class="mu">"Build something in Rust, log your hours, ship it for prizes."</p>
            </div>
            <button class="btn primary" on:click=move |_| editing.set(Some(None))>
                "New project"
            </button>
        </div>

        <HackatimeReturnNotice />

        {move || banner.get().map(|msg| view! {
            <p class="banner-err" role="alert">{msg}</p>
        })}

        <HackatimePanel status=hackatime revision=revision />

        {move || editing.get().map(|target| view! {
            <ProjectForm
                target=target
                projects=projects
                editing=editing
                revision=revision
                hackatime=hackatime
            />
        })}

        <Show when=move || loading.get() && projects.get().is_empty()>
            <p class="mu">"Loading…"</p>
        </Show>

        <Show when=move || !loading.get() && projects.get().is_empty() && editing.get().is_none()>
            <section class="dash-card empty">
                <p class="k">"Nothing yet"</p>
                <h2>"Start your first Rust project"</h2>
                <p class="mu">
                    "You'll add a repo, a demo, and a thumbnail. Every field is checked as you type."
                </p>
                <button class="btn primary" on:click=move |_| editing.set(Some(None))>
                    "Create a project"
                </button>
            </section>
        </Show>

        <div class="cards">
            // Key on id + updated_at so a status change rebuilds the card.
            <For each=move || projects.get() key=|p| format!("{}:{}", p.id, p.updated_at) let:project>
                <ProjectCard project=project editing=editing projects=projects revision=revision />
            </For>
        </div>
    }
}

/// One project summary card with its actions.
#[component]
fn ProjectCard(
    project: Project,
    editing: RwSignal<Option<Option<Project>>>,
    projects: RwSignal<Vec<Project>>,
    revision: RwSignal<u32>,
) -> impl IntoView {
    let name = project.name.clone();
    let description = project.description.clone();
    let repo_url = project.repo_url.clone();
    let demo_url = project.demo_url.clone();
    let type_label = project.project_type.label();
    let is_game = project.is_game;
    let used_ai = project.used_ai;
    let created = format_date_ms(project.created_at);
    let submitted = project.submitted_at.map(format_date_ms);
    let status = project.status;
    let can_edit = matches!(status, ProjectStatus::Draft | ProjectStatus::NeedsChanges);

    let ship_issues = validate_for_submission(&project.input(), SubmitAttestation::default());
    let missing = ship_issues.len();
    let issue_messages: Vec<String> = ship_issues.into_iter().map(|i| i.message).collect();

    let project_for_edit = project.clone();
    let start_edit = move |_| editing.set(Some(Some(project_for_edit.clone())));

    let id_del = project.id.clone();
    let do_delete = move |_| {
        let id = id_del.clone();
        spawn_local(async move {
            if let Ok(out) = delete_project(id).await {
                if out.ok {
                    projects.set(out.projects);
                    revision.update(|r| *r += 1);
                }
            }
        });
    };

    let id_un = project.id.clone();
    let do_unship = move |_| {
        let id = id_un.clone();
        spawn_local(async move {
            if let Ok(out) = unship_project(id).await {
                if out.ok {
                    projects.set(out.projects);
                    revision.update(|r| *r += 1);
                }
            }
        });
    };

    let ship_open = RwSignal::new(false);
    let ship_attest = RwSignal::new(false);
    let ship_hours = RwSignal::new(false);
    let ship_readme = RwSignal::new(false);
    let ship_id = StoredValue::new(project.id.clone());
    let ship_error = RwSignal::new(Option::<String>::None);
    let ship_busy = RwSignal::new(false);

    view! {
        <article class="card">
            <div class="card-top">
                <h3>{name}</h3>
                <span class=format!("status s-{}", status.as_str())>{status.label()}</span>
            </div>

            <p class="mu card-desc">
                {if description.is_empty() { "No description yet.".to_string() } else { description.clone() }}
            </p>

            <div class="tags">
                <span>{type_label}</span>
                {is_game.then(|| view! { <span>"game"</span> })}
                {used_ai.then(|| view! { <span>"uses AI"</span> })}
            </div>

            <dl class="card-meta">
                {(!repo_url.is_empty()).then(|| view! {
                    <div>
                        <dt>"Repo"</dt>
                        <dd><a href=repo_url.clone() target="_blank" rel="noopener">{repo_url.clone()}</a></dd>
                    </div>
                })}
                {(!demo_url.is_empty()).then(|| view! {
                    <div>
                        <dt>"Demo"</dt>
                        <dd><a href=demo_url.clone() target="_blank" rel="noopener">{demo_url.clone()}</a></dd>
                    </div>
                })}
                <div><dt>"Created"</dt><dd>{created}</dd></div>
                {submitted.map(|t| view! { <div><dt>"Submitted"</dt><dd>{t}</dd></div> })}
            </dl>

            <div class="card-actions">
                {can_edit.then(|| view! {
                    <button class="btn sm" on:click=start_edit>"Edit"</button>
                })}

                {match status {
                    ProjectStatus::Draft | ProjectStatus::NeedsChanges => view! {
                        <button class="btn primary sm" on:click=move |_| ship_open.update(|o| *o = !*o)>
                            "Submit"
                        </button>
                    }
                    .into_any(),
                    ProjectStatus::Submitted => view! {
                        <button class="btn ghost sm" on:click=do_unship>"Withdraw"</button>
                    }
                    .into_any(),
                    _ => ().into_any(),
                }}

                <button class="btn ghost sm danger" on:click=do_delete>"Delete"</button>
            </div>

            <Show when=move || ship_open.get()>
                <div class="ship-box">
                    <p class="k">"Before you submit"</p>
                    {if missing == 0 {
                        view! { <p class="mu ok">"Your project passes every check."</p> }.into_any()
                    } else {
                        let items: Vec<String> = issue_messages.clone();
                        view! {
                            <ul class="issues">
                                {items.into_iter().map(|m| view! { <li>{m}</li> }).collect_view()}
                            </ul>
                        }
                        .into_any()
                    }}
                    <label class="check">
                        <input
                            type="checkbox"
                            prop:checked=move || ship_attest.get()
                            on:change=move |ev| ship_attest.set(event_target_checked(&ev))
                        />
                        <span>"This isn't schoolwork or paid Hack Club work."</span>
                    </label>
                    <label class="check">
                        <input
                            type="checkbox"
                            prop:checked=move || ship_hours.get()
                            on:change=move |ev| ship_hours.set(event_target_checked(&ev))
                        />
                        <span>"I've logged at least 10 hours in Hackatime."</span>
                    </label>
                    <label class="check">
                        <input
                            type="checkbox"
                            prop:checked=move || ship_readme.get()
                            on:change=move |ev| ship_readme.set(event_target_checked(&ev))
                        />
                        <span>"My README describes the project in at least 100 words."</span>
                    </label>
                    {move || ship_error.get().map(|e| view! {
                        <p class="banner-err" role="alert">{e}</p>
                    })}
                    <button
                        class="btn primary sm"
                        on:click=move |_| {
                            if ship_busy.get_untracked() {
                                return;
                            }
                            ship_busy.set(true);
                            ship_error.set(None);
                            let id = ship_id.get_value();
                            let att = ship_attest.get_untracked();
                            let hrs = ship_hours.get_untracked();
                            let readme = ship_readme.get_untracked();
                            spawn_local(async move {
                                match submit_project(id, att, hrs, readme).await {
                                    Ok(out) if out.ok => {
                                        ship_open.set(false);
                                        projects.set(out.projects);
                                        revision.update(|r| *r += 1);
                                    }
                                    Ok(out) => {
                                        // Server-side checks (repo/demo/README) failed.
                                        let msg = if let Some(e) = out.error {
                                            e
                                        } else {
                                            out.issues
                                                .iter()
                                                .map(|i| i.message.clone())
                                                .collect::<Vec<_>>()
                                                .join(" ")
                                        };
                                        ship_error.set(Some(msg));
                                    }
                                    Err(e) => ship_error.set(Some(format!("Submit failed: {e}"))),
                                }
                                ship_busy.set(false);
                            });
                        }
                        disabled=move || {
                            ship_busy.get()
                                || !(ship_attest.get() && ship_hours.get() && ship_readme.get())
                        }
                    >
                        {move || if ship_busy.get() { "Checking…" } else { "Submit for review" }}
                    </button>
                </div>
            </Show>
        </article>
    }
}

/// Pick which Hackatime projects a project links.
///
/// When Hackatime is connected this is a dropdown of checkboxes (one per real
/// project, with tracked hours), so a player can tick several at once. A search
/// box filters the list, and the dropdown stays open while ticking. A manual
/// "add by name" fallback is always available for when Hackatime isn't
/// connected or a project isn't listed yet; the server verifies names on save.
#[component]
fn HackatimePicker(
    form: RwSignal<ProjectInput>,
    hackatime: RwSignal<HackatimeStatus>,
    git_add: RwSignal<String>,
    issues: RwSignal<Vec<ValidationIssue>>,
) -> impl IntoView {
    let filter = RwSignal::new(String::new());
    // Open state is kept in a signal so we can react to it in tests and keep
    // the trigger's aria-expanded in sync.
    let open = RwSignal::new(false);

    let field_error = move || {
        issues.with(|list| {
            list.iter()
                .find(|i| i.field == "hackatime_projects")
                .map(|i| i.message.clone())
        })
    };

    // Add a manually-typed name (fallback when Hackatime isn't connected).
    let add_manual = {
        move |_| {
            let name = git_add.get_untracked().trim().to_string();
            if !name.is_empty() {
                form.update(|f| {
                    let exists = f.hackatime_projects.iter().any(|p| p == &name);
                    if !exists && f.hackatime_projects.len() < 50 {
                        f.hackatime_projects.push(name);
                    }
                });
                git_add.set(String::new());
            }
        }
    };

    view! {
        <fieldset class="fieldset-group">
            <legend>"Hackatime projects"</legend>
            <p class="mu small">
                "Tick the projects you worked on in Hackatime so your tracked hours count toward this project."
            </p>

            // The linked count, so it's clear what's selected even when the
            // dropdown is closed.
            <p class="k">
                {move || {
                    let n = form.with(|f| f.hackatime_projects.len());
                    match n {
                        0 => "None selected yet.".to_string(),
                        1 => "1 project selected.".to_string(),
                        n => format!("{n} projects selected."),
                    }
                }}
            </p>

            // ── Dropdown of checkboxes (connected accounts only) ──
            {move || {
                let s = hackatime.get();
                if !s.connected || s.projects.is_empty() {
                    return ().into_any();
                }

                // Sort once by tracked time (most first) — stable and predictable.
                let mut all = s.projects;
                all.sort_by_key(|p| std::cmp::Reverse(p.seconds));
                let total = all.len();
                // The list must be re-derivable on each render (the `Show`
                // children below are `Fn`, not `FnOnce`), so keep it in a signal
                // and read it inside the nested closure rather than moving a
                // Vec into it.
                let options = RwSignal::new(all);

                view! {
                    <div class="ht-dropdown">
                        <button
                            class="ht-trigger"
                            type="button"
                            aria-expanded=move || if open.get() { "true" } else { "false" }
                            on:click=move |_| open.update(|o| *o = !*o)
                        >
                            <span>
                                {move || {
                                    let n = form.with(|f| f.hackatime_projects.len());
                                    if n == 0 {
                                        format!("Select from your {total} Hackatime projects…")
                                    } else {
                                        format!("{n} selected")
                                    }
                                }}
                            </span>
                            <span class="caret" aria-hidden="true">"▾"</span>
                        </button>

                        <Show when=move || open.get()>
                            <div class="ht-menu" role="group" aria-label="Hackatime projects">
                                <input
                                    class="ht-search"
                                    type="text"
                                    placeholder="Search projects…"
                                    prop:value=move || filter.get()
                                    on:input=move |ev| filter.set(event_target_value(&ev))
                                />

                                <div class="ht-list">
                                    {move || {
                                        // Recompute the filtered list each render:
                                        // a filtered-out Vec can't be moved into a
                                        // `Fn` closure, so derive it here from the
                                        // signals instead.
                                        let q = filter.get().trim().to_lowercase();
                                        let visible: Vec<_> = options
                                            .with(|all| {
                                                all.iter()
                                                    .filter(|p| {
                                                        q.is_empty()
                                                            || p.name.to_lowercase().contains(&q)
                                                    })
                                                    .cloned()
                                                    .collect()
                                            });
                                        if visible.is_empty() {
                                            return view! {
                                                <p class="mu small">"No projects match that search."</p>
                                            }.into_any();
                                        }
                                        let linked = form.with(|f| f.hackatime_projects.clone());
                                        visible.into_iter().map(|p| {
                                            let name = p.name.clone();
                                            let name_toggle = name.clone();
                                            let is_checked = linked.iter().any(|l| l == &name);
                                            view! {
                                                <label class="ht-option">
                                                    <input
                                                        type="checkbox"
                                                        prop:checked=is_checked
                                                        on:change=move |ev| {
                                                            let on = event_target_checked(&ev);
                                                            let n = name_toggle.clone();
                                                            form.update(|f| {
                                                                let exists = f.hackatime_projects.iter().any(|p| p == &n);
                                                                if on && !exists && f.hackatime_projects.len() < 50 {
                                                                    f.hackatime_projects.push(n);
                                                                } else if !on {
                                                                    f.hackatime_projects.retain(|p| p != &n);
                                                                }
                                                            });
                                                        }
                                                    />
                                                    <span class="name">{name.clone()}</span>
                                                    <span class="hrs">{format!("{:.1} h", p.hours())}</span>
                                                </label>
                                            }
                                        }).collect_view().into_any()
                                    }}
                                </div>

                                <div class="ht-menu-foot">
                                    <span class="mu small">
                                        {move || {
                                            let n = form.with(|f| f.hackatime_projects.len());
                                            format!("{n} of {total} projects selected")
                                        }}
                                    </span>
                                    <button class="btn sm" type="button" on:click=move |_| open.set(false)>
                                        "Done"
                                    </button>
                                </div>
                            </div>
                        </Show>
                    </div>
                }.into_any()
            }}

            // ── Manually linked chips ──
            {move || {
                let linked = form.with(|f| f.hackatime_projects.clone());
                if linked.is_empty() {
                    return ().into_any();
                }
                view! {
                    <div class="tags">
                        {linked.into_iter().map(|name| {
                            let n = name.clone();
                            view! {
                                <span class="chip">
                                    {name.clone()}
                                    <button
                                        class="x"
                                        type="button"
                                        aria-label=format!("Remove {name}")
                                        on:click=move |_| {
                                            let n = n.clone();
                                            form.update(|f| f.hackatime_projects.retain(|p| *p != n));
                                        }
                                    >
                                        "×"
                                    </button>
                                </span>
                            }
                        }).collect_view()}
                    </div>
                }.into_any()
            }}

            // ── Manual add fallback ──
            <details class="ht-manual">
                <summary class="mu small">"Add a project by name instead"</summary>
                <div class="row">
                    <input
                        type="text"
                        placeholder="project name"
                        prop:value=move || git_add.get()
                        on:input=move |ev| git_add.set(event_target_value(&ev))
                    />
                    <button class="btn sm" type="button" on:click=add_manual>"Add"</button>
                </div>
            </details>

            {move || field_error().map(|m| view! { <small class="err">{m}</small> })}
        </fieldset>
    }
}

/// Create/edit form. Runs the exact server-side validation live as the player
/// types, and again on save.
#[component]
fn ProjectForm(
    target: Option<Project>,
    projects: RwSignal<Vec<Project>>,
    editing: RwSignal<Option<Option<Project>>>,
    revision: RwSignal<u32>,
    hackatime: RwSignal<HackatimeStatus>,
) -> impl IntoView {
    let initial = target.as_ref().map(|p| p.input()).unwrap_or_default();
    let id = target.as_ref().map(|p| p.id.clone());
    let is_edit = id.is_some();

    // Restore an unsaved new-project draft (client only). Editing an existing
    // project never uses the draft, so a real project's data is never mixed
    // with a scratch draft.
    #[cfg(feature = "hydrate")]
    let initial = if is_edit {
        initial
    } else {
        load_draft().unwrap_or(initial)
    };

    let form = RwSignal::new(initial);
    let issues = RwSignal::new(parse_project_input(&form.get_untracked()).issues);
    let saving = RwSignal::new(false);
    let server_error = RwSignal::new(Option::<String>::None);
    let git_add = RwSignal::new(String::new());

    Effect::new(move |_| {
        let parsed = parse_project_input(&form.get());
        issues.set(parsed.issues);
    });

    // Autosave a new-project draft as the player types, so a reload (or an
    // accidental navigation) doesn't lose their work.
    //
    // Debounced with a generation counter rather than by storing a timer handle:
    // timer closures are not `Send`, so parking one in reactive storage pulls in
    // a `Send` bound that fails to compile on some toolchains. A plain `u64` in
    // a `StoredValue` is `Send`/`Sync`, and each scheduled save only runs if no
    // later edit has superseded it.
    #[cfg(feature = "hydrate")]
    {
        use std::time::Duration;
        let generation = StoredValue::new(0u64);
        Effect::new(move |_| {
            let snapshot = form.get();
            if is_edit {
                return; // never autosave edits over an existing project
            }
            let my_generation = generation.get_value().wrapping_add(1);
            generation.set_value(my_generation);
            set_timeout(
                move || {
                    // Only the most recent edit actually writes.
                    if generation.get_value() == my_generation {
                        save_draft(&snapshot);
                    }
                },
                Duration::from_millis(400),
            );
        });
    }

    let field_issue = move |name: &'static str| -> Option<String> {
        issues.with(|list| {
            list.iter()
                .find(|i| i.field == name)
                .map(|i| i.message.clone())
        })
    };

    let close = move |_| {
        // Closing discards the scratch draft too.
        #[cfg(feature = "hydrate")]
        if !is_edit {
            clear_draft();
        }
        editing.set(None);
    };

    let save = move |_| {
        if saving.get_untracked() {
            return;
        }
        saving.set(true);
        server_error.set(None);
        let input = form.get_untracked();
        let id = id.clone();
        #[cfg(feature = "hydrate")]
        let created = id.is_none();
        spawn_local(async move {
            let result = match id {
                Some(id) => update_project(id, input).await,
                None => create_project(input).await,
            };
            saving.set(false);
            match result {
                Ok(out) if out.ok => {
                    // The draft was turned into a saved project — clear it.
                    #[cfg(feature = "hydrate")]
                    if created {
                        clear_draft();
                    }
                    projects.set(out.projects);
                    revision.update(|r| *r += 1);
                    editing.set(None);
                }
                Ok(out) => {
                    issues.set(out.issues);
                    if let Some(e) = out.error {
                        server_error.set(Some(e));
                    }
                }
                Err(e) => server_error.set(Some(format!("Save failed: {e}"))),
            }
        });
    };

    view! {
        <section class="dash-card form-card">
            <div class="form-head">
                <h2>{if is_edit { "Edit project" } else { "New project" }}</h2>
                <button class="btn ghost sm" on:click=close>"Cancel"</button>
            </div>

            <form class="form-stack" on:submit=move |ev| { ev.prevent_default(); save(()); }>
                <label class="field">
                    <span>"Name"</span>
                    <input
                        type="text"
                        placeholder="Ferris CLI"
                        prop:value=move || form.with(|f| f.name.clone())
                        on:input=move |ev| {
                            let v = event_target_value(&ev);
                            form.update(|f| f.name = v);
                        }
                    />
                    {move || field_issue("name").map(|m| view! { <small class="err">{m}</small> })}
                </label>

                <label class="field">
                    <span>"Description"</span>
                    <textarea
                        rows="4"
                        placeholder="What does it do? What did you learn?"
                        maxlength=MAX_DESCRIPTION
                        prop:value=move || form.with(|f| f.description.clone())
                        on:input=move |ev| {
                            let v = event_target_value(&ev);
                            form.update(|f| f.description = v);
                        }
                    ></textarea>
                    {move || field_issue("description").map(|m| view! { <small class="err">{m}</small> })}
                </label>

                <label class="field">
                    <span>"Repository URL"</span>
                    <input
                        type="url"
                        placeholder="https://github.com/you/project"
                        prop:value=move || form.with(|f| f.repo_url.clone())
                        on:input=move |ev| {
                            let v = event_target_value(&ev);
                            form.update(|f| f.repo_url = v);
                        }
                    />
                    <small class="hint">"Needs at least an owner and a repo."</small>
                    {move || field_issue("repo_url").map(|m| view! { <small class="err">{m}</small> })}
                </label>

                <label class="field">
                    <span>"Demo URL"</span>
                    <input
                        type="url"
                        placeholder="https://you.itch.io/project"
                        prop:value=move || form.with(|f| f.demo_url.clone())
                        on:input=move |ev| {
                            let v = event_target_value(&ev);
                            form.update(|f| f.demo_url = v);
                        }
                    />
                    <small class="hint">"A live demo. A bare GitHub repo link is refused."</small>
                    {move || field_issue("demo_url").map(|m| view! { <small class="err">{m}</small> })}
                </label>

                <label class="field">
                    <span>"Thumbnail URL"</span>
                    <input
                        type="url"
                        placeholder="https://cdn.hackclub.com/…"
                        prop:value=move || form.with(|f| f.image_url.clone())
                        on:input=move |ev| {
                            let v = event_target_value(&ev);
                            form.update(|f| f.image_url = v);
                        }
                    />
                    <small class="hint">"Hack Club CDN only."</small>
                    {move || field_issue("image_url").map(|m| view! { <small class="err">{m}</small> })}
                </label>

                <label class="field">
                    <span>"Project type"</span>
                    <select
                        prop:value=move || form.with(|f| f.project_type.as_str().to_string())
                        on:change=move |ev| {
                            let v = event_target_value(&ev);
                            if let Some(t) = ProjectType::parse(&v) {
                                form.update(|f| f.project_type = t);
                            }
                        }
                    >
                        {ProjectType::ALL
                            .iter()
                            .map(|t| view! { <option value=t.as_str()>{t.label()}</option> })
                            .collect_view()}
                    </select>
                </label>

                <div class="row toggles">
                    <label class="check">
                        <input
                            type="checkbox"
                            prop:checked=move || form.with(|f| f.is_game)
                            on:change=move |ev| {
                                let c = event_target_checked(&ev);
                                form.update(|f| f.is_game = c);
                            }
                        />
                        <span>"This is a game"</span>
                    </label>
                    <label class="check">
                        <input
                            type="checkbox"
                            prop:checked=move || form.with(|f| f.used_ai)
                            on:change=move |ev| {
                                let c = event_target_checked(&ev);
                                form.update(|f| f.used_ai = c);
                            }
                        />
                        <span>"I used AI"</span>
                    </label>
                    <label class="check">
                        <input
                            type="checkbox"
                            prop:checked=move || form.with(|f| f.other_ysws)
                            on:change=move |ev| {
                                let c = event_target_checked(&ev);
                                form.update(|f| f.other_ysws = c);
                            }
                        />
                        <span>"Submitted to another YSWS"</span>
                    </label>
                </div>

                {move || form.with(|f| f.used_ai).then(|| view! {
                    <label class="field">
                        <span>"How did you use AI?"</span>
                        <textarea
                            rows="3"
                            prop:value=move || form.with(|f| f.ai_notes.clone())
                            on:input=move |ev| {
                                let v = event_target_value(&ev);
                                form.update(|f| f.ai_notes = v);
                            }
                        ></textarea>
                        {move || field_issue("ai_notes").map(|m| view! { <small class="err">{m}</small> })}
                    </label>
                })}

                {move || form.with(|f| f.other_ysws).then(|| view! {
                    <label class="field">
                        <span>"Where else did you submit it?"</span>
                        <textarea
                            rows="2"
                            prop:value=move || form.with(|f| f.other_ysws_notes.clone())
                            on:input=move |ev| {
                                let v = event_target_value(&ev);
                                form.update(|f| f.other_ysws_notes = v);
                            }
                        ></textarea>
                    </label>
                })}

                <HackatimePicker form=form hackatime=hackatime git_add=git_add issues=issues />

                {move || server_error.get().map(|e| view! {
                    <p class="banner-err" role="alert">{e}</p>
                })}

                {move || {
                    let list = issues.get();
                    (!list.is_empty()).then(|| view! {
                        <div class="issues-box">
                            <p class="k">"Fix these before saving"</p>
                            <ul class="issues">
                                {list.into_iter().map(|i| view! { <li>{i.message}</li> }).collect_view()}
                            </ul>
                        </div>
                    })
                }}

                <div class="row form-actions">
                    <button
                        class="btn primary"
                        type="submit"
                        disabled=move || saving.get() || !issues.with(|l| l.is_empty())
                    >
                        {move || {
                            if saving.get() {
                                "Saving…"
                            } else if is_edit {
                                "Save changes"
                            } else {
                                "Create project"
                            }
                        }}
                    </button>
                    <button class="btn ghost" type="button" on:click=close>"Cancel"</button>
                </div>
            </form>
        </section>
    }
}

/// Re-export so the router can point at this page directly.
pub use Dashboard as DashboardPage;
