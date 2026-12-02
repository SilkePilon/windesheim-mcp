# Phase 4+5 — mijn.windesheim and cross-source tools Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Read the student's mijn.windesheim.nl data over its GraphQL API with the shared session's Entra token (timetable, study progress, official Osiris results, news, announcements and personal messages) and expose it as the MCP tools `schedule`, `study_progress`, `official_results`, `mijn_news` and the CLI mirror `windesheim-mcp mijn schedule|progress|results|news` (phase 4); then add the cross-source tools `deadlines`, `whats_new` and `search`, the prompts `weekplanning` and `feedback_samenvatting`, and the CLI mirror `windesheim-mcp deadlines|whats-new|search` (phase 5).

**Architecture:** Phase 4 adds the crate `wh-mijn`. Its GraphQL documents are constants (`graphql.rs`), sent as `{query, variables}` with `Authorization: Bearer <mijn token>`, `X-App-Version: 3.0.0` and `Origin: https://mijn.windesheim.nl` to `Endpoints::mijn_api` (new; the API has its own host). The envelope check (`graphql::decode`) turns `extensions.code` `AUTHORIZATION` into `MijnError::NotAuthorized`, an answer with only `extensions.whError` "Je applicatie is verouderd" into `MijnError::Outdated`, every other GraphQL error into `MijnError::Graphql { code, message }` (Windesheim's own `whError` text when there is one), and a missing field into `SiteChanged`. Wire structs (camelCase, required where relied on) become the tools' snake_case models by pure functions (`parse.rs`). `MijnClient` runs each public read in one `SessionManager::with_session(Source::Mijn, …)` closure: the manager hands over a valid token (refresh token, else silent Entra SSO; never 2FA), an HTTP 401 is `SessionError::SignedOut` (one silent renewal and retry), and the student's `windesheimId` (from `me`) is remembered by the client, because the WOS queries need it (role `Student_WOS`: `studyProgressWOS` → `courseResults(isatCode)` → `testResults(isatCode, courseId)`, plus `latestTestResults`; `testResultsOrw`/`studyPlan` answer `AUTHORIZATION`). Phase 5 adds the crate `wh-core`: one normalised `Item` (`source`, `kind`, `course`, `title`, `at` local text + `at_unix`, `starts_at`, `detail`, `reference`, `url`, `also`), pure conversions from every source's models, merging (`merge.rs`: sorted by `at_unix`; the same deadline in two sources = same minute and one title within the other as whole words, ≥ 4 characters → one item with `also`; a Brightspace calendar event that links to a listed dropbox folder is dropped), `SourceRun`/`Failure` (each read of an aggregated call succeeds or fails on its own; `record` never turns a source failure into a failed call), the `whats_new` markers (`<state_dir>/whats_new.json`: per-source "last seen" Unix time and the listed Ans assignment and Brightspace folder ids) and the search index (`<state_dir>/search-index.json`, titles and file names only, rebuilt per source after 30 minutes). `Core` takes the three source clients (the server's own, so the `windesheimId` cache and the session manager are shared). In `wh-mcp` the mijn tools get `mijn_router`, the cross-source tools `core_router`, and the prompts a `PromptRouter` (`#[prompt_router]` + `#[prompt_handler]`, `enable_prompts()`); `core_output::reports` turns runs into `sources: [{source, part, state: ok|error|login_required, message}]` with the same error texts as the source tools (`session_error_text`, `ans_error_text`, `bs_error_text`, new `mijn_error_text`).

**Tech Stack:** Rust 2024, tokio 1.54, rmcp 3.12 (tools + prompts), reqwest 0.13 (existing features, `json` for the GraphQL body), serde/serde_json, schemars 1.2, scraper 0.29 (via `wh_http::text_of` for announcement HTML), unicode-normalization 0.1 (accent folding in search), wiremock 0.6. No new external dependencies.

Spec: `docs/superpowers/specs/2026-12-01-windesheim-mcp-v2-design.md` (§2 caching, §3.4 mijn findings, §4 crates `wh-mijn`/`wh-core`, §5 tools and prompts, §6.3 re-auth ladder, §6.4 CLI mirror, §7 errors and tests, §10 read-probe findings). Phase 3 plan (style, shared infrastructure): `docs/superpowers/plans/2026-12-02-phase3-brightspace.md`. Fixtures: `crates/wh-mijn/tests/fixtures/README.md` (committed with this plan). Cross-source tests reuse the committed Ans and Brightspace fixtures.

## How this plan was verified

Every task below was implemented in a scratch clone of branch `v2`, in order, exactly as written here, on top of the commit that adds this plan and the anonymised fixtures (its parent is `865f654`), with a separate `CARGO_TARGET_DIR`. After each task `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace` passed (rustc 1.99.1); `cargo clippy -p wh-mijn --all-targets --features live -- -D warnings` passed after Task 4 and `cargo clippy -p wh-core --all-targets --features live -- -D warnings` after Task 9. The test counts in the "Expected" lines are the real workspace totals (431 before this plan). The patches are `git diff`s between those task commits (without `Cargo.lock`, which cargo updates); each task's test files form the "failing tests" patch, the rest the implementation patch. Replaying all patches in order with `git apply --ignore-whitespace` on a clean checkout of the plan commit reproduces the final tree exactly (checked), and each "see them fail" step was run by applying only that step's test patch (the expected errors are the real first errors).

Live input (2026-12-02, with the stored v2 session, **GraphQL queries only**, no mutation, no login, no 2FA): 25 POST requests to `https://graph-windesheim.azurewebsites.net/api/graphql` through a temporary cargo example on `SessionManager::with_session(Source::Mijn, …)` (removed afterwards, never committed); the stored access token had expired, so `with_session` renewed it once with the stored refresh token (Entra token endpoint, no login page). Requests: 1 introspection query (full schema), `me`, `profile` (with and without `windesheimId`), `schedule` (twice with conflicting `lecturers` fields, twice with aliases: 2 weeks without `sources`, 2 months with `sources: All`), `studyProgressWOS`, `latestTestResults`, `courseResults` (without and with `isatCode`), `testResults` (without, with `isatCode`, with `isatCode` + `courseId`), `results` (twice), `news(numberOfItems: 5)`, `announcements(first: 5)`, `userMessages` (with and without `windesheimId`), `testResultsOrw(first: 1)`, `me` without `X-App-Version`, `me` with an invalid bearer token, `{ nope }`. Raw answers stay in `.superpowers/sdd/mijn-pages/` (git-ignored). Findings that shaped the design:

- **Errors.** GraphQL errors come with HTTP 200: `errors[0].extensions.code` (`AUTHORIZATION`, `ARGUMENT_NULL`, `FIELDS_ON_CORRECT_TYPE`, `OVERLAPPING_FIELDS_CAN_BE_MERGED`) plus `extensions.whError` (Windesheim's Dutch text, "Er is een onverwachte fout opgetreden." for most). Without `X-App-Version` the answer has neither `data` nor `errors`, only `whError` "Je applicatie is verouderd …". An invalid token answers HTTP 401 with an empty body.
- **Arguments.** `profile`, `userMessages`, `courseResults` and `testResults` answer `ARGUMENT_NULL` without `windesheimId`; `courseResults` also needs `isatCode` (`30020`, from `studyProgressWOS`), `testResults` also `courseId` (a course result's `id`, `V.ICTBC1`). `testResultsOrw` answers `AUTHORIZATION` (role `Student_WOS`). `results(windesheimId)` (a union of OOAPI result types) answered `[]`: not used.
- **Timetable.** `schedule` is a union (`EducationalActivity`, `TestActivity`, `OrwEducationalActivity`, `StudentCounsellingActivity`, `HolidayActivity`, `DomainWideActivity`); `lecturers` is `[String]!` on two members and `[Lecturer!]!` on the others, so the query aliases them (`lecturerNames`, `lecturerRefs`). Without `sources` only `USER_SETTINGS` lessons came back (15 in two weeks); `sources: All` added `HOLIDAY` entries (44 in Dec–Jan: 32 lessons, 12 holiday days). Times end in `Z` and are read as UTC (lessons from 08:30 local time); `activityDate` is the day at `00:00:00Z`. Lesson titles end in ` , .` (cleaned).
- **Data of this student.** One study (`B ICT`, 0 of 240 ECTS, propaedeutic 0 of 60), one course result without a grade, no test results, no latest results, no personal messages: `test_results.json`, `latest_test_results.json`, `user_messages.json` and the test/counselling/ORW timetable entries are synthetic from the schema. News: 5 items (titles, leads, SharePoint URLs, empty `content`); announcements: `totalCount` 10, HTML content, cursor paging.

Compile-verified API decisions:

- **Error shape** as in phases 2b/3: closures return `Step<T> = Result<Result<T, MijnError>, SessionError>`, `mijn_try!` (= `wh_session::step_try!`) is `?` for the inner result, callers get `Answer { result, renewal }`. `MijnError` implements `wh_mcp::errors::SourceError`, so `WhServer::answer` works unchanged.
- **One lock per tool call** for every mijn tool (`me` included in the same closure when the id is not known yet). `official_results` = `me` (first time) + `studyProgressWOS` + one `courseResults` per study + one `testResults` per course + `latestTestResults`, in one closure.
- **Shared date helpers.** Brightspace's private `day_number`/`local_midnight` move to `wh_http::clock` (Task 2) and serve Brightspace, mijn and `wh-core`.
- **Aggregated tools never fail on a source.** `wh_core::run::record` turns an `Outcome` into `Option<T>` plus a `SourceRun { source, part, renewal, failure }`; only an invalid argument fails `deadlines`/`whats_new`/`search` (`Err(String)` → `isError`).
- **Lock budget (measured from the code, no fan-out).** Each read takes the global session lock once, one after the other (the lock serialises them anyway). `deadlines`: Ans `find_assignments(None)` (1 + one per Ans course; this student: 2), Brightspace folders (1) and calendar (1) → 4. `whats_new`: Ans feed (1) + assignments (2), Brightspace announcements (1) + folders (1), mijn official results (1) + news (1) → 7. `search` with a stale index: Ans assignments (2), Brightspace courses (1) + content per course (1) + folders (1) + announcements (1), mijn news (1) → 7; with a fresh index 0. The Ans assignment list and the Brightspace folder list are kept for 120 s in the process (`MEMO_SECS`), so `deadlines` then `whats_new` (or the `weekplanning` flow) read them once.
- **Prompts.** `#[prompt_router(vis = "pub(crate)")]` (the `router` option takes a string in 3.12, so the default name `prompt_router` is used), `#[prompt_handler(router = self.prompt_router)]` next to `#[tool_handler]`, and `.enable_prompts()` in the explicit `get_info`. Prompt functions return `Result<Vec<PromptMessage>, ErrorData>` (`invalid_params` for a bad `week`). They read nothing: they name the tools and dates.
- **Clock in tests.** `MijnClient::with_clock`, `Core::with_clock`; `ServerOptions::now` (from phase 3) drives all of them.
- **wiremock matching.** GraphQL requests are matched by `body_string_contains("query <Name>")`; `query Me {` (with the brace), because `query Me` also matches `query Messages`.

Not verified: the time zone of mijn's timetable times (read as UTC because they end in `Z`; not compared with what mijn.windesheim.nl shows); the shape of non-empty `testResults`, `latestTestResults` and `userMessages` and of the `TestActivity`, `OrwEducationalActivity`, `StudentCounsellingActivity` and `DomainWideActivity` timetable entries (synthetic fixtures from the schema; the queries were run, but returned none); the `after` cursor of `announcements` against the live API (one page was read; paging is from the `pageInfo` the API returns); how many `numberOfItems` `news` accepts (20 is used; 5 was read); how a lost Entra session looks in the GraphQL API besides 401 (an expired token is renewed before the request); whether `X-App-Version` 3.0.0 keeps working (an `Outdated` error says to update); the dedupe rule on real data (the fixtures have no Ans/Brightspace pair with the same minute and a contained title; the calendar fixture's events link to content topics, not folders); concurrent `whats_new` in two processes (last writer wins); the prompts in a real client. MSRV 1.89 (no 1.89 toolchain installed).

## Global Constraints

- Work in the worktree `~/.local/share/windesheim-mcp-v2` (branch `v2`). **Never** switch branches in `~/.local/share/windesheim-mcp`: the author's running v1 server uses that checkout (read it for reference only).
- Edition 2024, `rust-version = "1.89"`, workspace lints: `unsafe_code = "forbid"`, clippy `all = warn`; CI runs `clippy -D warnings`.
- No browser, no Playwright, no Python in this branch.
- Never log or print passwords, cookies, tokens or SAML payloads. The mijn access token is only sent as the `Authorization` header; `TokenSet`'s `Debug` stays redacted.
- Browser User-Agent string: `Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0`.
- Keychain service name: `windesheim-mcp-v2`. Account format: `s1234567@student.windesheim.nl`.
- Code, comments, CLI output, tool descriptions, commit messages in English. End every commit message with the `Co-Authored-By:` trailer naming the model that actually wrote the commit (as your harness specifies; the plan's examples show `Claude Opus 5.5`).
- Edition 2024 makes `std::env::set_var` unsafe: tests must not mutate environment variables.
- rmcp 3.12 with features `server`, `macros`, `schemars`, `elicitation`, `transport-io` (workspace dependency); `wh-mcp`'s dev-dependency adds `client`. schemars 1.2. Tool results are `Json<T>` (outputSchema + structuredContent); tool-level failures are `Err(String)` (→ `isError: true`), never protocol errors.
- `serve`: stdout belongs to the stdio transport. No `println!`/`print!` in `wh-mcp`, `wh-mijn`, `wh-core` or on any path `serve` reaches.
- Elicitation is optional: every flow must work without it (`confirm_token`, `login_code`).
- No new external dependencies. New workspace crates `wh-mijn` and `wh-core` use workspace dependencies only; `wh-mcp` and the CLI gain `wh-mijn` and `wh-core`. `Cargo.lock` changes that `cargo` makes are committed with the task.
- Patches: apply with `git apply --ignore-whitespace` exactly as given (each patch is the diff of the verified task commit). If a patch does not apply because an earlier step was done differently, make the same edit by hand from the diff.
- **mijn fixtures** live in `crates/wh-mijn/tests/fixtures/` and are anonymised (see its README): never commit a real name, student number, `windesheimId`, e-mail address, teacher or counsellor name, study id, grade, result or message text. Existing fixtures are never changed; a new fixture is anonymised the same way and listed in the README (synthetic ones marked SYNTHETIC). Course codes and names, the study's ISAT code, room and class-group codes, ids of public news and announcements may stay. Ans and Brightspace fixtures keep their own rules (phase 2b/3 READMEs).
- **All mijn requests go through `MijnClient`** (`with_session(Source::Mijn, …)`); a closure returns `SessionError::SignedOut` only for HTTP 401. **Cross-source reads go through `Core`**, which only calls the source clients; a source failure is a `SourceRun` with a `Failure`, never an error of the whole call. Tool errors and per-source messages use `errors::session_error_text` and the source's `*_error_text`.
- **Live access while implementing (binding, user decision 2026-12-02):** mijn.windesheim's GraphQL API (`https://graph-windesheim.azurewebsites.net/api/graphql`, header `X-App-Version: 3.0.0`, `Origin: https://mijn.windesheim.nl`, bearer = the session's mijn token) may be read with **queries only** (never a mutation), introspection allowed, through a temporary cargo example using `SessionManager::with_session(Source::Mijn, …)` (see `.superpowers/sdd/read_probe.rs` for opening the session), at most ~60 requests per session of work, removed afterwards and never committed. Ans and Brightspace may be read with GET requests only, as in phase 3. Check the session's token first (`expires_at`, refresh token present); never start a login or 2FA; no write request anywhere. Raw answers contain personal data: keep them in `.superpowers/sdd/mijn-pages/` (git-ignored); anonymise (name, student number/`windesheimId`, e-mail, counsellor and teacher names, grades/results, message texts → synthetic) before anything becomes a fixture, and grep before committing.
- **No write request in any automated test**; every test runs against wiremock. The `live` feature tests only read (GET, GraphQL queries); `wh-core`'s live test writes its markers and index to a temporary directory.

---
### Task 1: `wh-mijn` crate: GraphQL envelope, typed errors, wire shapes and pure conversions

The GraphQL documents as constants, the envelope check and every pure conversion, tested on the anonymised fixtures committed with this plan. `Endpoints` gains `mijn_api` (the API has its own host; tests put it on the mock server as `/api/graphql`). The schedule query aliases `lecturers` (two types in one union). An unknown union member (only `__typename`) is left out by the caller and named; a known member without `activityId` is `SiteChanged`. Lesson titles lose the timetable's trailing ` , .`; other texts are only trimmed.

**Files:**
- Create: `crates/wh-mijn/Cargo.toml`, `crates/wh-mijn/src/{lib.rs,error.rs,graphql.rs,model.rs,parse.rs}`
- Modify: `Cargo.toml` (member + workspace dependency `wh-mijn`), `crates/wh-auth/src/endpoints.rs`
- Test: `crates/wh-mijn/tests/parse.rs`; unit tests in `parse.rs` and `endpoints.rs`

**Interfaces:**
- Consumes: `wh_http::{clock::{local_from_utc}, text_of}`; the fixtures in `crates/wh-mijn/tests/fixtures/`.
- Produces:
  - `wh_auth::Endpoints { …, pub mijn_api: Url }` (default `https://graph-windesheim.azurewebsites.net/api/graphql`; `for_base`: `{base}/api/graphql`)
  - `wh_mijn::MijnError { SiteChanged { what: &'static str, detail: String }, NotAuthorized { what: &'static str }, Outdated(String), Graphql { what: &'static str, code: String, message: String }, Upstream { status: u16, what: &'static str }, Invalid(String) }` (`Clone, PartialEq, Eq, thiserror::Error`)
  - `wh_mijn::graphql::{APP_VERSION, ME, SCHEDULE, STUDY_PROGRESS, COURSE_RESULTS, TEST_RESULTS, LATEST_TEST_RESULTS, NEWS, ANNOUNCEMENTS, USER_MESSAGES}: &str`; `decode<T: DeserializeOwned>(what: &'static str, body: &str) -> Result<T, MijnError>`; wire structs `MeData, ScheduleData, WireActivity, ProgressData, WireStudy, CourseResultsData, WireCourseResult, TestResultsData, LatestTestResultsData, WireTestResult, NewsData, WireNews, AnnouncementsData, WireAnnouncements, WirePageInfo, WireAnnouncement, MessagesData, WireMessage` (+ `WireProfile, WireMe, WireLecturer, WireLocation, WireTest, WireTestCourse`)
  - `wh_mijn::model::{Me { windesheim_id, display_name }, ActivityKind { Lesson, Test, Counselling, Holiday, Event }, Activity { id, kind, title, course_code, course, starts_at, ends_at, location, teachers, groups, note }, Schedule { from, to, activities, unknown_kinds }, Study { isat_code, name, ects_achieved, ects_total, propaedeutic_ects_achieved, propaedeutic_ects_total }, CourseResult { id, name, ects, grade, status, tested_on, isat_code }, TestResult { id, course_code, course, test, grade, status, current, tested_on, modified_at }, OfficialResults { courses, tests, latest }, NewsKind { News, Announcement, Message } (FromStr), NewsItem { id, kind, title, text, published_at, url, urgent, read, audience, category }}` (all `Serialize, Deserialize, JsonSchema`)
  - `wh_mijn::parse::{local(Option<&str>) -> Option<String>, date(Option<&str>) -> Option<String>, clean(&str) -> String, html_text(Option<&str>) -> Option<String>, activity(WireActivity) -> Result<Option<Activity>, MijnError>, study(WireStudy) -> Study, course_result(WireCourseResult, &str) -> CourseResult, test_result(WireTestResult) -> TestResult, news(WireNews) -> NewsItem, announcement(WireAnnouncement) -> NewsItem, message(WireMessage) -> NewsItem, newest_first(&mut [NewsItem])}`

- [ ] **Step 1: Write the failing tests**

```bash
git apply --ignore-whitespace <<'PATCH'
diff --git a/crates/wh-mijn/tests/parse.rs b/crates/wh-mijn/tests/parse.rs
new file mode 100644
index 0000000..e2f7253
--- /dev/null
+++ b/crates/wh-mijn/tests/parse.rs
@@ -0,0 +1,178 @@
+//! The envelope check and the pure conversions on the anonymised fixtures.
+
+use wh_mijn::graphql::{
+    AnnouncementsData, CourseResultsData, MeData, MessagesData, NewsData, ProgressData,
+    ScheduleData, TestResultsData, decode,
+};
+use wh_mijn::{ActivityKind, MijnError, NewsKind, parse};
+
+fn fixture(name: &str) -> String {
+    let p = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
+    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{p}: {e}"))
+}
+
+#[test]
+fn me_gives_the_windesheim_id() {
+    let me: MeData = decode("me", &fixture("me.json")).unwrap();
+    assert_eq!(me.me.profile.windesheim_id, "s1234567");
+}
+
+#[test]
+fn lessons_and_holidays_become_activities_in_local_time() {
+    let data: ScheduleData = decode("schedule", &fixture("schedule.json")).unwrap();
+    let all: Vec<_> = data
+        .schedule
+        .into_iter()
+        .map(|a| parse::activity(a).unwrap().unwrap())
+        .collect();
+    assert_eq!(all.len(), 5);
+    let first = &all[0];
+    assert_eq!(first.kind, ActivityKind::Lesson);
+    assert_eq!(first.title, "BC1 3.2a");
+    assert_eq!(first.starts_at.as_deref(), Some("2026-12-01T10:30"));
+    assert_eq!(first.ends_at.as_deref(), Some("2026-12-01T12:30"));
+    assert_eq!(first.location.as_deref(), Some("T4.03"));
+    assert_eq!(first.teachers, vec!["AB Docent"]);
+    assert_eq!(first.groups, vec!["ICTBC1x"]);
+    assert_eq!(first.course_code.as_deref(), Some("V.ICTBC1"));
+    // the comment only repeats the title
+    assert_eq!(first.note, None);
+    let holiday = &all[4];
+    assert_eq!(holiday.kind, ActivityKind::Holiday);
+    assert_eq!(holiday.title, "Kerstvakantie");
+    assert!(holiday.teachers.is_empty() && holiday.location.is_none());
+}
+
+#[test]
+fn tests_and_other_kinds_take_their_own_names_and_places() {
+    let data: ScheduleData = decode("schedule", &fixture("schedule_synthetic.json")).unwrap();
+    let all: Vec<_> = data
+        .schedule
+        .into_iter()
+        .map(|a| parse::activity(a).unwrap().unwrap())
+        .collect();
+    assert_eq!(all[0].kind, ActivityKind::Test);
+    assert_eq!(all[0].title, "Kennistoets BC1");
+    assert_eq!(all[0].location.as_deref(), Some("G1 en G2 (Zwolle)"));
+    assert_eq!(all[1].kind, ActivityKind::Lesson);
+    assert_eq!(all[1].title, "Werkcollege netwerken");
+    assert_eq!(all[1].teachers, vec!["EF Docent"]);
+    assert_eq!(all[1].location.as_deref(), Some("T4.03 (Zwolle)"));
+    assert_eq!(all[2].kind, ActivityKind::Counselling);
+    assert_eq!(all[2].location, None);
+}
+
+#[test]
+fn an_unknown_union_member_is_left_out_and_a_missing_id_is_a_change() {
+    let data: ScheduleData = decode(
+        "schedule",
+        r#"{"data":{"schedule":[{"__typename":"NewActivity"}]}}"#,
+    )
+    .unwrap();
+    let a = data.schedule.into_iter().next().unwrap();
+    assert_eq!(parse::activity(a), Ok(None));
+    let data: ScheduleData = decode(
+        "schedule",
+        r#"{"data":{"schedule":[{"__typename":"HolidayActivity"}]}}"#,
+    )
+    .unwrap();
+    let a = data.schedule.into_iter().next().unwrap();
+    assert!(matches!(
+        parse::activity(a),
+        Err(MijnError::SiteChanged {
+            what: "schedule",
+            ..
+        })
+    ));
+}
+
+#[test]
+fn study_progress_course_and_test_results() {
+    let p: ProgressData = decode("study progress", &fixture("study_progress.json")).unwrap();
+    let s = parse::study(p.study_progress_wos.into_iter().next().unwrap());
+    assert_eq!((s.isat_code.as_str(), s.ects_total), ("30020", 240));
+    assert_eq!(s.propaedeutic_ects_total, 60);
+
+    let c: CourseResultsData = decode("course results", &fixture("course_results.json")).unwrap();
+    let c = parse::course_result(c.course_results.into_iter().next().unwrap(), "30020");
+    assert_eq!(c.id, "V.ICTBC1");
+    assert_eq!((c.grade, c.status, c.tested_on), (None, None, None));
+    assert_eq!(c.ects, 30);
+
+    let t: TestResultsData = decode("test results", &fixture("test_results.json")).unwrap();
+    let t: Vec<_> = t.test_results.into_iter().map(parse::test_result).collect();
+    assert_eq!(t[0].grade, "7,5");
+    assert_eq!(t[0].tested_on.as_deref(), Some("2026-11-06"));
+    assert_eq!(t[0].modified_at.as_deref(), Some("2026-11-20T15:05"));
+    assert_eq!(t[0].course_code.as_deref(), Some("V.ICTBC1"));
+    assert_eq!(t[1].modified_at, None);
+}
+
+#[test]
+fn news_announcements_and_messages() {
+    let n: NewsData = decode("news", &fixture("news.json")).unwrap();
+    let n: Vec<_> = n.news.into_iter().map(parse::news).collect();
+    assert_eq!(n[0].kind, NewsKind::News);
+    assert_eq!(n[0].title, "Voorbeeldnieuws 1");
+    assert_eq!(
+        n[0].text.as_deref(),
+        Some("Synthetische inleiding van dit nieuwsbericht.")
+    );
+    assert!(n[0].url.as_deref().unwrap().starts_with("https://"));
+
+    let a: AnnouncementsData = decode("announcements", &fixture("announcements.json")).unwrap();
+    let a = a.announcements.unwrap();
+    assert!(a.page_info.has_next_page);
+    let a: Vec<_> = a
+        .items
+        .unwrap()
+        .into_iter()
+        .flatten()
+        .map(parse::announcement)
+        .collect();
+    assert_eq!(
+        a[0].text.as_deref(),
+        Some("Synthetische mededeling 1. Tweede regel.")
+    );
+    assert_eq!(a[0].category.as_deref(), Some("Huishoudelijk"));
+
+    let m: MessagesData = decode("messages", &fixture("user_messages.json")).unwrap();
+    let m = parse::message(m.user_messages.into_iter().next().unwrap());
+    assert_eq!((m.kind, m.read), (NewsKind::Message, Some(false)));
+    assert_eq!(m.category.as_deref(), Some("TestResultNew"));
+    assert_eq!(m.published_at.as_deref(), Some("2026-11-20T15:06"));
+}
+
+#[test]
+fn graphql_errors_are_typed() {
+    let e = decode::<serde_json::Value>("testResultsOrw", &fixture("error_authorization.json"));
+    assert_eq!(
+        e,
+        Err(MijnError::NotAuthorized {
+            what: "testResultsOrw"
+        })
+    );
+    match decode::<serde_json::Value>("me", &fixture("error_outdated.json")) {
+        Err(MijnError::Outdated(text)) => assert!(text.contains("verouderd"), "{text}"),
+        other => panic!("{other:?}"),
+    }
+    match decode::<serde_json::Value>("messages", &fixture("error_argument_null.json")) {
+        Err(MijnError::Graphql { code, message, .. }) => {
+            assert_eq!(code, "ARGUMENT_NULL");
+            assert_eq!(message, "Er is een onverwachte fout opgetreden.");
+        }
+        other => panic!("{other:?}"),
+    }
+    assert!(matches!(
+        decode::<serde_json::Value>("me", &fixture("error_validation.json")),
+        Err(MijnError::Graphql { code, .. }) if code == "FIELDS_ON_CORRECT_TYPE"
+    ));
+    assert!(matches!(
+        decode::<MeData>("me", "<html>"),
+        Err(MijnError::SiteChanged { what: "me", .. })
+    ));
+    assert!(matches!(
+        decode::<MeData>("me", r#"{"data":{"me":{}}}"#),
+        Err(MijnError::SiteChanged { what: "me", .. })
+    ));
+}
PATCH
```

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p wh-mijn --test parse`
Expected: ``error: package ID specification `wh-mijn` did not match any packages`` (the crate does not exist yet).

- [ ] **Step 3: Implement**

```bash
git apply --ignore-whitespace <<'PATCH'
diff --git a/Cargo.toml b/Cargo.toml
index fe72b52..b236756 100644
--- a/Cargo.toml
+++ b/Cargo.toml
@@ -6,6 +6,7 @@ members = [
     "crates/wh-session",
     "crates/wh-ans",
     "crates/wh-brightspace",
+    "crates/wh-mijn",
     "crates/wh-mcp",
     "crates/windesheim-mcp",
 ]
@@ -23,6 +24,7 @@ wh-auth = { path = "crates/wh-auth" }
 wh-session = { path = "crates/wh-session" }
 wh-ans = { path = "crates/wh-ans" }
 wh-brightspace = { path = "crates/wh-brightspace" }
+wh-mijn = { path = "crates/wh-mijn" }
 wh-mcp = { path = "crates/wh-mcp" }
 tokio = { version = "1.54", features = ["macros", "rt-multi-thread", "time", "sync"] }
 reqwest = { version = "0.13", default-features = false, features = ["rustls", "cookies", "form", "json", "query", "multipart", "stream"] }
diff --git a/crates/wh-auth/src/endpoints.rs b/crates/wh-auth/src/endpoints.rs
index 929f632..eb5861d 100644
--- a/crates/wh-auth/src/endpoints.rs
+++ b/crates/wh-auth/src/endpoints.rs
@@ -23,6 +23,8 @@ pub struct Endpoints {
     pub entra: Url,
     pub tenant: String,
     pub mijn: EntraClient,
+    /// mijn.windesheim.nl's GraphQL API (`/api/graphql` on its own host).
+    pub mijn_api: Url,
 }
 
 fn url(s: &str) -> Url {
@@ -44,6 +46,7 @@ impl Default for Endpoints {
                 scope: "api://65c5ba5a-cc2d-4778-bdbe-5ea6c96383b2/Studenten_Role_Test openid profile offline_access".into(),
                 origin: Some("https://mijn.windesheim.nl".into()),
             },
+            mijn_api: url("https://graph-windesheim.azurewebsites.net/api/graphql"),
         }
     }
 }
@@ -65,6 +68,7 @@ impl Endpoints {
                 scope: "api://client/scope offline_access".into(),
                 origin: Some(base.as_str().trim_end_matches('/').to_owned()),
             },
+            mijn_api: join("/api/graphql"),
         }
     }
 
@@ -117,4 +121,17 @@ mod tests {
         assert!(is_adfs(&url("https://sts.windesheim.nl/adfs/ls/?x")));
         assert!(!is_adfs(&url("https://ans.app/adfsx")));
     }
+
+    #[test]
+    fn the_mijn_api_is_on_its_own_host_and_on_the_mock_base() {
+        assert_eq!(
+            Endpoints::default().mijn_api.as_str(),
+            "https://graph-windesheim.azurewebsites.net/api/graphql"
+        );
+        let base = url("http://127.0.0.1:9/");
+        assert_eq!(
+            Endpoints::for_base(&base).mijn_api.as_str(),
+            "http://127.0.0.1:9/api/graphql"
+        );
+    }
 }
diff --git a/crates/wh-mijn/Cargo.toml b/crates/wh-mijn/Cargo.toml
new file mode 100644
index 0000000..25816d8
--- /dev/null
+++ b/crates/wh-mijn/Cargo.toml
@@ -0,0 +1,28 @@
+[package]
+name = "wh-mijn"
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
+tokio.workspace = true
+serde.workspace = true
+serde_json.workspace = true
+schemars.workspace = true
+thiserror.workspace = true
+
+[dev-dependencies]
+wh-auth.workspace = true
+wiremock.workspace = true
+tempfile.workspace = true
+
+[lints]
+workspace = true
diff --git a/crates/wh-mijn/src/error.rs b/crates/wh-mijn/src/error.rs
new file mode 100644
index 0000000..02d746a
--- /dev/null
+++ b/crates/wh-mijn/src/error.rs
@@ -0,0 +1,33 @@
+//! What mijn.windesheim answered when the session itself worked (session problems are
+//! [`wh_session::SessionError`]).
+
+/// Why a GraphQL answer could not be used.
+#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
+pub enum MijnError {
+    /// The answer lacked what this crate needs (spec §7: `SiteChanged`).
+    #[error("mijn.windesheim's {what} answer has changed: {detail}")]
+    SiteChanged { what: &'static str, detail: String },
+    /// `AUTHORIZATION`: the student's role may not read this (e.g. `testResultsOrw` for
+    /// `Student_WOS`).
+    #[error("mijn.windesheim does not give this student {what} (AUTHORIZATION)")]
+    NotAuthorized { what: &'static str },
+    /// The API refused this client version (`whError` "Je applicatie is verouderd": the
+    /// `X-App-Version` header is no longer accepted).
+    #[error(
+        "mijn.windesheim refuses this windesheim-mcp version as outdated ({0}); an update of \
+         windesheim-mcp is needed"
+    )]
+    Outdated(String),
+    /// Any other GraphQL error: the code (`ARGUMENT_NULL`, …) and Windesheim's message.
+    #[error("mijn.windesheim could not answer {what}: {message} ({code})")]
+    Graphql {
+        what: &'static str,
+        code: String,
+        message: String,
+    },
+    #[error("mijn.windesheim answered HTTP {status} for {what}")]
+    Upstream { status: u16, what: &'static str },
+    /// An argument of the call is not valid; nothing was asked of mijn.windesheim.
+    #[error("{0}")]
+    Invalid(String),
+}
diff --git a/crates/wh-mijn/src/graphql.rs b/crates/wh-mijn/src/graphql.rs
new file mode 100644
index 0000000..9d868fd
--- /dev/null
+++ b/crates/wh-mijn/src/graphql.rs
@@ -0,0 +1,331 @@
+//! The GraphQL documents this crate sends, the wire shapes of their answers, and the envelope
+//! check (`data`, `errors`, `extensions.whError`). Every request asks one top-level field, so any
+//! error means that field could not be read.
+
+use serde::Deserialize;
+use serde::de::DeserializeOwned;
+
+use crate::error::MijnError;
+
+/// Sent as `X-App-Version`: without it (or with an old one) the API answers only
+/// `whError` "Je applicatie is verouderd" (spec §3.4).
+pub const APP_VERSION: &str = "3.0.0";
+
+pub const ME: &str = "query Me { me { profile { windesheimId displayName } } }";
+
+/// `lecturers` is `[String]!` on lessons and tests but `[Lecturer!]!` elsewhere: GraphQL needs
+/// aliases for fields of one name and different types.
+pub const SCHEDULE: &str = "query Schedule($from: DateTime, $to: DateTime, $sources: ActivitySourceEnumType) { \
+schedule(fromDate: $from, toDate: $to, sources: $sources) { __typename \
+... on EducationalActivity { activityId startTime endTime studyActivity source room classCode comment publicationText courseCode courseName lecturerNames: lecturers } \
+... on TestActivity { activityId startTime endTime studyActivity source room classCode comment publicationText courseCode courseName lecturerNames: lecturers test { testName } location { locationName locationCity } } \
+... on OrwEducationalActivity { activityId startTime endTime studyActivity source room classCode comment publicationText courseCode courseName educationalActivityName lecturerRefs: lecturers { lecturerName } locations { locationName locationCity } } \
+... on StudentCounsellingActivity { activityId startTime endTime studyActivity source room classCode comment courseCode courseName lecturerRefs: lecturers { lecturerName } locations { locationName locationCity } } \
+... on HolidayActivity { activityId startTime endTime studyActivity source } \
+... on DomainWideActivity { activityId startTime endTime studyActivity source comment groups lecturerRefs: lecturers { lecturerName } locations { locationName locationCity } } } }";
+
+pub const STUDY_PROGRESS: &str = "query Progress($id: String) { studyProgressWOS(windesheimId: $id) { \
+isatCode description ectsAchievedPropaedeutic ectsToBeAchievedPropaedeutic ectsAchieved ectsToBeAchieved } }";
+
+pub const COURSE_RESULTS: &str = "query Courses($id: String, $isat: String) { courseResults(windesheimId: $id, isatCode: $isat) { \
+id testDate score status courseName courseAbbreviation courseEcts } }";
+
+/// `testResults` needs the study (`isatCode`) and the course (`courseId`, a course result's `id`);
+/// without them it answers `ARGUMENT_NULL` (live, 2026-12-02).
+pub const TEST_RESULTS: &str = "query Tests($id: String, $isat: String, $course: String) { testResults(windesheimId: $id, isatCode: $isat, courseId: $course) { \
+id testDate description result status currentSituation lastModified course { abbreviation name } } }";
+
+pub const LATEST_TEST_RESULTS: &str = "query Latest { latestTestResults { \
+id testDate description result status currentSituation lastModified course { abbreviation name } } }";
+
+pub const NEWS: &str = "query News($n: Int) { news(numberOfItems: $n) { \
+id title publicationDate messageType lead url content target urgent } }";
+
+pub const ANNOUNCEMENTS: &str = "query Announcements($first: Int, $after: String) { announcements(first: $first, after: $after) { \
+pageInfo { hasNextPage endCursor } items { id messageType title content targets source lastModified urgent } } }";
+
+pub const USER_MESSAGES: &str = "query Messages($id: String) { userMessages(windesheimId: $id) { \
+userMessageId communicationSubject createdAt title message read } }";
+
+#[derive(Deserialize)]
+struct Envelope {
+    data: Option<serde_json::Value>,
+    #[serde(default)]
+    errors: Vec<GqlError>,
+    extensions: Option<Extensions>,
+}
+
+#[derive(Deserialize)]
+struct GqlError {
+    message: String,
+    extensions: Option<ErrorExtensions>,
+}
+
+#[derive(Deserialize)]
+struct ErrorExtensions {
+    code: Option<String>,
+}
+
+#[derive(Deserialize)]
+struct Extensions {
+    #[serde(rename = "whError")]
+    wh_error: Option<String>,
+}
+
+/// The `data` of a GraphQL answer as `T`, or why not: an `AUTHORIZATION` error, another GraphQL
+/// error (Windesheim's own `whError` text when there is one), an outdated client, or a changed
+/// answer.
+pub fn decode<T: DeserializeOwned>(what: &'static str, body: &str) -> Result<T, MijnError> {
+    let env: Envelope = serde_json::from_str(body).map_err(|e| MijnError::SiteChanged {
+        what,
+        detail: format!("not a GraphQL answer: {e}"),
+    })?;
+    let wh_error = env
+        .extensions
+        .and_then(|e| e.wh_error)
+        .map(|w| w.trim().to_owned())
+        .filter(|w| !w.is_empty());
+    if let Some(first) = env.errors.first() {
+        let code = first
+            .extensions
+            .as_ref()
+            .and_then(|e| e.code.clone())
+            .unwrap_or_else(|| "GRAPHQL".into());
+        if code == "AUTHORIZATION" {
+            return Err(MijnError::NotAuthorized { what });
+        }
+        return Err(MijnError::Graphql {
+            what,
+            code,
+            message: wh_error.unwrap_or_else(|| first.message.clone()),
+        });
+    }
+    match env.data.filter(|d| !d.is_null()) {
+        Some(data) => serde_json::from_value(data).map_err(|e| MijnError::SiteChanged {
+            what,
+            detail: e.to_string(),
+        }),
+        None => Err(match wh_error {
+            Some(w) if w.to_lowercase().contains("verouderd") => MijnError::Outdated(w),
+            Some(w) => MijnError::Graphql {
+                what,
+                code: "whError".into(),
+                message: w,
+            },
+            None => MijnError::SiteChanged {
+                what,
+                detail: "no data and no error".into(),
+            },
+        }),
+    }
+}
+
+// ---- wire shapes (camelCase, only the fields asked for) ----
+
+#[derive(Debug, Deserialize)]
+#[serde(rename_all = "camelCase")]
+pub struct MeData {
+    pub me: WireMe,
+}
+
+#[derive(Debug, Deserialize)]
+#[serde(rename_all = "camelCase")]
+pub struct WireMe {
+    pub profile: WireProfile,
+}
+
+#[derive(Debug, Deserialize)]
+#[serde(rename_all = "camelCase")]
+pub struct WireProfile {
+    pub windesheim_id: String,
+    pub display_name: Option<String>,
+}
+
+#[derive(Debug, Deserialize)]
+pub struct ScheduleData {
+    pub schedule: Vec<WireActivity>,
+}
+
+/// One member of the `ActivityType` union; a member type this crate does not ask for has only
+/// `__typename`.
+#[derive(Debug, Deserialize)]
+#[serde(rename_all = "camelCase")]
+pub struct WireActivity {
+    #[serde(rename = "__typename")]
+    pub typename: String,
+    pub activity_id: Option<String>,
+    pub start_time: Option<String>,
+    pub end_time: Option<String>,
+    pub study_activity: Option<String>,
+    pub source: Option<String>,
+    pub room: Option<String>,
+    pub class_code: Option<String>,
+    pub comment: Option<String>,
+    pub publication_text: Option<String>,
+    pub course_code: Option<String>,
+    pub course_name: Option<String>,
+    pub educational_activity_name: Option<String>,
+    pub lecturer_names: Option<Vec<Option<String>>>,
+    pub lecturer_refs: Option<Vec<WireLecturer>>,
+    pub locations: Option<Vec<WireLocation>>,
+    pub location: Option<WireLocation>,
+    pub test: Option<WireTest>,
+    pub groups: Option<Vec<String>>,
+}
+
+#[derive(Debug, Deserialize)]
+#[serde(rename_all = "camelCase")]
+pub struct WireLecturer {
+    pub lecturer_name: String,
+}
+
+#[derive(Debug, Deserialize)]
+#[serde(rename_all = "camelCase")]
+pub struct WireLocation {
+    pub location_name: String,
+    pub location_city: Option<String>,
+}
+
+#[derive(Debug, Deserialize)]
+#[serde(rename_all = "camelCase")]
+pub struct WireTest {
+    pub test_name: Option<String>,
+}
+
+#[derive(Debug, Deserialize)]
+#[serde(rename_all = "camelCase")]
+pub struct ProgressData {
+    #[serde(rename = "studyProgressWOS")]
+    pub study_progress_wos: Vec<WireStudy>,
+}
+
+#[derive(Debug, Deserialize)]
+#[serde(rename_all = "camelCase")]
+pub struct WireStudy {
+    pub isat_code: String,
+    pub description: String,
+    pub ects_achieved_propaedeutic: i64,
+    pub ects_to_be_achieved_propaedeutic: i64,
+    pub ects_achieved: i64,
+    pub ects_to_be_achieved: i64,
+}
+
+#[derive(Debug, Deserialize)]
+#[serde(rename_all = "camelCase")]
+pub struct CourseResultsData {
+    pub course_results: Vec<WireCourseResult>,
+}
+
+#[derive(Debug, Deserialize)]
+#[serde(rename_all = "camelCase")]
+pub struct WireCourseResult {
+    pub id: String,
+    pub test_date: Option<String>,
+    pub score: String,
+    pub status: String,
+    pub course_name: String,
+    pub course_abbreviation: String,
+    pub course_ects: i64,
+}
+
+#[derive(Debug, Deserialize)]
+#[serde(rename_all = "camelCase")]
+pub struct TestResultsData {
+    pub test_results: Vec<WireTestResult>,
+}
+
+#[derive(Debug, Deserialize)]
+#[serde(rename_all = "camelCase")]
+pub struct LatestTestResultsData {
+    pub latest_test_results: Vec<WireTestResult>,
+}
+
+#[derive(Debug, Deserialize)]
+#[serde(rename_all = "camelCase")]
+pub struct WireTestResult {
+    pub id: String,
+    pub test_date: Option<String>,
+    pub description: String,
+    pub result: String,
+    pub status: String,
+    pub current_situation: bool,
+    pub last_modified: Option<String>,
+    pub course: Option<WireTestCourse>,
+}
+
+#[derive(Debug, Deserialize)]
+#[serde(rename_all = "camelCase")]
+pub struct WireTestCourse {
+    pub abbreviation: String,
+    pub name: String,
+}
+
+#[derive(Debug, Deserialize)]
+pub struct NewsData {
+    pub news: Vec<WireNews>,
+}
+
+#[derive(Debug, Deserialize)]
+#[serde(rename_all = "camelCase")]
+pub struct WireNews {
+    pub id: String,
+    pub title: String,
+    pub publication_date: String,
+    pub message_type: Option<String>,
+    pub lead: Option<String>,
+    pub url: Option<String>,
+    pub content: Option<String>,
+    pub target: Option<String>,
+    pub urgent: bool,
+}
+
+#[derive(Debug, Deserialize)]
+pub struct AnnouncementsData {
+    /// `null` when the student has none.
+    pub announcements: Option<WireAnnouncements>,
+}
+
+#[derive(Debug, Deserialize)]
+#[serde(rename_all = "camelCase")]
+pub struct WireAnnouncements {
+    pub page_info: WirePageInfo,
+    pub items: Option<Vec<Option<WireAnnouncement>>>,
+}
+
+#[derive(Debug, Deserialize)]
+#[serde(rename_all = "camelCase")]
+pub struct WirePageInfo {
+    pub has_next_page: bool,
+    pub end_cursor: Option<String>,
+}
+
+#[derive(Debug, Deserialize)]
+#[serde(rename_all = "camelCase")]
+pub struct WireAnnouncement {
+    pub id: String,
+    pub message_type: Option<String>,
+    pub title: String,
+    pub content: Option<String>,
+    #[serde(default)]
+    pub targets: Vec<Option<String>>,
+    pub source: Option<String>,
+    pub last_modified: String,
+    pub urgent: bool,
+}
+
+#[derive(Debug, Deserialize)]
+#[serde(rename_all = "camelCase")]
+pub struct MessagesData {
+    pub user_messages: Vec<WireMessage>,
+}
+
+#[derive(Debug, Deserialize)]
+#[serde(rename_all = "camelCase")]
+pub struct WireMessage {
+    pub user_message_id: Option<String>,
+    pub communication_subject: Option<String>,
+    pub created_at: String,
+    pub title: String,
+    pub message: String,
+    pub read: bool,
+}
diff --git a/crates/wh-mijn/src/lib.rs b/crates/wh-mijn/src/lib.rs
new file mode 100644
index 0000000..42b8a8e
--- /dev/null
+++ b/crates/wh-mijn/src/lib.rs
@@ -0,0 +1,16 @@
+//! mijn.windesheim.nl: its GraphQL API (`graph-windesheim.azurewebsites.net/api/graphql`) with the
+//! shared session's Entra token (spec §3.4). Queries are constants ([`graphql`]); answers are read
+//! into typed wire structs that fail on a missing field this crate relies on (spec §7: never
+//! guess) and turned into the tools' own shapes ([`model`]) by pure functions ([`parse`]).
+//!
+//! The student's role is `Student_WOS`: `testResultsOrw` and `studyPlan` answer `AUTHORIZATION`,
+//! so results and progress come from the WOS queries (`studyProgressWOS`, `courseResults`,
+//! `testResults`, `latestTestResults`), which take the student's `windesheimId` (from `me`).
+
+pub mod error;
+pub mod graphql;
+pub mod model;
+pub mod parse;
+
+pub use error::MijnError;
+pub use model::*;
diff --git a/crates/wh-mijn/src/model.rs b/crates/wh-mijn/src/model.rs
new file mode 100644
index 0000000..cfa063a
--- /dev/null
+++ b/crates/wh-mijn/src/model.rs
@@ -0,0 +1,150 @@
+//! What the mijn tools return. Texts are Windesheim's own (mostly Dutch); times are local Dutch
+//! time (`2026-12-01T10:30`), dates `2026-11-06`.
+
+use schemars::JsonSchema;
+use serde::{Deserialize, Serialize};
+
+/// The student as `me` names them (only what other queries need).
+#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
+pub struct Me {
+    pub windesheim_id: String,
+    pub display_name: Option<String>,
+}
+
+#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
+#[serde(rename_all = "snake_case")]
+pub enum ActivityKind {
+    /// A lesson, lecture or other teaching activity.
+    Lesson,
+    /// A test (toets) with its location.
+    Test,
+    /// A study counselling appointment.
+    Counselling,
+    /// A holiday (one entry per day).
+    Holiday,
+    /// An event for the whole school or faculty.
+    Event,
+}
+
+/// One entry of the timetable.
+#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
+pub struct Activity {
+    pub id: String,
+    pub kind: ActivityKind,
+    pub title: String,
+    pub course_code: Option<String>,
+    pub course: Option<String>,
+    pub starts_at: Option<String>,
+    pub ends_at: Option<String>,
+    /// Room or location (`T4.03`, `G1 en G2 (Zwolle)`).
+    pub location: Option<String>,
+    pub teachers: Vec<String>,
+    /// Class groups (`ICTBC1x`).
+    pub groups: Vec<String>,
+    /// Extra text from the timetable (publication text or a comment that is not the title).
+    pub note: Option<String>,
+}
+
+/// The timetable of a date range.
+#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
+pub struct Schedule {
+    /// First and last day (local dates, inclusive).
+    pub from: String,
+    pub to: String,
+    pub activities: Vec<Activity>,
+    /// Kinds of entries this version cannot read yet (GraphQL type names), left out.
+    pub unknown_kinds: Vec<String>,
+}
+
+/// Progress in one study (WOS: `studyProgressWOS`).
+#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
+pub struct Study {
+    pub isat_code: String,
+    pub name: String,
+    pub ects_achieved: i64,
+    pub ects_total: i64,
+    pub propaedeutic_ects_achieved: i64,
+    pub propaedeutic_ects_total: i64,
+}
+
+/// The final result of a course (Osiris).
+#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
+pub struct CourseResult {
+    /// The course id (`V.ICTBC1`), also its code.
+    pub id: String,
+    pub name: String,
+    pub ects: i64,
+    /// The grade, when there is one.
+    pub grade: Option<String>,
+    pub status: Option<String>,
+    pub tested_on: Option<String>,
+    pub isat_code: String,
+}
+
+/// One official test result (Osiris).
+#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
+pub struct TestResult {
+    pub id: String,
+    pub course_code: Option<String>,
+    pub course: Option<String>,
+    pub test: String,
+    pub grade: String,
+    /// `Definitief`, `Voorlopig`, …
+    pub status: String,
+    /// The result that counts now (an older attempt is `false`).
+    pub current: bool,
+    pub tested_on: Option<String>,
+    /// When the result last changed (local time).
+    pub modified_at: Option<String>,
+}
+
+/// Course results, the test results per course, and the latest test results.
+#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
+pub struct OfficialResults {
+    pub courses: Vec<CourseResult>,
+    pub tests: Vec<TestResult>,
+    pub latest: Vec<TestResult>,
+}
+
+#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
+#[serde(rename_all = "snake_case")]
+pub enum NewsKind {
+    /// Windesheim news.
+    News,
+    /// Announcements (mededelingen).
+    Announcement,
+    /// Personal messages (results, enrollments).
+    Message,
+}
+
+impl std::str::FromStr for NewsKind {
+    type Err = String;
+    fn from_str(s: &str) -> Result<Self, String> {
+        match s.trim().to_lowercase().as_str() {
+            "news" => Ok(Self::News),
+            "announcement" | "announcements" => Ok(Self::Announcement),
+            "message" | "messages" => Ok(Self::Message),
+            other => Err(format!(
+                "unknown kind {other:?}: use news, announcement or message"
+            )),
+        }
+    }
+}
+
+/// A news item, announcement or personal message.
+#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
+pub struct NewsItem {
+    pub id: String,
+    pub kind: NewsKind,
+    pub title: String,
+    pub text: Option<String>,
+    pub published_at: Option<String>,
+    pub url: Option<String>,
+    pub urgent: bool,
+    /// Personal messages only: whether the student read it in mijn.windesheim.
+    pub read: Option<bool>,
+    /// Who it is for (`Studenten Zwolle`), for news and announcements.
+    pub audience: Option<String>,
+    /// `Standaard`, `Mededeling`, `Huishoudelijk`, `TestResultNew`, …
+    pub category: Option<String>,
+}
diff --git a/crates/wh-mijn/src/parse.rs b/crates/wh-mijn/src/parse.rs
new file mode 100644
index 0000000..5a52613
--- /dev/null
+++ b/crates/wh-mijn/src/parse.rs
@@ -0,0 +1,263 @@
+//! Pure conversions from the wire shapes to the tools' shapes.
+
+use wh_http::clock;
+
+use crate::error::MijnError;
+use crate::graphql::{
+    WireActivity, WireAnnouncement, WireCourseResult, WireLocation, WireMessage, WireNews,
+    WireStudy, WireTestResult,
+};
+use crate::model::{Activity, ActivityKind, CourseResult, NewsItem, NewsKind, Study, TestResult};
+
+/// A UTC time from the API as local Dutch time; an unknown format stays as it is.
+pub fn local(utc: Option<&str>) -> Option<String> {
+    let t = utc?.trim();
+    if t.is_empty() {
+        return None;
+    }
+    Some(clock::local_from_utc(t).unwrap_or_else(|| t.to_owned()))
+}
+
+/// The date of a date-only value (`2026-11-06T00:00:00Z` → `2026-11-06`).
+pub fn date(value: Option<&str>) -> Option<String> {
+    let t = value?.trim();
+    t.get(..10).filter(|d| d.len() == 10).map(str::to_owned)
+}
+
+/// Text without the timetable's trailing separators (`BC1 3.2a , .` → `BC1 3.2a`).
+pub fn clean(s: &str) -> String {
+    s.trim()
+        .trim_end_matches(|c: char| c == ',' || c == '.' || c.is_whitespace())
+        .trim()
+        .to_owned()
+}
+
+/// Timetable text, cleaned; `None` when empty.
+fn some(s: Option<&str>) -> Option<String> {
+    s.map(clean).filter(|s| !s.is_empty())
+}
+
+/// Other text, trimmed; `None` when empty.
+fn trimmed(s: Option<&str>) -> Option<String> {
+    s.map(str::trim)
+        .filter(|s| !s.is_empty())
+        .map(str::to_owned)
+}
+
+/// HTML (announcement content) as text, whitespace collapsed.
+pub fn html_text(html: Option<&str>) -> Option<String> {
+    let html = html?.trim();
+    if html.is_empty() {
+        return None;
+    }
+    wh_http::text_of(html, "body")
+}
+
+fn place(l: &WireLocation) -> String {
+    match l
+        .location_city
+        .as_deref()
+        .map(str::trim)
+        .filter(|c| !c.is_empty())
+    {
+        Some(city) => format!("{} ({city})", l.location_name.trim()),
+        None => l.location_name.trim().to_owned(),
+    }
+}
+
+/// A timetable entry; `None` for a union member this version does not ask for (its type name is
+/// reported instead).
+pub fn activity(a: WireActivity) -> Result<Option<Activity>, MijnError> {
+    let kind = match a.typename.as_str() {
+        "EducationalActivity" | "OrwEducationalActivity" => ActivityKind::Lesson,
+        "TestActivity" => ActivityKind::Test,
+        "StudentCounsellingActivity" => ActivityKind::Counselling,
+        "HolidayActivity" => ActivityKind::Holiday,
+        "DomainWideActivity" => ActivityKind::Event,
+        _ => return Ok(None),
+    };
+    let id = a
+        .activity_id
+        .clone()
+        .ok_or_else(|| MijnError::SiteChanged {
+            what: "schedule",
+            detail: format!("{} without activityId", a.typename),
+        })?;
+    let base = some(a.study_activity.as_deref());
+    let title = some(a.educational_activity_name.as_deref())
+        .or_else(|| a.test.as_ref().and_then(|t| some(t.test_name.as_deref())))
+        .or(base.clone())
+        .unwrap_or_else(|| a.typename.clone());
+    let mut locations: Vec<String> = Vec::new();
+    if let Some(room) = some(a.room.as_deref()) {
+        locations.push(room);
+    }
+    if let Some(l) = &a.location {
+        locations.push(place(l));
+    }
+    for l in a.locations.iter().flatten() {
+        locations.push(place(l));
+    }
+    locations.dedup();
+    let mut teachers: Vec<String> = a
+        .lecturer_names
+        .iter()
+        .flatten()
+        .flatten()
+        .map(|t| t.trim().to_owned())
+        .chain(
+            a.lecturer_refs
+                .iter()
+                .flatten()
+                .map(|l| l.lecturer_name.trim().to_owned()),
+        )
+        .filter(|t| !t.is_empty())
+        .collect();
+    teachers.dedup();
+    let mut groups: Vec<String> = a
+        .class_code
+        .as_deref()
+        .unwrap_or_default()
+        .split(',')
+        .map(str::trim)
+        .filter(|g| !g.is_empty())
+        .map(str::to_owned)
+        .collect();
+    groups.extend(a.groups.iter().flatten().cloned());
+    let note = some(a.publication_text.as_deref())
+        .or_else(|| some(a.comment.as_deref()).filter(|c| Some(c) != base.as_ref() && *c != title));
+    Ok(Some(Activity {
+        id,
+        kind,
+        title,
+        course_code: some(a.course_code.as_deref()),
+        course: some(a.course_name.as_deref()),
+        starts_at: local(a.start_time.as_deref()),
+        ends_at: local(a.end_time.as_deref()),
+        location: (!locations.is_empty()).then(|| locations.join(", ")),
+        teachers,
+        groups,
+        note,
+    }))
+}
+
+pub fn study(s: WireStudy) -> Study {
+    Study {
+        isat_code: s.isat_code,
+        name: s.description,
+        ects_achieved: s.ects_achieved,
+        ects_total: s.ects_to_be_achieved,
+        propaedeutic_ects_achieved: s.ects_achieved_propaedeutic,
+        propaedeutic_ects_total: s.ects_to_be_achieved_propaedeutic,
+    }
+}
+
+/// A course result; an empty score and the status `-` mean "none yet".
+pub fn course_result(c: WireCourseResult, isat_code: &str) -> CourseResult {
+    let none_yet = |s: &str| {
+        let s = s.trim();
+        (!s.is_empty() && s != "-").then(|| s.to_owned())
+    };
+    CourseResult {
+        id: c.id,
+        name: c.course_name,
+        ects: c.course_ects,
+        grade: none_yet(&c.score),
+        status: none_yet(&c.status),
+        tested_on: date(c.test_date.as_deref()),
+        isat_code: isat_code.to_owned(),
+    }
+}
+
+pub fn test_result(t: WireTestResult) -> TestResult {
+    TestResult {
+        id: t.id,
+        course_code: t.course.as_ref().map(|c| c.abbreviation.clone()),
+        course: t.course.map(|c| c.name),
+        test: t.description,
+        grade: t.result,
+        status: t.status,
+        current: t.current_situation,
+        tested_on: date(t.test_date.as_deref()),
+        modified_at: local(t.last_modified.as_deref()),
+    }
+}
+
+pub fn news(n: WireNews) -> NewsItem {
+    NewsItem {
+        id: n.id,
+        kind: NewsKind::News,
+        title: n.title.trim().to_owned(),
+        text: html_text(n.content.as_deref()).or_else(|| trimmed(n.lead.as_deref())),
+        published_at: local(Some(&n.publication_date)),
+        url: trimmed(n.url.as_deref()),
+        urgent: n.urgent,
+        read: None,
+        audience: trimmed(n.target.as_deref()),
+        category: trimmed(n.message_type.as_deref()),
+    }
+}
+
+pub fn announcement(a: WireAnnouncement) -> NewsItem {
+    let targets: Vec<String> = a.targets.into_iter().flatten().collect();
+    NewsItem {
+        id: a.id,
+        kind: NewsKind::Announcement,
+        title: a.title.trim().to_owned(),
+        text: html_text(a.content.as_deref()),
+        published_at: local(Some(&a.last_modified)),
+        url: None,
+        urgent: a.urgent,
+        read: None,
+        audience: (!targets.is_empty()).then(|| targets.join("; ")),
+        category: trimmed(a.source.as_deref()).or_else(|| trimmed(a.message_type.as_deref())),
+    }
+}
+
+pub fn message(m: WireMessage) -> NewsItem {
+    NewsItem {
+        id: m.user_message_id.unwrap_or_default(),
+        kind: NewsKind::Message,
+        title: m.title.trim().to_owned(),
+        text: trimmed(Some(&m.message)),
+        published_at: local(Some(&m.created_at)),
+        url: None,
+        urgent: false,
+        read: Some(m.read),
+        audience: None,
+        category: trimmed(m.communication_subject.as_deref()),
+    }
+}
+
+/// Newest first; items without a time last.
+pub fn newest_first(items: &mut [NewsItem]) {
+    items.sort_by(|a, b| b.published_at.cmp(&a.published_at));
+}
+
+#[cfg(test)]
+mod tests {
+    use super::*;
+
+    #[test]
+    fn timetable_text_loses_its_trailing_separators() {
+        assert_eq!(clean("BC1 3.2a , ."), "BC1 3.2a");
+        assert_eq!(clean("Kerstvakantie   "), "Kerstvakantie");
+        assert_eq!(clean("Winnovation , "), "Winnovation");
+        assert_eq!(clean(" , ."), "");
+    }
+
+    #[test]
+    fn dates_and_times() {
+        assert_eq!(
+            date(Some("2026-11-06T00:00:00Z")).as_deref(),
+            Some("2026-11-06")
+        );
+        assert_eq!(date(Some("2026")), None);
+        assert_eq!(
+            local(Some("2026-12-01T09:30:00Z")).as_deref(),
+            Some("2026-12-01T10:30")
+        );
+        assert_eq!(local(Some("morgen")).as_deref(), Some("morgen"));
+        assert_eq!(local(Some(" ")), None);
+    }
+}
PATCH
```

- [ ] **Step 4: Run the tests**

Run: `cargo test -p wh-mijn && cargo test -p wh-auth --lib endpoints`
Expected: `wh-mijn` unit 2, `parse` 7 passed; `endpoints` 3 passed.

- [ ] **Step 5: Check the workspace**

Run: `cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`
Expected: no warnings; 441 tests pass.

- [ ] **Step 6: Commit**

```bash
git add Cargo.toml Cargo.lock crates/wh-auth crates/wh-mijn/Cargo.toml crates/wh-mijn/src crates/wh-mijn/tests/parse.rs
git commit -m "feat(wh-mijn): GraphQL envelope, typed errors, wire shapes and pure conversions on anonymised fixtures

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```


### Task 2: `MijnClient`: schedule, study progress, official results, news

The client on the shared session. `query` POSTs one document with the session's token, `X-App-Version` and `Origin` to `Endpoints::mijn_api`; HTTP 401 is `SignedOut` (one silent renewal: refresh token, else Entra SSO, never 2FA); another non-2xx is `Upstream` unless its body is a GraphQL error. The `windesheimId` is read from `me` once per client (shared by clones). `schedule(from, to)`: local dates, default today + 6 days, at most 92, sent as the UTC of local midnights with `sources: All`; sorted by start; unknown union members named in `unknown_kinds`. `official_results(course)`: the WOS chain in one closure; a `course` filter that matches nothing is `NotFound` with the course names. `news(kind, since)`: news (20 items), announcements (pages of 20, at most 5, stopping at a page older than `since`), personal messages; filtered by `since`, newest first. A bad argument is `Invalid` and asks nothing. Brightspace's private date helpers move to `wh_http::clock` so all sources share them.

**Files:**
- Create: `crates/wh-mijn/src/client.rs`
- Modify: `crates/wh-mijn/{Cargo.toml,src/lib.rs,src/error.rs}`, `crates/wh-http/src/clock.rs`, `crates/wh-brightspace/src/client.rs`
- Test: `crates/wh-mijn/tests/common/mod.rs`, `crates/wh-mijn/tests/client.rs`; unit test in `clock.rs`

**Interfaces:**
- Consumes: `wh_session::{SessionManager::with_session, Site { mijn_token, http }, Site::endpoints, step_try}`; Task 1.
- Produces:
  - `wh_http::clock::{day_number(&str) -> Option<i64>, local_midnight(i64) -> Option<i64>}` (moved from `wh-brightspace`, which now calls them)
  - `MijnError::NotFound(String)`
  - `pub type Answer<T> = wh_session::Answer<T, MijnError>; pub type Outcome<T> = wh_session::Outcome<T, MijnError>;`
  - `MijnClient<S: SecretStore + 'static>` (`Clone`): `new(Arc<SessionManager<S>>) -> Self`, `manager(&self) -> &SessionManager<S>`, `with_clock(self, fn() -> i64) -> Self`, `async me(&self) -> Outcome<Me>`, `async schedule(&self, from: Option<&str>, to: Option<&str>) -> Outcome<Schedule>`, `async study_progress(&self) -> Outcome<Vec<Study>>`, `async official_results(&self, course: Option<&str>) -> Outcome<OfficialResults>`, `async news(&self, kind: Option<NewsKind>, since: Option<&str>) -> Outcome<Vec<NewsItem>>`
  - crate-internal: `query<T>(&Site, &'static str, &str, serde_json::Value) -> Step<T>`, `mijn_try!`

- [ ] **Step 1: Write the failing tests**

```bash
git apply --ignore-whitespace <<'PATCH'
diff --git a/crates/wh-mijn/tests/client.rs b/crates/wh-mijn/tests/client.rs
new file mode 100644
index 0000000..43d3137
--- /dev/null
+++ b/crates/wh-mijn/tests/client.rs
@@ -0,0 +1,282 @@
+//! The mijn.windesheim client against wiremock: headers, variables, the WOS query chain, paging,
+//! errors and the token renewal on 401.
+
+mod common;
+
+use common::{API, answer, bodies, client, fixture, json};
+use serde_json::json;
+use wh_mijn::{ActivityKind, MijnError, NewsKind};
+use wh_session::Renewal;
+use wiremock::matchers::{body_string_contains, header, method, path};
+use wiremock::{Mock, MockServer, ResponseTemplate};
+
+#[tokio::test]
+async fn schedule_sends_token_version_and_the_local_week_in_utc() {
+    let server = MockServer::start().await;
+    Mock::given(method("POST"))
+        .and(path(API))
+        .and(header("authorization", "Bearer AT"))
+        .and(header("x-app-version", "3.0.0"))
+        .and(body_string_contains("query Schedule"))
+        .respond_with(json(fixture("schedule.json")))
+        .mount(&server)
+        .await;
+    let dir = tempfile::tempdir().unwrap();
+    let answer = client(&server, dir.path())
+        .schedule(None, None)
+        .await
+        .unwrap();
+    assert_eq!(answer.renewal, Renewal::None);
+    let s = answer.result.unwrap();
+    assert_eq!(
+        (s.from.as_str(), s.to.as_str()),
+        ("2026-12-02", "2026-12-08")
+    );
+    assert_eq!(s.activities.len(), 5);
+    assert_eq!(
+        s.activities[0].starts_at.as_deref(),
+        Some("2026-12-01T10:30")
+    );
+    assert!(s.unknown_kinds.is_empty());
+    let sent = bodies(&server).await;
+    assert_eq!(
+        sent[0]["variables"],
+        json!({
+            "from": "2026-12-01T23:00:00.000Z",
+            "to": "2026-12-08T23:00:00.000Z",
+            "sources": "All"
+        })
+    );
+    let origin = server.received_requests().await.unwrap()[0]
+        .headers
+        .get("origin")
+        .map(|v| v.to_str().unwrap().to_owned());
+    assert_eq!(origin.as_deref(), Some(server.uri().as_str()));
+}
+
+#[tokio::test]
+async fn a_bad_schedule_range_asks_nothing() {
+    let server = MockServer::start().await;
+    let dir = tempfile::tempdir().unwrap();
+    let c = client(&server, dir.path());
+    for (from, to, want) in [
+        (Some("2-12-2026"), None, "not a date"),
+        (Some("2026-12-10"), Some("2026-12-01"), "before"),
+        (Some("2026-01-01"), Some("2026-12-31"), "at most 92 days"),
+    ] {
+        let e = c.schedule(from, to).await.unwrap().result.unwrap_err();
+        assert!(
+            matches!(&e, MijnError::Invalid(m) if m.contains(want)),
+            "{e:?}"
+        );
+    }
+    assert!(server.received_requests().await.unwrap().is_empty());
+}
+
+async fn wos(server: &MockServer) {
+    answer(server, "query Me {", "me.json").await;
+    answer(server, "query Progress", "study_progress.json").await;
+    answer(server, "query Courses", "course_results.json").await;
+    answer(server, "query Tests", "test_results.json").await;
+    answer(server, "query Latest", "latest_test_results.json").await;
+}
+
+#[tokio::test]
+async fn official_results_follow_the_wos_chain_and_remember_the_id() {
+    let server = MockServer::start().await;
+    wos(&server).await;
+    let dir = tempfile::tempdir().unwrap();
+    let c = client(&server, dir.path());
+    let r = c.official_results(None).await.unwrap().result.unwrap();
+    assert_eq!(r.courses.len(), 1);
+    assert_eq!(r.courses[0].isat_code, "30020");
+    assert_eq!(r.tests.len(), 2);
+    assert_eq!(r.latest.len(), 1);
+    let sent = bodies(&server).await;
+    let tests = sent
+        .iter()
+        .find(|b| b["query"].as_str().unwrap().contains("query Tests"))
+        .unwrap();
+    assert_eq!(
+        tests["variables"],
+        json!({ "id": "s1234567", "isat": "30020", "course": "V.ICTBC1" })
+    );
+    // a second call asks `me` no more
+    let progress = c.study_progress().await.unwrap().result.unwrap();
+    assert_eq!(progress[0].ects_total, 240);
+    let me_calls = bodies(&server)
+        .await
+        .iter()
+        .filter(|b| b["query"].as_str().unwrap().contains("query Me {"))
+        .count();
+    assert_eq!(me_calls, 1);
+}
+
+#[tokio::test]
+async fn an_unknown_course_names_the_courses() {
+    let server = MockServer::start().await;
+    wos(&server).await;
+    let dir = tempfile::tempdir().unwrap();
+    let e = client(&server, dir.path())
+        .official_results(Some("wiskunde"))
+        .await
+        .unwrap()
+        .result
+        .unwrap_err();
+    assert!(
+        matches!(&e, MijnError::NotFound(m) if m.contains("Basisconcepten ICT 1 (V.ICTBC1)")),
+        "{e:?}"
+    );
+    let r = client(&server, dir.path())
+        .official_results(Some("ictbc1"))
+        .await
+        .unwrap()
+        .result
+        .unwrap();
+    assert_eq!(r.courses.len(), 1);
+}
+
+#[tokio::test]
+async fn news_reads_every_announcement_page_and_the_messages() {
+    let server = MockServer::start().await;
+    answer(&server, "query News", "news.json").await;
+    Mock::given(method("POST"))
+        .and(path(API))
+        .and(body_string_contains("query Announcements"))
+        .and(body_string_contains("\"after\":null"))
+        .respond_with(json(fixture("announcements.json")))
+        .mount(&server)
+        .await;
+    Mock::given(method("POST"))
+        .and(path(API))
+        .and(body_string_contains("V0RILkFOTi0xNDg="))
+        .respond_with(json(fixture("announcements_page2.json")))
+        .mount(&server)
+        .await;
+    answer(&server, "query Me {", "me.json").await;
+    answer(&server, "query Messages", "user_messages.json").await;
+    let dir = tempfile::tempdir().unwrap();
+    let c = client(&server, dir.path());
+    let all = c.news(None, None).await.unwrap().result.unwrap();
+    assert_eq!(all.len(), 2 + 3 + 1);
+    assert!(
+        all.windows(2)
+            .all(|w| w[0].published_at >= w[1].published_at)
+    );
+    let since = c
+        .news(None, Some("2026-11-27"))
+        .await
+        .unwrap()
+        .result
+        .unwrap();
+    assert!(
+        since
+            .iter()
+            .all(|i| i.published_at.as_deref() >= Some("2026-11-27"))
+    );
+    assert!(!since.iter().any(|i| i.kind == NewsKind::Message));
+    let before = server.received_requests().await.unwrap().len();
+    let only = c
+        .news(Some(NewsKind::News), None)
+        .await
+        .unwrap()
+        .result
+        .unwrap();
+    assert!(only.iter().all(|i| i.kind == NewsKind::News));
+    assert_eq!(server.received_requests().await.unwrap().len(), before + 1);
+}
+
+#[tokio::test]
+async fn graphql_errors_reach_the_caller() {
+    let server = MockServer::start().await;
+    Mock::given(method("POST"))
+        .and(path(API))
+        .respond_with(json(fixture("error_outdated.json")))
+        .mount(&server)
+        .await;
+    let dir = tempfile::tempdir().unwrap();
+    let e = client(&server, dir.path())
+        .me()
+        .await
+        .unwrap()
+        .result
+        .unwrap_err();
+    assert!(matches!(e, MijnError::Outdated(_)), "{e:?}");
+    let server = MockServer::start().await;
+    Mock::given(method("POST"))
+        .and(path(API))
+        .respond_with(ResponseTemplate::new(502).set_body_string("Bad Gateway"))
+        .mount(&server)
+        .await;
+    let e = client(&server, dir.path())
+        .me()
+        .await
+        .unwrap()
+        .result
+        .unwrap_err();
+    assert_eq!(
+        e,
+        MijnError::Upstream {
+            status: 502,
+            what: "me"
+        }
+    );
+}
+
+#[tokio::test]
+async fn a_401_renews_the_token_once_and_retries() {
+    let server = MockServer::start().await;
+    Mock::given(method("POST"))
+        .and(path(API))
+        .and(header("authorization", "Bearer AT"))
+        .respond_with(ResponseTemplate::new(401))
+        .mount(&server)
+        .await;
+    Mock::given(method("POST"))
+        .and(path("/tenant/oauth2/v2.0/token"))
+        .and(body_string_contains("refresh_token=rt"))
+        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
+            "access_token": "AT2", "refresh_token": "rt", "expires_in": 3600, "scope": "s"
+        })))
+        .expect(1)
+        .mount(&server)
+        .await;
+    for (needle, name) in [
+        ("query Me {", "me.json"),
+        ("query Progress", "study_progress.json"),
+    ] {
+        Mock::given(method("POST"))
+            .and(path(API))
+            .and(header("authorization", "Bearer AT2"))
+            .and(body_string_contains(needle))
+            .respond_with(json(fixture(name)))
+            .mount(&server)
+            .await;
+    }
+    let dir = tempfile::tempdir().unwrap();
+    let answer = client(&server, dir.path()).study_progress().await.unwrap();
+    assert_eq!(answer.renewal, Renewal::Silent);
+    assert_eq!(answer.result.unwrap()[0].isat_code, "30020");
+}
+
+#[tokio::test]
+async fn kinds_of_activity_are_named() {
+    let server = MockServer::start().await;
+    answer(&server, "query Schedule", "schedule_synthetic.json").await;
+    let dir = tempfile::tempdir().unwrap();
+    let s = client(&server, dir.path())
+        .schedule(Some("2027-01-18"), Some("2027-01-31"))
+        .await
+        .unwrap()
+        .result
+        .unwrap();
+    let kinds: Vec<ActivityKind> = s.activities.iter().map(|a| a.kind).collect();
+    assert_eq!(
+        kinds,
+        vec![
+            ActivityKind::Test,
+            ActivityKind::Lesson,
+            ActivityKind::Counselling
+        ]
+    );
+}
diff --git a/crates/wh-mijn/tests/common/mod.rs b/crates/wh-mijn/tests/common/mod.rs
new file mode 100644
index 0000000..ac50f6c
--- /dev/null
+++ b/crates/wh-mijn/tests/common/mod.rs
@@ -0,0 +1,78 @@
+//! A session with a valid mijn token, and the GraphQL endpoint on wiremock.
+#![allow(dead_code)]
+
+use std::sync::Arc;
+
+use wh_auth::Endpoints;
+use wh_mijn::MijnClient;
+use wh_session::{MemoryStore, SecretStore, SessionManager, password_key};
+use wiremock::matchers::{body_string_contains, method, path};
+use wiremock::{Mock, MockServer, ResponseTemplate};
+
+pub const ACCOUNT: &str = "s1234567@student.windesheim.nl";
+pub const KEY: [u8; 32] = [5; 32];
+pub const API: &str = "/api/graphql";
+
+pub fn fixture(name: &str) -> String {
+    let p = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
+    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{p}: {e}"))
+}
+
+pub fn token(access: &str, expires_in: u64) -> wh_auth::TokenSet {
+    wh_auth::TokenSet {
+        access_token: access.into(),
+        refresh_token: Some("rt".into()),
+        expires_at: wh_auth::entra::now() + expires_in,
+        scope: "s".into(),
+    }
+}
+
+/// A manager whose stored session has a mijn token `AT` valid for an hour.
+pub fn manager(server: &MockServer, dir: &std::path::Path) -> SessionManager<MemoryStore> {
+    let ep = Endpoints::for_base(&server.uri().parse().unwrap());
+    let data = wh_session::SessionData {
+        cookies: String::new(),
+        mijn_token: Some(token("AT", 3600)),
+        logged_in_at: Some(1),
+    };
+    wh_session::SessionFile::new(dir).save(&KEY, &data).unwrap();
+    let store = MemoryStore::default();
+    store.set(wh_session::SESSION_KEY, &KEY).unwrap();
+    store.set(&password_key(ACCOUNT), b"pw").unwrap();
+    SessionManager::new(store, dir, ep, ACCOUNT.into())
+}
+
+/// 2026-12-02 08:30 UTC (09:30 in Amsterdam).
+pub fn fixed_unix() -> i64 {
+    1_796_200_200
+}
+
+pub fn client(server: &MockServer, dir: &std::path::Path) -> MijnClient<MemoryStore> {
+    MijnClient::new(Arc::new(manager(server, dir))).with_clock(fixed_unix)
+}
+
+pub fn json(body: String) -> ResponseTemplate {
+    ResponseTemplate::new(200).set_body_raw(body.into_bytes(), "application/json")
+}
+
+/// Answer the query whose document contains `needle` with the fixture `name`.
+pub async fn answer(server: &MockServer, needle: &str, name: &str) {
+    Mock::given(method("POST"))
+        .and(path(API))
+        .and(body_string_contains(needle))
+        .respond_with(json(fixture(name)))
+        .mount(server)
+        .await;
+}
+
+/// Every GraphQL request the server received, as JSON bodies.
+pub async fn bodies(server: &MockServer) -> Vec<serde_json::Value> {
+    server
+        .received_requests()
+        .await
+        .unwrap()
+        .iter()
+        .filter(|r| r.url.path() == API)
+        .map(|r| serde_json::from_slice(&r.body).unwrap())
+        .collect()
+}
PATCH
```

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p wh-mijn --test client`
Expected: compile errors, first: unresolved import `wh_mijn::MijnClient`; also no variant `NotFound` for `MijnError`.

- [ ] **Step 3: Implement**

```bash
git apply --ignore-whitespace <<'PATCH'
diff --git a/crates/wh-brightspace/src/client.rs b/crates/wh-brightspace/src/client.rs
index f57cf23..5d652af 100644
--- a/crates/wh-brightspace/src/client.rs
+++ b/crates/wh-brightspace/src/client.rs
@@ -477,7 +477,7 @@ impl<S: SecretStore + 'static> BsClient<S> {
         let day = |s: Option<&str>, name: &str| -> Result<Option<i64>, BsError> {
             match s.map(str::trim).filter(|s| !s.is_empty()) {
                 None => Ok(None),
-                Some(s) => day_number(s).map(Some).ok_or_else(|| {
+                Some(s) => clock::day_number(s).map(Some).ok_or_else(|| {
                     BsError::Invalid(format!("`{name}` {s:?} is not a date like 2026-12-02"))
                 }),
             }
@@ -485,7 +485,7 @@ impl<S: SecretStore + 'static> BsClient<S> {
         // whole local days; the range ends at the local midnight after the last day, so a day
         // of 23 or 25 hours (DST) is still read completely
         let first = match day(from, "from") {
-            Ok(d) => d.unwrap_or_else(|| day_number(&today[..10]).unwrap_or_default()),
+            Ok(d) => d.unwrap_or_else(|| clock::day_number(&today[..10]).unwrap_or_default()),
             Err(e) => return Ok(failed(e)),
         };
         let last = match day(to, "to") {
@@ -501,7 +501,10 @@ impl<S: SecretStore + 'static> BsClient<S> {
                 "at most {CALENDAR_MAX_DAYS} days per call"
             )));
         }
-        let (Some(start), Some(end)) = (local_midnight(first), local_midnight(last + 1)) else {
+        let (Some(start), Some(end)) = (
+            clock::local_midnight(first),
+            clock::local_midnight(last + 1),
+        ) else {
             return Ok(invalid("the date range is out of range".into()));
         };
         let (start, end) = (clock::utc_text(start), clock::utc_text(end));
@@ -532,26 +535,6 @@ impl<S: SecretStore + 'static> BsClient<S> {
     }
 }
 
-/// The day number (days since 1970-01-01) of `YYYY-MM-DD`.
-fn day_number(s: &str) -> Option<i64> {
-    if s.len() != 10 {
-        return None;
-    }
-    clock::unix_from_local(s)?;
-    let (y, m, d) = (s.get(..4)?, s.get(5..7)?, s.get(8..)?);
-    Some(clock::days_from_civil(
-        y.parse().ok()?,
-        m.parse().ok()?,
-        d.parse().ok()?,
-    ))
-}
-
-/// Unix time of local midnight at the start of day number `days`.
-fn local_midnight(days: i64) -> Option<i64> {
-    let (y, m, d) = clock::civil(days);
-    clock::unix_from_local(&format!("{y:04}-{m:02}-{d:02}"))
-}
-
 /// An answer that is an invalid argument (nothing was asked of Brightspace).
 fn invalid<T>(why: String) -> Answer<T> {
     failed(BsError::Invalid(why))
diff --git a/crates/wh-http/src/clock.rs b/crates/wh-http/src/clock.rs
index 83d3e15..c2d0c66 100644
--- a/crates/wh-http/src/clock.rs
+++ b/crates/wh-http/src/clock.rs
@@ -167,6 +167,26 @@ pub fn unix_from_local(text: &str) -> Option<i64> {
     Some(naive - offset)
 }
 
+/// The day number (days since 1970-01-01) of a local date `YYYY-MM-DD`; `None` for anything else.
+pub fn day_number(s: &str) -> Option<i64> {
+    if s.len() != 10 {
+        return None;
+    }
+    unix_from_local(s)?;
+    let (y, m, d) = (s.get(..4)?, s.get(5..7)?, s.get(8..)?);
+    Some(days_from_civil(
+        y.parse().ok()?,
+        m.parse().ok()?,
+        d.parse().ok()?,
+    ))
+}
+
+/// Unix time of local (Dutch) midnight at the start of day number `days`.
+pub fn local_midnight(days: i64) -> Option<i64> {
+    let (y, m, d) = civil(days);
+    unix_from_local(&format!("{y:04}-{m:02}-{d:02}"))
+}
+
 /// A UTC time from Brightspace as local Dutch time (`2026-10-30T17:00`).
 pub fn local_from_utc(text: &str) -> Option<String> {
     unix_from_utc(text).map(amsterdam_local)
@@ -176,6 +196,26 @@ pub fn local_from_utc(text: &str) -> Option<String> {
 mod tests {
     use super::*;
 
+    #[test]
+    fn day_numbers_and_local_midnights() {
+        assert_eq!(day_number("1970-01-02"), Some(1));
+        assert_eq!(day_number("2026-12-02"), Some(days_from_civil(2026, 12, 2)));
+        assert_eq!(day_number("2026-12-2"), None);
+        assert_eq!(day_number("2026-13-01"), None);
+        // winter: midnight in Amsterdam is 23:00 UTC the day before
+        let d = day_number("2026-12-02").unwrap();
+        assert_eq!(
+            local_midnight(d).map(utc_text).as_deref(),
+            Some("2026-12-01T23:00:00.000Z")
+        );
+        // summer: 22:00 UTC
+        let d = day_number("2026-07-01").unwrap();
+        assert_eq!(
+            local_midnight(d).map(utc_text).as_deref(),
+            Some("2026-06-30T22:00:00.000Z")
+        );
+    }
+
     #[test]
     fn local_time_rolls_over_the_year() {
         let unix = days_from_civil(2026, 12, 31) * 86_400 + 23 * 3600 + 30 * 60;
diff --git a/crates/wh-mijn/Cargo.toml b/crates/wh-mijn/Cargo.toml
index 25816d8..d8a84e0 100644
--- a/crates/wh-mijn/Cargo.toml
+++ b/crates/wh-mijn/Cargo.toml
@@ -13,6 +13,7 @@ live = []
 wh-http.workspace = true
 wh-session.workspace = true
 url.workspace = true
+reqwest.workspace = true
 tokio.workspace = true
 serde.workspace = true
 serde_json.workspace = true
diff --git a/crates/wh-mijn/src/client.rs b/crates/wh-mijn/src/client.rs
new file mode 100644
index 0000000..b147407
--- /dev/null
+++ b/crates/wh-mijn/src/client.rs
@@ -0,0 +1,424 @@
+//! The mijn.windesheim client. Every public read runs in one
+//! [`SessionManager::with_session`] closure (one session lock per tool call): the session
+//! manager hands over a valid Entra token (refreshing it silently when needed), and an HTTP 401
+//! from the API is [`SessionError::SignedOut`], so `with_session` renews the token once and
+//! retries.
+
+use std::sync::{Arc, Mutex};
+
+use serde::de::DeserializeOwned;
+use serde_json::{Value, json};
+use wh_http::{HttpError, clock};
+use wh_session::{SecretStore, SessionError, SessionManager, Site, Source};
+
+use crate::error::MijnError;
+use crate::graphql::{
+    self, APP_VERSION, AnnouncementsData, CourseResultsData, LatestTestResultsData, MeData,
+    MessagesData, NewsData, ProgressData, ScheduleData, TestResultsData,
+};
+use crate::model::{Me, NewsItem, NewsKind, OfficialResults, Schedule, Study};
+use crate::parse;
+
+/// The default timetable range: this many days from `from`.
+const SCHEDULE_DAYS: i64 = 7;
+/// The longest timetable range one call reads.
+const SCHEDULE_MAX_DAYS: i64 = 92;
+/// News items asked for (the API returns the newest).
+const NEWS_ITEMS: i64 = 20;
+/// Announcements per page, and at most this many pages.
+const ANNOUNCEMENT_PAGE: i64 = 20;
+const ANNOUNCEMENT_PAGES: usize = 5;
+
+/// mijn.windesheim's answer once the session worked, and how the session was obtained.
+pub type Answer<T> = wh_session::Answer<T, MijnError>;
+/// Session problems (outer) apart from mijn.windesheim's own answer (inner).
+pub type Outcome<T> = wh_session::Outcome<T, MijnError>;
+/// What a closure passed to `with_session` returns.
+pub(crate) type Step<T> = wh_session::Step<T, MijnError>;
+/// `?` for the inner `Result` of a [`Step`].
+pub(crate) use wh_session::step_try as mijn_try;
+
+pub struct MijnClient<S: SecretStore + 'static> {
+    manager: Arc<SessionManager<S>>,
+    now: fn() -> i64,
+    /// The student's `windesheimId` once `me` named it (it does not change).
+    id: Arc<Mutex<Option<String>>>,
+}
+
+impl<S: SecretStore + 'static> Clone for MijnClient<S> {
+    fn clone(&self) -> Self {
+        Self {
+            manager: self.manager.clone(),
+            now: self.now,
+            id: self.id.clone(),
+        }
+    }
+}
+
+/// POST one GraphQL query with the session's token: 401 → `SignedOut`; the answer's `data` as
+/// `T`, or mijn.windesheim's error.
+pub(crate) async fn query<T: DeserializeOwned>(
+    site: &Site,
+    what: &'static str,
+    document: &str,
+    variables: Value,
+) -> Step<T> {
+    let token = site
+        .mijn_token
+        .as_ref()
+        .map(|t| t.access_token.clone())
+        .ok_or(SessionError::SignedOut)?;
+    let ep = site.endpoints();
+    let origin = ep
+        .mijn
+        .origin
+        .clone()
+        .unwrap_or_else(|| "https://mijn.windesheim.nl".into());
+    let response = site
+        .http
+        .client()
+        .post(ep.mijn_api.clone())
+        .bearer_auth(token)
+        .header("X-App-Version", APP_VERSION)
+        .header("Origin", origin)
+        .json(&json!({ "query": document, "variables": variables }))
+        .send()
+        .await
+        .map_err(HttpError::from)?;
+    let status = response.status().as_u16();
+    if status == 401 {
+        return Err(SessionError::SignedOut);
+    }
+    let body = response.text().await.map_err(HttpError::from)?;
+    if !(200..300).contains(&status) {
+        // a GraphQL error may come with another status; anything else is the API's trouble
+        return Ok(Err(match graphql::decode::<Value>(what, &body) {
+            Err(e @ (MijnError::NotAuthorized { .. } | MijnError::Graphql { .. })) => e,
+            Err(e @ MijnError::Outdated(_)) => e,
+            _ => MijnError::Upstream { status, what },
+        }));
+    }
+    Ok(graphql::decode(what, &body))
+}
+
+/// A local date argument (`2026-12-02`) as a day number.
+fn day(s: Option<&str>, name: &str) -> Result<Option<i64>, MijnError> {
+    match s.map(str::trim).filter(|s| !s.is_empty()) {
+        None => Ok(None),
+        Some(s) => clock::day_number(s).map(Some).ok_or_else(|| {
+            MijnError::Invalid(format!("`{name}` {s:?} is not a date like 2026-12-02"))
+        }),
+    }
+}
+
+/// `since` (a local date or time) as local text to compare with `published_at`.
+fn since_text(since: Option<&str>) -> Result<Option<String>, MijnError> {
+    match since.map(str::trim).filter(|s| !s.is_empty()) {
+        None => Ok(None),
+        Some(s) => clock::unix_from_local(s)
+            .map(|t| Some(clock::amsterdam_local(t)))
+            .ok_or_else(|| {
+                MijnError::Invalid(format!("`since` {s:?} is not a date like 2026-11-01"))
+            }),
+    }
+}
+
+/// mijn.windesheim's answer `e` without a session step.
+fn failed<T>(e: MijnError) -> Answer<T> {
+    wh_session::Answer {
+        result: Err(e),
+        renewal: wh_session::Renewal::None,
+    }
+}
+
+impl<S: SecretStore + 'static> MijnClient<S> {
+    pub fn new(manager: Arc<SessionManager<S>>) -> Self {
+        Self {
+            manager,
+            now: clock::unix_now,
+            id: Arc::default(),
+        }
+    }
+
+    pub fn manager(&self) -> &SessionManager<S> {
+        &self.manager
+    }
+
+    /// The clock (Unix seconds) for the default timetable range; tests fix it.
+    pub fn with_clock(mut self, now: fn() -> i64) -> Self {
+        self.now = now;
+        self
+    }
+
+    async fn read<T, F, Fut>(&self, f: F) -> Outcome<T>
+    where
+        F: FnMut(Site) -> Fut,
+        Fut: Future<Output = Step<T>>,
+    {
+        let (result, renewal) = self.manager.with_session(Source::Mijn, f).await?;
+        Ok(wh_session::Answer { result, renewal })
+    }
+
+    /// The student's `windesheimId`: remembered, else from `me`.
+    async fn windesheim_id(&self, site: &Site) -> Step<String> {
+        if let Some(id) = self.id.lock().ok().and_then(|g| g.clone()) {
+            return Ok(Ok(id));
+        }
+        let me: MeData = mijn_try!(query(site, "me", graphql::ME, json!({})).await?);
+        let id = me.me.profile.windesheim_id;
+        if let Ok(mut g) = self.id.lock() {
+            *g = Some(id.clone());
+        }
+        Ok(Ok(id))
+    }
+
+    /// The student as `me` names them.
+    pub async fn me(&self) -> Outcome<Me> {
+        self.read(move |site| async move {
+            let me: MeData = mijn_try!(query(&site, "me", graphql::ME, json!({})).await?);
+            Ok(Ok(Me {
+                windesheim_id: me.me.profile.windesheim_id,
+                display_name: me.me.profile.display_name,
+            }))
+        })
+        .await
+    }
+
+    /// The timetable from `from` to `to` (local dates, inclusive; default: today and the next 6
+    /// days; at most 92 days), every kind of entry (`sources: All`), by start time.
+    pub async fn schedule(&self, from: Option<&str>, to: Option<&str>) -> Outcome<Schedule> {
+        let today = clock::amsterdam_local((self.now)());
+        let first = match day(from, "from") {
+            Ok(d) => d.unwrap_or_else(|| clock::day_number(&today[..10]).unwrap_or_default()),
+            Err(e) => return Ok(failed(e)),
+        };
+        let last = match day(to, "to") {
+            Ok(Some(d)) => d,
+            Ok(None) => first + SCHEDULE_DAYS - 1,
+            Err(e) => return Ok(failed(e)),
+        };
+        if last < first {
+            return Ok(failed(MijnError::Invalid("`to` is before `from`".into())));
+        }
+        if last - first + 1 > SCHEDULE_MAX_DAYS {
+            return Ok(failed(MijnError::Invalid(format!(
+                "at most {SCHEDULE_MAX_DAYS} days per call"
+            ))));
+        }
+        let (Some(start), Some(end)) = (
+            clock::local_midnight(first),
+            clock::local_midnight(last + 1),
+        ) else {
+            return Ok(failed(MijnError::Invalid(
+                "the date range is out of range".into(),
+            )));
+        };
+        let date = |d: i64| {
+            let (y, m, dd) = clock::civil(d);
+            format!("{y:04}-{m:02}-{dd:02}")
+        };
+        let (from_day, to_day) = (date(first), date(last));
+        let variables = json!({
+            "from": clock::utc_text(start),
+            "to": clock::utc_text(end),
+            "sources": "All",
+        });
+        let variables = &variables;
+        let (from_day, to_day) = (&from_day, &to_day);
+        self.read(move |site| async move {
+            let data: ScheduleData =
+                mijn_try!(query(&site, "schedule", graphql::SCHEDULE, variables.clone()).await?);
+            let mut activities = Vec::new();
+            let mut unknown_kinds = Vec::new();
+            for a in data.schedule {
+                let kind = a.typename.clone();
+                match mijn_try!(parse::activity(a)) {
+                    Some(a) => activities.push(a),
+                    None if !unknown_kinds.contains(&kind) => unknown_kinds.push(kind),
+                    None => {}
+                }
+            }
+            activities.sort_by(|a, b| a.starts_at.cmp(&b.starts_at).then(a.id.cmp(&b.id)));
+            Ok(Ok(Schedule {
+                from: from_day.clone(),
+                to: to_day.clone(),
+                activities,
+                unknown_kinds,
+            }))
+        })
+        .await
+    }
+
+    /// Progress (ECTS) per study.
+    pub async fn study_progress(&self) -> Outcome<Vec<Study>> {
+        self.read(move |site| async move {
+            let id = mijn_try!(self.windesheim_id(&site).await?);
+            Ok(studies(&site, &id)
+                .await?
+                .map(|s| s.into_iter().map(parse::study).collect()))
+        })
+        .await
+    }
+
+    /// Official results (Osiris): course results per study, the test results of each course, and
+    /// the latest test results; `course`: only the courses whose code or name contains it.
+    pub async fn official_results(&self, course: Option<&str>) -> Outcome<OfficialResults> {
+        let wanted = course
+            .map(str::trim)
+            .filter(|c| !c.is_empty())
+            .map(str::to_lowercase);
+        let wanted = &wanted;
+        self.read(move |site| async move {
+            let id = mijn_try!(self.windesheim_id(&site).await?);
+            let mut out = OfficialResults {
+                courses: Vec::new(),
+                tests: Vec::new(),
+                latest: Vec::new(),
+            };
+            let matches = |code: &str, name: &str| {
+                wanted.as_ref().is_none_or(|w| {
+                    code.to_lowercase().contains(w.as_str())
+                        || name.to_lowercase().contains(w.as_str())
+                })
+            };
+            let mut seen = Vec::new();
+            for study in mijn_try!(studies(&site, &id).await?) {
+                let vars = json!({ "id": id, "isat": study.isat_code });
+                let data: CourseResultsData =
+                    mijn_try!(query(&site, "course results", graphql::COURSE_RESULTS, vars).await?);
+                for c in data.course_results {
+                    seen.push(format!("{} ({})", c.course_name, c.id));
+                    if !matches(&c.id, &c.course_name) {
+                        continue;
+                    }
+                    let vars = json!({ "id": id, "isat": study.isat_code, "course": c.id });
+                    let tests: TestResultsData =
+                        mijn_try!(query(&site, "test results", graphql::TEST_RESULTS, vars).await?);
+                    out.tests
+                        .extend(tests.test_results.into_iter().map(parse::test_result));
+                    out.courses.push(parse::course_result(c, &study.isat_code));
+                }
+            }
+            if let (Some(w), true) = (wanted, out.courses.is_empty()) {
+                return Ok(Err(MijnError::NotFound(format!(
+                    "no course on mijn.windesheim matches {w:?}; the courses are: {}",
+                    seen.join("; ")
+                ))));
+            }
+            let latest: LatestTestResultsData = mijn_try!(
+                query(
+                    &site,
+                    "latest test results",
+                    graphql::LATEST_TEST_RESULTS,
+                    json!({})
+                )
+                .await?
+            );
+            out.latest = latest
+                .latest_test_results
+                .into_iter()
+                .map(parse::test_result)
+                .filter(|t| {
+                    matches(
+                        t.course_code.as_deref().unwrap_or_default(),
+                        t.course.as_deref().unwrap_or_default(),
+                    )
+                })
+                .collect();
+            Ok(Ok(out))
+        })
+        .await
+    }
+
+    /// News, announcements and personal messages (or one `kind`), newest first; `since`: only
+    /// those published since this local date or time.
+    pub async fn news(
+        &self,
+        kind: Option<NewsKind>,
+        since: Option<&str>,
+    ) -> Outcome<Vec<NewsItem>> {
+        let since = match since_text(since) {
+            Ok(s) => s,
+            Err(e) => return Ok(failed(e)),
+        };
+        let since = &since;
+        let want = move |k: NewsKind| kind.is_none_or(|w| w == k);
+        self.read(move |site| async move {
+            let mut out: Vec<NewsItem> = Vec::new();
+            if want(NewsKind::News) {
+                let data: NewsData = mijn_try!(
+                    query(&site, "news", graphql::NEWS, json!({ "n": NEWS_ITEMS })).await?
+                );
+                out.extend(data.news.into_iter().map(parse::news));
+            }
+            if want(NewsKind::Announcement) {
+                let mut after: Option<String> = None;
+                for _ in 0..ANNOUNCEMENT_PAGES {
+                    let vars = json!({ "first": ANNOUNCEMENT_PAGE, "after": after });
+                    let data: AnnouncementsData = mijn_try!(
+                        query(&site, "announcements", graphql::ANNOUNCEMENTS, vars).await?
+                    );
+                    let Some(page) = data.announcements else {
+                        break;
+                    };
+                    let items: Vec<NewsItem> = page
+                        .items
+                        .unwrap_or_default()
+                        .into_iter()
+                        .flatten()
+                        .map(parse::announcement)
+                        .collect();
+                    // newest first: a page older than `since` ends the reading
+                    let older = since.as_ref().is_some_and(|s| {
+                        items
+                            .iter()
+                            .filter_map(|i| i.published_at.as_ref())
+                            .all(|p| p < s)
+                    });
+                    out.extend(items);
+                    match page
+                        .page_info
+                        .end_cursor
+                        .filter(|_| page.page_info.has_next_page)
+                    {
+                        Some(c) if !older && Some(&c) != after.as_ref() => after = Some(c),
+                        _ => break,
+                    }
+                }
+            }
+            if want(NewsKind::Message) {
+                let id = mijn_try!(self.windesheim_id(&site).await?);
+                let data: MessagesData = mijn_try!(
+                    query(
+                        &site,
+                        "messages",
+                        graphql::USER_MESSAGES,
+                        json!({ "id": id })
+                    )
+                    .await?
+                );
+                out.extend(data.user_messages.into_iter().map(parse::message));
+            }
+            if let Some(s) = since {
+                out.retain(|i| i.published_at.as_ref().is_some_and(|p| p >= s));
+            }
+            parse::newest_first(&mut out);
+            Ok(Ok(out))
+        })
+        .await
+    }
+}
+
+/// The student's studies (`studyProgressWOS`).
+async fn studies(site: &Site, id: &str) -> Step<Vec<graphql::WireStudy>> {
+    let data: ProgressData = mijn_try!(
+        query(
+            site,
+            "study progress",
+            graphql::STUDY_PROGRESS,
+            json!({ "id": id })
+        )
+        .await?
+    );
+    Ok(Ok(data.study_progress_wos))
+}
diff --git a/crates/wh-mijn/src/error.rs b/crates/wh-mijn/src/error.rs
index 02d746a..3503d43 100644
--- a/crates/wh-mijn/src/error.rs
+++ b/crates/wh-mijn/src/error.rs
@@ -27,6 +27,9 @@ pub enum MijnError {
     },
     #[error("mijn.windesheim answered HTTP {status} for {what}")]
     Upstream { status: u16, what: &'static str },
+    /// Nothing matches the call's argument (e.g. no such course).
+    #[error("{0}")]
+    NotFound(String),
     /// An argument of the call is not valid; nothing was asked of mijn.windesheim.
     #[error("{0}")]
     Invalid(String),
diff --git a/crates/wh-mijn/src/lib.rs b/crates/wh-mijn/src/lib.rs
index 42b8a8e..faafd1a 100644
--- a/crates/wh-mijn/src/lib.rs
+++ b/crates/wh-mijn/src/lib.rs
@@ -7,10 +7,12 @@
 //! so results and progress come from the WOS queries (`studyProgressWOS`, `courseResults`,
 //! `testResults`, `latestTestResults`), which take the student's `windesheimId` (from `me`).
 
+pub mod client;
 pub mod error;
 pub mod graphql;
 pub mod model;
 pub mod parse;
 
+pub use client::{Answer, MijnClient, Outcome};
 pub use error::MijnError;
 pub use model::*;
PATCH
```

- [ ] **Step 4: Run the tests**

Run: `cargo test -p wh-mijn && cargo test -p wh-brightspace`
Expected: `wh-mijn` unit 2, `client` 8, `parse` 7 passed; every Brightspace test passes unchanged.

- [ ] **Step 5: Check the workspace**

Run: `cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`
Expected: no warnings; 450 tests pass.

- [ ] **Step 6: Commit**

```bash
git add Cargo.lock crates/wh-http crates/wh-brightspace crates/wh-mijn
git commit -m "feat(wh-mijn): client on the shared session: schedule, study progress, official results, news; day helpers in wh-http

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```


### Task 3: MCP tools `schedule`, `study_progress`, `official_results`, `mijn_news` on their own router

The mijn tools on `mijn_router`, combined with the other routers. Each returns `Json<…Output>` with the data, `notice` and a `message`; errors go through `WhServer::answer` (`MijnError: SourceError`, new `mijn_error_text`). `mijn_news` takes `kind` (`news`/`announcement`/`message`, an enum in the schema) and `since`. The table-driven annotation test lists the four new read-only tools; the server instructions name them.

**Files:**
- Create: `crates/wh-mcp/src/mijn_output.rs`, `crates/wh-mcp/src/mijn_tools.rs`
- Modify: `crates/wh-mcp/{Cargo.toml,src/lib.rs,src/errors.rs,src/server.rs}`
- Test: `crates/wh-mcp/tests/mijn.rs`, `crates/wh-mcp/tests/server.rs` (tool table); unit test in `errors.rs`

**Interfaces:**
- Consumes: Task 2; `WhServer::answer`, `errors::{renewal_notice, SourceError}`, `output::quoted`.
- Produces:
  - `wh_mcp::errors::mijn_error_text(&MijnError, Renewal) -> String`; `impl SourceError for MijnError`
  - `wh_mcp::mijn_output::{ScheduleOutput { #[flatten] schedule, notice, message }, StudyProgressOutput { studies, notice, message }, OfficialResultsOutput { #[flatten] results, notice, message }, MijnNewsOutput { items, notice, message }}`, each with `new(value, notice: Option<String>) -> Self`
  - `wh_mcp::mijn_tools::{ScheduleArgs { from, to }, OfficialResultsArgs { course }, MijnNewsArgs { kind: Option<NewsKind>, since }}`; tools `schedule`, `study_progress`, `official_results`, `mijn_news` (all `read_only_hint = true, destructive_hint = false, idempotent_hint = true, open_world_hint = true`)
  - `Inner::mijn: Result<MijnClient<DynStore>, String>`; `WhServer::mijn(&self) -> Result<&MijnClient<DynStore>, String>`

- [ ] **Step 1: Write the failing tests**

```bash
git apply --ignore-whitespace <<'PATCH'
diff --git a/crates/wh-mcp/tests/mijn.rs b/crates/wh-mcp/tests/mijn.rs
new file mode 100644
index 0000000..da0825c
--- /dev/null
+++ b/crates/wh-mcp/tests/mijn.rs
@@ -0,0 +1,183 @@
+//! The mijn.windesheim tools end to end: an rmcp client over an in-memory pipe, the GraphQL API
+//! on wiremock, the anonymised fixtures of `wh-mijn`.
+
+use std::sync::Arc;
+use std::time::Duration;
+
+use rmcp::ServiceExt;
+use rmcp::model::{CallToolRequestParams, CallToolResult};
+use rmcp::service::{RoleClient, RunningService};
+use serde_json::{Value, json};
+use wh_auth::Endpoints;
+use wh_mcp::{DynStore, Manager, ServerOptions, WhServer};
+use wh_session::{MemoryStore, SecretStore, SessionManager, password_key};
+use wiremock::matchers::{body_string_contains, method, path};
+use wiremock::{Mock, MockServer, ResponseTemplate};
+
+const ACCOUNT: &str = "s1234567@student.windesheim.nl";
+const KEY: [u8; 32] = [6; 32];
+const API: &str = "/api/graphql";
+
+fn fixture(name: &str) -> String {
+    let p = format!(
+        "{}/../wh-mijn/tests/fixtures/{name}",
+        env!("CARGO_MANIFEST_DIR")
+    );
+    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{p}: {e}"))
+}
+
+async fn answer(server: &MockServer, needle: &str, name: &str) {
+    Mock::given(method("POST"))
+        .and(path(API))
+        .and(body_string_contains(needle))
+        .respond_with(
+            ResponseTemplate::new(200).set_body_raw(fixture(name).into_bytes(), "application/json"),
+        )
+        .mount(server)
+        .await;
+}
+
+/// A manager whose stored session has a valid mijn token.
+fn manager(server: &MockServer, dir: &std::path::Path) -> Result<Manager, String> {
+    let ep = Endpoints::for_base(&server.uri().parse().unwrap());
+    let data = wh_session::SessionData {
+        cookies: String::new(),
+        mijn_token: Some(wh_auth::TokenSet {
+            access_token: "AT".into(),
+            refresh_token: None,
+            expires_at: wh_auth::entra::now() + 3600,
+            scope: "s".into(),
+        }),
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
+async fn connect(manager: Result<Manager, String>) -> RunningService<RoleClient, ()> {
+    let (server_io, client_io) = tokio::io::duplex(256 * 1024);
+    let opts = ServerOptions {
+        notify: false,
+        step_wait: Duration::from_secs(5),
+        wait: Duration::from_secs(5),
+        now: fixed_unix,
+        ..ServerOptions::default()
+    };
+    let server = WhServer::new(manager, opts);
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
+async fn schedule_gives_the_week_in_local_time() {
+    let server = MockServer::start().await;
+    answer(&server, "query Schedule", "schedule.json").await;
+    let dir = tempfile::tempdir().unwrap();
+    let client = connect(manager(&server, dir.path())).await;
+    let out = structured(&call(&client, "schedule", json!({})).await).clone();
+    assert_eq!(out["from"], "2026-12-02");
+    assert_eq!(out["to"], "2026-12-08");
+    assert_eq!(out["activities"][0]["starts_at"], "2026-12-01T10:30");
+    assert_eq!(out["activities"][0]["kind"], "lesson");
+    assert_eq!(out["notice"], Value::Null);
+    let message = out["message"].as_str().unwrap();
+    assert!(message.starts_with("5 timetable entries"), "{message}");
+    assert!(message.contains("1 holiday day(s)"), "{message}");
+    let bad = call(&client, "schedule", json!({ "from": "morgen" })).await;
+    assert!(error_text(&bad).contains("not a date"));
+    client.cancel().await.unwrap();
+}
+
+#[tokio::test]
+async fn progress_results_and_news() {
+    let server = MockServer::start().await;
+    answer(&server, "query Me {", "me.json").await;
+    answer(&server, "query Progress", "study_progress.json").await;
+    answer(&server, "query Courses", "course_results.json").await;
+    answer(&server, "query Tests", "test_results.json").await;
+    answer(&server, "query Latest", "latest_test_results.json").await;
+    answer(&server, "query News", "news.json").await;
+    answer(&server, "query Announcements", "announcements_page2.json").await;
+    answer(&server, "query Messages", "user_messages.json").await;
+    let dir = tempfile::tempdir().unwrap();
+    let client = connect(manager(&server, dir.path())).await;
+
+    let out = structured(&call(&client, "study_progress", json!({})).await).clone();
+    assert_eq!(out["studies"][0]["ects_total"], 240);
+    assert_eq!(
+        out["message"],
+        "\"B ICT\": 0 of 240 ECTS (propaedeutic phase 0 of 60)."
+    );
+
+    let out = structured(&call(&client, "official_results", json!({})).await).clone();
+    assert_eq!(out["courses"][0]["id"], "V.ICTBC1");
+    assert_eq!(out["tests"][0]["grade"], "7,5");
+    assert!(out["message"].as_str().unwrap().contains("Osiris"));
+
+    let out = structured(&call(&client, "mijn_news", json!({})).await).clone();
+    assert_eq!(out["items"].as_array().unwrap().len(), 2 + 1 + 1);
+    assert!(
+        out["message"]
+            .as_str()
+            .unwrap()
+            .contains("1 personal message(s) (1 unread)")
+    );
+    let out = structured(&call(&client, "mijn_news", json!({ "kind": "message" })).await).clone();
+    assert_eq!(out["items"][0]["kind"], "message");
+    let bad = call(&client, "mijn_news", json!({ "kind": "mail" })).await;
+    assert_eq!(bad.is_error, Some(true), "{bad:?}");
+    client.cancel().await.unwrap();
+}
+
+#[tokio::test]
+async fn graphql_and_session_errors_are_tool_errors() {
+    let server = MockServer::start().await;
+    Mock::given(method("POST"))
+        .and(path(API))
+        .respond_with(ResponseTemplate::new(200).set_body_raw(
+            fixture("error_authorization.json").into_bytes(),
+            "application/json",
+        ))
+        .mount(&server)
+        .await;
+    let dir = tempfile::tempdir().unwrap();
+    let client = connect(manager(&server, dir.path())).await;
+    let text = error_text(&call(&client, "study_progress", json!({})).await);
+    assert!(
+        text.contains("does not give this student me (AUTHORIZATION)"),
+        "{text}"
+    );
+    client.cancel().await.unwrap();
+}
diff --git a/crates/wh-mcp/tests/server.rs b/crates/wh-mcp/tests/server.rs
index f0a4745..4d03a5d 100644
--- a/crates/wh-mcp/tests/server.rs
+++ b/crates/wh-mcp/tests/server.rs
@@ -181,7 +181,23 @@ const TOOLS: &[(&str, Hints)] = &[
     ("login_wait", (Some(true), None, None, Some(true))),
     // `forget_password` removes the stored password
     ("logout", (Some(false), Some(true), Some(true), Some(false))),
+    (
+        "mijn_news",
+        (Some(true), Some(false), Some(true), Some(true)),
+    ),
+    (
+        "official_results",
+        (Some(true), Some(false), Some(true), Some(true)),
+    ),
+    (
+        "schedule",
+        (Some(true), Some(false), Some(true), Some(true)),
+    ),
     ("status", (Some(true), None, None, Some(true))),
+    (
+        "study_progress",
+        (Some(true), Some(false), Some(true), Some(true)),
+    ),
 ];
 
 #[tokio::test]
@@ -196,6 +212,7 @@ async fn lists_every_tool_with_annotations_and_schemas() {
     assert!(instructions.contains("login_wait"), "{info:?}");
     assert!(instructions.contains("ans_result"), "{info:?}");
     assert!(instructions.contains("bs_download"), "{info:?}");
+    assert!(instructions.contains("official_results"), "{info:?}");
 
     let tools = client.list_all_tools().await.unwrap();
     let mut names: Vec<String> = tools.iter().map(|t| t.name.to_string()).collect();
PATCH
```

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p wh-mcp --test mijn --test server`
Expected: `mijn` fails 3 of 3 with ``called `Result::unwrap()` on an `Err` value: McpError(ErrorData { code: ErrorCode(-32602), message: "tool not found", data: None })`` (cargo stops after this first failing test binary; `server` fails too until the tools exist).

- [ ] **Step 3: Implement**

```bash
git apply --ignore-whitespace <<'PATCH'
diff --git a/crates/wh-mcp/Cargo.toml b/crates/wh-mcp/Cargo.toml
index 73d74e9..6ffe2d8 100644
--- a/crates/wh-mcp/Cargo.toml
+++ b/crates/wh-mcp/Cargo.toml
@@ -11,6 +11,7 @@ wh-auth.workspace = true
 wh-session.workspace = true
 wh-ans.workspace = true
 wh-brightspace.workspace = true
+wh-mijn.workspace = true
 wh-http.workspace = true
 url.workspace = true
 rand.workspace = true
diff --git a/crates/wh-mcp/src/errors.rs b/crates/wh-mcp/src/errors.rs
index eca9794..71749a9 100644
--- a/crates/wh-mcp/src/errors.rs
+++ b/crates/wh-mcp/src/errors.rs
@@ -2,6 +2,7 @@
 
 use wh_ans::AnsError;
 use wh_brightspace::BsError;
+use wh_mijn::MijnError;
 use wh_session::{Renewal, SessionError};
 
 /// Advice when the login lock is held by another windesheim-mcp process.
@@ -73,6 +74,27 @@ impl SourceError for BsError {
     }
 }
 
+impl SourceError for MijnError {
+    fn tool_text(&self, renewal: Renewal) -> String {
+        mijn_error_text(self, renewal)
+    }
+}
+
+/// The text a tool returns for mijn.windesheim's own answer `e` (the session worked).
+pub fn mijn_error_text(e: &MijnError, renewal: Renewal) -> String {
+    let text = match e {
+        MijnError::SiteChanged { .. } => format!(
+            "{e}. mijn.windesheim changed its API; this windesheim-mcp version cannot read this \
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
 /// The text a tool returns for Brightspace's own answer `e` (the session worked).
 pub fn bs_error_text(e: &BsError, renewal: Renewal) -> String {
     let text = match e {
@@ -206,6 +228,28 @@ mod tests {
         );
     }
 
+    #[test]
+    fn mijn_errors_keep_their_text() {
+        let e = MijnError::NotAuthorized {
+            what: "testResultsOrw",
+        };
+        assert_eq!(
+            mijn_error_text(&e, Renewal::Silent),
+            "mijn.windesheim does not give this student testResultsOrw (AUTHORIZATION)"
+        );
+        let changed = MijnError::SiteChanged {
+            what: "schedule",
+            detail: "missing field `schedule`".into(),
+        };
+        let text = mijn_error_text(&changed, Renewal::None);
+        assert!(
+            text.contains("missing field") && text.contains("cannot read"),
+            "{text}"
+        );
+        let outdated = MijnError::Outdated("Je applicatie is verouderd.".into());
+        assert!(mijn_error_text(&outdated, Renewal::None).contains("update"));
+    }
+
     #[test]
     fn a_notice_is_appended_once() {
         let once = with_notice("failed".into(), Some(ANS_RELOGIN_NOTICE));
diff --git a/crates/wh-mcp/src/lib.rs b/crates/wh-mcp/src/lib.rs
index 25fd807..bd6006d 100644
--- a/crates/wh-mcp/src/lib.rs
+++ b/crates/wh-mcp/src/lib.rs
@@ -2,7 +2,8 @@
 //! `logout`), Ans tools (`ans_courses`, `ans_assignments`, `ans_result`, `ans_download`, and
 //! the confirmed writes `ans_upload` and `ans_submit`) and Brightspace tools (`bs_courses`,
 //! `bs_content`, `bs_assignments`, `bs_grades`, `bs_announcements`, `bs_calendar`,
-//! `bs_download`, and the confirmed write `bs_submit`). Each source has its own tool router; the
+//! `bs_download`, and the confirmed write `bs_submit`) and mijn.windesheim tools (`schedule`,
+//! `study_progress`, `official_results`, `mijn_news`). Each source has its own tool router; the
 //! server combines them.
 
 pub mod ans_output;
@@ -13,6 +14,8 @@ pub mod confirm;
 pub mod downloads;
 pub mod errors;
 pub mod job;
+pub mod mijn_output;
+pub mod mijn_tools;
 pub mod output;
 pub mod server;
 pub mod writes;
diff --git a/crates/wh-mcp/src/mijn_output.rs b/crates/wh-mcp/src/mijn_output.rs
new file mode 100644
index 0000000..23b473c
--- /dev/null
+++ b/crates/wh-mcp/src/mijn_output.rs
@@ -0,0 +1,137 @@
+//! Structured results of the mijn.windesheim tools. Every output has a `message` (what to tell
+//! the student) and a `notice` (set when a silent Ans re-login happened, which a mijn call never
+//! does; kept so every tool's result has the same shape).
+
+use schemars::JsonSchema;
+use serde::{Deserialize, Serialize};
+use wh_mijn::{ActivityKind, NewsItem, NewsKind, OfficialResults, Schedule, Study};
+
+use crate::output::quoted;
+
+#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
+pub struct ScheduleOutput {
+    #[serde(flatten)]
+    pub schedule: Schedule,
+    pub notice: Option<String>,
+    pub message: String,
+}
+
+impl ScheduleOutput {
+    pub fn new(schedule: Schedule, notice: Option<String>) -> Self {
+        let count = |k: ActivityKind| schedule.activities.iter().filter(|a| a.kind == k).count();
+        let mut message = format!(
+            "{} timetable entr{} from {} to {} (local time): {} lesson(s), {} test(s), {} \
+             holiday day(s).",
+            schedule.activities.len(),
+            if schedule.activities.len() == 1 {
+                "y"
+            } else {
+                "ies"
+            },
+            schedule.from,
+            schedule.to,
+            count(ActivityKind::Lesson),
+            count(ActivityKind::Test),
+            count(ActivityKind::Holiday),
+        );
+        if !schedule.unknown_kinds.is_empty() {
+            let kinds: Vec<String> = schedule.unknown_kinds.iter().map(|k| quoted(k)).collect();
+            message.push_str(&format!(
+                " Left out entries of a kind this version cannot read yet: {}.",
+                kinds.join(", ")
+            ));
+        }
+        Self {
+            schedule,
+            notice,
+            message,
+        }
+    }
+}
+
+#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
+pub struct StudyProgressOutput {
+    pub studies: Vec<Study>,
+    pub notice: Option<String>,
+    pub message: String,
+}
+
+impl StudyProgressOutput {
+    pub fn new(studies: Vec<Study>, notice: Option<String>) -> Self {
+        let lines: Vec<String> = studies
+            .iter()
+            .map(|s| {
+                format!(
+                    "{}: {} of {} ECTS (propaedeutic phase {} of {})",
+                    quoted(&s.name),
+                    s.ects_achieved,
+                    s.ects_total,
+                    s.propaedeutic_ects_achieved,
+                    s.propaedeutic_ects_total
+                )
+            })
+            .collect();
+        let message = if lines.is_empty() {
+            "mijn.windesheim shows no study progress.".to_owned()
+        } else {
+            format!("{}.", lines.join("; "))
+        };
+        Self {
+            studies,
+            notice,
+            message,
+        }
+    }
+}
+
+#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
+pub struct OfficialResultsOutput {
+    #[serde(flatten)]
+    pub results: OfficialResults,
+    pub notice: Option<String>,
+    pub message: String,
+}
+
+impl OfficialResultsOutput {
+    pub fn new(results: OfficialResults, notice: Option<String>) -> Self {
+        let graded = results.courses.iter().filter(|c| c.grade.is_some()).count();
+        let message = format!(
+            "{} course(s) on mijn.windesheim ({graded} with a final grade), {} test result(s), \
+             {} among the latest. These are the official (Osiris) results.",
+            results.courses.len(),
+            results.tests.len(),
+            results.latest.len()
+        );
+        Self {
+            results,
+            notice,
+            message,
+        }
+    }
+}
+
+#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
+pub struct MijnNewsOutput {
+    pub items: Vec<NewsItem>,
+    pub notice: Option<String>,
+    pub message: String,
+}
+
+impl MijnNewsOutput {
+    pub fn new(items: Vec<NewsItem>, notice: Option<String>) -> Self {
+        let count = |k: NewsKind| items.iter().filter(|i| i.kind == k).count();
+        let unread = items.iter().filter(|i| i.read == Some(false)).count();
+        let message = format!(
+            "{} news item(s), {} announcement(s), {} personal message(s) ({unread} unread), newest \
+             first.",
+            count(NewsKind::News),
+            count(NewsKind::Announcement),
+            count(NewsKind::Message)
+        );
+        Self {
+            items,
+            notice,
+            message,
+        }
+    }
+}
diff --git a/crates/wh-mcp/src/mijn_tools.rs b/crates/wh-mcp/src/mijn_tools.rs
new file mode 100644
index 0000000..1d34b29
--- /dev/null
+++ b/crates/wh-mcp/src/mijn_tools.rs
@@ -0,0 +1,130 @@
+//! The mijn.windesheim tools (spec §5). Each tool's reads run in one `with_session` closure (one
+//! session lock); the token renews silently (refresh token or SSO) when it expired.
+
+use rmcp::handler::server::wrapper::{Json, Parameters};
+use rmcp::{schemars, tool, tool_router};
+use serde::Deserialize;
+use wh_mijn::{MijnClient, NewsKind};
+
+use crate::DynStore;
+use crate::mijn_output::{
+    MijnNewsOutput, OfficialResultsOutput, ScheduleOutput, StudyProgressOutput,
+};
+use crate::server::WhServer;
+
+#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
+pub struct ScheduleArgs {
+    /// First day (local date, `2026-12-02`); default: today.
+    pub from: Option<String>,
+    /// Last day, inclusive (local date); default: 6 days after `from`. At most 92 days.
+    pub to: Option<String>,
+}
+
+#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
+pub struct OfficialResultsArgs {
+    /// Only courses whose code (`V.ICTBC1`) or name contains this; default: every course.
+    pub course: Option<String>,
+}
+
+#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
+pub struct MijnNewsArgs {
+    /// `news`, `announcement` or `message`; default: all three.
+    pub kind: Option<NewsKind>,
+    /// Only items published since this local date (`2026-11-01`) or time (`2026-11-01T09:00`).
+    pub since: Option<String>,
+}
+
+impl WhServer {
+    pub(crate) fn mijn(&self) -> Result<&MijnClient<DynStore>, String> {
+        self.inner.mijn.as_ref().map_err(Clone::clone)
+    }
+}
+
+#[tool_router(router = mijn_router, vis = "pub(crate)")]
+impl WhServer {
+    #[tool(
+        description = "The student's timetable from mijn.windesheim.nl between two local dates \
+                       (default: today and the next 6 days): lessons, tests, counselling, \
+                       holidays and events with times (local Dutch time), location, teachers \
+                       and class groups.",
+        annotations(
+            title = "Timetable",
+            read_only_hint = true,
+            destructive_hint = false,
+            idempotent_hint = true,
+            open_world_hint = true
+        )
+    )]
+    async fn schedule(
+        &self,
+        Parameters(args): Parameters<ScheduleArgs>,
+    ) -> Result<Json<ScheduleOutput>, String> {
+        let (schedule, notice) = self
+            .answer(
+                self.mijn()?
+                    .schedule(args.from.as_deref(), args.to.as_deref())
+                    .await,
+            )
+            .await?;
+        Ok(Json(ScheduleOutput::new(schedule, notice)))
+    }
+
+    #[tool(
+        description = "The student's study progress from mijn.windesheim.nl: ECTS achieved and \
+                       to achieve per study, also for the propaedeutic phase.",
+        annotations(
+            title = "Study progress",
+            read_only_hint = true,
+            destructive_hint = false,
+            idempotent_hint = true,
+            open_world_hint = true
+        )
+    )]
+    async fn study_progress(&self) -> Result<Json<StudyProgressOutput>, String> {
+        let (studies, notice) = self.answer(self.mijn()?.study_progress().await).await?;
+        Ok(Json(StudyProgressOutput::new(studies, notice)))
+    }
+
+    #[tool(
+        description = "The student's official results (Osiris, via mijn.windesheim.nl): final \
+                       course results with ECTS, the test results per course, and the latest \
+                       test results. Grades are Windesheim's text (`7,5`, `V`).",
+        annotations(
+            title = "Official results",
+            read_only_hint = true,
+            destructive_hint = false,
+            idempotent_hint = true,
+            open_world_hint = true
+        )
+    )]
+    async fn official_results(
+        &self,
+        Parameters(args): Parameters<OfficialResultsArgs>,
+    ) -> Result<Json<OfficialResultsOutput>, String> {
+        let (results, notice) = self
+            .answer(self.mijn()?.official_results(args.course.as_deref()).await)
+            .await?;
+        Ok(Json(OfficialResultsOutput::new(results, notice)))
+    }
+
+    #[tool(
+        description = "Windesheim news, announcements and the student's personal messages \
+                       (e.g. a new test result) from mijn.windesheim.nl, newest first.",
+        annotations(
+            title = "mijn.windesheim news",
+            read_only_hint = true,
+            destructive_hint = false,
+            idempotent_hint = true,
+            open_world_hint = true
+        )
+    )]
+    async fn mijn_news(
+        &self,
+        Parameters(args): Parameters<MijnNewsArgs>,
+    ) -> Result<Json<MijnNewsOutput>, String> {
+        let (items, notice) = self
+            .answer(self.mijn()?.news(args.kind, args.since.as_deref()).await)
+            .await?;
+        Ok(Json(MijnNewsOutput::new(items, notice)))
+    }
+}
diff --git a/crates/wh-mcp/src/server.rs b/crates/wh-mcp/src/server.rs
index 18f0267..d256085 100644
--- a/crates/wh-mcp/src/server.rs
+++ b/crates/wh-mcp/src/server.rs
@@ -14,6 +14,7 @@ use tokio::sync::Mutex;
 use wh_ans::AnsClient;
 use wh_auth::AdfsOptions;
 use wh_brightspace::BsClient;
+use wh_mijn::MijnClient;
 use wh_session::{SessionError, SourceState};
 
 use crate::confirm::{ConfirmTokens, Notifier};
@@ -50,7 +51,11 @@ student's courses, `bs_content` a course's modules and topics (files and links),
 events in a date range, and `bs_download` saves a file by the `download` reference those tools \
 give. Times are local Dutch time. `bs_submit` hands a local file in to a dropbox folder: call it \
 only when the student asks; it is confirmed like `ans_upload` (a form, or a code on the student's \
-screen) and the student cannot withdraw a submission.";
+screen) and the student cannot withdraw a submission.
+
+mijn.windesheim.nl (timetable and official results): `schedule` gives the timetable between two \
+dates, `study_progress` the ECTS per study, `official_results` the official (Osiris) course and \
+test results, and `mijn_news` Windesheim news, announcements and personal messages.";
 
 pub const NO_ACCOUNT: &str =
     "no Windesheim account is configured; the student runs `windesheim-mcp setup` in a terminal";
@@ -109,6 +114,8 @@ pub(crate) struct Inner {
     pub(crate) ans: Result<AnsClient<DynStore>, String>,
     /// The Brightspace client on the same manager.
     pub(crate) bs: Result<BsClient<DynStore>, String>,
+    /// The mijn.windesheim client on the same manager.
+    pub(crate) mijn: Result<MijnClient<DynStore>, String>,
     pub(crate) opts: ServerOptions,
     /// One-time confirmation codes of write previews (`ans_upload`, `ans_submit`, `bs_submit`).
     pub(crate) confirms: ConfirmTokens,
@@ -175,12 +182,18 @@ impl WhServer {
         let manager = manager.map(Arc::new);
         Self {
             // one router per source, combined
-            tool_router: Self::session_router() + Self::ans_router() + Self::bs_router(),
+            tool_router: Self::session_router()
+                + Self::ans_router()
+                + Self::bs_router()
+                + Self::mijn_router(),
             inner: Arc::new(Inner {
                 ans: manager.clone().map(AnsClient::new),
                 bs: manager
                     .clone()
                     .map(|m| BsClient::new(m).with_clock(opts.now)),
+                mijn: manager
+                    .clone()
+                    .map(|m| MijnClient::new(m).with_clock(opts.now)),
                 manager,
                 confirms: ConfirmTokens::new(opts.confirm_ttl),
                 opts,
PATCH
```

- [ ] **Step 4: Run the tests**

Run: `cargo test -p wh-mcp --test mijn --test server --lib`
Expected: `mijn` 3, `server` 14, unit 30 passed.

- [ ] **Step 5: Check the workspace**

Run: `cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`
Expected: no warnings; 454 tests pass.

- [ ] **Step 6: Commit**

```bash
git add Cargo.lock crates/wh-mcp
git commit -m "feat(wh-mcp): mijn.windesheim tools schedule, study_progress, official_results, mijn_news on their own router

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```


### Task 4: CLI mirror `windesheim-mcp mijn …`, read-only live test, docs

`mijn schedule|progress|results|news` with `--json` (exactly the tool's structured result) or a short text; text from mijn goes through `plain` (no control characters). A manual live test behind `--features live` runs every read (not run by the implementer unless the student asks: it reads only, but may renew the mijn token silently). README and spec: tools, CLI, the phase 4 probe findings, the decided `sources`/`windesheimId` open point.

**Files:**
- Create: `crates/windesheim-mcp/src/mijn.rs`, `crates/wh-mijn/tests/live.rs`
- Modify: `crates/windesheim-mcp/{Cargo.toml,src/main.rs}`, `README.md`, `docs/superpowers/specs/2026-12-01-windesheim-mcp-v2-design.md`
- Test: CLI unit tests in `main.rs`

**Interfaces:**
- Consumes: Tasks 2–3; CLI helpers `ans::{plain, print_json, print_notice}`, `bs::local_time`, `commands::{CliResult, manager}`.
- Produces: `MijnCommand { Schedule { from, to, json }, Progress { json }, Results { course, json }, News { kind: Option<NewsKind>, since, json } }`; `mijn::{parse_kind(&str) -> Result<NewsKind, String>, render_activities(&[Activity]) -> String, render_results(&OfficialResults) -> String, render_news(&[NewsItem]) -> String, async schedule(..), progress(..), results(..), news(..)}`

- [ ] **Step 1: Implement (tests included in the same files)**

```bash
git apply --ignore-whitespace <<'PATCH'
diff --git a/README.md b/README.md
index 3df13ab..cb0f47c 100644
--- a/README.md
+++ b/README.md
@@ -3,8 +3,8 @@
 Rust rewrite of windesheim-mcp: a browser-free MCP server that gives AI agents access to your own Windesheim
 data on Ans, Brightspace and mijn.windesheim.nl.
 
-Status: phase 3 (login with every 2FA variant, session, CLI, MCP server with session, Ans and
-Brightspace tools). Not ready for use yet; the Python version is tagged `v1`.
+Status: phase 4 (login with every 2FA variant, session, CLI, MCP server with session, Ans,
+Brightspace and mijn.windesheim tools). Not ready for use yet; the Python version is tagged `v1`.
 
 Design: [docs/superpowers/specs/2026-12-01-windesheim-mcp-v2-design.md](docs/superpowers/specs/2026-12-01-windesheim-mcp-v2-design.md)
 
@@ -40,7 +40,8 @@ Tools: `login`, `login_wait`, `login_code`, `status`, `logout`; Ans: `ans_course
 `ans_submit` (the student confirms a summary in a form, or, without form support, reads a
 confirmation code from a desktop notification and gives it to the agent as `confirm_token`);
 Brightspace: `bs_courses`, `bs_content`, `bs_assignments`, `bs_grades`, `bs_announcements`,
-`bs_calendar`, `bs_download`, and the confirmed write `bs_submit` (a dropbox submission).
+`bs_calendar`, `bs_download`, and the confirmed write `bs_submit` (a dropbox submission);
+mijn.windesheim: `schedule`, `study_progress`, `official_results`, `mijn_news`.
 
 ### Ans from the command line
 
@@ -64,6 +65,13 @@ confirmation step).
 
 Files are named by the `download` reference the other commands print. Submitting is MCP-only.
 
+### mijn.windesheim from the command line
+
+    cargo run -p windesheim-mcp -- mijn schedule --from 2026-12-07 --to 2026-12-13
+    cargo run -p windesheim-mcp -- mijn progress
+    cargo run -p windesheim-mcp -- mijn results --course ICTBC1 --json
+    cargo run -p windesheim-mcp -- mijn news --kind message --since 2026-11-01
+
 ### Live tests
 
 Read-only, need a prior login:
@@ -71,6 +79,7 @@ Read-only, need a prior login:
     cargo test -p wh-session --features live --test live -- --nocapture
     cargo test -p wh-ans --features live --test live -- --nocapture
     cargo test -p wh-brightspace --features live --test live -- --nocapture
+    cargo test -p wh-mijn --features live --test live -- --nocapture
 
 No automated test ever sends a write request to Ans or Brightspace; uploads and submits are tested
 against a mock server only; they are verified on the student's first real use, always behind a
diff --git a/crates/wh-mijn/tests/live.rs b/crates/wh-mijn/tests/live.rs
new file mode 100644
index 0000000..e903aa2
--- /dev/null
+++ b/crates/wh-mijn/tests/live.rs
@@ -0,0 +1,53 @@
+//! Real-account read check of every mijn.windesheim read, GraphQL queries only. Run by hand after
+//! `windesheim-mcp login`:
+//! `cargo test -p wh-mijn --features live --test live -- --nocapture`
+#![cfg(feature = "live")]
+
+use std::sync::Arc;
+
+use wh_auth::Endpoints;
+use wh_mijn::{Answer, MijnClient};
+use wh_session::{Config, KeyringStore, Paths, SessionManager};
+
+fn client() -> MijnClient<KeyringStore> {
+    let paths = Paths::detect();
+    let account = Config::load(&paths)
+        .unwrap()
+        .account()
+        .expect("run `windesheim-mcp setup` first");
+    MijnClient::new(Arc::new(SessionManager::new(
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
+async fn every_mijn_read_works_on_the_real_site() {
+    let c = client();
+    let schedule = value("schedule", c.schedule(None, None).await.unwrap());
+    println!(
+        "schedule {}..{}: {} entries, unknown kinds {:?}",
+        schedule.from,
+        schedule.to,
+        schedule.activities.len(),
+        schedule.unknown_kinds
+    );
+    let studies = value("study progress", c.study_progress().await.unwrap());
+    assert!(!studies.is_empty(), "no study");
+    println!("{} study/studies", studies.len());
+    let results = value("official results", c.official_results(None).await.unwrap());
+    println!(
+        "{} course(s), {} test result(s), {} latest",
+        results.courses.len(),
+        results.tests.len(),
+        results.latest.len()
+    );
+    let news = value("news", c.news(None, None).await.unwrap());
+    println!("{} news item(s), announcements and messages", news.len());
+}
diff --git a/crates/windesheim-mcp/Cargo.toml b/crates/windesheim-mcp/Cargo.toml
index f091a77..a8ec869 100644
--- a/crates/windesheim-mcp/Cargo.toml
+++ b/crates/windesheim-mcp/Cargo.toml
@@ -13,6 +13,7 @@ wh-session.workspace = true
 wh-mcp.workspace = true
 wh-ans.workspace = true
 wh-brightspace.workspace = true
+wh-mijn.workspace = true
 url.workspace = true
 serde.workspace = true
 tokio.workspace = true
diff --git a/crates/windesheim-mcp/src/main.rs b/crates/windesheim-mcp/src/main.rs
index 77450f8..77f6220 100644
--- a/crates/windesheim-mcp/src/main.rs
+++ b/crates/windesheim-mcp/src/main.rs
@@ -1,6 +1,7 @@
 mod ans;
 mod bs;
 mod commands;
+mod mijn;
 mod terminal;
 
 use std::io::Write;
@@ -57,6 +58,50 @@ enum Command {
         #[command(subcommand)]
         command: BsCommand,
     },
+    /// mijn.windesheim: timetable, study progress, official results and news (read only)
+    Mijn {
+        #[command(subcommand)]
+        command: MijnCommand,
+    },
+}
+
+#[derive(Debug, PartialEq, Eq, Subcommand)]
+enum MijnCommand {
+    /// Your timetable (default: today and the next 6 days)
+    Schedule {
+        /// First day (2026-12-02)
+        #[arg(long)]
+        from: Option<String>,
+        /// Last day, inclusive
+        #[arg(long)]
+        to: Option<String>,
+        #[arg(long)]
+        json: bool,
+    },
+    /// ECTS per study
+    Progress {
+        #[arg(long)]
+        json: bool,
+    },
+    /// Official (Osiris) course and test results
+    Results {
+        /// Only courses whose code or name contains this
+        #[arg(long)]
+        course: Option<String>,
+        #[arg(long)]
+        json: bool,
+    },
+    /// News, announcements and personal messages, newest first
+    News {
+        /// news, announcement or message
+        #[arg(long, value_parser = mijn::parse_kind)]
+        kind: Option<wh_mijn::NewsKind>,
+        /// Only those published since this date (2026-11-01)
+        #[arg(long)]
+        since: Option<String>,
+        #[arg(long)]
+        json: bool,
+    },
 }
 
 #[derive(Debug, PartialEq, Eq, Subcommand)]
@@ -232,6 +277,12 @@ fn main() -> ExitCode {
                 BsCommand::Calendar { from, to, json } => bs::calendar(from, to, json).await,
                 BsCommand::Download { item, dir, json } => bs::download(item, dir, json).await,
             },
+            Some(Command::Mijn { command }) => match command {
+                MijnCommand::Schedule { from, to, json } => mijn::schedule(from, to, json).await,
+                MijnCommand::Progress { json } => mijn::progress(json).await,
+                MijnCommand::Results { course, json } => mijn::results(course, json).await,
+                MijnCommand::News { kind, since, json } => mijn::news(kind, since, json).await,
+            },
         }
     })
 }
@@ -435,6 +486,62 @@ mod tests {
         assert!(Cli::try_parse_from(["windesheim-mcp", "bs", "submit", "1"]).is_err());
     }
 
+    #[test]
+    fn parses_the_mijn_subcommands() {
+        let cli =
+            Cli::try_parse_from(["windesheim-mcp", "mijn", "schedule", "--from", "2026-12-07"])
+                .unwrap();
+        assert_eq!(
+            cli.command,
+            Some(Command::Mijn {
+                command: MijnCommand::Schedule {
+                    from: Some("2026-12-07".into()),
+                    to: None,
+                    json: false
+                }
+            })
+        );
+        let cli =
+            Cli::try_parse_from(["windesheim-mcp", "mijn", "news", "--kind", "message"]).unwrap();
+        assert_eq!(
+            cli.command,
+            Some(Command::Mijn {
+                command: MijnCommand::News {
+                    kind: Some(wh_mijn::NewsKind::Message),
+                    since: None,
+                    json: false
+                }
+            })
+        );
+        assert!(Cli::try_parse_from(["windesheim-mcp", "mijn", "news", "--kind", "mail"]).is_err());
+        assert!(Cli::try_parse_from(["windesheim-mcp", "mijn", "progress", "--json"]).is_ok());
+        assert!(
+            Cli::try_parse_from(["windesheim-mcp", "mijn", "results", "--course", "BC1"]).is_ok()
+        );
+    }
+
+    #[test]
+    fn mijn_text_cannot_steer_the_terminal() {
+        use wh_mijn::{Activity, ActivityKind};
+        let out = mijn::render_activities(&[Activity {
+            id: "1".into(),
+            kind: ActivityKind::Lesson,
+            title: "BC1\u{1b}[2J 3.2a".into(),
+            course_code: None,
+            course: None,
+            starts_at: Some("2026-12-01T10:30".into()),
+            ends_at: Some("2026-12-01T12:30".into()),
+            location: Some("T4.03".into()),
+            teachers: vec!["AB Docent".into()],
+            groups: vec![],
+            note: None,
+        }]);
+        assert_eq!(
+            out,
+            "  2026-12-01 10:30-12:30  BC1 [2J 3.2a  [T4.03]  AB Docent\n"
+        );
+    }
+
     #[test]
     fn brightspace_text_cannot_steer_the_terminal() {
         use wh_brightspace::{Course, Event};
diff --git a/crates/windesheim-mcp/src/mijn.rs b/crates/windesheim-mcp/src/mijn.rs
new file mode 100644
index 0000000..d33de39
--- /dev/null
+++ b/crates/windesheim-mcp/src/mijn.rs
@@ -0,0 +1,155 @@
+//! `windesheim-mcp mijn …`: the mijn.windesheim read tools for scripts (spec §6.4). `--json`
+//! prints exactly the tool's structured result; without it a short text.
+
+use std::sync::Arc;
+
+use wh_mcp::errors::{mijn_error_text, renewal_notice, session_error_text};
+use wh_mcp::mijn_output::{
+    MijnNewsOutput, OfficialResultsOutput, ScheduleOutput, StudyProgressOutput,
+};
+use wh_mijn::{Activity, MijnClient, NewsItem, NewsKind, OfficialResults, Outcome};
+use wh_session::{KeyringStore, Paths};
+
+use crate::ans::{plain, print_json, print_notice};
+use crate::bs::local_time;
+use crate::commands::{CliResult, manager};
+
+fn client(paths: &Paths) -> Result<MijnClient<KeyringStore>, wh_session::SessionError> {
+    Ok(MijnClient::new(Arc::new(manager(paths)?)))
+}
+
+/// mijn.windesheim's answer and the re-login notice. Errors become the same text the MCP tools
+/// return, without control characters.
+fn answered<T>(outcome: Outcome<T>) -> Result<(T, Option<String>), String> {
+    match outcome {
+        Err(e) => Err(plain(&session_error_text(&e, false))),
+        Ok(answer) => {
+            let notice = renewal_notice(answer.renewal);
+            match answer.result {
+                Ok(value) => Ok((value, notice)),
+                Err(e) => Err(plain(&mijn_error_text(&e, answer.renewal))),
+            }
+        }
+    }
+}
+
+/// `news`, `announcement` or `message` (clap value parser).
+pub fn parse_kind(s: &str) -> Result<NewsKind, String> {
+    s.parse()
+}
+
+pub fn render_activities(activities: &[Activity]) -> String {
+    activities
+        .iter()
+        .map(|a| {
+            let end = a.ends_at.as_deref().and_then(|e| e.get(11..)).unwrap_or("");
+            let mut line = format!(
+                "  {:<16}-{:<5}  {}",
+                local_time(a.starts_at.as_deref()),
+                plain(end),
+                plain(&a.title)
+            );
+            if let Some(l) = &a.location {
+                line.push_str(&format!("  [{}]", plain(l)));
+            }
+            if !a.teachers.is_empty() {
+                line.push_str(&format!("  {}", plain(&a.teachers.join(", "))));
+            }
+            line.push('\n');
+            line
+        })
+        .collect()
+}
+
+pub fn render_results(r: &OfficialResults) -> String {
+    let mut s = String::new();
+    for c in &r.courses {
+        s.push_str(&format!(
+            "  {}  {} ({} ECTS): {}\n",
+            plain(&c.id),
+            plain(&c.name),
+            c.ects,
+            plain(c.grade.as_deref().unwrap_or("-"))
+        ));
+    }
+    for t in &r.tests {
+        s.push_str(&format!(
+            "    {}  {}: {} ({})\n",
+            plain(t.tested_on.as_deref().unwrap_or("-")),
+            plain(&t.test),
+            plain(&t.grade),
+            plain(&t.status)
+        ));
+    }
+    s
+}
+
+pub fn render_news(items: &[NewsItem]) -> String {
+    items
+        .iter()
+        .map(|i| {
+            let kind = match i.kind {
+                NewsKind::News => "news",
+                NewsKind::Announcement => "announcement",
+                NewsKind::Message => "message",
+            };
+            format!(
+                "  {:<16}  {:<12}  {}\n",
+                local_time(i.published_at.as_deref()),
+                kind,
+                plain(&i.title)
+            )
+        })
+        .collect()
+}
+
+pub async fn schedule(from: Option<String>, to: Option<String>, json: bool) -> CliResult {
+    let c = client(&Paths::detect())?;
+    let (schedule, notice) = answered(c.schedule(from.as_deref(), to.as_deref()).await)?;
+    let out = ScheduleOutput::new(schedule, notice);
+    if json {
+        return print_json(&out);
+    }
+    println!("{}", plain(&out.message));
+    print!("{}", render_activities(&out.schedule.activities));
+    print_notice(out.notice.as_deref());
+    Ok(())
+}
+
+pub async fn progress(json: bool) -> CliResult {
+    let c = client(&Paths::detect())?;
+    let (studies, notice) = answered(c.study_progress().await)?;
+    let out = StudyProgressOutput::new(studies, notice);
+    if json {
+        return print_json(&out);
+    }
+    println!("{}", plain(&out.message));
+    print_notice(out.notice.as_deref());
+    Ok(())
+}
+
+pub async fn results(course: Option<String>, json: bool) -> CliResult {
+    let c = client(&Paths::detect())?;
+    let (results, notice) = answered(c.official_results(course.as_deref()).await)?;
+    let out = OfficialResultsOutput::new(results, notice);
+    if json {
+        return print_json(&out);
+    }
+    println!("{}", plain(&out.message));
+    print!("{}", render_results(&out.results));
+    print_notice(out.notice.as_deref());
+    Ok(())
+}
+
+pub async fn news(kind: Option<NewsKind>, since: Option<String>, json: bool) -> CliResult {
+    let c = client(&Paths::detect())?;
+    let (items, notice) = answered(c.news(kind, since.as_deref()).await)?;
+    let out = MijnNewsOutput::new(items, notice);
+    if json {
+        return print_json(&out);
+    }
+    println!("{}", plain(&out.message));
+    print!("{}", render_news(&out.items));
+    print_notice(out.notice.as_deref());
+    Ok(())
+}
diff --git a/docs/superpowers/specs/2026-12-01-windesheim-mcp-v2-design.md b/docs/superpowers/specs/2026-12-01-windesheim-mcp-v2-design.md
index 3eedde1..2705aad 100644
--- a/docs/superpowers/specs/2026-12-01-windesheim-mcp-v2-design.md
+++ b/docs/superpowers/specs/2026-12-01-windesheim-mcp-v2-design.md
@@ -178,7 +178,7 @@ Read-only unless marked ✍️ (requires confirmation).
 | Brightspace | `bs_courses(all?)`, `bs_content(course, path?)`, `bs_download(item, dir?)` | `item`: the `download` reference the read tools give |
 | | `bs_assignments(course?)`, `bs_grades(course?)`, `bs_announcements(course?, since?)`, `bs_calendar(from?, to?)` | No read state in Valence, so `since` instead of `unread` |
 | | ✍️ `bs_submit(course, folder, path)` | `destructiveHint`: a student cannot withdraw a submission |
-| mijn | `study_progress`, `official_results`, `mijn_news` | `mijn_news` = news + announcements + personal messages |
+| mijn | `study_progress`, `official_results(course?)`, `mijn_news(kind?, since?)` | `mijn_news` = news + announcements + personal messages |
 | Prompts | `weekplanning`, `feedback_samenvatting` | |
 
 Tool names and descriptions in English; source data passed through as-is (mostly Dutch).
@@ -346,8 +346,12 @@ Each phase gets its own implementation plan.
   `POST …/news/{id}/dismiss` and `…/restore` (hide an item from the student's list), which is not
   "read"; a `bs_dismiss` tool can be added if the author wants it. `bs_announcements` takes `since` instead
   of `unread`.
-- `sources` enum values for `schedule` and which personal-message query arguments are required (`userMessages`
-  needs `windesheimId`).
+- Decided in the phase 4 plan (read probe 2026-12-02, 25 GraphQL queries, no mutation): `schedule` is
+  asked with `sources: All` (enum `ActivitySourceEnumType`: `None`, `UserSettings`, `Educational`,
+  `Test`, `StudyCounselling`, `StudentJourney`, `Holiday`, `DomainWide`, `All`; without `sources` only
+  `USER_SETTINGS` lessons came back, `All` adds holidays). `profile`, `userMessages`, `courseResults`
+  and `testResults` answer `ARGUMENT_NULL` without `windesheimId` (from `me`); `courseResults` also needs
+  `isatCode` (from `studyProgressWOS`) and `testResults` also `courseId` (a course result's `id`).
 - Exact ADFS SSO lifetime: full login at 2026-12-01 21:52; re-check `windesheim-mcp status` after several hours
   and record when Ans/Brightspace drop from `active` to `renewable` (site session gone, ADFS SSO alive) and to `login required` (ADFS SSO gone).
 - Phase 1 live test (2026-12-01): ADFS login with number matching, Ans, Brightspace and mijn.windesheim all active
@@ -362,6 +366,15 @@ Each phase gets its own implementation plan.
   kept on purpose, 2026-07-28 clients use `login_code` (§6.3.1); one Entra 2FA round per login (§6.3). Open: an
   MRTR (`InputRequiredResult`) code prompt for 2026-07-28 clients once clients support it.
 
+- Phase 4 read probe (2026-12-02, mijn.windesheim GraphQL, queries only, one introspection): a wrong
+  token answers HTTP 401 with an empty body; without `X-App-Version` the answer is only
+  `extensions.whError` ("Je applicatie is verouderd"); GraphQL errors come with HTTP 200 and
+  `extensions.code` (`AUTHORIZATION`, `ARGUMENT_NULL`, `FIELDS_ON_CORRECT_TYPE`) plus Windesheim's own
+  `whError` text. The `schedule` union needs aliases for `lecturers` (`[String]!` on lessons and
+  tests, `[Lecturer!]!` elsewhere). Times end in `Z` and are read as UTC (lessons start 08:30 local
+  time); not compared with the website. `results(windesheimId)` (OOAPI result union) answered `[]`
+  and is not used; `latestTestResults`, `testResults` and `userMessages` were empty for this
+  student (synthetic fixtures from the schema). Fixtures: `crates/wh-mijn/tests/fixtures/`.
 - Phase 3 read probe (2026-12-02, 24 GET requests, no login, no write): the enrollments list has 3 org
   units: the organization (type 1), one course offering (type 3, "Basisconcepten ICT 1 (26/27)") and the
   class group (type 4). So `orgUnitTypeId=3` is right: the student has one course (the whole first
PATCH
```

- [ ] **Step 2: Run the tests**

Run: `cargo test -p windesheim-mcp && cargo clippy -p wh-mijn --all-targets --features live -- -D warnings`
Expected: 14 passed; no warnings (the live test compiles; do not run it).

- [ ] **Step 3: Check the workspace**

Run: `cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`
Expected: no warnings; 456 tests pass.

- [ ] **Step 4: Commit**

```bash
git add Cargo.lock README.md docs crates/windesheim-mcp crates/wh-mijn/tests/live.rs
git commit -m "feat(cli): windesheim-mcp mijn schedule|progress|results|news; read-only live test for mijn; docs

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```


### Task 5: `wh-core` crate: normalised item, merging, markers, per-source runs

The pure building blocks of the cross-source tools. `Item` is the one shape every aggregated tool returns; conversions exist for Ans assignments and feed entries, Brightspace folders, events and announcements, mijn test results and news. `merge::merged` sorts by `at_unix` (none last) and merges the same item of two sources (`same`: different sources, same minute, the shorter title's words within the longer's, ≥ 4 characters; an assignment or folder is kept over an event); `without_folder_events` drops a calendar event whose link names a listed folder. `run::record` is the only way a source answer enters an aggregated call. `Seen` keeps the `whats_new` markers in an owner-only file written by rename.

**Files:**
- Create: `crates/wh-core/Cargo.toml`, `crates/wh-core/src/{lib.rs,item.rs,merge.rs,run.rs,seen.rs}`
- Modify: `Cargo.toml` (member + workspace dependency `wh-core`)
- Test: unit tests in `item.rs`, `merge.rs`, `run.rs`, `seen.rs`

**Interfaces:**
- Consumes: `wh_ans::{Assignment, FeedEntry, AnsError}`, `wh_brightspace::{Assignment, Event, Announcement, BsError}`, `wh_mijn::{TestResult, NewsItem, NewsKind, MijnError}`, `wh_session::{Outcome, Renewal, SessionError}`, `wh_http::clock::unix_from_local`.
- Produces:
  - `wh_core::item::{Origin { Ans, Brightspace, Mijn } (as_str, FromStr: ans/brightspace/bs/mijn), Kind { Assignment, Dropbox, Event, Result, OfficialResult, Announcement, News, Message, NewAssignment }, Item { source, kind, course, title, at, at_unix, starts_at, detail, reference, url, also }, ans_assignment(&wh_ans::Assignment) -> Item, bs_folder(&wh_brightspace::Assignment) -> Item, bs_event(&Event) -> Item, ans_feed(&FeedEntry) -> Item, bs_announcement(&Announcement) -> Item, mijn_test(&TestResult) -> Item, mijn_news(&NewsItem) -> Item, as_new(Item) -> Item}`
  - `wh_core::merge::{words(&str) -> String, same(&Item, &Item) -> bool, merged(Vec<Item>) -> Vec<Item>, without_folder_events(Vec<Event>, &[wh_brightspace::Assignment]) -> Vec<Event>}`
  - `wh_core::run::{Failure { Session(SessionError), Ans(AnsError), Brightspace(BsError), Mijn(MijnError) } (login_required(&self) -> bool), SourceRun { source, part: &'static str, renewal, failure: Option<Failure> }, Gathered { items, runs }, record<T, E>(&mut Vec<SourceRun>, Origin, &'static str, Outcome<T, E>, fn(E) -> Failure) -> Option<T>}`
  - `wh_core::seen::{FILE = "whats_new.json", Seen { last: BTreeMap<String, i64>, ans_assignments: Option<BTreeSet<u64>>, bs_folders: Option<BTreeSet<u64>> } (load(&Path) -> Seen, save(&self, &Path) -> io::Result<()>, last(&self, Origin) -> Option<i64>, mark(&mut self, Origin, i64), new_ids(Option<&BTreeSet<u64>>, &BTreeSet<u64>) -> BTreeSet<u64>)}`

- [ ] **Step 1: Implement (tests included in the same files)**

```bash
git apply --ignore-whitespace <<'PATCH'
diff --git a/Cargo.toml b/Cargo.toml
index b236756..38694c4 100644
--- a/Cargo.toml
+++ b/Cargo.toml
@@ -7,6 +7,7 @@ members = [
     "crates/wh-ans",
     "crates/wh-brightspace",
     "crates/wh-mijn",
+    "crates/wh-core",
     "crates/wh-mcp",
     "crates/windesheim-mcp",
 ]
@@ -25,6 +26,7 @@ wh-session = { path = "crates/wh-session" }
 wh-ans = { path = "crates/wh-ans" }
 wh-brightspace = { path = "crates/wh-brightspace" }
 wh-mijn = { path = "crates/wh-mijn" }
+wh-core = { path = "crates/wh-core" }
 wh-mcp = { path = "crates/wh-mcp" }
 tokio = { version = "1.54", features = ["macros", "rt-multi-thread", "time", "sync"] }
 reqwest = { version = "0.13", default-features = false, features = ["rustls", "cookies", "form", "json", "query", "multipart", "stream"] }
diff --git a/crates/wh-core/Cargo.toml b/crates/wh-core/Cargo.toml
new file mode 100644
index 0000000..ed684d3
--- /dev/null
+++ b/crates/wh-core/Cargo.toml
@@ -0,0 +1,30 @@
+[package]
+name = "wh-core"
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
+wh-ans.workspace = true
+wh-brightspace.workspace = true
+wh-mijn.workspace = true
+tokio.workspace = true
+serde.workspace = true
+serde_json.workspace = true
+schemars.workspace = true
+unicode-normalization.workspace = true
+
+[dev-dependencies]
+wh-auth.workspace = true
+wiremock.workspace = true
+tempfile.workspace = true
+
+[lints]
+workspace = true
diff --git a/crates/wh-core/src/item.rs b/crates/wh-core/src/item.rs
new file mode 100644
index 0000000..21c1fd1
--- /dev/null
+++ b/crates/wh-core/src/item.rs
@@ -0,0 +1,271 @@
+//! The normalised cross-source item and the pure conversions from each source's own shapes.
+
+use schemars::JsonSchema;
+use serde::{Deserialize, Serialize};
+use wh_http::clock;
+
+/// Where an item comes from.
+#[derive(
+    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
+)]
+#[serde(rename_all = "snake_case")]
+pub enum Origin {
+    Ans,
+    Brightspace,
+    Mijn,
+}
+
+impl Origin {
+    pub fn as_str(self) -> &'static str {
+        match self {
+            Origin::Ans => "ans",
+            Origin::Brightspace => "brightspace",
+            Origin::Mijn => "mijn",
+        }
+    }
+}
+
+impl std::str::FromStr for Origin {
+    type Err = String;
+    fn from_str(s: &str) -> Result<Self, String> {
+        match s.trim().to_lowercase().as_str() {
+            "ans" => Ok(Self::Ans),
+            "brightspace" | "bs" => Ok(Self::Brightspace),
+            "mijn" => Ok(Self::Mijn),
+            other => Err(format!(
+                "unknown source {other:?}: use ans, brightspace or mijn"
+            )),
+        }
+    }
+}
+
+/// What an item is.
+#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
+#[serde(rename_all = "snake_case")]
+pub enum Kind {
+    /// An Ans assignment (its end is the deadline).
+    Assignment,
+    /// A Brightspace dropbox folder (its due date is the deadline).
+    Dropbox,
+    /// A Brightspace calendar event.
+    Event,
+    /// A result published on Ans.
+    Result,
+    /// An official (Osiris) test result from mijn.windesheim.
+    OfficialResult,
+    /// A course announcement (Brightspace) or a Windesheim announcement (mijn).
+    Announcement,
+    /// Windesheim news (mijn).
+    News,
+    /// A personal message (mijn).
+    Message,
+    /// An assignment or dropbox folder that was not listed the last time.
+    NewAssignment,
+}
+
+/// One item of an aggregated tool, whatever its source.
+#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
+pub struct Item {
+    pub source: Origin,
+    pub kind: Kind,
+    pub course: Option<String>,
+    pub title: String,
+    /// The moment the item is about, local Dutch time (`2026-12-15T17:00`, or a date): the
+    /// deadline (`deadlines`), the publication or change (`whats_new`).
+    pub at: Option<String>,
+    /// The same moment in Unix seconds, for sorting and comparing across sources.
+    pub at_unix: Option<i64>,
+    /// When it opens (Ans start, Brightspace availability), local time.
+    pub starts_at: Option<String>,
+    pub detail: Option<String>,
+    /// The item in its source: `ans:assignment/<id>` (→ `ans_result`),
+    /// `brightspace:folder/<course>/<id>` (→ `bs_assignments`), `brightspace:event/<id>`
+    /// (→ `bs_calendar`), `ans:result/<id>`, `brightspace:news/<course>/<id>`
+    /// (→ `bs_announcements`), `mijn:test/<id>` (→ `official_results`), `mijn:news/<id>`,
+    /// `mijn:announcement/<id>`, `mijn:message/<id>` (→ `mijn_news`).
+    pub reference: String,
+    pub url: Option<String>,
+    /// References of the same item in other sources (merged into this one).
+    pub also: Vec<String>,
+}
+
+impl Item {
+    fn new(source: Origin, kind: Kind, title: &str, reference: String) -> Self {
+        Self {
+            source,
+            kind,
+            course: None,
+            title: title.trim().to_owned(),
+            at: None,
+            at_unix: None,
+            starts_at: None,
+            detail: None,
+            reference,
+            url: None,
+            also: Vec::new(),
+        }
+    }
+
+    /// Set `at` (local text) and `at_unix` from it.
+    fn at(mut self, local: Option<&str>) -> Self {
+        self.at = local.map(str::to_owned);
+        self.at_unix = local.and_then(clock::unix_from_local);
+        self
+    }
+}
+
+fn join(parts: &[Option<String>]) -> Option<String> {
+    let parts: Vec<&str> = parts
+        .iter()
+        .flatten()
+        .map(|s| s.trim())
+        .filter(|s| !s.is_empty())
+        .collect();
+    (!parts.is_empty()).then(|| parts.join("; "))
+}
+
+/// An Ans assignment, due at its end.
+pub fn ans_assignment(a: &wh_ans::Assignment) -> Item {
+    let mut item = Item::new(
+        Origin::Ans,
+        Kind::Assignment,
+        &a.title,
+        format!("ans:assignment/{}", a.id),
+    )
+    .at(a.ends_at.as_deref());
+    item.course = Some(a.course.clone());
+    item.starts_at = a.starts_at.clone();
+    item.detail = join(&[a.kind.clone(), a.location.clone(), a.ans_status.clone()]);
+    item
+}
+
+/// A Brightspace dropbox folder, due at its due date (else its end).
+pub fn bs_folder(a: &wh_brightspace::Assignment) -> Item {
+    let due = a.due_at.as_deref().or(a.available_until.as_deref());
+    let mut item = Item::new(
+        Origin::Brightspace,
+        Kind::Dropbox,
+        &a.name,
+        format!("brightspace:folder/{}/{}", a.course_id, a.id),
+    )
+    .at(due);
+    item.course = Some(a.course.clone());
+    item.starts_at = a.available_from.clone();
+    let state = serde_json::to_value(a.state)
+        .ok()
+        .and_then(|v| v.as_str().map(|s| s.replace('_', " ")));
+    item.detail = join(&[
+        state,
+        a.past_due.then(|| "past due".to_owned()),
+        a.submitted_late.then(|| "submitted late".to_owned()),
+    ]);
+    item
+}
+
+/// A Brightspace calendar event, at its start.
+pub fn bs_event(e: &wh_brightspace::Event) -> Item {
+    let mut item = Item::new(
+        Origin::Brightspace,
+        Kind::Event,
+        &e.title,
+        format!("brightspace:event/{}", e.id),
+    )
+    .at(e.starts_at.as_deref());
+    item.course = e.course.clone();
+    item.detail = join(&[e.location.clone(), e.description.clone()]);
+    item.url = e.url.clone();
+    item
+}
+
+/// A result in Ans' results feed (a date only).
+pub fn ans_feed(f: &wh_ans::FeedEntry) -> Item {
+    let mut item = Item::new(
+        Origin::Ans,
+        Kind::Result,
+        &f.assignment,
+        format!("ans:result/{}", f.result_id),
+    )
+    .at(f.day.as_deref());
+    item.course = Some(f.course.clone());
+    item.detail = Some(format!("result published {}", f.date));
+    item
+}
+
+/// A Brightspace announcement.
+pub fn bs_announcement(a: &wh_brightspace::Announcement) -> Item {
+    let mut item = Item::new(
+        Origin::Brightspace,
+        Kind::Announcement,
+        &a.title,
+        format!("brightspace:news/{}/{}", a.course_id, a.id),
+    )
+    .at(a.published_at.as_deref());
+    item.course = Some(a.course.clone());
+    item.detail = a.text.clone();
+    item
+}
+
+/// An official test result, at its last change (else its test date).
+pub fn mijn_test(t: &wh_mijn::TestResult) -> Item {
+    let mut item = Item::new(
+        Origin::Mijn,
+        Kind::OfficialResult,
+        &t.test,
+        format!("mijn:test/{}", t.id),
+    )
+    .at(t.modified_at.as_deref().or(t.tested_on.as_deref()));
+    item.course = t.course.clone();
+    item.detail = Some(format!("{} ({})", t.grade, t.status));
+    item
+}
+
+/// A news item, announcement or personal message from mijn.windesheim.
+pub fn mijn_news(n: &wh_mijn::NewsItem) -> Item {
+    let (kind, prefix) = match n.kind {
+        wh_mijn::NewsKind::News => (Kind::News, "news"),
+        wh_mijn::NewsKind::Announcement => (Kind::Announcement, "announcement"),
+        wh_mijn::NewsKind::Message => (Kind::Message, "message"),
+    };
+    let mut item = Item::new(
+        Origin::Mijn,
+        kind,
+        &n.title,
+        format!("mijn:{prefix}/{}", n.id),
+    )
+    .at(n.published_at.as_deref());
+    item.detail = n.text.clone();
+    item.url = n.url.clone();
+    item
+}
+
+/// `item` as a newly listed assignment (`whats_new`): no moment of its own (the list does not say
+/// when it appeared); its deadline goes into the detail.
+pub fn as_new(mut item: Item) -> Item {
+    let due = item.at.take().map(|d| format!("due {d}"));
+    item.at_unix = None;
+    item.detail = join(&[due, item.detail.take()]);
+    item.kind = Kind::NewAssignment;
+    item
+}
+
+#[cfg(test)]
+mod tests {
+    use super::*;
+
+    #[test]
+    fn sources_parse_by_name() {
+        assert_eq!("BS".parse::<Origin>(), Ok(Origin::Brightspace));
+        assert_eq!("mijn".parse::<Origin>(), Ok(Origin::Mijn));
+        assert!("outlook".parse::<Origin>().is_err());
+    }
+
+    #[test]
+    fn a_local_moment_also_gets_its_unix_time() {
+        let item = Item::new(Origin::Ans, Kind::Assignment, " T ", "r".into())
+            .at(Some("2026-12-15T17:00"));
+        assert_eq!(item.title, "T");
+        assert_eq!(item.at_unix, clock::unix_from_local("2026-12-15T17:00"));
+        let item = Item::new(Origin::Ans, Kind::Assignment, "T", "r".into()).at(Some("soon"));
+        assert_eq!((item.at.as_deref(), item.at_unix), (Some("soon"), None));
+    }
+}
diff --git a/crates/wh-core/src/lib.rs b/crates/wh-core/src/lib.rs
new file mode 100644
index 0000000..ed3a05f
--- /dev/null
+++ b/crates/wh-core/src/lib.rs
@@ -0,0 +1,13 @@
+//! Cross-source logic (spec §4, §5): one item shape for every source ([`item`]), merging and
+//! de-duplication ([`merge`]), the "last seen" markers of `whats_new` ([`seen`]) and how each
+//! source fared in an aggregated call ([`run`]). An aggregated call never fails as a whole
+//! because one source failed: every source reports `ok`, `error` or `login_required` on its own.
+
+pub mod item;
+pub mod merge;
+pub mod run;
+pub mod seen;
+
+pub use item::{Item, Kind, Origin};
+pub use run::{Failure, Gathered, SourceRun};
+pub use seen::Seen;
diff --git a/crates/wh-core/src/merge.rs b/crates/wh-core/src/merge.rs
new file mode 100644
index 0000000..3c63324
--- /dev/null
+++ b/crates/wh-core/src/merge.rs
@@ -0,0 +1,173 @@
+//! Merging items of several sources: sorting, and one item for what two sources both list.
+
+use crate::item::{Item, Kind};
+
+/// Lower case letters and digits, every other run of characters one space, with a space at both
+/// ends (so `contains` compares whole words).
+pub fn words(s: &str) -> String {
+    let mut out = String::from(" ");
+    for c in s.chars().flat_map(char::to_lowercase) {
+        if c.is_alphanumeric() {
+            out.push(c);
+        } else if !out.ends_with(' ') {
+            out.push(' ');
+        }
+    }
+    if !out.ends_with(' ') {
+        out.push(' ');
+    }
+    out
+}
+
+/// Two items name the same thing: the same moment (to the minute) and one title, as whole words,
+/// within the other (at least 4 characters). Items of one source are never merged.
+pub fn same(a: &Item, b: &Item) -> bool {
+    if a.source == b.source {
+        return false;
+    }
+    let (Some(ta), Some(tb)) = (a.at_unix, b.at_unix) else {
+        return false;
+    };
+    if ta / 60 != tb / 60 {
+        return false;
+    }
+    let (wa, wb) = (words(&a.title), words(&b.title));
+    let (short, long) = if wa.len() <= wb.len() {
+        (wa, wb)
+    } else {
+        (wb, wa)
+    };
+    short.trim().len() >= 4 && long.contains(&short)
+}
+
+/// Which of two equal items stays: an assignment or folder before a calendar event, else the
+/// earlier source (Ans, Brightspace, mijn).
+fn rank(item: &Item) -> (u8, crate::item::Origin) {
+    let kind = match item.kind {
+        Kind::Assignment | Kind::Dropbox => 0,
+        _ => 1,
+    };
+    (kind, item.source)
+}
+
+/// Sorted by moment (items without one last), then source and title; an item that another
+/// source also lists is merged into one, with the other's reference in `also`.
+pub fn merged(mut items: Vec<Item>) -> Vec<Item> {
+    items.sort_by_key(rank);
+    let mut out: Vec<Item> = Vec::new();
+    for item in items {
+        match out.iter_mut().find(|kept| same(kept, &item)) {
+            Some(kept) => {
+                kept.also.push(item.reference);
+                kept.also.extend(item.also);
+            }
+            None => out.push(item),
+        }
+    }
+    out.sort_by(|a, b| {
+        (a.at_unix.is_none(), a.at_unix, a.source, &a.title).cmp(&(
+            b.at_unix.is_none(),
+            b.at_unix,
+            b.source,
+            &b.title,
+        ))
+    });
+    out
+}
+
+/// Brightspace calendar events that belong to a listed dropbox folder (the folder's own due-date
+/// event links to the folder): left out, the folder stays.
+pub fn without_folder_events(
+    events: Vec<wh_brightspace::Event>,
+    folders: &[wh_brightspace::Assignment],
+) -> Vec<wh_brightspace::Event> {
+    events
+        .into_iter()
+        .filter(|e| {
+            let Some(link) = e.link.as_deref() else {
+                return true;
+            };
+            let link = link.to_lowercase();
+            !(link.contains("dropbox")
+                && folders.iter().any(|f| {
+                    Some(f.course_id) == e.course_id
+                        && (link.contains(&format!("db={}", f.id))
+                            || link.contains(&format!("/folders/{}", f.id))
+                            || link.contains(&format!("/{}/", f.id)))
+                }))
+        })
+        .collect()
+}
+
+#[cfg(test)]
+mod tests {
+    use super::*;
+    use crate::item::Origin;
+
+    fn item(source: Origin, kind: Kind, title: &str, at: Option<i64>) -> Item {
+        Item {
+            source,
+            kind,
+            course: None,
+            title: title.into(),
+            at: None,
+            at_unix: at,
+            starts_at: None,
+            detail: None,
+            reference: format!("{}:{title}", source.as_str()),
+            url: None,
+            also: Vec::new(),
+        }
+    }
+
+    #[test]
+    fn words_are_compared_whole() {
+        assert_eq!(words("DP18 - IP-plan!"), " dp18 ip plan ");
+        assert!(words("Inleverpunt DP18 - IP plan").contains(&words("DP18 IP Plan")));
+        assert!(!words("DP180").contains(&words("DP18")));
+    }
+
+    #[test]
+    fn the_same_deadline_in_two_sources_becomes_one_item() {
+        let t = Some(1_797_000_000);
+        let ans = item(Origin::Ans, Kind::Assignment, "DP18 - IP Plan", t);
+        let event = item(
+            Origin::Brightspace,
+            Kind::Event,
+            "Inleverpunt DP18 IP plan",
+            t,
+        );
+        let other = item(Origin::Brightspace, Kind::Event, "DP19 Simulatie", t);
+        let later = item(
+            Origin::Brightspace,
+            Kind::Event,
+            "DP18 IP Plan",
+            Some(1_797_000_060),
+        );
+        let none = item(Origin::Mijn, Kind::News, "DP18 IP Plan", None);
+        let out = merged(vec![none, later, event, other, ans]);
+        let titles: Vec<&str> = out.iter().map(|i| i.title.as_str()).collect();
+        assert_eq!(
+            titles,
+            vec![
+                "DP18 - IP Plan",
+                "DP19 Simulatie",
+                "DP18 IP Plan",
+                "DP18 IP Plan"
+            ]
+        );
+        assert_eq!(out[0].also, vec!["brightspace:Inleverpunt DP18 IP plan"]);
+        assert!(out[3].at_unix.is_none());
+    }
+
+    #[test]
+    fn one_source_is_never_merged_with_itself_and_short_titles_never_match() {
+        let t = Some(1_797_000_000);
+        let a = item(Origin::Ans, Kind::Assignment, "DP1", t);
+        let b = item(Origin::Brightspace, Kind::Event, "DP1", t);
+        assert!(!same(&a, &b));
+        let c = item(Origin::Ans, Kind::Assignment, "DP18 IP Plan", t);
+        let d = item(Origin::Ans, Kind::Assignment, "DP18 IP Plan", t);
+        assert_eq!(merged(vec![c, d]).len(), 2);
+    }
+}
diff --git a/crates/wh-core/src/run.rs b/crates/wh-core/src/run.rs
new file mode 100644
index 0000000..66c4db2
--- /dev/null
+++ b/crates/wh-core/src/run.rs
@@ -0,0 +1,93 @@
+//! How each source fared in an aggregated call.
+
+use wh_session::{Renewal, SessionError};
+
+use crate::item::{Item, Origin};
+
+/// Why one part of an aggregated call has no answer.
+#[derive(Debug)]
+pub enum Failure {
+    /// No working session (login required, lock busy, …).
+    Session(SessionError),
+    Ans(wh_ans::AnsError),
+    Brightspace(wh_brightspace::BsError),
+    Mijn(wh_mijn::MijnError),
+}
+
+impl Failure {
+    /// Only a new login with 2FA helps.
+    pub fn login_required(&self) -> bool {
+        matches!(
+            self,
+            Failure::Session(e)
+                if matches!(e.root(), SessionError::LoginRequired | SessionError::SignedOut)
+        )
+    }
+}
+
+/// One read of an aggregated call (`ans` `assignments`, `brightspace` `calendar`, …).
+#[derive(Debug)]
+pub struct SourceRun {
+    pub source: Origin,
+    pub part: &'static str,
+    pub renewal: Renewal,
+    /// `None`: the read worked.
+    pub failure: Option<Failure>,
+}
+
+/// An aggregated call's items and every read it made.
+#[derive(Debug)]
+pub struct Gathered {
+    pub items: Vec<Item>,
+    pub runs: Vec<SourceRun>,
+}
+
+/// The value of a source's answer, recording the run: a session problem or the source's own
+/// error is a failed run (and `None`), never an error of the whole call.
+pub fn record<T, E>(
+    runs: &mut Vec<SourceRun>,
+    source: Origin,
+    part: &'static str,
+    outcome: wh_session::Outcome<T, E>,
+    wrap: fn(E) -> Failure,
+) -> Option<T> {
+    let (value, renewal, failure) = match outcome {
+        Err(e) => (None, e.renewal(), Some(Failure::Session(e))),
+        Ok(answer) => match answer.result {
+            Ok(v) => (Some(v), answer.renewal, None),
+            Err(e) => (None, answer.renewal, Some(wrap(e))),
+        },
+    };
+    runs.push(SourceRun {
+        source,
+        part,
+        renewal,
+        failure,
+    });
+    value
+}
+
+#[cfg(test)]
+mod tests {
+    use super::*;
+
+    #[test]
+    fn a_failed_read_is_recorded_not_returned() {
+        let mut runs = Vec::new();
+        let ok: wh_session::Outcome<u8, wh_mijn::MijnError> = Ok(wh_session::Answer {
+            result: Ok(1),
+            renewal: Renewal::Silent,
+        });
+        assert_eq!(
+            record(&mut runs, Origin::Mijn, "news", ok, Failure::Mijn),
+            Some(1)
+        );
+        let gone: wh_session::Outcome<u8, wh_mijn::MijnError> = Err(SessionError::LoginRequired);
+        assert_eq!(
+            record(&mut runs, Origin::Mijn, "news", gone, Failure::Mijn),
+            None
+        );
+        assert!(runs[0].failure.is_none() && runs[0].renewal == Renewal::Silent);
+        assert!(runs[1].failure.as_ref().unwrap().login_required());
+    }
+}
diff --git a/crates/wh-core/src/seen.rs b/crates/wh-core/src/seen.rs
new file mode 100644
index 0000000..35ef0db
--- /dev/null
+++ b/crates/wh-core/src/seen.rs
@@ -0,0 +1,112 @@
+//! What `whats_new` saw last time, per source: the time of the last look, and the assignment
+//! and folder ids listed then (Ans and Brightspace show no "created" date, so a new one is an id
+//! not seen before). Kept in `<state_dir>/whats_new.json` (owner-only); a missing or unreadable
+//! file starts afresh. Two processes may race: the last writer wins (at worst an item shows twice).
+
+use std::collections::{BTreeMap, BTreeSet};
+use std::io::Write;
+use std::path::{Path, PathBuf};
+
+use serde::{Deserialize, Serialize};
+
+use crate::item::Origin;
+
+pub const FILE: &str = "whats_new.json";
+
+#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
+pub struct Seen {
+    /// Unix seconds of the last `whats_new` per source (`ans`, `brightspace`, `mijn`).
+    #[serde(default)]
+    pub last: BTreeMap<String, i64>,
+    /// Ans assignment ids listed last time (`None`: never listed).
+    #[serde(default)]
+    pub ans_assignments: Option<BTreeSet<u64>>,
+    /// Brightspace folder ids listed last time.
+    #[serde(default)]
+    pub bs_folders: Option<BTreeSet<u64>>,
+}
+
+fn path(dir: &Path) -> PathBuf {
+    dir.join(FILE)
+}
+
+impl Seen {
+    pub fn load(dir: &Path) -> Self {
+        std::fs::read_to_string(path(dir))
+            .ok()
+            .and_then(|s| serde_json::from_str(&s).ok())
+            .unwrap_or_default()
+    }
+
+    /// Written to a temporary file first, then renamed over the old one.
+    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
+        std::fs::create_dir_all(dir)?;
+        let tmp = dir.join(format!("{FILE}.{}.tmp", std::process::id()));
+        let mut options = std::fs::OpenOptions::new();
+        options.write(true).create(true).truncate(true);
+        #[cfg(unix)]
+        {
+            use std::os::unix::fs::OpenOptionsExt;
+            options.mode(0o600);
+        }
+        let mut file = options.open(&tmp)?;
+        file.write_all(&serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?)?;
+        file.sync_all()?;
+        std::fs::rename(&tmp, path(dir))
+    }
+
+    pub fn last(&self, source: Origin) -> Option<i64> {
+        self.last.get(source.as_str()).copied()
+    }
+
+    pub fn mark(&mut self, source: Origin, at: i64) {
+        self.last.insert(source.as_str().to_owned(), at);
+    }
+
+    /// The ids of `now` that `before` did not have; nothing when there was no earlier list
+    /// (the first look only records).
+    pub fn new_ids(before: Option<&BTreeSet<u64>>, now: &BTreeSet<u64>) -> BTreeSet<u64> {
+        match before {
+            Some(b) => now.difference(b).copied().collect(),
+            None => BTreeSet::new(),
+        }
+    }
+}
+
+#[cfg(test)]
+mod tests {
+    use super::*;
+
+    #[test]
+    fn markers_survive_a_save_and_a_broken_file_starts_afresh() {
+        let dir = tempfile::tempdir().unwrap();
+        assert_eq!(Seen::load(dir.path()), Seen::default());
+        let mut seen = Seen::default();
+        seen.mark(Origin::Brightspace, 42);
+        seen.ans_assignments = Some([1, 2].into());
+        seen.save(dir.path()).unwrap();
+        let back = Seen::load(dir.path());
+        assert_eq!(back.last(Origin::Brightspace), Some(42));
+        assert_eq!(back.last(Origin::Ans), None);
+        assert_eq!(back, seen);
+        #[cfg(unix)]
+        {
+            use std::os::unix::fs::PermissionsExt;
+            let mode = std::fs::metadata(dir.path().join(FILE))
+                .unwrap()
+                .permissions()
+                .mode();
+            assert_eq!(mode & 0o777, 0o600);
+        }
+        std::fs::write(dir.path().join(FILE), "{").unwrap();
+        assert_eq!(Seen::load(dir.path()), Seen::default());
+    }
+
+    #[test]
+    fn new_ids_only_after_a_first_list() {
+        let now: BTreeSet<u64> = [1, 2, 3].into();
+        assert!(Seen::new_ids(None, &now).is_empty());
+        let before: BTreeSet<u64> = [1, 2].into();
+        assert_eq!(Seen::new_ids(Some(&before), &now), [3].into());
+    }
+}
PATCH
```

- [ ] **Step 2: Run the tests**

Run: `cargo test -p wh-core`
Expected: unit 8 passed.

- [ ] **Step 3: Check the workspace**

Run: `cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`
Expected: no warnings; 464 tests pass.

- [ ] **Step 4: Commit**

```bash
git add Cargo.toml Cargo.lock crates/wh-core
git commit -m "feat(wh-core): normalised cross-source item, merging, whats_new markers, per-source runs

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```


### Task 6: `Core::deadlines` and `Core::whats_new`

`Core` holds the three source clients (sharing one session manager), the state dir and a clock. `deadlines(from, to)`: local dates (default today + 13 days, at most 366); Ans assignments due in range (by their end), Brightspace folders (by due date, else end), Brightspace calendar events (without the folders' own events), merged. `whats_new(since)`: per source the cutoff is `since`, else the marker, else one week back; Ans feed entries on or after the cutoff's date, new Ans assignment ids, Brightspace announcements since the cutoff (checked again locally), new folder ids, official test results changed since, mijn news/announcements/messages since; newest first, new assignments last. Without `since` a source whose reads all worked gets its marker set to now and the id lists are stored; with `since` nothing is stored (a look back does not use up "new"). The Ans assignment and Brightspace folder lists are kept 120 s (`MEMO_SECS`). Tests run all three sources on one wiremock server (`Endpoints::for_base` puts every host there) with the committed fixtures of the source crates.

**Files:**
- Create: `crates/wh-core/src/core.rs`
- Modify: `crates/wh-core/src/lib.rs`
- Test: `crates/wh-core/tests/common/mod.rs`, `crates/wh-core/tests/core.rs`

**Interfaces:**
- Consumes: Task 5; `AnsClient::{find_assignments, results_feed}`, `BsClient::{assignments, calendar, announcements}`, `MijnClient::{official_results, news}`, `wh_http::clock::{amsterdam_local, day_number, local_midnight, civil, unix_from_local}`.
- Produces:
  - `pub const MEMO_SECS: i64 = 120;`
  - `Core<S: SecretStore + 'static>` (`Clone`): `new(AnsClient<S>, BsClient<S>, MijnClient<S>, state_dir: &Path) -> Self`, `with_clock(self, fn() -> i64) -> Self`, `async deadlines(&self, from: Option<&str>, to: Option<&str>) -> Result<Deadlines, String>`, `async whats_new(&self, since: Option<&str>) -> Result<WhatsNew, String>`; crate-internal `now`, `ans_assignments`, `bs_assignments`, fields `ans`, `bs`, `mijn`, `state_dir`
  - `Deadlines { from: String, to: String, gathered: Gathered }`, `WhatsNew { since: BTreeMap<Origin, String>, marked: bool, gathered: Gathered }`

- [ ] **Step 1: Write the failing tests**

```bash
git apply --ignore-whitespace <<'PATCH'
diff --git a/crates/wh-core/tests/common/mod.rs b/crates/wh-core/tests/common/mod.rs
new file mode 100644
index 0000000..a1b3095
--- /dev/null
+++ b/crates/wh-core/tests/common/mod.rs
@@ -0,0 +1,166 @@
+//! Ans, Brightspace and mijn.windesheim on one wiremock server, with the anonymised fixtures of
+//! the source crates, and a session that works for all three.
+#![allow(dead_code)]
+
+use std::path::Path;
+use std::sync::Arc;
+
+use wh_ans::AnsClient;
+use wh_auth::Endpoints;
+use wh_brightspace::BsClient;
+use wh_core::Core;
+use wh_mijn::MijnClient;
+use wh_session::{MemoryStore, SecretStore, SessionManager, password_key};
+use wiremock::matchers::{body_string_contains, method, path, path_regex};
+use wiremock::{Mock, MockServer, ResponseTemplate};
+
+pub const ACCOUNT: &str = "s1234567@student.windesheim.nl";
+const KEY: [u8; 32] = [8; 32];
+pub const LE: &str = "/d2l/api/le/1.98";
+pub const LP: &str = "/d2l/api/lp/1.57";
+
+/// 2026-12-02 08:30 UTC (09:30 in Amsterdam).
+pub fn fixed_now() -> i64 {
+    1_796_200_200
+}
+
+pub fn fixture(krate: &str, name: &str, base: &str) -> String {
+    let p = format!(
+        "{}/../{krate}/tests/fixtures/{name}",
+        env!("CARGO_MANIFEST_DIR")
+    );
+    std::fs::read_to_string(&p)
+        .unwrap_or_else(|e| panic!("{p}: {e}"))
+        .replace("https://ans.app", base)
+        .replace("https://leren.windesheim.nl", base)
+}
+
+fn html(body: String) -> ResponseTemplate {
+    ResponseTemplate::new(200)
+        .insert_header("content-type", "text/html; charset=utf-8")
+        .set_body_string(body)
+}
+
+fn json(body: String) -> ResponseTemplate {
+    ResponseTemplate::new(200).set_body_raw(body.into_bytes(), "application/json; charset=UTF-8")
+}
+
+pub fn manager(server: &MockServer, dir: &Path) -> Arc<SessionManager<MemoryStore>> {
+    let ep = Endpoints::for_base(&server.uri().parse().unwrap());
+    let jar = wh_http::jar_from_json("").unwrap();
+    {
+        let mut jar = jar.lock().unwrap();
+        jar.parse("__Host-ans_session=old; Path=/", &ep.ans)
+            .unwrap();
+        jar.parse("d2lSessionVal=old; Path=/", &ep.brightspace)
+            .unwrap();
+    }
+    let data = wh_session::SessionData {
+        cookies: wh_http::jar_to_json(&jar).unwrap(),
+        mijn_token: Some(wh_auth::TokenSet {
+            access_token: "AT".into(),
+            refresh_token: None,
+            expires_at: wh_auth::entra::now() + 3600,
+            scope: "s".into(),
+        }),
+        logged_in_at: Some(1),
+    };
+    wh_session::SessionFile::new(dir).save(&KEY, &data).unwrap();
+    let store = MemoryStore::default();
+    store.set(wh_session::SESSION_KEY, &KEY).unwrap();
+    store.set(&password_key(ACCOUNT), b"pw").unwrap();
+    Arc::new(SessionManager::new(store, dir, ep, ACCOUNT.into()))
+}
+
+pub fn core(server: &MockServer, dir: &Path) -> Core<MemoryStore> {
+    let m = manager(server, dir);
+    Core::new(
+        AnsClient::new(m.clone()),
+        BsClient::new(m.clone()).with_clock(fixed_now),
+        MijnClient::new(m).with_clock(fixed_now),
+        dir,
+    )
+    .with_clock(fixed_now)
+}
+
+pub async fn ans(server: &MockServer) {
+    let base = server.uri();
+    for (at, name) in [
+        ("/universities/178/courses", "courses.html"),
+        (
+            "/universities/178/courses/716245/assignments",
+            "assignments.html",
+        ),
+        ("/my/results", "my_results.turbo_stream.html"),
+    ] {
+        Mock::given(method("GET"))
+            .and(path(at))
+            .respond_with(html(fixture("wh-ans", name, &base)))
+            .mount(server)
+            .await;
+    }
+}
+
+pub async fn brightspace(server: &MockServer) {
+    let base = server.uri();
+    for (at, name) in [
+        (
+            format!("{LP}/enrollments/myenrollments/"),
+            "myenrollments.json",
+        ),
+        (format!("{LP}/users/whoami"), "whoami.json"),
+        (
+            format!("{LE}/202642/dropbox/folders/"),
+            "dropbox_folders.json",
+        ),
+        (format!("{LE}/calendar/events/myEvents/"), "calendar.json"),
+        (format!("{LE}/202642/news/"), "news.json"),
+    ] {
+        Mock::given(method("GET"))
+            .and(path(at))
+            .respond_with(json(fixture("wh-brightspace", name, &base)))
+            .mount(server)
+            .await;
+    }
+    Mock::given(method("GET"))
+        .and(path_regex(r"/mysubmissions/$"))
+        .respond_with(json(fixture(
+            "wh-brightspace",
+            "mysubmissions_empty.json",
+            &base,
+        )))
+        .mount(server)
+        .await;
+}
+
+pub async fn mijn(server: &MockServer) {
+    for (needle, name) in [
+        ("query Me {", "me.json"),
+        ("query Progress", "study_progress.json"),
+        ("query Courses", "course_results.json"),
+        ("query Tests", "test_results.json"),
+        ("query Latest", "latest_test_results.json"),
+        ("query News", "news.json"),
+        ("query Announcements", "announcements_page2.json"),
+        ("query Messages", "user_messages.json"),
+        ("query Schedule", "schedule.json"),
+    ] {
+        Mock::given(method("POST"))
+            .and(path("/api/graphql"))
+            .and(body_string_contains(needle))
+            .respond_with(json(fixture("wh-mijn", name, "")))
+            .mount(server)
+            .await;
+    }
+}
+
+/// GET requests to `at` the server received.
+pub async fn hits(server: &MockServer, at: &str) -> usize {
+    server
+        .received_requests()
+        .await
+        .unwrap_or_default()
+        .iter()
+        .filter(|r| r.url.path() == at)
+        .count()
+}
diff --git a/crates/wh-core/tests/core.rs b/crates/wh-core/tests/core.rs
new file mode 100644
index 0000000..f7face7
--- /dev/null
+++ b/crates/wh-core/tests/core.rs
@@ -0,0 +1,176 @@
+//! `deadlines` and `whats_new` against all three sources on one mock server.
+
+mod common;
+
+use common::{ans, brightspace, core, hits, mijn};
+use wh_core::{Kind, Origin};
+use wiremock::MockServer;
+
+#[tokio::test]
+async fn deadlines_merge_every_source_in_time_order() {
+    let server = MockServer::start().await;
+    ans(&server).await;
+    brightspace(&server).await;
+    let dir = tempfile::tempdir().unwrap();
+    let c = core(&server, dir.path());
+    let d = c
+        .deadlines(Some("2026-10-01"), Some("2027-01-31"))
+        .await
+        .unwrap();
+    assert_eq!(
+        (d.from.as_str(), d.to.as_str()),
+        ("2026-10-01", "2027-01-31")
+    );
+    let runs: Vec<(Origin, &str, bool)> = d
+        .gathered
+        .runs
+        .iter()
+        .map(|r| (r.source, r.part, r.failure.is_none()))
+        .collect();
+    assert_eq!(
+        runs,
+        vec![
+            (Origin::Ans, "assignments", true),
+            (Origin::Brightspace, "assignments", true),
+            (Origin::Brightspace, "calendar", true),
+        ]
+    );
+    let items = &d.gathered.items;
+    assert!(items.iter().any(|i| i.kind == Kind::Assignment));
+    assert!(items.iter().any(|i| i.kind == Kind::Dropbox));
+    assert!(items.iter().any(|i| i.kind == Kind::Event));
+    assert!(
+        items.windows(2).all(|w| w[0].at_unix <= w[1].at_unix),
+        "{items:#?}"
+    );
+    assert!(items.iter().all(|i| i.at_unix.is_some()));
+    // the default range is today and the next 13 days, read again from the kept lists
+    let before = hits(&server, "/universities/178/courses").await;
+    let d = c.deadlines(None, None).await.unwrap();
+    assert_eq!(
+        (d.from.as_str(), d.to.as_str()),
+        ("2026-12-02", "2026-12-15")
+    );
+    assert_eq!(hits(&server, "/universities/178/courses").await, before);
+    assert!(c.deadlines(Some("morgen"), None).await.is_err());
+}
+
+#[tokio::test]
+async fn a_failing_source_is_reported_and_the_others_still_count() {
+    let server = MockServer::start().await;
+    // no Ans pages: Ans answers 404
+    brightspace(&server).await;
+    let dir = tempfile::tempdir().unwrap();
+    let d = core(&server, dir.path())
+        .deadlines(Some("2026-10-01"), Some("2027-01-31"))
+        .await
+        .unwrap();
+    let ans_run = &d.gathered.runs[0];
+    assert_eq!(ans_run.source, Origin::Ans);
+    assert!(ans_run.failure.is_some());
+    assert!(!ans_run.failure.as_ref().unwrap().login_required());
+    assert!(d.gathered.runs[1..].iter().all(|r| r.failure.is_none()));
+    assert!(
+        d.gathered
+            .items
+            .iter()
+            .all(|i| i.source == Origin::Brightspace)
+    );
+    assert!(!d.gathered.items.is_empty());
+}
+
+#[tokio::test]
+async fn whats_new_remembers_what_it_showed() {
+    let server = MockServer::start().await;
+    ans(&server).await;
+    brightspace(&server).await;
+    mijn(&server).await;
+    let dir = tempfile::tempdir().unwrap();
+    let c = core(&server, dir.path());
+    let first = c.whats_new(None).await.unwrap();
+    assert!(first.marked);
+    // first look: one week back
+    assert_eq!(first.since[&Origin::Ans], "2026-11-25T09:30");
+    assert!(
+        first.gathered.runs.iter().all(|r| r.failure.is_none()),
+        "{:?}",
+        first.gathered.runs
+    );
+    let kinds: Vec<Kind> = first.gathered.items.iter().map(|i| i.kind).collect();
+    // the first look lists assignments only to remember them
+    assert!(!kinds.contains(&Kind::NewAssignment), "{kinds:?}");
+    assert!(kinds.contains(&Kind::OfficialResult), "{kinds:?}");
+    assert!(kinds.contains(&Kind::Result), "{kinds:?}");
+    assert!(kinds.contains(&Kind::Announcement), "{kinds:?}");
+    assert!(
+        first
+            .gathered
+            .items
+            .windows(2)
+            .all(|w| w[0].at_unix >= w[1].at_unix),
+        "newest first"
+    );
+    let seen = wh_core::Seen::load(dir.path());
+    assert_eq!(seen.last(Origin::Mijn), Some(common::fixed_now()));
+    assert!(seen.ans_assignments.as_ref().is_some_and(|s| !s.is_empty()));
+
+    // the second look starts at the markers: nothing of the week before comes back
+    let second = c.whats_new(None).await.unwrap();
+    assert_eq!(second.since[&Origin::Mijn], "2026-12-02T09:30");
+    assert!(
+        second
+            .gathered
+            .items
+            .iter()
+            .all(|i| i.source == Origin::Ans && i.kind == Kind::Result),
+        "{:#?}",
+        second.gathered.items
+    );
+
+    // `since` looks further back and leaves the markers alone
+    let back = c.whats_new(Some("2026-11-01")).await.unwrap();
+    assert!(!back.marked);
+    assert_eq!(back.since[&Origin::Brightspace], "2026-11-01T00:00");
+    assert_eq!(
+        wh_core::Seen::load(dir.path()).last(Origin::Mijn),
+        Some(common::fixed_now())
+    );
+}
+
+#[tokio::test]
+async fn a_new_folder_is_reported_once() {
+    let server = MockServer::start().await;
+    ans(&server).await;
+    brightspace(&server).await;
+    mijn(&server).await;
+    let dir = tempfile::tempdir().unwrap();
+    // the folder list of last time lacked 179674; a look with `since` does not store the list
+    let seen = wh_core::Seen {
+        bs_folders: Some([179670, 179672, 179673].into()),
+        ..Default::default()
+    };
+    seen.save(dir.path()).unwrap();
+    core(&server, dir.path())
+        .whats_new(Some("2026-11-01"))
+        .await
+        .unwrap();
+    assert_eq!(wh_core::Seen::load(dir.path()), seen);
+    let out = core(&server, dir.path()).whats_new(None).await.unwrap();
+    let new: Vec<&str> = out
+        .gathered
+        .items
+        .iter()
+        .filter(|i| i.kind == Kind::NewAssignment)
+        .map(|i| i.reference.as_str())
+        .collect();
+    assert_eq!(new, vec!["brightspace:folder/202642/179674"]);
+    // reported once: the list is stored
+    let again = core(&server, dir.path()).whats_new(None).await.unwrap();
+    assert!(
+        !again
+            .gathered
+            .items
+            .iter()
+            .any(|i| i.kind == Kind::NewAssignment)
+    );
+}
PATCH
```

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p wh-core --test core`
Expected: compile error: unresolved import `wh_core::Core`.

- [ ] **Step 3: Implement**

```bash
git apply --ignore-whitespace <<'PATCH'
diff --git a/crates/wh-core/src/core.rs b/crates/wh-core/src/core.rs
new file mode 100644
index 0000000..c119efe
--- /dev/null
+++ b/crates/wh-core/src/core.rs
@@ -0,0 +1,377 @@
+//! `deadlines` and `whats_new`: every source read on its own (a failing source is a failed run,
+//! never a failed call), merged into one list.
+//!
+//! Lock budget: every source read takes the global session lock once (`with_session`), one read
+//! after the other (the lock serialises them anyway; there is no fan-out). `deadlines` takes it
+//! 2 + (Ans courses) times for Ans (the course list, then one per course) and twice for
+//! Brightspace (folders with the student's submissions, calendar); `whats_new` takes it for the
+//! Ans results feed, the Ans assignments, Brightspace announcements and folders, mijn results and
+//! mijn news. The assignment and folder lists (the costly reads) are kept for
+//! [`MEMO_SECS`] in this process, so `deadlines`, `whats_new` and a prompt that calls both read
+//! them once.
+
+use std::collections::{BTreeMap, BTreeSet};
+use std::path::{Path, PathBuf};
+use std::sync::{Arc, Mutex};
+
+use wh_ans::AnsClient;
+use wh_brightspace::BsClient;
+use wh_http::clock;
+use wh_mijn::MijnClient;
+use wh_session::SecretStore;
+
+use crate::item::{self, Item, Origin};
+use crate::merge;
+use crate::run::{Failure, Gathered, SourceRun, record};
+use crate::seen::Seen;
+
+/// How long the assignment and folder lists are reused.
+pub const MEMO_SECS: i64 = 120;
+/// The default `deadlines` range: this many days from today.
+const DEADLINE_DAYS: i64 = 14;
+const DEADLINE_MAX_DAYS: i64 = 366;
+/// `whats_new` looks this far back the first time.
+const FIRST_LOOK_SECS: i64 = 7 * 86_400;
+
+/// A list read at a Unix time.
+type Memo<T> = Mutex<Option<(i64, Vec<T>)>>;
+
+#[derive(Default)]
+struct Memos {
+    ans_assignments: Memo<wh_ans::Assignment>,
+    bs_assignments: Memo<wh_brightspace::Assignment>,
+}
+
+fn fresh<T: Clone>(memo: &Memo<T>, now: i64) -> Option<Vec<T>> {
+    let guard = memo.lock().ok()?;
+    guard
+        .as_ref()
+        .filter(|(at, _)| now - at < MEMO_SECS && now >= *at)
+        .map(|(_, v)| v.clone())
+}
+
+fn keep<T>(memo: &Memo<T>, now: i64, value: Vec<T>) {
+    if let Ok(mut guard) = memo.lock() {
+        *guard = Some((now, value));
+    }
+}
+
+/// The deadlines of a date range.
+#[derive(Debug)]
+pub struct Deadlines {
+    /// First and last day (local dates, inclusive).
+    pub from: String,
+    pub to: String,
+    pub gathered: Gathered,
+}
+
+/// What is new per source.
+#[derive(Debug)]
+pub struct WhatsNew {
+    /// Per source, since when (local time) it was looked at.
+    pub since: BTreeMap<Origin, String>,
+    /// The markers were moved to now (no `since` argument).
+    pub marked: bool,
+    pub gathered: Gathered,
+}
+
+pub struct Core<S: SecretStore + 'static> {
+    pub(crate) ans: AnsClient<S>,
+    pub(crate) bs: BsClient<S>,
+    pub(crate) mijn: MijnClient<S>,
+    pub(crate) state_dir: PathBuf,
+    pub(crate) now: fn() -> i64,
+    memos: Arc<Memos>,
+}
+
+impl<S: SecretStore + 'static> Clone for Core<S> {
+    fn clone(&self) -> Self {
+        Self {
+            ans: self.ans.clone(),
+            bs: self.bs.clone(),
+            mijn: self.mijn.clone(),
+            state_dir: self.state_dir.clone(),
+            now: self.now,
+            memos: self.memos.clone(),
+        }
+    }
+}
+
+/// A local date argument as a day number.
+pub(crate) fn day(s: Option<&str>, name: &str) -> Result<Option<i64>, String> {
+    match s.map(str::trim).filter(|s| !s.is_empty()) {
+        None => Ok(None),
+        Some(s) => clock::day_number(s)
+            .map(Some)
+            .ok_or_else(|| format!("`{name}` {s:?} is not a date like 2026-12-02")),
+    }
+}
+
+fn date(d: i64) -> String {
+    let (y, m, dd) = clock::civil(d);
+    format!("{y:04}-{m:02}-{dd:02}")
+}
+
+impl<S: SecretStore + 'static> Core<S> {
+    /// The cross-source reads on the source clients (which share one session manager), with the
+    /// `whats_new` markers in `state_dir`.
+    pub fn new(ans: AnsClient<S>, bs: BsClient<S>, mijn: MijnClient<S>, state_dir: &Path) -> Self {
+        Self {
+            ans,
+            bs,
+            mijn,
+            state_dir: state_dir.to_owned(),
+            now: clock::unix_now,
+            memos: Arc::default(),
+        }
+    }
+
+    /// The clock (Unix seconds); tests fix it. The source clients keep their own.
+    pub fn with_clock(mut self, now: fn() -> i64) -> Self {
+        self.now = now;
+        self
+    }
+
+    pub(crate) fn now(&self) -> i64 {
+        (self.now)()
+    }
+
+    /// Every Ans assignment of the current school year (kept for [`MEMO_SECS`]).
+    pub(crate) async fn ans_assignments(
+        &self,
+        runs: &mut Vec<SourceRun>,
+    ) -> Option<Vec<wh_ans::Assignment>> {
+        let now = self.now();
+        if let Some(list) = fresh(&self.memos.ans_assignments, now) {
+            return Some(list);
+        }
+        let list = record(
+            runs,
+            Origin::Ans,
+            "assignments",
+            self.ans.find_assignments(None).await,
+            Failure::Ans,
+        )?;
+        keep(&self.memos.ans_assignments, now, list.clone());
+        Some(list)
+    }
+
+    /// Every dropbox folder of the active Brightspace courses (kept for [`MEMO_SECS`]).
+    pub(crate) async fn bs_assignments(
+        &self,
+        runs: &mut Vec<SourceRun>,
+    ) -> Option<Vec<wh_brightspace::Assignment>> {
+        let now = self.now();
+        if let Some(list) = fresh(&self.memos.bs_assignments, now) {
+            return Some(list);
+        }
+        let list = record(
+            runs,
+            Origin::Brightspace,
+            "assignments",
+            self.bs.assignments(None).await,
+            Failure::Brightspace,
+        )?;
+        keep(&self.memos.bs_assignments, now, list.clone());
+        Some(list)
+    }
+
+    /// Ans assignments, Brightspace folders and Brightspace calendar events due between two
+    /// local dates (default: today and the next 13 days), merged and sorted; a calendar event of
+    /// a listed folder, or the same deadline in two sources, is one item.
+    pub async fn deadlines(
+        &self,
+        from: Option<&str>,
+        to: Option<&str>,
+    ) -> Result<Deadlines, String> {
+        let today = clock::amsterdam_local(self.now());
+        let first = day(from, "from")?
+            .unwrap_or_else(|| clock::day_number(&today[..10]).unwrap_or_default());
+        let last = day(to, "to")?.unwrap_or(first + DEADLINE_DAYS - 1);
+        if last < first {
+            return Err("`to` is before `from`".into());
+        }
+        if last - first + 1 > DEADLINE_MAX_DAYS {
+            return Err(format!("at most {DEADLINE_MAX_DAYS} days per call"));
+        }
+        let (Some(start), Some(end)) = (
+            clock::local_midnight(first),
+            clock::local_midnight(last + 1),
+        ) else {
+            return Err("the date range is out of range".into());
+        };
+        let within = |i: &Item| i.at_unix.is_some_and(|t| t >= start && t < end);
+        let (from_day, to_day) = (date(first), date(last));
+        let mut runs = Vec::new();
+        let mut items = Vec::new();
+        if let Some(list) = self.ans_assignments(&mut runs).await {
+            items.extend(list.iter().map(item::ans_assignment).filter(within));
+        }
+        let folders = self.bs_assignments(&mut runs).await;
+        if let Some(list) = &folders {
+            items.extend(list.iter().map(item::bs_folder).filter(within));
+        }
+        if let Some(events) = record(
+            &mut runs,
+            Origin::Brightspace,
+            "calendar",
+            self.bs.calendar(Some(&from_day), Some(&to_day)).await,
+            Failure::Brightspace,
+        ) {
+            let events =
+                merge::without_folder_events(events, folders.as_deref().unwrap_or_default());
+            items.extend(events.iter().map(item::bs_event).filter(within));
+        }
+        Ok(Deadlines {
+            from: from_day,
+            to: to_day,
+            gathered: Gathered {
+                items: merge::merged(items),
+                runs,
+            },
+        })
+    }
+
+    /// What is new since the last look per source (or since `since`, a local date or time, which
+    /// leaves the markers and the stored id lists alone): Ans results, new Ans assignments, Brightspace announcements and
+    /// new folders, official results, mijn news, announcements and messages. Newest first; new
+    /// assignments (no time of their own) last.
+    pub async fn whats_new(&self, since: Option<&str>) -> Result<WhatsNew, String> {
+        let now = self.now();
+        let given = match since.map(str::trim).filter(|s| !s.is_empty()) {
+            None => None,
+            Some(s) => Some(
+                clock::unix_from_local(s)
+                    .ok_or_else(|| format!("`since` {s:?} is not a date like 2026-11-01"))?,
+            ),
+        };
+        let mut seen = Seen::load(&self.state_dir);
+        let cutoff = |o: Origin| {
+            given
+                .or_else(|| seen.last(o))
+                .unwrap_or(now - FIRST_LOOK_SECS)
+        };
+        let cut: BTreeMap<Origin, i64> = [Origin::Ans, Origin::Brightspace, Origin::Mijn]
+            .into_iter()
+            .map(|o| (o, cutoff(o)))
+            .collect();
+        let local = |o: Origin| clock::amsterdam_local(cut[&o]);
+        let mut runs = Vec::new();
+        let mut items: Vec<Item> = Vec::new();
+        let mut fresh_list: Vec<Item> = Vec::new();
+
+        // Ans: the results feed (dates only) and new assignments
+        let ans_day = local(Origin::Ans)[..10].to_owned();
+        if let Some(feed) = record(
+            &mut runs,
+            Origin::Ans,
+            "results",
+            self.ans.results_feed(None).await,
+            Failure::Ans,
+        ) {
+            items.extend(
+                feed.entries
+                    .iter()
+                    .filter(|f| f.day.as_deref().is_some_and(|d| d >= ans_day.as_str()))
+                    .map(item::ans_feed),
+            );
+        }
+        if let Some(list) = self.ans_assignments(&mut runs).await {
+            let ids: BTreeSet<u64> = list.iter().map(|a| a.id).collect();
+            let new = Seen::new_ids(seen.ans_assignments.as_ref(), &ids);
+            fresh_list.extend(
+                list.iter()
+                    .filter(|a| new.contains(&a.id))
+                    .map(|a| item::as_new(item::ans_assignment(a))),
+            );
+            if given.is_none() {
+                seen.ans_assignments = Some(ids);
+            }
+        }
+
+        // Brightspace: announcements since, new folders
+        if let Some(list) = record(
+            &mut runs,
+            Origin::Brightspace,
+            "announcements",
+            self.bs
+                .announcements(None, Some(&local(Origin::Brightspace)))
+                .await,
+            Failure::Brightspace,
+        ) {
+            // Brightspace filters by `since` itself; an item it still sends is checked again
+            let bs_cut = cut[&Origin::Brightspace];
+            items.extend(
+                list.iter()
+                    .map(item::bs_announcement)
+                    .filter(|i| i.at_unix.is_some_and(|t| t >= bs_cut)),
+            );
+        }
+        if let Some(list) = self.bs_assignments(&mut runs).await {
+            let ids: BTreeSet<u64> = list.iter().map(|a| a.id).collect();
+            let new = Seen::new_ids(seen.bs_folders.as_ref(), &ids);
+            fresh_list.extend(
+                list.iter()
+                    .filter(|a| new.contains(&a.id))
+                    .map(|a| item::as_new(item::bs_folder(a))),
+            );
+            if given.is_none() {
+                seen.bs_folders = Some(ids);
+            }
+        }
+
+        // mijn: official results changed since, news, announcements and messages since
+        let mijn_cut = cut[&Origin::Mijn];
+        if let Some(results) = record(
+            &mut runs,
+            Origin::Mijn,
+            "official results",
+            self.mijn.official_results(None).await,
+            Failure::Mijn,
+        ) {
+            let mut ids = BTreeSet::new();
+            for t in results.tests.iter().chain(&results.latest) {
+                let it = item::mijn_test(t);
+                if it.at_unix.is_some_and(|at| at >= mijn_cut) && ids.insert(t.id.clone()) {
+                    items.push(it);
+                }
+            }
+        }
+        if let Some(list) = record(
+            &mut runs,
+            Origin::Mijn,
+            "news",
+            self.mijn.news(None, Some(&local(Origin::Mijn))).await,
+            Failure::Mijn,
+        ) {
+            items.extend(list.iter().map(item::mijn_news));
+        }
+
+        items.sort_by(|a, b| b.at_unix.cmp(&a.at_unix).then(a.source.cmp(&b.source)));
+        items.extend(fresh_list);
+        let marked = given.is_none();
+        if marked {
+            for o in [Origin::Ans, Origin::Brightspace, Origin::Mijn] {
+                if runs
+                    .iter()
+                    .filter(|r| r.source == o)
+                    .all(|r| r.failure.is_none())
+                {
+                    seen.mark(o, now);
+                }
+            }
+        }
+        // the markers are a convenience: a failed save only means the next look repeats items
+        if marked {
+            let _ = seen.save(&self.state_dir);
+        }
+        Ok(WhatsNew {
+            since: cut
+                .keys()
+                .map(|o| (*o, clock::amsterdam_local(cut[o])))
+                .collect(),
+            marked,
+            gathered: Gathered { items, runs },
+        })
+    }
+}
diff --git a/crates/wh-core/src/lib.rs b/crates/wh-core/src/lib.rs
index ed3a05f..b646519 100644
--- a/crates/wh-core/src/lib.rs
+++ b/crates/wh-core/src/lib.rs
@@ -3,11 +3,13 @@
 //! source fared in an aggregated call ([`run`]). An aggregated call never fails as a whole
 //! because one source failed: every source reports `ok`, `error` or `login_required` on its own.
 
+pub mod core;
 pub mod item;
 pub mod merge;
 pub mod run;
 pub mod seen;
 
+pub use crate::core::{Core, Deadlines, WhatsNew};
 pub use item::{Item, Kind, Origin};
 pub use run::{Failure, Gathered, SourceRun};
 pub use seen::Seen;
PATCH
```

- [ ] **Step 4: Run the tests**

Run: `cargo test -p wh-core`
Expected: unit 8, `core` 4 passed.

- [ ] **Step 5: Check the workspace**

Run: `cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`
Expected: no warnings; 468 tests pass.

- [ ] **Step 6: Commit**

```bash
git add crates/wh-core
git commit -m "feat(wh-core): deadlines and whats_new across Ans, Brightspace and mijn with per-source runs and kept lists

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```


### Task 7: Local search index

`Core::search(query, sources)`: every word of the query (folded: lower case, accents removed, split at non-alphanumerics) must occur in a doc's title, path or course; score 3 per word at a title word's start, 2 elsewhere in the title, 1 in path/course; best 25. Docs: Brightspace modules, topics (files with their `bs_download` reference), folders and their attachments, announcements and their attachments; Ans assignments; mijn news and announcements (not personal messages). The index is per source in `<state_dir>/search-index.json` (owner-only, written by rename, shared by processes), rebuilt when older than 30 minutes; a source that cannot be rebuilt keeps its old docs and is a failed run. No file is downloaded.

**Files:**
- Create: `crates/wh-core/src/search.rs`
- Modify: `crates/wh-core/src/lib.rs`
- Test: `crates/wh-core/tests/search.rs`, `crates/wh-core/tests/common/mod.rs` (`core_at`, `requests`, the `content/toc` mock); unit tests in `search.rs`

**Interfaces:**
- Consumes: Task 6; `BsClient::{courses, content, announcements}`, `MijnClient::news`, `wh_brightspace::{ContentModule, FileRef}`, `unicode_normalization`.
- Produces: `wh_core::search::{INDEX_SECS = 1800, FILE = "search-index.json", MAX_HITS = 25, DocKind { Module, File, Topic, Assignment, Dropbox, Announcement, News }, Doc { source, kind, course, title, path, reference, url }, Hit { #[flatten] doc, score }, Search { hits, total, built: BTreeMap<Origin, String>, runs }, fold(&str) -> String, query_words(&str) -> Vec<String>, score(&Doc, &[String]) -> Option<u32>, content_docs(u64, &str, &[ContentModule], &[String], &mut Vec<Doc>)}`; `Core::search(&self, query: &str, sources: Option<&[Origin]>) -> Result<Search, String>`

- [ ] **Step 1: Write the failing tests**

```bash
git apply --ignore-whitespace <<'PATCH'
diff --git a/crates/wh-core/tests/common/mod.rs b/crates/wh-core/tests/common/mod.rs
index a1b3095..ea2d41b 100644
--- a/crates/wh-core/tests/common/mod.rs
+++ b/crates/wh-core/tests/common/mod.rs
@@ -73,6 +73,11 @@ pub fn manager(server: &MockServer, dir: &Path) -> Arc<SessionManager<MemoryStor
 }
 
 pub fn core(server: &MockServer, dir: &Path) -> Core<MemoryStore> {
+    core_at(server, dir, fixed_now)
+}
+
+/// [`core`] with its own clock (the session file is written again).
+pub fn core_at(server: &MockServer, dir: &Path, now: fn() -> i64) -> Core<MemoryStore> {
     let m = manager(server, dir);
     Core::new(
         AnsClient::new(m.clone()),
@@ -80,7 +85,7 @@ pub fn core(server: &MockServer, dir: &Path) -> Core<MemoryStore> {
         MijnClient::new(m).with_clock(fixed_now),
         dir,
     )
-    .with_clock(fixed_now)
+    .with_clock(now)
 }
 
 pub async fn ans(server: &MockServer) {
@@ -115,6 +120,7 @@ pub async fn brightspace(server: &MockServer) {
         ),
         (format!("{LE}/calendar/events/myEvents/"), "calendar.json"),
         (format!("{LE}/202642/news/"), "news.json"),
+        (format!("{LE}/202642/content/toc"), "toc.json"),
     ] {
         Mock::given(method("GET"))
             .and(path(at))
@@ -164,3 +170,8 @@ pub async fn hits(server: &MockServer, at: &str) -> usize {
         .filter(|r| r.url.path() == at)
         .count()
 }
+
+/// Every request the server received.
+pub async fn requests(server: &MockServer) -> usize {
+    server.received_requests().await.unwrap_or_default().len()
+}
diff --git a/crates/wh-core/tests/search.rs b/crates/wh-core/tests/search.rs
new file mode 100644
index 0000000..3376161
--- /dev/null
+++ b/crates/wh-core/tests/search.rs
@@ -0,0 +1,107 @@
+//! The local search index: built lazily per source, kept for 30 minutes, file names and titles
+//! only.
+
+mod common;
+
+use common::{ans, brightspace, core, core_at, fixed_now, mijn, requests};
+use wh_core::search::{FILE, INDEX_SECS};
+use wh_core::{DocKind, Origin};
+use wiremock::MockServer;
+
+fn later() -> i64 {
+    fixed_now() + INDEX_SECS
+}
+
+#[tokio::test]
+async fn the_index_is_built_once_and_finds_files_folders_and_assignments() {
+    let server = MockServer::start().await;
+    ans(&server).await;
+    brightspace(&server).await;
+    mijn(&server).await;
+    let dir = tempfile::tempdir().unwrap();
+    let c = core(&server, dir.path());
+
+    let s = c.search("ip-plan", None).await.unwrap();
+    assert!(s.runs.iter().all(|r| r.failure.is_none()), "{:?}", s.runs);
+    assert_eq!(s.built.len(), 3);
+    let file = s
+        .hits
+        .iter()
+        .find(|h| h.doc.kind == DocKind::File)
+        .expect("the IP-plan file");
+    assert_eq!(file.doc.title, "Datapunt 18 IP-plan - Opdracht");
+    assert!(
+        file.doc.reference.starts_with("topic/202642/"),
+        "{:?}",
+        file.doc
+    );
+    assert_eq!(
+        file.doc.path,
+        vec![
+            "September 26/27",
+            "📩 Infrastructuur (IN)",
+            "Week 2",
+            "Datapunten"
+        ]
+    );
+    assert!(s.hits.iter().any(|h| h.doc.source == Origin::Ans));
+
+    // fresh: answered from the index file without a request
+    let before = requests(&server).await;
+    let s = c.search("Autobiografie", None).await.unwrap();
+    assert_eq!(requests(&server).await, before);
+    assert!(s.runs.is_empty());
+    assert_eq!(s.hits[0].doc.kind, DocKind::Dropbox);
+    assert_eq!(s.hits[0].doc.reference, "brightspace:folder/202642/179670");
+    #[cfg(unix)]
+    {
+        use std::os::unix::fs::PermissionsExt;
+        let mode = std::fs::metadata(dir.path().join(FILE))
+            .unwrap()
+            .permissions()
+            .mode();
+        assert_eq!(mode & 0o777, 0o600);
+    }
+
+    // another process (same state dir) uses the same index
+    let other = core(&server, dir.path());
+    let s = other
+        .search("casusbeschrijving", Some(&[Origin::Brightspace]))
+        .await
+        .unwrap();
+    assert_eq!(requests(&server).await, before);
+    assert_eq!(s.total, 1);
+
+    // stale after 30 minutes: only the searched source is read again
+    let s = core_at(&server, dir.path(), later)
+        .search("voorbeeldnieuws", Some(&[Origin::Mijn]))
+        .await
+        .unwrap();
+    assert!(s.runs.iter().all(|r| r.source == Origin::Mijn));
+    assert_eq!(s.runs.len(), 1);
+    assert_eq!(s.total, 2);
+}
+
+#[tokio::test]
+async fn a_source_that_fails_is_reported_and_others_are_searched() {
+    let server = MockServer::start().await;
+    // Ans answers 404 everywhere
+    brightspace(&server).await;
+    mijn(&server).await;
+    let dir = tempfile::tempdir().unwrap();
+    let s = core(&server, dir.path())
+        .search("layer3", None)
+        .await
+        .unwrap();
+    let failed: Vec<Origin> = s
+        .runs
+        .iter()
+        .filter(|r| r.failure.is_some())
+        .map(|r| r.source)
+        .collect();
+    assert_eq!(failed, vec![Origin::Ans]);
+    assert!(!s.built.contains_key(&Origin::Ans));
+    assert!(s.hits.iter().all(|h| h.doc.source == Origin::Brightspace));
+    assert!(s.total >= 2, "{:#?}", s.hits);
+    assert!(core(&server, dir.path()).search("  ", None).await.is_err());
+}
PATCH
```

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p wh-core --test search`
Expected: compile errors, first: unresolved import `wh_core::search`; also `wh_core::DocKind`, no method `search` on `Core<S>`.

- [ ] **Step 3: Implement**

```bash
git apply --ignore-whitespace <<'PATCH'
diff --git a/crates/wh-core/src/lib.rs b/crates/wh-core/src/lib.rs
index b646519..f4ffac9 100644
--- a/crates/wh-core/src/lib.rs
+++ b/crates/wh-core/src/lib.rs
@@ -1,5 +1,6 @@
 //! Cross-source logic (spec §4, §5): one item shape for every source ([`item`]), merging and
-//! de-duplication ([`merge`]), the "last seen" markers of `whats_new` ([`seen`]) and how each
+//! de-duplication ([`merge`]), the "last seen" markers of `whats_new` ([`seen`]), the local
+//! search index ([`search`]) and how each
 //! source fared in an aggregated call ([`run`]). An aggregated call never fails as a whole
 //! because one source failed: every source reports `ok`, `error` or `login_required` on its own.
 
@@ -7,9 +8,11 @@ pub mod core;
 pub mod item;
 pub mod merge;
 pub mod run;
+pub mod search;
 pub mod seen;
 
 pub use crate::core::{Core, Deadlines, WhatsNew};
 pub use item::{Item, Kind, Origin};
 pub use run::{Failure, Gathered, SourceRun};
+pub use search::{Doc, DocKind, Hit, Search};
 pub use seen::Seen;
diff --git a/crates/wh-core/src/search.rs b/crates/wh-core/src/search.rs
new file mode 100644
index 0000000..c61e3c6
--- /dev/null
+++ b/crates/wh-core/src/search.rs
@@ -0,0 +1,428 @@
+//! `search`: a local index over titles the student can see (Brightspace modules, topics and
+//! files, dropbox folders and their attachments, announcements and their attachments; Ans
+//! assignments; mijn news and announcements). No file is downloaded: file names and titles only.
+//!
+//! The index is built per source on the first search that needs it and kept in
+//! `<state_dir>/search-index.json` (owner-only; shared by every process) for [`INDEX_SECS`]; a
+//! stale source is rebuilt on the next search. A source that cannot be read keeps its old
+//! entries (if any) and is reported as a failed run.
+
+use std::collections::BTreeMap;
+use std::io::Write;
+use std::path::Path;
+
+use schemars::JsonSchema;
+use serde::{Deserialize, Serialize};
+use unicode_normalization::UnicodeNormalization;
+use unicode_normalization::char::is_combining_mark;
+use wh_brightspace::{ContentModule, FileRef};
+use wh_http::clock;
+use wh_session::SecretStore;
+
+use crate::core::Core;
+use crate::item::Origin;
+use crate::run::{Failure, SourceRun, record};
+
+/// How long a source's part of the index is used before it is rebuilt.
+pub const INDEX_SECS: i64 = 30 * 60;
+pub const FILE: &str = "search-index.json";
+/// At most this many hits are returned.
+pub const MAX_HITS: usize = 25;
+
+#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
+#[serde(rename_all = "snake_case")]
+pub enum DocKind {
+    /// A content module (Brightspace).
+    Module,
+    /// A file (a content topic, folder or announcement attachment): `reference` is its
+    /// `bs_download` reference.
+    File,
+    /// A link or other content topic.
+    Topic,
+    /// An Ans assignment.
+    Assignment,
+    /// A Brightspace dropbox folder.
+    Dropbox,
+    /// An announcement (Brightspace or mijn).
+    Announcement,
+    /// Windesheim news (mijn).
+    News,
+}
+
+/// One searchable entry.
+#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
+pub struct Doc {
+    pub source: Origin,
+    pub kind: DocKind,
+    pub course: Option<String>,
+    pub title: String,
+    /// Where it sits (module titles from the top, or the folder or announcement of an
+    /// attachment).
+    pub path: Vec<String>,
+    /// For a file: the `bs_download` reference; else the item reference (`ans:assignment/<id>`,
+    /// `brightspace:folder/<course>/<id>`, `brightspace:topic/<course>/<id>`,
+    /// `brightspace:module/<course>/<id>`, `brightspace:news/<course>/<id>`, `mijn:news/<id>`).
+    pub reference: String,
+    pub url: Option<String>,
+}
+
+/// A doc that matched, best first.
+#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
+pub struct Hit {
+    #[serde(flatten)]
+    pub doc: Doc,
+    pub score: u32,
+}
+
+#[derive(Debug, Default, Serialize, Deserialize)]
+struct Index {
+    /// Unix seconds when each source's part was built.
+    #[serde(default)]
+    built: BTreeMap<String, i64>,
+    #[serde(default)]
+    docs: Vec<Doc>,
+}
+
+/// The answer of a search.
+#[derive(Debug)]
+pub struct Search {
+    pub hits: Vec<Hit>,
+    /// How many docs matched (more than `hits` when cut at [`MAX_HITS`]).
+    pub total: usize,
+    /// Per searched source, when its part of the index was built (local time).
+    pub built: BTreeMap<Origin, String>,
+    /// The reads made to rebuild stale parts (empty when the index was fresh).
+    pub runs: Vec<SourceRun>,
+}
+
+/// Lower case without accents (`Café` → `cafe`).
+pub fn fold(s: &str) -> String {
+    s.nfkd()
+        .filter(|c| !is_combining_mark(*c))
+        .flat_map(char::to_lowercase)
+        .collect()
+}
+
+/// The folded words of a query (`IP-plan` → `ip`, `plan`).
+pub fn query_words(query: &str) -> Vec<String> {
+    fold(query)
+        .split(|c: char| !c.is_alphanumeric())
+        .filter(|w| !w.is_empty())
+        .map(str::to_owned)
+        .collect()
+}
+
+/// The score of `doc` for the folded query words, or `None` when a word is missing: 3 per word
+/// at the start of a title word, 2 elsewhere in the title, 1 in the path or course.
+pub fn score(doc: &Doc, words: &[String]) -> Option<u32> {
+    let title = fold(&doc.title);
+    let rest = fold(&format!(
+        "{} {}",
+        doc.path.join(" "),
+        doc.course.as_deref().unwrap_or_default()
+    ));
+    let mut total = 0;
+    for w in words {
+        let starts = title
+            .split(|c: char| !c.is_alphanumeric())
+            .any(|t| t.starts_with(w.as_str()));
+        total += if starts {
+            3
+        } else if title.contains(w.as_str()) {
+            2
+        } else if rest.contains(w.as_str()) {
+            1
+        } else {
+            return None;
+        };
+    }
+    Some(total)
+}
+
+fn load(dir: &Path) -> Index {
+    std::fs::read_to_string(dir.join(FILE))
+        .ok()
+        .and_then(|s| serde_json::from_str(&s).ok())
+        .unwrap_or_default()
+}
+
+fn save(dir: &Path, index: &Index) -> std::io::Result<()> {
+    std::fs::create_dir_all(dir)?;
+    let tmp = dir.join(format!("{FILE}.{}.tmp", std::process::id()));
+    let mut options = std::fs::OpenOptions::new();
+    options.write(true).create(true).truncate(true);
+    #[cfg(unix)]
+    {
+        use std::os::unix::fs::OpenOptionsExt;
+        options.mode(0o600);
+    }
+    let mut file = options.open(&tmp)?;
+    file.write_all(&serde_json::to_vec(index).map_err(std::io::Error::other)?)?;
+    file.sync_all()?;
+    std::fs::rename(&tmp, dir.join(FILE))
+}
+
+fn file_doc(f: &FileRef, course: &str, path: Vec<String>) -> Doc {
+    Doc {
+        source: Origin::Brightspace,
+        kind: DocKind::File,
+        course: Some(course.to_owned()),
+        title: f.name.clone(),
+        path,
+        reference: f.download.clone(),
+        url: None,
+    }
+}
+
+/// Docs of a course's content tree (modules, topics, files).
+pub fn content_docs(
+    course_id: u64,
+    course: &str,
+    modules: &[ContentModule],
+    path: &[String],
+    out: &mut Vec<Doc>,
+) {
+    for m in modules.iter().filter(|m| !m.hidden) {
+        out.push(Doc {
+            source: Origin::Brightspace,
+            kind: DocKind::Module,
+            course: Some(course.to_owned()),
+            title: m.title.clone(),
+            path: path.to_vec(),
+            reference: format!("brightspace:module/{course_id}/{}", m.id),
+            url: None,
+        });
+        let mut inner = path.to_vec();
+        inner.push(m.title.clone());
+        for t in m.topics.iter().filter(|t| !t.hidden) {
+            out.push(Doc {
+                source: Origin::Brightspace,
+                kind: if t.download.is_some() {
+                    DocKind::File
+                } else {
+                    DocKind::Topic
+                },
+                course: Some(course.to_owned()),
+                title: t.title.clone(),
+                path: inner.clone(),
+                reference: t
+                    .download
+                    .clone()
+                    .unwrap_or_else(|| format!("brightspace:topic/{course_id}/{}", t.id)),
+                url: t.url.clone(),
+            });
+        }
+        content_docs(course_id, course, &m.modules, &inner, out);
+    }
+}
+
+impl<S: SecretStore + 'static> Core<S> {
+    async fn ans_docs(&self, runs: &mut Vec<SourceRun>) -> Option<Vec<Doc>> {
+        let list = self.ans_assignments(runs).await?;
+        Some(
+            list.iter()
+                .map(|a| Doc {
+                    source: Origin::Ans,
+                    kind: DocKind::Assignment,
+                    course: Some(a.course.clone()),
+                    title: a.title.clone(),
+                    path: Vec::new(),
+                    reference: format!("ans:assignment/{}", a.id),
+                    url: None,
+                })
+                .collect(),
+        )
+    }
+
+    async fn bs_docs(&self, runs: &mut Vec<SourceRun>) -> Option<Vec<Doc>> {
+        let courses = record(
+            runs,
+            Origin::Brightspace,
+            "courses",
+            self.bs.courses(false).await,
+            Failure::Brightspace,
+        )?;
+        let mut docs = Vec::new();
+        for c in &courses {
+            let content = record(
+                runs,
+                Origin::Brightspace,
+                "content",
+                self.bs.content(&c.id.to_string(), None).await,
+                Failure::Brightspace,
+            )?;
+            content_docs(c.id, &c.name, &content.modules, &[], &mut docs);
+        }
+        for a in self.bs_assignments(runs).await? {
+            for f in &a.attachments {
+                docs.push(file_doc(f, &a.course, vec![a.name.clone()]));
+            }
+            docs.push(Doc {
+                source: Origin::Brightspace,
+                kind: DocKind::Dropbox,
+                course: Some(a.course.clone()),
+                title: a.name.clone(),
+                path: Vec::new(),
+                reference: format!("brightspace:folder/{}/{}", a.course_id, a.id),
+                url: None,
+            });
+        }
+        let news = record(
+            runs,
+            Origin::Brightspace,
+            "announcements",
+            self.bs.announcements(None, None).await,
+            Failure::Brightspace,
+        )?;
+        for n in &news {
+            for f in &n.attachments {
+                docs.push(file_doc(f, &n.course, vec![n.title.clone()]));
+            }
+            docs.push(Doc {
+                source: Origin::Brightspace,
+                kind: DocKind::Announcement,
+                course: Some(n.course.clone()),
+                title: n.title.clone(),
+                path: Vec::new(),
+                reference: format!("brightspace:news/{}/{}", n.course_id, n.id),
+                url: None,
+            });
+        }
+        Some(docs)
+    }
+
+    async fn mijn_docs(&self, runs: &mut Vec<SourceRun>) -> Option<Vec<Doc>> {
+        let items = record(
+            runs,
+            Origin::Mijn,
+            "news",
+            self.mijn.news(None, None).await,
+            Failure::Mijn,
+        )?;
+        Some(
+            items
+                .iter()
+                .filter_map(|n| {
+                    let (kind, prefix) = match n.kind {
+                        wh_mijn::NewsKind::News => (DocKind::News, "news"),
+                        wh_mijn::NewsKind::Announcement => (DocKind::Announcement, "announcement"),
+                        // personal messages are short-lived: `mijn_news` lists them
+                        wh_mijn::NewsKind::Message => return None,
+                    };
+                    Some(Doc {
+                        source: Origin::Mijn,
+                        kind,
+                        course: None,
+                        title: n.title.clone(),
+                        path: Vec::new(),
+                        reference: format!("mijn:{prefix}/{}", n.id),
+                        url: n.url.clone(),
+                    })
+                })
+                .collect(),
+        )
+    }
+
+    /// Search titles and file names of `sources` (default: all three) for every word of
+    /// `query` (case and accents ignored), best first, at most [`MAX_HITS`]. Stale parts of the
+    /// index are rebuilt first.
+    pub async fn search(&self, query: &str, sources: Option<&[Origin]>) -> Result<Search, String> {
+        let words = query_words(query);
+        if words.is_empty() {
+            return Err("`query` is empty".into());
+        }
+        let sources: Vec<Origin> = match sources {
+            Some(s) if !s.is_empty() => s.to_vec(),
+            _ => vec![Origin::Ans, Origin::Brightspace, Origin::Mijn],
+        };
+        let now = self.now();
+        let mut index = load(&self.state_dir);
+        let mut runs = Vec::new();
+        let mut changed = false;
+        for &source in &sources {
+            let built = index.built.get(source.as_str()).copied();
+            if built.is_some_and(|b| now >= b && now - b < INDEX_SECS) {
+                continue;
+            }
+            let docs = match source {
+                Origin::Ans => self.ans_docs(&mut runs).await,
+                Origin::Brightspace => self.bs_docs(&mut runs).await,
+                Origin::Mijn => self.mijn_docs(&mut runs).await,
+            };
+            if let Some(docs) = docs {
+                index.docs.retain(|d| d.source != source);
+                index.docs.extend(docs);
+                index.built.insert(source.as_str().to_owned(), now);
+                changed = true;
+            }
+        }
+        if changed {
+            // a failed save only means the next search rebuilds
+            let _ = save(&self.state_dir, &index);
+        }
+        let mut hits: Vec<Hit> = index
+            .docs
+            .iter()
+            .filter(|d| sources.contains(&d.source))
+            .filter_map(|d| {
+                score(d, &words).map(|score| Hit {
+                    doc: d.clone(),
+                    score,
+                })
+            })
+            .collect();
+        hits.sort_by(|a, b| b.score.cmp(&a.score).then(a.doc.title.cmp(&b.doc.title)));
+        let total = hits.len();
+        hits.truncate(MAX_HITS);
+        let built = sources
+            .iter()
+            .filter_map(|o| {
+                index
+                    .built
+                    .get(o.as_str())
+                    .map(|b| (*o, clock::amsterdam_local(*b)))
+            })
+            .collect();
+        Ok(Search {
+            hits,
+            total,
+            built,
+            runs,
+        })
+    }
+}
+
+#[cfg(test)]
+mod tests {
+    use super::*;
+
+    fn doc(title: &str, path: &[&str]) -> Doc {
+        Doc {
+            source: Origin::Brightspace,
+            kind: DocKind::File,
+            course: Some("Basisconcepten ICT 1".into()),
+            title: title.into(),
+            path: path.iter().map(|s| s.to_string()).collect(),
+            reference: "topic/1/2".into(),
+            url: None,
+        }
+    }
+
+    #[test]
+    fn folding_ignores_case_and_accents() {
+        assert_eq!(fold("Café Ü"), "cafe u");
+    }
+
+    #[test]
+    fn every_word_must_match_and_titles_count_most() {
+        let words = query_words;
+        let d = doc("IP-plan template.docx", &["Infrastructuur", "Week 3"]);
+        assert_eq!(score(&d, &words("ip")), Some(3));
+        assert_eq!(score(&d, &words("plan")), Some(3));
+        assert_eq!(score(&d, &words("lan")), Some(2));
+        assert_eq!(score(&d, &words("infra ip")), Some(4));
+        assert_eq!(score(&d, &words("basisconcepten")), Some(1));
+        assert_eq!(score(&d, &words("ip excel")), None);
+        assert_eq!(score(&d, &words("IP-Plan")), Some(6));
+    }
+}
PATCH
```

- [ ] **Step 4: Run the tests**

Run: `cargo test -p wh-core`
Expected: unit 10, `core` 4, `search` 2 passed.

- [ ] **Step 5: Check the workspace**

Run: `cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`
Expected: no warnings; 472 tests pass.

- [ ] **Step 6: Commit**

```bash
git add crates/wh-core
git commit -m "feat(wh-core): local search index over titles and file names, built per source, kept 30 minutes

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```


### Task 8: MCP tools `deadlines`, `whats_new`, `search` and the prompts

The cross-source tools on `core_router` and the prompts on a `PromptRouter`. Outputs carry the merged items and `sources` (one report per read: `ok`, `error` with the source tool's own text, `login_required`); the `message` names failed reads ("Not complete, these reads failed: …"); `notice` reports a silent Ans re-login. `whats_new` is annotated `read_only_hint = false` (it moves a local marker; nothing changes on any site), `idempotent_hint = false`. `search.sources` is an enum array (`ans`, `brightspace`, `mijn`). `weekplanning(week?)` computes Monday–Sunday of `this`/`next`/a date and names `schedule`, `deadlines`, `whats_new`; `feedback_samenvatting(course?, assignment?)` names `ans_assignments`, `ans_result`, `bs_assignments`, `official_results`. The server's `Core` is built from its own three clients.

**Files:**
- Create: `crates/wh-mcp/src/core_output.rs`, `crates/wh-mcp/src/core_tools.rs`, `crates/wh-mcp/src/prompts.rs`
- Modify: `crates/wh-mcp/{Cargo.toml,src/lib.rs,src/server.rs}`
- Test: `crates/wh-mcp/tests/core.rs`, `crates/wh-mcp/tests/server.rs` (tool table, prompt list); unit test in `prompts.rs`

**Interfaces:**
- Consumes: Tasks 6–7; `errors::{ANS_RELOGIN_NOTICE, session_error_text, ans_error_text, bs_error_text, mijn_error_text}`; rmcp `prompt_router`, `prompt`, `prompt_handler`, `PromptRouter`, `PromptMessage`, `Role`, `ErrorData::invalid_params`.
- Produces:
  - `wh_mcp::core_output::{ReadState { Ok, Error, LoginRequired }, SourceReport { source: Origin, part: String, state, message: Option<String> }, reports(&[SourceRun], own_login_running: bool) -> (Vec<SourceReport>, Option<String>), DeadlinesOutput { from, to, items, sources, notice, message } (new(Deadlines, bool)), WhatsNewOutput { since: BTreeMap<String, String>, marked, items, sources, notice, message } (new(WhatsNew, bool)), SearchOutput { query, hits, total, built: BTreeMap<String, String>, sources, notice, message } (new(&str, Search, bool))}`
  - `wh_mcp::core_tools::{DeadlinesArgs { from, to }, WhatsNewArgs { since }, SearchArgs { query: String, sources: Option<Vec<Origin>> }}`; tools `deadlines` (read-only, idempotent), `whats_new` (not read-only, not destructive, not idempotent), `search` (read-only, idempotent), all `open_world_hint = true`
  - `wh_mcp::prompts::{WeekArgs { week }, FeedbackArgs { course, assignment }, week_range(Option<&str>, i64) -> Result<(String, String), String>}`; prompts `weekplanning`, `feedback_samenvatting`
  - `Inner::core: Result<Core<DynStore>, String>`, `WhServer::core(&self)`, field `WhServer::prompt_router`; `get_info` enables prompts

- [ ] **Step 1: Write the failing tests**

```bash
git apply --ignore-whitespace <<'PATCH'
diff --git a/crates/wh-mcp/tests/core.rs b/crates/wh-mcp/tests/core.rs
new file mode 100644
index 0000000..462740c
--- /dev/null
+++ b/crates/wh-mcp/tests/core.rs
@@ -0,0 +1,336 @@
+//! The cross-source tools and the prompts end to end: Ans, Brightspace and mijn.windesheim on
+//! one mock server with the anonymised fixtures of the source crates.
+
+use std::sync::Arc;
+use std::time::Duration;
+
+use rmcp::ServiceExt;
+use rmcp::model::{CallToolRequestParams, CallToolResult, GetPromptRequestParams};
+use rmcp::service::{RoleClient, RunningService};
+use serde_json::{Value, json};
+use wh_auth::Endpoints;
+use wh_mcp::{DynStore, Manager, ServerOptions, WhServer};
+use wh_session::{MemoryStore, SecretStore, SessionManager, password_key};
+use wiremock::matchers::{body_string_contains, method, path, path_regex};
+use wiremock::{Mock, MockServer, ResponseTemplate};
+
+const ACCOUNT: &str = "s1234567@student.windesheim.nl";
+const KEY: [u8; 32] = [9; 32];
+const LE: &str = "/d2l/api/le/1.98";
+const LP: &str = "/d2l/api/lp/1.57";
+
+fn fixture(krate: &str, name: &str, base: &str) -> String {
+    let p = format!(
+        "{}/../{krate}/tests/fixtures/{name}",
+        env!("CARGO_MANIFEST_DIR")
+    );
+    std::fs::read_to_string(&p)
+        .unwrap_or_else(|e| panic!("{p}: {e}"))
+        .replace("https://ans.app", base)
+        .replace("https://leren.windesheim.nl", base)
+}
+
+fn body(content_type: &str, text: String) -> ResponseTemplate {
+    ResponseTemplate::new(200).set_body_raw(text.into_bytes(), content_type)
+}
+
+async fn ans(server: &MockServer) {
+    let base = server.uri();
+    for (at, name) in [
+        ("/universities/178/courses", "courses.html"),
+        (
+            "/universities/178/courses/716245/assignments",
+            "assignments.html",
+        ),
+        ("/my/results", "my_results.turbo_stream.html"),
+    ] {
+        Mock::given(method("GET"))
+            .and(path(at))
+            .respond_with(body(
+                "text/html; charset=utf-8",
+                fixture("wh-ans", name, &base),
+            ))
+            .mount(server)
+            .await;
+    }
+}
+
+async fn brightspace(server: &MockServer) {
+    let base = server.uri();
+    for (at, name) in [
+        (
+            format!("{LP}/enrollments/myenrollments/"),
+            "myenrollments.json",
+        ),
+        (format!("{LP}/users/whoami"), "whoami.json"),
+        (
+            format!("{LE}/202642/dropbox/folders/"),
+            "dropbox_folders.json",
+        ),
+        (format!("{LE}/calendar/events/myEvents/"), "calendar.json"),
+        (format!("{LE}/202642/news/"), "news.json"),
+        (format!("{LE}/202642/content/toc"), "toc.json"),
+    ] {
+        Mock::given(method("GET"))
+            .and(path(at))
+            .respond_with(body(
+                "application/json",
+                fixture("wh-brightspace", name, &base),
+            ))
+            .mount(server)
+            .await;
+    }
+    Mock::given(method("GET"))
+        .and(path_regex(r"/mysubmissions/$"))
+        .respond_with(body(
+            "application/json",
+            fixture("wh-brightspace", "mysubmissions_empty.json", &base),
+        ))
+        .mount(server)
+        .await;
+}
+
+async fn mijn(server: &MockServer) {
+    for (needle, name) in [
+        ("query Me {", "me.json"),
+        ("query Progress", "study_progress.json"),
+        ("query Courses", "course_results.json"),
+        ("query Tests", "test_results.json"),
+        ("query Latest", "latest_test_results.json"),
+        ("query News", "news.json"),
+        ("query Announcements", "announcements_page2.json"),
+        ("query Messages", "user_messages.json"),
+    ] {
+        Mock::given(method("POST"))
+            .and(path("/api/graphql"))
+            .and(body_string_contains(needle))
+            .respond_with(body("application/json", fixture("wh-mijn", name, "")))
+            .mount(server)
+            .await;
+    }
+}
+
+/// A session that works for all three sources (`mijn`: a valid token, or none at all).
+fn manager(
+    server: &MockServer,
+    dir: &std::path::Path,
+    mijn_token: bool,
+) -> Result<Manager, String> {
+    let ep = Endpoints::for_base(&server.uri().parse().unwrap());
+    let jar = wh_http::jar_from_json("").unwrap();
+    {
+        let mut jar = jar.lock().unwrap();
+        jar.parse("__Host-ans_session=old; Path=/", &ep.ans)
+            .unwrap();
+        jar.parse("d2lSessionVal=old; Path=/", &ep.brightspace)
+            .unwrap();
+    }
+    let data = wh_session::SessionData {
+        cookies: wh_http::jar_to_json(&jar).unwrap(),
+        mijn_token: mijn_token.then(|| wh_auth::TokenSet {
+            access_token: "AT".into(),
+            refresh_token: None,
+            expires_at: wh_auth::entra::now() + 3600,
+            scope: "s".into(),
+        }),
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
+async fn connect(manager: Result<Manager, String>) -> RunningService<RoleClient, ()> {
+    let (server_io, client_io) = tokio::io::duplex(1024 * 1024);
+    let opts = ServerOptions {
+        notify: false,
+        step_wait: Duration::from_secs(5),
+        wait: Duration::from_secs(5),
+        now: fixed_unix,
+        ..ServerOptions::default()
+    };
+    let server = WhServer::new(manager, opts);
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
+fn structured(result: &CallToolResult) -> Value {
+    assert_ne!(result.is_error, Some(true), "{result:?}");
+    result
+        .structured_content
+        .clone()
+        .expect("structured content")
+}
+
+#[tokio::test]
+async fn deadlines_whats_new_and_search_answer_from_every_source() {
+    let server = MockServer::start().await;
+    ans(&server).await;
+    brightspace(&server).await;
+    mijn(&server).await;
+    let dir = tempfile::tempdir().unwrap();
+    let client = connect(manager(&server, dir.path(), true)).await;
+
+    let out = structured(
+        &call(
+            &client,
+            "deadlines",
+            json!({ "from": "2026-12-01", "to": "2026-12-31" }),
+        )
+        .await,
+    );
+    assert_eq!(
+        (out["from"].as_str(), out["to"].as_str()),
+        (Some("2026-12-01"), Some("2026-12-31"))
+    );
+    let first = &out["items"][0];
+    assert_eq!(first["source"], "ans");
+    assert_eq!(first["kind"], "assignment");
+    assert_eq!(first["at"], "2026-12-03T17:00");
+    assert!(first["at_unix"].is_i64());
+    assert!(
+        first["reference"]
+            .as_str()
+            .unwrap()
+            .starts_with("ans:assignment/")
+    );
+    let states: Vec<&str> = out["sources"]
+        .as_array()
+        .unwrap()
+        .iter()
+        .map(|s| s["state"].as_str().unwrap())
+        .collect();
+    assert_eq!(states, vec!["ok", "ok", "ok"]);
+    assert!(
+        out["message"]
+            .as_str()
+            .unwrap()
+            .starts_with("7 deadline(s)"),
+        "{out}"
+    );
+
+    let out = structured(&call(&client, "whats_new", json!({})).await);
+    assert_eq!(out["marked"], true);
+    assert_eq!(out["since"]["mijn"], "2026-11-25T09:30");
+    assert!(!out["items"].as_array().unwrap().is_empty());
+
+    let out = structured(&call(&client, "search", json!({ "query": "IP-plan" })).await);
+    assert!(out["total"].as_u64().unwrap() >= 2, "{out}");
+    let file = out["hits"]
+        .as_array()
+        .unwrap()
+        .iter()
+        .find(|h| h["kind"] == "file")
+        .unwrap();
+    assert!(
+        file["reference"]
+            .as_str()
+            .unwrap()
+            .starts_with("topic/202642/")
+    );
+    let bad = call(
+        &client,
+        "search",
+        json!({ "query": "x", "sources": ["outlook"] }),
+    )
+    .await;
+    assert_eq!(bad.is_error, Some(true), "{bad:?}");
+    client.cancel().await.unwrap();
+}
+
+#[tokio::test]
+async fn a_source_without_a_session_is_reported_not_fatal() {
+    let server = MockServer::start().await;
+    ans(&server).await;
+    brightspace(&server).await;
+    // no mijn token and no way to renew it without 2FA (Entra answers 400)
+    Mock::given(method("GET"))
+        .and(path_regex(r"/oauth2/v2.0/authorize$"))
+        .respond_with(ResponseTemplate::new(400))
+        .mount(&server)
+        .await;
+    let dir = tempfile::tempdir().unwrap();
+    let client = connect(manager(&server, dir.path(), false)).await;
+    let out = structured(&call(&client, "whats_new", json!({ "since": "2026-11-01" })).await);
+    assert_eq!(out["marked"], false);
+    let mijn: Vec<&Value> = out["sources"]
+        .as_array()
+        .unwrap()
+        .iter()
+        .filter(|s| s["source"] == "mijn")
+        .collect();
+    assert_eq!(mijn.len(), 2);
+    assert!(mijn.iter().all(|s| s["state"] != "ok"), "{mijn:?}");
+    assert!(
+        out["sources"]
+            .as_array()
+            .unwrap()
+            .iter()
+            .filter(|s| s["source"] != "mijn")
+            .all(|s| s["state"] == "ok"),
+        "{out}"
+    );
+    assert!(
+        out["message"].as_str().unwrap().contains("Not complete"),
+        "{out}"
+    );
+    assert!(
+        out["items"]
+            .as_array()
+            .unwrap()
+            .iter()
+            .any(|i| i["source"] == "ans")
+    );
+    client.cancel().await.unwrap();
+}
+
+#[tokio::test]
+async fn prompts_name_the_week_and_the_tools() {
+    let server = MockServer::start().await;
+    let dir = tempfile::tempdir().unwrap();
+    let client = connect(manager(&server, dir.path(), true)).await;
+    let mut params = GetPromptRequestParams::new("weekplanning");
+    params = params.with_arguments(serde_json::Map::from_iter([(
+        "week".to_owned(),
+        json!("next"),
+    )]));
+    let prompt = client.get_prompt(params).await.unwrap();
+    let text = &prompt.messages[0].content.as_text().expect("text").text;
+    assert!(text.contains("from 2026-12-07 to 2026-12-13"), "{text}");
+    assert!(
+        text.contains("`deadlines`") && text.contains("`schedule`"),
+        "{text}"
+    );
+    let prompt = client
+        .get_prompt(GetPromptRequestParams::new("feedback_samenvatting"))
+        .await
+        .unwrap();
+    let text = &prompt.messages[0].content.as_text().expect("text").text;
+    assert!(
+        text.contains("all my courses") && text.contains("`ans_result`"),
+        "{text}"
+    );
+    let bad = GetPromptRequestParams::new("weekplanning").with_arguments(
+        serde_json::Map::from_iter([("week".to_owned(), json!("volgende"))]),
+    );
+    assert!(client.get_prompt(bad).await.is_err());
+    client.cancel().await.unwrap();
+}
diff --git a/crates/wh-mcp/tests/server.rs b/crates/wh-mcp/tests/server.rs
index 4d03a5d..ac44510 100644
--- a/crates/wh-mcp/tests/server.rs
+++ b/crates/wh-mcp/tests/server.rs
@@ -173,6 +173,10 @@ const TOOLS: &[(&str, Hints)] = &[
         "bs_submit",
         (Some(false), Some(true), Some(false), Some(true)),
     ),
+    (
+        "deadlines",
+        (Some(true), Some(false), Some(true), Some(true)),
+    ),
     ("login", (Some(false), Some(false), Some(false), Some(true))),
     (
         "login_code",
@@ -193,11 +197,17 @@ const TOOLS: &[(&str, Hints)] = &[
         "schedule",
         (Some(true), Some(false), Some(true), Some(true)),
     ),
+    ("search", (Some(true), Some(false), Some(true), Some(true))),
     ("status", (Some(true), None, None, Some(true))),
     (
         "study_progress",
         (Some(true), Some(false), Some(true), Some(true)),
     ),
+    // only a local "last seen" marker changes
+    (
+        "whats_new",
+        (Some(false), Some(false), Some(false), Some(true)),
+    ),
 ];
 
 #[tokio::test]
@@ -242,6 +252,10 @@ async fn lists_every_tool_with_annotations_and_schemas() {
         );
         assert!(ann.title.is_some(), "{name} has no title");
     }
+    let prompts = client.list_all_prompts().await.unwrap();
+    let mut names: Vec<&str> = prompts.iter().map(|p| p.name.as_str()).collect();
+    names.sort();
+    assert_eq!(names, vec!["feedback_samenvatting", "weekplanning"]);
     let login_code = tools.iter().find(|t| t.name == "login_code").unwrap();
     let input = serde_json::to_value(&login_code.input_schema).unwrap();
     assert_eq!(input["required"], json!(["code"]), "{input}");
PATCH
```

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p wh-mcp --test core --test server`
Expected: `core` fails 3 of 3: two with `McpError(ErrorData { code: ErrorCode(-32602), message: "tool not found", … })`, the prompt test with `McpError(ErrorData { code: ErrorCode(-32601), message: "prompts/get", … })`.

- [ ] **Step 3: Implement**

```bash
git apply --ignore-whitespace <<'PATCH'
diff --git a/crates/wh-mcp/Cargo.toml b/crates/wh-mcp/Cargo.toml
index 6ffe2d8..31f8a85 100644
--- a/crates/wh-mcp/Cargo.toml
+++ b/crates/wh-mcp/Cargo.toml
@@ -12,6 +12,7 @@ wh-session.workspace = true
 wh-ans.workspace = true
 wh-brightspace.workspace = true
 wh-mijn.workspace = true
+wh-core.workspace = true
 wh-http.workspace = true
 url.workspace = true
 rand.workspace = true
diff --git a/crates/wh-mcp/src/core_output.rs b/crates/wh-mcp/src/core_output.rs
new file mode 100644
index 0000000..b470f9d
--- /dev/null
+++ b/crates/wh-mcp/src/core_output.rs
@@ -0,0 +1,203 @@
+//! Structured results of the cross-source tools: the merged items and, per source read, whether
+//! it worked (`ok`), failed (`error`) or needs `login` (`login_required`).
+
+use std::collections::BTreeMap;
+
+use schemars::JsonSchema;
+use serde::{Deserialize, Serialize};
+use wh_core::{Failure, Hit, Item, Origin, SourceRun};
+use wh_session::Renewal;
+
+use crate::errors::{
+    ANS_RELOGIN_NOTICE, ans_error_text, bs_error_text, mijn_error_text, session_error_text,
+};
+
+#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
+#[serde(rename_all = "snake_case")]
+pub enum ReadState {
+    Ok,
+    Error,
+    /// Only a new login with 2FA helps: call `login`.
+    LoginRequired,
+}
+
+/// One read of an aggregated tool.
+#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
+pub struct SourceReport {
+    pub source: Origin,
+    /// What was read (`assignments`, `calendar`, `results`, `news`, …).
+    pub part: String,
+    pub state: ReadState,
+    /// Why it failed (the same text the source's own tool would give).
+    pub message: Option<String>,
+}
+
+/// The reports of `runs`, and the re-login notice when a silent Ans re-login happened.
+pub fn reports(runs: &[SourceRun], own_login_running: bool) -> (Vec<SourceReport>, Option<String>) {
+    let out = runs
+        .iter()
+        .map(|r| {
+            let (state, message) = match &r.failure {
+                None => (ReadState::Ok, None),
+                Some(f) => {
+                    let text = match f {
+                        Failure::Session(e) => session_error_text(e, own_login_running),
+                        Failure::Ans(e) => ans_error_text(e, r.renewal),
+                        Failure::Brightspace(e) => bs_error_text(e, r.renewal),
+                        Failure::Mijn(e) => mijn_error_text(e, r.renewal),
+                    };
+                    let state = if f.login_required() {
+                        ReadState::LoginRequired
+                    } else {
+                        ReadState::Error
+                    };
+                    (state, Some(text))
+                }
+            };
+            SourceReport {
+                source: r.source,
+                part: r.part.to_owned(),
+                state,
+                message,
+            }
+        })
+        .collect();
+    let notice = runs
+        .iter()
+        .any(|r| r.renewal == Renewal::SilentAnsRelogin)
+        .then(|| ANS_RELOGIN_NOTICE.to_owned());
+    (out, notice)
+}
+
+/// " Not complete: …" for the reads that failed, or nothing.
+fn incomplete(reports: &[SourceReport]) -> String {
+    let failed: Vec<String> = reports
+        .iter()
+        .filter(|r| r.state != ReadState::Ok)
+        .map(|r| {
+            format!(
+                "{} {} ({})",
+                r.source.as_str(),
+                r.part,
+                r.message.as_deref().unwrap_or("failed")
+            )
+        })
+        .collect();
+    if failed.is_empty() {
+        String::new()
+    } else {
+        format!(" Not complete, these reads failed: {}.", failed.join("; "))
+    }
+}
+
+fn names(map: BTreeMap<Origin, String>) -> BTreeMap<String, String> {
+    map.into_iter()
+        .map(|(o, v)| (o.as_str().to_owned(), v))
+        .collect()
+}
+
+#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
+pub struct DeadlinesOutput {
+    /// First and last day (local dates, inclusive).
+    pub from: String,
+    pub to: String,
+    /// By deadline (local time in `at`); an item two sources list once, with `also`.
+    pub items: Vec<Item>,
+    pub sources: Vec<SourceReport>,
+    pub notice: Option<String>,
+    pub message: String,
+}
+
+impl DeadlinesOutput {
+    pub fn new(d: wh_core::Deadlines, own_login_running: bool) -> Self {
+        let (sources, notice) = reports(&d.gathered.runs, own_login_running);
+        let message = format!(
+            "{} deadline(s) from {} to {} (Ans assignments, Brightspace folders and calendar).{}",
+            d.gathered.items.len(),
+            d.from,
+            d.to,
+            incomplete(&sources)
+        );
+        Self {
+            from: d.from,
+            to: d.to,
+            items: d.gathered.items,
+            sources,
+            notice,
+            message,
+        }
+    }
+}
+
+#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
+pub struct WhatsNewOutput {
+    /// Per source (`ans`, `brightspace`, `mijn`): since when it was looked at (local time).
+    pub since: BTreeMap<String, String>,
+    /// The "last seen" markers moved to now (no `since` was given), so the next call shows
+    /// only what comes after this one.
+    pub marked: bool,
+    /// Newest first; newly listed assignments (no time of their own) last.
+    pub items: Vec<Item>,
+    pub sources: Vec<SourceReport>,
+    pub notice: Option<String>,
+    pub message: String,
+}
+
+impl WhatsNewOutput {
+    pub fn new(w: wh_core::WhatsNew, own_login_running: bool) -> Self {
+        let (sources, notice) = reports(&w.gathered.runs, own_login_running);
+        let message = match w.gathered.items.len() {
+            0 => "Nothing new.".to_owned(),
+            n => format!("{n} new item(s), newest first."),
+        } + &incomplete(&sources);
+        Self {
+            since: names(w.since),
+            marked: w.marked,
+            items: w.gathered.items,
+            sources,
+            notice,
+            message,
+        }
+    }
+}
+
+#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
+pub struct SearchOutput {
+    pub query: String,
+    /// Best first (at most 25). A file's `reference` is its `bs_download` reference.
+    pub hits: Vec<Hit>,
+    /// How many entries matched.
+    pub total: usize,
+    /// Per searched source, when its part of the index was built (local time).
+    pub built: BTreeMap<String, String>,
+    /// The reads made to rebuild the index (empty when it was fresh).
+    pub sources: Vec<SourceReport>,
+    pub notice: Option<String>,
+    pub message: String,
+}
+
+impl SearchOutput {
+    pub fn new(query: &str, s: wh_core::Search, own_login_running: bool) -> Self {
+        let (sources, notice) = reports(&s.runs, own_login_running);
+        let message = format!(
+            "{} match(es) for {:?}{}.{}",
+            s.total,
+            query,
+            if s.total > s.hits.len() {
+                format!(", the best {} shown", s.hits.len())
+            } else {
+                String::new()
+            },
+            incomplete(&sources)
+        );
+        Self {
+            query: query.to_owned(),
+            hits: s.hits,
+            total: s.total,
+            built: names(s.built),
+            sources,
+            notice,
+            message,
+        }
+    }
+}
diff --git a/crates/wh-mcp/src/core_tools.rs b/crates/wh-mcp/src/core_tools.rs
new file mode 100644
index 0000000..4492044
--- /dev/null
+++ b/crates/wh-mcp/src/core_tools.rs
@@ -0,0 +1,122 @@
+//! The cross-source tools (spec §5): `deadlines`, `whats_new`, `search`. A source that fails is
+//! reported in `sources` and the others still answer; only an invalid argument fails the call.
+
+use rmcp::handler::server::wrapper::{Json, Parameters};
+use rmcp::{schemars, tool, tool_router};
+use serde::Deserialize;
+use wh_core::{Core, Origin};
+
+use crate::DynStore;
+use crate::core_output::{DeadlinesOutput, SearchOutput, WhatsNewOutput};
+use crate::server::WhServer;
+
+#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
+pub struct DeadlinesArgs {
+    /// First day (local date, `2026-12-02`); default: today.
+    pub from: Option<String>,
+    /// Last day, inclusive (local date); default: 13 days after `from`.
+    pub to: Option<String>,
+}
+
+#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
+pub struct WhatsNewArgs {
+    /// Look back to this local date (`2026-11-01`) or time instead of the last look; the "last
+    /// seen" markers then stay where they are.
+    pub since: Option<String>,
+}
+
+#[derive(Debug, Deserialize, schemars::JsonSchema)]
+pub struct SearchArgs {
+    /// Words to find in titles and file names (case and accents ignored; every word must match).
+    pub query: String,
+    /// Only these sources (`ans`, `brightspace`, `mijn`); default: all.
+    pub sources: Option<Vec<Origin>>,
+}
+
+impl WhServer {
+    pub(crate) fn core(&self) -> Result<&Core<DynStore>, String> {
+        self.inner.core.as_ref().map_err(Clone::clone)
+    }
+}
+
+#[tool_router(router = core_router, vis = "pub(crate)")]
+impl WhServer {
+    #[tool(
+        description = "Every deadline between two local dates (default: today and the next 13 \
+                       days) from Ans assignments, Brightspace dropbox folders and the Brightspace \
+                       calendar, merged and sorted; the same deadline in two sources is one item \
+                       (`also`). `sources` says per read whether it worked; a failed source does \
+                       not hide the others.",
+        annotations(
+            title = "Deadlines",
+            read_only_hint = true,
+            destructive_hint = false,
+            idempotent_hint = true,
+            open_world_hint = true
+        )
+    )]
+    async fn deadlines(
+        &self,
+        Parameters(args): Parameters<DeadlinesArgs>,
+    ) -> Result<Json<DeadlinesOutput>, String> {
+        let d = self
+            .core()?
+            .deadlines(args.from.as_deref(), args.to.as_deref())
+            .await?;
+        Ok(Json(DeadlinesOutput::new(
+            d,
+            self.own_login_running().await,
+        )))
+    }
+
+    #[tool(
+        description = "What is new since the last call (per source; the first call looks one \
+                       week back): Ans results, new Ans assignments, Brightspace announcements and \
+                       new dropbox folders, official results, mijn.windesheim news, announcements \
+                       and personal messages. Moves the student's \"last seen\" markers to now \
+                       unless `since` is given.",
+        annotations(
+            title = "What's new",
+            // only a local marker changes, nothing on any site
+            read_only_hint = false,
+            destructive_hint = false,
+            idempotent_hint = false,
+            open_world_hint = true
+        )
+    )]
+    async fn whats_new(
+        &self,
+        Parameters(args): Parameters<WhatsNewArgs>,
+    ) -> Result<Json<WhatsNewOutput>, String> {
+        let w = self.core()?.whats_new(args.since.as_deref()).await?;
+        Ok(Json(WhatsNewOutput::new(w, self.own_login_running().await)))
+    }
+
+    #[tool(
+        description = "Search the titles and file names of the student's Brightspace content, \
+                       dropbox folders and announcements (with attachments), Ans assignments and \
+                       mijn.windesheim news. Files come with their `bs_download` reference. A \
+                       local index, rebuilt per source after 30 minutes; no file contents.",
+        annotations(
+            title = "Search",
+            read_only_hint = true,
+            destructive_hint = false,
+            idempotent_hint = true,
+            open_world_hint = true
+        )
+    )]
+    async fn search(
+        &self,
+        Parameters(args): Parameters<SearchArgs>,
+    ) -> Result<Json<SearchOutput>, String> {
+        let s = self
+            .core()?
+            .search(&args.query, args.sources.as_deref())
+            .await?;
+        Ok(Json(SearchOutput::new(
+            &args.query,
+            s,
+            self.own_login_running().await,
+        )))
+    }
+}
diff --git a/crates/wh-mcp/src/lib.rs b/crates/wh-mcp/src/lib.rs
index bd6006d..172c3bc 100644
--- a/crates/wh-mcp/src/lib.rs
+++ b/crates/wh-mcp/src/lib.rs
@@ -3,20 +3,24 @@
 //! the confirmed writes `ans_upload` and `ans_submit`) and Brightspace tools (`bs_courses`,
 //! `bs_content`, `bs_assignments`, `bs_grades`, `bs_announcements`, `bs_calendar`,
 //! `bs_download`, and the confirmed write `bs_submit`) and mijn.windesheim tools (`schedule`,
-//! `study_progress`, `official_results`, `mijn_news`). Each source has its own tool router; the
-//! server combines them.
+//! `study_progress`, `official_results`, `mijn_news`), and the cross-source tools `deadlines`,
+//! `whats_new` and `search` with the prompts `weekplanning` and `feedback_samenvatting`. Each
+//! source has its own tool router; the server combines them.
 
 pub mod ans_output;
 pub mod ans_tools;
 pub mod bs_output;
 pub mod bs_tools;
 pub mod confirm;
+pub mod core_output;
+pub mod core_tools;
 pub mod downloads;
 pub mod errors;
 pub mod job;
 pub mod mijn_output;
 pub mod mijn_tools;
 pub mod output;
+pub mod prompts;
 pub mod server;
 pub mod writes;
 
diff --git a/crates/wh-mcp/src/prompts.rs b/crates/wh-mcp/src/prompts.rs
new file mode 100644
index 0000000..d6c1614
--- /dev/null
+++ b/crates/wh-mcp/src/prompts.rs
@@ -0,0 +1,126 @@
+//! The prompts (spec §5): `weekplanning` and `feedback_samenvatting`. They read nothing
+//! themselves: they tell the agent which tools to call for which dates.
+
+use rmcp::handler::server::wrapper::Parameters;
+use rmcp::model::{PromptMessage, Role};
+use rmcp::{ErrorData, prompt, prompt_router, schemars};
+use serde::Deserialize;
+use wh_http::clock;
+
+use crate::server::WhServer;
+
+#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
+pub struct WeekArgs {
+    /// `this` (default), `next`, or any local date in the week (`2026-12-07`).
+    pub week: Option<String>,
+}
+
+#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
+pub struct FeedbackArgs {
+    /// A course (part of its name or code); default: every course.
+    pub course: Option<String>,
+    /// One assignment (part of its title, or its Ans id); default: every assignment with feedback.
+    pub assignment: Option<String>,
+}
+
+fn date(d: i64) -> String {
+    let (y, m, dd) = clock::civil(d);
+    format!("{y:04}-{m:02}-{dd:02}")
+}
+
+/// Monday and Sunday (local dates) of the week `week` names, seen from `now`.
+pub fn week_range(week: Option<&str>, now: i64) -> Result<(String, String), String> {
+    let today = clock::day_number(&clock::amsterdam_local(now)[..10]).unwrap_or_default();
+    let day = match week.map(str::trim).filter(|w| !w.is_empty()) {
+        None | Some("this") => today,
+        Some("next") => today + 7,
+        Some(d) => clock::day_number(d).ok_or_else(|| {
+            format!("`week` {d:?} is not `this`, `next` or a date like 2026-12-07")
+        })?,
+    };
+    // day 0 (1970-01-01) was a Thursday: Monday is 3 days before
+    let monday = day - (day + 3).rem_euclid(7);
+    Ok((date(monday), date(monday + 6)))
+}
+
+#[prompt_router(vis = "pub(crate)")]
+impl WhServer {
+    #[prompt(
+        name = "weekplanning",
+        description = "Plan the student's study week: timetable, deadlines and what is new, as \
+                       a day-by-day plan."
+    )]
+    async fn weekplanning(
+        &self,
+        Parameters(args): Parameters<WeekArgs>,
+    ) -> Result<Vec<PromptMessage>, ErrorData> {
+        let (monday, sunday) = week_range(args.week.as_deref(), (self.inner.opts.now)())
+            .map_err(|e| ErrorData::invalid_params(e, None))?;
+        let text = format!(
+            "Make a study plan for my Windesheim week from {monday} to {sunday}.\n\
+             1. Call `schedule` with from={monday} and to={sunday} for my lessons, tests and \
+             holidays.\n\
+             2. Call `deadlines` with from={monday} and to={sunday} (and look at the week after \
+             as well, to start on time).\n\
+             3. Call `whats_new` for new results, announcements and assignments.\n\
+             Then give a day-by-day plan (Monday to Sunday): fixed lessons and tests first, then \
+             blocks of work for each deadline (most urgent first, with the time it is due), and \
+             a short list of new things to read. Mention any source in `sources` that could not \
+             be read. Answer in Dutch unless I write in another language."
+        );
+        Ok(vec![PromptMessage::new_text(Role::User, text)])
+    }
+
+    #[prompt(
+        name = "feedback_samenvatting",
+        description = "Summarise the feedback the student got (rubric levels, teacher comments, \
+                       grades) per assignment, with concrete points to improve."
+    )]
+    async fn feedback_samenvatting(
+        &self,
+        Parameters(args): Parameters<FeedbackArgs>,
+    ) -> Result<Vec<PromptMessage>, ErrorData> {
+        let scope = match (args.course.as_deref(), args.assignment.as_deref()) {
+            (_, Some(a)) => format!("the assignment {a:?}"),
+            (Some(c), None) => format!("the course {c:?}"),
+            (None, None) => "all my courses".to_owned(),
+        };
+        let text = format!(
+            "Summarise the feedback I received for {scope} at Windesheim.\n\
+             1. Call `ans_assignments` and, for each assignment that has a result, `ans_result` \
+             (points per criterion, the chosen rubric level, all level descriptions, teacher \
+             comments).\n\
+             2. Call `bs_assignments` for Brightspace feedback (score, text, files).\n\
+             3. Call `official_results` for the official grades.\n\
+             Per assignment give: the result or level, what went well, what to improve (quote \
+             the teacher's words), and one or two concrete next steps, using the description of \
+             the level above the one I got. End with recurring points across assignments. \
+             Answer in Dutch unless I write in another language."
+        );
+        Ok(vec![PromptMessage::new_text(Role::User, text)])
+    }
+}
+
+#[cfg(test)]
+mod tests {
+    use super::*;
+
+    #[test]
+    fn weeks_run_from_monday_to_sunday() {
+        // Wednesday 2026-12-02, 09:30 local
+        let now = 1_796_200_200;
+        assert_eq!(
+            week_range(None, now).unwrap(),
+            ("2026-11-30".into(), "2026-12-06".into())
+        );
+        assert_eq!(
+            week_range(Some("next"), now).unwrap(),
+            ("2026-12-07".into(), "2026-12-13".into())
+        );
+        assert_eq!(
+            week_range(Some("2026-12-13"), now).unwrap(),
+            ("2026-12-07".into(), "2026-12-13".into())
+        );
+        assert!(week_range(Some("volgende"), now).is_err());
+    }
+}
diff --git a/crates/wh-mcp/src/server.rs b/crates/wh-mcp/src/server.rs
index d256085..e667cc6 100644
--- a/crates/wh-mcp/src/server.rs
+++ b/crates/wh-mcp/src/server.rs
@@ -4,16 +4,21 @@ use std::path::PathBuf;
 use std::sync::Arc;
 use std::time::Duration;
 
+use rmcp::handler::server::router::prompt::PromptRouter;
 use rmcp::handler::server::router::tool::ToolRouter;
 use rmcp::handler::server::wrapper::{Json, Parameters};
 use rmcp::model::{Implementation, ServerCapabilities, ServerConfig};
 use rmcp::service::{RequestContext, RoleServer};
-use rmcp::{ServerHandler, ServiceExt, elicit_safe, schemars, tool, tool_handler, tool_router};
+use rmcp::{
+    ServerHandler, ServiceExt, elicit_safe, prompt_handler, schemars, tool, tool_handler,
+    tool_router,
+};
 use serde::{Deserialize, Serialize};
 use tokio::sync::Mutex;
 use wh_ans::AnsClient;
 use wh_auth::AdfsOptions;
 use wh_brightspace::BsClient;
+use wh_core::Core;
 use wh_mijn::MijnClient;
 use wh_session::{SessionError, SourceState};
 
@@ -55,7 +60,14 @@ screen) and the student cannot withdraw a submission.
 
 mijn.windesheim.nl (timetable and official results): `schedule` gives the timetable between two \
 dates, `study_progress` the ECTS per study, `official_results` the official (Osiris) course and \
-test results, and `mijn_news` Windesheim news, announcements and personal messages.";
+test results, and `mijn_news` Windesheim news, announcements and personal messages.
+
+Across sources: `deadlines` lists every deadline (Ans, Brightspace folders and calendar) in a date \
+range, `whats_new` what changed since the last call, and `search` finds course files, folders, \
+assignments and announcements by title (a file's `reference` goes to `bs_download`). These tools \
+answer even when one source fails: `sources` then says which read failed and why (a \
+`login_required` read needs `login`). The prompts `weekplanning` and `feedback_samenvatting` \
+plan a week and summarise feedback.";
 
 pub const NO_ACCOUNT: &str =
     "no Windesheim account is configured; the student runs `windesheim-mcp setup` in a terminal";
@@ -116,6 +128,8 @@ pub(crate) struct Inner {
     pub(crate) bs: Result<BsClient<DynStore>, String>,
     /// The mijn.windesheim client on the same manager.
     pub(crate) mijn: Result<MijnClient<DynStore>, String>,
+    /// The cross-source reads on the clients above.
+    pub(crate) core: Result<Core<DynStore>, String>,
     pub(crate) opts: ServerOptions,
     /// One-time confirmation codes of write previews (`ans_upload`, `ans_submit`, `bs_submit`).
     pub(crate) confirms: ConfirmTokens,
@@ -126,6 +140,7 @@ pub(crate) struct Inner {
 #[derive(Clone)]
 pub struct WhServer {
     tool_router: ToolRouter<WhServer>,
+    prompt_router: PromptRouter<WhServer>,
     pub(crate) inner: Arc<Inner>,
 }
 
@@ -180,20 +195,32 @@ impl WhServer {
     /// that cannot be read): every tool then returns the reason.
     pub fn new(manager: Result<Manager, String>, opts: ServerOptions) -> Self {
         let manager = manager.map(Arc::new);
+        let ans = manager.clone().map(AnsClient::new);
+        let bs = manager
+            .clone()
+            .map(|m| BsClient::new(m).with_clock(opts.now));
+        let mijn = manager
+            .clone()
+            .map(|m| MijnClient::new(m).with_clock(opts.now));
+        let core = match (&manager, &ans, &bs, &mijn) {
+            (Ok(m), Ok(a), Ok(b), Ok(j)) => {
+                Ok(Core::new(a.clone(), b.clone(), j.clone(), m.state_dir()).with_clock(opts.now))
+            }
+            _ => Err(manager.clone().err().unwrap_or_default()),
+        };
         Self {
             // one router per source, combined
             tool_router: Self::session_router()
                 + Self::ans_router()
                 + Self::bs_router()
-                + Self::mijn_router(),
+                + Self::mijn_router()
+                + Self::core_router(),
+            prompt_router: Self::prompt_router(),
             inner: Arc::new(Inner {
-                ans: manager.clone().map(AnsClient::new),
-                bs: manager
-                    .clone()
-                    .map(|m| BsClient::new(m).with_clock(opts.now)),
-                mijn: manager
-                    .clone()
-                    .map(|m| MijnClient::new(m).with_clock(opts.now)),
+                ans,
+                bs,
+                mijn,
+                core,
                 manager,
                 confirms: ConfirmTokens::new(opts.confirm_ttl),
                 opts,
@@ -417,14 +444,20 @@ async fn elicit_code(
 }
 
 #[tool_handler(router = self.tool_router)]
+#[prompt_handler(router = self.prompt_router)]
 impl ServerHandler for WhServer {
     fn get_info(&self) -> ServerConfig {
-        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
-            .with_server_info(Implementation::new(
-                "windesheim-mcp",
-                env!("CARGO_PKG_VERSION"),
-            ))
-            .with_instructions(INSTRUCTIONS.to_owned())
+        ServerConfig::new(
+            ServerCapabilities::builder()
+                .enable_tools()
+                .enable_prompts()
+                .build(),
+        )
+        .with_server_info(Implementation::new(
+            "windesheim-mcp",
+            env!("CARGO_PKG_VERSION"),
+        ))
+        .with_instructions(INSTRUCTIONS.to_owned())
     }
 }
 
PATCH
```

- [ ] **Step 4: Run the tests**

Run: `cargo test -p wh-mcp`
Expected: unit 31, `ans` 23, `brightspace` 15, `core` 3, `mijn` 3, `server` 14 passed.

- [ ] **Step 5: Check the workspace**

Run: `cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`
Expected: no warnings; 476 tests pass.

- [ ] **Step 6: Commit**

```bash
git add Cargo.lock crates/wh-mcp
git commit -m "feat(wh-mcp): deadlines, whats_new and search with per-source reports; prompts weekplanning and feedback_samenvatting

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```


### Task 9: CLI mirror `deadlines|whats-new|search`, read-only live test, docs

`windesheim-mcp deadlines [--from] [--to]`, `whats-new [--since]` and `search <query> [--source …]` with `--json` or a short text; failed reads go to stderr, the others still print. A manual live test behind `--features live` runs `deadlines`, `whats_new(since)` and `search` against the real sites with markers and index in a temporary directory and prints the time each took (not run by the implementer unless the student asks). README and spec: tools, CLI, the phase 5 decisions (sources reports, dedupe rule, markers, index, lock budget, prompts).

**Files:**
- Create: `crates/windesheim-mcp/src/cross.rs`, `crates/wh-core/tests/live.rs`
- Modify: `crates/windesheim-mcp/{Cargo.toml,src/main.rs}`, `README.md`, `docs/superpowers/specs/2026-12-01-windesheim-mcp-v2-design.md`
- Test: CLI unit tests in `main.rs`

**Interfaces:**
- Consumes: Tasks 6–8.
- Produces: `Command::{Deadlines { from, to, json }, WhatsNew { since, json }, Search { query, sources: Vec<Origin>, json }}`; `cross::{parse_source(&str) -> Result<Origin, String>, render_items(&[Item]) -> String, render_hits(&[Hit]) -> String, async deadlines(..), whats_new(..), search(..)}`

- [ ] **Step 1: Implement (tests included in the same files)**

```bash
git apply --ignore-whitespace <<'PATCH'
diff --git a/README.md b/README.md
index cb0f47c..d4cf16c 100644
--- a/README.md
+++ b/README.md
@@ -3,8 +3,8 @@
 Rust rewrite of windesheim-mcp: a browser-free MCP server that gives AI agents access to your own Windesheim
 data on Ans, Brightspace and mijn.windesheim.nl.
 
-Status: phase 4 (login with every 2FA variant, session, CLI, MCP server with session, Ans,
-Brightspace and mijn.windesheim tools). Not ready for use yet; the Python version is tagged `v1`.
+Status: phase 5 (login with every 2FA variant, session, CLI, MCP server with session, Ans,
+Brightspace and mijn.windesheim tools, cross-source overview tools and prompts). Not ready for use yet; the Python version is tagged `v1`.
 
 Design: [docs/superpowers/specs/2026-12-01-windesheim-mcp-v2-design.md](docs/superpowers/specs/2026-12-01-windesheim-mcp-v2-design.md)
 
@@ -41,7 +41,9 @@ Tools: `login`, `login_wait`, `login_code`, `status`, `logout`; Ans: `ans_course
 confirmation code from a desktop notification and gives it to the agent as `confirm_token`);
 Brightspace: `bs_courses`, `bs_content`, `bs_assignments`, `bs_grades`, `bs_announcements`,
 `bs_calendar`, `bs_download`, and the confirmed write `bs_submit` (a dropbox submission);
-mijn.windesheim: `schedule`, `study_progress`, `official_results`, `mijn_news`.
+mijn.windesheim: `schedule`, `study_progress`, `official_results`, `mijn_news`; across sources:
+`deadlines`, `whats_new`, `search` (each reports per source whether it could be read); prompts:
+`weekplanning`, `feedback_samenvatting`.
 
 ### Ans from the command line
 
@@ -72,6 +74,17 @@ Files are named by the `download` reference the other commands print. Submitting
     cargo run -p windesheim-mcp -- mijn results --course ICTBC1 --json
     cargo run -p windesheim-mcp -- mijn news --kind message --since 2026-11-01
 
+### Across sources from the command line
+
+    cargo run -p windesheim-mcp -- deadlines --from 2026-12-07 --to 2026-12-20
+    cargo run -p windesheim-mcp -- whats-new            # moves the "last seen" markers
+    cargo run -p windesheim-mcp -- whats-new --since 2026-11-01 --json
+    cargo run -p windesheim-mcp -- search "ip plan" --source brightspace
+
+`whats-new` keeps its markers in `whats_new.json` and `search` its index in `search-index.json`, both
+in the state dir (owner-only); the index is rebuilt per source after 30 minutes. A source that cannot
+be read is named on stderr; the others still print.
+
 ### Live tests
 
 Read-only, need a prior login:
@@ -80,6 +93,7 @@ Read-only, need a prior login:
     cargo test -p wh-ans --features live --test live -- --nocapture
     cargo test -p wh-brightspace --features live --test live -- --nocapture
     cargo test -p wh-mijn --features live --test live -- --nocapture
+    cargo test -p wh-core --features live --test live -- --nocapture
 
 No automated test ever sends a write request to Ans or Brightspace; uploads and submits are tested
 against a mock server only; they are verified on the student's first real use, always behind a
diff --git a/crates/wh-core/tests/live.rs b/crates/wh-core/tests/live.rs
new file mode 100644
index 0000000..2c71d43
--- /dev/null
+++ b/crates/wh-core/tests/live.rs
@@ -0,0 +1,68 @@
+//! Real-account check of the cross-source reads (GET requests and GraphQL queries only; the
+//! "last seen" markers and the search index are written to a temporary directory, not to the
+//! real state dir). Run by hand after `windesheim-mcp login`:
+//! `cargo test -p wh-core --features live --test live -- --nocapture`
+#![cfg(feature = "live")]
+
+use std::sync::Arc;
+
+use wh_ans::AnsClient;
+use wh_auth::Endpoints;
+use wh_brightspace::BsClient;
+use wh_core::Core;
+use wh_mijn::MijnClient;
+use wh_session::{Config, KeyringStore, Paths, SessionManager};
+
+#[tokio::test]
+async fn every_cross_source_read_works_on_the_real_sites() {
+    let paths = Paths::detect();
+    let account = Config::load(&paths)
+        .unwrap()
+        .account()
+        .expect("run `windesheim-mcp setup` first");
+    let m = Arc::new(SessionManager::new(
+        KeyringStore::default(),
+        &paths.state_dir,
+        Endpoints::default(),
+        account,
+    ));
+    let scratch = tempfile::tempdir().unwrap();
+    let c = Core::new(
+        AnsClient::new(m.clone()),
+        BsClient::new(m.clone()),
+        MijnClient::new(m),
+        scratch.path(),
+    );
+    let started = std::time::Instant::now();
+    let d = c.deadlines(None, None).await.unwrap();
+    for r in &d.gathered.runs {
+        println!(
+            "deadlines {} {}: {:?}",
+            r.source.as_str(),
+            r.part,
+            r.failure
+        );
+    }
+    println!(
+        "{} deadline(s) in {:?}",
+        d.gathered.items.len(),
+        started.elapsed()
+    );
+    assert!(d.gathered.runs.iter().all(|r| r.failure.is_none()));
+    let started = std::time::Instant::now();
+    let w = c.whats_new(Some("2026-11-01")).await.unwrap();
+    println!(
+        "{} new item(s) in {:?}",
+        w.gathered.items.len(),
+        started.elapsed()
+    );
+    assert!(w.gathered.runs.iter().all(|r| r.failure.is_none()));
+    let started = std::time::Instant::now();
+    let s = c.search("datapunt", None).await.unwrap();
+    println!(
+        "{} match(es), index built in {:?}",
+        s.total,
+        started.elapsed()
+    );
+    assert!(s.runs.iter().all(|r| r.failure.is_none()));
+}
diff --git a/crates/windesheim-mcp/Cargo.toml b/crates/windesheim-mcp/Cargo.toml
index a8ec869..d1adbed 100644
--- a/crates/windesheim-mcp/Cargo.toml
+++ b/crates/windesheim-mcp/Cargo.toml
@@ -14,6 +14,7 @@ wh-mcp.workspace = true
 wh-ans.workspace = true
 wh-brightspace.workspace = true
 wh-mijn.workspace = true
+wh-core.workspace = true
 url.workspace = true
 serde.workspace = true
 tokio.workspace = true
diff --git a/crates/windesheim-mcp/src/cross.rs b/crates/windesheim-mcp/src/cross.rs
new file mode 100644
index 0000000..8f9af6f
--- /dev/null
+++ b/crates/windesheim-mcp/src/cross.rs
@@ -0,0 +1,124 @@
+//! `windesheim-mcp deadlines|whats-new|search`: the cross-source tools for scripts (spec §6.4).
+//! `--json` prints exactly the tool's structured result; without it a short text. A source that
+//! fails is reported, the others still print.
+
+use std::sync::Arc;
+
+use wh_ans::AnsClient;
+use wh_brightspace::BsClient;
+use wh_core::{Core, Hit, Item, Origin};
+use wh_mcp::core_output::{DeadlinesOutput, ReadState, SearchOutput, SourceReport, WhatsNewOutput};
+use wh_mijn::MijnClient;
+use wh_session::{KeyringStore, Paths};
+
+use crate::ans::{plain, print_json, print_notice};
+use crate::bs::local_time;
+use crate::commands::{CliResult, manager};
+
+fn core(paths: &Paths) -> Result<Core<KeyringStore>, wh_session::SessionError> {
+    let m = Arc::new(manager(paths)?);
+    Ok(Core::new(
+        AnsClient::new(m.clone()),
+        BsClient::new(m.clone()),
+        MijnClient::new(m),
+        &paths.state_dir,
+    ))
+}
+
+/// `ans`, `brightspace` or `mijn` (clap value parser).
+pub fn parse_source(s: &str) -> Result<Origin, String> {
+    s.parse()
+}
+
+pub fn render_items(items: &[Item]) -> String {
+    items
+        .iter()
+        .map(|i| {
+            let mut line = format!(
+                "  {:<16}  {:<11}  {}",
+                local_time(i.at.as_deref()),
+                i.source.as_str(),
+                plain(&i.title)
+            );
+            if let Some(c) = &i.course {
+                line.push_str(&format!(" ({})", plain(c)));
+            }
+            line.push_str(&format!("  {}\n", plain(&i.reference)));
+            line
+        })
+        .collect()
+}
+
+pub fn render_hits(hits: &[Hit]) -> String {
+    hits.iter()
+        .map(|h| {
+            let place = if h.doc.path.is_empty() {
+                String::new()
+            } else {
+                format!("  [{}]", plain(&h.doc.path.join(" > ")))
+            };
+            format!(
+                "  {:<11}  {}{place}  {}\n",
+                h.doc.source.as_str(),
+                plain(&h.doc.title),
+                plain(&h.doc.reference)
+            )
+        })
+        .collect()
+}
+
+/// The failed reads, on stderr.
+fn print_failures(sources: &[SourceReport]) {
+    for s in sources.iter().filter(|s| s.state != ReadState::Ok) {
+        eprintln!(
+            "{} {}: {}",
+            s.source.as_str(),
+            s.part,
+            plain(s.message.as_deref().unwrap_or("failed"))
+        );
+    }
+}
+
+pub async fn deadlines(from: Option<String>, to: Option<String>, json: bool) -> CliResult {
+    let c = core(&Paths::detect())?;
+    let d = c.deadlines(from.as_deref(), to.as_deref()).await?;
+    let out = DeadlinesOutput::new(d, false);
+    if json {
+        return print_json(&out);
+    }
+    println!("{}", plain(&out.message));
+    print!("{}", render_items(&out.items));
+    print_failures(&out.sources);
+    print_notice(out.notice.as_deref());
+    Ok(())
+}
+
+pub async fn whats_new(since: Option<String>, json: bool) -> CliResult {
+    let c = core(&Paths::detect())?;
+    let w = c.whats_new(since.as_deref()).await?;
+    let out = WhatsNewOutput::new(w, false);
+    if json {
+        return print_json(&out);
+    }
+    println!("{}", plain(&out.message));
+    print!("{}", render_items(&out.items));
+    print_failures(&out.sources);
+    print_notice(out.notice.as_deref());
+    Ok(())
+}
+
+pub async fn search(query: String, sources: Vec<Origin>, json: bool) -> CliResult {
+    let c = core(&Paths::detect())?;
+    let s = c
+        .search(&query, (!sources.is_empty()).then_some(sources.as_slice()))
+        .await?;
+    let out = SearchOutput::new(&query, s, false);
+    if json {
+        return print_json(&out);
+    }
+    println!("{}", plain(&out.message));
+    print!("{}", render_hits(&out.hits));
+    print_failures(&out.sources);
+    print_notice(out.notice.as_deref());
+    Ok(())
+}
diff --git a/crates/windesheim-mcp/src/main.rs b/crates/windesheim-mcp/src/main.rs
index 77f6220..122f4c8 100644
--- a/crates/windesheim-mcp/src/main.rs
+++ b/crates/windesheim-mcp/src/main.rs
@@ -1,6 +1,7 @@
 mod ans;
 mod bs;
 mod commands;
+mod cross;
 mod mijn;
 mod terminal;
 
@@ -63,6 +64,34 @@ enum Command {
         #[command(subcommand)]
         command: MijnCommand,
     },
+    /// Every deadline (Ans, Brightspace folders and calendar), default: the next 14 days
+    Deadlines {
+        /// First day (2026-12-02)
+        #[arg(long)]
+        from: Option<String>,
+        /// Last day, inclusive
+        #[arg(long)]
+        to: Option<String>,
+        #[arg(long)]
+        json: bool,
+    },
+    /// What is new since the last look (moves the "last seen" markers unless --since is given)
+    WhatsNew {
+        /// Look back to this date (2026-11-01) instead; the markers stay
+        #[arg(long)]
+        since: Option<String>,
+        #[arg(long)]
+        json: bool,
+    },
+    /// Search titles and file names of course content, folders, assignments and announcements
+    Search {
+        query: String,
+        /// Only this source (ans, brightspace, mijn); may be repeated
+        #[arg(long = "source", value_parser = cross::parse_source)]
+        sources: Vec<wh_core::Origin>,
+        #[arg(long)]
+        json: bool,
+    },
 }
 
 #[derive(Debug, PartialEq, Eq, Subcommand)]
@@ -283,6 +312,13 @@ fn main() -> ExitCode {
                 MijnCommand::Results { course, json } => mijn::results(course, json).await,
                 MijnCommand::News { kind, since, json } => mijn::news(kind, since, json).await,
             },
+            Some(Command::Deadlines { from, to, json }) => cross::deadlines(from, to, json).await,
+            Some(Command::WhatsNew { since, json }) => cross::whats_new(since, json).await,
+            Some(Command::Search {
+                query,
+                sources,
+                json,
+            }) => cross::search(query, sources, json).await,
         }
     })
 }
@@ -520,6 +556,71 @@ mod tests {
         );
     }
 
+    #[test]
+    fn parses_the_cross_source_commands() {
+        let cli =
+            Cli::try_parse_from(["windesheim-mcp", "deadlines", "--to", "2026-12-31"]).unwrap();
+        assert_eq!(
+            cli.command,
+            Some(Command::Deadlines {
+                from: None,
+                to: Some("2026-12-31".into()),
+                json: false
+            })
+        );
+        let cli = Cli::try_parse_from(["windesheim-mcp", "whats-new", "--json"]).unwrap();
+        assert_eq!(
+            cli.command,
+            Some(Command::WhatsNew {
+                since: None,
+                json: true
+            })
+        );
+        let cli = Cli::try_parse_from([
+            "windesheim-mcp",
+            "search",
+            "ip plan",
+            "--source",
+            "bs",
+            "--source",
+            "ans",
+        ])
+        .unwrap();
+        assert_eq!(
+            cli.command,
+            Some(Command::Search {
+                query: "ip plan".into(),
+                sources: vec![wh_core::Origin::Brightspace, wh_core::Origin::Ans],
+                json: false
+            })
+        );
+        assert!(
+            Cli::try_parse_from(["windesheim-mcp", "search", "x", "--source", "outlook"]).is_err()
+        );
+    }
+
+    #[test]
+    fn cross_source_text_cannot_steer_the_terminal() {
+        use wh_core::{Item, Kind, Origin};
+        let out = cross::render_items(&[Item {
+            source: Origin::Ans,
+            kind: Kind::Assignment,
+            course: Some("BC1".into()),
+            title: "DP18\u{1b}[2J IP Plan".into(),
+            at: Some("2026-12-15T17:00".into()),
+            at_unix: None,
+            starts_at: None,
+            detail: None,
+            reference: "ans:assignment/1947974".into(),
+            url: None,
+            also: vec![],
+        }]);
+        assert_eq!(
+            out,
+            "  2026-12-15 17:00  ans          DP18 [2J IP Plan (BC1)  ans:assignment/1947974\n"
+        );
+    }
+
     #[test]
     fn mijn_text_cannot_steer_the_terminal() {
         use wh_mijn::{Activity, ActivityKind};
diff --git a/docs/superpowers/specs/2026-12-01-windesheim-mcp-v2-design.md b/docs/superpowers/specs/2026-12-01-windesheim-mcp-v2-design.md
index 2705aad..6789ffa 100644
--- a/docs/superpowers/specs/2026-12-01-windesheim-mcp-v2-design.md
+++ b/docs/superpowers/specs/2026-12-01-windesheim-mcp-v2-design.md
@@ -166,10 +166,10 @@ Read-only unless marked ✍️ (requires confirmation).
 | | `login_wait`, `login_code` | Fallbacks for clients without tasks / elicitation |
 | | `status` | Account, per-source session state, expected expiry |
 | | `logout` | Clears session (keeps password unless asked) |
-| Overview | `whats_new(since?)` | New results (Ans + Osiris), announcements, messages, news, new assignments |
+| Overview | `whats_new(since?)` | New results (Ans + Osiris), announcements, messages, news, new assignments; per-source "last seen" markers |
 | | `deadlines(from?, to?)` | Ans + Brightspace assignments and calendar, merged and sorted |
 | | `schedule(from?, to?)` | Timetable from mijn.windesheim |
-| | `search(query, sources?)` | Local index over course content, files, assignments, announcements |
+| | `search(query, sources?)` | Local index over titles and file names of course content, folders, assignments, announcements |
 | Ans | `ans_assignments(course?, status?)` | |
 | | `ans_result(assignment)` | Points per criterion, chosen level, all level descriptions, teacher comments, files |
 | | `ans_download(file)` | Returns path or resource link |
@@ -366,6 +366,21 @@ Each phase gets its own implementation plan.
   kept on purpose, 2026-07-28 clients use `login_code` (§6.3.1); one Entra 2FA round per login (§6.3). Open: an
   MRTR (`InputRequiredResult`) code prompt for 2026-07-28 clients once clients support it.
 
+- Phase 5 plan (2026-12-02): `deadlines`, `whats_new` and `search` live in `wh-core` and read every
+  source on its own: a source (or one of its reads) that fails is reported in `sources` (`ok`,
+  `error`, `login_required`) and the others still answer; only an invalid argument fails the call.
+  Items share one shape (`source`, `kind`, `course`, `title`, `at` local time + `at_unix`,
+  `reference`, `also`). The same deadline in two sources (same minute, one title within the other
+  as whole words, ≥ 4 characters) is one item; a Brightspace calendar event linked to a listed
+  dropbox folder is dropped. `whats_new` keeps per-source "last seen" times and the listed Ans
+  assignment and Brightspace folder ids in `<state_dir>/whats_new.json` (a new id = a new
+  assignment; the first look only records; one week back the first time); `since` overrides and
+  leaves the markers alone. `search` indexes titles and file names only (no file is downloaded), in
+  `<state_dir>/search-index.json`, rebuilt per source after 30 minutes. Lock budget: reads run one
+  after the other (each takes the session lock once; no fan-out); the Ans assignment list (1 + one
+  lock per Ans course) and the Brightspace folder list are kept 2 minutes in the server process, so
+  `deadlines` and `whats_new` in one conversation read them once. Prompts `weekplanning(week?)`
+  and `feedback_samenvatting(course?, assignment?)` only name the tools and dates to use.
 - Phase 4 read probe (2026-12-02, mijn.windesheim GraphQL, queries only, one introspection): a wrong
   token answers HTTP 401 with an empty body; without `X-App-Version` the answer is only
   `extensions.whError` ("Je applicatie is verouderd"); GraphQL errors come with HTTP 200 and
PATCH
```

- [ ] **Step 2: Run the tests**

Run: `cargo test -p windesheim-mcp && cargo clippy -p wh-core --all-targets --features live -- -D warnings`
Expected: 16 passed; no warnings (the live test compiles; do not run it).

- [ ] **Step 3: Check the workspace**

Run: `cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`
Expected: no warnings; 478 tests pass.

- [ ] **Step 4: Commit**

```bash
git add Cargo.lock README.md docs crates/windesheim-mcp crates/wh-core/tests/live.rs
git commit -m "feat(cli): windesheim-mcp deadlines|whats-new|search; read-only live test for wh-core; docs

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```


## Coverage check (scope and spec)

| Item | Where |
|---|---|
| Crate `wh-mijn`: typed GraphQL client, queries as consts, variables | Tasks 1–2 (`graphql.rs` consts; `query` sends `{query, variables}`) |
| Error mapping: `AUTHORIZATION`, `whError` "app verouderd", other GraphQL errors, changed answers | Task 1 (`decode`; `graphql_errors_are_typed` on live error fixtures), Task 3 (`mijn_error_text`) |
| Token renewal via the session; 401 → `SignedOut` ladder | Task 2 (`query`: 401 → `SignedOut`; `a_401_renews_the_token_once_and_retries`) |
| Schedule with time, location, teachers, groups, date range | Tasks 1–2 (`Activity`; `from`/`to`, default 7 days, max 92; `sources: All`) |
| Study progress (WOS) | Task 2 (`studyProgressWOS` with `windesheimId`) |
| Official results: Osiris test results + course results | Task 2 (`courseResults(isatCode)` → `testResults(isatCode, courseId)` + `latestTestResults`) |
| News + announcements + personal messages (`userMessages` needs `windesheimId`) | Tasks 1–2 (`news`, paged `announcements`, `userMessages(windesheimId)`) |
| Profile/me minimal | Task 2 (`MijnClient::me`; the id is remembered, nothing else is read) |
| MCP `schedule(from?, to?)`, `study_progress`, `official_results(course?)`, `mijn_news(kind?)` | Task 3 (+ `since` on `mijn_news`) |
| CLI `mijn …`; read-only live test behind `--features live` | Task 4 |
| Crate `wh-core`; normalised cross-source item (source, course, title, kind, Unix + local time, reference) | Task 5 (`Item`) |
| `deadlines(from?, to?)`: Ans + Brightspace folders + calendar, merged, sorted, de-duplicated | Tasks 5–6 (`merged`, `without_folder_events`, `deadlines`) |
| `whats_new(since?)`: Ans results, official results, Brightspace announcements, mijn news/messages, new assignments; persisted per-source marker; `since` overrides | Tasks 5–6 (`Seen` in `whats_new.json`; `whats_new_remembers_what_it_showed`, `a_new_folder_is_reported_once`) |
| `search(query, sources?)`: local index over content titles, assignment titles, announcements, file names; lazy with TTL; no full-text download | Task 7 |
| Partial results per source (ok / error / login_required with message) | Tasks 5–6 (`record`, `SourceRun`), Task 8 (`SourceReport`; `a_source_without_a_session_is_reported_not_fatal`) |
| Lock budget: no fan-out, measured, caching with TTL (spec §2) | Task 6 (sequential reads, `MEMO_SECS` lists), Task 7 (`INDEX_SECS` index); counts in "Compile-verified API decisions" |
| MCP prompts `weekplanning`, `feedback_samenvatting` (rmcp 3.12 prompt macros) | Task 8 |
| Tool annotations, structured outputs, renewal notices, table-driven annotation test | Tasks 3, 8 |
| CLI mirrors `deadlines`, `whats-new`, `search` | Task 9 |
| Anonymised fixtures + README | committed with this plan |

## Out of scope for this plan (follow-ups)

- `results(windesheimId)` (the OOAPI result union: personal standards, learning outcomes, association results): empty for this student; add when a student has data in it.
- `profile` details (studies, intake, pre-education) as a tool: not asked for; `me` gives the id only.
- MCP cacheable list results (`ttlMs`/`cacheScope`) and the Tasks extension for building the search index: the index build is short (7 reads); revisit with phase 6 when clients support them.
- Full-text search inside course files: titles and file names only (downloading every file is not cheap).
- A stricter dedupe (e.g. Brightspace folder ↔ Ans assignment by DP number): the containment rule is deliberately conservative; tune it on real data.
- File locking for `whats_new.json` across processes (last writer wins).
- Comparing the timetable's times with mijn.windesheim.nl in a browser (the student can do this with `windesheim-mcp mijn schedule`).
