# Phase 3 — Brightspace tools Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Read everything the student has on Brightspace (leren.windesheim.nl) over the Valence REST API with the shared session (courses, content tree with files and links, dropbox folders with due dates, the student's submissions and feedback, released grades, announcements with attachments, calendar events), download any of those files, and hand a file in to a dropbox folder with the student's explicit confirmation; expose it as the MCP tools `bs_courses`, `bs_content`, `bs_assignments`, `bs_grades`, `bs_announcements`, `bs_calendar`, `bs_download`, `bs_submit`, and as the CLI mirror `windesheim-mcp bs courses|content|assignments|grades|announcements|calendar|download`.

**Architecture:** A new crate `wh-brightspace` reads Valence answers into typed structs (`valence.rs`: PascalCase serde, unknown fields ignored, fields we rely on required, so a changed answer is a `SiteChanged` error, never an empty list) and turns them into the tools' snake_case shapes with pure functions (`parse.rs`), tested on anonymised live fixtures. `BsClient` runs a tool's reads in one `SessionManager::with_session` closure (the session lock is taken once per tool call; one silent ADFS re-login and retry on `SignedOut`), and the submission in one `with_session_once` closure. Brightspace rarely answers a lost session with 401: an API call then answers 403, the same answer a course without a grades tool gives (live). A 403 is therefore checked against `whoami` (works → `BsError::Forbidden`, Brightspace's answer; fails → `SessionError::SignedOut`). Paging follows `PagedResultSet` bookmarks and `ObjectListPage.Next` (on Brightspace only). Files are referenced by a compact `download` string (`topic/202642/1698579`, `folder/…`, `submission/…`, `feedback/…`, `news/…`) that maps to exactly one Valence file route. Downloads send the request with the cookies under the lock and stream the body after the lock is released (Brightspace serves files itself, live); a redirect to another host is checked and fetched without cookies. In `wh-mcp` the Brightspace tools get their own router (`bs_router`); `bs_submit` reuses `confirmed_write` (form or a one-time code on the student's screen). Shared pieces move to `wh-http` first (Task 1): the clock (Ans' Dutch time helpers plus Brightspace's UTC format) and the "this local file is exactly the previewed one" check that `ans_upload` already does.

**Tech Stack:** Rust 2024, tokio 1.54, rmcp 3.12, reqwest 0.13 (existing features), serde/serde_json, schemars 1.2, scraper 0.29 (HTML → text of `RichText`), wiremock 0.6. No new external dependencies (the new crate uses workspace ones: `mime_guess`, `rand`).

Spec: `docs/superpowers/specs/2026-12-01-windesheim-mcp-v2-design.md` (§3.3 Brightspace, §5 tools and confirmation, §6.3 re-auth ladder, §6.4 CLI mirror, §7 errors and tests, §10 read-probe findings). Phase 2b plan (style, shared infrastructure): `docs/superpowers/plans/2026-12-02-phase2b-ans.md`. Fixtures: `crates/wh-brightspace/tests/fixtures/README.md` (committed with this plan). Endpoint knowledge: v1 `src/windesheim_mcp/brightspace/api.py` (read only), Valence reference (`docs.valence.desire2learn.com/res/{enroll,content,dropbox,grade,news,calendar}.html`, `basic/fileupload.html`).

## How this plan was verified

Every task below was implemented in a scratch clone of branch `v2`, in order, exactly as written here, on top of the commit that adds this plan and the anonymised fixtures (its parent is `c81a55f`). After each task `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace` passed (rustc 1.99.1); `cargo clippy -p wh-brightspace --all-targets --features live -- -D warnings` passed after Task 9. The test counts in the "Expected" lines are the real workspace totals (343 before this plan). The patches are `git diff`s between those task commits (without `Cargo.lock`, which cargo updates). Replaying all patches in order with `git apply --ignore-whitespace` on a clean checkout reproduces each verified task tree exactly (checked), and each "see them fail" step was run by applying only that step's test patch (the expected errors are the real first errors).

Live input (2026-12-02, with the stored v2 session, **GET requests only**, no login, no write, 24 requests through a temporary example on `SessionManager::with_session(Source::Brightspace, …)` with a redirect-free client, removed afterwards and never committed): `versions`, `whoami`, `outypes`, `myenrollments` (with and without `orgUnitTypeId=3`, and one enrollment), `courses/{id}`, `content/toc` (le 1.92 and 1.98), `dropbox/folders/` (1.92 and 1.98) and one folder, four folders' `mysubmissions` (one again at 1.98), `myGradeValues`, `news/`, `calendar/events/myEvents` (1.92 and 1.98), one file topic's headers (body not read), `/d2l/lp/auth/xsrf-tokens`. Findings that shaped the design:

- **Course discovery.** The enrollment list has exactly 3 org units: the organization (type 1), one course offering (type 3, "Basisconcepten ICT 1 (26/27)", the whole first year) and the class group (type 4). `orgUnitTypeId=3` is right; the "only 1 course" of the 2a probe is real. `bs_courses` lists course offerings (active and accessible by default, `all` for every one).
- **403 is ambiguous.** `myGradeValues` (course without a grades tool) and `lp/…/courses/{id}` answer 403 with the text body `Forbidden` while `whoami` works; `outypes` answers 403 JSON `Not Authorized`. v1 saw the same `Forbidden` for a lost session. Hence the `whoami` check (above); `bs_grades` reports such a course as `available: false`.
- **Files.** A file topic answers 200 directly on Brightspace with `Content-Disposition: attachment; filename*=UTF-8''…` (also `text/html` for an HTML file); no redirect to an object store. Ans' "locate under the lock, fetch cookie-less outside" therefore becomes "request with cookies under the lock, stream the body outside it" (2b's `Source::Here` case), with the cookie-less path kept for a redirect to another host.
- **Versions.** The server supports `lp` ≤ 1.64 and `le` ≤ 1.100. `le` 1.98 adds a folder's submission rule, spelled `SubmissionsRule` in the live answer (`SubmissionRule` in the reference; both accepted), value 2 (keep all) in all 13 folders. Content, calendar and submissions are identical at 1.92 and 1.98. Pinned: `lp` 1.57 (v1's), `le` 1.98.
- **Folders.** No availability dates, `AllowableFileType` 0 and `CustomAllowableFileTypes` null everywhere (the reference documents neither field; 0 = any type). `mysubmissions` returns the student's entity with `Status` (0–3), `Submissions[].Files[]` and published `Feedback` (files, score, rubric assessments).
- **News** was empty and grades unavailable in the only course: `news.json` and `grades.json` are synthetic, from the reference.
- **XSRF.** `GET /d2l/lp/auth/xsrf-tokens` answers JSON `{"hitCodePrefix": …, "referrerToken": <32 chars>}`. Brightspace's own pages send that token as `X-Csrf-Token` on calls other than GET with the browser session (D2L community; D2L staff call it undocumented and not for third parties).
- **Read state.** The news reference has no read/unread state and no "mark read"; it has `POST …/news/{id}/dismiss` and `…/restore` (hide/unhide in the student's list). **`bs_mark_read` is dropped** (spec §1, §5, §10 updated in Task 9); `bs_announcements` takes `since` instead of `unread`. A `bs_dismiss` tool is a possible follow-up if the student wants it.

Compile-verified API decisions:

- **Error shape** as in 2b: closures return `Step<T> = Result<Result<T, BsError>, SessionError>`, `bs_try!` (= `wh_session::step_try!`) is `?` for the inner result, callers get `Answer { result, renewal }`. `BsError` implements `wh_mcp::errors::SourceError`, so `WhServer::answer` and `confirmed_write` work unchanged.
- **One lock per tool call.** `courses`, `content`, `assignments` (folders + one `mysubmissions` per folder), `grades`, `announcements` and `calendar` each run in one `with_session` closure.
- **`multipart/mixed` by hand.** reqwest's multipart is `form-data` only. The body is `Cursor(head).chain(file).chain(Cursor(tail))` streamed through `wh_http::files::progress_reader` (Task 1 generalises 2b's `progress_body`) with an explicit `Content-Length` (the test checks the header against the received body).
- **One-shot file in an `FnMut` closure.** `with_session_once` takes `FnMut`; the opened file is moved in through a `std::sync::Mutex<Option<File>>` and taken once.
- **Clock in tests.** `BsClient::with_clock(fn() -> i64)`; `ServerOptions` gains `unix_now: fn() -> i64` (default `wh_http::clock::unix_now`), next to 2b's `now: fn() -> String`.
- **wiremock content types.** `ResponseTemplate::set_body_string` overrides the content type with `text/plain`; tests that need one use `set_body_raw(bytes, mime)`.

Not verified: the submission request against the real Brightspace (wiremock only; Task 10 is the guarded live check), in particular whether `X-Csrf-Token` with `referrerToken` is required and accepted, the exact multipart part headers Brightspace accepts (from the reference's example), and the answer body of a successful POST (the client does not rely on it: it re-reads `mysubmissions`); downloads of folder attachments, own submission files, feedback files and news attachments (routes from the reference; only the topic file route was seen live); the shape of a non-empty `myGradeValues` and `news/` (synthetic fixtures from the reference); `AllowableFileType` values other than 0 (undocumented: a non-zero value with a readable `CustomAllowableFileTypes` list is enforced by extension, otherwise the summary carries a note); group folders (`DropboxType` 1: allowed, the summary says it counts for the group); English UI strings (none are parsed). MSRV 1.89 (no 1.89 toolchain installed).

## Global Constraints

- Work in the worktree `~/.local/share/windesheim-mcp-v2` (branch `v2`). **Never** switch branches in `~/.local/share/windesheim-mcp`: the author's running v1 server uses that checkout (read it for reference only).
- Edition 2024, `rust-version = "1.89"`, workspace lints: `unsafe_code = "forbid"`, clippy `all = warn`; CI runs `clippy -D warnings`.
- No browser, no Playwright, no Python in this branch.
- Never log or print passwords, cookies, tokens or SAML payloads. The XSRF token is read into `valence::XsrfTokens` (no `Debug`, never serialised) and only sent as the `X-Csrf-Token` header.
- Browser User-Agent string: `Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0`.
- Keychain service name: `windesheim-mcp-v2`. Account format: `s1234567@student.windesheim.nl`.
- Code, comments, CLI output, tool descriptions, commit messages in English. End every commit message with the `Co-Authored-By:` trailer naming the model that actually wrote the commit (as your harness specifies; the plan's examples show `Claude Opus 5.5`).
- Edition 2024 makes `std::env::set_var` unsafe: tests must not mutate environment variables.
- rmcp 3.12 with features `server`, `macros`, `schemars`, `elicitation`, `transport-io` (workspace dependency); `wh-mcp`'s dev-dependency adds `client`. schemars 1.2. Tool results are `Json<T>` (outputSchema + structuredContent) or, for `bs_download`, a `CallToolResult` with an explicit `output_schema`; tool-level failures are `Err(String)` (→ `isError: true`), never protocol errors.
- `serve`: stdout belongs to the stdio transport. No `println!`/`print!` in `wh-mcp`, `wh-brightspace` or on any path `serve` reaches.
- Elicitation is optional: every flow must work without it (`confirm_token`, `login_code`).
- No new external dependencies. `wh-mcp` gains the dependencies `wh-brightspace` and `wh-http` (the latter moves from dev-dependencies), the CLI gains `wh-brightspace`. `Cargo.lock` changes that `cargo` makes are committed with the task.
- Patches: apply with `git apply --ignore-whitespace` exactly as given (each patch is the diff of the verified task commit). If a patch does not apply because an earlier step was done differently, make the same edit by hand from the diff.
- **Brightspace fixtures** live in `crates/wh-brightspace/tests/fixtures/` and are anonymised (see its README): never commit a real name, student number, e-mail address, Brightspace user id, submission or file id of the student's own records, teacher name or feedback text, uploaded file name, real grade or a token. Existing fixtures are never changed; a new fixture is anonymised the same way and listed in the README (synthetic ones marked SYNTHETIC). Org unit, module, topic and folder ids may stay (not personal). Tests replace `https://leren.windesheim.nl` with the mock server.
- **All Brightspace requests go through `BsClient`**: reads with `with_session`, the submission with `with_session_once`; a closure returns `SessionError::SignedOut` only for a signed-out answer (`Site::signed_out`, or a 403 whose `whoami` check fails). Tool errors use `errors::session_error_text` and `errors::bs_error_text` (via `SourceError`).
- **Live access while implementing (binding, user decision 2026-12-02):** reading Brightspace is allowed only with GET requests on the stored v2 session, to learn or diagnose a real JSON shape: through a temporary cargo example on `SessionManager::with_session(Source::Brightspace, …)` (see `.superpowers/sdd/read_probe.rs` for opening the session), at most ~60 GETs per session of work, removed afterwards and never committed. Check that the session file has Brightspace cookies first, use a client without redirects and stop at the first sign of a lost session, so that no silent re-login runs. **Never** send POST/PUT/PATCH/DELETE to Brightspace, never submit, never dismiss or mark anything, never start a login or 2FA. Raw answers contain personal data: keep them in `.superpowers/sdd/bs-pages/` (git-ignored); anonymise before anything becomes a fixture and grep before committing.
- **No write request to Brightspace in any automated test.** The submission is tested against wiremock only; the `live` feature test only reads. The one live write check is Task 10: manual, with the student's explicit consent.

---

### Task 1: Shared clock and local-file checks in `wh-http`

Brightspace writes UTC (`2026-10-30T16:00:00.000Z`) where Ans writes local Dutch time, and `bs_submit` needs exactly the "is this still the previewed file" check that `ans_upload` does. Both move to `wh-http` so no source copies them: `wh_http::clock` takes Ans' time helpers (civil-date arithmetic, EU summer time) and adds Brightspace's UTC format and local-date parsing; `wh_http::files` takes `LocalFile`, `local_file` and `open_unchanged` from `wh-ans/src/upload.rs` (same checks, same messages, `what` = "uploaded"/"submitted") and generalises `progress_body` to any reader. `wh_ans::when` re-exports the moved functions, so Ans' API and tests stay as they are (three of its unit tests move with the code).

**Files:**
- Create: `crates/wh-http/src/clock.rs`
- Modify: `crates/wh-http/src/lib.rs`, `crates/wh-http/src/files.rs`, `crates/wh-ans/src/when.rs`, `crates/wh-ans/src/upload.rs`
- Test: unit tests in `clock.rs` and `files.rs`; every existing Ans test (unchanged)

**Interfaces:**
- Consumes: nothing new.
- Produces:
  - `wh_http::clock::{civil(i64) -> (i64, u32, u32), days_from_civil(i64, u32, u32) -> i64, amsterdam_offset(i64) -> i64, amsterdam_local(i64) -> String, utc_millis(u64) -> String, unix_now() -> i64, amsterdam_now() -> String, unix_from_utc(&str) -> Option<i64>, utc_text(i64) -> String, unix_from_local(&str) -> Option<i64>, local_from_utc(&str) -> Option<String>}`
  - `wh_http::files::{LocalFile { abs: PathBuf, name: String, size: u64, modified: String, file_id: Option<String> }, FileProblem { Refused(String), Io(String) }, local_file(&Path) -> Result<LocalFile, FileProblem>, async open_unchanged(&LocalFile, what: &str) -> Result<(tokio::fs::File, LocalFile), FileProblem>, progress_reader<R: AsyncRead + Send + Sync + Unpin + 'static>(R) -> (reqwest::Body, Progress)}`
  - `wh_ans::when` re-exports `amsterdam_local, amsterdam_now, amsterdam_offset, utc_millis` (unchanged API).

- [ ] **Step 1: Implement (tests included in the same files)**

```bash
git apply --ignore-whitespace <<'PATCH'
diff --git a/crates/wh-ans/src/upload.rs b/crates/wh-ans/src/upload.rs
index b6920eb..a4cf5a2 100644
--- a/crates/wh-ans/src/upload.rs
+++ b/crates/wh-ans/src/upload.rs
@@ -29,7 +29,9 @@ use reqwest::multipart::{Form, Part};
 use unicode_normalization::UnicodeNormalization;
 use unicode_normalization::char::is_combining_mark;
 use url::Url;
-use wh_http::files::{TransferPolicy, progress_body, send_idle, transfer_client};
+use wh_http::files::{
+    self, FileProblem, LocalFile, TransferPolicy, progress_body, send_idle, transfer_client,
+};
 use wh_http::{HttpError, Page};
 use wh_session::{Renewal, SecretStore, SessionError, Site, most};
 
@@ -84,106 +86,32 @@ fn uuid_v4() -> String {
     )
 }
 
-/// What the preview and the upload know about the local file.
-#[derive(Debug, PartialEq, Eq)]
-struct LocalFile {
-    /// Absolute, without symlinks.
-    abs: PathBuf,
-    name: String,
-    size: u64,
-    /// Modification time in nanoseconds since the Unix epoch, as text (JSON numbers lose
-    /// precision above 2^53).
-    modified: String,
-    /// `dev:ino` (Unix only).
-    file_id: Option<String>,
-}
-
-/// The file `abs` as `meta` describes it (from `stat` on the path or `fstat` on an open file).
-fn describe(abs: PathBuf, meta: &std::fs::Metadata) -> Result<LocalFile, AnsError> {
-    if !meta.is_file() {
-        return Err(AnsError::Refused(format!(
-            "{} is not a file",
-            abs.display()
-        )));
+/// A local file problem as Ans' answer (nothing was sent).
+fn refused(p: FileProblem) -> AnsError {
+    match p {
+        FileProblem::Refused(m) => AnsError::Refused(m),
+        FileProblem::Io(m) => AnsError::Io(m),
     }
-    let name = abs
-        .file_name()
-        .map(|n| n.to_string_lossy().into_owned())
-        .ok_or_else(|| AnsError::Refused(format!("{} has no file name", abs.display())))?;
-    let modified = meta
-        .modified()
-        .ok()
-        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
-        .map_or(0, |d| d.as_nanos());
-    Ok(LocalFile {
-        abs,
-        name,
-        size: meta.len(),
-        modified: modified.to_string(),
-        file_id: file_id(meta),
-    })
-}
-
-#[cfg(unix)]
-fn file_id(meta: &std::fs::Metadata) -> Option<String> {
-    use std::os::unix::fs::MetadataExt;
-    Some(format!("{}:{}", meta.dev(), meta.ino()))
-}
-
-#[cfg(not(unix))]
-fn file_id(_: &std::fs::Metadata) -> Option<String> {
-    None
 }
 
 /// The file `path` leads to now (symlinks resolved).
 fn local_file(path: &Path) -> Result<LocalFile, AnsError> {
-    let abs = std::fs::canonicalize(path)
-        .map_err(|e| AnsError::Refused(format!("cannot read {}: {e}", path.display())))?;
-    let meta = std::fs::metadata(&abs)
-        .map_err(|e| AnsError::Refused(format!("cannot read {}: {e}", abs.display())))?;
-    describe(abs, &meta)
+    files::local_file(path).map_err(refused)
 }
 
-/// The file of `plan`, opened, when the path still leads to exactly the file of the preview: the
-/// same path without symlinks, name, size, modification time and (Unix) device and inode, both on
-/// the path and on the open handle (`fstat`), so what is streamed is what was checked.
+/// The file of `plan`, opened, when the path still leads to exactly the file of the preview
+/// ([`files::open_unchanged`]).
 async fn open_planned(plan: &UploadPlan) -> Result<(tokio::fs::File, LocalFile), AnsError> {
-    let on_path = local_file(Path::new(&plan.path))?;
-    let changed = || {
-        AnsError::Refused(format!(
-            "{} changed since the preview; nothing was uploaded",
-            plan.path
-        ))
+    let planned = LocalFile {
+        abs: PathBuf::from(&plan.path),
+        name: plan.file_name.clone(),
+        size: plan.size_bytes,
+        modified: plan.modified.clone(),
+        file_id: plan.file_id.clone(),
     };
-    if on_path.abs != Path::new(&plan.path) {
-        return Err(AnsError::Refused(format!(
-            "{} now leads to {}; nothing was uploaded",
-            plan.path,
-            on_path.abs.display()
-        )));
-    }
-    if on_path.name != plan.file_name {
-        return Err(AnsError::Refused(format!(
-            "{} is called {} now, not {}; nothing was uploaded",
-            plan.path, on_path.name, plan.file_name
-        )));
-    }
-    let file = tokio::fs::File::open(&plan.path)
-        .await
-        .map_err(|e| AnsError::Io(format!("{}: {e}", plan.path)))?;
-    let meta = file
-        .metadata()
+    files::open_unchanged(&planned, "uploaded")
         .await
-        .map_err(|e| AnsError::Io(format!("{}: {e}", plan.path)))?;
-    let opened = describe(on_path.abs.clone(), &meta)?;
-    if opened != on_path
-        || opened.size != plan.size_bytes
-        || opened.modified != plan.modified
-        || opened.file_id != plan.file_id
-    {
-        return Err(changed());
-    }
-    Ok((file, opened))
+        .map_err(refused)
 }
 
 /// `fut` with a limit on the wait.
diff --git a/crates/wh-ans/src/when.rs b/crates/wh-ans/src/when.rs
index 9b34622..e3b01f1 100644
--- a/crates/wh-ans/src/when.rs
+++ b/crates/wh-ans/src/when.rs
@@ -1,8 +1,10 @@
-//! Ans' Dutch date texts and the current time in the Netherlands, without a time zone database.
+//! Ans' Dutch date texts. The time in the Netherlands comes from [`wh_http::clock`] (shared with
+//! the other sources).
 
 use std::sync::LazyLock;
 
 use regex::Regex;
+pub use wh_http::clock::{amsterdam_local, amsterdam_now, amsterdam_offset, utc_millis};
 
 /// Month abbreviations as Ans writes them (Dutch, `juni`/`juli` in full; English for students with
 /// an English UI).
@@ -91,79 +93,6 @@ pub fn timer(text: &str) -> Option<String> {
     Some(format!("{}T{}{}:{}", &c[1], &c[2], &c[3], &c[4]))
 }
 
-/// Days since 1970-01-01 → (year, month, day) (H. Hinnant's civil-from-days).
-fn civil(days: i64) -> (i64, u32, u32) {
-    let z = days + 719_468;
-    let era = z.div_euclid(146_097);
-    let doe = z.rem_euclid(146_097);
-    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
-    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
-    let mp = (5 * doy + 2) / 153;
-    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
-    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
-    (yoe + era * 400 + i64::from(m <= 2), m, d)
-}
-
-/// (year, month, day) → days since 1970-01-01.
-fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
-    let y = if m <= 2 { y - 1 } else { y };
-    let era = y.div_euclid(400);
-    let yoe = y.rem_euclid(400);
-    let mp = i64::from((m + 9) % 12);
-    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
-    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
-    era * 146_097 + doe - 719_468
-}
-
-/// Unix seconds of 01:00 UTC on the last Sunday of `month` (EU summer time switches).
-fn last_sunday_0100_utc(year: i64, month: u32) -> i64 {
-    let last = days_from_civil(year, month, 31);
-    // 1970-01-01 was a Thursday: weekday 0 = Sunday
-    let weekday = (last + 4).rem_euclid(7);
-    (last - weekday) * 86_400 + 3600
-}
-
-/// UTC offset of the Netherlands at `unix` seconds: +2 h in summer time, else +1 h.
-pub fn amsterdam_offset(unix: i64) -> i64 {
-    let (year, _, _) = civil(unix.div_euclid(86_400));
-    let summer = last_sunday_0100_utc(year, 3) <= unix && unix < last_sunday_0100_utc(year, 10);
-    if summer { 7200 } else { 3600 }
-}
-
-/// Local Dutch time at `unix` seconds, in the format of [`span`] (`2026-12-02T09:30`).
-pub fn amsterdam_local(unix: i64) -> String {
-    let t = unix + amsterdam_offset(unix);
-    let (y, m, d) = civil(t.div_euclid(86_400));
-    let secs = t.rem_euclid(86_400);
-    format!(
-        "{y:04}-{m:02}-{d:02}T{:02}:{:02}",
-        secs / 3600,
-        secs % 3600 / 60
-    )
-}
-
-/// UTC with milliseconds, as JavaScript's `Date.toJSON()` (`2026-12-01T08:14:18.123Z`).
-pub fn utc_millis(unix_millis: u64) -> String {
-    let secs = (unix_millis / 1000) as i64;
-    let (y, m, d) = civil(secs.div_euclid(86_400));
-    let s = secs.rem_euclid(86_400);
-    format!(
-        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:03}Z",
-        s / 3600,
-        s % 3600 / 60,
-        s % 60,
-        unix_millis % 1000
-    )
-}
-
-/// The current local Dutch time, in the format of [`span`].
-pub fn amsterdam_now() -> String {
-    let unix = std::time::SystemTime::now()
-        .duration_since(std::time::UNIX_EPOCH)
-        .map_or(0, |d| d.as_secs() as i64);
-    amsterdam_local(unix)
-}
-
 #[cfg(test)]
 mod tests {
     use super::*;
@@ -212,29 +141,4 @@ mod tests {
         assert_eq!(day("31 feb, 2026"), None);
         assert_eq!(day("29 feb, 2028").as_deref(), Some("2028-02-29"));
     }
-
-    #[test]
-    fn local_time_rolls_over_the_year() {
-        let unix = days_from_civil(2026, 12, 31) * 86_400 + 23 * 3600 + 30 * 60;
-        assert_eq!(amsterdam_local(unix), "2027-01-01T00:30");
-    }
-
-    #[test]
-    fn utc_like_javascript() {
-        assert_eq!(utc_millis(1_796_112_858_123), "2026-12-01T08:14:18.123Z");
-        assert_eq!(utc_millis(0), "1970-01-01T00:00:00.000Z");
-    }
-
-    #[test]
-    fn dutch_local_time_follows_summer_time() {
-        // 2026-12-02 08:30 UTC = 09:30 CET
-        assert_eq!(amsterdam_local(1_796_200_200), "2026-12-02T09:30");
-        // 2026-07-01 10:00 UTC = 12:00 CEST
-        assert_eq!(amsterdam_local(1_782_900_000), "2026-07-01T12:00");
-        // summer time 2026: 29 March 01:00 UTC to 25 October 01:00 UTC
-        assert_eq!(amsterdam_offset(1_774_746_000 - 1), 3600);
-        assert_eq!(amsterdam_offset(1_774_746_000), 7200);
-        assert_eq!(amsterdam_offset(1_792_890_000 - 1), 7200);
-        assert_eq!(amsterdam_offset(1_792_890_000), 3600);
-    }
 }
diff --git a/crates/wh-http/src/clock.rs b/crates/wh-http/src/clock.rs
new file mode 100644
index 0000000..83d3e15
--- /dev/null
+++ b/crates/wh-http/src/clock.rs
@@ -0,0 +1,248 @@
+//! Calendar arithmetic and the time in the Netherlands, without a time zone database (EU summer
+//! time rule). Shared by every source: Ans writes local Dutch times, Brightspace UTC.
+
+/// Days since 1970-01-01 → (year, month, day) (H. Hinnant's civil-from-days).
+pub fn civil(days: i64) -> (i64, u32, u32) {
+    let z = days + 719_468;
+    let era = z.div_euclid(146_097);
+    let doe = z.rem_euclid(146_097);
+    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
+    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
+    let mp = (5 * doy + 2) / 153;
+    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
+    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
+    (yoe + era * 400 + i64::from(m <= 2), m, d)
+}
+
+/// (year, month, day) → days since 1970-01-01.
+pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
+    let y = if m <= 2 { y - 1 } else { y };
+    let era = y.div_euclid(400);
+    let yoe = y.rem_euclid(400);
+    let mp = i64::from((m + 9) % 12);
+    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
+    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
+    era * 146_097 + doe - 719_468
+}
+
+/// Whether `d` is a day of month `m` in year `y`.
+fn valid_day(y: i64, m: u32, d: u32) -> bool {
+    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
+    let days = match m {
+        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
+        4 | 6 | 9 | 11 => 30,
+        2 if leap => 29,
+        2 => 28,
+        _ => return false,
+    };
+    (1..=days).contains(&d)
+}
+
+/// Unix seconds of 01:00 UTC on the last Sunday of `month` (EU summer time switches).
+fn last_sunday_0100_utc(year: i64, month: u32) -> i64 {
+    let last = days_from_civil(year, month, 31);
+    // 1970-01-01 was a Thursday: weekday 0 = Sunday
+    let weekday = (last + 4).rem_euclid(7);
+    (last - weekday) * 86_400 + 3600
+}
+
+/// UTC offset of the Netherlands at `unix` seconds: +2 h in summer time, else +1 h.
+pub fn amsterdam_offset(unix: i64) -> i64 {
+    let (year, _, _) = civil(unix.div_euclid(86_400));
+    let summer = last_sunday_0100_utc(year, 3) <= unix && unix < last_sunday_0100_utc(year, 10);
+    if summer { 7200 } else { 3600 }
+}
+
+/// Local Dutch time at `unix` seconds, to the minute (`2026-12-02T09:30`).
+pub fn amsterdam_local(unix: i64) -> String {
+    let t = unix + amsterdam_offset(unix);
+    let (y, m, d) = civil(t.div_euclid(86_400));
+    let secs = t.rem_euclid(86_400);
+    format!(
+        "{y:04}-{m:02}-{d:02}T{:02}:{:02}",
+        secs / 3600,
+        secs % 3600 / 60
+    )
+}
+
+/// UTC with milliseconds, as JavaScript's `Date.toJSON()` (`2026-12-01T08:14:18.123Z`).
+pub fn utc_millis(unix_millis: u64) -> String {
+    let secs = (unix_millis / 1000) as i64;
+    let (y, m, d) = civil(secs.div_euclid(86_400));
+    let s = secs.rem_euclid(86_400);
+    format!(
+        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:03}Z",
+        s / 3600,
+        s % 3600 / 60,
+        s % 60,
+        unix_millis % 1000
+    )
+}
+
+/// Seconds since the Unix epoch now.
+pub fn unix_now() -> i64 {
+    std::time::SystemTime::now()
+        .duration_since(std::time::UNIX_EPOCH)
+        .map_or(0, |d| d.as_secs() as i64)
+}
+
+/// The current local Dutch time, to the minute.
+pub fn amsterdam_now() -> String {
+    amsterdam_local(unix_now())
+}
+
+/// `YYYY-MM-DD` and the rest after it, as numbers; `None` when the date does not exist.
+fn date_part(text: &str) -> Option<(i64, u32, u32, &str)> {
+    let b = text.as_bytes();
+    if b.len() < 10 || b[4] != b'-' || b[7] != b'-' {
+        return None;
+    }
+    let num = |r: std::ops::Range<usize>| -> Option<u32> {
+        let s = text.get(r)?;
+        s.bytes()
+            .all(|c| c.is_ascii_digit())
+            .then(|| s.parse().ok())?
+    };
+    let (y, m, d) = (i64::from(num(0..4)?), num(5..7)?, num(8..10)?);
+    valid_day(y, m, d).then_some((y, m, d, &text[10..]))
+}
+
+/// `HH:MM` (and optionally `:SS`) at the start of `text` → seconds of the day and the rest.
+fn time_part(text: &str) -> Option<(i64, &str)> {
+    let two = |s: &str| -> Option<i64> {
+        (s.len() == 2 && s.bytes().all(|c| c.is_ascii_digit())).then(|| s.parse().ok())?
+    };
+    let h = two(text.get(0..2)?)?;
+    (text.get(2..3)? == ":").then_some(())?;
+    let mi = two(text.get(3..5)?)?;
+    let (s, rest) = match text.get(5..6) {
+        Some(":") => (two(text.get(6..8)?)?, &text[8..]),
+        _ => (0, &text[5..]),
+    };
+    (h < 24 && mi < 60 && s < 60).then_some((h * 3600 + mi * 60 + s, rest))
+}
+
+/// A UTC time as Brightspace writes it (`2026-10-30T16:00:00.000Z`, also without milliseconds)
+/// → Unix seconds.
+pub fn unix_from_utc(text: &str) -> Option<i64> {
+    let (y, m, d, rest) = date_part(text.trim())?;
+    let rest = rest.strip_prefix('T')?;
+    let (secs, rest) = time_part(rest)?;
+    let rest = match rest.strip_prefix('.') {
+        Some(frac) => {
+            let digits = frac.bytes().take_while(u8::is_ascii_digit).count();
+            (digits > 0).then_some(())?;
+            &frac[digits..]
+        }
+        None => rest,
+    };
+    (rest == "Z").then_some(days_from_civil(y, m, d) * 86_400 + secs)
+}
+
+/// Unix seconds → UTC as Brightspace takes it (`2026-10-30T16:00:00.000Z`).
+pub fn utc_text(unix: i64) -> String {
+    let (y, m, d) = civil(unix.div_euclid(86_400));
+    let s = unix.rem_euclid(86_400);
+    format!(
+        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.000Z",
+        s / 3600,
+        s % 3600 / 60,
+        s % 60
+    )
+}
+
+/// A local Dutch date (`2026-12-02`, midnight) or time (`2026-12-02T09:30`) → Unix seconds.
+pub fn unix_from_local(text: &str) -> Option<i64> {
+    let (y, m, d, rest) = date_part(text.trim())?;
+    let secs = match rest {
+        "" => 0,
+        t => {
+            let (secs, rest) = time_part(t.strip_prefix('T')?)?;
+            rest.is_empty().then_some(secs)?
+        }
+    };
+    let naive = days_from_civil(y, m, d) * 86_400 + secs;
+    // the offset at that local time (within the hour of a switch either answer is fine)
+    let offset = amsterdam_offset(naive - 3600);
+    Some(naive - offset)
+}
+
+/// A UTC time from Brightspace as local Dutch time (`2026-10-30T17:00`).
+pub fn local_from_utc(text: &str) -> Option<String> {
+    unix_from_utc(text).map(amsterdam_local)
+}
+
+#[cfg(test)]
+mod tests {
+    use super::*;
+
+    #[test]
+    fn local_time_rolls_over_the_year() {
+        let unix = days_from_civil(2026, 12, 31) * 86_400 + 23 * 3600 + 30 * 60;
+        assert_eq!(amsterdam_local(unix), "2027-01-01T00:30");
+    }
+
+    #[test]
+    fn utc_like_javascript() {
+        assert_eq!(utc_millis(1_796_112_858_123), "2026-12-01T08:14:18.123Z");
+        assert_eq!(utc_millis(0), "1970-01-01T00:00:00.000Z");
+    }
+
+    #[test]
+    fn dutch_local_time_follows_summer_time() {
+        // 2026-12-02 08:30 UTC = 09:30 CET
+        assert_eq!(amsterdam_local(1_796_200_200), "2026-12-02T09:30");
+        // 2026-07-01 10:00 UTC = 12:00 CEST
+        assert_eq!(amsterdam_local(1_782_900_000), "2026-07-01T12:00");
+        // summer time 2026: 29 March 01:00 UTC to 25 October 01:00 UTC
+        assert_eq!(amsterdam_offset(1_774_746_000 - 1), 3600);
+        assert_eq!(amsterdam_offset(1_774_746_000), 7200);
+        assert_eq!(amsterdam_offset(1_792_890_000 - 1), 7200);
+        assert_eq!(amsterdam_offset(1_792_890_000), 3600);
+    }
+
+    #[test]
+    fn brightspace_utc_times() {
+        assert_eq!(
+            unix_from_utc("2026-12-02T08:30:00.000Z"),
+            Some(1_796_200_200)
+        );
+        assert_eq!(unix_from_utc("2026-12-02T08:30:00Z"), Some(1_796_200_200));
+        assert_eq!(utc_text(1_796_200_200), "2026-12-02T08:30:00.000Z");
+        assert_eq!(
+            local_from_utc("2026-10-30T16:00:00.000Z").as_deref(),
+            Some("2026-10-30T17:00")
+        );
+        for bad in [
+            "2026-12-02",
+            "2026-12-02T08:30:00",
+            "2026-12-02T08:30:00+01:00",
+            "2026-02-30T08:30:00Z",
+            "2026-12-02T24:00:00Z",
+            "2026-12-02T08:30:00.Z",
+            "x",
+        ] {
+            assert_eq!(unix_from_utc(bad), None, "{bad}");
+        }
+    }
+
+    #[test]
+    fn local_dates_and_times() {
+        assert_eq!(unix_from_local("2026-12-02T09:30"), Some(1_796_200_200));
+        assert_eq!(
+            unix_from_local("2026-12-02")
+                .map(amsterdam_local)
+                .as_deref(),
+            Some("2026-12-02T00:00")
+        );
+        assert_eq!(unix_from_local("2026-07-01T12:00"), Some(1_782_900_000));
+        for bad in [
+            "2026-13-01",
+            "2026-12-02 09:30",
+            "2026-12-02T9:30",
+            "02-12-2026",
+        ] {
+            assert_eq!(unix_from_local(bad), None, "{bad}");
+        }
+    }
+}
diff --git a/crates/wh-http/src/files.rs b/crates/wh-http/src/files.rs
index 595bfc5..8d32de5 100644
--- a/crates/wh-http/src/files.rs
+++ b/crates/wh-http/src/files.rs
@@ -448,12 +448,12 @@ impl Progress {
 }
 
 /// Reports the time of every read.
-struct Watched {
-    inner: tokio::fs::File,
+struct Watched<R> {
+    inner: R,
     progress: Progress,
 }
 
-impl AsyncRead for Watched {
+impl<R: AsyncRead + Unpin> AsyncRead for Watched<R> {
     fn poll_read(
         self: Pin<&mut Self>,
         cx: &mut Context<'_>,
@@ -471,18 +471,133 @@ impl AsyncRead for Watched {
 
 /// `file` as a streamed request body, and its [`Progress`] for [`send_idle`].
 pub fn progress_body(file: tokio::fs::File) -> (reqwest::Body, Progress) {
+    progress_reader(file)
+}
+
+/// Any reader (a file between a body's own head and tail, say) as a streamed request body, and
+/// its [`Progress`] for [`send_idle`].
+pub fn progress_reader<R>(reader: R) -> (reqwest::Body, Progress)
+where
+    R: AsyncRead + Send + Sync + Unpin + 'static,
+{
     let progress = Progress {
         start: Instant::now(),
         last: Arc::new(AtomicU64::new(0)),
     };
     let reader = Watched {
-        inner: file,
+        inner: reader,
         progress: progress.clone(),
     };
     let body = reqwest::Body::wrap_stream(tokio_util::io::ReaderStream::new(reader));
     (body, progress)
 }
 
+/// A local file as a write preview describes it: what is sent later must be exactly this file.
+#[derive(Debug, Clone, PartialEq, Eq)]
+pub struct LocalFile {
+    /// Absolute, without symlinks.
+    pub abs: PathBuf,
+    pub name: String,
+    pub size: u64,
+    /// Modification time in nanoseconds since the Unix epoch, as text (JSON numbers lose
+    /// precision above 2^53).
+    pub modified: String,
+    /// `dev:ino` (Unix only).
+    pub file_id: Option<String>,
+}
+
+/// Why a local file cannot be sent: refused (nothing was sent; the message says why) or an I/O
+/// error while opening it.
+#[derive(Debug, Clone, PartialEq, Eq)]
+pub enum FileProblem {
+    Refused(String),
+    Io(String),
+}
+
+/// The file `abs` as `meta` describes it (from `stat` on the path or `fstat` on an open file).
+fn describe(abs: PathBuf, meta: &std::fs::Metadata) -> Result<LocalFile, FileProblem> {
+    if !meta.is_file() {
+        return Err(FileProblem::Refused(format!(
+            "{} is not a file",
+            abs.display()
+        )));
+    }
+    let name = abs
+        .file_name()
+        .map(|n| n.to_string_lossy().into_owned())
+        .ok_or_else(|| FileProblem::Refused(format!("{} has no file name", abs.display())))?;
+    let modified = meta
+        .modified()
+        .ok()
+        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
+        .map_or(0, |d| d.as_nanos());
+    Ok(LocalFile {
+        abs,
+        name,
+        size: meta.len(),
+        modified: modified.to_string(),
+        file_id: file_id(meta),
+    })
+}
+
+#[cfg(unix)]
+fn file_id(meta: &std::fs::Metadata) -> Option<String> {
+    use std::os::unix::fs::MetadataExt;
+    Some(format!("{}:{}", meta.dev(), meta.ino()))
+}
+
+#[cfg(not(unix))]
+fn file_id(_: &std::fs::Metadata) -> Option<String> {
+    None
+}
+
+/// The file `path` leads to now (symlinks resolved).
+pub fn local_file(path: &Path) -> Result<LocalFile, FileProblem> {
+    let abs = std::fs::canonicalize(path)
+        .map_err(|e| FileProblem::Refused(format!("cannot read {}: {e}", path.display())))?;
+    let meta = std::fs::metadata(&abs)
+        .map_err(|e| FileProblem::Refused(format!("cannot read {}: {e}", abs.display())))?;
+    describe(abs, &meta)
+}
+
+/// The file of a preview (`planned`), opened, when its path still leads to exactly that file:
+/// the same path without symlinks, name, size, modification time and (Unix) device and inode,
+/// both on the path and on the open handle (`fstat`), so what is streamed is what was checked.
+/// `what` completes "nothing was …" (`uploaded`, `submitted`).
+pub async fn open_unchanged(
+    planned: &LocalFile,
+    what: &str,
+) -> Result<(tokio::fs::File, LocalFile), FileProblem> {
+    let shown = planned.abs.display();
+    let on_path = local_file(&planned.abs)?;
+    if on_path.abs != planned.abs {
+        return Err(FileProblem::Refused(format!(
+            "{shown} now leads to {}; nothing was {what}",
+            on_path.abs.display()
+        )));
+    }
+    if on_path.name != planned.name {
+        return Err(FileProblem::Refused(format!(
+            "{shown} is called {} now, not {}; nothing was {what}",
+            on_path.name, planned.name
+        )));
+    }
+    let file = tokio::fs::File::open(&planned.abs)
+        .await
+        .map_err(|e| FileProblem::Io(format!("{shown}: {e}")))?;
+    let meta = file
+        .metadata()
+        .await
+        .map_err(|e| FileProblem::Io(format!("{shown}: {e}")))?;
+    let opened = describe(on_path.abs.clone(), &meta)?;
+    if opened != on_path || &opened != planned {
+        return Err(FileProblem::Refused(format!(
+            "{shown} changed since the preview; nothing was {what}"
+        )));
+    }
+    Ok((file, opened))
+}
+
 /// Send `request`, abandoned when its body was not read and no answer came for `idle`.
 pub async fn send_idle(
     request: reqwest::RequestBuilder,
@@ -703,4 +818,27 @@ mod tests {
                 .is_err()
         );
     }
+
+    #[tokio::test]
+    async fn a_previewed_file_must_be_unchanged_when_it_is_sent() {
+        let dir = tempfile::tempdir().unwrap();
+        let path = dir.path().join("verslag.pdf");
+        std::fs::write(&path, b"abc").unwrap();
+        let planned = local_file(&path).unwrap();
+        assert_eq!(planned.name, "verslag.pdf");
+        assert_eq!(planned.size, 3);
+        let (_, opened) = open_unchanged(&planned, "submitted").await.unwrap();
+        assert_eq!(opened, planned);
+
+        std::fs::write(&path, b"abcd").unwrap();
+        let e = open_unchanged(&planned, "submitted").await.unwrap_err();
+        assert!(
+            matches!(&e, FileProblem::Refused(m) if m.ends_with("changed since the preview; nothing was submitted")),
+            "{e:?}"
+        );
+        assert!(matches!(
+            local_file(dir.path()),
+            Err(FileProblem::Refused(m)) if m.ends_with("is not a file")
+        ));
+    }
 }
diff --git a/crates/wh-http/src/lib.rs b/crates/wh-http/src/lib.rs
index de44202..0aae0c7 100644
--- a/crates/wh-http/src/lib.rs
+++ b/crates/wh-http/src/lib.rs
@@ -1,6 +1,7 @@
 //! HTTP client and HTML form helpers shared by all windesheim-mcp crates.
 
 pub mod client;
+pub mod clock;
 pub mod files;
 pub mod forms;
 
PATCH
```

- [ ] **Step 2: Run the tests**

Run: `cargo test -p wh-http && cargo test -p wh-ans`
Expected: `wh-http` unit tests include `clock::tests::brightspace_utc_times`, `clock::tests::local_dates_and_times`, `files::tests::a_previewed_file_must_be_unchanged_when_it_is_sent` (all pass); every `wh-ans` test passes unchanged.

- [ ] **Step 3: Check the workspace**

Run: `cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`
Expected: no warnings; 346 tests pass.

- [ ] **Step 4: Commit**

```bash
git add Cargo.lock crates/wh-http crates/wh-ans
git commit -m "refactor(wh-http): shared clock and local-file checks for every source's writes

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 2: `wh-brightspace` crate: Valence models and pure conversions

The Valence answers this phase uses, as typed structs that ignore unknown fields and require the ones we rely on, and pure functions to the tools' shapes: courses (only `Course Offering`, type 3), the content tree (files get a `download` reference, links an absolute URL, `select` finds a module by id, title or ` > ` path and names the candidates when ambiguous), dropbox folders with the student's submissions and feedback (phase from the availability dates, `late` from the due date, submission rule, group flag), grades, announcements and calendar events. Times become local Dutch time; a time in an unknown format is kept as sent (never guessed). `Item` is the `download` reference with its text form and Valence file route.

**Files:**
- Create: `crates/wh-brightspace/Cargo.toml`, `crates/wh-brightspace/src/{lib.rs,error.rs,valence.rs,model.rs,parse.rs}`
- Modify: `Cargo.toml` (workspace member and dependency `wh-brightspace`)
- Test: `crates/wh-brightspace/tests/parse.rs`; unit tests in `parse.rs`
- Uses (already committed): every fixture in `crates/wh-brightspace/tests/fixtures/`

**Interfaces:**
- Consumes: `wh_http::clock` (Task 1).
- Produces:
  - `ParseError { what: &'static str, detail: String }`; `BsError { SiteChanged { what, detail, url }, NotFound(String), Forbidden(String), Upstream { status, url }, Refused(String), Unconfirmed(String), ForeignLink(String), Io(String) }` with `From<PageProblem>`
  - `valence::{PagedResultSet<T>, PagingInfo, ObjectListPage<T>, RichText, WhoAmI, MyOrgUnitInfo, OrgUnitInfo, OrgUnitType, AccessInfo, Toc, TocModule, TocTopic, FileBlock, LinkBlock, DropboxFolder, Availability, Assessment, EntityDropbox, Entity, Submission, SubmissionFile, Feedback, GradeValue, NewsItem, CalendarEvent, AssociatedEntity}`
  - models (serde + `JsonSchema`): `Course`, `ContentModule`, `ContentTopic`, `FileRef`, `LinkRef`, `Phase { Upcoming, Open, Closed }`, `SubmissionState { NotSubmitted, Submitted, Draft, Feedback, Unknown }`, `SubmissionRule { KeepAll, Overwrite, OnlyOne, Unknown }`, `Assignment`, `SubmissionOut`, `FeedbackOut`, `CourseGrades`, `Grade`, `Announcement`, `Event`, `Downloaded`; `Item { Topic, FolderFile, SubmissionFile, FeedbackFile, NewsFile }` with `Display`, `FromStr<Err = String>`, `Item::path(&self, le: &str) -> String`
  - `parse::{COURSE_OFFERING: u64 = 3, json<T: DeserializeOwned>(&'static str, &str) -> Result<T, ParseError>, text(Option<&RichText>) -> Option<String>, courses(Vec<MyOrgUnitInfo>) -> Vec<Course>, content(u64, Toc, &Url) -> Vec<ContentModule>, select(&[ContentModule], &str) -> Result<(Vec<String>, ContentModule), String>, phase(&DropboxFolder, i64) -> Phase, rule(Option<u8>) -> Option<SubmissionRule>, submission_type(u8) -> String, assignment(u64, &str, DropboxFolder, Vec<EntityDropbox>, i64, &Url) -> Assignment, grades(Vec<GradeValue>) -> Vec<Grade>, announcement(u64, &str, NewsItem) -> Announcement, event(CalendarEvent) -> Event}`

- [ ] **Step 1: Write the failing tests**

```bash
git apply --ignore-whitespace <<'PATCH'
diff --git a/crates/wh-brightspace/tests/parse.rs b/crates/wh-brightspace/tests/parse.rs
new file mode 100644
index 0000000..2922b8f
--- /dev/null
+++ b/crates/wh-brightspace/tests/parse.rs
@@ -0,0 +1,285 @@
+//! The pure conversions on the anonymised fixtures (`tests/fixtures/README.md`).
+
+use url::Url;
+use wh_brightspace::valence::{
+    CalendarEvent, DropboxFolder, EntityDropbox, GradeValue, MyOrgUnitInfo, NewsItem,
+    ObjectListPage, PagedResultSet, Toc,
+};
+use wh_brightspace::{Item, Phase, SubmissionRule, SubmissionState, parse};
+use wh_http::clock::unix_from_utc;
+
+fn fixture(name: &str) -> String {
+    let p = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
+    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{p}: {e}"))
+}
+
+fn origin() -> Url {
+    "https://leren.windesheim.nl/".parse().unwrap()
+}
+
+fn now() -> i64 {
+    unix_from_utc("2026-12-02T08:30:00.000Z").unwrap()
+}
+
+#[test]
+fn only_course_offerings_are_courses() {
+    let page: PagedResultSet<MyOrgUnitInfo> =
+        parse::json("enrollments", &fixture("myenrollments.json")).unwrap();
+    assert!(!page.paging_info.has_more_items);
+    assert_eq!(page.items.len(), 3);
+    let courses = parse::courses(page.items);
+    assert_eq!(courses.len(), 1);
+    let c = &courses[0];
+    assert_eq!(c.id, 202642);
+    assert_eq!(c.name, "Basisconcepten ICT 1 (26/27)");
+    assert_eq!(c.code.as_deref(), Some("V.ICTBC1_2627"));
+    assert!(c.active && c.can_access);
+    assert_eq!(c.last_accessed.as_deref(), Some("2026-12-01T11:00"));
+}
+
+#[test]
+fn a_changed_answer_is_a_parse_error() {
+    let e =
+        parse::json::<PagedResultSet<MyOrgUnitInfo>>("enrollments", r#"{"Items":[]}"#).unwrap_err();
+    assert_eq!(e.what, "enrollments");
+    assert!(e.detail.contains("PagingInfo"), "{e}");
+    let e = parse::json::<Vec<DropboxFolder>>("dropbox folders", r#"[{"Id":1}]"#).unwrap_err();
+    assert!(e.detail.contains("Name"), "{e}");
+}
+
+#[test]
+fn the_content_tree_with_files_and_links() {
+    let toc: Toc = parse::json("content", &fixture("toc.json")).unwrap();
+    let modules = parse::content(202642, toc, &origin());
+    assert_eq!(modules.len(), 1);
+    let root = &modules[0];
+    assert_eq!(root.title, "September 26/27");
+    assert_eq!(root.modules.len(), 2);
+    let algemeen = &root.modules[0];
+    assert_eq!(algemeen.topics.len(), 4);
+    let casus = &algemeen.topics[0];
+    assert_eq!(casus.id, 1698579);
+    assert_eq!(casus.kind, "file");
+    assert_eq!(casus.download.as_deref(), Some("topic/202642/1698579"));
+    assert_eq!(
+        casus.url.as_deref(),
+        Some("https://leren.windesheim.nl/content/enforced/202642-V.ICTBC1_2627/Untitled.html")
+    );
+    assert_eq!(casus.modified_at.as_deref(), Some("2026-08-27T14:19"));
+    fn topics(m: &wh_brightspace::ContentModule) -> Vec<&wh_brightspace::ContentTopic> {
+        m.topics
+            .iter()
+            .chain(m.modules.iter().flat_map(topics))
+            .collect()
+    }
+    let all = topics(root);
+    assert_eq!(all.len(), 14);
+    let link = all.iter().find(|t| t.kind == "link").unwrap();
+    assert_eq!(link.id, 1698986);
+    assert_eq!(link.download, None);
+    assert_eq!(
+        link.url.as_deref(),
+        Some("https://ans.app/universities/178/courses/716245/assignments/1947973/uploads")
+    );
+}
+
+#[test]
+fn a_module_by_id_title_or_path() {
+    let toc: Toc = parse::json("content", &fixture("toc.json")).unwrap();
+    let modules = parse::content(202642, toc, &origin());
+    let (path, m) = parse::select(&modules, "1698568").unwrap();
+    assert_eq!(m.title, "Casusinformatie");
+    assert_eq!(
+        path,
+        [
+            "September 26/27",
+            "📩 Infrastructuur (IN)",
+            "Casusinformatie"
+        ]
+    );
+    let (_, m) = parse::select(&modules, "casusinfo").unwrap();
+    assert_eq!(m.id, 1698568);
+    let (_, m) = parse::select(
+        &modules,
+        "September 26/27 > 📩 Infrastructuur (IN) > Week 2",
+    )
+    .unwrap();
+    assert_eq!(m.id, 1698570);
+    let e = parse::select(&modules, "nergens").unwrap_err();
+    assert!(
+        e.contains("no module matches") && e.contains("💡 Algemeen"),
+        "{e}"
+    );
+    let e = parse::select(&modules, "in").unwrap_err();
+    assert!(e.contains("several modules"), "{e}");
+    let e = parse::select(&modules, "42").unwrap_err();
+    assert!(e.contains("no module with id 42"), "{e}");
+}
+
+#[test]
+fn folders_with_their_rule_attachments_and_dates() {
+    let folders: Vec<DropboxFolder> =
+        parse::json("dropbox folders", &fixture("dropbox_folders.json")).unwrap();
+    assert_eq!(folders.len(), 4);
+    assert!(folders.iter().all(|f| f.submissions_rule == Some(2)));
+    let mine: Vec<EntityDropbox> =
+        parse::json("submissions", &fixture("mysubmissions_empty.json")).unwrap();
+    let with_file = folders.iter().find(|f| f.id == 179674).unwrap().clone();
+    let a = parse::assignment(202642, "BC1", with_file, mine, now(), &origin());
+    assert_eq!(a.state, SubmissionState::NotSubmitted);
+    assert_eq!(a.phase, Phase::Open);
+    assert!(!a.late);
+    assert_eq!(a.rule, Some(SubmissionRule::KeepAll));
+    assert_eq!(a.submission_type, "file");
+    assert!(!a.group);
+    assert_eq!(
+        a.instructions.as_deref(),
+        Some("Synthetische instructie bij deze opdracht.")
+    );
+    assert_eq!(a.attachments.len(), 1);
+    assert_eq!(a.attachments[0].name, "voorbeeld-bijlage.drawio");
+    assert_eq!(a.attachments[0].download, "folder/202642/179674/3900001");
+}
+
+#[test]
+fn a_submission_and_published_feedback() {
+    let folders: Vec<DropboxFolder> =
+        parse::json("dropbox folders", &fixture("dropbox_folders.json")).unwrap();
+    let folder = folders.iter().find(|f| f.id == 179672).unwrap().clone();
+    let mine: Vec<EntityDropbox> =
+        parse::json("submissions", &fixture("mysubmissions_feedback.json")).unwrap();
+    let a = parse::assignment(202642, "BC1", folder, mine, now(), &origin());
+    assert_eq!(a.due_at.as_deref(), Some("2026-10-30T17:00"));
+    assert!(a.late);
+    assert_eq!(a.state, SubmissionState::Feedback);
+    assert_eq!(a.submissions.len(), 1);
+    let s = &a.submissions[0];
+    assert_eq!(s.id, 2000002);
+    assert_eq!(s.submitted_at.as_deref(), Some("2026-10-30T15:00"));
+    assert_eq!(s.comment, None);
+    assert_eq!(s.files[0].name, "zelfevaluatie-voorbeeld.docx");
+    assert_eq!(
+        s.files[0].download,
+        "submission/202642/179672/2000002/3000002"
+    );
+    let f = a.feedback.unwrap();
+    assert!(f.graded);
+    assert_eq!(f.score, None);
+    assert_eq!(
+        f.files[0].download,
+        "feedback/202642/179672/user/1000001/3000003"
+    );
+
+    let mine: Vec<EntityDropbox> =
+        parse::json("submissions", &fixture("mysubmissions_submitted.json")).unwrap();
+    let folder = folders.iter().find(|f| f.id == 179670).unwrap().clone();
+    let a = parse::assignment(202642, "BC1", folder, mine, now(), &origin());
+    assert_eq!(a.state, SubmissionState::Submitted);
+    assert_eq!(a.feedback, None);
+    assert_eq!(a.submissions[0].files[0].name, "werkstuk-voorbeeld.pdf");
+}
+
+#[test]
+fn availability_dates_decide_the_phase() {
+    let folders: Vec<DropboxFolder> =
+        parse::json("dropbox folders", &fixture("dropbox_folders.json")).unwrap();
+    let mut f = folders[0].clone();
+    f.availability = Some(wh_brightspace::valence::Availability {
+        start_date: Some("2026-12-03T08:00:00.000Z".into()),
+        end_date: Some("2026-12-10T16:00:00.000Z".into()),
+    });
+    assert_eq!(parse::phase(&f, now()), Phase::Upcoming);
+    let t = |s: &str| unix_from_utc(s).unwrap();
+    assert_eq!(parse::phase(&f, t("2026-12-03T08:00:00.000Z")), Phase::Open);
+    assert_eq!(
+        parse::phase(&f, t("2026-12-10T16:00:00.000Z")),
+        Phase::Closed
+    );
+}
+
+#[test]
+fn grades_news_and_calendar() {
+    let values: Vec<GradeValue> = parse::json("grades", &fixture("grades.json")).unwrap();
+    let grades = parse::grades(values);
+    assert_eq!(grades.len(), 2);
+    assert_eq!(grades[0].kind, "numeric");
+    assert_eq!(grades[0].points, Some(7.5));
+    assert_eq!(grades[0].out_of, Some(10.0));
+    assert_eq!(grades[0].displayed.as_deref(), Some("7,5 / 10"));
+    assert_eq!(
+        grades[0].comment.as_deref(),
+        Some("Synthetische opmerking bij dit cijfer.")
+    );
+    assert_eq!(grades[0].released_at.as_deref(), Some("2026-11-21T09:00"));
+    assert_eq!(grades[1].kind, "text");
+    assert_eq!(grades[1].points, None);
+
+    let news: Vec<NewsItem> = parse::json("news", &fixture("news.json")).unwrap();
+    let a = parse::announcement(202642, "BC1", news[0].clone());
+    assert_eq!(a.title, "Synthetische mededeling met bijlage");
+    assert_eq!(
+        a.text.as_deref(),
+        Some("Synthetische tekst van een mededeling.")
+    );
+    assert_eq!(a.published_at.as_deref(), Some("2026-11-30T09:00"));
+    assert!(a.pinned);
+    assert_eq!(a.attachments[0].download, "news/202642/600001/3800001");
+    assert_eq!(a.attachments[0].size_bytes, Some(45678));
+
+    let page: ObjectListPage<CalendarEvent> =
+        parse::json("calendar", &fixture("calendar.json")).unwrap();
+    assert_eq!(page.next, None);
+    let events: Vec<_> = page.objects.into_iter().map(parse::event).collect();
+    assert_eq!(events.len(), 2);
+    assert_eq!(events[0].title, "Inleverpunt DP0.3");
+    assert_eq!(events[0].starts_at.as_deref(), Some("2026-11-06T17:00"));
+    assert_eq!(
+        events[0].course.as_deref(),
+        Some("Basisconcepten ICT 1 (26/27)")
+    );
+    assert_eq!(events[0].location, None);
+    assert_eq!(
+        events[0].link.as_deref(),
+        Some("https://leren.windesheim.nl/d2l/le/content/202642/viewContent/1781388/View")
+    );
+}
+
+#[test]
+fn download_references_round_trip() {
+    for text in [
+        "topic/202642/1698579",
+        "folder/202642/179674/3900001",
+        "submission/202642/179672/2000002/3000002",
+        "feedback/202642/179672/user/1000001/3000003",
+        "feedback/202642/179672/group/77/3000003",
+        "news/202642/600001/3800001",
+    ] {
+        let item: Item = text.parse().unwrap();
+        assert_eq!(item.to_string(), text);
+    }
+    let item: Item = "topic/202642/1698579".parse().unwrap();
+    assert_eq!(
+        item.path("1.98"),
+        "/d2l/api/le/1.98/202642/content/topics/1698579/file?stream=false"
+    );
+    let item: Item = "feedback/202642/179672/user/1000001/3000003"
+        .parse()
+        .unwrap();
+    assert_eq!(
+        item.path("1.98"),
+        "/d2l/api/le/1.98/202642/dropbox/folders/179672/feedback/user/1000001/attachments/3000003"
+    );
+    for bad in [
+        "",
+        "topic/1",
+        "topic/a/b",
+        "feedback/1/2/team/3/4",
+        "https://leren.windesheim.nl/x",
+    ] {
+        let e = bad.parse::<Item>().unwrap_err();
+        assert!(
+            e.contains("not a Brightspace download reference"),
+            "{bad}: {e}"
+        );
+    }
+}
PATCH
```

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p wh-brightspace --test parse`
Expected: error: package ID specification `wh-brightspace` did not match any packages.

- [ ] **Step 3: Implement**

```bash
git apply --ignore-whitespace <<'PATCH'
diff --git a/Cargo.toml b/Cargo.toml
index ef70663..fe72b52 100644
--- a/Cargo.toml
+++ b/Cargo.toml
@@ -5,6 +5,7 @@ members = [
     "crates/wh-auth",
     "crates/wh-session",
     "crates/wh-ans",
+    "crates/wh-brightspace",
     "crates/wh-mcp",
     "crates/windesheim-mcp",
 ]
@@ -21,6 +22,7 @@ wh-http = { path = "crates/wh-http" }
 wh-auth = { path = "crates/wh-auth" }
 wh-session = { path = "crates/wh-session" }
 wh-ans = { path = "crates/wh-ans" }
+wh-brightspace = { path = "crates/wh-brightspace" }
 wh-mcp = { path = "crates/wh-mcp" }
 tokio = { version = "1.54", features = ["macros", "rt-multi-thread", "time", "sync"] }
 reqwest = { version = "0.13", default-features = false, features = ["rustls", "cookies", "form", "json", "query", "multipart", "stream"] }
diff --git a/crates/wh-brightspace/Cargo.toml b/crates/wh-brightspace/Cargo.toml
new file mode 100644
index 0000000..64030a0
--- /dev/null
+++ b/crates/wh-brightspace/Cargo.toml
@@ -0,0 +1,33 @@
+[package]
+name = "wh-brightspace"
+version.workspace = true
+edition.workspace = true
+rust-version.workspace = true
+license.workspace = true
+publish = false
+
+[features]
+live = []
+
+[dependencies]
+wh-http.workspace = true
+wh-session.workspace = true
+url.workspace = true
+tokio = { workspace = true, features = ["fs", "io-util"] }
+reqwest.workspace = true
+mime_guess.workspace = true
+rand.workspace = true
+scraper.workspace = true
+serde.workspace = true
+serde_json.workspace = true
+schemars.workspace = true
+thiserror.workspace = true
+
+[dev-dependencies]
+wh-auth.workspace = true
+wiremock.workspace = true
+tempfile.workspace = true
+tokio = { workspace = true, features = ["net"] }
+
+[lints]
+workspace = true
diff --git a/crates/wh-brightspace/src/error.rs b/crates/wh-brightspace/src/error.rs
new file mode 100644
index 0000000..5e6f271
--- /dev/null
+++ b/crates/wh-brightspace/src/error.rs
@@ -0,0 +1,65 @@
+//! What Brightspace answered when the session itself worked (session problems are
+//! [`wh_session::SessionError`]).
+
+use wh_session::PageProblem;
+
+/// A Valence answer did not have the shape this crate relies on (spec §7: `SiteChanged`).
+#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
+#[error("Brightspace's {what} answer has changed: {detail}")]
+pub struct ParseError {
+    /// Which answer: `enrollments`, `content`, `dropbox folders`, `submissions`, `grades`,
+    /// `news`, `calendar`, `whoami`, `xsrf token`.
+    pub what: &'static str,
+    /// What was missing or unreadable.
+    pub detail: String,
+}
+
+impl ParseError {
+    pub fn new(what: &'static str, detail: impl Into<String>) -> Self {
+        Self {
+            what,
+            detail: detail.into(),
+        }
+    }
+}
+
+#[derive(Debug, thiserror::Error)]
+pub enum BsError {
+    /// An answer lacked what this crate needs.
+    #[error("Brightspace's {what} answer has changed ({detail}; {url})")]
+    SiteChanged {
+        what: &'static str,
+        detail: String,
+        /// Without query or fragment.
+        url: String,
+    },
+    #[error("not found on Brightspace: {0}")]
+    NotFound(String),
+    /// HTTP 403 while the session works (Brightspace checked `whoami`): the student may not see
+    /// this, or the course has no such tool.
+    #[error("Brightspace does not show the student {0}")]
+    Forbidden(String),
+    #[error("Brightspace answered HTTP {status} for {url}")]
+    Upstream { status: u16, url: String },
+    /// The action is not possible (folder closed, file type not accepted, …); nothing was sent.
+    #[error("{0}")]
+    Refused(String),
+    /// A write request was sent, but its effect could not be confirmed.
+    #[error("{0}")]
+    Unconfirmed(String),
+    /// A link (or an answer's address) that is not on Brightspace: it is not followed.
+    #[error("Brightspace linked to {0}, which is not an address on Brightspace; not followed")]
+    ForeignLink(String),
+    #[error("{0}")]
+    Io(String),
+}
+
+impl From<PageProblem> for BsError {
+    fn from(p: PageProblem) -> Self {
+        match p {
+            PageProblem::ForeignLink(link) => BsError::ForeignLink(link),
+            PageProblem::NotFound(path) => BsError::NotFound(path),
+            PageProblem::Upstream { status, url } => BsError::Upstream { status, url },
+        }
+    }
+}
diff --git a/crates/wh-brightspace/src/lib.rs b/crates/wh-brightspace/src/lib.rs
new file mode 100644
index 0000000..b703c97
--- /dev/null
+++ b/crates/wh-brightspace/src/lib.rs
@@ -0,0 +1,12 @@
+//! Brightspace (leren.windesheim.nl): the Valence REST API on the shared session's cookies
+//! (spec §3.3). Valence answers are read into typed structs ([`valence`]) that ignore fields this
+//! crate does not use and fail on a missing field it relies on (spec §7: never guess); they are
+//! turned into the tools' own shapes ([`model`]) by pure functions ([`parse`]).
+
+pub mod error;
+pub mod model;
+pub mod parse;
+pub mod valence;
+
+pub use error::{BsError, ParseError};
+pub use model::*;
diff --git a/crates/wh-brightspace/src/model.rs b/crates/wh-brightspace/src/model.rs
new file mode 100644
index 0000000..be292e4
--- /dev/null
+++ b/crates/wh-brightspace/src/model.rs
@@ -0,0 +1,384 @@
+//! What the Brightspace tools return (snake_case JSON with a schema). Times are local Dutch time
+//! (`2026-10-30T17:00`) unless a field says UTC. Files carry a `download` reference for
+//! `bs_download` ([`Item`]).
+
+use schemars::JsonSchema;
+use serde::{Deserialize, Serialize};
+
+/// A course offering the student is enrolled in.
+#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
+pub struct Course {
+    /// The org unit id (used by every other Brightspace tool).
+    pub id: u64,
+    pub name: String,
+    pub code: Option<String>,
+    /// Brightspace's own "active" flag of the enrollment.
+    pub active: bool,
+    pub can_access: bool,
+    /// When the student last opened the course (local time).
+    pub last_accessed: Option<String>,
+    pub home_url: Option<String>,
+}
+
+/// A module of a course's content, with its sub-modules and topics.
+#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
+pub struct ContentModule {
+    pub id: u64,
+    pub title: String,
+    pub description: Option<String>,
+    pub hidden: bool,
+    pub locked: bool,
+    pub starts_at: Option<String>,
+    pub ends_at: Option<String>,
+    pub modules: Vec<ContentModule>,
+    pub topics: Vec<ContentTopic>,
+}
+
+/// A content topic: a file (downloadable), a link, or another kind Brightspace names.
+#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
+pub struct ContentTopic {
+    pub id: u64,
+    pub title: String,
+    /// `file`, `link`, or Brightspace's own name in lower case.
+    pub kind: String,
+    /// For a link: where it goes. For a file: its address on Brightspace (needs the session; use
+    /// `download`).
+    pub url: Option<String>,
+    /// For a file: the reference for `bs_download`.
+    pub download: Option<String>,
+    pub hidden: bool,
+    pub locked: bool,
+    /// Brightspace marks the topic as broken (a missing file or link).
+    pub broken: bool,
+    /// Brightspace shows the topic as new for the student.
+    pub unread: bool,
+    pub starts_at: Option<String>,
+    pub ends_at: Option<String>,
+    pub modified_at: Option<String>,
+    pub description: Option<String>,
+}
+
+/// A file on Brightspace and how to download it.
+#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
+pub struct FileRef {
+    pub name: String,
+    pub size_bytes: Option<u64>,
+    /// The reference for `bs_download`.
+    pub download: String,
+}
+
+/// A link (in a folder or in feedback).
+#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
+pub struct LinkRef {
+    pub name: Option<String>,
+    pub url: String,
+}
+
+/// Whether the folder takes submissions now ([`Assignment::phase`]).
+#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
+#[serde(rename_all = "snake_case")]
+pub enum Phase {
+    /// Before the folder's start date.
+    Upcoming,
+    /// Submissions possible (after the due date they are late, see `late`).
+    Open,
+    /// After the folder's end date.
+    Closed,
+}
+
+/// The student's state in a folder (Valence `Status`).
+#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
+#[serde(rename_all = "snake_case")]
+pub enum SubmissionState {
+    NotSubmitted,
+    Submitted,
+    Draft,
+    /// Feedback (and maybe a score) is published.
+    Feedback,
+    Unknown,
+}
+
+/// What a later submission does to earlier ones (Valence `SubmissionsRule`, `le` 1.98+).
+#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
+#[serde(rename_all = "snake_case")]
+pub enum SubmissionRule {
+    /// Every submission is kept.
+    KeepAll,
+    /// A new submission replaces the earlier one.
+    Overwrite,
+    /// Only one submission is allowed.
+    OnlyOne,
+    Unknown,
+}
+
+/// A dropbox folder (assignment) with the student's submissions and feedback.
+#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
+pub struct Assignment {
+    /// The folder id.
+    pub id: u64,
+    pub course_id: u64,
+    pub course: String,
+    pub name: String,
+    pub instructions: Option<String>,
+    /// The deadline (local time); after it a submission is late.
+    pub due_at: Option<String>,
+    pub available_from: Option<String>,
+    /// After this (local time) the folder takes no submissions.
+    pub available_until: Option<String>,
+    pub phase: Phase,
+    /// The due date has passed.
+    pub late: bool,
+    /// `file`, `text`, `on_paper`, `observed`, `file_or_text`.
+    pub submission_type: String,
+    /// A group folder: one submission for the whole group.
+    pub group: bool,
+    pub rule: Option<SubmissionRule>,
+    /// The maximum score, when the folder has one.
+    pub out_of: Option<f64>,
+    pub attachments: Vec<FileRef>,
+    pub links: Vec<LinkRef>,
+    pub state: SubmissionState,
+    pub submissions: Vec<SubmissionOut>,
+    pub feedback: Option<FeedbackOut>,
+}
+
+#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
+pub struct SubmissionOut {
+    pub id: u64,
+    pub submitted_at: Option<String>,
+    pub comment: Option<String>,
+    pub files: Vec<FileRef>,
+}
+
+#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
+pub struct FeedbackOut {
+    /// False: the feedback is still a draft.
+    pub graded: bool,
+    pub score: Option<f64>,
+    pub out_of: Option<f64>,
+    /// The grade scheme symbol, when the folder uses one.
+    pub symbol: Option<String>,
+    pub text: Option<String>,
+    pub files: Vec<FileRef>,
+    pub links: Vec<LinkRef>,
+    /// How many rubric assessments Brightspace returned (their content is not read yet).
+    pub rubrics: usize,
+}
+
+/// The student's grades in one course.
+#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
+pub struct CourseGrades {
+    pub course_id: u64,
+    pub course: String,
+    /// False: the course shows the student no grades (no grades tool, or none released).
+    pub available: bool,
+    pub grades: Vec<Grade>,
+}
+
+#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
+pub struct Grade {
+    pub id: String,
+    pub name: String,
+    /// `numeric`, `pass_fail`, `select_box`, `text`, `calculated`, `formula`,
+    /// `final_calculated`, `final_adjusted`, `category`.
+    pub kind: String,
+    /// The grade as Brightspace shows it.
+    pub displayed: Option<String>,
+    pub points: Option<f64>,
+    pub out_of: Option<f64>,
+    pub comment: Option<String>,
+    pub released_at: Option<String>,
+    pub modified_at: Option<String>,
+}
+
+/// An announcement (news item).
+#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
+pub struct Announcement {
+    pub id: u64,
+    pub course_id: u64,
+    pub course: String,
+    pub title: String,
+    pub text: Option<String>,
+    /// When it was published (its start date, else its creation date; local time).
+    pub published_at: Option<String>,
+    pub pinned: bool,
+    pub attachments: Vec<FileRef>,
+}
+
+/// A calendar event.
+#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
+pub struct Event {
+    pub id: u64,
+    pub course_id: Option<u64>,
+    pub course: Option<String>,
+    pub title: String,
+    pub description: Option<String>,
+    pub starts_at: Option<String>,
+    pub ends_at: Option<String>,
+    pub all_day: bool,
+    pub location: Option<String>,
+    /// The event on Brightspace.
+    pub url: Option<String>,
+    /// What the event belongs to (a content topic, a folder, …) on Brightspace.
+    pub link: Option<String>,
+}
+
+/// A downloaded file.
+#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
+pub struct Downloaded {
+    /// The reference it was downloaded by.
+    pub item: String,
+    /// Absolute path of the new file.
+    pub path: String,
+    pub file_name: String,
+    pub size_bytes: u64,
+    pub content_type: Option<String>,
+}
+
+/// Something `bs_download` can fetch. Its text form (`topic/202642/1698579`) is what the read
+/// tools put in `download`.
+#[derive(Debug, Clone, Copy, PartialEq, Eq)]
+pub enum Item {
+    /// A content file topic.
+    Topic { course: u64, topic: u64 },
+    /// A file the teacher attached to a dropbox folder.
+    FolderFile { course: u64, folder: u64, file: u64 },
+    /// A file of one of the student's own submissions.
+    SubmissionFile {
+        course: u64,
+        folder: u64,
+        submission: u64,
+        file: u64,
+    },
+    /// A feedback file (`group`: the folder is a group folder).
+    FeedbackFile {
+        course: u64,
+        folder: u64,
+        group: bool,
+        entity: u64,
+        file: u64,
+    },
+    /// An announcement's attachment.
+    NewsFile { course: u64, news: u64, file: u64 },
+}
+
+impl std::fmt::Display for Item {
+    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
+        match *self {
+            Item::Topic { course, topic } => write!(f, "topic/{course}/{topic}"),
+            Item::FolderFile {
+                course,
+                folder,
+                file,
+            } => write!(f, "folder/{course}/{folder}/{file}"),
+            Item::SubmissionFile {
+                course,
+                folder,
+                submission,
+                file,
+            } => write!(f, "submission/{course}/{folder}/{submission}/{file}"),
+            Item::FeedbackFile {
+                course,
+                folder,
+                group,
+                entity,
+                file,
+            } => {
+                let kind = if group { "group" } else { "user" };
+                write!(f, "feedback/{course}/{folder}/{kind}/{entity}/{file}")
+            }
+            Item::NewsFile { course, news, file } => write!(f, "news/{course}/{news}/{file}"),
+        }
+    }
+}
+
+impl std::str::FromStr for Item {
+    type Err = String;
+
+    fn from_str(s: &str) -> Result<Self, String> {
+        let bad = || {
+            format!(
+                "{s:?} is not a Brightspace download reference (the `download` field of a \
+                 Brightspace tool's result, like topic/202642/1698579)"
+            )
+        };
+        let parts: Vec<&str> = s.trim().split('/').collect();
+        let n = |i: usize| -> Result<u64, String> {
+            parts.get(i).and_then(|p| p.parse().ok()).ok_or_else(bad)
+        };
+        let item = match (parts.first().copied(), parts.len()) {
+            (Some("topic"), 3) => Item::Topic {
+                course: n(1)?,
+                topic: n(2)?,
+            },
+            (Some("folder"), 4) => Item::FolderFile {
+                course: n(1)?,
+                folder: n(2)?,
+                file: n(3)?,
+            },
+            (Some("submission"), 5) => Item::SubmissionFile {
+                course: n(1)?,
+                folder: n(2)?,
+                submission: n(3)?,
+                file: n(4)?,
+            },
+            (Some("feedback"), 6) => Item::FeedbackFile {
+                course: n(1)?,
+                folder: n(2)?,
+                group: match parts[3] {
+                    "user" => false,
+                    "group" => true,
+                    _ => return Err(bad()),
+                },
+                entity: n(4)?,
+                file: n(5)?,
+            },
+            (Some("news"), 4) => Item::NewsFile {
+                course: n(1)?,
+                news: n(2)?,
+                file: n(3)?,
+            },
+            _ => return Err(bad()),
+        };
+        Ok(item)
+    }
+}
+
+impl Item {
+    /// The Valence path that answers with the file (`le` version `le`).
+    pub fn path(&self, le: &str) -> String {
+        match *self {
+            Item::Topic { course, topic } => {
+                format!("/d2l/api/le/{le}/{course}/content/topics/{topic}/file?stream=false")
+            }
+            Item::FolderFile {
+                course,
+                folder,
+                file,
+            } => format!("/d2l/api/le/{le}/{course}/dropbox/folders/{folder}/attachments/{file}"),
+            Item::SubmissionFile {
+                course,
+                folder,
+                submission,
+                file,
+            } => format!(
+                "/d2l/api/le/{le}/{course}/dropbox/folders/{folder}/submissions/{submission}/files/{file}"
+            ),
+            Item::FeedbackFile {
+                course,
+                folder,
+                group,
+                entity,
+                file,
+            } => {
+                let kind = if group { "group" } else { "user" };
+                format!(
+                    "/d2l/api/le/{le}/{course}/dropbox/folders/{folder}/feedback/{kind}/{entity}/attachments/{file}"
+                )
+            }
+            Item::NewsFile { course, news, file } => {
+                format!("/d2l/api/le/{le}/{course}/news/{news}/attachments/{file}")
+            }
+        }
+    }
+}
diff --git a/crates/wh-brightspace/src/parse.rs b/crates/wh-brightspace/src/parse.rs
new file mode 100644
index 0000000..443b969
--- /dev/null
+++ b/crates/wh-brightspace/src/parse.rs
@@ -0,0 +1,482 @@
+//! Pure functions from Valence answers to the tools' shapes (spec §4: parsers are pure and
+//! tested on fixtures).
+
+use serde::de::DeserializeOwned;
+use url::Url;
+use wh_http::clock;
+
+use crate::error::ParseError;
+use crate::model::{
+    Announcement, Assignment, ContentModule, ContentTopic, Course, Event, FeedbackOut, FileRef,
+    Grade, Item, LinkRef, Phase, SubmissionOut, SubmissionRule, SubmissionState,
+};
+use crate::valence::{
+    CalendarEvent, DropboxFolder, EntityDropbox, GradeValue, LinkBlock, MyOrgUnitInfo, NewsItem,
+    RichText, Toc, TocModule, TocTopic,
+};
+
+/// Windesheim's org unit type for courses (`Course Offering`; the other enrollments are the
+/// organization and class groups).
+pub const COURSE_OFFERING: u64 = 3;
+
+/// A Valence answer as `T`; a missing field Brightspace should have sent is a [`ParseError`].
+pub fn json<T: DeserializeOwned>(what: &'static str, body: &str) -> Result<T, ParseError> {
+    serde_json::from_str(body).map_err(|e| ParseError::new(what, e.to_string()))
+}
+
+/// A UTC time from Brightspace as local Dutch time; a time in another format is kept as sent.
+fn local(utc: Option<&str>) -> Option<String> {
+    let t = utc?.trim();
+    if t.is_empty() {
+        return None;
+    }
+    Some(clock::local_from_utc(t).unwrap_or_else(|| t.to_owned()))
+}
+
+/// The text of a `RichText`: the plain form, else the HTML form as text; `None` when empty.
+pub fn text(rich: Option<&RichText>) -> Option<String> {
+    let rich = rich?;
+    let plain = rich.text.as_deref().map(str::trim).unwrap_or_default();
+    if !plain.is_empty() {
+        return Some(plain.to_owned());
+    }
+    let html = rich.html.as_deref().unwrap_or_default();
+    let doc = scraper::Html::parse_fragment(html);
+    let words: Vec<&str> = doc
+        .root_element()
+        .text()
+        .flat_map(str::split_whitespace)
+        .collect();
+    (!words.is_empty()).then(|| words.join(" "))
+}
+
+fn absolute(origin: &Url, link: Option<&str>) -> Option<String> {
+    let link = link?.trim();
+    if link.is_empty() {
+        return None;
+    }
+    Some(
+        origin
+            .join(link)
+            .map_or_else(|_| link.to_owned(), |u| u.to_string()),
+    )
+}
+
+/// The student's course offerings among their enrollments, by name.
+pub fn courses(items: Vec<MyOrgUnitInfo>) -> Vec<Course> {
+    let mut out: Vec<Course> = items
+        .into_iter()
+        .filter(|i| i.org_unit.kind.id == COURSE_OFFERING)
+        .map(|i| Course {
+            id: i.org_unit.id,
+            name: i.org_unit.name,
+            code: i.org_unit.code,
+            active: i.access.is_active,
+            can_access: i.access.can_access,
+            last_accessed: local(i.access.last_accessed.as_deref()),
+            home_url: i.org_unit.home_url,
+        })
+        .collect();
+    out.sort_by_key(|c| c.name.to_lowercase());
+    out
+}
+
+fn topic(course: u64, t: TocTopic, origin: &Url) -> ContentTopic {
+    let kind = t.type_identifier.to_lowercase();
+    let download = (kind == "file").then(|| {
+        Item::Topic {
+            course,
+            topic: t.topic_id,
+        }
+        .to_string()
+    });
+    ContentTopic {
+        id: t.topic_id,
+        title: t.title,
+        url: absolute(origin, t.url.as_deref()),
+        download,
+        kind,
+        hidden: t.is_hidden,
+        locked: t.is_locked,
+        broken: t.is_broken,
+        unread: t.unread,
+        starts_at: local(t.start_date_time.as_deref()),
+        ends_at: local(t.end_date_time.as_deref()),
+        modified_at: local(t.last_modified_date.as_deref()),
+        description: text(t.description.as_ref()),
+    }
+}
+
+fn module(course: u64, m: TocModule, origin: &Url) -> ContentModule {
+    ContentModule {
+        id: m.module_id,
+        title: m.title,
+        description: text(m.description.as_ref()),
+        hidden: m.is_hidden,
+        locked: m.is_locked,
+        starts_at: local(m.start_date_time.as_deref()),
+        ends_at: local(m.end_date_time.as_deref()),
+        modules: m
+            .modules
+            .into_iter()
+            .map(|m| module(course, m, origin))
+            .collect(),
+        topics: m
+            .topics
+            .into_iter()
+            .map(|t| topic(course, t, origin))
+            .collect(),
+    }
+}
+
+/// A course's content tree; links are made absolute on `origin` (Brightspace).
+pub fn content(course: u64, toc: Toc, origin: &Url) -> Vec<ContentModule> {
+    toc.modules
+        .into_iter()
+        .map(|m| module(course, m, origin))
+        .collect()
+}
+
+/// Every module with the titles leading to it.
+fn all_modules<'a>(
+    modules: &'a [ContentModule],
+    above: &[String],
+    out: &mut Vec<(Vec<String>, &'a ContentModule)>,
+) {
+    for m in modules {
+        let mut path = above.to_vec();
+        path.push(m.title.clone());
+        all_modules(&m.modules, &path, out);
+        out.push((path, m));
+    }
+}
+
+/// The module `path` names: its id, or titles separated by ` > ` (each level the exact title,
+/// else the one title containing it, ignoring case), or one title anywhere in the tree. Returns
+/// the module and the titles leading to it; an unknown or ambiguous path is an error naming the
+/// candidates.
+pub fn select(
+    modules: &[ContentModule],
+    path: &str,
+) -> Result<(Vec<String>, ContentModule), String> {
+    let path = path.trim();
+    let mut all = Vec::new();
+    all_modules(modules, &[], &mut all);
+    let listed = |found: &[&(Vec<String>, &ContentModule)]| {
+        found
+            .iter()
+            .map(|(p, m)| format!("{:?} (id {})", p.join(" > "), m.id))
+            .collect::<Vec<_>>()
+            .join("; ")
+    };
+    if let Ok(id) = path.parse::<u64>() {
+        return all
+            .iter()
+            .find(|(_, m)| m.id == id)
+            .map(|(p, m)| (p.clone(), (*m).clone()))
+            .ok_or_else(|| format!("no module with id {id} in this course"));
+    }
+    let wanted: Vec<String> = path.split(" > ").map(|s| s.trim().to_lowercase()).collect();
+    let level_matches = |title: &str, want: &str, exact: bool| {
+        let title = title.trim().to_lowercase();
+        if exact {
+            title == want
+        } else {
+            title.contains(want)
+        }
+    };
+    let matches = |p: &[String], exact: bool| {
+        p.len() >= wanted.len()
+            && p[p.len() - wanted.len()..]
+                .iter()
+                .zip(&wanted)
+                .all(|(t, w)| level_matches(t, w, exact))
+            && (wanted.len() == 1 || p.len() == wanted.len())
+    };
+    for exact in [true, false] {
+        let found: Vec<&(Vec<String>, &ContentModule)> =
+            all.iter().filter(|(p, _)| matches(p, exact)).collect();
+        match found.as_slice() {
+            [] => continue,
+            [(p, m)] => return Ok((p.clone(), (*m).clone())),
+            many => {
+                return Err(format!(
+                    "{path:?} matches several modules: {}; name one by its id",
+                    listed(many)
+                ));
+            }
+        }
+    }
+    let top: Vec<&(Vec<String>, &ContentModule)> =
+        all.iter().filter(|(p, _)| p.len() <= 2).collect();
+    Err(format!(
+        "no module matches {path:?}; the top modules are: {}",
+        listed(&top)
+    ))
+}
+
+fn files(blocks: &[crate::valence::FileBlock], item: impl Fn(u64) -> Item) -> Vec<FileRef> {
+    blocks
+        .iter()
+        .map(|f| FileRef {
+            name: f.file_name.clone(),
+            size_bytes: f.size,
+            download: item(f.file_id).to_string(),
+        })
+        .collect()
+}
+
+fn links(blocks: &[LinkBlock], origin: &Url) -> Vec<LinkRef> {
+    blocks
+        .iter()
+        .filter_map(|l| {
+            Some(LinkRef {
+                name: l.link_name.clone(),
+                url: absolute(origin, l.href.as_deref())?,
+            })
+        })
+        .collect()
+}
+
+/// Whether the folder takes submissions at `now` (Unix seconds): before its start date
+/// upcoming, from its end date closed; a folder without availability dates is open.
+pub fn phase(folder: &DropboxFolder, now: i64) -> Phase {
+    let at = |t: &Option<String>| t.as_deref().and_then(clock::unix_from_utc);
+    let availability = folder.availability.as_ref();
+    if let Some(start) = availability.and_then(|a| at(&a.start_date))
+        && now < start
+    {
+        return Phase::Upcoming;
+    }
+    if let Some(end) = availability.and_then(|a| at(&a.end_date))
+        && now >= end
+    {
+        return Phase::Closed;
+    }
+    Phase::Open
+}
+
+pub fn rule(code: Option<u8>) -> Option<SubmissionRule> {
+    code.map(|c| match c {
+        2 => SubmissionRule::KeepAll,
+        3 => SubmissionRule::Overwrite,
+        4 => SubmissionRule::OnlyOne,
+        _ => SubmissionRule::Unknown,
+    })
+}
+
+pub fn submission_type(code: u8) -> String {
+    match code {
+        0 => "file",
+        1 => "text",
+        2 => "on_paper",
+        3 => "observed",
+        4 => "file_or_text",
+        _ => "unknown",
+    }
+    .to_owned()
+}
+
+/// A folder and the student's own entry in it (`mine`: the `mysubmissions` answer).
+pub fn assignment(
+    course_id: u64,
+    course: &str,
+    folder: DropboxFolder,
+    mine: Vec<EntityDropbox>,
+    now: i64,
+    origin: &Url,
+) -> Assignment {
+    let entry = mine.into_iter().next();
+    let state = match entry.as_ref().map(|e| e.status) {
+        None | Some(0) => SubmissionState::NotSubmitted,
+        Some(1) => SubmissionState::Submitted,
+        Some(2) => SubmissionState::Draft,
+        Some(3) => SubmissionState::Feedback,
+        Some(_) => SubmissionState::Unknown,
+    };
+    let out_of = folder.assessment.as_ref().and_then(|a| a.score_denominator);
+    let fid = folder.id;
+    let (submissions, feedback) = match entry {
+        None => (Vec::new(), None),
+        Some(e) => {
+            let submissions = e
+                .submissions
+                .iter()
+                .map(|s| SubmissionOut {
+                    id: s.id,
+                    submitted_at: local(s.submission_date.as_deref()),
+                    comment: text(s.comment.as_ref()),
+                    files: s
+                        .files
+                        .iter()
+                        .filter(|f| !f.is_deleted)
+                        .map(|f| FileRef {
+                            name: f.file_name.clone(),
+                            size_bytes: f.size,
+                            download: Item::SubmissionFile {
+                                course: course_id,
+                                folder: fid,
+                                submission: s.id,
+                                file: f.file_id,
+                            }
+                            .to_string(),
+                        })
+                        .collect(),
+                })
+                .collect();
+            let group = e.entity.entity_type.eq_ignore_ascii_case("group");
+            let entity = e.entity.entity_id;
+            let feedback = e.feedback.map(|f| FeedbackOut {
+                graded: f.is_graded,
+                score: f.score,
+                out_of,
+                symbol: f.graded_symbol.clone(),
+                text: text(f.feedback.as_ref()),
+                files: files(&f.files, |file| Item::FeedbackFile {
+                    course: course_id,
+                    folder: fid,
+                    group,
+                    entity,
+                    file,
+                }),
+                links: links(&f.links, origin),
+                rubrics: f.rubric_assessments.len(),
+            });
+            (submissions, feedback)
+        }
+    };
+    let due = folder.due_date.as_deref().and_then(clock::unix_from_utc);
+    Assignment {
+        id: fid,
+        course_id,
+        course: course.to_owned(),
+        phase: phase(&folder, now),
+        late: due.is_some_and(|d| now > d),
+        name: folder.name,
+        instructions: text(folder.custom_instructions.as_ref()),
+        due_at: local(folder.due_date.as_deref()),
+        available_from: local(
+            folder
+                .availability
+                .as_ref()
+                .and_then(|a| a.start_date.as_deref()),
+        ),
+        available_until: local(
+            folder
+                .availability
+                .as_ref()
+                .and_then(|a| a.end_date.as_deref()),
+        ),
+        submission_type: submission_type(folder.submission_type),
+        group: folder.dropbox_type == 1,
+        rule: rule(folder.submissions_rule),
+        out_of,
+        attachments: files(&folder.attachments, |file| Item::FolderFile {
+            course: course_id,
+            folder: fid,
+            file,
+        }),
+        links: links(&folder.link_attachments, origin),
+        state,
+        submissions,
+        feedback,
+    }
+}
+
+/// The student's grade values.
+pub fn grades(values: Vec<GradeValue>) -> Vec<Grade> {
+    values
+        .into_iter()
+        .map(|g| Grade {
+            kind: match g.grade_object_type {
+                1 => "numeric",
+                2 => "pass_fail",
+                3 => "select_box",
+                4 => "text",
+                5 => "calculated",
+                6 => "formula",
+                7 => "final_calculated",
+                8 => "final_adjusted",
+                9 => "category",
+                _ => "unknown",
+            }
+            .to_owned(),
+            id: g.grade_object_identifier,
+            name: g.grade_object_name,
+            displayed: g.displayed_grade.filter(|d| !d.trim().is_empty()),
+            points: g.points_numerator,
+            out_of: g.points_denominator,
+            comment: text(g.comments.as_ref()),
+            released_at: local(g.released_date.as_deref()),
+            modified_at: local(g.last_modified.as_deref()),
+        })
+        .collect()
+}
+
+/// An announcement of course `course_id`; hidden items are left out by the caller.
+pub fn announcement(course_id: u64, course: &str, n: NewsItem) -> Announcement {
+    let news = n.id;
+    Announcement {
+        id: n.id,
+        course_id,
+        course: course.to_owned(),
+        text: text(n.body.as_ref()),
+        published_at: local(n.start_date.as_deref().or(n.created_date.as_deref())),
+        pinned: n.is_pinned,
+        attachments: files(&n.attachments, |file| Item::NewsFile {
+            course: course_id,
+            news,
+            file,
+        }),
+        title: n.title,
+    }
+}
+
+pub fn event(e: CalendarEvent) -> Event {
+    Event {
+        id: e.calendar_event_id,
+        course_id: e.org_unit_id,
+        course: e.org_unit_name.filter(|n| !n.is_empty()),
+        title: e.title,
+        description: e.description.filter(|d| !d.trim().is_empty()),
+        starts_at: local(e.start_date_time.as_deref()),
+        ends_at: local(e.end_date_time.as_deref()),
+        all_day: e.is_all_day_event,
+        location: e.location_name.filter(|l| !l.trim().is_empty()),
+        url: e.calendar_event_view_url,
+        link: e.associated_entity.and_then(|a| a.link),
+    }
+}
+
+#[cfg(test)]
+mod tests {
+    use super::*;
+
+    #[test]
+    fn rich_text_prefers_plain_text_and_reads_html_otherwise() {
+        let r = |t: Option<&str>, h: Option<&str>| RichText {
+            text: t.map(Into::into),
+            html: h.map(Into::into),
+        };
+        assert_eq!(
+            text(Some(&r(Some(" a "), Some("<p>b</p>")))).as_deref(),
+            Some("a")
+        );
+        assert_eq!(
+            text(Some(&r(Some(""), Some("<p>b <b>c</b></p>\n<p>d</p>")))).as_deref(),
+            Some("b c d")
+        );
+        assert_eq!(text(Some(&r(Some(""), Some("")))), None);
+        assert_eq!(text(None), None);
+    }
+
+    #[test]
+    fn times_become_local_and_unknown_formats_stay() {
+        assert_eq!(
+            local(Some("2026-10-30T16:00:00.000Z")).as_deref(),
+            Some("2026-10-30T17:00")
+        );
+        assert_eq!(local(Some("morgen")).as_deref(), Some("morgen"));
+        assert_eq!(local(Some(" ")), None);
+    }
+}
diff --git a/crates/wh-brightspace/src/valence.rs b/crates/wh-brightspace/src/valence.rs
new file mode 100644
index 0000000..b8cd045
--- /dev/null
+++ b/crates/wh-brightspace/src/valence.rs
@@ -0,0 +1,307 @@
+//! Valence API answers as Brightspace sends them (PascalCase JSON). Fields this crate does not use
+//! are ignored; a field it relies on is required, so a changed answer is a parse error instead
+//! of an empty list. Shapes were checked against the live answers of 2026-12-02 (`lp` 1.57, `le`
+//! 1.98; `tests/fixtures/README.md`) and the Valence reference.
+
+use serde::Deserialize;
+
+/// One page of a `PagedResultSet` (enrollments): the next page is the same request with
+/// `bookmark=<Bookmark>` while `HasMoreItems` is true.
+#[derive(Debug, Clone, PartialEq, Deserialize)]
+#[serde(rename_all = "PascalCase")]
+pub struct PagedResultSet<T> {
+    pub paging_info: PagingInfo,
+    pub items: Vec<T>,
+}
+
+#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
+#[serde(rename_all = "PascalCase")]
+pub struct PagingInfo {
+    pub bookmark: Option<String>,
+    pub has_more_items: bool,
+}
+
+/// One page of an `ObjectListPage` (calendar): `Next` is the URL of the next page, or null.
+#[derive(Debug, Clone, PartialEq, Deserialize)]
+#[serde(rename_all = "PascalCase")]
+pub struct ObjectListPage<T> {
+    pub next: Option<String>,
+    pub objects: Vec<T>,
+}
+
+/// Valence `RichText`: both forms of a text.
+#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
+#[serde(rename_all = "PascalCase")]
+pub struct RichText {
+    #[serde(default)]
+    pub text: Option<String>,
+    #[serde(default)]
+    pub html: Option<String>,
+}
+
+/// `GET /d2l/api/lp/(v)/users/whoami`.
+#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
+#[serde(rename_all = "PascalCase")]
+pub struct WhoAmI {
+    pub identifier: String,
+    pub unique_name: Option<String>,
+}
+
+/// One enrollment (`MyOrgUnitInfo`).
+#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
+#[serde(rename_all = "PascalCase")]
+pub struct MyOrgUnitInfo {
+    pub org_unit: OrgUnitInfo,
+    pub access: AccessInfo,
+}
+
+#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
+#[serde(rename_all = "PascalCase")]
+pub struct OrgUnitInfo {
+    pub id: u64,
+    #[serde(rename = "Type")]
+    pub kind: OrgUnitType,
+    pub name: String,
+    pub code: Option<String>,
+    pub home_url: Option<String>,
+}
+
+#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
+#[serde(rename_all = "PascalCase")]
+pub struct OrgUnitType {
+    pub id: u64,
+    pub code: String,
+}
+
+#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
+#[serde(rename_all = "PascalCase")]
+pub struct AccessInfo {
+    pub is_active: bool,
+    pub start_date: Option<String>,
+    pub end_date: Option<String>,
+    pub can_access: bool,
+    pub last_accessed: Option<String>,
+}
+
+/// `GET /d2l/api/le/(v)/(orgUnitId)/content/toc`.
+#[derive(Debug, Clone, PartialEq, Deserialize)]
+#[serde(rename_all = "PascalCase")]
+pub struct Toc {
+    pub modules: Vec<TocModule>,
+}
+
+#[derive(Debug, Clone, PartialEq, Deserialize)]
+#[serde(rename_all = "PascalCase")]
+pub struct TocModule {
+    pub module_id: u64,
+    pub title: String,
+    pub description: Option<RichText>,
+    #[serde(default)]
+    pub is_hidden: bool,
+    #[serde(default)]
+    pub is_locked: bool,
+    pub start_date_time: Option<String>,
+    pub end_date_time: Option<String>,
+    #[serde(default)]
+    pub modules: Vec<TocModule>,
+    #[serde(default)]
+    pub topics: Vec<TocTopic>,
+}
+
+#[derive(Debug, Clone, PartialEq, Deserialize)]
+#[serde(rename_all = "PascalCase")]
+pub struct TocTopic {
+    pub topic_id: u64,
+    pub title: String,
+    /// `File`, `Link`, … (Brightspace's own names).
+    pub type_identifier: String,
+    pub url: Option<String>,
+    #[serde(default)]
+    pub is_hidden: bool,
+    #[serde(default)]
+    pub is_locked: bool,
+    #[serde(default)]
+    pub is_broken: bool,
+    #[serde(default)]
+    pub unread: bool,
+    pub start_date_time: Option<String>,
+    pub end_date_time: Option<String>,
+    pub last_modified_date: Option<String>,
+    pub description: Option<RichText>,
+}
+
+/// A file block (`FileId`, `FileName`, `Size`; news attachments call the size `FileSize`).
+#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
+#[serde(rename_all = "PascalCase")]
+pub struct FileBlock {
+    pub file_id: u64,
+    pub file_name: String,
+    #[serde(alias = "FileSize")]
+    pub size: Option<u64>,
+}
+
+#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
+#[serde(rename_all = "PascalCase")]
+pub struct LinkBlock {
+    pub link_name: Option<String>,
+    pub href: Option<String>,
+}
+
+/// `GET /d2l/api/le/(v)/(orgUnitId)/dropbox/folders/` (one folder).
+#[derive(Debug, Clone, PartialEq, Deserialize)]
+#[serde(rename_all = "PascalCase")]
+pub struct DropboxFolder {
+    pub id: u64,
+    pub name: String,
+    pub custom_instructions: Option<RichText>,
+    #[serde(default)]
+    pub attachments: Vec<FileBlock>,
+    #[serde(default)]
+    pub link_attachments: Vec<LinkBlock>,
+    /// Null: always available.
+    pub availability: Option<Availability>,
+    pub due_date: Option<String>,
+    pub assessment: Option<Assessment>,
+    #[serde(default)]
+    pub is_hidden: bool,
+    /// 1 group, 2 individual.
+    pub dropbox_type: u8,
+    /// 0 file, 1 text, 2 on paper, 3 observed, 4 file or text.
+    pub submission_type: u8,
+    /// `le` 1.98+: 2 keep all, 3 overwrite, 4 only one. Live answers spell it `SubmissionsRule`,
+    /// the reference `SubmissionRule`.
+    #[serde(alias = "SubmissionRule")]
+    pub submissions_rule: Option<u8>,
+    /// 0 = any file type (the only value seen live); other values are not documented.
+    pub allowable_file_type: Option<i64>,
+    pub custom_allowable_file_types: Option<serde_json::Value>,
+}
+
+#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
+#[serde(rename_all = "PascalCase")]
+pub struct Availability {
+    pub start_date: Option<String>,
+    pub end_date: Option<String>,
+}
+
+#[derive(Debug, Clone, PartialEq, Deserialize)]
+#[serde(rename_all = "PascalCase")]
+pub struct Assessment {
+    pub score_denominator: Option<f64>,
+}
+
+/// `GET …/dropbox/folders/(folderId)/submissions/mysubmissions/` (one entity: the student, or
+/// their group).
+#[derive(Debug, Clone, PartialEq, Deserialize)]
+#[serde(rename_all = "PascalCase")]
+pub struct EntityDropbox {
+    pub entity: Entity,
+    /// 0 unsubmitted, 1 submitted, 2 draft, 3 published (feedback).
+    pub status: u8,
+    pub feedback: Option<Feedback>,
+    #[serde(default)]
+    pub submissions: Vec<Submission>,
+    pub completion_date: Option<String>,
+}
+
+#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
+#[serde(rename_all = "PascalCase")]
+pub struct Entity {
+    pub entity_id: u64,
+    /// `User` or `Group`.
+    pub entity_type: String,
+}
+
+#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
+#[serde(rename_all = "PascalCase")]
+pub struct Submission {
+    pub id: u64,
+    pub submission_date: Option<String>,
+    pub comment: Option<RichText>,
+    #[serde(default)]
+    pub files: Vec<SubmissionFile>,
+}
+
+#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
+#[serde(rename_all = "PascalCase")]
+pub struct SubmissionFile {
+    pub file_id: u64,
+    pub file_name: String,
+    pub size: Option<u64>,
+    #[serde(default)]
+    pub is_deleted: bool,
+}
+
+#[derive(Debug, Clone, PartialEq, Deserialize)]
+#[serde(rename_all = "PascalCase")]
+pub struct Feedback {
+    pub score: Option<f64>,
+    pub feedback: Option<RichText>,
+    #[serde(default)]
+    pub rubric_assessments: Vec<serde_json::Value>,
+    #[serde(default)]
+    pub is_graded: bool,
+    #[serde(default)]
+    pub files: Vec<FileBlock>,
+    #[serde(default)]
+    pub links: Vec<LinkBlock>,
+    pub graded_symbol: Option<String>,
+}
+
+/// `GET /d2l/api/le/(v)/(orgUnitId)/grades/values/myGradeValues/` (one value).
+#[derive(Debug, Clone, PartialEq, Deserialize)]
+#[serde(rename_all = "PascalCase")]
+pub struct GradeValue {
+    pub grade_object_identifier: String,
+    pub grade_object_name: String,
+    pub grade_object_type: u8,
+    pub grade_object_type_name: Option<String>,
+    pub displayed_grade: Option<String>,
+    pub points_numerator: Option<f64>,
+    pub points_denominator: Option<f64>,
+    pub comments: Option<RichText>,
+    pub last_modified: Option<String>,
+    pub released_date: Option<String>,
+}
+
+/// `GET /d2l/api/le/(v)/(orgUnitId)/news/` (one item).
+#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
+#[serde(rename_all = "PascalCase")]
+pub struct NewsItem {
+    pub id: u64,
+    #[serde(default)]
+    pub is_hidden: bool,
+    #[serde(default)]
+    pub attachments: Vec<FileBlock>,
+    pub title: String,
+    pub body: Option<RichText>,
+    pub created_date: Option<String>,
+    pub start_date: Option<String>,
+    #[serde(default)]
+    pub is_pinned: bool,
+}
+
+/// `GET /d2l/api/le/(v)/calendar/events/myEvents/` (one event).
+#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
+#[serde(rename_all = "PascalCase")]
+pub struct CalendarEvent {
+    pub calendar_event_id: u64,
+    pub org_unit_id: Option<u64>,
+    pub org_unit_name: Option<String>,
+    pub title: String,
+    pub description: Option<String>,
+    pub start_date_time: Option<String>,
+    pub end_date_time: Option<String>,
+    #[serde(default)]
+    pub is_all_day_event: bool,
+    pub location_name: Option<String>,
+    pub calendar_event_view_url: Option<String>,
+    pub associated_entity: Option<AssociatedEntity>,
+}
+
+#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
+#[serde(rename_all = "PascalCase")]
+pub struct AssociatedEntity {
+    pub associated_entity_type: Option<String>,
+    pub link: Option<String>,
+}
PATCH
```

- [ ] **Step 4: Run the tests**

Run: `cargo test -p wh-brightspace`
Expected: unit 2 passed, `parse` 9 passed.

- [ ] **Step 5: Check the workspace**

Run: `cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`
Expected: no warnings; 357 tests pass.

- [ ] **Step 6: Commit**

```bash
git add Cargo.toml Cargo.lock crates/wh-brightspace
git commit -m "feat(wh-brightspace): Valence models and pure conversions on anonymised fixtures

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 3: `BsClient`: courses, content, assignments, grades, announcements, calendar

The client on the shared session. `get_page` checks every answer (`Site::checked`), except a 403 on Brightspace, which `forbidden` classifies with `whoami`. `paged` follows `PagedResultSet` bookmarks (a repeated or missing bookmark with `HasMoreItems` is a changed answer), `object_pages` follows `ObjectListPage.Next` only on Brightspace (`Site::url` refuses another origin). `pick` resolves a course argument (id, or part of name or code; `None`: every active, accessible course) and names the courses when nothing matches. Each public read runs in one `with_session` closure. `grades` turns a 403/404 into `available: false`. `announcements(since)` passes a local date as Valence UTC; `calendar(from, to)` defaults to today + 28 days, `to` inclusive, at most 366 days, courses in batches of 20 (`orgUnitIdsCSV`), sorted, de-duplicated. A bad argument is `BsError::Invalid` (nothing was asked).

**Files:**
- Create: `crates/wh-brightspace/src/client.rs`
- Modify: `crates/wh-brightspace/src/{lib.rs,error.rs,model.rs}`
- Test: `crates/wh-brightspace/tests/common/mod.rs`, `crates/wh-brightspace/tests/client.rs`

**Interfaces:**
- Consumes: `wh_session::{SessionManager::with_session, Site::{url, checked, signed_out, on_origin, origin}, step_try}`; Task 2.
- Produces:
  - `pub const LP: &str = "1.57"; pub const LE: &str = "1.98";`
  - `pub type Answer<T> = wh_session::Answer<T, BsError>; pub type Outcome<T> = wh_session::Outcome<T, BsError>;`
  - `BsClient<S: SecretStore + 'static>`: `new(Arc<SessionManager<S>>) -> Self`, `manager(&self) -> &SessionManager<S>`, `with_transfer_idle(self, Duration) -> Self`, `with_clock(self, fn() -> i64) -> Self`, `async courses(&self, all: bool) -> Outcome<Vec<Course>>`, `async content(&self, course: &str, path: Option<&str>) -> Outcome<CourseContent>`, `async assignments(&self, course: Option<&str>) -> Outcome<Vec<Assignment>>`, `async grades(&self, course: Option<&str>) -> Outcome<Vec<CourseGrades>>`, `async announcements(&self, course: Option<&str>, since: Option<&str>) -> Outcome<Vec<Announcement>>`, `async calendar(&self, from: Option<&str>, to: Option<&str>) -> Outcome<Vec<Event>>`
  - `client::pick(Vec<Course>, Option<&str>) -> Result<Vec<Course>, BsError>`; crate-internal `get_page`, `get_json`, `forbidden`, `enrolled`, `one`, `folders`, `mine`, `bs_url`, `changed`, `failed`, `bs_try!`
  - `BsError::Invalid(String)`; model `CourseContent { course_id, course, path, modules, topics }`

- [ ] **Step 1: Write the failing tests**

```bash
git apply --ignore-whitespace <<'PATCH'
diff --git a/crates/wh-brightspace/tests/client.rs b/crates/wh-brightspace/tests/client.rs
new file mode 100644
index 0000000..746c043
--- /dev/null
+++ b/crates/wh-brightspace/tests/client.rs
@@ -0,0 +1,374 @@
+//! The Brightspace client against wiremock: reads, paging, 403 answers and the session ladder.
+
+mod common;
+
+use common::{COURSE, LE, LP, answer, client, enrolled, fixture, forbidden_text, hits, json};
+use wh_brightspace::{BsError, Phase, SubmissionState};
+use wh_session::{Renewal, SessionError};
+use wiremock::matchers::{method, path, query_param};
+use wiremock::{Mock, MockServer, ResponseTemplate};
+
+#[tokio::test]
+async fn courses_are_the_course_offerings() {
+    let server = MockServer::start().await;
+    enrolled(&server).await;
+    let dir = tempfile::tempdir().unwrap();
+    let answer = client(&server, dir.path()).courses(false).await.unwrap();
+    assert_eq!(answer.renewal, Renewal::None);
+    let courses = answer.result.unwrap();
+    assert_eq!(courses.len(), 1);
+    assert_eq!(courses[0].id, COURSE);
+    let requests = server.received_requests().await.unwrap();
+    assert_eq!(requests[0].url.query(), Some("orgUnitTypeId=3"));
+}
+
+#[tokio::test]
+async fn every_page_of_the_enrollments_is_read() {
+    let server = MockServer::start().await;
+    let base = server.uri();
+    let first = fixture("myenrollments.json", &base)
+        .replace(r#""HasMoreItems": false"#, r#""HasMoreItems": true"#);
+    let second = r#"{"PagingInfo":{"Bookmark":"999","HasMoreItems":false},"Items":[{"OrgUnit":{"Id":300001,"Type":{"Id":3,"Code":"Course Offering","Name":"Course Offering"},"Name":"Aardrijkskunde","Code":null,"HomeUrl":null,"ImageUrl":null},"Access":{"IsActive":false,"StartDate":null,"EndDate":null,"CanAccess":true,"ClasslistRoleName":"Student","LISRoles":[],"LastAccessed":null},"PinDate":null}]}"#;
+    Mock::given(method("GET"))
+        .and(path(format!("{LP}/enrollments/myenrollments/")))
+        .and(query_param("bookmark", "232373"))
+        .respond_with(json(second.into()))
+        .with_priority(1)
+        .mount(&server)
+        .await;
+    Mock::given(method("GET"))
+        .and(path(format!("{LP}/enrollments/myenrollments/")))
+        .respond_with(json(first))
+        .mount(&server)
+        .await;
+    let dir = tempfile::tempdir().unwrap();
+    let c = client(&server, dir.path());
+    let all = c.courses(true).await.unwrap().result.unwrap();
+    let names: Vec<&str> = all.iter().map(|c| c.name.as_str()).collect();
+    assert_eq!(names, ["Aardrijkskunde", "Basisconcepten ICT 1 (26/27)"]);
+    // an inactive course only with `all`
+    assert_eq!(c.courses(false).await.unwrap().result.unwrap().len(), 1);
+}
+
+#[tokio::test]
+async fn more_items_without_a_bookmark_is_a_changed_answer() {
+    let server = MockServer::start().await;
+    let body = fixture("myenrollments.json", &server.uri())
+        .replace(r#""HasMoreItems": false"#, r#""HasMoreItems": true"#)
+        .replace(r#""Bookmark": "232373""#, r#""Bookmark": null"#);
+    Mock::given(method("GET"))
+        .and(path(format!("{LP}/enrollments/myenrollments/")))
+        .respond_with(json(body))
+        .mount(&server)
+        .await;
+    let dir = tempfile::tempdir().unwrap();
+    let e = client(&server, dir.path())
+        .courses(false)
+        .await
+        .unwrap()
+        .result
+        .unwrap_err();
+    assert!(
+        matches!(&e, BsError::SiteChanged { what: "enrollments", detail, .. } if detail.contains("bookmark")),
+        "{e}"
+    );
+}
+
+#[tokio::test]
+async fn content_of_a_course_and_of_one_module() {
+    let server = MockServer::start().await;
+    enrolled(&server).await;
+    answer(&server, &format!("{LE}/{COURSE}/content/toc"), "toc.json").await;
+    let dir = tempfile::tempdir().unwrap();
+    let c = client(&server, dir.path());
+    let all = c
+        .content("basisconcepten", None)
+        .await
+        .unwrap()
+        .result
+        .unwrap();
+    assert_eq!(all.course_id, COURSE);
+    assert!(all.path.is_empty());
+    assert_eq!(all.modules[0].title, "September 26/27");
+    let one = c
+        .content("202642", Some("Casusinformatie"))
+        .await
+        .unwrap()
+        .result
+        .unwrap();
+    assert_eq!(one.path.last().map(String::as_str), Some("Casusinformatie"));
+    assert_eq!(one.topics.len(), 2);
+    assert!(one.modules.is_empty());
+    let e = c
+        .content("wiskunde", None)
+        .await
+        .unwrap()
+        .result
+        .unwrap_err();
+    assert!(
+        matches!(&e, BsError::NotFound(m) if m.contains("Basisconcepten ICT 1 (26/27)")),
+        "{e}"
+    );
+}
+
+#[tokio::test]
+async fn assignments_with_submissions_and_feedback() {
+    let server = MockServer::start().await;
+    enrolled(&server).await;
+    let folders = format!("{LE}/{COURSE}/dropbox/folders");
+    answer(&server, &format!("{folders}/"), "dropbox_folders.json").await;
+    for (id, name) in [
+        (179670, "mysubmissions_submitted.json"),
+        (179672, "mysubmissions_feedback.json"),
+        (179673, "mysubmissions_empty.json"),
+        (179674, "mysubmissions_empty.json"),
+    ] {
+        answer(
+            &server,
+            &format!("{folders}/{id}/submissions/mysubmissions/"),
+            name,
+        )
+        .await;
+    }
+    let dir = tempfile::tempdir().unwrap();
+    let all = client(&server, dir.path())
+        .assignments(None)
+        .await
+        .unwrap()
+        .result
+        .unwrap();
+    assert_eq!(all.len(), 4);
+    let fb = all.iter().find(|a| a.id == 179672).unwrap();
+    assert_eq!(fb.course, "Basisconcepten ICT 1 (26/27)");
+    assert_eq!(fb.state, SubmissionState::Feedback);
+    assert_eq!(fb.phase, Phase::Open);
+    assert!(fb.late);
+    assert_eq!(
+        all.iter()
+            .filter(|a| a.state == SubmissionState::NotSubmitted)
+            .count(),
+        2
+    );
+}
+
+#[tokio::test]
+async fn a_course_without_grades_is_not_an_error() {
+    let server = MockServer::start().await;
+    enrolled(&server).await;
+    let grades = format!("{LE}/{COURSE}/grades/values/myGradeValues/");
+    Mock::given(method("GET"))
+        .and(path(&grades))
+        .respond_with(forbidden_text())
+        .mount(&server)
+        .await;
+    let dir = tempfile::tempdir().unwrap();
+    let answer = client(&server, dir.path()).grades(None).await.unwrap();
+    assert_eq!(answer.renewal, Renewal::None);
+    let out = answer.result.unwrap();
+    assert_eq!(out.len(), 1);
+    assert!(!out[0].available);
+    assert!(out[0].grades.is_empty());
+    // the 403 was checked against whoami, and no re-login happened
+    assert_eq!(hits(&server, &format!("{LP}/users/whoami")).await, 1);
+    assert_eq!(hits(&server, "/d2l/login").await, 0);
+}
+
+#[tokio::test]
+async fn grades_of_a_course_with_a_grades_tool() {
+    let server = MockServer::start().await;
+    enrolled(&server).await;
+    answer(
+        &server,
+        &format!("{LE}/{COURSE}/grades/values/myGradeValues/"),
+        "grades.json",
+    )
+    .await;
+    let dir = tempfile::tempdir().unwrap();
+    let out = client(&server, dir.path())
+        .grades(Some("ICTBC1"))
+        .await
+        .unwrap()
+        .result
+        .unwrap();
+    assert!(out[0].available);
+    assert_eq!(out[0].grades.len(), 2);
+}
+
+#[tokio::test]
+async fn a_403_without_a_working_whoami_is_a_lost_session() {
+    let server = MockServer::start().await;
+    // whoami fails once (session gone), then works after the silent re-login
+    Mock::given(method("GET"))
+        .and(path(format!("{LP}/users/whoami")))
+        .respond_with(forbidden_text())
+        .up_to_n_times(1)
+        .with_priority(1)
+        .mount(&server)
+        .await;
+    Mock::given(method("GET"))
+        .and(path(format!("{LP}/enrollments/myenrollments/")))
+        .respond_with(forbidden_text())
+        .up_to_n_times(1)
+        .with_priority(1)
+        .mount(&server)
+        .await;
+    enrolled(&server).await;
+    common::silent_relogin(&server).await;
+    let dir = tempfile::tempdir().unwrap();
+    let answer = client(&server, dir.path()).courses(false).await.unwrap();
+    assert_eq!(answer.renewal, Renewal::Silent);
+    assert_eq!(answer.result.unwrap().len(), 1);
+    assert_eq!(hits(&server, "/d2l/login").await, 1);
+}
+
+#[tokio::test]
+async fn a_lost_session_that_cannot_be_renewed_needs_a_login() {
+    let server = MockServer::start().await;
+    common::login_needed(&server).await;
+    // every API call answers 403, whoami too
+    Mock::given(method("GET"))
+        .respond_with(forbidden_text())
+        .with_priority(10)
+        .mount(&server)
+        .await;
+    let dir = tempfile::tempdir().unwrap();
+    let e = client(&server, dir.path())
+        .courses(false)
+        .await
+        .unwrap_err();
+    assert!(matches!(e.root(), SessionError::LoginRequired), "{e}");
+}
+
+#[tokio::test]
+async fn not_authorized_is_brightspaces_answer() {
+    let server = MockServer::start().await;
+    enrolled(&server).await;
+    Mock::given(method("GET"))
+        .and(path(format!("{LE}/{COURSE}/content/toc")))
+        .respond_with(
+            ResponseTemplate::new(403)
+                .insert_header("content-type", "application/json; charset=UTF-8")
+                .set_body_string(r#"{"Errors":[{"Message":"Not Authorized"}]}"#),
+        )
+        .mount(&server)
+        .await;
+    let dir = tempfile::tempdir().unwrap();
+    let e = client(&server, dir.path())
+        .content("202642", None)
+        .await
+        .unwrap()
+        .result
+        .unwrap_err();
+    assert!(
+        matches!(&e, BsError::Forbidden(m) if m.contains("content/toc")),
+        "{e}"
+    );
+    assert_eq!(hits(&server, &format!("{LP}/users/whoami")).await, 0);
+}
+
+#[tokio::test]
+async fn announcements_newest_first_since_a_date() {
+    let server = MockServer::start().await;
+    enrolled(&server).await;
+    Mock::given(method("GET"))
+        .and(path(format!("{LE}/{COURSE}/news/")))
+        .and(query_param("since", "2026-10-31T23:00:00.000Z"))
+        .respond_with(json(fixture("news.json", &server.uri())))
+        .mount(&server)
+        .await;
+    let dir = tempfile::tempdir().unwrap();
+    let c = client(&server, dir.path());
+    let out = c
+        .announcements(None, Some("2026-11-01"))
+        .await
+        .unwrap()
+        .result
+        .unwrap();
+    assert_eq!(out.len(), 2);
+    assert_eq!(out[0].id, 600001);
+    assert_eq!(out[1].id, 600002);
+    let e = c
+        .announcements(None, Some("gisteren"))
+        .await
+        .unwrap()
+        .result
+        .unwrap_err();
+    assert!(
+        matches!(&e, BsError::Invalid(m) if m.contains("since")),
+        "{e}"
+    );
+}
+
+#[tokio::test]
+async fn the_calendar_of_a_date_range() {
+    let server = MockServer::start().await;
+    enrolled(&server).await;
+    let at = format!("{LE}/calendar/events/myEvents/");
+    Mock::given(method("GET"))
+        .and(path(&at))
+        .and(query_param("startDateTime", "2026-10-31T23:00:00.000Z"))
+        .and(query_param("endDateTime", "2026-12-01T23:00:00.000Z"))
+        .and(query_param("orgUnitIdsCSV", "202642"))
+        .respond_with(json(fixture("calendar.json", &server.uri())))
+        .mount(&server)
+        .await;
+    let dir = tempfile::tempdir().unwrap();
+    let c = client(&server, dir.path());
+    let out = c
+        .calendar(Some("2026-11-01"), Some("2026-12-01"))
+        .await
+        .unwrap()
+        .result
+        .unwrap();
+    assert_eq!(out.len(), 2);
+    assert_eq!(out[0].title, "Inleverpunt DP0.3");
+    assert!(out[0].starts_at <= out[1].starts_at);
+    let e = c
+        .calendar(Some("2026-12-01"), Some("2026-11-01"))
+        .await
+        .unwrap()
+        .result
+        .unwrap_err();
+    assert!(
+        matches!(&e, BsError::Invalid(m) if m.contains("before")),
+        "{e}"
+    );
+}
+
+#[tokio::test]
+async fn the_calendar_follows_next_pages_on_brightspace_only() {
+    let server = MockServer::start().await;
+    enrolled(&server).await;
+    let at = format!("{LE}/calendar/events/myEvents/");
+    let base = server.uri();
+    let first = fixture("calendar.json", &base).replace(
+        r#""Next": null"#,
+        &format!(r#""Next": "{base}{at}?page=2""#),
+    );
+    Mock::given(method("GET"))
+        .and(path(&at))
+        .and(query_param("page", "2"))
+        .respond_with(json(
+            r#"{"Objects":[],"Next":"https://evil.example/x"}"#.into(),
+        ))
+        .with_priority(1)
+        .mount(&server)
+        .await;
+    Mock::given(method("GET"))
+        .and(path(&at))
+        .respond_with(json(first))
+        .mount(&server)
+        .await;
+    let dir = tempfile::tempdir().unwrap();
+    let e = client(&server, dir.path())
+        .calendar(None, None)
+        .await
+        .unwrap()
+        .result
+        .unwrap_err();
+    assert!(
+        matches!(&e, BsError::ForeignLink(l) if l.contains("evil.example")),
+        "{e}"
+    );
+    assert_eq!(hits(&server, &at).await, 2);
+}
diff --git a/crates/wh-brightspace/tests/common/mod.rs b/crates/wh-brightspace/tests/common/mod.rs
new file mode 100644
index 0000000..4c1b4ca
--- /dev/null
+++ b/crates/wh-brightspace/tests/common/mod.rs
@@ -0,0 +1,142 @@
+#![allow(dead_code)]
+
+use std::path::Path;
+use std::sync::Arc;
+
+use wh_auth::Endpoints;
+use wh_brightspace::BsClient;
+use wh_session::{MemoryStore, SecretStore, SessionManager};
+use wiremock::matchers::{method, path};
+use wiremock::{Mock, MockServer, ResponseTemplate};
+
+pub const ACCOUNT: &str = "s1234567@student.windesheim.nl";
+pub const LE: &str = "/d2l/api/le/1.98";
+pub const LP: &str = "/d2l/api/lp/1.57";
+pub const COURSE: u64 = 202642;
+const KEY: [u8; 32] = [7; 32];
+
+/// A Brightspace fixture with its Brightspace URLs pointing at the mock server.
+pub fn fixture(name: &str, base: &str) -> String {
+    let p = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
+    std::fs::read_to_string(&p)
+        .unwrap_or_else(|e| panic!("{p}: {e}"))
+        .replace("https://leren.windesheim.nl", base)
+}
+
+pub fn json(body: String) -> ResponseTemplate {
+    ResponseTemplate::new(200)
+        .insert_header("content-type", "application/json; charset=UTF-8")
+        .set_body_string(body)
+}
+
+pub fn redirect(to: &str) -> ResponseTemplate {
+    ResponseTemplate::new(302).insert_header("location", to)
+}
+
+/// What Brightspace answers a course without a grades tool (and a lost session).
+pub fn forbidden_text() -> ResponseTemplate {
+    ResponseTemplate::new(403)
+        .insert_header("content-type", "text/html; charset=utf-8")
+        .set_body_string("Forbidden")
+}
+
+/// 2 Dec 2026, 08:30 UTC (09:30 in the Netherlands).
+pub fn fixed_now() -> i64 {
+    1_796_200_200
+}
+
+/// A session manager whose stored session has a Brightspace cookie for the mock server.
+pub fn manager(server: &MockServer, dir: &Path) -> Arc<SessionManager<MemoryStore>> {
+    let ep = Endpoints::for_base(&server.uri().parse().unwrap());
+    let jar = wh_http::jar_from_json("").unwrap();
+    jar.lock()
+        .unwrap()
+        .parse("d2lSessionVal=old; Path=/", &ep.brightspace)
+        .unwrap();
+    let data = wh_session::SessionData {
+        cookies: wh_http::jar_to_json(&jar).unwrap(),
+        mijn_token: None,
+        logged_in_at: Some(1),
+    };
+    wh_session::SessionFile::new(dir).save(&KEY, &data).unwrap();
+    let secrets = MemoryStore::default();
+    secrets.set(wh_session::SESSION_KEY, &KEY).unwrap();
+    secrets
+        .set(&wh_session::password_key(ACCOUNT), b"pw")
+        .unwrap();
+    Arc::new(SessionManager::new(secrets, dir, ep, ACCOUNT.into()))
+}
+
+pub fn client(server: &MockServer, dir: &Path) -> BsClient<MemoryStore> {
+    BsClient::new(manager(server, dir)).with_clock(fixed_now)
+}
+
+/// `at` answers with the fixture `name`.
+pub async fn answer(server: &MockServer, at: &str, name: &str) {
+    Mock::given(method("GET"))
+        .and(path(at))
+        .respond_with(json(fixture(name, &server.uri())))
+        .mount(server)
+        .await;
+}
+
+/// The enrollments and `whoami` (every client call reads the courses first).
+pub async fn enrolled(server: &MockServer) {
+    answer(
+        server,
+        &format!("{LP}/enrollments/myenrollments/"),
+        "myenrollments.json",
+    )
+    .await;
+    answer(server, &format!("{LP}/users/whoami"), "whoami.json").await;
+}
+
+/// A silent Brightspace re-login over ADFS SSO (no 2FA): `/d2l/login` goes straight home.
+pub async fn silent_relogin(server: &MockServer) {
+    Mock::given(method("GET"))
+        .and(path("/d2l/login"))
+        .respond_with(redirect("/d2l/home"))
+        .mount(server)
+        .await;
+    Mock::given(method("GET"))
+        .and(path("/d2l/home"))
+        .respond_with(ResponseTemplate::new(200).set_body_string("home"))
+        .mount(server)
+        .await;
+}
+
+/// How many requests reached `at` (path only).
+pub async fn hits(server: &MockServer, at: &str) -> usize {
+    server
+        .received_requests()
+        .await
+        .unwrap_or_default()
+        .iter()
+        .filter(|r| r.url.path() == at)
+        .count()
+}
+
+/// No ADFS SSO session: `/d2l/login` ends on ADFS' login form (a 2FA login is needed).
+pub async fn login_needed(server: &MockServer) {
+    let base = server.uri();
+    Mock::given(method("GET"))
+        .and(path("/d2l/login"))
+        .respond_with(redirect("/adfs/ls/?SAMLRequest=REQ"))
+        .mount(server)
+        .await;
+    let form = std::fs::read_to_string(format!(
+        "{}/../wh-auth/tests/fixtures/adfs_login.html",
+        env!("CARGO_MANIFEST_DIR")
+    ))
+    .unwrap()
+    .replace("https://sts.windesheim.nl:443", &base);
+    Mock::given(method("GET"))
+        .and(path("/adfs/ls/"))
+        .respond_with(
+            ResponseTemplate::new(200)
+                .insert_header("content-type", "text/html; charset=utf-8")
+                .set_body_string(form),
+        )
+        .mount(server)
+        .await;
+}
PATCH
```

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p wh-brightspace --test client`
Expected: compile errors, first: unresolved import `wh_brightspace::BsClient` (no `BsClient` in the root); also no variant `Invalid` for `BsError`.

- [ ] **Step 3: Implement**

```bash
git apply --ignore-whitespace <<'PATCH'
diff --git a/crates/wh-brightspace/src/client.rs b/crates/wh-brightspace/src/client.rs
new file mode 100644
index 0000000..5178d3c
--- /dev/null
+++ b/crates/wh-brightspace/src/client.rs
@@ -0,0 +1,520 @@
+//! The Brightspace client. Every request runs under the session lock through
+//! [`SessionManager::with_session`] (reads: one silent re-login and retry when Brightspace ended
+//! the session) or [`SessionManager::with_session_once`] (writes: never repeated). A tool's reads
+//! run in one closure, so one tool call takes the lock once.
+//!
+//! Brightspace rarely answers a lost session with 401: an API call then answers 403 with a short
+//! text body, the same answer a course without a grades tool gives. A 403 is therefore checked
+//! against `whoami`: when that works, the 403 is Brightspace's answer ([`BsError::Forbidden`]),
+//! else the session is gone ([`SessionError::SignedOut`], so `with_session` re-logs in).
+
+use std::sync::Arc;
+use std::time::Duration;
+
+use url::Url;
+use wh_http::{Page, clock, safe_url};
+use wh_session::{SecretStore, SessionError, SessionManager, Site, Source};
+
+use crate::error::{BsError, ParseError};
+use crate::model::{Announcement, Assignment, Course, CourseContent, CourseGrades, Event};
+use crate::parse::{self, COURSE_OFFERING};
+use crate::valence::{
+    CalendarEvent, DropboxFolder, EntityDropbox, GradeValue, MyOrgUnitInfo, NewsItem,
+    ObjectListPage, PagedResultSet, Toc, WhoAmI,
+};
+
+/// Valence product versions this crate was checked against (2026-12-02: the server supports `lp`
+/// up to 1.64 and `le` up to 1.100; `le` 1.98 is the first with a folder's submission rule).
+pub const LP: &str = "1.57";
+pub const LE: &str = "1.98";
+/// At most this many pages of one list are read.
+const MAX_PAGES: usize = 50;
+/// `myEvents` gets the course ids in batches of this size.
+const CALENDAR_BATCH: usize = 20;
+/// The default calendar range: this many days from today.
+const CALENDAR_DAYS: i64 = 28;
+/// The longest calendar range one call reads.
+const CALENDAR_MAX_DAYS: i64 = 366;
+/// The longest wait for an answer or the next chunk of a transfer.
+pub(crate) const TRANSFER_IDLE: Duration = Duration::from_secs(60);
+
+/// Brightspace's answer once the session worked, and how the session was obtained.
+pub type Answer<T> = wh_session::Answer<T, BsError>;
+/// Session problems (outer) apart from Brightspace's own answer (inner).
+pub type Outcome<T> = wh_session::Outcome<T, BsError>;
+/// What a closure passed to `with_session` returns.
+pub(crate) type Step<T> = wh_session::Step<T, BsError>;
+/// `?` for the inner `Result` of a [`Step`].
+pub(crate) use wh_session::step_try as bs_try;
+
+pub struct BsClient<S: SecretStore + 'static> {
+    manager: Arc<SessionManager<S>>,
+    pub(crate) transfer_idle: Duration,
+    now: fn() -> i64,
+}
+
+impl<S: SecretStore + 'static> Clone for BsClient<S> {
+    fn clone(&self) -> Self {
+        Self {
+            manager: self.manager.clone(),
+            transfer_idle: self.transfer_idle,
+            now: self.now,
+        }
+    }
+}
+
+/// `path` on Brightspace (a link Brightspace gave may be absolute; another origin is refused).
+pub(crate) fn bs_url(site: &Site, path: &str) -> Result<Url, BsError> {
+    site.url(path).map_err(BsError::from)
+}
+
+/// A [`ParseError`] for the answer `page`.
+pub(crate) fn changed(page: &Page, e: ParseError) -> BsError {
+    BsError::SiteChanged {
+        what: e.what,
+        detail: e.detail,
+        url: safe_url(&page.url),
+    }
+}
+
+/// GET `path` on the session: signed out → `SignedOut`; 403 → [`forbidden`]; 2xx → the answer;
+/// 404 → `NotFound`; else `Upstream`.
+pub(crate) async fn get_page(site: &Site, path: &str) -> Step<Page> {
+    let url = bs_try!(bs_url(site, path));
+    let page = site.http.get(&url).await?;
+    if page.status == 403 && site.on_origin(&page.url) {
+        return forbidden(site, page).await;
+    }
+    Ok(site.checked(page)?.map_err(BsError::from))
+}
+
+/// A 403 is Brightspace's answer when it says "Not Authorized" or `whoami` still works; else
+/// the session is gone.
+pub(crate) async fn forbidden<T>(site: &Site, page: Page) -> Step<T> {
+    let what = || BsError::Forbidden(format!("{} (HTTP 403)", page.url.path()));
+    if page.body.to_lowercase().contains("not authorized") {
+        return Ok(Err(what()));
+    }
+    let url = bs_try!(bs_url(site, &format!("/d2l/api/lp/{LP}/users/whoami")));
+    let me = site.http.get(&url).await?;
+    let works = me.status == 200
+        && site.on_origin(&me.url)
+        && parse::json::<WhoAmI>("whoami", &me.body).is_ok();
+    if works {
+        Ok(Err(what()))
+    } else {
+        Err(SessionError::SignedOut)
+    }
+}
+
+/// GET `path` and read it as `T`.
+pub(crate) async fn get_json<T: serde::de::DeserializeOwned>(
+    site: &Site,
+    path: &str,
+    what: &'static str,
+) -> Step<T> {
+    let page = bs_try!(get_page(site, path).await?);
+    Ok(parse::json(what, &page.body).map_err(|e| changed(&page, e)))
+}
+
+/// Every page of a `PagedResultSet` (`bookmark=` from the previous page).
+async fn paged<T: serde::de::DeserializeOwned>(
+    site: &Site,
+    path: &str,
+    what: &'static str,
+) -> Step<Vec<T>> {
+    let base = bs_try!(bs_url(site, path));
+    let mut all = Vec::new();
+    let mut bookmark: Option<String> = None;
+    for _ in 0..MAX_PAGES {
+        let mut url = base.clone();
+        if let Some(b) = &bookmark {
+            url.query_pairs_mut().append_pair("bookmark", b);
+        }
+        let page: PagedResultSet<T> =
+            bs_try!(get_json(site, &url[url::Position::BeforePath..], what).await?);
+        all.extend(page.items);
+        if !page.paging_info.has_more_items {
+            return Ok(Ok(all));
+        }
+        match page.paging_info.bookmark.filter(|b| !b.is_empty()) {
+            Some(b) if Some(&b) != bookmark.as_ref() => bookmark = Some(b),
+            _ => {
+                return Ok(Err(BsError::SiteChanged {
+                    what,
+                    detail: "more items without a new bookmark".into(),
+                    url: safe_url(&base),
+                }));
+            }
+        }
+    }
+    Ok(Err(BsError::SiteChanged {
+        what,
+        detail: format!("more than {MAX_PAGES} pages"),
+        url: safe_url(&base),
+    }))
+}
+
+/// Every page of an `ObjectListPage` (`Next` must be on Brightspace).
+async fn object_pages<T: serde::de::DeserializeOwned>(
+    site: &Site,
+    path: &str,
+    what: &'static str,
+) -> Step<Vec<T>> {
+    let mut all = Vec::new();
+    let mut next = path.to_owned();
+    for _ in 0..MAX_PAGES {
+        let page: ObjectListPage<T> = bs_try!(get_json(site, &next, what).await?);
+        all.extend(page.objects);
+        match page.next.filter(|n| !n.is_empty()) {
+            None => return Ok(Ok(all)),
+            Some(n) => next = n,
+        }
+    }
+    Ok(Err(BsError::SiteChanged {
+        what,
+        detail: format!("more than {MAX_PAGES} pages"),
+        url: path.split('?').next().unwrap_or_default().to_owned(),
+    }))
+}
+
+/// The student's course offerings (all of them, active or not).
+pub(crate) async fn enrolled(site: &Site) -> Step<Vec<Course>> {
+    let path =
+        format!("/d2l/api/lp/{LP}/enrollments/myenrollments/?orgUnitTypeId={COURSE_OFFERING}");
+    let items: Vec<MyOrgUnitInfo> = bs_try!(paged(site, &path, "enrollments").await?);
+    Ok(Ok(parse::courses(items)))
+}
+
+/// The courses `course` names: its id, or the courses whose name or code contains it (ignoring
+/// case); `None`: every active course the student can open.
+pub fn pick(courses: Vec<Course>, course: Option<&str>) -> Result<Vec<Course>, BsError> {
+    let names = |cs: &[Course]| {
+        cs.iter()
+            .map(|c| format!("{:?} (id {})", c.name, c.id))
+            .collect::<Vec<_>>()
+            .join("; ")
+    };
+    let Some(wanted) = course.map(str::trim).filter(|c| !c.is_empty()) else {
+        return Ok(courses
+            .into_iter()
+            .filter(|c| c.active && c.can_access)
+            .collect());
+    };
+    let found: Vec<Course> = match wanted.parse::<u64>() {
+        Ok(id) => courses.iter().filter(|c| c.id == id).cloned().collect(),
+        Err(_) => {
+            let w = wanted.to_lowercase();
+            courses
+                .iter()
+                .filter(|c| {
+                    c.name.to_lowercase().contains(&w)
+                        || c.code
+                            .as_deref()
+                            .is_some_and(|k| k.to_lowercase().contains(&w))
+                })
+                .cloned()
+                .collect()
+        }
+    };
+    if found.is_empty() {
+        return Err(BsError::NotFound(format!(
+            "no Brightspace course matches {wanted:?}; the courses are: {}",
+            names(&courses)
+        )));
+    }
+    Ok(found)
+}
+
+/// Exactly one course.
+pub(crate) fn one(courses: Vec<Course>, course: &str) -> Result<Course, BsError> {
+    let mut found = pick(courses, Some(course))?;
+    if found.len() > 1 {
+        let names: Vec<String> = found
+            .iter()
+            .map(|c| format!("{:?} (id {})", c.name, c.id))
+            .collect();
+        return Err(BsError::NotFound(format!(
+            "{course:?} matches several Brightspace courses: {}; name one by its id",
+            names.join("; ")
+        )));
+    }
+    Ok(found.remove(0))
+}
+
+/// The folder list of a course; hidden folders are left out.
+pub(crate) async fn folders(site: &Site, course: u64) -> Step<Vec<DropboxFolder>> {
+    let path = format!("/d2l/api/le/{LE}/{course}/dropbox/folders/");
+    let all: Vec<DropboxFolder> = bs_try!(get_json(site, &path, "dropbox folders").await?);
+    Ok(Ok(all.into_iter().filter(|f| !f.is_hidden).collect()))
+}
+
+/// The student's own entry in a folder.
+pub(crate) async fn mine(site: &Site, course: u64, folder: u64) -> Step<Vec<EntityDropbox>> {
+    let path =
+        format!("/d2l/api/le/{LE}/{course}/dropbox/folders/{folder}/submissions/mysubmissions/");
+    get_json(site, &path, "submissions").await
+}
+
+impl<S: SecretStore + 'static> BsClient<S> {
+    pub fn new(manager: Arc<SessionManager<S>>) -> Self {
+        Self {
+            manager,
+            transfer_idle: TRANSFER_IDLE,
+            now: clock::unix_now,
+        }
+    }
+
+    pub fn manager(&self) -> &SessionManager<S> {
+        &self.manager
+    }
+
+    /// The longest wait for an answer or the next chunk of a download or submission (default
+    /// 60 s).
+    pub fn with_transfer_idle(mut self, idle: Duration) -> Self {
+        self.transfer_idle = idle;
+        self
+    }
+
+    /// The clock (Unix seconds) for phases, late flags and the default calendar range; tests
+    /// fix it.
+    pub fn with_clock(mut self, now: fn() -> i64) -> Self {
+        self.now = now;
+        self
+    }
+
+    pub(crate) fn now(&self) -> i64 {
+        (self.now)()
+    }
+
+    /// Run `f` with [`SessionManager::with_session`] (reads).
+    pub(crate) async fn read<T, F, Fut>(&self, f: F) -> Outcome<T>
+    where
+        F: FnMut(Site) -> Fut,
+        Fut: Future<Output = Step<T>>,
+    {
+        let (result, renewal) = self.manager.with_session(Source::Brightspace, f).await?;
+        Ok(wh_session::Answer { result, renewal })
+    }
+
+    /// The student's course offerings: the active ones they can open, or (`all`) every one.
+    pub async fn courses(&self, all: bool) -> Outcome<Vec<Course>> {
+        self.read(move |site| async move {
+            let courses = bs_try!(enrolled(&site).await?);
+            Ok(Ok(if all {
+                courses
+            } else {
+                courses
+                    .into_iter()
+                    .filter(|c| c.active && c.can_access)
+                    .collect()
+            }))
+        })
+        .await
+    }
+
+    /// The content tree of one course, or (`path`: a module id, a title, or titles separated by
+    /// ` > `) of one module in it.
+    pub async fn content(&self, course: &str, path: Option<&str>) -> Outcome<CourseContent> {
+        self.read(move |site| async move {
+            let c = bs_try!(one(bs_try!(enrolled(&site).await?), course));
+            let toc: Toc = bs_try!(
+                get_json(
+                    &site,
+                    &format!("/d2l/api/le/{LE}/{}/content/toc", c.id),
+                    "content"
+                )
+                .await?
+            );
+            let modules = parse::content(c.id, toc, &site.origin());
+            let out = match path.map(str::trim).filter(|p| !p.is_empty()) {
+                None => CourseContent {
+                    course_id: c.id,
+                    course: c.name,
+                    path: Vec::new(),
+                    modules,
+                    topics: Vec::new(),
+                },
+                Some(p) => {
+                    let (path, m) = bs_try!(parse::select(&modules, p).map_err(BsError::NotFound));
+                    CourseContent {
+                        course_id: c.id,
+                        course: c.name,
+                        path,
+                        modules: m.modules,
+                        topics: m.topics,
+                    }
+                }
+            };
+            Ok(Ok(out))
+        })
+        .await
+    }
+
+    /// The dropbox folders of one course (or of every active course), each with the student's
+    /// submissions and feedback.
+    pub async fn assignments(&self, course: Option<&str>) -> Outcome<Vec<Assignment>> {
+        let now = self.now();
+        self.read(move |site| async move {
+            let courses = bs_try!(pick(bs_try!(enrolled(&site).await?), course));
+            let mut out = Vec::new();
+            for c in courses {
+                for folder in bs_try!(folders(&site, c.id).await?) {
+                    let entry = bs_try!(mine(&site, c.id, folder.id).await?);
+                    out.push(parse::assignment(
+                        c.id,
+                        &c.name,
+                        folder,
+                        entry,
+                        now,
+                        &site.origin(),
+                    ));
+                }
+            }
+            Ok(Ok(out))
+        })
+        .await
+    }
+
+    /// The student's grades per course. A course that shows no grades (HTTP 403 or 404 while
+    /// the session works) is `available: false`, not an error.
+    pub async fn grades(&self, course: Option<&str>) -> Outcome<Vec<CourseGrades>> {
+        self.read(move |site| async move {
+            let courses = bs_try!(pick(bs_try!(enrolled(&site).await?), course));
+            let mut out = Vec::new();
+            for c in courses {
+                let path = format!("/d2l/api/le/{LE}/{}/grades/values/myGradeValues/", c.id);
+                let values: Result<Vec<GradeValue>, BsError> =
+                    get_json(&site, &path, "grades").await?;
+                let (available, grades) = match values {
+                    Ok(v) => (true, parse::grades(v)),
+                    Err(BsError::Forbidden(_) | BsError::NotFound(_)) => (false, Vec::new()),
+                    Err(e) => return Ok(Err(e)),
+                };
+                out.push(CourseGrades {
+                    course_id: c.id,
+                    course: c.name,
+                    available,
+                    grades,
+                });
+            }
+            Ok(Ok(out))
+        })
+        .await
+    }
+
+    /// Announcements of one course (or every active course), newest first; `since`: a local
+    /// date (`2026-11-01`) or time.
+    pub async fn announcements(
+        &self,
+        course: Option<&str>,
+        since: Option<&str>,
+    ) -> Outcome<Vec<Announcement>> {
+        let since = match since.map(str::trim).filter(|s| !s.is_empty()) {
+            None => None,
+            Some(s) => match clock::unix_from_local(s) {
+                Some(t) => Some(clock::utc_text(t)),
+                None => {
+                    return Ok(invalid(format!(
+                        "`since` {s:?} is not a date like 2026-11-01"
+                    )));
+                }
+            },
+        };
+        let since = &since;
+        self.read(move |site| async move {
+            let courses = bs_try!(pick(bs_try!(enrolled(&site).await?), course));
+            let mut out = Vec::new();
+            for c in courses {
+                let mut url = bs_try!(bs_url(&site, &format!("/d2l/api/le/{LE}/{}/news/", c.id)));
+                if let Some(s) = since {
+                    url.query_pairs_mut().append_pair("since", s);
+                }
+                let items: Vec<NewsItem> =
+                    bs_try!(get_json(&site, &url[url::Position::BeforePath..], "news").await?);
+                out.extend(
+                    items
+                        .into_iter()
+                        .filter(|n| !n.is_hidden)
+                        .map(|n| parse::announcement(c.id, &c.name, n)),
+                );
+            }
+            out.sort_by(|a, b| b.published_at.cmp(&a.published_at));
+            Ok(Ok(out))
+        })
+        .await
+    }
+
+    /// Calendar events of the student's active courses between two local dates (default: today
+    /// and the next 28 days; `to` is inclusive), sorted by start.
+    pub async fn calendar(&self, from: Option<&str>, to: Option<&str>) -> Outcome<Vec<Event>> {
+        let today = clock::amsterdam_local(self.now());
+        let day = |s: Option<&str>, name: &str| -> Result<Option<i64>, BsError> {
+            match s.map(str::trim).filter(|s| !s.is_empty()) {
+                None => Ok(None),
+                Some(s) if s.len() == 10 => clock::unix_from_local(s).map(Some).ok_or_else(|| {
+                    BsError::Invalid(format!("`{name}` {s:?} is not a date like 2026-12-02"))
+                }),
+                Some(s) => Err(BsError::Invalid(format!(
+                    "`{name}` {s:?} is not a date like 2026-12-02"
+                ))),
+            }
+        };
+        let start = match day(from, "from") {
+            Ok(Some(t)) => t,
+            Ok(None) => clock::unix_from_local(&today[..10]).unwrap_or_else(|| self.now()),
+            Err(e) => return Ok(failed(e)),
+        };
+        let end = match day(to, "to") {
+            Ok(Some(t)) => t + 86_400,
+            Ok(None) => start + CALENDAR_DAYS * 86_400,
+            Err(e) => return Ok(failed(e)),
+        };
+        if end <= start {
+            return Ok(invalid("`to` is before `from`".into()));
+        }
+        if end - start > CALENDAR_MAX_DAYS * 86_400 {
+            return Ok(invalid(format!(
+                "at most {CALENDAR_MAX_DAYS} days per call"
+            )));
+        }
+        let (start, end) = (clock::utc_text(start), clock::utc_text(end));
+        let (start, end) = (&start, &end);
+        self.read(move |site| async move {
+            let courses = bs_try!(pick(bs_try!(enrolled(&site).await?), None));
+            let mut out = Vec::new();
+            for batch in courses.chunks(CALENDAR_BATCH) {
+                let ids: Vec<String> = batch.iter().map(|c| c.id.to_string()).collect();
+                let mut url = bs_try!(bs_url(
+                    &site,
+                    &format!("/d2l/api/le/{LE}/calendar/events/myEvents/")
+                ));
+                url.query_pairs_mut()
+                    .append_pair("startDateTime", start)
+                    .append_pair("endDateTime", end)
+                    .append_pair("orgUnitIdsCSV", &ids.join(","));
+                let events: Vec<CalendarEvent> = bs_try!(
+                    object_pages(&site, &url[url::Position::BeforePath..], "calendar").await?
+                );
+                out.extend(events.into_iter().map(parse::event));
+            }
+            out.sort_by(|a, b| a.starts_at.cmp(&b.starts_at).then(a.id.cmp(&b.id)));
+            out.dedup_by_key(|e| e.id);
+            Ok(Ok(out))
+        })
+        .await
+    }
+}
+
+/// An answer that is an invalid argument (nothing was asked of Brightspace).
+fn invalid<T>(why: String) -> Answer<T> {
+    failed(BsError::Invalid(why))
+}
+
+/// Brightspace's answer `e` without a session step.
+pub(crate) fn failed<T>(e: BsError) -> Answer<T> {
+    wh_session::Answer {
+        result: Err(e),
+        renewal: wh_session::Renewal::None,
+    }
+}
diff --git a/crates/wh-brightspace/src/error.rs b/crates/wh-brightspace/src/error.rs
index 5e6f271..b59025f 100644
--- a/crates/wh-brightspace/src/error.rs
+++ b/crates/wh-brightspace/src/error.rs
@@ -52,6 +52,9 @@ pub enum BsError {
     ForeignLink(String),
     #[error("{0}")]
     Io(String),
+    /// An argument of the call is not valid; nothing was asked of Brightspace.
+    #[error("{0}")]
+    Invalid(String),
 }
 
 impl From<PageProblem> for BsError {
diff --git a/crates/wh-brightspace/src/lib.rs b/crates/wh-brightspace/src/lib.rs
index b703c97..f4b1bdf 100644
--- a/crates/wh-brightspace/src/lib.rs
+++ b/crates/wh-brightspace/src/lib.rs
@@ -3,10 +3,12 @@
 //! crate does not use and fail on a missing field it relies on (spec §7: never guess); they are
 //! turned into the tools' own shapes ([`model`]) by pure functions ([`parse`]).
 
+pub mod client;
 pub mod error;
 pub mod model;
 pub mod parse;
 pub mod valence;
 
+pub use client::{Answer, BsClient, LE, LP, Outcome};
 pub use error::{BsError, ParseError};
 pub use model::*;
diff --git a/crates/wh-brightspace/src/model.rs b/crates/wh-brightspace/src/model.rs
index be292e4..b03ceff 100644
--- a/crates/wh-brightspace/src/model.rs
+++ b/crates/wh-brightspace/src/model.rs
@@ -58,6 +58,18 @@ pub struct ContentTopic {
     pub description: Option<String>,
 }
 
+/// A course's content, or one module of it.
+#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
+pub struct CourseContent {
+    pub course_id: u64,
+    pub course: String,
+    /// The titles leading to the module shown (empty: the whole course).
+    pub path: Vec<String>,
+    pub modules: Vec<ContentModule>,
+    /// The module's own topics (empty for the whole course: its topics sit in modules).
+    pub topics: Vec<ContentTopic>,
+}
+
 /// A file on Brightspace and how to download it.
 #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
 pub struct FileRef {
PATCH
```

- [ ] **Step 4: Run the tests**

Run: `cargo test -p wh-brightspace`
Expected: unit 2, `client` 13, `parse` 9 passed.

- [ ] **Step 5: Check the workspace**

Run: `cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`
Expected: no warnings; 370 tests pass.

- [ ] **Step 6: Commit**

```bash
git add crates/wh-brightspace
git commit -m "feat(wh-brightspace): client on the shared session: courses, content, assignments, grades, announcements, calendar

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 4: Downloads: cookies under the lock, the body outside it

`BsClient::download(item, dir)`: under the lock, a redirect-free client with the session's cookies asks for the item's Valence route. 2xx with a file → the response leaves the closure and its body streams into `wh_http::files::save_body` after the lock is released (safe name from `Content-Disposition`, ` (1)` suffixes, no partial file on failure). A web page instead of a file (HTML without `Content-Disposition: attachment`) is `SiteChanged`. A redirect on Brightspace is followed with the cookies (at most 3 hops); a redirect with user info is refused; a redirect to another host must pass `TransferPolicy` and is fetched outside the lock by `transfer_client` (no cookies). 403 goes through the `whoami` check, 404 is `NotFound(item)`. Test helpers switch to `set_body_raw` so content types are real.

**Files:**
- Create: `crates/wh-brightspace/src/download.rs`
- Modify: `crates/wh-brightspace/src/lib.rs`
- Test: `crates/wh-brightspace/tests/download.rs`; `crates/wh-brightspace/tests/common/mod.rs` (content types)

**Interfaces:**
- Consumes: `wh_http::files::{save_body, response_name, safe_file_name, TransferPolicy, transfer_client}`, `Http::without_redirects`; Task 3.
- Produces: `wh_brightspace::download::default_dir(&Path) -> PathBuf` (`<state_dir>/downloads`), `BsClient::download(&self, item: Item, dir: &Path) -> Outcome<Downloaded>`.

- [ ] **Step 1: Write the failing tests**

```bash
git apply --ignore-whitespace <<'PATCH'
diff --git a/crates/wh-brightspace/tests/common/mod.rs b/crates/wh-brightspace/tests/common/mod.rs
index 4c1b4ca..1b1357c 100644
--- a/crates/wh-brightspace/tests/common/mod.rs
+++ b/crates/wh-brightspace/tests/common/mod.rs
@@ -24,9 +24,7 @@ pub fn fixture(name: &str, base: &str) -> String {
 }
 
 pub fn json(body: String) -> ResponseTemplate {
-    ResponseTemplate::new(200)
-        .insert_header("content-type", "application/json; charset=UTF-8")
-        .set_body_string(body)
+    ResponseTemplate::new(200).set_body_raw(body.into_bytes(), "application/json; charset=UTF-8")
 }
 
 pub fn redirect(to: &str) -> ResponseTemplate {
@@ -35,9 +33,7 @@ pub fn redirect(to: &str) -> ResponseTemplate {
 
 /// What Brightspace answers a course without a grades tool (and a lost session).
 pub fn forbidden_text() -> ResponseTemplate {
-    ResponseTemplate::new(403)
-        .insert_header("content-type", "text/html; charset=utf-8")
-        .set_body_string("Forbidden")
+    ResponseTemplate::new(403).set_body_raw(b"Forbidden".to_vec(), "text/html; charset=utf-8")
 }
 
 /// 2 Dec 2026, 08:30 UTC (09:30 in the Netherlands).
diff --git a/crates/wh-brightspace/tests/download.rs b/crates/wh-brightspace/tests/download.rs
new file mode 100644
index 0000000..4a582a9
--- /dev/null
+++ b/crates/wh-brightspace/tests/download.rs
@@ -0,0 +1,191 @@
+//! Downloads against wiremock: the file from Brightspace itself, a redirect to another host
+//! (fetched without cookies), and every refusal.
+
+mod common;
+
+use common::{COURSE, LE, client, enrolled, forbidden_text, redirect};
+use wh_brightspace::{BsError, Item};
+use wiremock::matchers::{method, path};
+use wiremock::{Mock, MockServer, ResponseTemplate};
+
+fn topic() -> Item {
+    "topic/202642/1698579".parse().unwrap()
+}
+
+fn topic_path() -> String {
+    format!("{LE}/{COURSE}/content/topics/1698579/file")
+}
+
+/// Like Brightspace's answer for an HTML file topic (live headers of 2026-12-02).
+fn html_file(body: &str) -> ResponseTemplate {
+    ResponseTemplate::new(200)
+        .set_body_raw(body.as_bytes().to_vec(), "text/html")
+        .insert_header(
+            "content-disposition",
+            r#"attachment; filename*=UTF-8''Untitled.html; filename="Untitled.html""#,
+        )
+}
+
+fn files_in(dir: &std::path::Path) -> Vec<String> {
+    let mut names: Vec<String> = std::fs::read_dir(dir)
+        .map(|d| {
+            d.filter_map(Result::ok)
+                .map(|e| e.file_name().to_string_lossy().into_owned())
+                .collect()
+        })
+        .unwrap_or_default();
+    names.sort();
+    names
+}
+
+#[tokio::test]
+async fn a_file_topic_is_saved_under_its_own_name_and_never_overwritten() {
+    let server = MockServer::start().await;
+    Mock::given(method("GET"))
+        .and(path(topic_path()))
+        .respond_with(html_file("<p>casus</p>"))
+        .mount(&server)
+        .await;
+    let dir = tempfile::tempdir().unwrap();
+    let out = dir.path().join("downloads");
+    let c = client(&server, dir.path());
+    let first = c.download(topic(), &out).await.unwrap().result.unwrap();
+    assert_eq!(first.item, "topic/202642/1698579");
+    assert_eq!(first.file_name, "Untitled.html");
+    assert_eq!(first.size_bytes, 12);
+    assert_eq!(first.content_type.as_deref(), Some("text/html"));
+    assert_eq!(
+        std::fs::read_to_string(&first.path).unwrap(),
+        "<p>casus</p>"
+    );
+    let second = c.download(topic(), &out).await.unwrap().result.unwrap();
+    assert_eq!(second.file_name, "Untitled (1).html");
+    assert_eq!(files_in(&out), ["Untitled (1).html", "Untitled.html"]);
+    let requests = server.received_requests().await.unwrap();
+    assert_eq!(requests[0].url.query(), Some("stream=false"));
+    assert!(requests[0].headers.get("cookie").is_some());
+}
+
+#[tokio::test]
+async fn a_file_on_another_host_is_fetched_without_brightspaces_cookies() {
+    let server = MockServer::start().await;
+    let host = MockServer::start().await;
+    Mock::given(method("GET"))
+        .and(path(topic_path()))
+        .respond_with(redirect(&format!("{}/blob/verslag.pdf", host.uri())))
+        .mount(&server)
+        .await;
+    Mock::given(method("GET"))
+        .and(path("/blob/verslag.pdf"))
+        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"%PDF".to_vec()))
+        .mount(&host)
+        .await;
+    let dir = tempfile::tempdir().unwrap();
+    let d = client(&server, dir.path())
+        .download(topic(), dir.path())
+        .await
+        .unwrap()
+        .result
+        .unwrap();
+    assert_eq!(d.file_name, "verslag.pdf");
+    let requests = host.received_requests().await.unwrap();
+    assert_eq!(requests.len(), 1);
+    assert!(requests[0].headers.get("cookie").is_none());
+}
+
+#[tokio::test]
+async fn a_redirect_with_user_info_is_refused() {
+    let server = MockServer::start().await;
+    let target = server.uri().replace("http://", "http://user:pw@");
+    Mock::given(method("GET"))
+        .and(path(format!(
+            "{LE}/{COURSE}/news/600001/attachments/3800001"
+        )))
+        .respond_with(redirect(&format!("{target}/x.pdf")))
+        .mount(&server)
+        .await;
+    let dir = tempfile::tempdir().unwrap();
+    let item: Item = "news/202642/600001/3800001".parse().unwrap();
+    let e = client(&server, dir.path())
+        .download(item, &dir.path().join("out"))
+        .await
+        .unwrap()
+        .result
+        .unwrap_err();
+    assert!(
+        matches!(&e, BsError::Refused(m) if m.contains("user info") && m.contains("nothing was downloaded")),
+        "{e}"
+    );
+    assert!(files_in(&dir.path().join("out")).is_empty());
+}
+
+#[tokio::test]
+async fn a_web_page_instead_of_a_file_is_a_changed_site_and_leaves_no_file() {
+    let server = MockServer::start().await;
+    Mock::given(method("GET"))
+        .and(path(topic_path()))
+        .respond_with(ResponseTemplate::new(200).set_body_raw(
+            b"<html>Brightspace</html>".to_vec(),
+            "text/html; charset=utf-8",
+        ))
+        .mount(&server)
+        .await;
+    let dir = tempfile::tempdir().unwrap();
+    let out = dir.path().join("out");
+    let e = client(&server, dir.path())
+        .download(topic(), &out)
+        .await
+        .unwrap()
+        .result
+        .unwrap_err();
+    assert!(
+        matches!(
+            &e,
+            BsError::SiteChanged {
+                what: "download",
+                ..
+            }
+        ),
+        "{e}"
+    );
+    assert!(files_in(&out).is_empty());
+}
+
+#[tokio::test]
+async fn missing_and_forbidden_files() {
+    let server = MockServer::start().await;
+    enrolled(&server).await;
+    Mock::given(method("GET"))
+        .and(path(format!(
+            "{LE}/{COURSE}/dropbox/folders/179674/attachments/1"
+        )))
+        .respond_with(ResponseTemplate::new(404))
+        .mount(&server)
+        .await;
+    Mock::given(method("GET"))
+        .and(path(format!(
+            "{LE}/{COURSE}/dropbox/folders/179674/attachments/2"
+        )))
+        .respond_with(forbidden_text())
+        .mount(&server)
+        .await;
+    let dir = tempfile::tempdir().unwrap();
+    let c = client(&server, dir.path());
+    let e = c
+        .download("folder/202642/179674/1".parse().unwrap(), dir.path())
+        .await
+        .unwrap()
+        .result
+        .unwrap_err();
+    assert!(
+        matches!(&e, BsError::NotFound(m) if m == "folder/202642/179674/1"),
+        "{e}"
+    );
+    let e = c
+        .download("folder/202642/179674/2".parse().unwrap(), dir.path())
+        .await
+        .unwrap()
+        .result
+        .unwrap_err();
+    assert!(matches!(&e, BsError::Forbidden(_)), "{e}");
+}
PATCH
```

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p wh-brightspace --test download`
Expected: compile errors, first: no method named `download` found for struct `BsClient<S>`.

- [ ] **Step 3: Implement**

```bash
git apply --ignore-whitespace <<'PATCH'
diff --git a/crates/wh-brightspace/src/download.rs b/crates/wh-brightspace/src/download.rs
new file mode 100644
index 0000000..6c1d923
--- /dev/null
+++ b/crates/wh-brightspace/src/download.rs
@@ -0,0 +1,222 @@
+//! Downloading a file ([`Item`]) to a directory the caller chooses. Brightspace serves its files
+//! itself and only with the session's cookies (live, 2026-12-02: a file topic answers 200 with
+//! `Content-Disposition`, no redirect). So the request is sent under the session lock without
+//! following redirects; as soon as its headers are in, the lock is released and the body is
+//! streamed outside it, so other tool calls go on meanwhile. A redirect on Brightspace itself is
+//! followed (with the cookies, under the lock, at most [`MAX_HOPS`] times); a redirect to another
+//! host is checked ([`TransferPolicy`]: https, no user info, no internal address) and fetched
+//! outside the lock by a client without cookies, so that host never gets Brightspace's session.
+//! The body goes to a temporary file that gets its (safe) name only when complete, so a failed
+//! or cancelled download leaves nothing behind and nothing is ever overwritten.
+
+use std::path::{Path, PathBuf};
+use std::time::Duration;
+
+use url::Url;
+use wh_http::files::{
+    SaveError, TransferPolicy, response_name, safe_file_name, save_body, transfer_client,
+};
+use wh_http::{HttpError, Page, safe_url};
+use wh_session::{SecretStore, SessionError, Site};
+
+use crate::client::{BsClient, LE, Outcome, Step, bs_try, bs_url, forbidden};
+use crate::error::BsError;
+use crate::model::{Downloaded, Item};
+
+/// A large file over a slow connection: the client's 30 s default is far too short.
+const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(3600);
+/// Redirects on Brightspace itself that are followed.
+const MAX_HOPS: usize = 3;
+
+/// `<state_dir>/downloads`, used when the caller names no directory.
+pub fn default_dir(state_dir: &Path) -> PathBuf {
+    state_dir.join("downloads")
+}
+
+/// Where the file is.
+enum Source {
+    /// Brightspace answered with the file (its headers are read; the body is streamed later).
+    Here(reqwest::Response),
+    /// Brightspace redirected to this (checked) address on another host.
+    Elsewhere(Url),
+}
+
+fn header(resp: &reqwest::Response, name: &str) -> Option<String> {
+    resp.headers()
+        .get(name)
+        .and_then(|v| v.to_str().ok())
+        .map(str::to_owned)
+}
+
+/// A web page, not a file: HTML without `Content-Disposition: attachment` (an HTML file topic
+/// comes with one).
+fn is_page(resp: &reqwest::Response) -> bool {
+    let html =
+        header(resp, "content-type").is_some_and(|t| t.trim_start().starts_with("text/html"));
+    let attachment = header(resp, "content-disposition")
+        .is_some_and(|d| d.trim_start().to_lowercase().starts_with("attachment"));
+    html && !attachment
+}
+
+/// `fut`, or [`BsError::Io`] after `idle` without an answer.
+async fn answered_within(
+    idle: Duration,
+    what: &str,
+    fut: impl Future<Output = Result<reqwest::Response, reqwest::Error>>,
+) -> Result<Result<reqwest::Response, BsError>, HttpError> {
+    match tokio::time::timeout(idle, fut).await {
+        Ok(resp) => Ok(Ok(resp?)),
+        Err(_) => Ok(Err(BsError::Io(format!(
+            "{what}: no answer for {idle:?}; the download was stopped"
+        )))),
+    }
+}
+
+impl<S: SecretStore + 'static> BsClient<S> {
+    /// Download `item` into `dir` (created when missing; the returned path is absolute). The file
+    /// gets Brightspace's own name, made safe, with ` (1)`… when it exists.
+    pub async fn download(&self, item: Item, dir: &Path) -> Outcome<Downloaded> {
+        let idle = self.transfer_idle;
+        // 1. under the session lock: the answer's headers, or where the file is
+        let located = self
+            .read(move |site| async move { locate(&site, item, idle).await })
+            .await?;
+        let renewal = located.renewal;
+        let answer = |result| Ok(wh_session::Answer { result, renewal });
+        let source = match located.result {
+            Ok(source) => source,
+            Err(e) => return answer(Err(e)),
+        };
+        // 2. outside the lock: the body (or, without cookies, the file on another host)
+        let brightspace = self.manager().endpoints().brightspace.clone();
+        let resp = match source {
+            Source::Here(resp) => resp,
+            Source::Elsewhere(url) => {
+                let client = transfer_client(TransferPolicy::for_origin(&brightspace))
+                    .map_err(SessionError::Http)?;
+                let request = client.get(url).timeout(DOWNLOAD_TIMEOUT).send();
+                match answered_within(idle, &item.to_string(), request).await {
+                    Ok(Ok(resp)) => resp,
+                    Ok(Err(e)) => return answer(Err(e)),
+                    Err(e) => {
+                        return answer(Err(BsError::Io(format!(
+                            "{item}: the file host failed: {e}"
+                        ))));
+                    }
+                }
+            }
+        };
+        let status = resp.status().as_u16();
+        if !(200..=299).contains(&status) {
+            return answer(Err(BsError::Upstream {
+                status,
+                url: safe_url(resp.url()),
+            }));
+        }
+        let content_type = header(&resp, "content-type");
+        let name = response_name(&resp)
+            .filter(|n| n != "file")
+            .unwrap_or_else(|| item.to_string().replace('/', "-"));
+        let saved = match save_body(resp, dir, &safe_file_name(&name), idle).await {
+            Ok(saved) => saved,
+            Err(SaveError::Http(e)) => {
+                return answer(Err(BsError::Io(format!(
+                    "{item}: the download broke off: {e}"
+                ))));
+            }
+            Err(e) => return answer(Err(BsError::Io(e.to_string()))),
+        };
+        answer(Ok(Downloaded {
+            item: item.to_string(),
+            path: saved.path.to_string_lossy().into_owned(),
+            file_name: saved.file_name,
+            size_bytes: saved.size,
+            content_type,
+        }))
+    }
+}
+
+/// Ask Brightspace for `item` with the session's cookies, without following redirects to other
+/// hosts.
+async fn locate(site: &Site, item: Item, idle: Duration) -> Step<Source> {
+    let mut url = bs_try!(bs_url(site, &item.path(LE)));
+    let client = site.http.without_redirects()?;
+    for _ in 0..=MAX_HOPS {
+        let request = client.get(url.clone()).timeout(DOWNLOAD_TIMEOUT).send();
+        let resp = bs_try!(answered_within(idle, &item.to_string(), request).await?);
+        let status = resp.status().as_u16();
+        let here = Page {
+            url: url.clone(),
+            status,
+            body: String::new(),
+        };
+        if site.signed_out(&here) {
+            return Err(SessionError::SignedOut);
+        }
+        match status {
+            300..=399 => {
+                let Some(target) = header(&resp, "location").and_then(|l| url.join(&l).ok()) else {
+                    return Ok(Err(BsError::SiteChanged {
+                        what: "download",
+                        detail: format!("HTTP {status} without a usable Location"),
+                        url: safe_url(&url),
+                    }));
+                };
+                let landing = Page {
+                    url: target.clone(),
+                    status: 200,
+                    body: String::new(),
+                };
+                if site.signed_out(&landing) {
+                    return Err(SessionError::SignedOut);
+                }
+                if !target.username().is_empty() || target.password().is_some() {
+                    return Ok(Err(BsError::Refused(format!(
+                        "Brightspace sent {item} to an address with user info; nothing was \
+                         downloaded"
+                    ))));
+                }
+                if site.on_origin(&target) {
+                    url = target;
+                    continue;
+                }
+                let policy = TransferPolicy::for_origin(&site.origin());
+                return Ok(match policy.check(&target) {
+                    Ok(()) => Ok(Source::Elsewhere(target)),
+                    Err(why) => Err(BsError::Refused(format!(
+                        "Brightspace sent {item} to {why}; nothing was downloaded"
+                    ))),
+                });
+            }
+            200..=299 if is_page(&resp) => {
+                return Ok(Err(BsError::SiteChanged {
+                    what: "download",
+                    detail: "Brightspace answered with a web page instead of the file".into(),
+                    url: safe_url(&url),
+                }));
+            }
+            200..=299 => return Ok(Ok(Source::Here(resp))),
+            403 => {
+                let body = tokio::time::timeout(idle, resp.text())
+                    .await
+                    .ok()
+                    .and_then(Result::ok)
+                    .unwrap_or_default();
+                let page = Page { url, status, body };
+                return forbidden(site, page).await;
+            }
+            404 => return Ok(Err(BsError::NotFound(item.to_string()))),
+            status => {
+                return Ok(Err(BsError::Upstream {
+                    status,
+                    url: safe_url(&url),
+                }));
+            }
+        }
+    }
+    Ok(Err(BsError::SiteChanged {
+        what: "download",
+        detail: format!("more than {MAX_HOPS} redirects on Brightspace"),
+        url: safe_url(&url),
+    }))
+}
diff --git a/crates/wh-brightspace/src/lib.rs b/crates/wh-brightspace/src/lib.rs
index f4b1bdf..0d8be2c 100644
--- a/crates/wh-brightspace/src/lib.rs
+++ b/crates/wh-brightspace/src/lib.rs
@@ -4,6 +4,7 @@
 //! turned into the tools' own shapes ([`model`]) by pure functions ([`parse`]).
 
 pub mod client;
+pub mod download;
 pub mod error;
 pub mod model;
 pub mod parse;
PATCH
```

- [ ] **Step 4: Run the tests**

Run: `cargo test -p wh-brightspace --test download`
Expected: 5 passed.

- [ ] **Step 5: Check the workspace**

Run: `cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`
Expected: no warnings; 375 tests pass.

- [ ] **Step 6: Commit**

```bash
git add crates/wh-brightspace
git commit -m "feat(wh-brightspace): downloads with the cookies under the lock, the body outside it

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 5: Submission to a dropbox folder (wiremock only)

`plan_submit(course, folder, path)` reads the folder and the student's submissions and refuses, before anything is sent, when the folder takes no files (`SubmissionType` not 0/4), is not open (availability dates), allows one submission and has one, does not take the file's extension (readable `CustomAllowableFileTypes`), or the file name has a quote, backslash or line break; an unreadable file-type limit becomes a `note`. `submit(plan)` opens the file only when it is exactly the previewed one (`open_unchanged`), then in one `with_session_once` closure: re-reads folder and submissions (refused when anything changed), gets the XSRF token, and POSTs the `multipart/mixed` body (JSON `RichText` part, then the file part with `name=""`), `X-Csrf-Token`, explicit `Content-Length`, idle watchdog. 400/403/404/405/413 → `Refused` (Valence: nothing created); any other failure from the POST on → `Unconfirmed` naming `bs_assignments`; success only when a new submission with the file is listed. `SubmitPlan::fingerprint` binds the confirmation to course, folder, file (path, size, mtime, dev:ino) and the earlier submissions the summary named. The whole submission holds the session lock (the POST needs the cookies; unlike Ans there is no separate object store).

**Files:**
- Create: `crates/wh-brightspace/src/submit.rs`
- Modify: `crates/wh-brightspace/src/{lib.rs,client.rs,model.rs,valence.rs}`
- Test: `crates/wh-brightspace/tests/submit.rs`; unit tests in `submit.rs`

**Interfaces:**
- Consumes: `wh_http::files::{local_file, open_unchanged, progress_reader, send_idle, LocalFile, FileProblem}` (Task 1); `SessionManager::with_session_once`; Tasks 2–3.
- Produces:
  - `SubmitPlan { course_id, course, folder_id, folder, path, file_name, size_bytes, modified, file_id, due_at, late, group, rule, earlier: Vec<SubmissionOut>, note }` with `fingerprint(&self) -> String`; `SubmitDone { submission: SubmissionOut, submissions: Vec<SubmissionOut> }`; `valence::XsrfTokens { referrer_token }`
  - `BsClient::{async plan_submit(&self, course: &str, folder_id: u64, path: &Path) -> Outcome<SubmitPlan>, async submit(&self, plan: &SubmitPlan) -> Outcome<SubmitDone>}` (and crate-internal `write`)
  - `submit::submittable(&DropboxFolder, &[EntityDropbox], name: &str, now: i64) -> Result<Option<String>, BsError>`

- [ ] **Step 1: Write the failing tests**

```bash
git apply --ignore-whitespace <<'PATCH'
diff --git a/crates/wh-brightspace/tests/submit.rs b/crates/wh-brightspace/tests/submit.rs
new file mode 100644
index 0000000..d882490
--- /dev/null
+++ b/crates/wh-brightspace/tests/submit.rs
@@ -0,0 +1,345 @@
+//! Submitting to a dropbox folder, against wiremock only (no request ever reaches the real
+//! Brightspace in a test).
+
+mod common;
+
+use common::{COURSE, LE, answer, client, enrolled, fixture, json};
+use serde_json::Value;
+use wh_brightspace::{BsError, SubmissionRule};
+use wiremock::matchers::{header, method, path};
+use wiremock::{Mock, MockServer, Request, ResponseTemplate};
+
+const FOLDER: u64 = 179673;
+
+fn folders_at() -> String {
+    format!("{LE}/{COURSE}/dropbox/folders/")
+}
+
+fn mine_at() -> String {
+    format!("{LE}/{COURSE}/dropbox/folders/{FOLDER}/submissions/mysubmissions/")
+}
+
+/// The folder list with `edit` applied to folder 179673.
+async fn folders_with(server: &MockServer, edit: impl Fn(&mut Value)) {
+    let mut all: Value =
+        serde_json::from_str(&fixture("dropbox_folders.json", &server.uri())).unwrap();
+    for f in all.as_array_mut().unwrap() {
+        if f["Id"] == FOLDER {
+            edit(f);
+        }
+    }
+    Mock::given(method("GET"))
+        .and(path(folders_at()))
+        .respond_with(json(all.to_string()))
+        .mount(server)
+        .await;
+}
+
+/// The student's submission list: empty `times` times, then with one submission of `name`.
+async fn submissions(server: &MockServer, times: u64, name: &str) {
+    if times > 0 {
+        Mock::given(method("GET"))
+            .and(path(mine_at()))
+            .respond_with(json("[]".into()))
+            .up_to_n_times(times)
+            .with_priority(1)
+            .mount(server)
+            .await;
+    }
+    let after = fixture("mysubmissions_submitted.json", &server.uri())
+        .replace("werkstuk-voorbeeld.pdf", name)
+        .replace("2000001", "2000009");
+    Mock::given(method("GET"))
+        .and(path(mine_at()))
+        .respond_with(json(after))
+        .mount(server)
+        .await;
+}
+
+fn local_file(dir: &std::path::Path, name: &str) -> std::path::PathBuf {
+    let p = dir.join(name);
+    std::fs::write(&p, b"%PDF-1.7 synthetic").unwrap();
+    p
+}
+
+async fn posts(server: &MockServer) -> Vec<Request> {
+    server
+        .received_requests()
+        .await
+        .unwrap_or_default()
+        .into_iter()
+        .filter(|r| r.method.as_str() == "POST")
+        .collect()
+}
+
+#[tokio::test]
+async fn a_preview_names_the_folder_and_the_file_and_sends_nothing() {
+    let server = MockServer::start().await;
+    enrolled(&server).await;
+    folders_with(&server, |_| {}).await;
+    submissions(&server, 10, "x").await;
+    let dir = tempfile::tempdir().unwrap();
+    let file = local_file(dir.path(), "verslag.pdf");
+    let plan = client(&server, dir.path())
+        .plan_submit("202642", FOLDER, &file)
+        .await
+        .unwrap()
+        .result
+        .unwrap();
+    assert_eq!(plan.course, "Basisconcepten ICT 1 (26/27)");
+    assert_eq!(plan.folder, "Insturen - boter-kaas-en-eieren");
+    assert_eq!(plan.file_name, "verslag.pdf");
+    assert_eq!(plan.size_bytes, 18);
+    assert_eq!(plan.rule, Some(SubmissionRule::KeepAll));
+    assert!(plan.earlier.is_empty());
+    assert!(!plan.late && !plan.group);
+    assert_eq!(plan.note, None);
+    assert!(
+        plan.fingerprint()
+            .starts_with("bs_submit\n202642\n179673\n")
+    );
+    assert!(posts(&server).await.is_empty());
+}
+
+#[tokio::test]
+async fn closed_text_only_and_one_time_folders_are_refused() {
+    for (edit, earlier, expected) in [
+        (
+            r#"{"Availability":{"StartDate":null,"EndDate":"2026-11-01T12:00:00.000Z"}}"#,
+            false,
+            "is closed since 2026-11-01T13:00",
+        ),
+        (
+            r#"{"Availability":{"StartDate":"2027-01-04T07:00:00.000Z","EndDate":null}}"#,
+            false,
+            "opens for submissions on 2027-01-04T08:00",
+        ),
+        (
+            r#"{"SubmissionType":1}"#,
+            false,
+            "takes no file submissions",
+        ),
+        (r#"{"SubmissionsRule":4}"#, true, "allows one submission"),
+        (
+            r#"{"AllowableFileType":5,"CustomAllowableFileTypes":["docx",".odt"]}"#,
+            false,
+            "accepts only these file types: docx, odt",
+        ),
+    ] {
+        let server = MockServer::start().await;
+        enrolled(&server).await;
+        let patch: Value = serde_json::from_str(edit).unwrap();
+        folders_with(&server, |f| {
+            for (k, v) in patch.as_object().unwrap() {
+                f[k] = v.clone();
+            }
+        })
+        .await;
+        submissions(&server, if earlier { 0 } else { 10 }, "eerder.pdf").await;
+        let dir = tempfile::tempdir().unwrap();
+        let file = local_file(dir.path(), "verslag.pdf");
+        let e = client(&server, dir.path())
+            .plan_submit("202642", FOLDER, &file)
+            .await
+            .unwrap()
+            .result
+            .unwrap_err();
+        assert!(
+            matches!(&e, BsError::Refused(m) if m.contains(expected)),
+            "{edit}: {e}"
+        );
+    }
+}
+
+#[tokio::test]
+async fn an_unknown_file_type_limit_is_a_note_not_a_refusal() {
+    let server = MockServer::start().await;
+    enrolled(&server).await;
+    folders_with(&server, |f| f["AllowableFileType"] = 2.into()).await;
+    submissions(&server, 10, "x").await;
+    let dir = tempfile::tempdir().unwrap();
+    let file = local_file(dir.path(), "verslag.pdf");
+    let plan = client(&server, dir.path())
+        .plan_submit("202642", FOLDER, &file)
+        .await
+        .unwrap()
+        .result
+        .unwrap();
+    assert!(plan.note.unwrap().contains("setting 2"));
+}
+
+/// Brightspace's side of a submission that works.
+async fn accepting(server: &MockServer) {
+    answer(server, "/d2l/lp/auth/xsrf-tokens", "xsrf_tokens.json").await;
+    Mock::given(method("POST"))
+        .and(path(mine_at()))
+        .and(header("x-csrf-token", "XSRF-REFERRER-TOKEN"))
+        .respond_with(ResponseTemplate::new(200))
+        .mount(server)
+        .await;
+}
+
+#[tokio::test]
+async fn a_submission_is_posted_as_multipart_mixed_and_confirmed() {
+    let server = MockServer::start().await;
+    enrolled(&server).await;
+    folders_with(&server, |_| {}).await;
+    // empty for the preview and the check before the POST, then with the new submission
+    submissions(&server, 2, "verslag.pdf").await;
+    accepting(&server).await;
+    let dir = tempfile::tempdir().unwrap();
+    let file = local_file(dir.path(), "verslag.pdf");
+    let c = client(&server, dir.path());
+    let plan = c
+        .plan_submit("202642", FOLDER, &file)
+        .await
+        .unwrap()
+        .result
+        .unwrap();
+    let done = c.submit(&plan).await.unwrap().result.unwrap();
+    assert_eq!(done.submission.id, 2000009);
+    assert_eq!(done.submission.files[0].name, "verslag.pdf");
+    assert_eq!(done.submissions.len(), 1);
+
+    let sent = posts(&server).await;
+    assert_eq!(sent.len(), 1);
+    let ct = sent[0]
+        .headers
+        .get("content-type")
+        .unwrap()
+        .to_str()
+        .unwrap();
+    let boundary = ct.strip_prefix("multipart/mixed; boundary=").unwrap();
+    let body = String::from_utf8(sent[0].body.clone()).unwrap();
+    assert_eq!(
+        body,
+        format!(
+            "--{boundary}\r\nContent-Type: application/json\r\n\r\n{{\"Text\":\"\",\"Html\":null}}\r\n\
+             --{boundary}\r\nContent-Disposition: form-data; name=\"\"; filename=\"verslag.pdf\"\r\n\
+             Content-Type: application/pdf\r\n\r\n%PDF-1.7 synthetic\r\n--{boundary}--\r\n"
+        )
+    );
+    assert_eq!(
+        sent[0]
+            .headers
+            .get("content-length")
+            .unwrap()
+            .to_str()
+            .unwrap(),
+        body.len().to_string()
+    );
+}
+
+#[tokio::test]
+async fn brightspaces_refusal_is_a_refusal_and_other_failures_are_unconfirmed() {
+    for (status, body, refused) in [
+        (
+            403,
+            "Not currently authorized to submit to this dropbox folder",
+            true,
+        ),
+        (500, "boom", false),
+        (200, "", false),
+    ] {
+        let server = MockServer::start().await;
+        enrolled(&server).await;
+        folders_with(&server, |_| {}).await;
+        // the list never shows the new submission
+        submissions(&server, 100, "x").await;
+        answer(&server, "/d2l/lp/auth/xsrf-tokens", "xsrf_tokens.json").await;
+        Mock::given(method("POST"))
+            .and(path(mine_at()))
+            .respond_with(ResponseTemplate::new(status).set_body_string(body))
+            .mount(&server)
+            .await;
+        let dir = tempfile::tempdir().unwrap();
+        let file = local_file(dir.path(), "verslag.pdf");
+        let c = client(&server, dir.path());
+        let plan = c
+            .plan_submit("202642", FOLDER, &file)
+            .await
+            .unwrap()
+            .result
+            .unwrap();
+        let e = c.submit(&plan).await.unwrap().result.unwrap_err();
+        if refused {
+            assert!(
+                matches!(&e, BsError::Refused(m) if m.contains("HTTP 403") && m.contains("Not currently authorized") && m.ends_with("nothing was submitted")),
+                "{e}"
+            );
+        } else {
+            assert!(
+                matches!(&e, BsError::Unconfirmed(m) if m.contains("bs_assignments")),
+                "{status}: {e}"
+            );
+        }
+        assert_eq!(posts(&server).await.len(), 1);
+    }
+}
+
+#[tokio::test]
+async fn a_file_changed_after_the_preview_is_not_sent() {
+    let server = MockServer::start().await;
+    enrolled(&server).await;
+    folders_with(&server, |_| {}).await;
+    submissions(&server, 10, "x").await;
+    accepting(&server).await;
+    let dir = tempfile::tempdir().unwrap();
+    let file = local_file(dir.path(), "verslag.pdf");
+    let c = client(&server, dir.path());
+    let plan = c
+        .plan_submit("202642", FOLDER, &file)
+        .await
+        .unwrap()
+        .result
+        .unwrap();
+    std::fs::write(&file, b"another version").unwrap();
+    let e = c.submit(&plan).await.unwrap().result.unwrap_err();
+    assert!(
+        matches!(&e, BsError::Refused(m) if m.contains("changed since the preview")),
+        "{e}"
+    );
+    assert!(posts(&server).await.is_empty());
+}
+
+#[tokio::test]
+async fn a_folder_that_closed_after_the_preview_is_not_sent_to() {
+    let server = MockServer::start().await;
+    enrolled(&server).await;
+    // open for the preview, closed at the check before the POST
+    let mut closed: Value =
+        serde_json::from_str(&fixture("dropbox_folders.json", &server.uri())).unwrap();
+    for f in closed.as_array_mut().unwrap() {
+        f["Availability"] =
+            serde_json::json!({"StartDate": null, "EndDate": "2026-12-01T00:00:00.000Z"});
+    }
+    Mock::given(method("GET"))
+        .and(path(folders_at()))
+        .respond_with(json(fixture("dropbox_folders.json", &server.uri())))
+        .up_to_n_times(1)
+        .with_priority(1)
+        .mount(&server)
+        .await;
+    Mock::given(method("GET"))
+        .and(path(folders_at()))
+        .respond_with(json(closed.to_string()))
+        .mount(&server)
+        .await;
+    submissions(&server, 10, "x").await;
+    accepting(&server).await;
+    let dir = tempfile::tempdir().unwrap();
+    let file = local_file(dir.path(), "verslag.pdf");
+    let c = client(&server, dir.path());
+    let plan = c
+        .plan_submit("202642", FOLDER, &file)
+        .await
+        .unwrap()
+        .result
+        .unwrap();
+    let e = c.submit(&plan).await.unwrap().result.unwrap_err();
+    assert!(
+        matches!(&e, BsError::Refused(m) if m.contains("closed")),
+        "{e}"
+    );
+    assert!(posts(&server).await.is_empty());
+}
PATCH
```

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p wh-brightspace --test submit`
Expected: compile errors, first: no method named `plan_submit` found for struct `BsClient<S>`.

- [ ] **Step 3: Implement**

```bash
git apply --ignore-whitespace <<'PATCH'
diff --git a/crates/wh-brightspace/src/client.rs b/crates/wh-brightspace/src/client.rs
index 5178d3c..945ae1e 100644
--- a/crates/wh-brightspace/src/client.rs
+++ b/crates/wh-brightspace/src/client.rs
@@ -297,6 +297,19 @@ impl<S: SecretStore + 'static> BsClient<S> {
         Ok(wh_session::Answer { result, renewal })
     }
 
+    /// Run `f` with [`SessionManager::with_session_once`] (writes: never repeated).
+    pub(crate) async fn write<T, F, Fut>(&self, f: F) -> Outcome<T>
+    where
+        F: FnMut(Site) -> Fut,
+        Fut: Future<Output = Step<T>>,
+    {
+        let (result, renewal) = self
+            .manager
+            .with_session_once(Source::Brightspace, f)
+            .await?;
+        Ok(wh_session::Answer { result, renewal })
+    }
+
     /// The student's course offerings: the active ones they can open, or (`all`) every one.
     pub async fn courses(&self, all: bool) -> Outcome<Vec<Course>> {
         self.read(move |site| async move {
diff --git a/crates/wh-brightspace/src/lib.rs b/crates/wh-brightspace/src/lib.rs
index 0d8be2c..abafff1 100644
--- a/crates/wh-brightspace/src/lib.rs
+++ b/crates/wh-brightspace/src/lib.rs
@@ -8,6 +8,7 @@ pub mod download;
 pub mod error;
 pub mod model;
 pub mod parse;
+pub mod submit;
 pub mod valence;
 
 pub use client::{Answer, BsClient, LE, LP, Outcome};
diff --git a/crates/wh-brightspace/src/model.rs b/crates/wh-brightspace/src/model.rs
index b03ceff..90a3175 100644
--- a/crates/wh-brightspace/src/model.rs
+++ b/crates/wh-brightspace/src/model.rs
@@ -235,6 +235,58 @@ pub struct Event {
     pub link: Option<String>,
 }
 
+/// What `bs_submit` will do (shown to the student before anything is sent).
+#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
+pub struct SubmitPlan {
+    pub course_id: u64,
+    pub course: String,
+    pub folder_id: u64,
+    pub folder: String,
+    /// Absolute path of the local file, without symlinks.
+    pub path: String,
+    pub file_name: String,
+    pub size_bytes: u64,
+    /// Modification time (nanoseconds since the Unix epoch, as text).
+    pub modified: String,
+    /// `dev:ino` (Unix only).
+    pub file_id: Option<String>,
+    pub due_at: Option<String>,
+    /// The deadline has passed: Brightspace marks the submission late.
+    pub late: bool,
+    /// A group folder: the submission counts for the whole group.
+    pub group: bool,
+    pub rule: Option<SubmissionRule>,
+    /// The student's submissions in this folder so far.
+    pub earlier: Vec<SubmissionOut>,
+    /// Something the student should know before confirming (an unknown file type limit).
+    pub note: Option<String>,
+}
+
+impl SubmitPlan {
+    /// What the confirmation is bound to: the folder, exactly this file, and the submissions
+    /// the summary named (a folder that changed needs a new confirmation).
+    pub fn fingerprint(&self) -> String {
+        let mut earlier: Vec<u64> = self.earlier.iter().map(|s| s.id).collect();
+        earlier.sort_unstable();
+        format!(
+            "bs_submit\n{}\n{}\n{}\n{}\n{}\n{}\n{earlier:?}",
+            self.course_id,
+            self.folder_id,
+            self.path,
+            self.size_bytes,
+            self.modified,
+            self.file_id.as_deref().unwrap_or("-")
+        )
+    }
+}
+
+/// A confirmed submission: the new one and every submission now in the folder.
+#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
+pub struct SubmitDone {
+    pub submission: SubmissionOut,
+    pub submissions: Vec<SubmissionOut>,
+}
+
 /// A downloaded file.
 #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
 pub struct Downloaded {
diff --git a/crates/wh-brightspace/src/submit.rs b/crates/wh-brightspace/src/submit.rs
new file mode 100644
index 0000000..4821b5e
--- /dev/null
+++ b/crates/wh-brightspace/src/submit.rs
@@ -0,0 +1,425 @@
+//! Submitting a file to a dropbox folder, the way the Valence reference describes it:
+//!
+//! 1. Read the folder and the student's own submissions again (is it still open, may another
+//!    submission be made, did anything change since the preview).
+//! 2. Get the XSRF token Brightspace's own pages use (`GET /d2l/lp/auth/xsrf-tokens`,
+//!    `referrerToken`): calls other than GET on the browser session need it as `X-Csrf-Token`.
+//! 3. `POST /d2l/api/le/(v)/(orgUnitId)/dropbox/folders/(folderId)/submissions/mysubmissions/`
+//!    as `multipart/mixed`: a JSON `RichText` part (the comment, empty), then the file part
+//!    (`Content-Disposition: form-data; name=""; filename="…"`), streamed from the checked file.
+//! 4. Read the submissions again: a new submission with the file must be there.
+//!
+//! All of it runs once ([`SessionManager::with_session_once`]) under the session lock (the POST
+//! needs the session's cookies). Before the POST nothing was sent: a sign-out renews the session
+//! and the write is not done ("run it again"). Brightspace refusing the POST with 400, 403, 404,
+//! 405 or 413 created nothing (Valence reference) and is [`BsError::Refused`]; every other
+//! failure from the POST on is [`BsError::Unconfirmed`] (check `bs_assignments` before trying
+//! again). Never run against the real Brightspace while this was written: tested on a mock
+//! server only (spec §10).
+//!
+//! [`SessionManager::with_session_once`]: wh_session::SessionManager::with_session_once
+
+use std::io::Cursor;
+use std::path::{Path, PathBuf};
+use std::time::Duration;
+
+use tokio::io::AsyncReadExt;
+use wh_http::files::{self, FileProblem, LocalFile, progress_reader, send_idle};
+use wh_http::{Page, clock, safe_url};
+use wh_session::{SecretStore, SessionError, Site};
+
+use crate::client::{
+    BsClient, LE, Outcome, Step, bs_try, bs_url, enrolled, failed, folders, get_json, mine, one,
+};
+use crate::error::BsError;
+use crate::model::{Phase, SubmissionOut, SubmissionRule, SubmitDone, SubmitPlan};
+use crate::parse;
+use crate::valence::{DropboxFolder, EntityDropbox, XsrfTokens};
+
+/// A large file over a slow connection.
+const UPLOAD_TIMEOUT: Duration = Duration::from_secs(3600);
+
+const AFTER_POST: &str = "the submission was sent, but it could not be confirmed; check \
+`bs_assignments` before submitting again";
+
+/// A local file problem as Brightspace's answer (nothing was sent).
+fn refused(p: FileProblem) -> BsError {
+    match p {
+        FileProblem::Refused(m) => BsError::Refused(m),
+        FileProblem::Io(m) => BsError::Io(m),
+    }
+}
+
+/// The extension of `name`, lower case, without the dot.
+fn extension(name: &str) -> Option<String> {
+    let (_, ext) = name.rsplit_once('.')?;
+    (!ext.is_empty()).then(|| ext.to_lowercase())
+}
+
+/// The folder's own file type list, when it has one this code can read.
+fn custom_types(folder: &DropboxFolder) -> Option<Vec<String>> {
+    let list = folder.custom_allowable_file_types.as_ref()?.as_array()?;
+    let types: Vec<String> = list
+        .iter()
+        .filter_map(|v| v.as_str())
+        .map(|t| t.trim().trim_start_matches('.').to_lowercase())
+        .filter(|t| !t.is_empty())
+        .collect();
+    (!types.is_empty()).then_some(types)
+}
+
+/// Whether the student may submit `name` to `folder` now (`now`: Unix seconds), given their
+/// entry `mine`. `Ok(note)`: allowed, with a note for the summary when the folder limits file
+/// types in a way this code cannot check.
+pub fn submittable(
+    folder: &DropboxFolder,
+    mine: &[EntityDropbox],
+    name: &str,
+    now: i64,
+) -> Result<Option<String>, BsError> {
+    let title = &folder.name;
+    if !matches!(folder.submission_type, 0 | 4) {
+        return Err(BsError::Refused(format!(
+            "{title:?} takes no file submissions in Brightspace (submission type {})",
+            parse::submission_type(folder.submission_type)
+        )));
+    }
+    match parse::phase(folder, now) {
+        Phase::Open => {}
+        Phase::Upcoming => {
+            let from = folder
+                .availability
+                .as_ref()
+                .and_then(|a| a.start_date.as_deref());
+            return Err(BsError::Refused(format!(
+                "{title:?} opens for submissions on {}; nothing was submitted",
+                from.and_then(clock::local_from_utc).unwrap_or_default()
+            )));
+        }
+        Phase::Closed => {
+            let until = folder
+                .availability
+                .as_ref()
+                .and_then(|a| a.end_date.as_deref());
+            return Err(BsError::Refused(format!(
+                "{title:?} is closed since {} and takes no more submissions (special access a \
+                 teacher gave is not visible to this tool); nothing was submitted",
+                until.and_then(clock::local_from_utc).unwrap_or_default()
+            )));
+        }
+    }
+    let earlier = mine.iter().any(|e| !e.submissions.is_empty());
+    if parse::rule(folder.submissions_rule) == Some(SubmissionRule::OnlyOne) && earlier {
+        return Err(BsError::Refused(format!(
+            "{title:?} allows one submission and there already is one; nothing was submitted"
+        )));
+    }
+    if name.contains(['"', '\\', '\r', '\n']) {
+        return Err(BsError::Refused(format!(
+            "the file name {name:?} contains a quote, backslash or line break; rename the file first"
+        )));
+    }
+    match folder.allowable_file_type {
+        None | Some(0) => Ok(None),
+        Some(kind) => match custom_types(folder) {
+            Some(types) => match extension(name) {
+                Some(ext) if types.contains(&ext) => Ok(None),
+                _ => Err(BsError::Refused(format!(
+                    "{title:?} accepts only these file types: {}; nothing was submitted",
+                    types.join(", ")
+                ))),
+            },
+            None => Ok(Some(format!(
+                "Brightspace limits the file types of this folder (setting {kind}, which this \
+                 tool cannot read); it may refuse the file."
+            ))),
+        },
+    }
+}
+
+/// The submissions in `mine` as the tools show them.
+fn submissions(
+    course: u64,
+    course_name: &str,
+    folder: &DropboxFolder,
+    mine: &[EntityDropbox],
+    now: i64,
+    site: &Site,
+) -> Vec<SubmissionOut> {
+    parse::assignment(
+        course,
+        course_name,
+        folder.clone(),
+        mine.to_vec(),
+        now,
+        &site.origin(),
+    )
+    .submissions
+}
+
+/// The `multipart/mixed` body around the file: the JSON part and the file part's head, and the
+/// closing boundary.
+fn envelope(boundary: &str, name: &str, mime: &str) -> (Vec<u8>, Vec<u8>) {
+    let head = format!(
+        "--{boundary}\r\nContent-Type: application/json\r\n\r\n{{\"Text\":\"\",\"Html\":null}}\r\n\
+         --{boundary}\r\nContent-Disposition: form-data; name=\"\"; filename=\"{name}\"\r\n\
+         Content-Type: {mime}\r\n\r\n"
+    );
+    let tail = format!("\r\n--{boundary}--\r\n");
+    (head.into_bytes(), tail.into_bytes())
+}
+
+/// A boundary no file part will contain by chance.
+fn boundary() -> String {
+    let mut b = [0u8; 16];
+    rand::fill(&mut b);
+    let hex: String = b.iter().map(|x| format!("{x:02x}")).collect();
+    format!("wh-{hex}")
+}
+
+/// One line of at most 200 characters from an error body.
+fn short_body(body: &str) -> String {
+    let one: String = body
+        .chars()
+        .map(|c| if c.is_control() { ' ' } else { c })
+        .collect::<String>()
+        .split_whitespace()
+        .collect::<Vec<_>>()
+        .join(" ");
+    let mut out: String = one.chars().take(200).collect();
+    if one.chars().count() > 200 {
+        out.push('…');
+    }
+    out
+}
+
+/// From the POST on, nothing may be reported as "run it again": every failure is
+/// [`BsError::Unconfirmed`], except Brightspace's explicit refusal.
+fn after_post<T>(step: Step<T>) -> Step<T> {
+    let cause = match step {
+        Ok(Ok(v)) => return Ok(Ok(v)),
+        Ok(Err(e @ (BsError::Unconfirmed(_) | BsError::Refused(_)))) => return Ok(Err(e)),
+        Ok(Err(e)) => e.to_string(),
+        Err(SessionError::SignedOut) => "Brightspace ended the session".to_owned(),
+        Err(e) => e.to_string(),
+    };
+    Ok(Err(BsError::Unconfirmed(format!("{AFTER_POST}: {cause}"))))
+}
+
+/// The folder `folder_id` of course `course`.
+async fn folder(site: &Site, course: u64, folder_id: u64) -> Step<DropboxFolder> {
+    let all = bs_try!(folders(site, course).await?);
+    Ok(all
+        .into_iter()
+        .find(|f| f.id == folder_id)
+        .ok_or_else(|| BsError::NotFound(format!("dropbox folder {folder_id} in course {course}"))))
+}
+
+impl<S: SecretStore + 'static> BsClient<S> {
+    /// Preview of a submission: checks the file and the folder, sends nothing.
+    pub async fn plan_submit(
+        &self,
+        course: &str,
+        folder_id: u64,
+        path: &Path,
+    ) -> Outcome<SubmitPlan> {
+        let file = match files::local_file(path) {
+            Ok(file) => file,
+            Err(e) => return Ok(failed(refused(e))),
+        };
+        let now = self.now();
+        let file = &file;
+        self.read(move |site| async move {
+            let c = bs_try!(one(bs_try!(enrolled(&site).await?), course));
+            let f = bs_try!(folder(&site, c.id, folder_id).await?);
+            let entry = bs_try!(mine(&site, c.id, folder_id).await?);
+            let note = bs_try!(submittable(&f, &entry, &file.name, now));
+            let earlier = submissions(c.id, &c.name, &f, &entry, now, &site);
+            let due = f.due_date.as_deref().and_then(clock::unix_from_utc);
+            Ok(Ok(SubmitPlan {
+                course_id: c.id,
+                course: c.name,
+                folder_id,
+                folder: f.name.clone(),
+                path: file.abs.to_string_lossy().into_owned(),
+                file_name: file.name.clone(),
+                size_bytes: file.size,
+                modified: file.modified.clone(),
+                file_id: file.file_id.clone(),
+                due_at: f.due_date.as_deref().and_then(clock::local_from_utc),
+                late: due.is_some_and(|d| now > d),
+                group: f.dropbox_type == 1,
+                rule: parse::rule(f.submissions_rule),
+                earlier,
+                note,
+            }))
+        })
+        .await
+    }
+
+    /// Submit the file of `plan` (see the module docs). The file must be unchanged since the
+    /// preview, and the folder's submissions too.
+    pub async fn submit(&self, plan: &SubmitPlan) -> Outcome<SubmitDone> {
+        let idle = self.transfer_idle;
+        let now = self.now();
+        let planned = LocalFile {
+            abs: PathBuf::from(&plan.path),
+            name: plan.file_name.clone(),
+            size: plan.size_bytes,
+            modified: plan.modified.clone(),
+            file_id: plan.file_id.clone(),
+        };
+        let (file, local) = match files::open_unchanged(&planned, "submitted").await {
+            Ok(opened) => opened,
+            Err(e) => return Ok(failed(refused(e))),
+        };
+        let file = std::sync::Mutex::new(Some(file));
+        let (file, local) = (&file, &local);
+        self.write(move |site| async move {
+            // 1. nothing sent yet: a sign-out here renews the session without a submission
+            let (course, folder_id) = (plan.course_id, plan.folder_id);
+            let f = bs_try!(folder(&site, course, folder_id).await?);
+            let before = bs_try!(mine(&site, course, folder_id).await?);
+            bs_try!(submittable(&f, &before, &local.name, now));
+            let earlier = submissions(course, &plan.course, &f, &before, now, &site);
+            let ids = |s: &[SubmissionOut]| s.iter().map(|s| s.id).collect::<Vec<_>>();
+            if ids(&earlier) != ids(&plan.earlier) {
+                return Ok(Err(BsError::Refused(
+                    "the submissions in this folder changed since the preview; nothing was \
+                     submitted"
+                        .into(),
+                )));
+            }
+            // 2. the XSRF token
+            let tokens: XsrfTokens =
+                bs_try!(get_json(&site, "/d2l/lp/auth/xsrf-tokens", "xsrf token").await?);
+            let target = bs_try!(bs_url(
+                &site,
+                &format!(
+                    "/d2l/api/le/{LE}/{course}/dropbox/folders/{folder_id}/submissions/mysubmissions/"
+                )
+            ));
+            let Some(file) = file.lock().ok().and_then(|mut f| f.take()) else {
+                return Ok(Err(BsError::Refused(
+                    "the file was already used for this submission; nothing was submitted".into(),
+                )));
+            };
+            let mime = mime_guess::from_path(&local.name)
+                .first_raw()
+                .unwrap_or("application/octet-stream");
+            let b = boundary();
+            let (head, tail) = envelope(&b, &local.name, mime);
+            let length = head.len() as u64 + local.size + tail.len() as u64;
+            let reader = Cursor::new(head).chain(file).chain(Cursor::new(tail));
+            let (body, progress) = progress_reader(reader);
+            let request = site
+                .http
+                .client()
+                .post(target)
+                .header("Content-Type", format!("multipart/mixed; boundary={b}"))
+                .header("Content-Length", length)
+                .header("X-Csrf-Token", tokens.referrer_token)
+                .body(body)
+                .timeout(UPLOAD_TIMEOUT);
+            // 3. from here on the outcome is "refused", "unconfirmed" or done
+            let rest = async {
+                let resp = match send_idle(request, idle, &progress).await {
+                    Ok(resp) => resp,
+                    Err(e) => return Ok(Err(BsError::Unconfirmed(format!("{AFTER_POST}: {e}")))),
+                };
+                let status = resp.status().as_u16();
+                let url = resp.url().clone();
+                let text = tokio::time::timeout(idle, resp.text())
+                    .await
+                    .ok()
+                    .and_then(Result::ok)
+                    .unwrap_or_default();
+                let answer = Page { url, status, body: text };
+                if site.signed_out(&answer) {
+                    return Err(SessionError::SignedOut);
+                }
+                match status {
+                    200..=299 => {}
+                    400 | 403 | 404 | 405 | 413 => {
+                        let why = short_body(&answer.body);
+                        return Ok(Err(BsError::Refused(format!(
+                            "Brightspace refused the submission (HTTP {status}{}{why}); nothing \
+                             was submitted",
+                            if why.is_empty() { "" } else { ": " }
+                        ))));
+                    }
+                    status => {
+                        return Ok(Err(BsError::Upstream {
+                            status,
+                            url: safe_url(&answer.url),
+                        }));
+                    }
+                }
+                // 4. the new submission must be listed
+                let after = bs_try!(mine(&site, course, folder_id).await?);
+                let all = submissions(course, &plan.course, &f, &after, now, &site);
+                let new = all.iter().find(|s| {
+                    !plan.earlier.iter().any(|e| e.id == s.id)
+                        && s.files.iter().any(|f| f.name == local.name)
+                });
+                Ok(match new {
+                    Some(s) => Ok(SubmitDone {
+                        submission: s.clone(),
+                        submissions: all.clone(),
+                    }),
+                    None => Err(BsError::Unconfirmed(format!(
+                        "Brightspace accepted the request, but the folder does not list a new \
+                         submission with {:?}; check `bs_assignments` before submitting again",
+                        local.name
+                    ))),
+                })
+            }
+            .await;
+            after_post(rest)
+        })
+        .await
+    }
+}
+
+#[cfg(test)]
+mod tests {
+    use super::*;
+
+    #[test]
+    fn the_envelope_is_multipart_mixed_like_the_reference() {
+        let (head, tail) = envelope("B", "verslag.pdf", "application/pdf");
+        assert_eq!(
+            String::from_utf8(head).unwrap(),
+            "--B\r\nContent-Type: application/json\r\n\r\n{\"Text\":\"\",\"Html\":null}\r\n\
+             --B\r\nContent-Disposition: form-data; name=\"\"; filename=\"verslag.pdf\"\r\n\
+             Content-Type: application/pdf\r\n\r\n"
+        );
+        assert_eq!(String::from_utf8(tail).unwrap(), "\r\n--B--\r\n");
+        assert_ne!(boundary(), boundary());
+    }
+
+    #[test]
+    fn errors_after_the_post_are_unconfirmed_unless_refused() {
+        let e = after_post::<()>(Err(SessionError::SignedOut))
+            .unwrap()
+            .unwrap_err();
+        assert!(
+            matches!(&e, BsError::Unconfirmed(m) if m.contains("ended the session")),
+            "{e}"
+        );
+        let e = after_post::<()>(Ok(Err(BsError::Upstream {
+            status: 500,
+            url: "u".into(),
+        })))
+        .unwrap()
+        .unwrap_err();
+        assert!(
+            matches!(&e, BsError::Unconfirmed(m) if m.contains("HTTP 500")),
+            "{e}"
+        );
+        let e = after_post::<()>(Ok(Err(BsError::Refused("no".into()))))
+            .unwrap()
+            .unwrap_err();
+        assert!(matches!(e, BsError::Refused(_)));
+    }
+}
diff --git a/crates/wh-brightspace/src/valence.rs b/crates/wh-brightspace/src/valence.rs
index b8cd045..8649a98 100644
--- a/crates/wh-brightspace/src/valence.rs
+++ b/crates/wh-brightspace/src/valence.rs
@@ -305,3 +305,12 @@ pub struct AssociatedEntity {
     pub associated_entity_type: Option<String>,
     pub link: Option<String>,
 }
+
+/// `GET /d2l/lp/auth/xsrf-tokens` (not part of the documented Valence API: Brightspace's own
+/// pages use it; D2L staff describe it as the XSRF token of a browser-session for calls other
+/// than GET). No `Debug`: the token is a secret.
+#[derive(Clone, PartialEq, Eq, Deserialize)]
+pub struct XsrfTokens {
+    #[serde(rename = "referrerToken")]
+    pub referrer_token: String,
+}
PATCH
```

- [ ] **Step 4: Run the tests**

Run: `cargo test -p wh-brightspace`
Expected: unit 4, `client` 13, `download` 5, `parse` 9, `submit` 7 passed.

- [ ] **Step 5: Check the workspace**

Run: `cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`
Expected: no warnings; 384 tests pass.

- [ ] **Step 6: Commit**

```bash
git add crates/wh-brightspace
git commit -m "feat(wh-brightspace): dropbox submission as multipart/mixed with the XSRF token, run once, wiremock only

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 6: MCP read tools on their own router

`wh-mcp` gets `bs_courses`, `bs_content`, `bs_assignments`, `bs_grades`, `bs_announcements`, `bs_calendar` (read-only, idempotent, open-world) and `bs_download` (writes a local file: not read-only, like `ans_download`; `CallToolResult` with a `file://` resource link and an explicit output schema) on `#[tool_router(router = bs_router, vis = "pub(crate)")]`, combined in `WhServer::new`. `BsError` implements `SourceError` (`bs_error_text`: a changed answer says this version cannot read it yet). `Inner` holds the `BsClient` on the same manager, with `ServerOptions::unix_now` as its clock. Every output has `notice` and `message` like the Ans outputs. The server instructions describe the Brightspace tools. The table-driven annotation test lists the new tools.

**Files:**
- Create: `crates/wh-mcp/src/bs_output.rs`, `crates/wh-mcp/src/bs_tools.rs`
- Modify: `crates/wh-mcp/Cargo.toml`, `crates/wh-mcp/src/{lib.rs,server.rs,errors.rs}`
- Test: `crates/wh-mcp/tests/brightspace.rs`, `crates/wh-mcp/tests/server.rs` (annotation table, instructions); unit test in `errors.rs`

**Interfaces:**
- Consumes: `WhServer::answer`, `errors::{renewal_notice, SourceError}`, `ans_output::quoted` (2b); Tasks 3–4.
- Produces:
  - `ServerOptions::unix_now: fn() -> i64`; `Inner::bs: Result<BsClient<DynStore>, String>`; `WhServer::{bs(&self), download_dir(&self, Option<&str>) -> Result<PathBuf, String>}` (crate-internal)
  - `errors::bs_error_text(&BsError, Renewal) -> String`; `impl SourceError for BsError`
  - `bs_output::{BsCoursesOutput, BsContentOutput, BsAssignmentsOutput, BsGradesOutput, BsAnnouncementsOutput, BsCalendarOutput, BsDownloadOutput}` (each `new(…, notice)` except the download output) and `bs_download_message(&Downloaded) -> String`
  - tool args `BsCoursesArgs { all }`, `BsContentArgs { course, path }`, `BsCourseArgs { course }`, `BsAnnouncementsArgs { course, since }`, `BsCalendarArgs { from, to }`, `BsDownloadArgs { item, dir }`

- [ ] **Step 1: Write the failing tests**

```bash
git apply --ignore-whitespace <<'PATCH'
diff --git a/crates/wh-mcp/tests/brightspace.rs b/crates/wh-mcp/tests/brightspace.rs
new file mode 100644
index 0000000..32aecac
--- /dev/null
+++ b/crates/wh-mcp/tests/brightspace.rs
@@ -0,0 +1,320 @@
+//! The Brightspace tools end to end: an rmcp client over an in-memory pipe, Brightspace on
+//! wiremock, the anonymised fixtures of `wh-brightspace`.
+
+use std::sync::Arc;
+use std::time::Duration;
+
+use rmcp::ServiceExt;
+use rmcp::model::{CallToolRequestParams, CallToolResult, ContentBlock};
+use rmcp::service::{RoleClient, RunningService};
+use serde_json::{Value, json};
+use wh_auth::Endpoints;
+use wh_mcp::{DynStore, Manager, ServerOptions, WhServer};
+use wh_session::{MemoryStore, SecretStore, SessionManager, password_key};
+use wiremock::matchers::{method, path};
+use wiremock::{Mock, MockServer, ResponseTemplate};
+
+const ACCOUNT: &str = "s1234567@student.windesheim.nl";
+const KEY: [u8; 32] = [4; 32];
+const LE: &str = "/d2l/api/le/1.98/202642";
+const LP: &str = "/d2l/api/lp/1.57";
+
+fn fixture(name: &str, base: &str) -> String {
+    let p = format!(
+        "{}/../wh-brightspace/tests/fixtures/{name}",
+        env!("CARGO_MANIFEST_DIR")
+    );
+    std::fs::read_to_string(&p)
+        .unwrap_or_else(|e| panic!("{p}: {e}"))
+        .replace("https://leren.windesheim.nl", base)
+}
+
+fn json_body(body: String) -> ResponseTemplate {
+    ResponseTemplate::new(200).set_body_raw(body.into_bytes(), "application/json; charset=UTF-8")
+}
+
+async fn answer(server: &MockServer, at: &str, name: &str) {
+    Mock::given(method("GET"))
+        .and(path(at))
+        .respond_with(json_body(fixture(name, &server.uri())))
+        .mount(server)
+        .await;
+}
+
+async fn enrolled(server: &MockServer) {
+    answer(
+        server,
+        &format!("{LP}/enrollments/myenrollments/"),
+        "myenrollments.json",
+    )
+    .await;
+    answer(server, &format!("{LP}/users/whoami"), "whoami.json").await;
+}
+
+/// A manager whose stored session has a Brightspace cookie for the mock server.
+fn manager(server: &MockServer, dir: &std::path::Path) -> Result<Manager, String> {
+    let ep = Endpoints::for_base(&server.uri().parse().unwrap());
+    let jar = wh_http::jar_from_json("").unwrap();
+    jar.lock()
+        .unwrap()
+        .parse("d2lSessionVal=old; Path=/", &ep.brightspace)
+        .unwrap();
+    let data = wh_session::SessionData {
+        cookies: wh_http::jar_to_json(&jar).unwrap(),
+        mijn_token: None,
+        logged_in_at: Some(1),
+    };
+    wh_session::SessionFile::new(dir).save(&KEY, &data).unwrap();
+    let store: DynStore = Arc::new(MemoryStore::default());
+    store.set(wh_session::SESSION_KEY, &KEY).unwrap();
+    store.set(&password_key(ACCOUNT), b"pw").unwrap();
+    Ok(SessionManager::new(store, dir, ep, ACCOUNT.into()))
+}
+
+fn fixed_unix() -> i64 {
+    // 2026-12-02 08:30 UTC
+    1_796_200_200
+}
+
+pub fn opts() -> ServerOptions {
+    ServerOptions {
+        notify: false,
+        step_wait: Duration::from_secs(5),
+        wait: Duration::from_secs(5),
+        unix_now: fixed_unix,
+        ..ServerOptions::default()
+    }
+}
+
+async fn connect(manager: Result<Manager, String>) -> RunningService<RoleClient, ()> {
+    let (server_io, client_io) = tokio::io::duplex(256 * 1024);
+    let server = WhServer::new(manager, opts());
+    tokio::spawn(async move {
+        let running = server.serve(server_io).await.unwrap();
+        let _ = running.waiting().await;
+    });
+    ().serve(client_io).await.unwrap()
+}
+
+async fn call(client: &RunningService<RoleClient, ()>, tool: &str, args: Value) -> CallToolResult {
+    let mut params = CallToolRequestParams::new(tool.to_owned());
+    if let Value::Object(map) = args {
+        params = params.with_arguments(map);
+    }
+    client.call_tool(params).await.unwrap()
+}
+
+fn structured(result: &CallToolResult) -> &Value {
+    assert_ne!(result.is_error, Some(true), "{result:?}");
+    result
+        .structured_content
+        .as_ref()
+        .expect("structured content")
+}
+
+fn error_text(result: &CallToolResult) -> String {
+    assert_eq!(result.is_error, Some(true), "{result:?}");
+    format!("{:?}", result.content)
+}
+
+#[tokio::test]
+async fn courses_content_and_assignments() {
+    let server = MockServer::start().await;
+    enrolled(&server).await;
+    answer(&server, &format!("{LE}/content/toc"), "toc.json").await;
+    answer(
+        &server,
+        &format!("{LE}/dropbox/folders/"),
+        "dropbox_folders.json",
+    )
+    .await;
+    for (id, name) in [
+        (179670, "mysubmissions_submitted.json"),
+        (179672, "mysubmissions_feedback.json"),
+        (179673, "mysubmissions_empty.json"),
+        (179674, "mysubmissions_empty.json"),
+    ] {
+        answer(
+            &server,
+            &format!("{LE}/dropbox/folders/{id}/submissions/mysubmissions/"),
+            name,
+        )
+        .await;
+    }
+    let dir = tempfile::tempdir().unwrap();
+    let client = connect(manager(&server, dir.path())).await;
+
+    let out = structured(&call(&client, "bs_courses", json!({})).await).clone();
+    assert_eq!(out["courses"][0]["id"], 202642);
+    assert_eq!(out["message"], "1 Brightspace course(s).");
+
+    let out = structured(
+        &call(
+            &client,
+            "bs_content",
+            json!({ "course": "ICT", "path": "casusinformatie" }),
+        )
+        .await,
+    )
+    .clone();
+    assert_eq!(out["course_id"], 202642);
+    assert_eq!(out["topics"].as_array().unwrap().len(), 2);
+    assert_eq!(
+        out["message"],
+        "\"Casusinformatie\" in \"Basisconcepten ICT 1 (26/27)\": 0 module(s), 2 topic(s), 2 \
+         file(s). Save a file with `bs_download` and its `download` reference."
+    );
+
+    let out = structured(&call(&client, "bs_assignments", json!({})).await).clone();
+    let all = out["assignments"].as_array().unwrap();
+    assert_eq!(all.len(), 4);
+    let fb = all.iter().find(|a| a["id"] == 179672).unwrap();
+    assert_eq!(fb["state"], "feedback");
+    assert_eq!(fb["due_at"], "2026-10-30T17:00");
+    assert_eq!(fb["late"], true);
+    assert_eq!(
+        fb["feedback"]["files"][0]["download"],
+        "feedback/202642/179672/user/1000001/3000003"
+    );
+    assert_eq!(
+        out["message"],
+        "4 dropbox folder(s): 4 open, 2 with a submission of the student, 1 with feedback."
+    );
+    client.cancel().await.unwrap();
+}
+
+#[tokio::test]
+async fn a_course_without_grades_says_so() {
+    let server = MockServer::start().await;
+    enrolled(&server).await;
+    Mock::given(method("GET"))
+        .and(path(format!("{LE}/grades/values/myGradeValues/")))
+        .respond_with(ResponseTemplate::new(403).set_body_raw(b"Forbidden".to_vec(), "text/html"))
+        .mount(&server)
+        .await;
+    let dir = tempfile::tempdir().unwrap();
+    let client = connect(manager(&server, dir.path())).await;
+    let out = structured(&call(&client, "bs_grades", json!({})).await).clone();
+    assert_eq!(out["courses"][0]["available"], false);
+    assert_eq!(
+        out["message"],
+        "0 grade(s) on Brightspace. No grades in \"Basisconcepten ICT 1 (26/27)\" (the course \
+         shows the student none)."
+    );
+    client.cancel().await.unwrap();
+}
+
+#[tokio::test]
+async fn announcements_and_the_calendar() {
+    let server = MockServer::start().await;
+    enrolled(&server).await;
+    answer(&server, &format!("{LE}/news/"), "news.json").await;
+    answer(
+        &server,
+        "/d2l/api/le/1.98/calendar/events/myEvents/",
+        "calendar.json",
+    )
+    .await;
+    let dir = tempfile::tempdir().unwrap();
+    let client = connect(manager(&server, dir.path())).await;
+    let out = structured(&call(&client, "bs_announcements", json!({})).await).clone();
+    assert_eq!(
+        out["announcements"][0]["attachments"][0]["download"],
+        "news/202642/600001/3800001"
+    );
+    let out = structured(
+        &call(
+            &client,
+            "bs_calendar",
+            json!({ "from": "2026-11-01", "to": "2026-11-30" }),
+        )
+        .await,
+    )
+    .clone();
+    assert_eq!(out["events"].as_array().unwrap().len(), 2);
+    let text = error_text(&call(&client, "bs_calendar", json!({ "from": "1 nov" })).await);
+    assert!(text.contains("not a date like 2026-12-02"), "{text}");
+    client.cancel().await.unwrap();
+}
+
+#[tokio::test]
+async fn a_download_returns_the_path_and_a_resource_link() {
+    let server = MockServer::start().await;
+    Mock::given(method("GET"))
+        .and(path(format!("{LE}/content/topics/1698579/file")))
+        .respond_with(
+            ResponseTemplate::new(200)
+                .set_body_raw(b"<p>casus</p>".to_vec(), "text/html")
+                .insert_header(
+                    "content-disposition",
+                    r#"attachment; filename*=UTF-8''Untitled.html; filename="Untitled.html""#,
+                ),
+        )
+        .mount(&server)
+        .await;
+    let dir = tempfile::tempdir().unwrap();
+    let out_dir = dir.path().join("out");
+    let client = connect(manager(&server, dir.path())).await;
+    let result = call(
+        &client,
+        "bs_download",
+        json!({ "item": "topic/202642/1698579", "dir": out_dir.to_string_lossy() }),
+    )
+    .await;
+    let out = structured(&result).clone();
+    assert_eq!(out["file_name"], "Untitled.html");
+    assert_eq!(out["item"], "topic/202642/1698579");
+    let link = result
+        .content
+        .iter()
+        .find_map(|c| match c {
+            ContentBlock::ResourceLink(r) => Some(r.clone()),
+            _ => None,
+        })
+        .expect("a resource link");
+    assert_eq!(link.uri, out["uri"].as_str().unwrap());
+    assert!(link.uri.ends_with("/out/Untitled.html"), "{link:?}");
+    assert_eq!(link.mime_type.as_deref(), Some("text/html"));
+
+    let text = error_text(
+        &call(
+            &client,
+            "bs_download",
+            json!({ "item": "../../etc/passwd" }),
+        )
+        .await,
+    );
+    assert!(
+        text.contains("not a Brightspace download reference"),
+        "{text}"
+    );
+    let text = error_text(
+        &call(
+            &client,
+            "bs_download",
+            json!({ "item": "topic/1/2", "dir": "relative" }),
+        )
+        .await,
+    );
+    assert!(text.contains("absolute path"), "{text}");
+    client.cancel().await.unwrap();
+}
+
+#[tokio::test]
+async fn a_changed_answer_is_a_clear_error() {
+    let server = MockServer::start().await;
+    enrolled(&server).await;
+    Mock::given(method("GET"))
+        .and(path(format!("{LE}/content/toc")))
+        .respond_with(json_body(r#"{"Chapters":[]}"#.into()))
+        .mount(&server)
+        .await;
+    let dir = tempfile::tempdir().unwrap();
+    let client = connect(manager(&server, dir.path())).await;
+    let text = error_text(&call(&client, "bs_content", json!({ "course": "202642" })).await);
+    assert!(
+        text.contains("Modules") && text.contains("cannot read"),
+        "{text}"
+    );
+    client.cancel().await.unwrap();
+}
diff --git a/crates/wh-mcp/tests/server.rs b/crates/wh-mcp/tests/server.rs
index 542ef6e..04ccb1d 100644
--- a/crates/wh-mcp/tests/server.rs
+++ b/crates/wh-mcp/tests/server.rs
@@ -139,6 +139,35 @@ const TOOLS: &[(&str, Hints)] = &[
         "ans_upload",
         (Some(false), Some(false), Some(false), Some(true)),
     ),
+    (
+        "bs_announcements",
+        (Some(true), Some(false), Some(true), Some(true)),
+    ),
+    (
+        "bs_assignments",
+        (Some(true), Some(false), Some(true), Some(true)),
+    ),
+    (
+        "bs_calendar",
+        (Some(true), Some(false), Some(true), Some(true)),
+    ),
+    (
+        "bs_content",
+        (Some(true), Some(false), Some(true), Some(true)),
+    ),
+    (
+        "bs_courses",
+        (Some(true), Some(false), Some(true), Some(true)),
+    ),
+    // reads Brightspace, but writes a new local file
+    (
+        "bs_download",
+        (Some(false), Some(false), Some(false), Some(true)),
+    ),
+    (
+        "bs_grades",
+        (Some(true), Some(false), Some(true), Some(true)),
+    ),
     ("login", (Some(false), Some(false), Some(false), Some(true))),
     (
         "login_code",
@@ -161,6 +190,7 @@ async fn lists_every_tool_with_annotations_and_schemas() {
     let instructions = info.instructions.as_deref().unwrap();
     assert!(instructions.contains("login_wait"), "{info:?}");
     assert!(instructions.contains("ans_result"), "{info:?}");
+    assert!(instructions.contains("bs_download"), "{info:?}");
 
     let tools = client.list_all_tools().await.unwrap();
     let mut names: Vec<String> = tools.iter().map(|t| t.name.to_string()).collect();
PATCH
```

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p wh-mcp --test brightspace`
Expected: compile error: struct `ServerOptions` has no field named `unix_now`.

- [ ] **Step 3: Implement**

```bash
git apply --ignore-whitespace <<'PATCH'
diff --git a/crates/wh-mcp/Cargo.toml b/crates/wh-mcp/Cargo.toml
index f77a6c8..73d74e9 100644
--- a/crates/wh-mcp/Cargo.toml
+++ b/crates/wh-mcp/Cargo.toml
@@ -10,6 +10,8 @@ publish = false
 wh-auth.workspace = true
 wh-session.workspace = true
 wh-ans.workspace = true
+wh-brightspace.workspace = true
+wh-http.workspace = true
 url.workspace = true
 rand.workspace = true
 rmcp.workspace = true
@@ -21,7 +23,6 @@ notify-rust.workspace = true
 
 [dev-dependencies]
 rmcp = { workspace = true, features = ["client"] }
-wh-http.workspace = true
 wiremock.workspace = true
 tempfile.workspace = true
 
diff --git a/crates/wh-mcp/src/bs_output.rs b/crates/wh-mcp/src/bs_output.rs
new file mode 100644
index 0000000..3cdf22c
--- /dev/null
+++ b/crates/wh-mcp/src/bs_output.rs
@@ -0,0 +1,201 @@
+//! Structured results of the Brightspace tools. Every output has a `message` (what to tell the
+//! student) and a `notice` (set when a silent Ans re-login happened, which a Brightspace call
+//! never does; kept so every tool's result has the same shape).
+
+use schemars::JsonSchema;
+use serde::{Deserialize, Serialize};
+use wh_brightspace::{
+    Announcement, Assignment, ContentModule, Course, CourseContent, CourseGrades, Downloaded,
+    Event, Phase, SubmissionState,
+};
+
+use crate::ans_output::quoted;
+
+#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
+pub struct BsCoursesOutput {
+    pub courses: Vec<Course>,
+    pub notice: Option<String>,
+    pub message: String,
+}
+
+impl BsCoursesOutput {
+    pub fn new(courses: Vec<Course>, notice: Option<String>) -> Self {
+        let message = match courses.len() {
+            0 => "Brightspace lists no active courses (`all: true` also lists ended ones)."
+                .to_owned(),
+            n => format!("{n} Brightspace course(s)."),
+        };
+        Self {
+            courses,
+            notice,
+            message,
+        }
+    }
+}
+
+#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
+pub struct BsContentOutput {
+    #[serde(flatten)]
+    pub content: CourseContent,
+    pub notice: Option<String>,
+    pub message: String,
+}
+
+/// Modules, topics and files in `modules` (all levels).
+fn count(modules: &[ContentModule]) -> (usize, usize, usize) {
+    modules.iter().fold((0, 0, 0), |(m, t, f), module| {
+        let (sm, st, sf) = count(&module.modules);
+        let files = module
+            .topics
+            .iter()
+            .filter(|t| t.download.is_some())
+            .count();
+        (m + 1 + sm, t + module.topics.len() + st, f + files + sf)
+    })
+}
+
+impl BsContentOutput {
+    pub fn new(content: CourseContent, notice: Option<String>) -> Self {
+        let (modules, topics, files) = count(&content.modules);
+        let own_files = content
+            .topics
+            .iter()
+            .filter(|t| t.download.is_some())
+            .count();
+        let place = match content.path.last() {
+            Some(m) => format!("{} in {}", quoted(m), quoted(&content.course)),
+            None => quoted(&content.course),
+        };
+        let message = format!(
+            "{place}: {modules} module(s), {} topic(s), {} file(s). Save a file with \
+             `bs_download` and its `download` reference.",
+            topics + content.topics.len(),
+            files + own_files
+        );
+        Self {
+            content,
+            notice,
+            message,
+        }
+    }
+}
+
+#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
+pub struct BsAssignmentsOutput {
+    pub assignments: Vec<Assignment>,
+    pub notice: Option<String>,
+    pub message: String,
+}
+
+impl BsAssignmentsOutput {
+    pub fn new(assignments: Vec<Assignment>, notice: Option<String>) -> Self {
+        let open = assignments
+            .iter()
+            .filter(|a| a.phase == Phase::Open)
+            .count();
+        let done = assignments
+            .iter()
+            .filter(|a| !a.submissions.is_empty())
+            .count();
+        let feedback = assignments
+            .iter()
+            .filter(|a| a.state == SubmissionState::Feedback)
+            .count();
+        let message = format!(
+            "{} dropbox folder(s): {open} open, {done} with a submission of the student, \
+             {feedback} with feedback.",
+            assignments.len()
+        );
+        Self {
+            assignments,
+            notice,
+            message,
+        }
+    }
+}
+
+#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
+pub struct BsGradesOutput {
+    pub courses: Vec<CourseGrades>,
+    pub notice: Option<String>,
+    pub message: String,
+}
+
+impl BsGradesOutput {
+    pub fn new(courses: Vec<CourseGrades>, notice: Option<String>) -> Self {
+        let grades: usize = courses.iter().map(|c| c.grades.len()).sum();
+        let none: Vec<String> = courses
+            .iter()
+            .filter(|c| !c.available)
+            .map(|c| quoted(&c.course))
+            .collect();
+        let mut message = format!("{grades} grade(s) on Brightspace.");
+        if !none.is_empty() {
+            message.push_str(&format!(
+                " No grades in {} (the course shows the student none).",
+                none.join(", ")
+            ));
+        }
+        Self {
+            courses,
+            notice,
+            message,
+        }
+    }
+}
+
+#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
+pub struct BsAnnouncementsOutput {
+    pub announcements: Vec<Announcement>,
+    pub notice: Option<String>,
+    pub message: String,
+}
+
+impl BsAnnouncementsOutput {
+    pub fn new(announcements: Vec<Announcement>, notice: Option<String>) -> Self {
+        let message = format!("{} announcement(s), newest first.", announcements.len());
+        Self {
+            announcements,
+            notice,
+            message,
+        }
+    }
+}
+
+#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
+pub struct BsCalendarOutput {
+    pub events: Vec<Event>,
+    pub notice: Option<String>,
+    pub message: String,
+}
+
+impl BsCalendarOutput {
+    pub fn new(events: Vec<Event>, notice: Option<String>) -> Self {
+        let message = format!("{} event(s), by start time.", events.len());
+        Self {
+            events,
+            notice,
+            message,
+        }
+    }
+}
+
+#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
+pub struct BsDownloadOutput {
+    #[serde(flatten)]
+    pub file: Downloaded,
+    /// `file://` URL of the saved file (also sent as a resource link).
+    pub uri: String,
+    pub notice: Option<String>,
+    pub message: String,
+}
+
+/// The `message` of a download (MCP and CLI): Brightspace's file name and the path quoted.
+pub fn bs_download_message(file: &Downloaded) -> String {
+    format!(
+        "Saved {} ({} bytes) to {}.",
+        quoted(&file.file_name),
+        file.size_bytes,
+        quoted(&file.path)
+    )
+}
diff --git a/crates/wh-mcp/src/bs_tools.rs b/crates/wh-mcp/src/bs_tools.rs
new file mode 100644
index 0000000..c96f413
--- /dev/null
+++ b/crates/wh-mcp/src/bs_tools.rs
@@ -0,0 +1,269 @@
+//! The Brightspace tools (spec §5). Reads use `with_session` (one silent re-login and retry); a
+//! tool's reads take the session lock once. `bs_download` holds the lock only until Brightspace's
+//! answer headers are in.
+
+use std::path::{Path, PathBuf};
+
+use rmcp::handler::server::wrapper::{Json, Parameters};
+use rmcp::model::{CallToolResult, ContentBlock, Resource};
+use rmcp::{schemars, tool, tool_router};
+use serde::Deserialize;
+use wh_brightspace::{BsClient, Item};
+
+use crate::DynStore;
+use crate::bs_output::{
+    BsAnnouncementsOutput, BsAssignmentsOutput, BsCalendarOutput, BsContentOutput, BsCoursesOutput,
+    BsDownloadOutput, BsGradesOutput, bs_download_message,
+};
+use crate::server::WhServer;
+
+#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
+pub struct BsCoursesArgs {
+    /// Also list courses that are no longer active (default: false).
+    #[serde(default)]
+    pub all: bool,
+}
+
+#[derive(Debug, Deserialize, schemars::JsonSchema)]
+pub struct BsContentArgs {
+    /// A course id (from `bs_courses`) or part of its name or code.
+    pub course: String,
+    /// One module: its id, its title (or part of it, when that is unique), or titles from the top
+    /// separated by " > ". Default: the whole course.
+    pub path: Option<String>,
+}
+
+#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
+pub struct BsCourseArgs {
+    /// A course id (from `bs_courses`) or part of its name or code; default: every active
+    /// course.
+    pub course: Option<String>,
+}
+
+#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
+pub struct BsAnnouncementsArgs {
+    /// A course id (from `bs_courses`) or part of its name or code; default: every active
+    /// course.
+    pub course: Option<String>,
+    /// Only announcements published since this local date (`2026-11-01`) or time
+    /// (`2026-11-01T09:00`).
+    pub since: Option<String>,
+}
+
+#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
+pub struct BsCalendarArgs {
+    /// First day (local date, `2026-12-02`); default: today.
+    pub from: Option<String>,
+    /// Last day, inclusive (local date); default: 28 days after `from`.
+    pub to: Option<String>,
+}
+
+#[derive(Debug, Deserialize, schemars::JsonSchema)]
+pub struct BsDownloadArgs {
+    /// The `download` reference from `bs_content`, `bs_assignments` or `bs_announcements`
+    /// (like `topic/202642/1698579`).
+    pub item: String,
+    /// Absolute path of the directory to save into (created when missing); default: the
+    /// server's downloads directory.
+    pub dir: Option<String>,
+}
+
+impl WhServer {
+    pub(crate) fn bs(&self) -> Result<&BsClient<DynStore>, String> {
+        self.inner.bs.as_ref().map_err(Clone::clone)
+    }
+
+    /// The directory a download goes to: the call's absolute `dir`, else the server's.
+    pub(crate) fn download_dir(&self, dir: Option<&str>) -> Result<PathBuf, String> {
+        match dir {
+            Some(d) if Path::new(d).is_absolute() => Ok(PathBuf::from(d)),
+            Some(d) => Err(format!("`dir` must be an absolute path, not {d:?}")),
+            None => match &self.inner.opts.downloads_dir {
+                Some(d) => Ok(d.clone()),
+                None => Ok(wh_brightspace::download::default_dir(
+                    self.manager()?.state_dir(),
+                )),
+            },
+        }
+    }
+}
+
+#[tool_router(router = bs_router, vis = "pub(crate)")]
+impl WhServer {
+    #[tool(
+        description = "The student's Brightspace courses (id, name, code). Other Brightspace \
+                       tools take a course id or part of its name.",
+        annotations(
+            title = "Brightspace courses",
+            read_only_hint = true,
+            destructive_hint = false,
+            idempotent_hint = true,
+            open_world_hint = true
+        )
+    )]
+    async fn bs_courses(
+        &self,
+        Parameters(args): Parameters<BsCoursesArgs>,
+    ) -> Result<Json<BsCoursesOutput>, String> {
+        let (courses, notice) = self.answer(self.bs()?.courses(args.all).await).await?;
+        Ok(Json(BsCoursesOutput::new(courses, notice)))
+    }
+
+    #[tool(
+        description = "A Brightspace course's content: modules with their topics (files with a \
+                       `download` reference for `bs_download`, links with their address), or \
+                       one module of it (`path`).",
+        annotations(
+            title = "Brightspace content",
+            read_only_hint = true,
+            destructive_hint = false,
+            idempotent_hint = true,
+            open_world_hint = true
+        )
+    )]
+    async fn bs_content(
+        &self,
+        Parameters(args): Parameters<BsContentArgs>,
+    ) -> Result<Json<BsContentOutput>, String> {
+        let (content, notice) = self
+            .answer(self.bs()?.content(&args.course, args.path.as_deref()).await)
+            .await?;
+        Ok(Json(BsContentOutput::new(content, notice)))
+    }
+
+    #[tool(
+        description = "Brightspace dropbox folders (assignments) with instructions, due date \
+                       (local time), availability (upcoming, open, closed), the student's \
+                       submissions and feedback (score, text, files), for one course or every \
+                       active course.",
+        annotations(
+            title = "Brightspace assignments",
+            read_only_hint = true,
+            destructive_hint = false,
+            idempotent_hint = true,
+            open_world_hint = true
+        )
+    )]
+    async fn bs_assignments(
+        &self,
+        Parameters(args): Parameters<BsCourseArgs>,
+    ) -> Result<Json<BsAssignmentsOutput>, String> {
+        let (list, notice) = self
+            .answer(self.bs()?.assignments(args.course.as_deref()).await)
+            .await?;
+        Ok(Json(BsAssignmentsOutput::new(list, notice)))
+    }
+
+    #[tool(
+        description = "The student's released Brightspace grades per course. A course without \
+                       grades for the student is listed with `available: false`.",
+        annotations(
+            title = "Brightspace grades",
+            read_only_hint = true,
+            destructive_hint = false,
+            idempotent_hint = true,
+            open_world_hint = true
+        )
+    )]
+    async fn bs_grades(
+        &self,
+        Parameters(args): Parameters<BsCourseArgs>,
+    ) -> Result<Json<BsGradesOutput>, String> {
+        let (courses, notice) = self
+            .answer(self.bs()?.grades(args.course.as_deref()).await)
+            .await?;
+        Ok(Json(BsGradesOutput::new(courses, notice)))
+    }
+
+    #[tool(
+        description = "Brightspace announcements (course news) with their text and attachments \
+                       (`download` references), newest first.",
+        annotations(
+            title = "Brightspace announcements",
+            read_only_hint = true,
+            destructive_hint = false,
+            idempotent_hint = true,
+            open_world_hint = true
+        )
+    )]
+    async fn bs_announcements(
+        &self,
+        Parameters(args): Parameters<BsAnnouncementsArgs>,
+    ) -> Result<Json<BsAnnouncementsOutput>, String> {
+        let (list, notice) = self
+            .answer(
+                self.bs()?
+                    .announcements(args.course.as_deref(), args.since.as_deref())
+                    .await,
+            )
+            .await?;
+        Ok(Json(BsAnnouncementsOutput::new(list, notice)))
+    }
+
+    #[tool(
+        description = "The student's Brightspace calendar events (deadlines, course events) \
+                       between two local dates (default: today and the next 28 days).",
+        annotations(
+            title = "Brightspace calendar",
+            read_only_hint = true,
+            destructive_hint = false,
+            idempotent_hint = true,
+            open_world_hint = true
+        )
+    )]
+    async fn bs_calendar(
+        &self,
+        Parameters(args): Parameters<BsCalendarArgs>,
+    ) -> Result<Json<BsCalendarOutput>, String> {
+        let (events, notice) = self
+            .answer(
+                self.bs()?
+                    .calendar(args.from.as_deref(), args.to.as_deref())
+                    .await,
+            )
+            .await?;
+        Ok(Json(BsCalendarOutput::new(events, notice)))
+    }
+
+    #[tool(
+        description = "Download a Brightspace file (a `download` reference from `bs_content`, \
+                       `bs_assignments` or `bs_announcements`) into a local directory. Never \
+                       overwrites: an existing name gets ` (1)`. Returns the path and a resource \
+                       link.",
+        output_schema = rmcp::handler::server::tool::schema_for_output::<BsDownloadOutput>(),
+        annotations(
+            title = "Download a Brightspace file",
+            // reads Brightspace, but writes a new local file
+            read_only_hint = false,
+            destructive_hint = false,
+            idempotent_hint = false,
+            open_world_hint = true
+        )
+    )]
+    async fn bs_download(
+        &self,
+        Parameters(args): Parameters<BsDownloadArgs>,
+    ) -> Result<CallToolResult, String> {
+        let item: Item = args.item.parse()?;
+        let dir = self.download_dir(args.dir.as_deref())?;
+        let (file, notice) = self.answer(self.bs()?.download(item, &dir).await).await?;
+        let uri = url::Url::from_file_path(&file.path)
+            .map(|u| u.to_string())
+            .map_err(|()| format!("not an absolute path: {}", file.path))?;
+        let mut link =
+            Resource::new(uri.clone(), file.file_name.clone()).with_size(file.size_bytes);
+        if let Some(ct) = &file.content_type {
+            link = link.with_mime_type(ct.clone());
+        }
+        let out = BsDownloadOutput {
+            message: bs_download_message(&file),
+            file,
+            uri,
+            notice,
+        };
+        let value = serde_json::to_value(&out).map_err(|e| e.to_string())?;
+        let mut result = CallToolResult::structured(value);
+        result.content.push(ContentBlock::resource_link(link));
+        Ok(result)
+    }
+}
diff --git a/crates/wh-mcp/src/errors.rs b/crates/wh-mcp/src/errors.rs
index 16407c7..eca9794 100644
--- a/crates/wh-mcp/src/errors.rs
+++ b/crates/wh-mcp/src/errors.rs
@@ -1,6 +1,7 @@
-//! Tool text for session errors and Ans' own errors, shared by every tool.
+//! Tool text for session errors and the sources' own errors, shared by every tool.
 
 use wh_ans::AnsError;
+use wh_brightspace::BsError;
 use wh_session::{Renewal, SessionError};
 
 /// Advice when the login lock is held by another windesheim-mcp process.
@@ -66,6 +67,27 @@ impl SourceError for AnsError {
     }
 }
 
+impl SourceError for BsError {
+    fn tool_text(&self, renewal: Renewal) -> String {
+        bs_error_text(self, renewal)
+    }
+}
+
+/// The text a tool returns for Brightspace's own answer `e` (the session worked).
+pub fn bs_error_text(e: &BsError, renewal: Renewal) -> String {
+    let text = match e {
+        BsError::SiteChanged { .. } => format!(
+            "{e}. Brightspace changed its API; this windesheim-mcp version cannot read this \
+             answer yet"
+        ),
+        other => other.to_string(),
+    };
+    match renewal_notice(renewal) {
+        Some(notice) => format!("{text} {notice}"),
+        None => text,
+    }
+}
+
 /// The text a tool returns for Ans' own answer `e` (the session worked), with
 /// [`ANS_RELOGIN_NOTICE`] when a silent Ans re-login happened first.
 pub fn ans_error_text(e: &AnsError, renewal: Renewal) -> String {
@@ -165,6 +187,25 @@ mod tests {
         );
     }
 
+    #[test]
+    fn brightspace_errors_keep_their_text() {
+        let e = BsError::Forbidden("/d2l/api/le/1.98/1/content/toc (HTTP 403)".into());
+        assert_eq!(
+            bs_error_text(&e, Renewal::Silent),
+            "Brightspace does not show the student /d2l/api/le/1.98/1/content/toc (HTTP 403)"
+        );
+        let changed = BsError::SiteChanged {
+            what: "content",
+            detail: "missing field `Modules`".into(),
+            url: "https://leren.windesheim.nl/d2l/api/le/1.98/1/content/toc".into(),
+        };
+        let text = bs_error_text(&changed, Renewal::None);
+        assert!(
+            text.contains("missing field") && text.contains("cannot read"),
+            "{text}"
+        );
+    }
+
     #[test]
     fn a_notice_is_appended_once() {
         let once = with_notice("failed".into(), Some(ANS_RELOGIN_NOTICE));
diff --git a/crates/wh-mcp/src/lib.rs b/crates/wh-mcp/src/lib.rs
index 9fd544b..b81fbb5 100644
--- a/crates/wh-mcp/src/lib.rs
+++ b/crates/wh-mcp/src/lib.rs
@@ -1,10 +1,13 @@
 //! The MCP server (rmcp, stdio): session tools (`login`, `login_wait`, `login_code`, `status`,
-//! `logout`) and Ans tools (`ans_courses`, `ans_assignments`, `ans_result`, `ans_download`, and
-//! the confirmed writes `ans_upload` and `ans_submit`). Each source has its own tool router; the
-//! server combines them.
+//! `logout`), Ans tools (`ans_courses`, `ans_assignments`, `ans_result`, `ans_download`, and
+//! the confirmed writes `ans_upload` and `ans_submit`) and Brightspace tools (`bs_courses`,
+//! `bs_content`, `bs_assignments`, `bs_grades`, `bs_announcements`, `bs_calendar`,
+//! `bs_download`). Each source has its own tool router; the server combines them.
 
 pub mod ans_output;
 pub mod ans_tools;
+pub mod bs_output;
+pub mod bs_tools;
 pub mod confirm;
 pub mod errors;
 pub mod job;
diff --git a/crates/wh-mcp/src/server.rs b/crates/wh-mcp/src/server.rs
index cebf202..3614e90 100644
--- a/crates/wh-mcp/src/server.rs
+++ b/crates/wh-mcp/src/server.rs
@@ -13,6 +13,7 @@ use serde::{Deserialize, Serialize};
 use tokio::sync::Mutex;
 use wh_ans::AnsClient;
 use wh_auth::AdfsOptions;
+use wh_brightspace::BsClient;
 use wh_session::{SessionError, SourceState};
 
 use crate::confirm::{ConfirmTokens, Notifier};
@@ -40,7 +41,14 @@ browser ended. `ans_upload` and `ans_submit` change Ans: call them only when the
 student confirms in a form, or the result is `confirmation_required` with a `summary`: a \
 confirmation code then appears on the student's screen. Show the summary, ask the student for the \
 code, and call the tool again with the same arguments and the code as `confirm_token`. Never guess \
-or invent a code. Submitting is definitive.";
+or invent a code. Submitting is definitive.
+
+Brightspace (leren.windesheim.nl, course content and dropbox folders): `bs_courses` lists the \
+student's courses, `bs_content` a course's modules and topics (files and links), \
+`bs_assignments` the dropbox folders with due dates, the student's submissions and feedback, \
+`bs_grades` released grades, `bs_announcements` the course news, `bs_calendar` the student's \
+events in a date range, and `bs_download` saves a file by the `download` reference those tools \
+give. Times are local Dutch time.";
 
 pub const NO_ACCOUNT: &str =
     "no Windesheim account is configured; the student runs `windesheim-mcp setup` in a terminal";
@@ -57,11 +65,14 @@ pub struct ServerOptions {
     /// How long `login` keeps a code form (elicitation) open before it returns `code_required`
     /// (then `login_code` takes the code). Clients time out tool calls, so this stays short.
     pub elicit_wait: Duration,
-    /// Where `ans_download` saves files when the call names no directory (default:
+    /// Where `ans_download` and `bs_download` save files when the call names no directory (default:
     /// `<state_dir>/downloads`).
     pub downloads_dir: Option<PathBuf>,
     /// The current local Dutch time (`2026-12-02T09:30`) for assignment phases; tests fix it.
     pub now: fn() -> String,
+    /// The current time in Unix seconds (Brightspace folder phases, late flags, the default
+    /// calendar range); tests fix it.
+    pub unix_now: fn() -> i64,
     /// How long a write tool's confirmation code stays valid.
     pub confirm_ttl: Duration,
     /// Shows a write tool's confirmation code to the student only, when the client has no forms.
@@ -82,6 +93,7 @@ impl Default for ServerOptions {
             elicit_wait: Duration::from_secs(50),
             downloads_dir: None,
             now: wh_ans::when::amsterdam_now,
+            unix_now: wh_http::clock::unix_now,
             confirm_ttl: Duration::from_secs(600),
             confirm_notifier: Notifier::unavailable(),
             config_dir: None,
@@ -94,6 +106,8 @@ pub(crate) struct Inner {
     manager: Result<Arc<Manager>, String>,
     /// The Ans client on the same manager.
     pub(crate) ans: Result<AnsClient<DynStore>, String>,
+    /// The Brightspace client on the same manager.
+    pub(crate) bs: Result<BsClient<DynStore>, String>,
     pub(crate) opts: ServerOptions,
     /// One-time confirmation codes of write previews (`ans_upload`, `ans_submit`).
     pub(crate) confirms: ConfirmTokens,
@@ -160,9 +174,12 @@ impl WhServer {
         let manager = manager.map(Arc::new);
         Self {
             // one router per source, combined
-            tool_router: Self::session_router() + Self::ans_router(),
+            tool_router: Self::session_router() + Self::ans_router() + Self::bs_router(),
             inner: Arc::new(Inner {
                 ans: manager.clone().map(AnsClient::new),
+                bs: manager
+                    .clone()
+                    .map(|m| BsClient::new(m).with_clock(opts.unix_now)),
                 manager,
                 confirms: ConfirmTokens::new(opts.confirm_ttl),
                 opts,
PATCH
```

- [ ] **Step 4: Run the tests**

Run: `cargo test -p wh-mcp`
Expected: unit 28, `ans` 23, `brightspace` 5, `server` 14 passed.

- [ ] **Step 5: Check the workspace**

Run: `cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`
Expected: no warnings; 390 tests pass.

- [ ] **Step 6: Commit**

```bash
git add Cargo.lock crates/wh-mcp
git commit -m "feat(wh-mcp): Brightspace read tools on their own router

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 7: Confirmed write `bs_submit`

`bs_submit(course, folder, path, confirm_token?)` mirrors `ans_upload`: absolute path only, never a file from the server's own state or config dir (`outside_own_dirs`, now `pub(crate)`), preview through `plan_submit`, then `confirmed_write` with `WriteTexts { tool: "bs_submit", site: "Brightspace" }` and `SubmitPlan::fingerprint`. The summary quotes every Brightspace text and says what happens: late, group folder, earlier submissions kept / replaced / only one allowed, the file-type note, and that the student cannot withdraw a submission. Annotations: `destructiveHint = true` (a submission cannot be withdrawn and in an overwrite folder replaces the earlier one), not idempotent.

**Files:**
- Modify: `crates/wh-mcp/src/{bs_tools.rs,bs_output.rs,ans_tools.rs,ans_output.rs,server.rs,lib.rs}`
- Test: `crates/wh-mcp/tests/brightspace.rs`, `crates/wh-mcp/tests/server.rs`; unit test in `bs_output.rs`

**Interfaces:**
- Consumes: `WhServer::confirmed_write`, `writes::{WriteTexts, Written}`, `ans_output::WriteState`; Task 5.
- Produces: tool `bs_submit` with `BsSubmitArgs { course: String, folder: u64, path: String, confirm_token: Option<String> }`; `bs_output::{BsSubmitOutput { state, summary, plan, expires_in_secs, submission, submissions, notice, message }, bs_submit_summary(&SubmitPlan) -> String}`.

- [ ] **Step 1: Write the failing tests**

```bash
git apply --ignore-whitespace <<'PATCH'
diff --git a/crates/wh-mcp/tests/brightspace.rs b/crates/wh-mcp/tests/brightspace.rs
index 32aecac..714a4bd 100644
--- a/crates/wh-mcp/tests/brightspace.rs
+++ b/crates/wh-mcp/tests/brightspace.rs
@@ -9,6 +9,7 @@ use rmcp::model::{CallToolRequestParams, CallToolResult, ContentBlock};
 use rmcp::service::{RoleClient, RunningService};
 use serde_json::{Value, json};
 use wh_auth::Endpoints;
+use wh_mcp::confirm::{ConfirmCode, Notifier};
 use wh_mcp::{DynStore, Manager, ServerOptions, WhServer};
 use wh_session::{MemoryStore, SecretStore, SessionManager, password_key};
 use wiremock::matchers::{method, path};
@@ -76,19 +77,36 @@ fn fixed_unix() -> i64 {
     1_796_200_200
 }
 
-pub fn opts() -> ServerOptions {
-    ServerOptions {
+/// The confirmation codes the server showed the student (instead of desktop notifications).
+type Codes = Arc<std::sync::Mutex<Vec<ConfirmCode>>>;
+
+pub fn opts_codes() -> (ServerOptions, Codes) {
+    let codes = Codes::default();
+    let seen = codes.clone();
+    let opts = ServerOptions {
         notify: false,
         step_wait: Duration::from_secs(5),
         wait: Duration::from_secs(5),
         unix_now: fixed_unix,
+        confirm_notifier: Notifier::new(move |code: &ConfirmCode| {
+            seen.lock().unwrap().push(code.clone());
+            Ok(())
+        }),
         ..ServerOptions::default()
-    }
+    };
+    (opts, codes)
 }
 
 async fn connect(manager: Result<Manager, String>) -> RunningService<RoleClient, ()> {
+    connect_with(manager, opts_codes().0).await
+}
+
+async fn connect_with(
+    manager: Result<Manager, String>,
+    opts: ServerOptions,
+) -> RunningService<RoleClient, ()> {
     let (server_io, client_io) = tokio::io::duplex(256 * 1024);
-    let server = WhServer::new(manager, opts());
+    let server = WhServer::new(manager, opts);
     tokio::spawn(async move {
         let running = server.serve(server_io).await.unwrap();
         let _ = running.waiting().await;
@@ -318,3 +336,119 @@ async fn a_changed_answer_is_a_clear_error() {
     );
     client.cancel().await.unwrap();
 }
+
+/// A folder that takes the submission: empty `times` times, then listing `verslag.pdf`.
+async fn accepting_folder(server: &MockServer, times: u64) {
+    answer(
+        server,
+        &format!("{LE}/dropbox/folders/"),
+        "dropbox_folders.json",
+    )
+    .await;
+    let mine = format!("{LE}/dropbox/folders/179673/submissions/mysubmissions/");
+    Mock::given(method("GET"))
+        .and(path(&mine))
+        .respond_with(json_body("[]".into()))
+        .up_to_n_times(times)
+        .with_priority(1)
+        .mount(server)
+        .await;
+    let after = fixture("mysubmissions_submitted.json", &server.uri())
+        .replace("werkstuk-voorbeeld.pdf", "verslag.pdf")
+        .replace("2000001", "2000009");
+    Mock::given(method("GET"))
+        .and(path(&mine))
+        .respond_with(json_body(after))
+        .mount(server)
+        .await;
+    answer(server, "/d2l/lp/auth/xsrf-tokens", "xsrf_tokens.json").await;
+    Mock::given(method("POST"))
+        .and(path(&mine))
+        .respond_with(ResponseTemplate::new(200))
+        .mount(server)
+        .await;
+}
+
+async fn posts(server: &MockServer) -> usize {
+    server
+        .received_requests()
+        .await
+        .unwrap_or_default()
+        .iter()
+        .filter(|r| r.method.as_str() == "POST")
+        .count()
+}
+
+#[tokio::test]
+async fn without_forms_a_code_on_the_students_screen_confirms_the_submission() {
+    let server = MockServer::start().await;
+    enrolled(&server).await;
+    // empty for two previews and the check before the POST
+    accepting_folder(&server, 3).await;
+    let dir = tempfile::tempdir().unwrap();
+    let work = tempfile::tempdir().unwrap();
+    let file = work.path().join("verslag.pdf");
+    std::fs::write(&file, b"%PDF synthetic").unwrap();
+    let (opts, codes) = opts_codes();
+    let client = connect_with(manager(&server, dir.path()), opts).await;
+    let args = json!({ "course": "202642", "folder": 179673, "path": file.to_string_lossy() });
+
+    let out = structured(&call(&client, "bs_submit", args.clone()).await).clone();
+    assert_eq!(out["state"], "confirmation_required");
+    assert!(
+        out["summary"].as_str().unwrap().contains(
+            r#"to the Brightspace dropbox folder "Insturen - boter-kaas-en-eieren" (id 179673)"#
+        ),
+        "{out}"
+    );
+    assert_eq!(posts(&server).await, 0);
+    let code = {
+        let codes = codes.lock().unwrap();
+        assert_eq!(codes.len(), 1);
+        assert_eq!(codes[0].tool, "bs_submit");
+        codes[0].code.clone()
+    };
+    // the code is never in the result
+    assert!(!out.to_string().contains(&code));
+
+    let mut confirmed = args.clone();
+    confirmed["confirm_token"] = json!(code);
+    let out = structured(&call(&client, "bs_submit", confirmed).await).clone();
+    assert_eq!(out["state"], "done", "{out}");
+    assert_eq!(out["submission"]["id"], 2000009);
+    assert_eq!(
+        out["message"],
+        r#"Submitted "verslag.pdf" to "Insturen - boter-kaas-en-eieren" on Brightspace."#
+    );
+    assert_eq!(posts(&server).await, 1);
+    client.cancel().await.unwrap();
+}
+
+#[tokio::test]
+async fn a_submission_needs_an_absolute_path_outside_the_servers_own_directories() {
+    let server = MockServer::start().await;
+    let dir = tempfile::tempdir().unwrap();
+    let client = connect(manager(&server, dir.path())).await;
+    let text = error_text(
+        &call(
+            &client,
+            "bs_submit",
+            json!({ "course": "202642", "folder": 179673, "path": "verslag.pdf" }),
+        )
+        .await,
+    );
+    assert!(text.contains("absolute path"), "{text}");
+    let own = dir.path().join("session.json");
+    std::fs::write(&own, b"x").unwrap();
+    let text = error_text(
+        &call(
+            &client,
+            "bs_submit",
+            json!({ "course": "202642", "folder": 179673, "path": own.to_string_lossy() }),
+        )
+        .await,
+    );
+    assert!(text.contains("own directory"), "{text}");
+    assert!(server.received_requests().await.unwrap().is_empty());
+    client.cancel().await.unwrap();
+}
diff --git a/crates/wh-mcp/tests/server.rs b/crates/wh-mcp/tests/server.rs
index 04ccb1d..f0a4745 100644
--- a/crates/wh-mcp/tests/server.rs
+++ b/crates/wh-mcp/tests/server.rs
@@ -168,6 +168,11 @@ const TOOLS: &[(&str, Hints)] = &[
         "bs_grades",
         (Some(true), Some(false), Some(true), Some(true)),
     ),
+    // a submission cannot be withdrawn and may replace the earlier one
+    (
+        "bs_submit",
+        (Some(false), Some(true), Some(false), Some(true)),
+    ),
     ("login", (Some(false), Some(false), Some(false), Some(true))),
     (
         "login_code",
PATCH
```

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p wh-mcp --test brightspace --test server`
Expected: the new tests fail at run time: `without_forms_a_code_on_the_students_screen_confirms_the_submission` and `a_submission_needs_an_absolute_path_outside_the_servers_own_directories` with `McpError … "tool not found"`; `lists_every_tool_with_annotations_and_schemas` fails on the tool list.

- [ ] **Step 3: Implement**

```bash
git apply --ignore-whitespace <<'PATCH'
diff --git a/crates/wh-mcp/src/ans_output.rs b/crates/wh-mcp/src/ans_output.rs
index e670d9e..e62ec68 100644
--- a/crates/wh-mcp/src/ans_output.rs
+++ b/crates/wh-mcp/src/ans_output.rs
@@ -127,7 +127,7 @@ pub struct DownloadOutput {
 #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
 #[serde(rename_all = "snake_case")]
 pub enum WriteState {
-    /// Done on Ans.
+    /// Done on the site (Ans or Brightspace).
     Done,
     /// Nothing was done: a confirmation code is on the student's screen. Show `summary`, ask the
     /// student for the code, and call the tool again with the same arguments and the code as
diff --git a/crates/wh-mcp/src/ans_tools.rs b/crates/wh-mcp/src/ans_tools.rs
index 5aa76b1..e70a5b5 100644
--- a/crates/wh-mcp/src/ans_tools.rs
+++ b/crates/wh-mcp/src/ans_tools.rs
@@ -125,7 +125,7 @@ impl WhServer {
 
     /// `Err` when `path` (symlinks resolved) lies in the server's state dir (session, keys,
     /// downloads, page outlines) or config dir: those are never uploaded.
-    fn outside_own_dirs(&self, path: &Path) -> Result<(), String> {
+    pub(crate) fn outside_own_dirs(&self, path: &Path) -> Result<(), String> {
         // a path that does not resolve is reported by the preview
         let Ok(file) = std::fs::canonicalize(path) else {
             return Ok(());
diff --git a/crates/wh-mcp/src/bs_output.rs b/crates/wh-mcp/src/bs_output.rs
index 3cdf22c..42fce0c 100644
--- a/crates/wh-mcp/src/bs_output.rs
+++ b/crates/wh-mcp/src/bs_output.rs
@@ -6,10 +6,10 @@ use schemars::JsonSchema;
 use serde::{Deserialize, Serialize};
 use wh_brightspace::{
     Announcement, Assignment, ContentModule, Course, CourseContent, CourseGrades, Downloaded,
-    Event, Phase, SubmissionState,
+    Event, Phase, SubmissionOut, SubmissionRule, SubmissionState, SubmitPlan,
 };
 
-use crate::ans_output::quoted;
+use crate::ans_output::{WriteState, quoted};
 
 #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
 pub struct BsCoursesOutput {
@@ -199,3 +199,129 @@ pub fn bs_download_message(file: &Downloaded) -> String {
         quoted(&file.path)
     )
 }
+
+#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
+pub struct BsSubmitOutput {
+    pub state: WriteState,
+    /// What the submission does (shown to the student before it happens).
+    pub summary: String,
+    pub plan: SubmitPlan,
+    /// For `confirmation_required`: how long the code on the student's screen stays valid.
+    pub expires_in_secs: Option<u64>,
+    /// For `done`: the new submission.
+    pub submission: Option<SubmissionOut>,
+    /// For `done`: every submission of the student in the folder.
+    pub submissions: Vec<SubmissionOut>,
+    pub notice: Option<String>,
+    pub message: String,
+}
+
+/// The summary the student confirms for a submission.
+pub fn bs_submit_summary(plan: &SubmitPlan) -> String {
+    let mut s = format!(
+        "Submit the file {} ({} bytes) from {} to the Brightspace dropbox folder {} (id {}) in \
+         the course {}.",
+        quoted(&plan.file_name),
+        plan.size_bytes,
+        quoted(&plan.path),
+        quoted(&plan.folder),
+        plan.folder_id,
+        quoted(&plan.course)
+    );
+    if plan.late {
+        s.push_str(&format!(
+            " The due date ({}) has passed: Brightspace marks the submission late.",
+            plan.due_at.as_deref().unwrap_or("?")
+        ));
+    }
+    if plan.group {
+        s.push_str(" This is a group folder: the submission counts for the whole group.");
+    }
+    let earlier: Vec<String> = plan
+        .earlier
+        .iter()
+        .flat_map(|e| e.files.iter().map(|f| quoted(&f.name)))
+        .collect();
+    match (plan.rule, earlier.is_empty()) {
+        (Some(SubmissionRule::Overwrite), false) => s.push_str(&format!(
+            " This replaces the earlier submission ({}).",
+            earlier.join(", ")
+        )),
+        (Some(SubmissionRule::OnlyOne), _) => {
+            s.push_str(" The folder takes only one submission: this is the final one.")
+        }
+        (_, false) => s.push_str(&format!(
+            " Earlier submissions stay ({}).",
+            earlier.join(", ")
+        )),
+        (_, true) => {}
+    }
+    if let Some(note) = &plan.note {
+        s.push(' ');
+        s.push_str(note);
+    }
+    s.push_str(" The student cannot withdraw a submission.");
+    s
+}
+
+#[cfg(test)]
+mod tests {
+    use super::*;
+
+    fn plan(rule: Option<SubmissionRule>, earlier: &[&str]) -> SubmitPlan {
+        SubmitPlan {
+            course_id: 1,
+            course: "BC1".into(),
+            folder_id: 2,
+            folder: "DP0.1".into(),
+            path: "/home/s/verslag.pdf".into(),
+            file_name: "verslag.pdf".into(),
+            size_bytes: 3,
+            modified: "0".into(),
+            file_id: None,
+            due_at: Some("2026-10-30T17:00".into()),
+            late: true,
+            group: false,
+            rule,
+            earlier: earlier
+                .iter()
+                .enumerate()
+                .map(|(i, n)| SubmissionOut {
+                    id: i as u64,
+                    submitted_at: None,
+                    comment: None,
+                    files: vec![wh_brightspace::FileRef {
+                        name: (*n).into(),
+                        size_bytes: None,
+                        download: "x".into(),
+                    }],
+                })
+                .collect(),
+            note: None,
+        }
+    }
+
+    #[test]
+    fn the_summary_says_what_happens_to_earlier_submissions() {
+        let s = bs_submit_summary(&plan(Some(SubmissionRule::Overwrite), &["oud.pdf"]));
+        assert!(s.starts_with(
+            r#"Submit the file "verslag.pdf" (3 bytes) from "/home/s/verslag.pdf" to the Brightspace dropbox folder "DP0.1" (id 2) in the course "BC1"."#
+        ), "{s}");
+        assert!(s.contains("marks the submission late"), "{s}");
+        assert!(
+            s.contains(r#"This replaces the earlier submission ("oud.pdf")."#),
+            "{s}"
+        );
+        let s = bs_submit_summary(&plan(Some(SubmissionRule::KeepAll), &["oud.pdf"]));
+        assert!(
+            s.contains(r#"Earlier submissions stay ("oud.pdf")."#),
+            "{s}"
+        );
+        let s = bs_submit_summary(&plan(Some(SubmissionRule::OnlyOne), &[]));
+        assert!(s.contains("this is the final one"), "{s}");
+        assert!(
+            s.ends_with("The student cannot withdraw a submission."),
+            "{s}"
+        );
+    }
+}
diff --git a/crates/wh-mcp/src/bs_tools.rs b/crates/wh-mcp/src/bs_tools.rs
index c96f413..aa8b5aa 100644
--- a/crates/wh-mcp/src/bs_tools.rs
+++ b/crates/wh-mcp/src/bs_tools.rs
@@ -6,16 +6,24 @@ use std::path::{Path, PathBuf};
 
 use rmcp::handler::server::wrapper::{Json, Parameters};
 use rmcp::model::{CallToolResult, ContentBlock, Resource};
+use rmcp::service::{RequestContext, RoleServer};
 use rmcp::{schemars, tool, tool_router};
 use serde::Deserialize;
 use wh_brightspace::{BsClient, Item};
 
 use crate::DynStore;
+use crate::ans_output::{WriteState, quoted};
 use crate::bs_output::{
     BsAnnouncementsOutput, BsAssignmentsOutput, BsCalendarOutput, BsContentOutput, BsCoursesOutput,
-    BsDownloadOutput, BsGradesOutput, bs_download_message,
+    BsDownloadOutput, BsGradesOutput, BsSubmitOutput, bs_download_message, bs_submit_summary,
 };
 use crate::server::WhServer;
+use crate::writes::{WriteTexts, Written};
+
+const BS_SUBMIT: WriteTexts = WriteTexts {
+    tool: "bs_submit",
+    site: "Brightspace",
+};
 
 #[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
 pub struct BsCoursesArgs {
@@ -68,6 +76,19 @@ pub struct BsDownloadArgs {
     pub dir: Option<String>,
 }
 
+#[derive(Debug, Deserialize, schemars::JsonSchema)]
+pub struct BsSubmitArgs {
+    /// A course id (from `bs_courses`) or part of its name or code (one course).
+    pub course: String,
+    /// The dropbox folder id (`id` from `bs_assignments`).
+    pub folder: u64,
+    /// Absolute path of the local file to submit.
+    pub path: String,
+    /// After a `confirmation_required` result: the confirmation code the student read on their
+    /// screen and gave you. Only the student has it; never guess one.
+    pub confirm_token: Option<String>,
+}
+
 impl WhServer {
     pub(crate) fn bs(&self) -> Result<&BsClient<DynStore>, String> {
         self.inner.bs.as_ref().map_err(Clone::clone)
@@ -266,4 +287,84 @@ impl WhServer {
         result.content.push(ContentBlock::resource_link(link));
         Ok(result)
     }
+
+    #[tool(
+        description = "Hand a local file in to a Brightspace dropbox folder (a submission; the \
+                       student cannot withdraw it, and in some folders it replaces the earlier \
+                       one). Only when the student asks. The student confirms a summary in a \
+                       form; without forms the result is `confirmation_required` and a \
+                       confirmation code appears on the student's screen: show the `summary`, \
+                       ask the student for the code and call again with it as `confirm_token`.",
+        annotations(
+            title = "Submit to a Brightspace folder",
+            read_only_hint = false,
+            destructive_hint = true,
+            idempotent_hint = false,
+            open_world_hint = true
+        )
+    )]
+    async fn bs_submit(
+        &self,
+        Parameters(args): Parameters<BsSubmitArgs>,
+        ctx: RequestContext<RoleServer>,
+    ) -> Result<Json<BsSubmitOutput>, String> {
+        if !Path::new(&args.path).is_absolute() {
+            return Err(format!(
+                "`path` must be an absolute path, not {:?}",
+                args.path
+            ));
+        }
+        self.outside_own_dirs(Path::new(&args.path))?;
+        let bs = self.bs()?;
+        let (plan, notice) = self
+            .answer(
+                bs.plan_submit(&args.course, args.folder, Path::new(&args.path))
+                    .await,
+            )
+            .await?;
+        let summary = bs_submit_summary(&plan);
+        let mut out = BsSubmitOutput {
+            state: WriteState::Cancelled,
+            summary: summary.clone(),
+            plan: plan.clone(),
+            expires_in_secs: None,
+            submission: None,
+            submissions: Vec::new(),
+            notice: None,
+            message: "The student did not confirm; nothing was submitted.".into(),
+        };
+        let (written, notice) = self
+            .confirmed_write(
+                &ctx,
+                BS_SUBMIT,
+                args.confirm_token.as_deref(),
+                &plan.fingerprint(),
+                &summary,
+                notice,
+                || bs.submit(&plan),
+            )
+            .await?;
+        let done = match written {
+            Written::Done(done) => done,
+            Written::Cancelled => return Ok(Json(BsSubmitOutput { notice, ..out })),
+            Written::ConfirmationRequired {
+                expires_in_secs,
+                message,
+            } => {
+                out.state = WriteState::ConfirmationRequired;
+                out.expires_in_secs = Some(expires_in_secs);
+                out.message = message;
+                return Ok(Json(BsSubmitOutput { notice, ..out }));
+            }
+        };
+        out.state = WriteState::Done;
+        out.message = format!(
+            "Submitted {} to {} on Brightspace.",
+            quoted(&plan.file_name),
+            quoted(&plan.folder)
+        );
+        out.submission = Some(done.submission);
+        out.submissions = done.submissions;
+        Ok(Json(BsSubmitOutput { notice, ..out }))
+    }
 }
diff --git a/crates/wh-mcp/src/lib.rs b/crates/wh-mcp/src/lib.rs
index b81fbb5..587ecc1 100644
--- a/crates/wh-mcp/src/lib.rs
+++ b/crates/wh-mcp/src/lib.rs
@@ -2,7 +2,7 @@
 //! `logout`), Ans tools (`ans_courses`, `ans_assignments`, `ans_result`, `ans_download`, and
 //! the confirmed writes `ans_upload` and `ans_submit`) and Brightspace tools (`bs_courses`,
 //! `bs_content`, `bs_assignments`, `bs_grades`, `bs_announcements`, `bs_calendar`,
-//! `bs_download`). Each source has its own tool router; the server combines them.
+//! `bs_download`, and the confirmed write `bs_submit`). Each source has its own tool router; the server combines them.
 
 pub mod ans_output;
 pub mod ans_tools;
diff --git a/crates/wh-mcp/src/server.rs b/crates/wh-mcp/src/server.rs
index 3614e90..95286ee 100644
--- a/crates/wh-mcp/src/server.rs
+++ b/crates/wh-mcp/src/server.rs
@@ -48,7 +48,9 @@ student's courses, `bs_content` a course's modules and topics (files and links),
 `bs_assignments` the dropbox folders with due dates, the student's submissions and feedback, \
 `bs_grades` released grades, `bs_announcements` the course news, `bs_calendar` the student's \
 events in a date range, and `bs_download` saves a file by the `download` reference those tools \
-give. Times are local Dutch time.";
+give. Times are local Dutch time. `bs_submit` hands a local file in to a dropbox folder: call it \
+only when the student asks; it is confirmed like `ans_upload` (a form, or a code on the student's \
+screen) and the student cannot withdraw a submission.";
 
 pub const NO_ACCOUNT: &str =
     "no Windesheim account is configured; the student runs `windesheim-mcp setup` in a terminal";
PATCH
```

- [ ] **Step 4: Run the tests**

Run: `cargo test -p wh-mcp`
Expected: unit 29, `ans` 23, `brightspace` 7, `server` 14 passed.

- [ ] **Step 5: Check the workspace**

Run: `cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`
Expected: no warnings; 393 tests pass.

- [ ] **Step 6: Commit**

```bash
git add crates/wh-mcp
git commit -m "feat(wh-mcp): bs_submit with form confirmation or a one-time confirm_token

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 8: CLI mirror `windesheim-mcp bs …`

Read commands only (spec §6.4): `bs courses [--all]`, `bs content <course> [--path]`, `bs assignments [--course]`, `bs grades [--course]`, `bs announcements [--course] [--since]`, `bs calendar [--from] [--to]`, `bs download <item> [--dir]`, each with `--json` (exactly the tool's structured result). Errors use the MCP texts; Brightspace text in text mode goes through `ans::plain` (no control or bidi characters). Submitting stays MCP-only (it needs the confirmation step). The tests are in `main.rs` next to the 2b ones.

**Files:**
- Create: `crates/windesheim-mcp/src/bs.rs`
- Modify: `crates/windesheim-mcp/Cargo.toml`, `crates/windesheim-mcp/src/{main.rs,ans.rs}`
- Test: `crates/windesheim-mcp/src/main.rs` (`parses_the_bs_subcommands`, `brightspace_text_cannot_steer_the_terminal`)

**Interfaces:**
- Consumes: Tasks 3–6 (`BsClient`, `bs_output`, `errors::bs_error_text`).
- Produces: `BsCommand { Courses, Content, Assignments, Grades, Announcements, Calendar, Download }`; `bs::{render_courses, render_content, render_assignments, render_grades, render_announcements, render_events}`; `ans::{print_json, print_notice}` become `pub(crate)`.

- [ ] **Step 1: Implement (tests included in the same files)**

```bash
git apply --ignore-whitespace <<'PATCH'
diff --git a/crates/windesheim-mcp/Cargo.toml b/crates/windesheim-mcp/Cargo.toml
index 6d45141..f091a77 100644
--- a/crates/windesheim-mcp/Cargo.toml
+++ b/crates/windesheim-mcp/Cargo.toml
@@ -12,6 +12,7 @@ wh-auth.workspace = true
 wh-session.workspace = true
 wh-mcp.workspace = true
 wh-ans.workspace = true
+wh-brightspace.workspace = true
 url.workspace = true
 serde.workspace = true
 tokio.workspace = true
diff --git a/crates/windesheim-mcp/src/ans.rs b/crates/windesheim-mcp/src/ans.rs
index 9730212..aa82ace 100644
--- a/crates/windesheim-mcp/src/ans.rs
+++ b/crates/windesheim-mcp/src/ans.rs
@@ -39,12 +39,12 @@ fn answered<T>(outcome: Outcome<T>) -> Result<(T, Option<String>), String> {
     }
 }
 
-fn print_json(value: &impl serde::Serialize) -> CliResult {
+pub(crate) fn print_json(value: &impl serde::Serialize) -> CliResult {
     println!("{}", serde_json::to_string_pretty(value)?);
     Ok(())
 }
 
-fn print_notice(notice: Option<&str>) {
+pub(crate) fn print_notice(notice: Option<&str>) {
     if let Some(n) = notice {
         eprintln!("{n}");
     }
diff --git a/crates/windesheim-mcp/src/bs.rs b/crates/windesheim-mcp/src/bs.rs
new file mode 100644
index 0000000..2de924c
--- /dev/null
+++ b/crates/windesheim-mcp/src/bs.rs
@@ -0,0 +1,254 @@
+//! `windesheim-mcp bs …`: the Brightspace read tools for scripts (spec §6.4). `--json` prints
+//! exactly the tool's structured result; without it a short text. Submitting stays MCP-only: it
+//! needs the student's confirmation of a summary, which the MCP tool asks for.
+
+use std::path::PathBuf;
+use std::sync::Arc;
+
+use wh_brightspace::{
+    Announcement, Assignment, BsClient, ContentModule, Course, CourseGrades, Event, Item, Outcome,
+};
+use wh_mcp::bs_output::{
+    BsAnnouncementsOutput, BsAssignmentsOutput, BsCalendarOutput, BsContentOutput, BsCoursesOutput,
+    BsDownloadOutput, BsGradesOutput, bs_download_message,
+};
+use wh_mcp::errors::{bs_error_text, renewal_notice, session_error_text};
+use wh_session::{KeyringStore, Paths};
+
+use crate::ans::{plain, print_json, print_notice};
+use crate::commands::{CliResult, manager};
+
+fn client(paths: &Paths) -> Result<BsClient<KeyringStore>, wh_session::SessionError> {
+    Ok(BsClient::new(Arc::new(manager(paths)?)))
+}
+
+/// Brightspace's answer and the re-login notice. Errors become the same text the MCP tools
+/// return, without control characters.
+fn answered<T>(outcome: Outcome<T>) -> Result<(T, Option<String>), String> {
+    match outcome {
+        Err(e) => Err(plain(&session_error_text(&e, false))),
+        Ok(answer) => {
+            let notice = renewal_notice(answer.renewal);
+            match answer.result {
+                Ok(value) => Ok((value, notice)),
+                Err(e) => Err(plain(&bs_error_text(&e, answer.renewal))),
+            }
+        }
+    }
+}
+
+fn or_dash(s: Option<&str>) -> String {
+    plain(s.unwrap_or("-")).replace('T', " ")
+}
+
+pub fn render_courses(courses: &[Course]) -> String {
+    courses
+        .iter()
+        .map(|c| match &c.code {
+            Some(code) => format!("  {:>8}  {} ({})\n", c.id, plain(&c.name), plain(code)),
+            None => format!("  {:>8}  {}\n", c.id, plain(&c.name)),
+        })
+        .collect()
+}
+
+fn render_module(m: &ContentModule, depth: usize, out: &mut String) {
+    let pad = "  ".repeat(depth + 1);
+    out.push_str(&format!("{pad}{}\n", plain(&m.title)));
+    for t in &m.topics {
+        let target = t.download.as_deref().or(t.url.as_deref()).unwrap_or("-");
+        out.push_str(&format!(
+            "{pad}  - [{}] {}  {}\n",
+            plain(&t.kind),
+            plain(&t.title),
+            plain(target)
+        ));
+    }
+    for sub in &m.modules {
+        render_module(sub, depth + 1, out);
+    }
+}
+
+pub fn render_content(out: &BsContentOutput) -> String {
+    let mut s = format!("{}\n", plain(&out.message));
+    for t in &out.content.topics {
+        let target = t.download.as_deref().or(t.url.as_deref()).unwrap_or("-");
+        s.push_str(&format!(
+            "  - [{}] {}  {}\n",
+            plain(&t.kind),
+            plain(&t.title),
+            plain(target)
+        ));
+    }
+    for m in &out.content.modules {
+        render_module(m, 0, &mut s);
+    }
+    s
+}
+
+pub fn render_assignments(assignments: &[Assignment]) -> String {
+    assignments
+        .iter()
+        .map(|a| {
+            let phase = serde_json::to_value(a.phase)
+                .ok()
+                .and_then(|v| v.as_str().map(str::to_owned))
+                .unwrap_or_default();
+            let state = serde_json::to_value(a.state)
+                .ok()
+                .and_then(|v| v.as_str().map(str::to_owned))
+                .unwrap_or_default();
+            format!(
+                "  {phase:<8} {:<16} {:>8}  {}  [{state}]\n",
+                or_dash(a.due_at.as_deref()),
+                a.id,
+                plain(&a.name)
+            )
+        })
+        .collect()
+}
+
+pub fn render_grades(courses: &[CourseGrades]) -> String {
+    let mut s = String::new();
+    for c in courses {
+        s.push_str(&format!("  {}\n", plain(&c.course)));
+        if !c.available {
+            s.push_str("    (no grades in this course)\n");
+        }
+        for g in &c.grades {
+            s.push_str(&format!(
+                "    {}: {}\n",
+                plain(&g.name),
+                or_dash(g.displayed.as_deref())
+            ));
+        }
+    }
+    s
+}
+
+pub fn render_announcements(list: &[Announcement]) -> String {
+    list.iter()
+        .map(|a| {
+            format!(
+                "  {:<16}  {} ({})\n",
+                or_dash(a.published_at.as_deref()),
+                plain(&a.title),
+                plain(&a.course)
+            )
+        })
+        .collect()
+}
+
+pub fn render_events(events: &[Event]) -> String {
+    events
+        .iter()
+        .map(|e| match &e.course {
+            Some(c) => format!(
+                "  {:<16}  {} ({})\n",
+                or_dash(e.starts_at.as_deref()),
+                plain(&e.title),
+                plain(c)
+            ),
+            None => format!(
+                "  {:<16}  {}\n",
+                or_dash(e.starts_at.as_deref()),
+                plain(&e.title)
+            ),
+        })
+        .collect()
+}
+
+pub async fn courses(all: bool, json: bool) -> CliResult {
+    let (courses, notice) = answered(client(&Paths::detect())?.courses(all).await)?;
+    let out = BsCoursesOutput::new(courses, notice);
+    if json {
+        return print_json(&out);
+    }
+    print!("{}", render_courses(&out.courses));
+    print_notice(out.notice.as_deref());
+    Ok(())
+}
+
+pub async fn content(course: String, path: Option<String>, json: bool) -> CliResult {
+    let c = client(&Paths::detect())?;
+    let (content, notice) = answered(c.content(&course, path.as_deref()).await)?;
+    let out = BsContentOutput::new(content, notice);
+    if json {
+        return print_json(&out);
+    }
+    print!("{}", render_content(&out));
+    print_notice(out.notice.as_deref());
+    Ok(())
+}
+
+pub async fn assignments(course: Option<String>, json: bool) -> CliResult {
+    let c = client(&Paths::detect())?;
+    let (list, notice) = answered(c.assignments(course.as_deref()).await)?;
+    let out = BsAssignmentsOutput::new(list, notice);
+    if json {
+        return print_json(&out);
+    }
+    print!("{}", render_assignments(&out.assignments));
+    print_notice(out.notice.as_deref());
+    Ok(())
+}
+
+pub async fn grades(course: Option<String>, json: bool) -> CliResult {
+    let c = client(&Paths::detect())?;
+    let (list, notice) = answered(c.grades(course.as_deref()).await)?;
+    let out = BsGradesOutput::new(list, notice);
+    if json {
+        return print_json(&out);
+    }
+    print!("{}", render_grades(&out.courses));
+    print_notice(out.notice.as_deref());
+    Ok(())
+}
+
+pub async fn announcements(course: Option<String>, since: Option<String>, json: bool) -> CliResult {
+    let c = client(&Paths::detect())?;
+    let (list, notice) = answered(c.announcements(course.as_deref(), since.as_deref()).await)?;
+    let out = BsAnnouncementsOutput::new(list, notice);
+    if json {
+        return print_json(&out);
+    }
+    print!("{}", render_announcements(&out.announcements));
+    print_notice(out.notice.as_deref());
+    Ok(())
+}
+
+pub async fn calendar(from: Option<String>, to: Option<String>, json: bool) -> CliResult {
+    let c = client(&Paths::detect())?;
+    let (events, notice) = answered(c.calendar(from.as_deref(), to.as_deref()).await)?;
+    let out = BsCalendarOutput::new(events, notice);
+    if json {
+        return print_json(&out);
+    }
+    print!("{}", render_events(&out.events));
+    print_notice(out.notice.as_deref());
+    Ok(())
+}
+
+pub async fn download(item: String, dir: Option<PathBuf>, json: bool) -> CliResult {
+    let paths = Paths::detect();
+    let item: Item = item.parse()?;
+    let dir = match dir {
+        Some(d) => std::path::absolute(d)?,
+        None => wh_brightspace::download::default_dir(&paths.state_dir),
+    };
+    let (file, notice) = answered(client(&paths)?.download(item, &dir).await)?;
+    let uri = url::Url::from_file_path(&file.path)
+        .map(|u| u.to_string())
+        .map_err(|()| format!("not an absolute path: {}", file.path))?;
+    let out = BsDownloadOutput {
+        message: bs_download_message(&file),
+        file,
+        uri,
+        notice,
+    };
+    if json {
+        return print_json(&out);
+    }
+    println!("{}", plain(&out.message));
+    print_notice(out.notice.as_deref());
+    Ok(())
+}
diff --git a/crates/windesheim-mcp/src/main.rs b/crates/windesheim-mcp/src/main.rs
index 0bcf68d..2b908a0 100644
--- a/crates/windesheim-mcp/src/main.rs
+++ b/crates/windesheim-mcp/src/main.rs
@@ -1,4 +1,5 @@
 mod ans;
+mod bs;
 mod commands;
 mod terminal;
 
@@ -50,6 +51,81 @@ enum Command {
         #[command(subcommand)]
         command: AnsCommand,
     },
+    /// Brightspace: courses, content, assignments, grades, announcements, calendar and files
+    /// (read only)
+    Bs {
+        #[command(subcommand)]
+        command: BsCommand,
+    },
+}
+
+#[derive(Debug, PartialEq, Eq, Subcommand)]
+enum BsCommand {
+    /// Your courses
+    Courses {
+        /// Also courses that are no longer active
+        #[arg(long)]
+        all: bool,
+        #[arg(long)]
+        json: bool,
+    },
+    /// A course's modules and topics
+    Content {
+        /// A course id or part of its name or code
+        course: String,
+        /// One module: its id, its title, or titles separated by " > "
+        #[arg(long)]
+        path: Option<String>,
+        #[arg(long)]
+        json: bool,
+    },
+    /// Dropbox folders with due dates, your submissions and feedback
+    Assignments {
+        /// A course id or part of its name (default: every active course)
+        #[arg(long)]
+        course: Option<String>,
+        #[arg(long)]
+        json: bool,
+    },
+    /// Your released grades
+    Grades {
+        /// A course id or part of its name (default: every active course)
+        #[arg(long)]
+        course: Option<String>,
+        #[arg(long)]
+        json: bool,
+    },
+    /// Course announcements, newest first
+    Announcements {
+        /// A course id or part of its name (default: every active course)
+        #[arg(long)]
+        course: Option<String>,
+        /// Only those published since this date (2026-11-01)
+        #[arg(long)]
+        since: Option<String>,
+        #[arg(long)]
+        json: bool,
+    },
+    /// Your calendar events (default: today and the next 28 days)
+    Calendar {
+        /// First day (2026-12-02)
+        #[arg(long)]
+        from: Option<String>,
+        /// Last day, inclusive
+        #[arg(long)]
+        to: Option<String>,
+        #[arg(long)]
+        json: bool,
+    },
+    /// Download a file by its `download` reference (from content, assignments or announcements)
+    Download {
+        item: String,
+        /// Directory to save into (default: the downloads dir in the state dir)
+        #[arg(long)]
+        dir: Option<PathBuf>,
+        #[arg(long)]
+        json: bool,
+    },
 }
 
 #[derive(Debug, PartialEq, Eq, Subcommand)]
@@ -143,6 +219,19 @@ fn main() -> ExitCode {
                 AnsCommand::Result { assignment, json } => ans::result(assignment, json).await,
                 AnsCommand::Download { file, dir, json } => ans::download(file, dir, json).await,
             },
+            Some(Command::Bs { command }) => match command {
+                BsCommand::Courses { all, json } => bs::courses(all, json).await,
+                BsCommand::Content { course, path, json } => bs::content(course, path, json).await,
+                BsCommand::Assignments { course, json } => bs::assignments(course, json).await,
+                BsCommand::Grades { course, json } => bs::grades(course, json).await,
+                BsCommand::Announcements {
+                    course,
+                    since,
+                    json,
+                } => bs::announcements(course, since, json).await,
+                BsCommand::Calendar { from, to, json } => bs::calendar(from, to, json).await,
+                BsCommand::Download { item, dir, json } => bs::download(item, dir, json).await,
+            },
         }
     })
 }
@@ -265,6 +354,116 @@ mod tests {
         assert!(Cli::try_parse_from(["windesheim-mcp", "ans", "submit", "1"]).is_err());
     }
 
+    #[test]
+    fn parses_the_bs_subcommands() {
+        let cli = Cli::try_parse_from(["windesheim-mcp", "bs", "courses", "--all"]).unwrap();
+        assert_eq!(
+            cli.command,
+            Some(Command::Bs {
+                command: BsCommand::Courses {
+                    all: true,
+                    json: false
+                }
+            })
+        );
+        let cli = Cli::try_parse_from([
+            "windesheim-mcp",
+            "bs",
+            "content",
+            "202642",
+            "--path",
+            "Week 2",
+            "--json",
+        ])
+        .unwrap();
+        assert_eq!(
+            cli.command,
+            Some(Command::Bs {
+                command: BsCommand::Content {
+                    course: "202642".into(),
+                    path: Some("Week 2".into()),
+                    json: true
+                }
+            })
+        );
+        let cli = Cli::try_parse_from([
+            "windesheim-mcp",
+            "bs",
+            "calendar",
+            "--from",
+            "2026-12-01",
+            "--to",
+            "2026-12-31",
+        ])
+        .unwrap();
+        assert_eq!(
+            cli.command,
+            Some(Command::Bs {
+                command: BsCommand::Calendar {
+                    from: Some("2026-12-01".into()),
+                    to: Some("2026-12-31".into()),
+                    json: false
+                }
+            })
+        );
+        let cli = Cli::try_parse_from(["windesheim-mcp", "bs", "download", "topic/202642/1698579"])
+            .unwrap();
+        assert_eq!(
+            cli.command,
+            Some(Command::Bs {
+                command: BsCommand::Download {
+                    item: "topic/202642/1698579".into(),
+                    dir: None,
+                    json: false
+                }
+            })
+        );
+        // `--course` needs a value
+        assert!(Cli::try_parse_from(["windesheim-mcp", "bs", "assignments", "--course"]).is_err());
+        assert!(Cli::try_parse_from(["windesheim-mcp", "bs", "grades", "--json"]).is_ok());
+        assert!(
+            Cli::try_parse_from([
+                "windesheim-mcp",
+                "bs",
+                "announcements",
+                "--since",
+                "2026-11-01"
+            ])
+            .is_ok()
+        );
+        // no write command: submitting needs the MCP confirmation
+        assert!(Cli::try_parse_from(["windesheim-mcp", "bs", "submit", "1"]).is_err());
+    }
+
+    #[test]
+    fn brightspace_text_cannot_steer_the_terminal() {
+        use wh_brightspace::{Course, Event};
+        let out = bs::render_courses(&[Course {
+            id: 202642,
+            name: "Basis\u{1b}[2J\nICT".into(),
+            code: Some("V.ICTBC1_2627".into()),
+            active: true,
+            can_access: true,
+            last_accessed: None,
+            home_url: None,
+        }]);
+        assert_eq!(out, "    202642  Basis [2J ICT (V.ICTBC1_2627)\n");
+        let out = bs::render_events(&[Event {
+            id: 1,
+            course_id: None,
+            course: None,
+            title: "Inleverpunt\u{202e}".into(),
+            description: None,
+            starts_at: Some("2026-11-06T17:00".into()),
+            ends_at: None,
+            all_day: false,
+            location: None,
+            url: None,
+            link: None,
+        }]);
+        assert_eq!(out, "  2026-11-06 17:00  Inleverpunt \n");
+    }
+
     #[test]
     fn ans_text_cannot_steer_the_terminal() {
         use wh_ans::{AssignmentResult, Course, ResultState, Upload};
PATCH
```

- [ ] **Step 2: Run the tests**

Run: `cargo test -p windesheim-mcp`
Expected: 11 passed (2 new).

- [ ] **Step 3: Check the workspace**

Run: `cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`
Expected: no warnings; 395 tests pass.

- [ ] **Step 4: Commit**

```bash
git add Cargo.lock crates/windesheim-mcp
git commit -m "feat(cli): windesheim-mcp bs courses|content|assignments|grades|announcements|calendar|download (read only)

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 9: Docs and a read-only live test

A manual live test behind `--features live` that runs every read (and downloads one file topic into a temporary directory), the README's Brightspace sections, and the spec: `bs_submit` design and findings in §10, `bs_mark_read` dropped (§1, §5, §10), the read-probe findings, the tool table and `destructiveHint` on `bs_submit` (§2, §5). The live test is not run by the implementer unless the student asks (it reads only, but may renew the Brightspace session silently).

**Files:**
- Create: `crates/wh-brightspace/tests/live.rs`
- Modify: `README.md`, `docs/superpowers/specs/2026-12-01-windesheim-mcp-v2-design.md`

**Interfaces:**
- Consumes: everything above. Produces: no code API.

- [ ] **Step 1: Add the live test**

```bash
git apply --ignore-whitespace <<'PATCH'
diff --git a/crates/wh-brightspace/tests/live.rs b/crates/wh-brightspace/tests/live.rs
new file mode 100644
index 0000000..f579a5f
--- /dev/null
+++ b/crates/wh-brightspace/tests/live.rs
@@ -0,0 +1,82 @@
+//! Real-account read check of every Brightspace read, GET requests only (no submission, nothing
+//! marked). Run by hand after `windesheim-mcp login`:
+//! `cargo test -p wh-brightspace --features live --test live -- --nocapture`
+#![cfg(feature = "live")]
+
+use std::sync::Arc;
+
+use wh_auth::Endpoints;
+use wh_brightspace::{Answer, BsClient, Item};
+use wh_session::{Config, KeyringStore, Paths, SessionManager};
+
+fn client() -> BsClient<KeyringStore> {
+    let paths = Paths::detect();
+    let account = Config::load(&paths)
+        .unwrap()
+        .account()
+        .expect("run `windesheim-mcp setup` first");
+    BsClient::new(Arc::new(SessionManager::new(
+        KeyringStore::default(),
+        &paths.state_dir,
+        Endpoints::default(),
+        account,
+    )))
+}
+
+fn value<T>(what: &str, answer: Answer<T>) -> T {
+    answer.result.unwrap_or_else(|e| panic!("{what}: {e}"))
+}
+
+#[tokio::test]
+async fn every_brightspace_read_works_on_the_real_site() {
+    let c = client();
+    let courses = value("courses", c.courses(false).await.unwrap());
+    assert!(!courses.is_empty(), "no active courses");
+    let course = courses[0].id.to_string();
+    let content = value("content", c.content(&course, None).await.unwrap());
+    println!(
+        "{} course(s); {:?}: {} top module(s)",
+        courses.len(),
+        content.course,
+        content.modules.len()
+    );
+    let assignments = value("assignments", c.assignments(None).await.unwrap());
+    println!(
+        "{} folder(s), {} with a submission",
+        assignments.len(),
+        assignments
+            .iter()
+            .filter(|a| !a.submissions.is_empty())
+            .count()
+    );
+    let grades = value("grades", c.grades(None).await.unwrap());
+    for g in &grades {
+        println!(
+            "grades {:?}: available {} ({})",
+            g.course,
+            g.available,
+            g.grades.len()
+        );
+    }
+    let news = value("announcements", c.announcements(None, None).await.unwrap());
+    println!("{} announcement(s)", news.len());
+    let events = value("calendar", c.calendar(None, None).await.unwrap());
+    println!("{} event(s) in the next 28 days", events.len());
+
+    // one file topic, into a temporary directory
+    fn first_file(m: &[wh_brightspace::ContentModule]) -> Option<String> {
+        m.iter().find_map(|m| {
+            m.topics
+                .iter()
+                .find_map(|t| t.download.clone())
+                .or_else(|| first_file(&m.modules))
+        })
+    }
+    if let Some(item) = first_file(&content.modules) {
+        let dir = tempfile::tempdir().unwrap();
+        let item: Item = item.parse().unwrap();
+        let file = value("download", c.download(item, dir.path()).await.unwrap());
+        println!("downloaded {:?}: {} bytes", file.file_name, file.size_bytes);
+        assert!(file.size_bytes > 0);
+    }
+}
PATCH
```

- [ ] **Step 2: Update README and spec**

```bash
git apply --ignore-whitespace <<'PATCH'
diff --git a/README.md b/README.md
index b9ab97a..a1e90fe 100644
--- a/README.md
+++ b/README.md
@@ -3,8 +3,8 @@
 Rust rewrite of windesheim-mcp: a browser-free MCP server that gives AI agents access to your own Windesheim
 data on Ans, Brightspace and mijn.windesheim.nl.
 
-Status: phase 2b (login with every 2FA variant, session, CLI, MCP server with session and Ans
-tools). Not ready for use yet; the Python version is tagged `v1`.
+Status: phase 3 (login with every 2FA variant, session, CLI, MCP server with session, Ans and
+Brightspace tools). Not ready for use yet; the Python version is tagged `v1`.
 
 Design: [docs/superpowers/specs/2026-12-01-windesheim-mcp-v2-design.md](docs/superpowers/specs/2026-12-01-windesheim-mcp-v2-design.md)
 
@@ -38,7 +38,9 @@ or in a JSON client config:
 Tools: `login`, `login_wait`, `login_code`, `status`, `logout`; Ans: `ans_courses`,
 `ans_assignments`, `ans_result`, `ans_download`, and the confirmed writes `ans_upload` and
 `ans_submit` (the student confirms a summary in a form, or, without form support, reads a
-confirmation code from a desktop notification and gives it to the agent as `confirm_token`).
+confirmation code from a desktop notification and gives it to the agent as `confirm_token`);
+Brightspace: `bs_courses`, `bs_content`, `bs_assignments`, `bs_grades`, `bs_announcements`,
+`bs_calendar`, `bs_download`, and the confirmed write `bs_submit` (a dropbox submission).
 
 ### Ans from the command line
 
@@ -50,14 +52,28 @@ confirmation code from a desktop notification and gives it to the agent as `conf
 `--json` prints the same JSON as the MCP tool. Uploading and submitting are MCP-only (they need the
 confirmation step).
 
+### Brightspace from the command line
+
+    cargo run -p windesheim-mcp -- bs courses
+    cargo run -p windesheim-mcp -- bs content 202642 --path "Casusinformatie"
+    cargo run -p windesheim-mcp -- bs assignments --json
+    cargo run -p windesheim-mcp -- bs grades
+    cargo run -p windesheim-mcp -- bs announcements --since 2026-11-01
+    cargo run -p windesheim-mcp -- bs calendar --from 2026-12-01 --to 2026-12-31
+    cargo run -p windesheim-mcp -- bs download topic/202642/1698579 --dir ~/Downloads
+
+Files are named by the `download` reference the other commands print. Submitting is MCP-only.
+
 ### Live tests
 
 Read-only, need a prior login:
 
     cargo test -p wh-session --features live --test live -- --nocapture
     cargo test -p wh-ans --features live --test live -- --nocapture
+    cargo test -p wh-brightspace --features live --test live -- --nocapture
 
-No automated test ever sends a write request to Ans; uploads and submits are tested against
-a mock server only; they are verified on the student's first real use, always behind a confirmation.
+No automated test ever sends a write request to Ans or Brightspace; uploads and submits are tested
+against a mock server only; they are verified on the student's first real use, always behind a
+confirmation.
 
 Unofficial student project. Not affiliated with or endorsed by Windesheim, Ans or D2L.
diff --git a/docs/superpowers/specs/2026-12-01-windesheim-mcp-v2-design.md b/docs/superpowers/specs/2026-12-01-windesheim-mcp-v2-design.md
index ca51a5d..a3a577d 100644
--- a/docs/superpowers/specs/2026-12-01-windesheim-mcp-v2-design.md
+++ b/docs/superpowers/specs/2026-12-01-windesheim-mcp-v2-design.md
@@ -24,7 +24,7 @@ mijn.windesheim.nl, plus a small set of confirmed write actions.
 | Language | Rust (edition 2024), single static binary per OS |
 | Browser | None. Everything over HTTP (verified in a spike, §3) |
 | Sources | Ans, Brightspace, mijn.windesheim.nl. **Outlook excluded** (§3.5) |
-| Write actions | Ans upload + submit, Brightspace submit, mark announcements read; all confirmed |
+| Write actions | Ans upload + submit, Brightspace submit; all confirmed (mark announcements read: dropped, §10) |
 | UI screens (MCP Apps) | Removed. Text + structured JSON only |
 | Personal vault sync | Not in the server. Scripts use the CLI mirror (§6.4) |
 | Multiple AI clients | Shared encrypted session on disk with a file lock; no daemon |
@@ -34,7 +34,7 @@ mijn.windesheim.nl, plus a small set of confirmed write actions.
 
 ### Non-goals
 
-Other schools; Outlook/mail; Teams; any action that changes data other than the four confirmed write actions; a GUI.
+Other schools; Outlook/mail; Teams; any action that changes data other than the confirmed write actions; a GUI.
 
 ## 2. Standards and dependencies
 
@@ -46,7 +46,7 @@ Features used:
 
 | Feature | Use |
 |---|---|
-| Tool annotations | `readOnlyHint` on all reads; `destructiveHint` on `ans_submit`; `idempotentHint` where true |
+| Tool annotations | `readOnlyHint` on all reads; `destructiveHint` on `ans_submit` and `bs_submit`; `idempotentHint` where true |
 | `outputSchema` + `structuredContent` (`Json<T>`) | Every tool returns typed JSON plus a short text summary |
 | Elicitation (form mode) | Confirmation of write actions; entering a 6-digit 2FA code |
 | Tasks extension | `login` (waits for Authenticator), large downloads, building the search index |
@@ -175,9 +175,9 @@ Read-only unless marked ✍️ (requires confirmation).
 | | `ans_download(file)` | Returns path or resource link |
 | | ✍️ `ans_upload(assignment, path)` | |
 | | ✍️ `ans_submit(assignment)` | `destructiveHint` |
-| Brightspace | `bs_courses`, `bs_content(course, path?)`, `bs_download(item)` | |
-| | `bs_assignments(course?)`, `bs_grades(course?)`, `bs_announcements(course?, unread?)`, `bs_calendar(from?, to?)` | |
-| | ✍️ `bs_submit(assignment, path)`, ✍️ `bs_mark_read(announcement)` | |
+| Brightspace | `bs_courses(all?)`, `bs_content(course, path?)`, `bs_download(item, dir?)` | `item`: the `download` reference the read tools give |
+| | `bs_assignments(course?)`, `bs_grades(course?)`, `bs_announcements(course?, since?)`, `bs_calendar(from?, to?)` | No read state in Valence, so `since` instead of `unread` |
+| | ✍️ `bs_submit(course, folder, path)` | `destructiveHint`: a student cannot withdraw a submission |
 | mijn | `study_progress`, `official_results`, `mijn_news` | `mijn_news` = news + announcements + personal messages |
 | Prompts | `weekplanning`, `feedback_samenvatting` | |
 
@@ -331,7 +331,19 @@ Each phase gets its own implementation plan.
   Ans-only content); write confirmation without a form uses a code on the student's screen only, and refuses
   when no notification can be shown.
 
-- `bs_submit`: confirm the Valence dropbox submission endpoint works with session cookies (needs XSRF token?).
+- `bs_submit` (phase 3 plan, 2026-12-02, designed from the Valence reference; never run live): `POST
+  /d2l/api/le/1.98/{ou}/dropbox/folders/{folder}/submissions/mysubmissions/` as `multipart/mixed` (a JSON
+  `RichText` part, then the file part with `name=""`), with the session's cookies and `X-Csrf-Token`
+  from `GET /d2l/lp/auth/xsrf-tokens` (`referrerToken`; undocumented, what Brightspace's own pages use
+  for calls other than GET). Runs once under the session lock; refused before the POST when the folder
+  is not open (availability dates), takes no files, allows one submission and has one, or limits file
+  types the file does not match; 400/403/404/405/413 on the POST are refusals (nothing created), any
+  other failure from the POST on is "unconfirmed" (check `bs_assignments`). Whether the XSRF header is
+  needed, and accepted in this form, is verified on the student's first real use.
+- `bs_mark_read` dropped (2026-12-02): Valence has no read or unread state for news items. It has
+  `POST …/news/{id}/dismiss` and `…/restore` (hide an item from the student's list), which is not
+  "read"; a `bs_dismiss` tool can be added if the author wants it. `bs_announcements` takes `since` instead
+  of `unread`.
 - `sources` enum values for `schedule` and which personal-message query arguments are required (`userMessages`
   needs `windesheimId`).
 - Exact ADFS SSO lifetime: full login at 2026-12-01 21:52; re-check `windesheim-mcp status` after several hours
@@ -348,6 +360,17 @@ Each phase gets its own implementation plan.
   kept on purpose, 2026-07-28 clients use `login_code` (§6.3.1); one Entra 2FA round per login (§6.3). Open: an
   MRTR (`InputRequiredResult`) code prompt for 2026-07-28 clients once clients support it.
 
+- Phase 3 read probe (2026-12-02, 24 GET requests, no login, no write): the enrollments list has 3 org
+  units: the organization (type 1), one course offering (type 3, "Basisconcepten ICT 1 (26/27)") and the
+  class group (type 4). So `orgUnitTypeId=3` is right: the student has one course (the whole first
+  year). `myGradeValues` in that course and `lp/courses/{id}` answer 403 with the text body
+  `Forbidden` while `whoami` works; `outypes` answers 403 JSON "Not Authorized". A 403 is therefore
+  checked against `whoami` before it counts as a lost session. A file topic answers 200 directly with
+  `Content-Disposition` (no redirect, also for `text/html` files), so downloads send the request with
+  the cookies under the lock and stream the body after it. The server supports `lp` ≤ 1.64 and `le` ≤
+  1.100; `le` 1.98 adds a folder's `SubmissionsRule` (spelled with an `s`, value 2 = keep all in every
+  folder); content, calendar and submissions are the same at 1.92 and 1.98. News was empty, folders have
+  no availability dates, `AllowableFileType` 0. Fixtures: `crates/wh-brightspace/tests/fixtures/`.
 - Read probe with the v2 session (2026-12-01, GET/GraphQL only), findings for phases 2–4:
   - Ans: assignments, `/my/results`, `/my/schedule`, `/results/{id}` with grading pages and files, and
     `/uploads/{id}/download` all work over HTTP.
PATCH
```

- [ ] **Step 3: Run the tests**

Run: `cargo clippy -p wh-brightspace --all-targets --features live -- -D warnings`
Expected: no warnings (the live test compiles; do not run it).

- [ ] **Step 4: Check the workspace**

Run: `cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`
Expected: no warnings; 395 tests pass.

- [ ] **Step 5: Commit**

```bash
git add README.md docs crates/wh-brightspace
git commit -m "docs: phase 3 findings, Brightspace CLI; read-only live test for Brightspace

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 10: Guarded live verification (manual; needs the student's explicit consent)

Nothing in this task runs automatically, and no step may be done without the consent it names. The goal is to see the read tools work against the real Brightspace and, only if the student allows it on a folder where an extra submission is harmless, one submission. A submission cannot be withdrawn by the student and is visible to the teacher.

**Files:**
- Modify: `docs/superpowers/specs/2026-12-01-windesheim-mcp-v2-design.md` (§10 entry with the outcome); `.superpowers/sdd/progress.md` (not committed)
- Only if a live run fails: a wiremock test that reproduces Brightspace's answer plus the fix, in the crate where it belongs (same TDD steps as above)

- [ ] **Step 1: Ask before anything live.** Tell the student what will happen and get a yes for each part separately:
  1. read-only checks (may renew the Brightspace session silently over ADFS SSO; no 2FA);
  2. one test submission: they name a folder where an extra submission is harmless (a practice folder, or one a teacher agrees to); a graded folder is never used for testing. Without a yes, skip Steps 4–5 and record "bs_submit not verified live" in Step 6.

- [ ] **Step 2: Read-only** (after `windesheim-mcp status` shows `brightspace active` or `renews automatically`; never start a login for this):

Run: `cargo test -p wh-brightspace --features live --test live -- --nocapture`
Expected: passes; prints the courses, top modules, folders, grade availability per course, announcements and events, and one downloaded file.

Run: `cargo run -q -p windesheim-mcp -- bs assignments --json`
Expected: the folders, submissions and feedback the student sees in the browser (the student compares).

- [ ] **Step 3: Dry run.** In an MCP client with the server built from this branch, call `bs_submit` with the agreed folder and a small test file (`printf '%%PDF-1.4 test' > /tmp/wh-test.pdf`); **decline** the form, or do not pass the code back.
Expected: `cancelled` or `confirmation_required` with a correct `summary` (course, folder, file, what happens to earlier submissions); the browser shows no new submission.

- [ ] **Step 4: One test submission (consent 2 only).** Call `bs_submit` again and confirm.
Expected: `state: done`, `submission.files[0].name` = the test file; the browser shows it. If it fails: note the error text. A `Refused` with HTTP 403 most likely means the XSRF header is not accepted in this form (look at the request Brightspace's own submit page sends, with the student, in their browser's network tab: header name and token source); an `Unconfirmed` means check the folder in the browser before anything else. Do not retry blindly: write a wiremock test that reproduces Brightspace's answer, fix, and ask the student again before one more try.

- [ ] **Step 5: Re-read.** `bs_assignments` for that course lists the new submission with `submitted_at` and the file's `download` reference; `bs_download` of it returns the same bytes.

- [ ] **Step 6: Record and commit.** Add a §10 entry: date, which steps ran, their outcome (including whether `X-Csrf-Token` was needed), and anything still unverified. Then:

```bash
git add docs
git commit -m "docs(spec): phase 3 live verification of the Brightspace tools

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

## Coverage check (scope and spec)

| Item | Where |
|---|---|
| Crate `wh-brightspace`, typed Valence models, tolerant of extra fields, strict on relied-on ones | Task 2 (`valence.rs`; `a_changed_answer_is_a_parse_error`) |
| Client on `with_session`; paging via `PagedResultSet` bookmark and `ObjectListPage` | Task 3 (`paged`, `object_pages`; tests for a second page, a missing bookmark, a foreign `Next`) |
| Course discovery: right org unit type, active/accessible filter, `all` | Live finding (type 3) and Task 3 (`courses(all)`, `pick`) |
| Content tree (`content/toc`), topic file download, links as links | Tasks 2–4 (`ContentTopic.url`/`download`, `select` for `path`) |
| Assignments: folders with due dates, my submissions, feedback/score | Tasks 2–3 (`Assignment`, `SubmissionOut`, `FeedbackOut`) |
| Grades; 403/404 → "no grades available" | Task 3 (`available: false`, whoami check), Task 6 message |
| Announcements with attachments as downloadable | Tasks 2–3 (`Announcement.attachments[].download`), Task 4 |
| Calendar: my events across courses, date range | Task 3 (`calendar(from, to)`, batches of 20) |
| `bs_submit` via `confirmed_write` + `with_session_once`, honest Unconfirmed, refusals (closed, not allowed, file type), wiremock only | Tasks 5, 7; size: Valence exposes no folder size limit (Brightspace's own 413 is a refusal) |
| XSRF token for cookie-session writes | Task 5 (`/d2l/lp/auth/xsrf-tokens` → `X-Csrf-Token`), unverified live (Task 10) |
| `bs_mark_read` only if a real endpoint exists | Dropped: no read state in Valence (only dismiss/restore); spec updated in Task 9 |
| `bs_submit` destructive? | `destructiveHint = true`: the student cannot withdraw a submission; overwrite folders replace the earlier one (Task 7) |
| Own router, structured outputs, annotations, renewal notices, shared error text, table-driven annotation test | Tasks 6–7 |
| Downloads: reuse `wh-http::files` (safe names, part files, publish); lock-free streaming; cookies vs. Ans' redirect | Task 4 (cookies needed: request under the lock, body outside; cookie-less only for another host) |
| Shared infrastructure, no duplicates | Task 1 (clock, `LocalFile`/`open_unchanged`, `progress_reader`); `outside_own_dirs` and `confirmed_write` reused |
| CLI mirror `bs courses|content|assignments|grades|announcements|calendar|download [--json]` | Task 8 |
| Read-only live test behind `--features live`; README + spec §10 | Task 9 |
| Anonymised fixtures + README | committed with this plan |

## Out of scope for this plan (follow-ups)

- `bs_dismiss` (hide an announcement, `POST …/news/{id}/dismiss`, reversible with `restore`): only if the student wants it (spec §10).
- A comment with a submission (the JSON part carries an empty `RichText`); `SubmissionType` 1 (text submissions).
- Rubric assessment details in feedback (`rubrics` is only a count), the final calculated grade (`grades/final/values/myGradeValue`), the content Overview and its attachment, linked files inside HTML topics (v1 `download_linked_file`), quizzes and discussions.
- `windesheim://bs/...` resources read on demand (spec §2) and MCP Tasks for large downloads: downloads stream within the tool call (one-hour request timeout, 60 s idle).
- `deadlines` and `whats_new` (phase 5) on top of `assignments`, `calendar` and `announcements`.
