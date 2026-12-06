# Things you need to do

Everything marked **done** is implemented in this repo. Everything under
"you need to do" is not, and each item says why it matters.

---

## 1. Register a Hack Club Auth app (required before login works)

The dashboard signs people in with Hack Club Auth (HCA) using **OpenID
Connect** and refuses every project call without a valid session.

1. Go to <https://auth.hackclub.com> → Developer Apps and create an app.
2. Set the **redirect URI** to exactly:
   ```
   https://<your-domain>/auth/callback
   ```
   For local development also add `http://127.0.0.1:3000/auth/callback` (or
   whichever port you use). HCA requires an exact match.
3. Copy the **client id** and **client secret**.
4. Put them in **`.env`** at the repo root (already created for you, and already
   gitignored):
   ```
   HCA_CLIENT_ID=...
   HCA_CLIENT_SECRET=...
   HCA_REDIRECT_URI=http://127.0.0.1:3000/auth/callback
   SESSION_SECRET=<paste the output of: openssl rand -hex 32>
   ```
   The server loads `.env` automatically at startup (via `dotenvy`). Real
   environment variables always take precedence over `.env`, so systemd/Docker
   deployments can keep using the environment. `.env.example` is the tracked
   template if you ever need to recreate the file.

   Prefer plain environment variables? That works too — just don't put a `.env`
   in place. A missing `.env` is fine; the server logs which source it used.

**Requested scopes:** `openid profile email slack_id verification_status`.

These are all **community-app-safe**. HCA restricts community apps to
`openid profile email name slack_id verification_status`; anything else
(`birthdate`, `address`, `phone`, `created_at`) needs HQ-official status and
would make HCA reject the whole authorize request. If you later get HQ status
and want the birthdate claim for age checks, add `birthdate` here
(`src/server/auth.rs`, `HCA_SCOPES`) *and* on the HCA app.

### How sign-in actually works (what this implements)

- `GET /auth/login` sends a random `state` + `nonce` (signed in a cookie) to
  HCA's `/oauth/authorize`.
- Back at `GET /auth/callback`, the code is exchanged at `/oauth/token`, then the
  returned **`id_token` is fully verified**: RS256 signature against HCA's JWKS
  (`/oauth/discovery/keys`), `iss`, `aud`, expiry, and the `nonce`. Only after
  that do we trust the claims. This is covered by real-keypair tests.
- The identity is stored in an HMAC-signed, httpOnly session cookie. The
  browser cannot read or forge it.

If `verification_status`'s `ysws_eligible` claim comes back `false`, the account
is refused at submit time (it can sign in and draft, but not ship). When the
claim is absent we don't block, because we can't judge what we weren't told.

**Local HTTP:** cookies are `Secure` by default, so they won't be stored over
plain `http://` except on localhost. If you use a non-localhost HTTP origin in
development, also set `OXIDIZE_INSECURE_COOKIES=1`.

After this, "Sign in with Hack Club" on `/dashboard` completes the round trip and
lands back on the dashboard signed in.

---

## 2. Storage

The store is a single JSON file (`data/projects.json`, override with
`OXIDIZE_DATA_FILE`). It's fine for one process and a demo, but it is not
concurrency-safe across replicas and has no migrations. Move it to Postgres
before real traffic: the `projects` table shape is in Pixl's
`apps/server/drizzle/*.sql` (`0000_new_hardball.sql`, `0009_project_journals.sql`,
`0010_project_ship.sql`, `0044_project_type.sql`, `0061_project_trial_link.sql`).
The store's function signatures were kept close to SQL statements, so the swap
is mostly mechanical.

---

## 3. Checks added in this pass (and what's still loose)

### Now enforced, server-side, at submit time
These call out to the network from the server (`src/server/remote.rs`), with
SSRF protection: every host is resolved and rejected if it points at a
private/loopback/link-local address, and redirects are followed by hand with
the host re-checked at each hop.

- **Repo is a real Git repository.** Known forges pass on URL shape; unknown
  hosts are probed over Git's `info/refs?service=git-upload-pack` endpoint,
  exactly like Pixl's `isGitRepoUrl`.
- **Demo is reachable.** A URL that doesn't answer (2xx/401/403) is refused.
- **README length.** GitHub repos need a README with at least 100 prose words
  (`readmeProseWordCount`, ported). Non-GitHub hosts are left to human review.
- Every network failure is a *soft* pass: a DNS blip or timeout never blocks a
  legitimate ship. Only a definite "no" blocks it.

### Also enforced, from the typed fields (live in the browser too)
- Name required (≤120 chars), description required and ≥50 chars to ship.
- Repo/demo must be http(s); dangerous schemes refused.
- Demo can't be a bare `github.com/user/repo` (releases pages are fine).
- Thumbnail must be a Hack Club CDN URL (https, no ports/credentials).
- At least one Hackatime project linked.
- AI notes required (≥10 chars) when AI was used.
- Eligibility attestation (not schoolwork/paid Hack Club work), 10-hour
  confirmation, and README confirmation.

### Still loose — your call
- **Images are URL-only.** No upload endpoint. Either paste a CDN URL or port
  Pixl's `routes/uploads.ts` + `imageValidation.ts` (magic-byte sniffing,
  decompression-bomb limits, EXIF stripping).
- **No deadline enforcement.** Pixl has a `submissionDeadline`; there is none
  here. Confirm whether Oxidize needs one.

---

## 3a. Hackatime (verified hours)

This is the piece that replaces the "I've logged 10 hours" checkbox with real
numbers. Everything is implemented; you just need to create the OAuth app.

### Create the app

At <https://hackatime.hackclub.com> → **New Application** (the screen you shared):

| Field | Value |
|---|---|
| Name | `Oxidize` |
| Redirect URIs | `http://127.0.0.1:3000/hackatime/callback` (local) and `https://<your-domain>/hackatime/callback` |
| Scopes | tick **`profile`** (default) and **`read`** |
| Confidential application | **keep ticked** — the secret is used server-side |

Then put the credentials in `.env`:

```
HACKATIME_CLIENT_ID=...
HACKATIME_CLIENT_SECRET=...
HACKATIME_REDIRECT_URI=https://<your-domain>/hackatime/callback
```

> The redirect URI here is **different** from the Hack Club Auth one
> (`/auth/callback`). They're two separate OAuth apps; don't mix them up.

### What it does

- A **Hackatime** card on the dashboard shows "Connect Hackatime". Clicking it
  goes to `/hackatime/connect`, which requires an existing sign-in, then sends
  you to Hackatime's consent screen with `state` bound to your account.
- `/hackatime/callback` exchanges the code (form-encoded, unlike HCA),
  **verifies the token belongs to you** by matching the Slack id from
  Hackatime's `profile` scope against your HCA `slack_id`, and stores it.
  A forwarded consent link therefore can't attach someone else's account.
- Once connected, the dashboard shows your total tracked hours and, in the
  project form, your real project names as one-click chips (typos are the usual
  cause of "0 hours tracked").
- At submit time, the server sums tracked seconds for the project's linked
  Hackatime names and **refuses the ship if it's under the 10-hour minimum**.
  If Hackatime can't be reached, the ship falls back to the attestation rather
  than failing on a network blip.

### Caveats you should know

- **Tokens are stored on the server** in the same JSON file as projects
  (`hackatime_tokens`, keyed by HCA id), which is gitignored. Treat
  `data/projects.json` as a credential store: restrict its file permissions and
  encrypt it (or move to Postgres with encryption at rest) before real users.
- Hours are **lifetime totals per project name**, not clipped to the Oxidize
  event window. Pixl clips to a cutoff with per-span queries. If you need the
  cutoff, that's the next step — it requires the spans endpoint and a
  `HACKATIME_CUTOFF` date.
- The check is keyed on the linked project **names**. If a player renames a
  Hackatime project after linking, it stops matching. The error message says so.

---

## 4. Reviewer panel / system

Deliberately not built, per your request. The model supports it: `ProjectStatus`
has `NeedsChanges`/`Approved`/`Rejected`, evidence locks while in review, and
`unship` only works before review starts.

---

## 5. Deploying

This is an **SSR app**: the "client" (WASM + CSS + public assets in
`target/site`) is served by the Rust server in `target/release/oxidize`. They
deploy together as one directory.

### Automated: GitHub Actions

**One workflow**, `.github/workflows/ci.yml`, with a single linear pipeline so
the project is **compiled exactly once** per push:

```
checks ──► build ──► e2e ──► deploy
```

| Job | What it does |
|---|---|
| `checks` | `cargo fmt --check`, `clippy -D warnings`, unit tests, `cargo audit` |
| `build` | **The only compile.** `cargo leptos build --release` + the mock auth binary, packaged as a `app.tar.gz` artifact (server binary + `site/` bundle + mock). Also builds the mock so e2e doesn't recompile. |
| `e2e` | Downloads the artifact and runs Playwright against the prebuilt binary. No Rust compile. |
| `deploy` | Downloads the same artifact and uploads it over SSH. No compile. |

Caching: `Swatinem/rust-cache` with a shared key across jobs, plus `actions/cache`
for the `cargo-leptos`/`cargo-audit` binaries and the Playwright browsers, so
warm runs don't re-download tools.

The old setup had two workflows that both triggered on push to `main` (and one
re-invoked the other), so a single push ran CI twice and built the project three
times. That's gone — `deploy.yml` was folded into `ci.yml`.

**Runner is pinned to `ubuntu-24.04`.** Playwright's browser deps genuinely
needed this: on a newer Ubuntu `libasound2` is a virtual package (`libasound2t64`)
and `playwright install --with-deps` fails. The e2e job also installs the exact
libs explicitly so it survives runner-image drift.

To enable the SSH deploy, add these **repository secrets** and a
`DEPLOY_URL` **variable** (Settings → Secrets and variables → Actions):

| Name | Type | Meaning |
|---|---|---|
| `DEPLOY_HOST` | secret | hostname/IP of the server |
| `DEPLOY_USER` | secret | SSH user |
| `DEPLOY_SSH_KEY` | secret | private key (PEM) with access to the host |
| `DEPLOY_PORT` | secret | SSH port (optional, defaults to 22) |
| `DEPLOY_PATH` | secret | install dir (optional, defaults to `/opt/oxidize`) |
| `DEPLOY_URL` | variable | public URL, shown on the deployment (optional) |

The deploy unpacks each build into `$DEPLOY_PATH/releases/<sha>` and flips a
`current` symlink, then restarts `oxidize.service` if that systemd unit exists.
Create the unit once on the host, e.g. `/etc/systemd/system/oxidize.service`:

```ini
[Unit]
Description=Oxidize
After=network.target

[Service]
User=oxidize
WorkingDirectory=/opt/oxidize/current
Environment=LEPTOS_OUTPUT_NAME=oxidize
Environment=LEPTOS_SITE_ROOT=site
Environment=LEPTOS_SITE_PKG_DIR=pkg
Environment=LEPTOS_SITE_ADDR=127.0.0.1:3000
# HCA config — keep secrets out of the unit file itself:
EnvironmentFile=/opt/oxidize/oxidize.env
ExecStart=/opt/oxidize/current/oxidize
Restart=on-failure

[Install]
WantedBy=multi-user.target
```

Put `HCA_CLIENT_ID`, `HCA_CLIENT_SECRET`, `HCA_REDIRECT_URI`, `SESSION_SECRET`
and `OXIDIZE_DATA_FILE=/opt/oxidize/data/projects.json` in
`/opt/oxidize/oxidize.env`. Put it behind a reverse proxy (Caddy/nginx) that
terminates TLS — the session cookie is `Secure` + `HttpOnly`.

### Adapting the deploy step to another host

The build and packaging steps don't care where the artifact goes, so swap only
the `deploy` job in `ci.yml`:

- **Fly.io / Render / Railway / a container registry:** add a `Dockerfile` that
  copies the `app.tar.gz` contents in, and replace the SSH step with that
  platform's action or `docker push`. The app needs `LEPTOS_SITE_ROOT=site` set
  relative to the working directory (the tarball layout already matches that).
- **Just want the files:** every run uploads `oxidize-app` as a workflow
  artifact; download it from the run's **Artifacts** section.

### Why GitHub Pages can't host this

Pages serves **static files only**. Oxidize is a server-rendered app: `/dashboard`
calls Rust server functions (`/api/create_project`, …), and login is a
server-side OAuth callback (`/auth/login` → `/auth/callback`, plus
`/hackatime/callback`). Those need a running process, so the deployable unit is
the server binary — which is what the pipeline ships. (Only the marketing page at
`/` could be prerendered static, but the app as a whole cannot.)

### Manual deploy

```sh
cargo leptos build --release
mkdir -p dist/site && cp target/release/oxidize dist/oxidize && cp -r target/site/. dist/site/
# copy dist/ to the server, run ./oxidize with LEPTOS_SITE_ROOT=site
```

If you run the binary from anywhere other than the repo, always set
`LEPTOS_OUTPUT_NAME`, `LEPTOS_SITE_ROOT`, `LEPTOS_SITE_PKG_DIR` and
`LEPTOS_SITE_ADDR` explicitly (the artifact layout above assumes
`LEPTOS_SITE_ROOT=site`).

### Build notes

- `Cargo.lock` **is committed** now (it was gitignored). This is an application,
  so a locked graph is what makes builds reproducible and lets `cargo audit`
  check exactly what ships. Keep it committed.
- Release builds need `#![recursion_limit = "512"]` (already set in `lib.rs` and
  `main.rs`) because the home page's view tree is deep enough to overflow
  rustc's default limit in release mode. Don't remove it.

---

## 6. Production hardening (what this pass changed)

You said you're treating this as production, so here's what was audited and
changed.

### Security

- **Dependency audit.** Added `./scripts/audit.sh` (wraps `cargo-audit`) and
  wired it into CI as a required step. It fails on any known vulnerability.
  - Removed a real advisory: the dev-only `rsa` crate had RUSTSEC-2023-0071
    (Marvin timing attack). It never shipped, but it's gone now — the RSA test
    keypairs are committed fixtures (`testdata/`), so no key generator is
    linked.
  - The only remaining advisory is `paste` (unmaintained, no known
    vulnerability, transitive build-time proc-macro from Leptos). It's
    documented in `audit.toml`; `./scripts/audit.sh --strict` still fails on it
    if you want zero warnings.
- **Secrets on disk.** The JSON store now writes the file `0600` on Unix
  (owner-only), because it holds Hackatime access tokens. `fsync` before rename
  so a crash can't leave a half-written store.
- **Request size limits.** A 1 MiB body cap at the router, plus a 64 KiB
  aggregate-payload check in the create/update handlers.
- **Separate OAuth state cookies.** A Hackatime connect can no longer clobber an
  in-flight Hack Club Auth login in another tab.
- **No `unsafe`,** and the only `expect`s on request paths are on static URL
  literals and HMAC key construction (which accepts any length).

### Server-side enforcement (client checks are now defense-in-depth only)

Every rule the browser applies is re-run on the server, and the server adds
checks the browser can't do:

- `create`/`update`/`submit` all call `parse_project_input` /
  `validate_for_submission` server-side — a forged client that skips the JS is
  still refused. Covered by a test that posts malicious input straight to the
  store.
- **Linked Hackatime names are verified against the player's real account** on
  save (not just submit). A name that isn't in their account is rejected — the
  usual cause is a typo. Soft-passes if Hackatime is unreachable.
- **Tracked hours are verified** at submit when Hackatime is connected, and this
  runs even under `OXIDIZE_SKIP_REMOTE_CHECKS` (that flag is for flaky liveness
  probes, never payout integrity).
- Field caps (name/description/URLs/AI notes) and the Hackatime list cap
  (50 names × 200 chars) are all applied server-side.

### UI consistency

- Shared card surface: project cards and full-width panels now use the same
  padding/radius.
- Renamed the leftover `hw` fieldset class (from the removed hardware track) to
  `fieldset-group`.
- Connection-state pills use their own `s-on`/`s-off` classes instead of
  borrowing project-status colors.

### The reported bugs (all fixed)

1. **Many Hackatime projects broke the field.** The old chip container didn't
   wrap and had no cap. It's been replaced entirely by a checkbox dropdown (see
   below), and the manually-linked chip container wraps.
2. **Selected projects stayed in the suggestions.** The dropdown reflects
   checked state, so a selected project shows as ticked rather than offered
   again; unticking removes it.
3. **Text boxes overflowed the card** (the screenshot with a 3000-char
   description). Root cause: the form reused the code-editor's `.stack` class,
   which is `width: max-content`, so long values pushed inputs past the card.
   Fixed by renaming the form's class to `.form-stack` (a proper
   `minmax(0, 1fr)` grid) **and** adding `min-width: 0` to fields and inputs so a
   long unbroken string can never widen its container. Verified with a
   worst-case test (400-char name, 3000-char description, 400-char unbroken URL)
   asserting 0px overflow at 1920px wide.

### Hackatime project selection is now a checkbox dropdown

Instead of a wall of chips, the form shows a dropdown of **checkboxes** — tick
as many projects as you like. It has a search box, shows each project's tracked
hours, updates the trigger to "N selected", and keeps already-ticked projects in
sync. A manual "add by name" fallback remains for when Hackatime isn't connected.
Covered by `end2end/tests/form.spec.ts`.

### Login & draft persistence

So people don't have to keep re-doing things:

- **Login persists** in an httpOnly session cookie with a 30-day lifetime
  (verified across a simulated browser restart). The cookie's `Secure` flag is
  now decided per request: on when HTTPS is detected (via `X-Forwarded-Proto`,
  or a non-localhost `Host`), off for localhost/HTTP. Previously a blanket
  `Secure` flag meant the browser silently dropped the cookie over plain HTTP,
  forcing a re-login every request — that was the "keep doing stuff" cause.
- **Unsaved new-project drafts persist** to `localStorage` as you type
  (debounced), so a reload or accidental navigation doesn't lose your work. The
  draft is cleared on save or cancel and is never used when editing an existing
  project.

### Still your call

- **Hackatime tokens live in the JSON file** (now `0600`). Before real volume,
  move to Postgres with encryption at rest, or encrypt the token column.
- **Hours aren't clipped to an event window** — lifetime per-project totals.
  See §3a caveats.
- **Drafts are per-browser, unencrypted.** They hold only what the player typed
  (no tokens). If you later add more sensitive fields, gate the autosave.
- **Signed-in state still has a tiny load step.** The server can't read the
  cookie during the first SSR pass without threading identity through Leptos
  context; the page renders a skeleton for a moment then shows the board. Making
  the server render the real state is a contained change
  (`leptos_routes_with_context`) if you want to remove that flash entirely.

---

## What I removed this pass

- **Tier system** — gone from the model, form, validation and cards.
- **Hardware track** — gone from the model, form, and all ship checks
  (funding, BOM, finished-build video, CAD viewer). Project types are now
  software-only.
