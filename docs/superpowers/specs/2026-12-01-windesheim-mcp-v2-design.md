# windesheim-mcp v2 — design

Date: 2026-12-01 · Status: approved design, pre-implementation · Branch: `v2` (v1 = Python/Playwright, tag `v1`)

## 1. Goal

Rebuild windesheim-mcp from scratch in Rust as a fast, browser-free MCP server that any Windesheim student can
install in one step. It gives an AI agent correct, complete access to the student's own data on Ans, Brightspace and
mijn.windesheim.nl, plus a small set of confirmed write actions.

### Why a rewrite

- v1 drives a headless Firefox for login and for every Ans request: heavy on RAM/CPU and slow.
- v1 misses data: the Ans `go_to` link opens the *Uploads* tab even when a result exists, and v1 concluded
  "not graded yet" (a graded 8/8 assignment showed as submitted).
- v1 blamed "logged in elsewhere" on plain HTTP. The real cause is Ans allowing **one session per user**.
- Installing needs Python, uv and a Playwright browser.

### Decisions

| Topic | Decision |
|---|---|
| Audience | Windesheim students only; all hosts and IdP details are fixed in code |
| Language | Rust (edition 2024), single static binary per OS |
| Browser | None. Everything over HTTP (verified in a spike, §3) |
| Sources | Ans, Brightspace, mijn.windesheim.nl. **Outlook excluded** (§3.5) |
| Write actions | Ans upload + submit, Brightspace submit; all confirmed (mark announcements read: dropped, §10) |
| UI screens (MCP Apps) | Removed. Text + structured JSON only |
| Personal vault sync | Not in the server. Scripts use the CLI mirror (§6.4) |
| Multiple AI clients | Shared encrypted session on disk with a file lock; no daemon |
| Credentials | Password in the OS keychain; session kept alive as long as the sites allow |
| Distribution | GitHub Releases binaries + `.mcpb` bundles + official MCP Registry |
| Repo | Same repo, branch `v2`, replaces `main` at release |

### Non-goals

Other schools; Outlook/mail; Teams; any action that changes data other than the confirmed write actions; a GUI.

## 2. Standards and dependencies

- **MCP spec 2026-07-28** (stateless core, `server/discover`, cacheable list results with `ttlMs`/`cacheScope`,
  MRTR elicitation, Tasks as official extension), backwards compatible with **2025-11-25** clients.
- **rmcp 3.12** (official Rust SDK), features `server`, `macros`, `schemars`, `elicitation`, `transport-io`.

Features used:

| Feature | Use |
|---|---|
| Tool annotations | `readOnlyHint` on all reads; `destructiveHint` on `ans_submit` and `bs_submit`; `idempotentHint` where true |
| `outputSchema` + `structuredContent` (`Json<T>`) | Every tool returns typed JSON plus a short text summary |
| Elicitation (form mode) | Confirmation of write actions; entering a 6-digit 2FA code |
| Tasks extension | `login` (waits for Authenticator), large downloads, building the search index |
| Resources / resource links | Files as `windesheim://ans/...` and `windesheim://bs/...` links, fetched on demand |
| Cacheable results | Course lists, schedule, content trees cached briefly |
| Prompts | `weekplanning`, `feedback_samenvatting` |

Fallback when a client lacks elicitation or tasks: write tools first return a preview; a one-time
confirmation code appears only on the student's screen (desktop notification), never in the tool result, so
the agent cannot confirm for the student. Calling again with that code as `confirm_token` performs the
action. `login` returns the 2FA number in its first result and a `login_wait` tool completes it.

Rust crates (latest stable on 2026-12-01): `tokio` 1.54, `reqwest` 0.13 (rustls) + `reqwest_cookie_store` 0.10 +
`cookie_store` 0.22, `scraper` 0.29, `serde`, `schemars` 1.2, `keyring` 4.2, `chacha20poly1305` 0.11,
`fd-lock` 4, `thiserror` 2, `clap` 4.6, `tracing`, `directories`, `notify-rust`; tests: `insta` 1.49, `wiremock` 0.6.
Toolchain: rustc 1.99, MSRV = rmcp's (1.88) or higher as needed.

## 3. Spike findings (2026-12-01, real account, plain HTTP)

Browser user agent: a current Firefox UA string. All flows below worked end to end without a browser.

### 3.1 Login (ADFS + Azure MFA)

1. Ans start: `GET https://ans.app/saml/surf/index?idp_sso_target_url=https://engine.surfconext.nl/authentication/idp/single-sign-on/key:20230503/7c588283e83a906442b0591b722db36b`
   → SURFconext → `sts.windesheim.nl/adfs/ls/?SAMLRequest=…`.
2. ADFS page has `form#loginForm` with `UserName`, `Password`, `AuthMethod=FormsAuthentication`, `Kmsi`.
3. After the password, ADFS shows `form#options` (method choice: `AzureMfaAuthentication` or `ADFS.SCSA` =
   SURFnet TFA). POST `AuthMethod=AzureMfaAuthentication`.
4. The MFA page holds the 2-digit number (`#validationEntropyNumber`, fallback: lone 2-digit text node) and a
   `form#loginForm` with `AuthMethod`, `Context`, `complete=False`, `__EVENTTARGET`.
5. Poll like the page's own JavaScript (`AutoSubmit()`): every 2.5 s POST **only** `AuthMethod` and `Context` to the
   page URL, taking the new `#context` from each response. When a response has `#complete` = `True`, submit the
   original `loginForm` (still `complete=False`) with the newest Context; that answers with the `SAMLResponse`
   auto-post. Timeout 150 s. Re-posting the *whole* form on every poll makes ADFS start new MFA pushes (found in
   phase 1 live test, 2026-12-01); the spike happened to work because it was approved quickly.
6. Follow auto-submit forms: ADFS → `engine.surfconext.nl/authentication/sp/consume-assertion` →
   `ans.app/saml/surf/consume` → logged in.
7. Code variant (TOTP/hardware token): `#verificationCodeInput` + `#signInButton`, error text in `#errorText`,
   max 3 attempts (behaviour known from v1).

Auto-submit forms must be parsed with a real HTML parser: `wresult` values contain unescaped `>`.

### 3.2 Ans

- HTML only (Rails + Turbo); `/results/{id}.json` returns only id/timestamps. Parse HTML.
- Useful pages: `/universities/178/courses/716245/assignments`, `/results/{result_id}` (scores per question +
  links to `/…/grading/view/{id}?nav=result`, `/…/results/{id}/files`, `/…/results/{id}/objectives`),
  `/my/results` (recent results feed; older via `/my/results.turbo_stream?month=YYYY-MM-DD`),
  `/my/schedule?date=…` (planning, links `/routing/assignments/{id}`), `/uploads/{id}/download`.
- The assignment's Uploads page links the result as `/results/{id}`; use that, never infer status from the tab.
- One session per user: a new login ends the other session (`/users/sign_in?reason=session_limited`). The session
  cookie `__Host-ans_session` rotates on every response and must be stored after each request.

### 3.3 Brightspace

- `GET /d2l/login` with a live ADFS session goes straight to an auto-submit `SAMLResponse` (no 2FA) → SURFconext
  → `/d2l/lp/auth/login/samlLogin.d2l` → `/d2l/shibbolethSSO/lelogin.d2l` (JS redirect) →
  `GET /d2l/lp/auth/login/ProcessLoginActions.d2l` → `/d2l/home`.
- Valence API then works with cookies (`/d2l/api/lp/1.43/users/whoami`, enrollments, …).

### 3.4 mijn.windesheim.nl

- Angular SPA, config at `/assets/config/config.json`: Entra tenant `e36377b7-70c4-4493-a338-095918d327e9`,
  client `65c5ba5a-cc2d-4778-bdbe-5ea6c96383b2`, redirect `https://mijn.windesheim.nl/auth`,
  API `https://graph-windesheim.azurewebsites.net/api/graphql`, scope
  `api://65c5ba5a-cc2d-4778-bdbe-5ea6c96383b2/Studenten_Role_Test`.
- Entra is federated to the same ADFS. Auth code + PKCE: authorize → ADFS (SSO, no 2FA) → WS-Fed `wresult`
  form to `login.microsoftonline.com/login.srf` → `CmsiInterrupt` (POST `/appverify` with `ContinueAuth=true`,
  `ctx`, `flowToken`, `canary`) → `KmsiInterrupt` (POST `/kmsi`, `LoginOptions=1`) → `form_post` with `code` →
  token endpoint with `Origin: https://mijn.windesheim.nl`. Token has `amr: [pwd, mfa]`.
- GraphQL requires header `X-App-Version: 3.0.0` (else "Je applicatie is verouderd").
- Queries available include `schedule(fromDate,toDate,sources)`, `latestTestResults`, `testResultsOrw`,
  `studyProgressWOS`, `studyPlan`, `results`, `news`, `announcements`, `userMessages`, `me`, `profile`.
  Introspection is enabled; generate a schema snapshot for typed queries.

### 3.5 Outlook (excluded)

User consent for third-party apps is blocked by Windesheim (AADSTS90094) and Thunderbird's app is disabled
(AADSTS7000112). Mail is only reachable by impersonating Microsoft's own Outlook web client, whose token can also
send and delete mail. That bypasses a deliberate school policy, may violate Microsoft's terms and can break at any
time, so Outlook is out of scope until an official route exists.

### 3.6 Session lifetimes

- Microsoft: `ESTSAUTHPERSISTENT` 90 days (after KMSI) → silent Entra re-auth for mijn.windesheim.
- ADFS: session cookies only (KMSI does not produce a persistent cookie) → Ans/Brightspace need a full login
  with 2FA once the ADFS SSO session lapses (hours to a day).

## 4. Architecture

One binary, `windesheim-mcp`, from a Cargo workspace:

| Crate | Responsibility | Depends on |
|---|---|---|
| `wh-http` | Shared HTTP client (UA, timeouts, retry), HTML form parser, auto-submit follower | `reqwest`, `scraper` |
| `wh-auth` | ADFS login + MFA (number/code), SAML/WS-Fed, SURFconext, Entra interrupts, PKCE token exchange | `wh-http` |
| `wh-session` | Encrypted shared session store, file lock, keychain access, re-auth ladder | `wh-auth`, `keyring`, `fd-lock`, `chacha20poly1305` |
| `wh-ans` | Ans client + pure HTML parsers; upload/submit | `wh-session` |
| `wh-brightspace` | Valence client; dropbox submit; mark read | `wh-session` |
| `wh-mijn` | GraphQL client for mijn.windesheim.nl | `wh-session` |
| `wh-core` | Cross-source logic: `whats_new`, `deadlines`, `schedule`, `search` index | source crates |
| `wh-mcp` | rmcp server: tools, prompts, resources, confirmation flow, task handling | all above |
| `windesheim-mcp` (bin) | CLI: `serve` (default), `setup`, `login`, `status`, `logout`, `doctor`, tool mirror | `wh-mcp`, `clap` |

Data flow: tool call → `wh-mcp` → source client → `wh-session::get(source)` → valid cookies/token (re-auth if
needed) → HTTP → parser → typed struct → `structuredContent` + text.

Parsers are pure functions `fn(&str) -> Result<T, ParseError>` so they can be snapshot-tested on fixtures.

## 5. Tools

Read-only unless marked ✍️ (requires confirmation).

| Group | Tool | Notes |
|---|---|---|
| Session | `login` | Task. First update carries the 2FA number (+ OS notification); code via elicitation |
| | `login_wait`, `login_code` | Fallbacks for clients without tasks / elicitation |
| | `status` | Account, per-source session state, expected expiry |
| | `logout` | Clears session (keeps password unless asked) |
| Overview | `whats_new(since?)` | New results (Ans + Osiris), announcements, messages, news, new assignments; per-source "last seen" markers |
| | `deadlines(from?, to?)` | Ans + Brightspace assignments and calendar, merged and sorted |
| | `schedule(from?, to?)` | Timetable from mijn.windesheim |
| | `search(query, sources?)` | Local index over titles and file names of course content, folders, assignments, announcements |
| Ans | `ans_assignments(course?, status?)` | |
| | `ans_result(assignment)` | Points per criterion, chosen level, all level descriptions, teacher comments, files |
| | `ans_download(file)` | Returns path or resource link |
| | ✍️ `ans_upload(assignment, path)` | |
| | ✍️ `ans_submit(assignment)` | `destructiveHint` |
| Brightspace | `bs_courses(all?)`, `bs_content(course, path?)`, `bs_download(item, dir?)` | `item`: the `download` reference the read tools give |
| | `bs_assignments(course?)`, `bs_grades(course?)`, `bs_announcements(course?, since?)`, `bs_calendar(from?, to?)` | No read state in Valence, so `since` instead of `unread` |
| | ✍️ `bs_submit(course, folder, path)` | `destructiveHint`: a student cannot withdraw a submission |
| mijn | `study_progress`, `official_results(course?)`, `mijn_news(kind?, since?)` | `mijn_news` = news + announcements + personal messages |
| Prompts | `weekplanning`, `feedback_samenvatting` | |

Tool names and descriptions in English; source data passed through as-is (mostly Dutch).

**Update (decision 2026-12-13, author):** `ans_upload` runs without confirmation (an upload is not a
submission); only `ans_submit` and `bs_submit` are confirmed, and the code is 4 digits instead of 8 Crockford
base32 characters. Every other rule below stays (binding, single use, 3 codes per action per 10 minutes).

**Confirming writes (decision 2026-12-02, author).** `ans_upload`/`ans_submit` show a summary (assignment,
course, file names and sizes; Ans text quoted and escaped) in a form. Only when the client cannot show forms
(no form elicitation, or protocol 2026-07-28, which forbids server-to-client requests) does the server issue a
code: 8 Crockford base32 characters (≈40 bits), bound to the exact action (assignment, canonical path, size,
mtime, device and inode; or the ids of the files on Ans), single use (every attempt uses it up, and a wrong
code withdraws the action's code), valid 10 minutes, shown only as a desktop notification. At most 3 codes
are issued per exact action in 10 minutes (used or not); a fourth request is refused, so an agent cannot keep
asking for codes. When no notification can be shown (headless, no notification daemon), the tool refuses: "use
an MCP client that supports confirmation forms"; the code is never returned to the agent. Every other form
failure (declined, unticked, timeout, unparsable answer, no content, transport error) counts as cancelled:
nothing is sent and no code is issued. The server's default options show no code at all; `serve` sets the
desktop notifier explicitly (tests never pop a real notification).

*Threat model.* The code only proves the student's consent against an agent that cannot read the student's
screen or desktop notifications: an agent with local shell access (it can read the notification daemon's
history, take screenshots or call the server's own code paths) can obtain the code, and against such an agent
the code is no guarantee. The real guarantee is the confirmation form (elicitation), which the MCP client shows
to the student outside the agent's control. The code is a fallback for clients without forms.

`ans_upload` never uploads a file from the server's own state dir (session, key file, downloads, page
outlines) or config dir, also not through a symlink. A single-file assignment (`data-js-multiple="false"`)
with a file already there says in the summary "this replaces <name>": Ans' page script does not read that
attribute (Dropzone gets no `maxFiles`), so the summary also says to remove the old file in Ans if Ans keeps
both.

**Downloads (decision 2026-12-02, author).** `ans_download` may save into any absolute directory the call
names (no confinement); the default stays `<state_dir>/downloads`. Mitigations: an existing file is never
overwritten (hard link or `create_new` reservation, ` (1)` suffixes), the file name is Ans' name made safe
(last path component, no control or reserved characters, no device names, length-capped), and a failed or
cancelled download leaves no partial file. What is downloaded is decided by Ans: the tool only takes an upload
id or an `/uploads/{id}` link on Ans (links to other hosts are refused), and asks Ans (with the session, under
the session lock, without following the redirect) where that file is. Ans' redirect target must be https (a
test server's own scheme in tests), carry no user info and not be a loopback, private, link-local or other
internal address; host names are not resolved for this check. The file itself is then fetched outside the
session lock by a client without cookies (redirects limited and checked the same way), so the file host never
gets Ans' session and other tool calls go on meanwhile. A web page from Ans where the file should be is a
changed site, not a saved file.

**Transfers and the session lock.** Downloads and uploads hold the session lock only for their Ans requests.
An upload reads the uploads page and its signed object store form under the lock (a read, retried after a
silent re-login), posts the file to the object store outside the lock with a cookie-less client (the form's
own signature authorises it; the form's action passes the same address check as a download target), then
tells Ans (`POST /uploads`) and re-reads the page with `with_session_once`. A failure before Ans is told is a
refusal (nothing registered, retrying is safe); a failure from that request on is "unconfirmed" with the stage
(check `ans_result` before trying again). A submit runs once as a whole.

**Results.** A question with points and no rubric levels is valid (no levels, no chosen level); "no selected
level" is an error only when levels exist. A grading view that cannot be read does not fail `ans_result`: that
question keeps the result page's points and says why in `detail_unavailable`.

## 6. Login and session

### 6.1 Setup

`windesheim-mcp setup` asks for the student number (`s1234567` → `s1234567@student.windesheim.nl`) and the
password, stores the password in the OS keychain (Windows Credential Manager, macOS Keychain, Linux Secret
Service). `WINDESHEIM_PASSWORD` (non-empty) wins over the keychain (also how `.mcpb` `user_config` passes it);
without it the keychain is used, and a keychain error is reported as such. On systems without a usable keychain
the session key lives in `session.key` in the state dir (32 random bytes, 0600, state dir 0700); `doctor` shows
which key storage is in use.

### 6.2 Session store

- One file in the platform state dir (`directories`), encrypted with ChaCha20-Poly1305; key in the keychain;
  file mode 0600.
- Contents: cookie jar (ADFS, SURFconext, Ans, Brightspace, Microsoft), Entra tokens, timestamps, version.
- `fd-lock` around read-modify-write. Ans requests hold the lock for the request and save the rotated cookie
  immediately, so several server processes share one Ans session.
- In front of the lock file, each process has an in-process FIFO queue (a tokio mutex, no timeout): parallel tool
  calls of one server wait their turn instead of polling the file lock and timing out. The 30 s lock-file wait
  (`LockTimeout`: "the session is busy in another windesheim-mcp process") only applies between processes. The
  session key is read, or created on first run, under the same lock.

### 6.3 Re-auth ladder

1. Use the current session.
2. Silent ADFS SSO (no 2FA) for Ans/Brightspace.
3. Silent Entra re-auth via the persistent Microsoft cookie for mijn.windesheim.
4. Otherwise return `login_required` telling the agent to call `login`.

Ans logins happen only when needed; when a login ends the browser's Ans session, the tool says so. The `login`
tool therefore returns `already_logged_in` (without a new login) while every source works or renews without 2FA,
unless it is called with `force: true`.

One 2FA round per login: a second Entra `ConvergedTFA` page in the same authorize is `site_changed` (with a
dump), never a second BeginAuth (a second push to the student).

### 6.3.1 Verification codes over MCP

- Clients on protocol 2025-11-25 with form elicitation get a code form from `login` (capped at 50 s, then
  `code_required`). This is deliberate: the one-time code goes from the student straight to the server instead of
  through the model. The MCP spec forbids form mode for sensitive information; a short-lived OTP is borderline
  (useless after a minute, never the password), and the alternative routes it through the model's context.
- Clients without elicitation, and every 2026-07-28 client (no server-to-client requests; rmcp refuses them),
  get `code_required` and send the code with `login_code`. An in-process test pins this for 2026-07-28.

### 6.4 CLI mirror

Every tool is also a subcommand with `--json` output (e.g. `windesheim-mcp ans result <id> --json`) for scripts.

## 7. Errors and testing

Errors (`thiserror`): `LoginRequired`, `WrongPassword`, `MfaDenied`, `MfaTimeout`, `SiteChanged { page, detail }`,
`Upstream { status }`, `NotFound`, `ConfirmationRequired`. Tool errors are `isError` results with a clear message
and next step.

Parsers never guess. Missing expected structure → `SiteChanged`, with a structural outline of the page saved in the debug dir (`<state_dir>/debug/login-<millis>-<n>.txt`, owner-only, newest 20 kept): elements with id/class/name/type and URLs without query or fragment, form values only as their length, scripts only as size plus `$Config` key names, short visible text with e-mail addresses and student/staff numbers removed.

Tests:
- Parser snapshot tests (`insta`) on anonymised fixtures from the spike; a scrubber removes names and numbers.
- Login flows (ADFS → SURFconext → Ans/Brightspace; Entra) against `wiremock`.
- MCP layer via an rmcp client over an in-memory transport (tool list, schemas, annotations, confirm flow).
- Live smoke tests behind `--features live`, run manually.
- CI on Linux, macOS, Windows: `cargo fmt --check`, `clippy -D warnings`, tests.

`windesheim-mcp doctor` checks keychain, session, and each source.

Security: never log secrets (redacting `tracing` layer), no secrets in debug dumps, minimal scopes, read-only by
default, write tools always confirmed.

## 8. Release

- Tag `v1` on the Python version; develop on `v2`; replace `main` at the first v2 release.
- `dist` (axodotdev cargo-dist 0.34, `dist-workspace.toml`, `[profile.dist]` in `Cargo.toml`) builds on a
  version tag: `x86_64-unknown-linux-musl` and `aarch64-unknown-linux-musl` (static, built natively with
  `musl-tools` on x86_64 and arm64 runners; the only C code is aws-lc, keyring and notify-rust use zbus),
  `x86_64-apple-darwin`, `aarch64-apple-darwin`, `x86_64-pc-windows-msvc`, plus shell and PowerShell
  installers (into `$XDG_BIN_HOME`, else `~/.local/bin`). Only `windesheim-mcp` is distributed (the `wh-*`
  crates have `publish = false`). `.github/workflows/release.yml` is generated (`dist generate`) and checked
  by `dist plan`. Verified locally (2026-12-02): `dist plan`; a static x86_64 musl build with a musl
  toolchain (`dist build`, the binary answers `tools/list`); an aarch64 musl cross build. macOS and Windows
  binaries are built by CI only.
- `.github/workflows/mcpb.yml` (a dist `post-announce-jobs` hook, permissions `contents: write`,
  `id-token: write`) runs after the GitHub Release exists: it downloads the release archives, makes one
  universal macOS binary with `lipo`, and packs four bundles with the official CLI (`@anthropic-ai/mcpb`
  2.1.2) through `mcpb/pack.sh`: `windesheim-mcp-darwin.mcpb`, `-win32-x86_64.mcpb`, `-linux-x86_64.mcpb`,
  `-linux-aarch64.mcpb` (MCPB manifest 0.4 is `platforms` only, not architectures). `mcpb/manifest.json`:
  `server.type: binary`, `${__dirname}/server/windesheim-mcp serve` (`.exe` on win32 via
  `platform_overrides`), `user_config` `student_number` (required) and `password` (`sensitive`,
  required) passed as `WINDESHEIM_ACCOUNT` / `WINDESHEIM_PASSWORD`, the 26 tools, `prompts_generated`.
  The bundles and their `.sha256` are uploaded to the release.
- The same workflow writes `server.json` (`io.github.SilkePilon/windesheim-mcp`, case-sensitive like the GitHub login, schema 2025-12-11, one
  `registryType: mcpb` package per bundle with the release asset URL and `fileSha256`) with
  `mcpb/server-json.sh`, and, for stable tags only, publishes it with `mcp-publisher` v1.8.21
  (Sigstore-verified) after `login github-oidc`. The checked-in `server.json` has `SET_BY_CI` hashes on purpose, so it cannot be
  published by hand without the real ones. A test (`crates/wh-mcp/tests/release.rs`) keeps the manifest's
  tools and both versions equal to the server's.
- Verified locally without publishing: `mcpb validate` on the manifest, `mcpb pack` of both Linux bundles
  (and the unpacked binary answers `tools/list`), the rendered `server.json` against the registry schema
  and with `mcp-publisher validate`.
- README: install per client (Claude Desktop `.mcpb`, `claude mcp add`, T3 Code, OpenCode, Cursor), disclaimer,
  privacy notes. MIT licence. The v1 NorthProt attribution was dropped from LICENSE: v2's Brightspace code was
  written fresh from the Valence documentation, nothing was ported.
- Left to the author (manual, outward-facing): personal data in the early v2 history must be removed
  (history rewrite) before the branch is published; push `v2` (and later replace `main`); push a version tag
  (`v2.0.0-alpha.1`, equal to the workspace version) to run the release. Never run so far: the release
  workflow, the bundle job and the registry publish. Bump `version` in `Cargo.toml`, `mcpb/manifest.json`
  and `server.json` together for each release (the test checks this).

## 9. Phases

Each phase gets its own implementation plan.

1. Workspace, `wh-http`, `wh-auth`, `wh-session`, CLI `setup`/`login`/`status`/`doctor`.
2. `wh-ans` + Ans tools.
3. `wh-brightspace` + Brightspace tools.
4. `wh-mijn` + mijn tools.
5. `wh-core`: `whats_new`, `deadlines`, `schedule`, `search`; prompts.
6. Release pipeline, `.mcpb`, Registry, README (done 2026-12-02, §8); migrating the author's vault script to the
   CLI mirror is left to the author.

## 10. Open points

- Release (phase 6, 2026-12-02), open: (1) the registry's `server.json` has no platform field per
  package, so the four `.mcpb` packages are told apart only by their file names; a client installing from
  the registry may need to pick by name. (2) The binaries are not code-signed or notarised (macOS
  Gatekeeper, Windows SmartScreen may warn). (3) The static Linux binary's keychain (Secret Service over
  zbus) and notifications were not exercised at runtime, only `tools/list`. (4) `release.yml` uses
  `uses: $/.github/workflows/mcpb.yml` (same repo at the running commit), as dist 0.34 generates it.
  (5) The registry publish runs only for stable tags; a pre-release tag (the alpha) gets the GitHub
  Release and the bundles, not a registry entry.

- Decided 2026-12-02 (the author), see §5: downloads are not confined to a directory (never overwrite, safe names,
  Ans-only content); write confirmation without a form uses a code on the student's screen only, and refuses
  when no notification can be shown.

- `bs_submit` (phase 3 plan, 2026-12-02, designed from the Valence reference; never run live): `POST
  /d2l/api/le/1.98/{ou}/dropbox/folders/{folder}/submissions/mysubmissions/` as `multipart/mixed` (a JSON
  `RichText` part, then the file part with `name=""`), with the session's cookies and `X-Csrf-Token`
  from `GET /d2l/lp/auth/xsrf-tokens` (`referrerToken`; undocumented, what Brightspace's own pages use
  for calls other than GET). Runs once under the session lock; refused before the POST when the folder
  is not open (availability dates), is a group folder (not supported yet: one submission for the whole
  group), takes no files, allows one submission and has one, or limits file
  types the file does not match; 400/403/404/405/413 on the POST are refusals (nothing created), any
  other failure from the POST on is "unconfirmed" (check `bs_assignments`). Write flows are tested against a mock server
  only; they are verified on the student's first real use, always behind a confirmation (no live submit
  check is run). Group-folder submissions are not supported yet.
- `bs_mark_read` dropped (2026-12-02): Valence has no read or unread state for news items. It has
  `POST …/news/{id}/dismiss` and `…/restore` (hide an item from the student's list), which is not
  "read"; a `bs_dismiss` tool can be added if the author wants it. `bs_announcements` takes `since` instead
  of `unread`.
- Decided in the phase 4 plan (read probe 2026-12-02, 25 GraphQL queries, no mutation): `schedule` is
  asked with `sources: All` (enum `ActivitySourceEnumType`: `None`, `UserSettings`, `Educational`,
  `Test`, `StudyCounselling`, `StudentJourney`, `Holiday`, `DomainWide`, `All`; without `sources` only
  `USER_SETTINGS` lessons came back, `All` adds holidays). `profile`, `userMessages`, `courseResults`
  and `testResults` answer `ARGUMENT_NULL` without `windesheimId` (from `me`); `courseResults` also needs
  `isatCode` (from `studyProgressWOS`) and `testResults` also `courseId` (a course result's `id`).
- Exact ADFS SSO lifetime: full login at 2026-12-01 21:52; re-check `windesheim-mcp status` after several hours
  and record when Ans/Brightspace drop from `active` to `renewable` (site session gone, ADFS SSO alive) and to `login required` (ADFS SSO gone).
- Phase 1 live test (2026-12-01): ADFS login with number matching, Ans, Brightspace and mijn.windesheim all active
  without a browser; Brightspace needed no SURFconext choice after the Ans login.
- Phase 2, first task: request-under-lock API (`SessionManager::with_session`). Run each site request while
  holding the session lock and save the rotated cookies before releasing it; on a login redirect re-auth silently
  and retry the request once. Return whether a silent Ans re-login happened, so the tool can say that it ended the
  browser's Ans session (§6.3).
- Phase 2, first task: separate `login.lock` for the interactive login, so tool calls fail fast with "login in
  progress" (and the 2FA hint) instead of waiting 30 s on the session lock while a login waits for approval.
- Phase 2a review (2026-12-01): in-process FIFO queue before the session lock file (§6.2); OTP by form elicitation
  kept on purpose, 2026-07-28 clients use `login_code` (§6.3.1); one Entra 2FA round per login (§6.3). Open: an
  MRTR (`InputRequiredResult`) code prompt for 2026-07-28 clients once clients support it.

- Phase 5 plan (2026-12-02): `deadlines`, `whats_new` and `search` live in `wh-core` and read every
  source on its own: a source (or one of its reads) that fails is reported in `sources` (`ok`,
  `error`, `login_required`) and the others still answer; only an invalid argument fails the call.
  Items share one shape (`source`, `kind`, `course`, `title`, `at` local time + `at_unix`,
  `reference`, `also`). The same deadline in two sources (same minute, one title within the other
  as whole words, ≥ 4 characters) is one item; a Brightspace calendar event linked to a listed
  dropbox folder is dropped. `whats_new` keeps per-source "last seen" times and the listed Ans
  assignment and Brightspace folder ids in `<state_dir>/whats_new.json` (a new id = a new
  assignment; the first look only records; one week back the first time); `since` overrides and
  leaves the markers alone. `search` indexes titles and file names only (no file is downloaded), in
  `<state_dir>/search-index.json`, rebuilt per source after 30 minutes. Lock budget: reads run one
  after the other (each takes the session lock once; no fan-out); the Ans assignment list (1 + one
  lock per Ans course) and the Brightspace folder list are kept 2 minutes in the server process, so
  `deadlines` and `whats_new` in one conversation read them once. Prompts `weekplanning(week?)`
  and `feedback_samenvatting(course?, assignment?)` only name the tools and dates to use.
- Phase 4 read probe (2026-12-02, mijn.windesheim GraphQL, queries only, one introspection): a wrong
  token answers HTTP 401 with an empty body; without `X-App-Version` the answer is only
  `extensions.whError` ("Je applicatie is verouderd"); GraphQL errors come with HTTP 200 and
  `extensions.code` (`AUTHORIZATION`, `ARGUMENT_NULL`, `FIELDS_ON_CORRECT_TYPE`) plus Windesheim's own
  `whError` text. The `schedule` union needs aliases for `lecturers` (`[String]!` on lessons and
  tests, `[Lecturer!]!` elsewhere). Times end in `Z` and are read as UTC (lessons start 08:30 local
  time); not compared with the website. `results(windesheimId)` (OOAPI result union) answered `[]`
  and is not used; `latestTestResults`, `testResults` and `userMessages` were empty for this
  student (synthetic fixtures from the schema). Fixtures: `crates/wh-mijn/tests/fixtures/`.
- Phase 3 read probe (2026-12-02, 24 GET requests, no login, no write): the enrollments list has 3 org
  units: the organization (type 1), one course offering (type 3, "Basisconcepten ICT 1 (26/27)") and the
  class group (type 4). So `orgUnitTypeId=3` is right: the student has one course (the whole first
  year). `myGradeValues` in that course and `lp/courses/{id}` answer 403 with the text body
  `Forbidden` while `whoami` works; `outypes` answers 403 JSON "Not Authorized". A 403 is therefore
  checked against `whoami` before it counts as a lost session. A file topic answers 200 directly with
  `Content-Disposition` (no redirect, also for `text/html` files), so downloads send the request with
  the cookies under the lock and stream the body after it. The server supports `lp` ≤ 1.64 and `le` ≤
  1.100; `le` 1.98 adds a folder's `SubmissionsRule` (spelled with an `s`, value 2 = keep all in every
  folder); content, calendar and submissions are the same at 1.92 and 1.98. News was empty, folders have
  no availability dates, `AllowableFileType` 0. Fixtures: `crates/wh-brightspace/tests/fixtures/`.
- Read probe with the v2 session (2026-12-01, GET/GraphQL only), findings for phases 2–4:
  - Ans: assignments, `/my/results`, `/my/schedule`, `/results/{id}` with grading pages and files, and
    `/uploads/{id}/download` all work over HTTP.
  - Brightspace: `myenrollments?orgUnitTypeId=3` returned only 1 course: find Windesheim's course org-unit type
    (list enrollments without the filter). `grades/values/myGradeValues/` can answer 403 when a course has no
    grades tool: report "no grades in this course", not an error. Use `content/toc` for content trees.
  - mijn.windesheim: `schedule`, `latestTestResults`, `news`, `announcements`, `me` work. `testResultsOrw` and
    `studyPlan` give AUTHORIZATION errors for role `Student_WOS`: use the WOS queries (`studyProgressWOS`,
    `results`, `courseResults`, `testResults`) with the student's windesheimId (from `me`/`profile`).
- Phase 2b plan (2026-12-02, Ans pages read with GET only, no writes): courses come from
  `/universities/178/courses` (default: current school year; `?q[year]=` for another), links
  `/routing/courses/{id}`. The assignment list shows kind, Ans' own status chip and dates, but no points
  and no hand-in state; all 29 assignments of a course fit on one page (`?page=2` is empty).
  `/routing/assignments/{id}` is the entry for one assignment: hand-in assignments open their uploads
  page (also when graded; the result is the `Resultaat` tab), digital tests open `/results/{id}`
  directly, tests reviewed only in Schoolyear open a `/schoolyear/…` page. `/my/results` answers
  `Accept: */*` with a turbo stream. `/my/schedule` also lists review windows (until the end of the
  school year), with exact start/end times in timer attributes. Teacher comments sit on the chosen
  rubric level (`[data-cy=criteria-comment]`). `/uploads/{id}/download` redirects to a signed object
  store URL with `Content-Disposition`.
- Ans upload flow (from the uploads page and Ans' own Dropzone script; not yet run live): multipart
  form post to the OpenStack Swift object store (`form[data-js-dropzone]`: hidden fields in order, then
  `file` named `<upload time>/<name>`), then `POST /uploads` (form fields `upload[…]` from `data-params`
  plus `bucket`, `file_name`, `key`, `file_size`, `file_content_type`, and `uuid`; headers
  `X-CSRF-Token` from `<meta name=csrf-token>` and `X-Requested-With`). Submit = the page's
  `…/results/{id}/ready` form with its own `authenticity_token`. Both are confirmed by reading the
  page again. Write flows are tested against a mock server only; they are verified on the student's
  first real use, always behind a confirmation.
- CLI mirror for Ans (§6.4): read commands only (`ans courses|assignments|result|download`); uploads and
  submits need the MCP confirmation step, so they have no CLI command for now.
