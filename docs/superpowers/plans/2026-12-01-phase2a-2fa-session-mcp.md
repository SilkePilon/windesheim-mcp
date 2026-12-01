# Phase 2a — 2FA variants, session API and MCP server Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Log in with every 2FA variant a Windesheim account can have (or fail with a clear reason), save a redacted copy of any login page we do not recognise, give phase 2b a request-under-lock session API, and ship the MCP server (`windesheim-mcp serve`) with the session tools `login`, `login_wait`, `login_code`, `status` and `logout`.

**Architecture:** `wh-auth` gets a generalised 2FA handler (`MfaHandler::on_prompt(&MfaPrompt)` + `ask_code(instructions)`), a classifier for all ADFS variants (2FA research §7 rows 1–11 without row 10), an Entra `ConvergedTFA` driver (SAS BeginAuth/EndAuth/ProcessAuth) and a redactor for page dumps. `wh-session` saves those dumps under `<state_dir>/debug/`, adds `with_session` (site requests under the session lock, one silent re-login and retry, cookies always saved) and a separate `login.lock`. A new crate `wh-mcp` holds the rmcp server: the interactive login runs as a background job inside the server; tools start it, wait for its next step and hand it a code (or elicit the code when the client can).

**Tech Stack:** Rust 2024, tokio 1.54, rmcp 3.12 (+ schemars 1.2), regex 1, wiremock 0.6; everything from phase 1.

Spec: `docs/superpowers/specs/2026-12-01-windesheim-mcp-v2-design.md` (§2 standards, §5 tools, §6 login/session, §7 errors, §10 "Phase 2, first task"). Research: `.superpowers/sdd/2fa-research.md` (§3 per-method pages, §5 Entra SAS protocol, §7 variant table and design rules, §8 risks). Phase 1 plan: `docs/superpowers/plans/2026-12-01-phase1-auth-session.md`.

## How this plan was verified

Every task below was implemented in a scratch clone of branch `v2` (at `53c9db5`), in order, exactly as written here; after each task `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace` passed (rustc 1.99.1, offline crate cache). The patches in this plan are `git diff`s between those task commits, so they apply in order on top of `53c9db5`. Test counts in the "Expected" lines are the real counts.

Compile-verified API decisions (in the scratch clone and in a separate check crate):

- **`with_session` closure type.** An async-closure bound (`F: AsyncFnMut(&Site) -> Result<T, _>`) compiles in `wh-session`, but a `#[tool]` method that calls it fails with `implementation of Send is not general enough` (rmcp needs `Send` tool futures). The verified form is `F: FnMut(Site) -> Fut, Fut: Future<Output = Result<T, SessionError>>` with an *owned* `Site` (cheap clones: `Http` is two `Arc`s); callers capture data by reference (`let url = &url; move |site| async move { … }`). Checked inside an rmcp tool.
- **rmcp in-process client.** `tokio::io::duplex` + `().serve(client_io)` (rmcp feature `client`), `list_all_tools`, `call_tool(CallToolRequestParams::new(..).with_arguments(map))`, `structured_content`, `peer_info().instructions`; tools returning `Result<Json<T>, String>` give `isError: true` on `Err`. Elicitation: a `()` client gets `ElicitationError::CapabilityNotSupported` (fallback path); a `ClientHandler` that declares `enable_elicitation()` on protocol `2025-11-25` receives the form and the login completes (test in Task 7). On protocol `2026-07-28` rmcp refuses server-to-client requests, so such clients use `login_code` (MRTR is a follow-up).
- **`#[tool_handler(router = self.tool_router)]` with a hand-written `get_info`** (the macro's default rebuilds the router per call and leaves the field unused, which `-D warnings` rejects).
- **notify-rust** `Notification::new().summary(..).body(..).show()` inside `tokio::task::spawn_blocking` compiles in the server; tests pass `notify: false` so no notification pops up.
- **`windesheim-mcp serve` smoke test** over real stdio (Task 6 Step 8): stdout carries only JSON-RPC lines.

Not verified: the synthetic page variants against the live site (only number matching is observed live), Entra-side 2FA live (never shown at Windesheim today), MSRV 1.89 (no 1.89 toolchain installed; the code uses let-chains, stable since 1.88).

## Global Constraints

- Work in the worktree `~/.local/share/windesheim-mcp-v2` (branch `v2`). **Never** switch branches in `~/.local/share/windesheim-mcp`: the author's running v1 server uses that checkout.
- Edition 2024, `rust-version = "1.89"` (std `File::try_lock`), workspace lints: `unsafe_code = "forbid"`, clippy `all = warn`; CI runs `clippy -D warnings`.
- No browser, no Playwright, no Python in this branch.
- Never log or print passwords, cookies, tokens or SAML payloads. `Credentials` has a redacting `Debug`; so do `Page`, `Form`, `AdfsPage`, `TokenSet`, `SessionData` and the new `PageDump`.
- Browser User-Agent string: `Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0`.
- Keychain service name: `windesheim-mcp-v2`. Account format: `s1234567@student.windesheim.nl`.
- Code, comments, CLI output, tool descriptions, commit messages in English. End every commit message with the `Co-Authored-By:` trailer naming the model that actually wrote the commit (as your harness specifies; the plan's examples show `Claude Opus 5.5`).
- Test fixtures live in `crates/wh-auth/tests/fixtures/`. Real ADFS fixtures contain the absolute host `https://sts.windesheim.nl:443`; synthetic ones contain `__BASE__`. Tests replace both with the mock server URI. **Existing fixtures are never changed**; every new fixture is synthetic, starts with a `SYNTHETIC fixture` comment and is listed as synthetic in `crates/wh-auth/tests/fixtures/README.md`.
- Edition 2024 makes `std::env::set_var` unsafe: tests must not mutate environment variables.
- rmcp 3.12 with features `server`, `macros`, `schemars`, `elicitation`, `transport-io` (workspace dependency); `wh-mcp`'s dev-dependency adds `client`. schemars 1.2. Tool results are `Json<T>` (outputSchema + structuredContent); tool-level failures are `Err(String)` (→ `isError: true`), never protocol errors.
- `serve`: stdout belongs to the stdio transport. No `println!`/`print!` in `wh-mcp` or on any path `serve` reaches; diagnostics go to stderr, the 2FA number to a desktop notification and the tool result.
- Elicitation is optional: every flow must work without it (`login_code`).
- New dependency: `regex = "1"` (dump redaction). `Cargo.lock` changes that `cargo` makes are committed with the task.
- Patches: apply with `git apply --ignore-whitespace` exactly as given (each patch is the diff of the verified task commit). If a patch does not apply because an earlier step was done differently, make the same edit by hand from the diff.

---

### Task 1: Redacted debug dumps of unrecognised login pages

Decision (spec §7): the redacted dump is **always** saved when a `SiteChanged` error carries a page (no opt-in), and the error message names the file. `WINDESHEIM_DEBUG_LOGIN` keeps its phase 1 meaning (one stderr line per login step). At most 20 dumps are kept.

**Files:**
- Create: `crates/wh-auth/src/dump.rs`, `crates/wh-session/src/debug.rs`
- Replace: `crates/wh-auth/src/error.rs`
- Modify: `Cargo.toml`, `crates/wh-auth/Cargo.toml`, `crates/wh-auth/src/lib.rs`, `crates/wh-auth/src/adfs.rs`, `crates/wh-auth/src/entra.rs`, `crates/wh-auth/src/sites.rs`, `crates/wh-session/src/lib.rs`, `crates/wh-session/src/manager.rs`
- Test: `crates/wh-auth/tests/adfs.rs`, `crates/wh-session/tests/manager.rs` (append); unit tests in `dump.rs`, `debug.rs`, `error.rs`

**Interfaces:**
- Consumes: `wh_http::{Page, safe_url}`; `wh_session::store::{create_private_dir, write_private}` (crate-private, phase 1).
- Produces:
  - `wh_auth::dump::redact(html: &str) -> String`
  - `pub struct PageDump { pub url: String, pub status: u16, pub html: String, pub saved_to: Option<PathBuf> }` (redacting `Debug`), `PageDump::capture(page: &Page) -> PageDump`; re-exported as `wh_auth::PageDump`
  - `AuthError::SiteChanged { url: String, detail: String, dump: Option<Box<PageDump>> }` (Display appends ` (redacted page saved to <path>)` when `saved_to` is set)
  - `wh_auth::error::site_changed(page: &Page, detail: impl Into<String>) -> AuthError`
  - `wh_session::debug::{KEEP_DUMPS: usize = 20, debug_dir(&Path) -> PathBuf, save_dump(state_dir: &Path, dump: &PageDump, detail: &str) -> io::Result<PathBuf>, save_error_dump(state_dir: &Path, err: AuthError) -> AuthError}`
  - `SessionManager` keeps `state_dir: PathBuf`; private `fn dumped(&self, e: AuthError) -> AuthError` is applied to every `AuthError` in `login` and `ensure`.

- [ ] **Step 1: Write the failing tests** — append to `crates/wh-auth/tests/adfs.rs` and `crates/wh-session/tests/manager.rs`:

```bash
git apply --ignore-whitespace <<'PATCH'
diff --git a/crates/wh-auth/tests/adfs.rs b/crates/wh-auth/tests/adfs.rs
index f7d83cd..b0898f9 100644
--- a/crates/wh-auth/tests/adfs.rs
+++ b/crates/wh-auth/tests/adfs.rs
@@ -652,3 +652,42 @@ async fn completion_answered_with_number_page_again_is_site_changed() {
     let (err, bodies) = completion_answered_with(page).await;
     assert_single_completion(&err, &bodies);
 }
+
+#[tokio::test]
+async fn unknown_page_is_site_changed_with_a_redacted_dump() {
+    let server = MockServer::start().await;
+    Mock::given(method("GET"))
+        .and(path("/adfs/ls/"))
+        .respond_with(html(
+            r#"<form id="somethingNew"><input name="Context" value="SECRET-CTX"></form><p>s1234567</p>"#
+                .into(),
+        ))
+        .mount(&server)
+        .await;
+    let http = Http::with_empty_jar().unwrap();
+    let (c, o, rec) = (creds(), fast(), Recorder::default());
+    let err = complete(
+        &http,
+        start(&server, &http).await,
+        &Mode::Interactive {
+            creds: &c,
+            handler: &rec,
+            opts: &o,
+        },
+    )
+    .await
+    .unwrap_err();
+    let AuthError::SiteChanged {
+        detail,
+        dump: Some(d),
+        ..
+    } = &err
+    else {
+        panic!("{err:?}")
+    };
+    assert_eq!(detail, "unrecognised ADFS page");
+    assert_eq!(d.url, format!("{}/adfs/ls/", server.uri()));
+    assert!(d.html.contains(r#"id="somethingNew""#), "{}", d.html);
+    assert!(!d.html.contains("SECRET-CTX") && !d.html.contains("s1234567"));
+    assert!(d.saved_to.is_none());
+}
diff --git a/crates/wh-session/tests/manager.rs b/crates/wh-session/tests/manager.rs
index b6c6194..0f8905f 100644
--- a/crates/wh-session/tests/manager.rs
+++ b/crates/wh-session/tests/manager.rs
@@ -536,3 +536,54 @@ async fn status_without_sso_cookie_or_refresh_token_is_login_required() {
         ]
     );
 }
+
+#[tokio::test]
+async fn site_changed_during_silent_login_saves_a_redacted_dump() {
+    let server = MockServer::start().await;
+    let base = server.uri();
+    Mock::given(method("GET"))
+        .and(path("/my/results"))
+        .respond_with(redirect("/users/sign_in"))
+        .mount(&server)
+        .await;
+    Mock::given(method("GET"))
+        .and(path("/users/sign_in"))
+        .respond_with(html(
+            r#"<form><input name="authenticity_token" value="SECRET-TOKEN"></form><p>s1234567</p>"#
+                .into(),
+        ))
+        .mount(&server)
+        .await;
+    Mock::given(method("GET"))
+        .and(path("/saml/surf/index"))
+        .respond_with(redirect("/adfs/ls/?SAMLRequest=REQ"))
+        .mount(&server)
+        .await;
+    Mock::given(method("GET"))
+        .and(path("/adfs/ls/"))
+        .respond_with(html(fixture("autopost_saml.html", &base)))
+        .mount(&server)
+        .await;
+    Mock::given(method("POST"))
+        .and(path("/surf/consume"))
+        .respond_with(redirect("/users/sign_in"))
+        .mount(&server)
+        .await;
+    let dir = tempfile::tempdir().unwrap();
+    let err = manager(&server, dir.path())
+        .ensure(Source::Ans)
+        .await
+        .unwrap_err();
+    let SessionError::Auth(wh_auth::AuthError::SiteChanged { dump: Some(d), .. }) = &err else {
+        panic!("{err:?}")
+    };
+    let saved = d.saved_to.clone().expect("dump saved");
+    assert!(saved.starts_with(dir.path().join("debug")), "{saved:?}");
+    assert!(err.to_string().contains("redacted page saved to"), "{err}");
+    let text = std::fs::read_to_string(&saved).unwrap();
+    assert!(text.contains("authenticity_token"), "{text}");
+    assert!(
+        !text.contains("SECRET-TOKEN") && !text.contains("s1234567"),
+        "{text}"
+    );
+}
PATCH
```


- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p wh-auth --test adfs unknown_page; cargo test -p wh-session --test manager site_changed`
Expected: compile errors, e.g. `variant AuthError::SiteChanged does not have a field named dump`.

- [ ] **Step 3: Add `regex` and the redactor**

```bash
git apply --ignore-whitespace <<'PATCH'
diff --git a/Cargo.toml b/Cargo.toml
index 13acf4c..c612450 100644
--- a/Cargo.toml
+++ b/Cargo.toml
@@ -18,6 +18,7 @@ reqwest = { version = "0.13", default-features = false, features = ["rustls", "c
 reqwest_cookie_store = "0.10"
 cookie_store = "0.22"
 scraper = "0.29"
+regex = "1"
 url = { version = "2.5", features = ["serde"] }
 serde = { version = "1", features = ["derive"] }
 serde_json = "1"
diff --git a/crates/wh-auth/Cargo.toml b/crates/wh-auth/Cargo.toml
index c08bb14..8bc2c2c 100644
--- a/crates/wh-auth/Cargo.toml
+++ b/crates/wh-auth/Cargo.toml
@@ -10,6 +10,7 @@ publish = false
 wh-http.workspace = true
 reqwest.workspace = true
 scraper.workspace = true
+regex.workspace = true
 url.workspace = true
 serde.workspace = true
 serde_json.workspace = true
PATCH
```


`crates/wh-auth/src/dump.rs`:

```rust
//! Redacted copies of login pages that were not recognised (spec §7), so a changed site can be
//! diagnosed without the page's secrets: form values, SSO payloads, tokens, query strings,
//! e-mail addresses and student/staff numbers are replaced before anything leaves memory.

use std::path::PathBuf;
use std::sync::LazyLock;

use regex::{Captures, Regex};
use wh_http::{Page, safe_url};

/// Input values that are safe and useful to keep (which ADFS form or state it was).
const KEEP_VALUES: [&str; 8] = [
    "",
    "True",
    "False",
    "true",
    "false",
    "AzureMfaAuthentication",
    "FormsAuthentication",
    "ADFS.SCSA",
];

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).unwrap_or_else(|e| panic!("invalid static regex {pattern}: {e}"))
}

static INPUT_VALUE: LazyLock<Regex> =
    LazyLock::new(|| re(r#"(?is)(<input\b[^>]*?\bvalue\s*=\s*)("[^"]*"|'[^']*'|[^\s>"']+)"#));
static TEXTAREA: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?is)(<textarea\b[^>]*>).*?(</textarea>)"));
static ATTR_QUERY: LazyLock<Regex> =
    LazyLock::new(|| re(r#"(?i)(\b(?:href|action|src)\s*=\s*["'][^"'?]*)\?[^"']*"#));
static URL_QUERY: LazyLock<Regex> =
    LazyLock::new(|| re(r#"(?i)(https?://[^\s"'<>?#]*)\?[^\s"'<>]*"#));
static JSON_SECRET: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r#"(?i)"([a-z_]*(?:ctx|ft|token|canary|sessionid|correlationid|username|requestid)|data|display|code)"\s*:\s*"(?:[^"\\]|\\.)*""#,
    )
});
static JWT: LazyLock<Regex> =
    LazyLock::new(|| re(r"eyJ[A-Za-z0-9_-]{5,}\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]*"));
static EMAIL: LazyLock<Regex> =
    LazyLock::new(|| re(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}"));
static ACCOUNT: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\b[sp]\d{6,7}\b"));

/// Remove secrets and personal identifiers from an HTML page.
pub fn redact(html: &str) -> String {
    let out = INPUT_VALUE.replace_all(html, |c: &Captures<'_>| {
        let value = c[2].trim_matches(|ch| ch == '"' || ch == '\'');
        if KEEP_VALUES.contains(&value) {
            c[0].to_owned()
        } else {
            format!("{}\"[redacted]\"", &c[1])
        }
    });
    let out = TEXTAREA.replace_all(&out, "$1[redacted]$2");
    let out = ATTR_QUERY.replace_all(&out, "$1?[redacted]");
    let out = URL_QUERY.replace_all(&out, "$1?[redacted]");
    let out = JSON_SECRET.replace_all(&out, "\"$1\":\"[redacted]\"");
    let out = JWT.replace_all(&out, "[jwt]");
    let out = EMAIL.replace_all(&out, "[email]");
    ACCOUNT.replace_all(&out, "[account]").into_owned()
}

/// A redacted copy of a page, carried by `AuthError::SiteChanged` until the session layer
/// writes it to the debug dir (`saved_to`).
#[derive(Clone, PartialEq, Eq)]
pub struct PageDump {
    /// scheme://host/path only.
    pub url: String,
    pub status: u16,
    /// Already redacted.
    pub html: String,
    pub saved_to: Option<PathBuf>,
}

impl PageDump {
    pub fn capture(page: &Page) -> Self {
        Self {
            url: safe_url(&page.url),
            status: page.status,
            html: redact(&page.body),
            saved_to: None,
        }
    }
}

/// Never prints the page itself.
impl std::fmt::Debug for PageDump {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PageDump")
            .field("url", &self.url)
            .field("status", &self.status)
            .field("html", &format_args!("\"<{} bytes>\"", self.html.len()))
            .field("saved_to", &self.saved_to)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NUMBER: &str = include_str!("../tests/fixtures/adfs_mfa_number.html");

    #[test]
    fn removes_form_values_but_keeps_structure() {
        let html = r#"<form id="loginForm" action="/adfs/ls/?SAMLRequest=SECRETQ&client-request-id=1">
            <input id="context" type="hidden" name="Context" value="SECRET-CTX>1" />
            <input type="hidden" name="AuthMethod" value="AzureMfaAuthentication" />
            <input type="hidden" name="complete" id="complete" value="False" />
            <input name='wresult' value='<t:RSTR>SECRET</t:RSTR>'>
            <input name=SAMLResponse value=SECRETB64>
            <textarea name="x">SECRET-TEXT</textarea></form>"#;
        let out = redact(html);
        assert!(!out.contains("SECRET"), "{out}");
        assert!(out.contains(r#"value="AzureMfaAuthentication""#), "{out}");
        assert!(out.contains(r#"id="complete" value="False""#), "{out}");
        assert!(out.contains(r#"action="/adfs/ls/?[redacted]""#), "{out}");
        assert!(
            out.contains(r#"name="Context" value="[redacted]""#),
            "{out}"
        );
    }

    #[test]
    fn removes_tokens_urls_and_identifiers() {
        let html = r#"<script>$Config={"pgid":"ConvergedTFA","sCtx":"SECRET1","sFT":"SECRET2","canary":"SECRET3","apiCanary":"SECRET4","sPOST_Username":"s1234567@student.windesheim.nl","arrUserProofs":[{"authMethodId":"PhoneAppOTP","data":"SECRET5","display":"+XX SECRET6"}]};</script>
            <a href="https://login.example/x?code=SECRET7">x</a> eyJhbGciOiJSUzI1NiJ9.eyJzdWIiOiJ4In0.SECRETSIG
            Welkom S1234567 en p7654321@windesheim.nl"#;
        let out = redact(html);
        for secret in [
            "SECRET",
            "s1234567",
            "S1234567",
            "p7654321",
            "windesheim.nl",
        ] {
            assert!(!out.contains(secret), "{secret} left in {out}");
        }
        assert!(out.contains(r#""pgid":"ConvergedTFA""#), "{out}");
        assert!(out.contains(r#""authMethodId":"PhoneAppOTP""#), "{out}");
        assert!(out.contains("https://login.example/x?[redacted]"), "{out}");
        assert!(out.contains("[jwt]") && out.contains("[account]"), "{out}");
    }

    #[test]
    fn real_number_page_keeps_its_ids() {
        let out = redact(NUMBER);
        assert!(!out.contains("CTX-REDACTED"));
        assert!(!out.contains("s1234567"));
        assert!(!out.contains("SAMLRequest=REQ"));
        assert!(out.contains(r#"id="validEntropyNumber""#));
        assert!(out.contains("AzureMfaAuthentication"));
    }

    #[test]
    fn capture_and_debug() {
        let page = Page {
            url: "https://sts.example/adfs/ls/?SAMLRequest=SECRETQ"
                .parse()
                .unwrap(),
            status: 200,
            body: r#"<input name="Context" value="SECRET">"#.into(),
        };
        let dump = PageDump::capture(&page);
        assert_eq!(dump.url, "https://sts.example/adfs/ls/");
        assert!(!dump.html.contains("SECRET"));
        let shown = format!("{dump:?}");
        assert!(
            !shown.contains("Context") && !shown.contains("SECRET"),
            "{shown}"
        );
        assert!(shown.contains("bytes"), "{shown}");
    }
}
```


- [ ] **Step 4: `SiteChanged` carries the dump** — replace `crates/wh-auth/src/error.rs`:

`crates/wh-auth/src/error.rs`:

```rust
use wh_http::{HttpError, Page};

use crate::dump::PageDump;

#[derive(Debug, thiserror::Error)]
pub enum AuthError {
    #[error(transparent)]
    Http(#[from] HttpError),
    #[error("invalid URL: {0}")]
    Url(#[from] url::ParseError),
    #[error("a new login with 2FA is required")]
    LoginRequired,
    #[error("Windesheim rejected the username or password: {0}")]
    WrongPassword(String),
    #[error("the 2FA step was denied or failed: {0}")]
    MfaDenied(String),
    #[error("2FA was not completed within {0} seconds")]
    MfaTimeout(u64),
    #[error("Windesheim asked for a verification code, but none was entered")]
    CodeUnavailable,
    #[error("Microsoft login error: {0}")]
    Entra(String),
    #[error("token request failed: {0}")]
    Token(String),
    #[error("the login page changed unexpectedly at {url}: {detail}{}", saved_note(.dump))]
    SiteChanged {
        url: String,
        detail: String,
        /// The redacted page, written to the debug dir by the session layer.
        dump: Option<Box<PageDump>>,
    },
}

fn saved_note(dump: &Option<Box<PageDump>>) -> String {
    match dump.as_ref().and_then(|d| d.saved_to.as_ref()) {
        Some(path) => format!(" (redacted page saved to {})", path.display()),
        None => String::new(),
    }
}

/// `SiteChanged` for `page`, carrying a redacted copy of it.
pub fn site_changed(page: &Page, detail: impl Into<String>) -> AuthError {
    AuthError::SiteChanged {
        url: safe_url(&page.url),
        detail: detail.into(),
        dump: Some(Box::new(PageDump::capture(page))),
    }
}

impl From<reqwest::Error> for AuthError {
    fn from(e: reqwest::Error) -> Self {
        Self::Http(HttpError::from(e))
    }
}

/// scheme://host[:port]/path, without query or fragment (those can carry SAML payloads).
pub fn safe_url(url: &url::Url) -> String {
    wh_http::safe_url(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_url_strips_query_and_fragment() {
        let u: url::Url = "https://sts.example.nl:444/adfs/ls/?SAMLRequest=X&a=b#frag"
            .parse()
            .unwrap();
        assert_eq!(safe_url(&u), "https://sts.example.nl:444/adfs/ls/");
    }

    fn page() -> Page {
        Page {
            url: "https://sts.example.nl/adfs/ls/?SAMLRequest=X"
                .parse()
                .unwrap(),
            status: 200,
            body: r#"<input name="Context" value="SECRET-CTX">"#.into(),
        }
    }

    #[test]
    fn site_changed_display_has_no_query_and_no_page() {
        let e = site_changed(&page(), "d");
        let text = format!("{e} {e:?}");
        assert!(!text.contains("SAMLRequest"), "{text}");
        assert!(!text.contains("SECRET"), "{text}");
        assert_eq!(
            e.to_string(),
            "the login page changed unexpectedly at https://sts.example.nl/adfs/ls/: d"
        );
    }

    #[test]
    fn site_changed_display_names_the_saved_dump() {
        let AuthError::SiteChanged { url, detail, dump } = site_changed(&page(), "d") else {
            unreachable!()
        };
        let mut dump = dump.unwrap();
        dump.saved_to = Some("/state/debug/login-1.html".into());
        let e = AuthError::SiteChanged {
            url,
            detail,
            dump: Some(dump),
        };
        assert!(
            e.to_string()
                .ends_with(": d (redacted page saved to /state/debug/login-1.html)"),
            "{e}"
        );
    }
}
```


Register the module and use `site_changed` everywhere a `SiteChanged` was built by hand:

```bash
git apply --ignore-whitespace <<'PATCH'
diff --git a/crates/wh-auth/src/adfs.rs b/crates/wh-auth/src/adfs.rs
index c1ff6d1..f0a8d8d 100644
--- a/crates/wh-auth/src/adfs.rs
+++ b/crates/wh-auth/src/adfs.rs
@@ -7,7 +7,7 @@ use std::time::{Duration, Instant};
 use wh_http::{Form, Http, Page};
 
 use crate::adfs_page::{AdfsPage, classify, mfa_complete};
-use crate::error::AuthError;
+use crate::error::{AuthError, site_changed};
 
 const MAX_STEPS: usize = 200;
 
@@ -140,12 +140,11 @@ pub async fn complete<H: MfaHandler>(
                 last_was_credentials = false;
                 if after_completion {
                     // one completion submit per MFA round; resubmitting would loop without pause
-                    return Err(AuthError::SiteChanged {
-                        url: crate::error::safe_url(&page.url),
-                        detail: "ADFS showed the 2FA number page again after the approved \
-                                 sign-in was submitted"
-                            .into(),
-                    });
+                    return Err(site_changed(
+                        &page,
+                        "ADFS showed the 2FA number page again after the approved sign-in \
+                         was submitted",
+                    ));
                 }
                 let mut base = from_poll
                     .then(|| mfa_form.take())
@@ -215,17 +214,14 @@ pub async fn complete<H: MfaHandler>(
                 });
             }
             AdfsPage::Unknown => {
-                return Err(AuthError::SiteChanged {
-                    url: crate::error::safe_url(&page.url),
-                    detail: "unrecognised ADFS page".into(),
-                });
+                return Err(site_changed(&page, "unrecognised ADFS page"));
             }
         }
     }
-    Err(AuthError::SiteChanged {
-        url: crate::error::safe_url(&page.url),
-        detail: format!("ADFS did not finish after {MAX_STEPS} steps"),
-    })
+    Err(site_changed(
+        &page,
+        format!("ADFS did not finish after {MAX_STEPS} steps"),
+    ))
 }
 
 /// Set this environment variable to print one line per login step to stderr.
diff --git a/crates/wh-auth/src/entra.rs b/crates/wh-auth/src/entra.rs
index ba419ba..0cfcebe 100644
--- a/crates/wh-auth/src/entra.rs
+++ b/crates/wh-auth/src/entra.rs
@@ -11,7 +11,7 @@ use wh_http::{Http, Page, find_autopost, parse_forms};
 
 use crate::adfs::{self, MfaHandler, Mode};
 use crate::endpoints::{Endpoints, EntraClient, is_adfs};
-use crate::error::AuthError;
+use crate::error::{AuthError, site_changed};
 
 const MAX_STEPS: usize = 15;
 
@@ -170,10 +170,10 @@ pub async fn authorize<H: MfaHandler>(
                 ],
                 _ if matches!(mode, Mode::Silent) => return Err(AuthError::LoginRequired),
                 _ => {
-                    return Err(AuthError::SiteChanged {
-                        url: crate::error::safe_url(&page.url),
-                        detail: format!("unexpected Microsoft page {pgid}"),
-                    });
+                    return Err(site_changed(
+                        &page,
+                        format!("unexpected Microsoft page {pgid}"),
+                    ));
                 }
             };
             fields.push(("ctx".into(), cfg.ctx.unwrap_or_default()));
@@ -187,15 +187,9 @@ pub async fn authorize<H: MfaHandler>(
             page = http.follow_autoposts(page).await?;
             continue;
         }
-        return Err(AuthError::SiteChanged {
-            url: crate::error::safe_url(&page.url),
-            detail: "unrecognised Microsoft login page".into(),
-        });
+        return Err(site_changed(&page, "unrecognised Microsoft login page"));
     }
-    Err(AuthError::SiteChanged {
-        url: crate::error::safe_url(&page.url),
-        detail: "Microsoft login did not finish".into(),
-    })
+    Err(site_changed(&page, "Microsoft login did not finish"))
 }
 
 pub async fn refresh(
diff --git a/crates/wh-auth/src/lib.rs b/crates/wh-auth/src/lib.rs
index ee14bbb..2c60d49 100644
--- a/crates/wh-auth/src/lib.rs
+++ b/crates/wh-auth/src/lib.rs
@@ -3,6 +3,7 @@
 
 pub mod adfs;
 pub mod adfs_page;
+pub mod dump;
 pub mod endpoints;
 pub mod entra;
 pub mod error;
@@ -10,6 +11,7 @@ pub mod sites;
 
 pub use adfs::{AdfsOptions, Credentials, MfaHandler, Mode, NoInteraction};
 pub use adfs_page::{AdfsPage, classify, mfa_complete};
+pub use dump::PageDump;
 pub use endpoints::{Endpoints, EntraClient, is_adfs};
 pub use entra::TokenSet;
 pub use error::AuthError;
diff --git a/crates/wh-auth/src/sites.rs b/crates/wh-auth/src/sites.rs
index 62aeb56..f620c96 100644
--- a/crates/wh-auth/src/sites.rs
+++ b/crates/wh-auth/src/sites.rs
@@ -5,19 +5,12 @@ use wh_http::{Http, Page};
 
 use crate::adfs::{self, MfaHandler, Mode};
 use crate::endpoints::{Endpoints, is_adfs};
-use crate::error::AuthError;
+use crate::error::{AuthError, site_changed};
 
 pub fn same_site(a: &Url, b: &Url) -> bool {
     a.host_str() == b.host_str() && a.port_or_known_default() == b.port_or_known_default()
 }
 
-fn site_changed(page: &Page, detail: &str) -> AuthError {
-    AuthError::SiteChanged {
-        url: crate::error::safe_url(&page.url),
-        detail: detail.into(),
-    }
-}
-
 /// Follow SSO hand-offs; when ADFS shows a page, let [`adfs::complete`] handle it.
 pub async fn through_idp<H: MfaHandler>(
     http: &Http,
PATCH
```


- [ ] **Step 5: Save dumps in the session layer**

`crates/wh-session/src/debug.rs`:

```rust
//! Redacted dumps of unrecognised login pages in `<state_dir>/debug/` (spec §7).

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use wh_auth::{AuthError, PageDump};

use crate::store::{create_private_dir, write_private};

/// How many dumps are kept; older ones are removed.
pub const KEEP_DUMPS: usize = 20;

pub fn debug_dir(state_dir: &Path) -> PathBuf {
    state_dir.join("debug")
}

/// Write `dump` (already redacted) to `<state_dir>/debug/login-<millis>-<n>.html`, owner-only, and
/// remove all but the newest [`KEEP_DUMPS`] dumps.
pub fn save_dump(state_dir: &Path, dump: &PageDump, detail: &str) -> std::io::Result<PathBuf> {
    let dir = debug_dir(state_dir);
    create_private_dir(&dir)?;
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    // zero-padded, so names sort by age
    let mut n = 0u32;
    let mut path = dir.join(format!("login-{millis:013}-{n:03}.html"));
    while path.exists() {
        n += 1;
        path = dir.join(format!("login-{millis:013}-{n:03}.html"));
    }
    let header = format!(
        "<!-- windesheim-mcp debug dump, secrets redacted\n     url: {}\n     status: {}\n     detail: {} -->\n",
        dump.url,
        dump.status,
        detail.replace("--", "- -"),
    );
    write_private(&path, format!("{header}{}", dump.html).as_bytes())?;
    prune(&dir)?;
    Ok(path)
}

fn prune(dir: &Path) -> std::io::Result<()> {
    let mut dumps: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("login-") && n.ends_with(".html"))
        })
        .collect();
    dumps.sort();
    let excess = dumps.len().saturating_sub(KEEP_DUMPS);
    for old in &dumps[..excess] {
        std::fs::remove_file(old)?;
    }
    Ok(())
}

/// For a `SiteChanged` error that carries a page: save it and record where, so the error message
/// names the file. Other errors pass through. A failed write only loses the dump.
pub fn save_error_dump(state_dir: &Path, err: AuthError) -> AuthError {
    match err {
        AuthError::SiteChanged {
            url,
            detail,
            dump: Some(mut dump),
        } if dump.saved_to.is_none() => {
            dump.saved_to = save_dump(state_dir, &dump, &detail).ok();
            AuthError::SiteChanged {
                url,
                detail,
                dump: Some(dump),
            }
        }
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dump(html: &str) -> PageDump {
        PageDump {
            url: "https://sts.example/adfs/ls/".into(),
            status: 200,
            html: html.into(),
            saved_to: None,
        }
    }

    #[test]
    fn writes_a_private_file_with_a_header() {
        let dir = tempfile::tempdir().unwrap();
        let path = save_dump(dir.path(), &dump("<p>page</p>"), "unrecognised ADFS page").unwrap();
        assert!(path.starts_with(dir.path().join("debug")));
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("<!-- windesheim-mcp debug dump, secrets redacted"));
        assert!(text.contains("url: https://sts.example/adfs/ls/"));
        assert!(text.contains("detail: unrecognised ADFS page -->"));
        assert!(text.ends_with("<p>page</p>"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&path), 0o600);
            assert_eq!(mode(&dir.path().join("debug")), 0o700);
        }
    }

    #[test]
    fn keeps_only_the_newest_dumps() {
        let dir = tempfile::tempdir().unwrap();
        let mut paths = Vec::new();
        for i in 0..KEEP_DUMPS + 3 {
            paths.push(save_dump(dir.path(), &dump(&format!("{i}")), "d").unwrap());
        }
        let left = std::fs::read_dir(debug_dir(dir.path())).unwrap().count();
        assert_eq!(left, KEEP_DUMPS);
        assert!(!paths[0].exists());
        assert!(paths.last().unwrap().exists());
    }

    #[test]
    fn error_dump_is_saved_once_and_named_in_the_message() {
        let dir = tempfile::tempdir().unwrap();
        let err = AuthError::SiteChanged {
            url: "https://sts.example/adfs/ls/".into(),
            detail: "unrecognised ADFS page".into(),
            dump: Some(Box::new(dump("<p>x</p>"))),
        };
        let err = save_error_dump(dir.path(), err);
        let AuthError::SiteChanged { dump: Some(d), .. } = &err else {
            panic!("{err:?}")
        };
        let path = d.saved_to.clone().unwrap();
        assert!(path.exists());
        assert!(
            err.to_string().contains(&path.display().to_string()),
            "{err}"
        );
        // a second pass does not write another file
        let _ = save_error_dump(dir.path(), err);
        assert_eq!(std::fs::read_dir(debug_dir(dir.path())).unwrap().count(), 1);
        // other errors pass through untouched
        assert!(matches!(
            save_error_dump(dir.path(), AuthError::LoginRequired),
            AuthError::LoginRequired
        ));
    }
}
```


```bash
git apply --ignore-whitespace <<'PATCH'
diff --git a/crates/wh-session/src/lib.rs b/crates/wh-session/src/lib.rs
index df2772d..992dbe8 100644
--- a/crates/wh-session/src/lib.rs
+++ b/crates/wh-session/src/lib.rs
@@ -1,5 +1,6 @@
 //! Credentials, the encrypted shared session, and the re-authentication ladder (spec §6).
 
+pub mod debug;
 pub mod error;
 pub mod manager;
 pub mod paths;
diff --git a/crates/wh-session/src/manager.rs b/crates/wh-session/src/manager.rs
index 5a25569..b919d68 100644
--- a/crates/wh-session/src/manager.rs
+++ b/crates/wh-session/src/manager.rs
@@ -1,6 +1,6 @@
 //! The re-auth ladder (spec §6.3): current session → silent ADFS SSO → silent Entra → LoginRequired.
 
-use std::path::Path;
+use std::path::{Path, PathBuf};
 use std::sync::atomic::{AtomicBool, Ordering};
 use std::time::Duration;
 
@@ -103,6 +103,7 @@ impl std::fmt::Display for KeyStorage {
 
 pub struct SessionManager<S: SecretStore> {
     secrets: S,
+    state_dir: PathBuf,
     file: SessionFile,
     key_file: KeyFile,
     /// Set once `key()` had to fall back to the key file.
@@ -146,6 +147,7 @@ impl<S: SecretStore> SessionManager<S> {
     pub fn new(secrets: S, state_dir: &Path, ep: Endpoints, account: String) -> Self {
         Self {
             secrets,
+            state_dir: state_dir.to_path_buf(),
             file: SessionFile::new(state_dir),
             key_file: KeyFile::new(state_dir),
             key_file_used: AtomicBool::new(false),
@@ -166,6 +168,11 @@ impl<S: SecretStore> SessionManager<S> {
         }
     }
 
+    /// Save the redacted page of a `SiteChanged` error to the debug dir (see [`crate::debug`]).
+    fn dumped(&self, e: AuthError) -> AuthError {
+        crate::debug::save_error_dump(&self.state_dir, e)
+    }
+
     pub fn account(&self) -> &str {
         &self.account
     }
@@ -253,7 +260,8 @@ impl<S: SecretStore> SessionManager<S> {
                 opts,
             },
         )
-        .await;
+        .await
+        .map_err(|e| self.dumped(e));
         if ans.is_ok() {
             open.data.logged_in_at = Some(now());
         }
@@ -262,9 +270,12 @@ impl<S: SecretStore> SessionManager<S> {
         ans?;
 
         let silent = Mode::<NoInteraction>::Silent;
-        let bs = login_brightspace(&open.http, &self.ep, &silent).await;
-        let mijn =
-            entra::authorize(&open.http, &self.ep, &self.ep.mijn, &self.account, &silent).await;
+        let bs = login_brightspace(&open.http, &self.ep, &silent)
+            .await
+            .map_err(|e| self.dumped(e));
+        let mijn = entra::authorize(&open.http, &self.ep, &self.ep.mijn, &self.account, &silent)
+            .await
+            .map_err(|e| self.dumped(e));
         let mijn_state = match mijn {
             Ok(token) => {
                 open.data.mijn_token = Some(token);
@@ -298,17 +309,20 @@ impl<S: SecretStore> SessionManager<S> {
                 Ok(true) => Ok(()),
                 Ok(false) => login_ans(&open.http, &self.ep, &silent)
                     .await
-                    .map_err(login_required),
+                    .map_err(|e| login_required(self.dumped(e))),
                 Err(e) => Err(e),
             },
             Source::Brightspace => match self.probe_brightspace(&open.http).await {
                 Ok(true) => Ok(()),
                 Ok(false) => login_brightspace(&open.http, &self.ep, &silent)
                     .await
-                    .map_err(login_required),
+                    .map_err(|e| login_required(self.dumped(e))),
                 Err(e) => Err(e),
             },
-            Source::Mijn => self.ensure_mijn(&mut open).await.map_err(login_required),
+            Source::Mijn => self
+                .ensure_mijn(&mut open)
+                .await
+                .map_err(|e| login_required(self.dumped(e))),
         };
         // rotated cookies are kept whatever happened above
         self.persist(&mut open)?;
PATCH
```


- [ ] **Step 6: Run the tests**

Run: `cargo test --workspace`
Expected: all pass — wh-auth unit 18, `adfs` 17, `entra` 6, `sites` 4; wh-http 10 + 3; wh-session unit 18, `manager` 16; windesheim-mcp 5.

- [ ] **Step 7: Lint and commit**

Run: `cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings`
Expected: no warnings.

```bash
git add Cargo.toml Cargo.lock crates/wh-auth crates/wh-session
git commit -m "feat(wh-auth, wh-session): save redacted dumps of unrecognised login pages

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 2: Every ADFS 2FA variant

Covers 2FA research §7 rows 1–9 and 11 (row 10, the legacy on-prem MFA Server, is YAGNI): push with number (exists), push without number, phone call, verification code (app, hardware token, SMS: one code page, every form field posted plus the code by its input name), unregistered account, other ADFS error pages, SURFsecureID (`ADFS.SCSA` only offered, `ADFS.SCSA` adapter form, or hand-off to the `sa-gw.surfconext.nl` second-factor-only gateway), and denial while polling (`#errorText`, or ADFS falling back to the method choice). Control flow uses ids and field names. Page text is only reported, except where the real pages' own script also decides by text: the "not registered" markers in `#errorMessage` (English/Dutch strings copied from the real fixtures' script) and call-vs-app wording for the prompt label (same polling either way).

The handler trait changes: `on_number(&str)` becomes `on_prompt(&MfaPrompt)`, `ask_code()` becomes `ask_code(Option<&str>)` (the page's instructions, or the error after a wrong code). Every implementor is updated in this task (test `Recorder`s, `SlowHandler`, the manager test `Rec`, `TerminalMfa`).

**Files:**
- Replace: `crates/wh-auth/src/adfs_page.rs`, `crates/wh-auth/src/adfs.rs`, `crates/windesheim-mcp/src/terminal.rs`
- Modify: `crates/wh-auth/src/error.rs`, `crates/wh-auth/src/lib.rs`, `crates/wh-auth/src/sites.rs`, `crates/windesheim-mcp/src/main.rs`
- Create fixtures (synthetic): `adfs_mfa_push_plain.html`, `adfs_mfa_call.html`, `adfs_mfa_sms.html`, `adfs_mfa_not_registered.html`, `adfs_error_other.html`, `adfs_method_choice_scsa_only.html`, `surf_sfo_autopost.html`, plus `README.md` in `crates/wh-auth/tests/fixtures/`
- Test: `crates/wh-auth/tests/common/mod.rs`, `crates/wh-auth/tests/adfs.rs`, `crates/wh-session/tests/manager.rs`; unit tests in `adfs_page.rs` and `main.rs`

**Interfaces:**
- Consumes: `site_changed`, `PageDump` (Task 1).
- Produces:
  - `pub enum MfaPrompt { Number(String), Approve { instructions: Option<String> }, Call { instructions: Option<String> } }` (`Debug, Clone, PartialEq, Eq`), re-exported as `wh_auth::MfaPrompt`
  - `pub trait MfaHandler: Send + Sync { fn on_prompt(&self, prompt: &MfaPrompt); fn ask_code(&self, instructions: Option<&str>) -> impl Future<Output = Option<String>> + Send; }`
  - `AdfsPage::{Credentials(Form), MethodChoice(Form), MfaWait { prompt: MfaPrompt, form: Form }, MfaCode { form: Form, field: String, error: Option<String>, instructions: Option<String> }, NotRegistered(String), ServerError(String), Error(String), SurfSecureId, Done, Unknown}` (`MfaNumber` is gone: it is `MfaWait { prompt: MfaPrompt::Number(..), .. }`)
  - `wh_auth::adfs_page::{AZURE_MFA, SURF_SECURE_ID, auth_options(html) -> Vec<String>, instructions(html) -> Option<String>}`
  - `wh_auth::adfs::{SECURITY_INFO_URL, is_surf_secure_id(&Url) -> bool, unsupported_surf_secure_id() -> AuthError}`
  - New `AuthError` variants: `MfaNotRegistered(String)`, `UnsupportedSecondFactor { method: String, hint: String }`, `AdfsError(String)`
  - Fixed behaviour: an empty code is never submitted (`CodeUnavailable`); after a 2FA step was shown, the method-choice page means `MfaDenied` (no second push).

- [ ] **Step 1: Add the synthetic fixtures**

`crates/wh-auth/tests/fixtures/adfs_mfa_push_plain.html`:

```html
<!DOCTYPE html>
<!-- SYNTHETIC fixture (see README.md): Azure MFA push without number matching (2FA research §3 B). -->
<html lang="nl-NL"><body>
<div id="authArea" class="groupMargin">
<div id="loginArea">
<form method="post" id="loginForm" autocomplete="off">
  <input id="authMethod" type="hidden" name="AuthMethod" value="AzureMfaAuthentication" />
  <input id="context" type="hidden" name="Context" value="CTX-PLAIN" />
  <input type="hidden" name="complete" id="complete" value="False" />
  <input type="hidden" name="__EVENTTARGET" id="__EVENTTARGET" value="" />
  <div id="instructionsDiv" class="smallTopSpacing" role="status" aria-live="polite">
    <p id="instructions"></p>
  </div>
  <div id="linksDiv" class="largeTopSpacing smallBottomSpacing">
    <a id="differentVerificationOption" class="actionLink" href="#" onclick="__doPostBack('differentVerificationOption'); return false;">Een andere verificatieoptie gebruiken</a>
  </div>
</form>
<script type="text/javascript">
//<![CDATA[
function start() {
    delayPopulate('instructions', "Open uw Microsoft Authenticator-app en keur de aanmelding goed.");
    autoSubmit();
}
window.onload = start;
//]]>
</script>
</div>
</div>
</body></html>
```


`crates/wh-auth/tests/fixtures/adfs_mfa_call.html`:

```html
<!DOCTYPE html>
<!-- SYNTHETIC fixture (see README.md): Azure MFA phone call, polled like a push (2FA research §3 E). -->
<html lang="nl-NL"><body>
<div id="authArea" class="groupMargin">
<div id="loginArea">
<form method="post" id="loginForm" autocomplete="off">
  <input id="authMethod" type="hidden" name="AuthMethod" value="AzureMfaAuthentication" />
  <input id="context" type="hidden" name="Context" value="CTX-CALL" />
  <input type="hidden" name="complete" id="complete" value="False" />
  <input type="hidden" name="__EVENTTARGET" id="__EVENTTARGET" value="" />
  <div id="instructionsDiv" class="smallTopSpacing" role="status" aria-live="polite">
    <p id="instructions">We bellen uw telefoon. Neem op en druk op # om de aanmelding te bevestigen.</p>
  </div>
</form>
</div>
</div>
</body></html>
```


`crates/wh-auth/tests/fixtures/adfs_mfa_sms.html`:

```html
<!DOCTYPE html>
<!-- SYNTHETIC fixture (see README.md): Azure MFA code page for an SMS code (2FA research §3 C/D). -->
<html lang="nl-NL"><body>
<div id="authArea" class="groupMargin">
<div id="loginArea">
<form method="post" id="loginForm" autocomplete="off">
  <input id="authMethod" type="hidden" name="AuthMethod" value="AzureMfaAuthentication" />
  <input id="context" type="hidden" name="Context" value="CTX-SMS" />
  <input type="hidden" name="complete" id="complete" value="False" />
  <input type="hidden" name="__EVENTTARGET" id="__EVENTTARGET" value="" />
  <p id="instructions">We hebben een sms-bericht met een verificatiecode naar uw telefoon gestuurd.</p>
  <input id="verificationCodeInput" name="VerificationCode" type="text" value="" placeholder="Code" />
  <span id="errorText"></span>
  <input id="signInButton" type="submit" value="Aanmelden" />
</form>
</div>
</div>
</body></html>
```


`crates/wh-auth/tests/fixtures/adfs_mfa_not_registered.html`:

```html
<!DOCTYPE html>
<!-- SYNTHETIC fixture (see README.md): ADFS error page for an account without a registered 2FA
     method (2FA research §3 G; the Dutch text is the marker the real pages' script checks). -->
<html lang="nl-NL"><body>
<div id="authArea" class="groupMargin">
<div id="errorArea">
  <div id="openingMessage" class="groupMargin bigText">Er is een fout opgetreden</div>
  <div id="errorMessage" class="groupMargin">De geselecteerde verificatiemethode is niet beschikbaar voor 's1234567@student.windesheim.nl'. Kies een andere verificatiemethode of neem contact op met de beheerder.</div>
</div>
</div>
</body></html>
```


`crates/wh-auth/tests/fixtures/adfs_error_other.html`:

```html
<!DOCTYPE html>
<!-- SYNTHETIC fixture (see README.md): generic ADFS error page (2FA research §7 row 9). -->
<html lang="nl-NL"><body>
<div id="authArea" class="groupMargin">
<div id="errorArea">
  <div id="openingMessage" class="groupMargin bigText">Er is een fout opgetreden</div>
  <div id="errorMessage" class="groupMargin">Er is een fout opgetreden. Neem contact op met de beheerder voor meer informatie.</div>
  <div id="activityId">Activiteits-id: 00000000-0000-0000-0000-000000000000</div>
</div>
</div>
</body></html>
```


`crates/wh-auth/tests/fixtures/adfs_method_choice_scsa_only.html`:

```html
<!DOCTYPE html>
<!-- SYNTHETIC fixture (see README.md): method choice that only offers SURFsecureID (ADFS.SCSA),
     as for an employee account (2FA research §4). -->
<html lang="nl-NL"><body>
<div id="authOptions">
  <form id="options" method="post" action="__BASE__/adfs/ls/?SAMLRequest=REQ">
    <input id="optionSelection" type="hidden" name="AuthMethod" />
    <input id="userNameInputOptionsHolder" name="UserName" value="p1234567@windesheim.nl" type="hidden"/>
    <div id='authOptionLinks' class='groupMargin'><a class="actionLink" href="#" id="ADFS.SCSA" role="button" onclick="SelectOption('ADFS.SCSA'); return false;">SURFNet Tweede Factor Authenticatie</a></div>
  </form>
</div>
</body></html>
```


`crates/wh-auth/tests/fixtures/surf_sfo_autopost.html`:

```html
<!-- SYNTHETIC fixture (see README.md): ADFS hands the second factor to the SURFsecureID gateway
     (second-factor-only endpoint, 2FA research §4). -->
<html><head><title>Working...</title></head><body><form method="POST" name="hiddenform" action="__BASE__/second-factor-only/single-sign-on"><input type="hidden" name="SAMLRequest" value="U0FNTFJFUQ==" /><noscript><input type="submit" value="Submit" /></noscript></form></body></html>
```


`crates/wh-auth/tests/fixtures/README.md` (lists real and synthetic fixtures):

```markdown
# Login page fixtures

Tests replace `https://sts.windesheim.nl:443` and `__BASE__` with the mock server URI.

## Real (captured 2026-12-01, anonymised)

| File | Page |
|---|---|
| `adfs_login.html` | ADFS username/password form |
| `adfs_method_choice.html` | ADFS method choice (`form#options`: Azure MFA, SURFsecureID) |
| `adfs_mfa_number.html` | Azure MFA number matching (`#validEntropyNumber` = 79) |

## Synthetic (minimal HTML with the ids and names of the real pages)

Written from the spike notes and `.superpowers/sdd/2fa-research.md`; not captured from a live
login. Replace a synthetic file with an anonymised capture when that variant is seen live.

| File | Variant | Source |
|---|---|---|
| `adfs_mfa_code.html`, `adfs_mfa_code_error.html` | verification code, wrong code | PR #1 ids |
| `adfs_wrong_password.html` | `#errorText` after the password | spike |
| `autopost_saml.html`, `entra_wsfed.html`, `entra_code_formpost.html` | SSO auto-posts | spike |
| `bs_lelogin.html` | Brightspace JS redirect | spike |
| `entra_cmsi.html`, `entra_kmsi.html`, `entra_signin.html`, `entra_error.html` | Entra `$Config` pages | spike |
| `adfs_mfa_push_plain.html` | push without number (instructions filled by script) | research §3 B |
| `adfs_mfa_call.html` | phone call | research §3 E |
| `adfs_mfa_sms.html` | SMS code (code page with hidden fields) | research §3 C/D |
| `adfs_mfa_not_registered.html` | no 2FA method registered (`#errorMessage`) | research §3 G; marker text from the real pages' script |
| `adfs_error_other.html` | other ADFS error page | research §7 row 9 |
| `adfs_method_choice_scsa_only.html` | only SURFsecureID offered | research §4 |
| `surf_sfo_autopost.html` | hand-off to the SURFsecureID gateway | research §4 |
```


- [ ] **Step 2: Write the failing tests** — the test handlers move to the new trait, existing assertions use `MfaPrompt`, and the new flow tests are appended:

```bash
git apply --ignore-whitespace <<'PATCH'
diff --git a/crates/wh-auth/tests/adfs.rs b/crates/wh-auth/tests/adfs.rs
index b0898f9..929e24d 100644
--- a/crates/wh-auth/tests/adfs.rs
+++ b/crates/wh-auth/tests/adfs.rs
@@ -83,7 +83,10 @@ async fn number_matching_login_polls_until_approved() {
     .await
     .unwrap();
     assert_eq!(page.url.path(), "/surf/consume");
-    assert_eq!(*rec.numbers.lock().unwrap(), vec!["79".to_string()]);
+    assert_eq!(
+        *rec.prompts.lock().unwrap(),
+        vec![wh_auth::MfaPrompt::Number("79".into())]
+    );
 }
 
 #[tokio::test]
@@ -244,9 +247,9 @@ async fn silent_mode_follows_sso_handoff() {
 struct SlowHandler;
 
 impl wh_auth::adfs::MfaHandler for SlowHandler {
-    fn on_number(&self, _number: &str) {}
+    fn on_prompt(&self, _prompt: &wh_auth::MfaPrompt) {}
 
-    async fn ask_code(&self) -> Option<String> {
+    async fn ask_code(&self, _instructions: Option<&str>) -> Option<String> {
         tokio::time::sleep(std::time::Duration::from_secs(10)).await;
         None
     }
@@ -508,7 +511,7 @@ async fn complete_true_submits_the_original_form_with_the_new_context_once() {
         "{submit}"
     );
     assert!(submit.contains("__EVENTTARGET="), "{submit}");
-    assert_eq!(*rec.numbers.lock().unwrap(), vec!["79".to_string()]);
+    assert_eq!(rec.numbers(), vec!["79".to_string()]);
 }
 
 #[tokio::test]
@@ -547,10 +550,7 @@ async fn changed_number_is_announced_again() {
     )
     .await
     .unwrap();
-    assert_eq!(
-        *rec.numbers.lock().unwrap(),
-        vec!["79".to_string(), "12".to_string()]
-    );
+    assert_eq!(rec.numbers(), vec!["79".to_string(), "12".to_string()]);
 }
 
 /// The number page with an ADFS error message in `#errorText` (e.g. the push was denied).
@@ -691,3 +691,273 @@ async fn unknown_page_is_site_changed_with_a_redacted_dump() {
     assert!(!d.html.contains("SECRET-CTX") && !d.html.contains("s1234567"));
     assert!(d.saved_to.is_none());
 }
+
+/// Password and method choice, then `mfa_page` after the choice.
+async fn mount_after_choice(server: &MockServer, mfa_page: &str) {
+    let base = server.uri();
+    mount_password_and_choice(server).await;
+    Mock::given(method("POST"))
+        .and(path("/adfs/ls/"))
+        .and(body_string_contains("AuthMethod=AzureMfaAuthentication"))
+        .and(body_string_contains("UserName="))
+        .respond_with(html(fixture(mfa_page, &base)))
+        .mount(server)
+        .await;
+    Mock::given(method("POST"))
+        .and(path("/surf/consume"))
+        .respond_with(html("<p>Welkom</p>".into()))
+        .mount(server)
+        .await;
+}
+
+async fn interactive(server: &MockServer, rec: &Recorder) -> Result<wh_http::Page, AuthError> {
+    let http = Http::with_empty_jar().unwrap();
+    let (c, o) = (creds(), fast());
+    let page = start(server, &http).await;
+    complete(
+        &http,
+        page,
+        &Mode::Interactive {
+            creds: &c,
+            handler: rec,
+            opts: &o,
+        },
+    )
+    .await
+}
+
+/// Polls with `context` stay pending `pending` times, then ADFS answers with the SAML hand-off.
+async fn mount_polls(server: &MockServer, page: &str, context: &str, pending: u64) {
+    let base = server.uri();
+    Mock::given(method("POST"))
+        .and(path("/adfs/ls/"))
+        .and(body_string_contains(format!("Context={context}")))
+        .respond_with(html(fixture(page, &base)))
+        .up_to_n_times(pending)
+        .with_priority(1)
+        .mount(server)
+        .await;
+    Mock::given(method("POST"))
+        .and(path("/adfs/ls/"))
+        .and(body_string_contains(format!("Context={context}")))
+        .respond_with(html(fixture("autopost_saml.html", &base)))
+        .with_priority(2)
+        .mount(server)
+        .await;
+}
+
+#[tokio::test]
+async fn plain_push_asks_to_approve_and_polls() {
+    let server = MockServer::start().await;
+    mount_after_choice(&server, "adfs_mfa_push_plain.html").await;
+    mount_polls(&server, "adfs_mfa_push_plain.html", "CTX-PLAIN", 2).await;
+    let rec = Recorder::default();
+    let page = interactive(&server, &rec).await.unwrap();
+    assert_eq!(page.url.path(), "/surf/consume");
+    assert_eq!(
+        *rec.prompts.lock().unwrap(),
+        vec![wh_auth::MfaPrompt::Approve {
+            instructions: Some(
+                "Open uw Microsoft Authenticator-app en keur de aanmelding goed.".into()
+            )
+        }]
+    );
+    let polls = mfa_post_bodies(&server).await;
+    assert_eq!(polls.len(), 3, "{polls:?}");
+    assert!(polls.iter().all(|b| !b.contains("complete=")), "{polls:?}");
+}
+
+#[tokio::test]
+async fn phone_call_is_announced_and_polled() {
+    let server = MockServer::start().await;
+    mount_after_choice(&server, "adfs_mfa_call.html").await;
+    mount_polls(&server, "adfs_mfa_call.html", "CTX-CALL", 1).await;
+    let rec = Recorder::default();
+    interactive(&server, &rec).await.unwrap();
+    let prompts = rec.prompts.lock().unwrap().clone();
+    assert!(
+        matches!(&prompts[..], [wh_auth::MfaPrompt::Call { instructions: Some(t) }] if t.starts_with("We bellen")),
+        "{prompts:?}"
+    );
+}
+
+#[tokio::test]
+async fn sms_code_is_posted_with_every_form_field() {
+    let server = MockServer::start().await;
+    let base = server.uri();
+    mount_after_choice(&server, "adfs_mfa_sms.html").await;
+    Mock::given(method("POST"))
+        .and(path("/adfs/ls/"))
+        .and(body_string_contains("VerificationCode=123456"))
+        .respond_with(html(fixture("autopost_saml.html", &base)))
+        .with_priority(1)
+        .mount(&server)
+        .await;
+    let rec = Recorder::default();
+    *rec.codes.lock().unwrap() = vec!["123 456".into()];
+    let page = interactive(&server, &rec).await.unwrap();
+    assert_eq!(page.url.path(), "/surf/consume");
+    assert_eq!(
+        *rec.asked.lock().unwrap(),
+        vec![Some(
+            "We hebben een sms-bericht met een verificatiecode naar uw telefoon gestuurd.".into()
+        )]
+    );
+    let bodies = mfa_post_bodies(&server).await;
+    assert_eq!(bodies.len(), 1, "{bodies:?}");
+    for field in [
+        "AuthMethod=AzureMfaAuthentication",
+        "Context=CTX-SMS",
+        "complete=False",
+        "__EVENTTARGET=",
+        "VerificationCode=123456",
+    ] {
+        assert!(bodies[0].contains(field), "{field} missing: {}", bodies[0]);
+    }
+}
+
+#[tokio::test]
+async fn wrong_code_passes_the_error_to_the_next_code_request() {
+    let server = MockServer::start().await;
+    let base = server.uri();
+    mount_code_page(&server).await;
+    Mock::given(method("POST"))
+        .and(body_string_contains("VerificationCode=111111"))
+        .respond_with(html(fixture("adfs_mfa_code_error.html", &base)))
+        .mount(&server)
+        .await;
+    Mock::given(method("POST"))
+        .and(body_string_contains("VerificationCode=222222"))
+        .respond_with(html(fixture("autopost_saml.html", &base)))
+        .mount(&server)
+        .await;
+    Mock::given(method("POST"))
+        .and(path("/surf/consume"))
+        .respond_with(html("ok".into()))
+        .mount(&server)
+        .await;
+    let rec = Recorder::default();
+    *rec.codes.lock().unwrap() = vec!["222222".into(), "111111".into()];
+    interactive(&server, &rec).await.unwrap();
+    assert_eq!(
+        *rec.asked.lock().unwrap(),
+        vec![None, Some("De verificatiecode is onjuist.".into())]
+    );
+}
+
+#[tokio::test]
+async fn unregistered_account_is_mfa_not_registered() {
+    let server = MockServer::start().await;
+    mount_after_choice(&server, "adfs_mfa_not_registered.html").await;
+    let err = interactive(&server, &Recorder::default())
+        .await
+        .unwrap_err();
+    assert!(
+        matches!(&err, AuthError::MfaNotRegistered(m) if m.contains("niet beschikbaar")),
+        "{err:?}"
+    );
+    assert!(err.to_string().contains("https://aka.ms/mfasetup"), "{err}");
+}
+
+#[tokio::test]
+async fn other_adfs_error_page_is_reported() {
+    let server = MockServer::start().await;
+    mount_after_choice(&server, "adfs_error_other.html").await;
+    let err = interactive(&server, &Recorder::default())
+        .await
+        .unwrap_err();
+    assert!(
+        matches!(&err, AuthError::AdfsError(m) if m.starts_with("Er is een fout opgetreden.")),
+        "{err:?}"
+    );
+}
+
+#[tokio::test]
+async fn surf_secure_id_only_choice_is_unsupported() {
+    let server = MockServer::start().await;
+    let base = server.uri();
+    Mock::given(method("GET"))
+        .and(path("/adfs/ls/"))
+        .respond_with(html(fixture("adfs_login.html", &base)))
+        .mount(&server)
+        .await;
+    Mock::given(method("POST"))
+        .and(path("/adfs/ls/"))
+        .and(body_string_contains("Password=pw"))
+        .respond_with(html(fixture("adfs_method_choice_scsa_only.html", &base)))
+        .mount(&server)
+        .await;
+    let err = interactive(&server, &Recorder::default())
+        .await
+        .unwrap_err();
+    assert!(
+        matches!(&err, AuthError::UnsupportedSecondFactor { method, .. } if method == "SURFsecureID"),
+        "{err:?}"
+    );
+    // no second factor was requested
+    assert!(mfa_post_bodies(&server).await.is_empty());
+}
+
+#[tokio::test]
+async fn hand_off_to_the_surf_secure_id_gateway_is_unsupported() {
+    let server = MockServer::start().await;
+    let base = server.uri();
+    Mock::given(method("GET"))
+        .and(path("/adfs/ls/"))
+        .respond_with(html(fixture("surf_sfo_autopost.html", &base)))
+        .mount(&server)
+        .await;
+    Mock::given(method("POST"))
+        .and(path("/second-factor-only/single-sign-on"))
+        .respond_with(html("<p>SURFsecureID</p>".into()))
+        .mount(&server)
+        .await;
+    let http = Http::with_empty_jar().unwrap();
+    let err = complete(
+        &http,
+        start(&server, &http).await,
+        &Mode::<NoInteraction>::Silent,
+    )
+    .await
+    .unwrap_err();
+    assert!(
+        matches!(&err, AuthError::UnsupportedSecondFactor { method, .. } if method == "SURFsecureID"),
+        "{err:?}"
+    );
+}
+
+#[tokio::test]
+async fn return_to_the_method_choice_while_polling_is_mfa_denied() {
+    let server = MockServer::start().await;
+    mount_number_page_after_choice(&server).await;
+    let base = server.uri();
+    Mock::given(method("POST"))
+        .and(path("/adfs/ls/"))
+        .and(body_string_contains("Context=CTX-REDACTED"))
+        .respond_with(html(fixture("adfs_method_choice.html", &base)))
+        .with_priority(1)
+        .mount(&server)
+        .await;
+    let rec = Recorder::default();
+    let err = interactive(&server, &rec).await.unwrap_err();
+    assert!(matches!(err, AuthError::MfaDenied(_)), "{err:?}");
+    assert_eq!(rec.numbers(), vec!["79".to_string()]);
+    // denied after one poll: no new push was started by choosing the method again
+    assert_eq!(mfa_post_bodies(&server).await.len(), 1);
+}
+
+#[tokio::test]
+async fn empty_code_is_never_submitted() {
+    let server = MockServer::start().await;
+    mount_code_page(&server).await;
+    let rec = Recorder::default();
+    *rec.codes.lock().unwrap() = vec!["  ".into()];
+    let err = interactive(&server, &rec).await.unwrap_err();
+    assert!(matches!(err, AuthError::CodeUnavailable), "{err:?}");
+    assert!(
+        mfa_post_bodies(&server)
+            .await
+            .iter()
+            .all(|b| !b.contains("VerificationCode")),
+    );
+}
diff --git a/crates/wh-auth/tests/common/mod.rs b/crates/wh-auth/tests/common/mod.rs
index c829c5a..72a4af9 100644
--- a/crates/wh-auth/tests/common/mod.rs
+++ b/crates/wh-auth/tests/common/mod.rs
@@ -3,7 +3,7 @@
 use std::sync::Mutex;
 use std::time::Duration;
 
-use wh_auth::adfs::{AdfsOptions, MfaHandler};
+use wh_auth::adfs::{AdfsOptions, MfaHandler, MfaPrompt};
 use wiremock::ResponseTemplate;
 
 /// Load a fixture and point its absolute URLs at the mock server.
@@ -26,17 +26,38 @@ pub fn redirect(to: &str) -> ResponseTemplate {
 
 #[derive(Default)]
 pub struct Recorder {
-    pub numbers: Mutex<Vec<String>>,
+    pub prompts: Mutex<Vec<MfaPrompt>>,
     /// Codes handed out last-first (`pop`).
     pub codes: Mutex<Vec<String>>,
+    /// The instructions passed with every code request.
+    pub asked: Mutex<Vec<Option<String>>>,
+}
+
+impl Recorder {
+    /// The numbers among the prompts, in order.
+    pub fn numbers(&self) -> Vec<String> {
+        self.prompts
+            .lock()
+            .unwrap()
+            .iter()
+            .filter_map(|p| match p {
+                MfaPrompt::Number(n) => Some(n.clone()),
+                _ => None,
+            })
+            .collect()
+    }
 }
 
 impl MfaHandler for Recorder {
-    fn on_number(&self, number: &str) {
-        self.numbers.lock().unwrap().push(number.to_owned());
+    fn on_prompt(&self, prompt: &MfaPrompt) {
+        self.prompts.lock().unwrap().push(prompt.clone());
     }
 
-    async fn ask_code(&self) -> Option<String> {
+    async fn ask_code(&self, instructions: Option<&str>) -> Option<String> {
+        self.asked
+            .lock()
+            .unwrap()
+            .push(instructions.map(str::to_owned));
         self.codes.lock().unwrap().pop()
     }
 }
diff --git a/crates/wh-session/tests/manager.rs b/crates/wh-session/tests/manager.rs
index 0f8905f..f439bfe 100644
--- a/crates/wh-session/tests/manager.rs
+++ b/crates/wh-session/tests/manager.rs
@@ -1,7 +1,7 @@
 use std::sync::Mutex;
 use std::time::Duration;
 
-use wh_auth::{AdfsOptions, Endpoints, MfaHandler};
+use wh_auth::{AdfsOptions, Endpoints, MfaHandler, MfaPrompt};
 use wh_session::manager::{KeyStorage, SessionManager, Source, SourceState};
 use wh_session::{MemoryStore, SecretStore, SessionError, password_key};
 use wiremock::matchers::{body_string_contains, method, path};
@@ -42,10 +42,12 @@ fn manager(server: &MockServer, dir: &std::path::Path) -> SessionManager<MemoryS
 #[derive(Default)]
 struct Rec(Mutex<Vec<String>>);
 impl MfaHandler for Rec {
-    fn on_number(&self, n: &str) {
-        self.0.lock().unwrap().push(n.into());
+    fn on_prompt(&self, prompt: &MfaPrompt) {
+        if let MfaPrompt::Number(n) = prompt {
+            self.0.lock().unwrap().push(n.clone());
+        }
     }
-    async fn ask_code(&self) -> Option<String> {
+    async fn ask_code(&self, _instructions: Option<&str>) -> Option<String> {
         None
     }
 }
PATCH
```


- [ ] **Step 3: Run them to see them fail**

Run: `cargo test -p wh-auth --test adfs`
Expected: compile errors, e.g. `unresolved import wh_auth::adfs::MfaPrompt`.

- [ ] **Step 4: Classifier** — replace `crates/wh-auth/src/adfs_page.rs` (its unit tests cover every fixture):

`crates/wh-auth/src/adfs_page.rs`:

```rust
//! Recognise which ADFS page we are on (spec §3.1, 2FA research §7). Pure functions, tested on
//! the real fixtures and on synthetic ones for variants not seen live yet. Control flow uses
//! element ids and field names; page text is only reported (and used for the two cases the real
//! pages' own script also decides by text: an unregistered account and a phone call).

use scraper::{Html, Selector};
use wh_http::{Form, find_autopost, parse_forms, text_of};

use crate::adfs::MfaPrompt;

/// `AuthMethod` of the built-in Azure MFA adapter.
pub const AZURE_MFA: &str = "AzureMfaAuthentication";
/// `AuthMethod` of the SURFsecureID adapter (employees).
pub const SURF_SECURE_ID: &str = "ADFS.SCSA";

/// `#errorMessage` texts that mean "no 2FA method registered". The first two are the markers the
/// real ADFS pages' own script looks for (English and Dutch); the third is from Microsoft Learn.
const NOT_REGISTERED: [&str; 3] = [
    "the selected authentication method is not available",
    "de geselecteerde verificatiemethode is niet beschikbaar",
    "select a different sign in option",
];

/// Instruction words that mark a phone call instead of an app notification.
const CALL_WORDS: [&str; 5] = ["call", "bellen", "gebeld", "oproep", "#"];

#[derive(Clone, PartialEq, Eq)]
pub enum AdfsPage {
    /// Username/password form (`form#loginForm` with `Password`).
    Credentials(Form),
    /// Choose the second factor (`form#options`); see [`auth_options`].
    MethodChoice(Form),
    /// Azure MFA waits for the user (number matching, plain push or phone call): poll with
    /// `AuthMethod` + `Context` until `#complete` is `True` (see [`mfa_complete`]), then submit
    /// the first wait page's `form` with the latest Context.
    MfaWait {
        prompt: MfaPrompt,
        form: Form,
    },
    /// Verification code (app, hardware token or SMS); `field` is the input name, `error` the
    /// message after a wrong code, `instructions` the page's own text.
    MfaCode {
        form: Form,
        field: String,
        error: Option<String>,
        instructions: Option<String>,
    },
    /// ADFS error page saying no 2FA method is registered for the account.
    NotRegistered(String),
    /// Any other ADFS error page (`#errorMessage`).
    ServerError(String),
    /// `#errorText` on a form page: wrong password, wrong code or a denied push.
    Error(String),
    /// The SURFsecureID adapter (`ADFS.SCSA`) took over.
    SurfSecureId,
    /// An SSO auto-post form: ADFS is done.
    Done,
    Unknown,
}

/// Variant name plus the prompt / code field / error text; never form field values.
impl std::fmt::Debug for AdfsPage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AdfsPage::Credentials(_) => f.write_str("Credentials"),
            AdfsPage::MethodChoice(_) => f.write_str("MethodChoice"),
            AdfsPage::MfaWait { prompt, .. } => {
                f.debug_struct("MfaWait").field("prompt", prompt).finish()
            }
            AdfsPage::MfaCode {
                field,
                error,
                instructions,
                ..
            } => f
                .debug_struct("MfaCode")
                .field("field", field)
                .field("error", error)
                .field("instructions", instructions)
                .finish(),
            AdfsPage::NotRegistered(msg) => f.debug_tuple("NotRegistered").field(msg).finish(),
            AdfsPage::ServerError(msg) => f.debug_tuple("ServerError").field(msg).finish(),
            AdfsPage::Error(msg) => f.debug_tuple("Error").field(msg).finish(),
            AdfsPage::SurfSecureId => f.write_str("SurfSecureId"),
            AdfsPage::Done => f.write_str("Done"),
            AdfsPage::Unknown => f.write_str("Unknown"),
        }
    }
}

pub fn classify(html: &str) -> AdfsPage {
    if find_autopost(html).is_some() {
        return AdfsPage::Done;
    }
    // ADFS error pages (`#errorArea`) carry the message in `#errorMessage`; form pages never do
    if let Some(msg) = text_of(html, "#errorMessage") {
        let lower = msg.to_lowercase();
        return if NOT_REGISTERED.iter().any(|m| lower.contains(m)) {
            AdfsPage::NotRegistered(msg)
        } else {
            AdfsPage::ServerError(msg)
        };
    }
    let forms = parse_forms(html);
    let by_id = |id: &str| forms.iter().find(|f| f.id.as_deref() == Some(id)).cloned();
    let error = text_of(html, "#errorText");

    if let Some(form) = by_id("loginForm") {
        if form.get("AuthMethod") == Some(SURF_SECURE_ID) {
            return AdfsPage::SurfSecureId;
        }
        if let Some(field) = code_field(html) {
            let instructions = instructions(html)
                .or_else(|| attr_of(html, "#verificationCodeInput", "placeholder"));
            return AdfsPage::MfaCode {
                form,
                field,
                error,
                instructions,
            };
        }
        // an error message wins over a number still on the page (e.g. a denied push)
        if let Some(msg) = error {
            return AdfsPage::Error(msg);
        }
        if let Some(number) = entropy_number(html) {
            return AdfsPage::MfaWait {
                prompt: MfaPrompt::Number(number),
                form,
            };
        }
        if form.has("Password") {
            return AdfsPage::Credentials(form);
        }
        if form.get("AuthMethod") == Some(AZURE_MFA) && form.has("Context") {
            let instructions = instructions(html);
            let call = instructions.as_deref().is_some_and(|text| {
                let lower = text.to_lowercase();
                CALL_WORDS.iter().any(|w| lower.contains(w))
            });
            let prompt = if call {
                MfaPrompt::Call { instructions }
            } else {
                MfaPrompt::Approve { instructions }
            };
            return AdfsPage::MfaWait { prompt, form };
        }
    } else if let Some(msg) = error {
        return AdfsPage::Error(msg);
    }
    match by_id("options") {
        Some(form) => AdfsPage::MethodChoice(form),
        None => AdfsPage::Unknown,
    }
}

/// Whether the wait page reports the 2FA as approved: the value of input `#complete` is `True`
/// (case-insensitive). The page's own script then submits `loginForm`.
pub fn mfa_complete(html: &str) -> bool {
    let doc = Html::parse_document(html);
    let Ok(sel) = Selector::parse("input#complete") else {
        return false;
    };
    doc.select(&sel)
        .next()
        .and_then(|el| el.value().attr("value"))
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("true"))
}

/// The second factors a method-choice page offers: the ids of its option links (as on the real
/// page) and the values of `AuthMethod` radio buttons.
pub fn auth_options(html: &str) -> Vec<String> {
    let doc = Html::parse_document(html);
    let mut out: Vec<String> = Vec::new();
    for css in [
        "#authOptions a[id]",
        "form#options input[name=AuthMethod][type=radio][value]",
    ] {
        let Ok(sel) = Selector::parse(css) else {
            continue;
        };
        for el in doc.select(&sel) {
            let attr = if el.value().name() == "a" {
                "id"
            } else {
                "value"
            };
            if let Some(v) = el.value().attr(attr).filter(|v| !v.is_empty())
                && !out.iter().any(|o| o == v)
            {
                out.push(v.to_owned());
            }
        }
    }
    out
}

/// The instruction text: `#instructions`, or the text the real pages' script puts there
/// (`delayPopulate('instructions', "...")`).
pub fn instructions(html: &str) -> Option<String> {
    text_of(html, "#instructions").or_else(|| scripted_instructions(html))
}

fn scripted_instructions(html: &str) -> Option<String> {
    const CALL: &str = "populate('instructions',";
    // ASCII lowercasing keeps byte offsets, so `at` is valid in `html`
    let at = html.to_ascii_lowercase().find(&CALL.to_ascii_lowercase())? + CALL.len();
    let rest = html[at..].trim_start();
    let quote = rest.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    let mut text = String::new();
    let mut escaped = false;
    for ch in rest[1..].chars() {
        if escaped {
            text.push(ch);
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == quote {
            let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
            return (!text.is_empty()).then_some(text);
        } else {
            text.push(ch);
        }
    }
    None
}

/// The number-matching number (`#validEntropyNumber`, 1–3 digits).
fn entropy_number(html: &str) -> Option<String> {
    text_of(html, "#validEntropyNumber")
        .or_else(|| text_of(html, "#validationEntropyNumber"))
        .filter(|n| (1..=3).contains(&n.len()) && n.chars().all(|c| c.is_ascii_digit()))
}

/// Name of the code input: `#verificationCodeInput`, else any input whose name contains
/// `verificationcode` or `oathcode` (as saml2aws matches it).
fn code_field(html: &str) -> Option<String> {
    let doc = Html::parse_document(html);
    let by_id = Selector::parse("#verificationCodeInput").ok()?;
    if let Some(el) = doc.select(&by_id).next() {
        return Some(
            el.value()
                .attr("name")
                .unwrap_or("VerificationCode")
                .to_owned(),
        );
    }
    let named = Selector::parse("input[name]").ok()?;
    doc.select(&named)
        .filter_map(|el| el.value().attr("name"))
        .find(|name| {
            let lower = name.to_ascii_lowercase();
            lower.contains("verificationcode") || lower.contains("oathcode")
        })
        .map(str::to_owned)
}

fn attr_of(html: &str, css: &str, attr: &str) -> Option<String> {
    let doc = Html::parse_document(html);
    let sel = Selector::parse(css).ok()?;
    doc.select(&sel)
        .next()
        .and_then(|el| el.value().attr(attr))
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOGIN: &str = include_str!("../tests/fixtures/adfs_login.html");
    const CHOICE: &str = include_str!("../tests/fixtures/adfs_method_choice.html");
    const NUMBER: &str = include_str!("../tests/fixtures/adfs_mfa_number.html");
    const CODE: &str = include_str!("../tests/fixtures/adfs_mfa_code.html");
    const CODE_ERR: &str = include_str!("../tests/fixtures/adfs_mfa_code_error.html");
    const WRONG_PW: &str = include_str!("../tests/fixtures/adfs_wrong_password.html");
    const AUTOPOST: &str = include_str!("../tests/fixtures/autopost_saml.html");
    const PLAIN: &str = include_str!("../tests/fixtures/adfs_mfa_push_plain.html");
    const CALL: &str = include_str!("../tests/fixtures/adfs_mfa_call.html");
    const SMS: &str = include_str!("../tests/fixtures/adfs_mfa_sms.html");
    const NOT_REG: &str = include_str!("../tests/fixtures/adfs_mfa_not_registered.html");
    const SERVER_ERR: &str = include_str!("../tests/fixtures/adfs_error_other.html");
    const SCSA_ONLY: &str = include_str!("../tests/fixtures/adfs_method_choice_scsa_only.html");

    #[test]
    fn debug_shows_no_field_values() {
        let mut form = parse_forms(LOGIN).remove(0);
        form.set("Password", "SECRET-PW");
        let shown = format!("{:?}", AdfsPage::Credentials(form.clone()));
        assert!(!shown.contains("SECRET-PW"), "{shown}");
        assert!(shown.starts_with("Credentials"), "{shown}");

        let number = classify(NUMBER);
        let shown = format!("{number:?}");
        assert!(!shown.contains("CTX-REDACTED"), "{shown}");
        assert!(
            shown.contains("MfaWait") && shown.contains("Number(\"79\")"),
            "{shown}"
        );

        let mut code_form = parse_forms(CODE).remove(0);
        code_form.set("VerificationCode", "SECRET-CODE");
        let code = AdfsPage::MfaCode {
            form: code_form,
            field: "VerificationCode".into(),
            error: Some("wrong code".into()),
            instructions: None,
        };
        let shown = format!("{code:?}");
        assert!(!shown.contains("SECRET-CODE"), "{shown}");
        assert!(
            shown.contains("VerificationCode") && shown.contains("wrong code"),
            "{shown}"
        );

        let choice = format!("{:?}", classify(CHOICE));
        assert!(choice.starts_with("MethodChoice"), "{choice}");
        assert_eq!(
            format!("{:?}", AdfsPage::Error("boom".into())),
            "Error(\"boom\")"
        );
        assert_eq!(format!("{:?}", AdfsPage::Done), "Done");
        assert_eq!(format!("{:?}", AdfsPage::Unknown), "Unknown");
        assert_eq!(format!("{:?}", AdfsPage::SurfSecureId), "SurfSecureId");
        assert_eq!(classify(NUMBER), number.clone());
    }

    #[test]
    fn credentials_page() {
        let AdfsPage::Credentials(form) = classify(LOGIN) else {
            panic!("{:?}", classify(LOGIN))
        };
        assert!(form.has("UserName") && form.has("Password"));
        assert_eq!(form.id.as_deref(), Some("loginForm"));
    }

    #[test]
    fn method_choice_page_and_its_options() {
        let AdfsPage::MethodChoice(form) = classify(CHOICE) else {
            panic!("{:?}", classify(CHOICE))
        };
        assert!(form.has("AuthMethod"));
        assert_eq!(auth_options(CHOICE), vec![AZURE_MFA, SURF_SECURE_ID]);
        assert!(matches!(classify(SCSA_ONLY), AdfsPage::MethodChoice(_)));
        assert_eq!(auth_options(SCSA_ONLY), vec![SURF_SECURE_ID]);
        let radios = r#"<form id="options"><input type="radio" name="AuthMethod" value="AzureMfaAuthentication"></form>"#;
        assert_eq!(auth_options(radios), vec![AZURE_MFA]);
    }

    #[test]
    fn mfa_number_page() {
        let AdfsPage::MfaWait { prompt, form } = classify(NUMBER) else {
            panic!("{:?}", classify(NUMBER))
        };
        assert_eq!(prompt, MfaPrompt::Number("79".into()));
        assert_eq!(form.get("Context"), Some("CTX-REDACTED"));
        assert_eq!(form.get("AuthMethod"), Some(AZURE_MFA));
    }

    #[test]
    fn instructions_come_from_the_element_or_the_page_script() {
        assert_eq!(
            instructions(NUMBER).as_deref(),
            Some(
                "Open uw Microsoft Authenticator-app en tik op het nummer dat u hieronder ziet om u aan te melden."
            )
        );
        assert_eq!(
            instructions(CALL).as_deref(),
            Some("We bellen uw telefoon. Neem op en druk op # om de aanmelding te bevestigen.")
        );
        assert_eq!(
            scripted_instructions(r#"DelayPopulate('instructions', 'It\'s  here');"#).as_deref(),
            Some("It's here")
        );
        assert_eq!(instructions(LOGIN), None);
    }

    #[test]
    fn plain_push_and_call_pages_wait() {
        let AdfsPage::MfaWait { prompt, form } = classify(PLAIN) else {
            panic!("{:?}", classify(PLAIN))
        };
        assert_eq!(
            prompt,
            MfaPrompt::Approve {
                instructions: Some(
                    "Open uw Microsoft Authenticator-app en keur de aanmelding goed.".into()
                )
            }
        );
        assert_eq!(form.get("Context"), Some("CTX-PLAIN"));
        let AdfsPage::MfaWait { prompt, .. } = classify(CALL) else {
            panic!("{:?}", classify(CALL))
        };
        assert!(
            matches!(prompt, MfaPrompt::Call { instructions: Some(ref t) } if t.starts_with("We bellen"))
        );
    }

    #[test]
    fn number_page_with_error_text_is_error() {
        let html = NUMBER.replace(
            r#"<form method="post" id="loginForm" autocomplete="off">"#,
            r#"<form method="post" id="loginForm" autocomplete="off"><span id="errorText">Je hebt de aanmelding geweigerd.</span>"#,
        );
        assert_ne!(html, NUMBER, "injection point not found");
        assert_eq!(
            classify(&html),
            AdfsPage::Error("Je hebt de aanmelding geweigerd.".into())
        );
        // an empty #errorText is no error
        let empty = NUMBER.replace(
            r#"<form method="post" id="loginForm" autocomplete="off">"#,
            r#"<form method="post" id="loginForm" autocomplete="off"><span id="errorText"> </span>"#,
        );
        assert!(matches!(classify(&empty), AdfsPage::MfaWait { .. }));
    }

    #[test]
    fn mfa_code_pages() {
        assert_eq!(
            classify(CODE),
            AdfsPage::MfaCode {
                form: parse_forms(CODE).remove(0),
                field: "VerificationCode".into(),
                error: None,
                instructions: None,
            }
        );
        let AdfsPage::MfaCode { error, .. } = classify(CODE_ERR) else {
            panic!()
        };
        assert_eq!(error.as_deref(), Some("De verificatiecode is onjuist."));
        let AdfsPage::MfaCode {
            form,
            field,
            instructions,
            ..
        } = classify(SMS)
        else {
            panic!("{:?}", classify(SMS))
        };
        assert_eq!(field, "VerificationCode");
        assert!(
            instructions
                .unwrap()
                .starts_with("We hebben een sms-bericht")
        );
        assert!(form.has("complete") && form.has("__EVENTTARGET") && form.has("Context"));
        // no id, but a code-like field name (saml2aws matches the same way)
        let oath = r#"<form id="loginForm"><input name="AuthMethod" value="x"><input name="OathCode"></form>"#;
        assert!(
            matches!(classify(oath), AdfsPage::MfaCode { ref field, .. } if field == "OathCode")
        );
    }

    #[test]
    fn error_pages() {
        let AdfsPage::NotRegistered(msg) = classify(NOT_REG) else {
            panic!("{:?}", classify(NOT_REG))
        };
        assert!(msg.contains("niet beschikbaar"), "{msg}");
        let AdfsPage::ServerError(msg) = classify(SERVER_ERR) else {
            panic!("{:?}", classify(SERVER_ERR))
        };
        assert!(msg.starts_with("Er is een fout opgetreden."), "{msg}");
        // the marker strings in the real pages' script are not an error message
        assert!(matches!(classify(CHOICE), AdfsPage::MethodChoice(_)));
    }

    #[test]
    fn surf_secure_id_adapter() {
        let html = r#"<form id="loginForm"><input name="AuthMethod" value="ADFS.SCSA"><input name="Context" value="c"></form>"#;
        assert_eq!(classify(html), AdfsPage::SurfSecureId);
    }

    #[test]
    fn mfa_complete_flag() {
        assert!(!mfa_complete(NUMBER));
        let done = NUMBER.replace(
            r#"id="complete" value="False""#,
            r#"id="complete" value="True""#,
        );
        assert!(mfa_complete(&done));
        let lower = NUMBER.replace(
            r#"id="complete" value="False""#,
            r#"id="complete" value="true""#,
        );
        assert!(mfa_complete(&lower));
        assert!(!mfa_complete(LOGIN));
        assert!(!mfa_complete(AUTOPOST));
    }

    #[test]
    fn error_done_unknown() {
        let AdfsPage::Error(msg) = classify(WRONG_PW) else {
            panic!("{:?}", classify(WRONG_PW))
        };
        assert!(msg.starts_with("Onjuiste gebruikers-ID"));
        assert_eq!(classify(AUTOPOST), AdfsPage::Done);
        assert_eq!(classify("<html><body>hi</body></html>"), AdfsPage::Unknown);
    }
}
```


- [ ] **Step 5: Login driver** — replace `crates/wh-auth/src/adfs.rs`:

`crates/wh-auth/src/adfs.rs`:

```rust
//! Drive the ADFS login (spec §3.1, 2FA research §3): password → choose Azure MFA → wait for
//! Authenticator / a phone call (poll) or enter a verification code → SSO auto-post.

use std::future::Future;
use std::time::{Duration, Instant};

use url::Url;
use wh_http::{Form, Http, Page};

use crate::adfs_page::{AZURE_MFA, AdfsPage, SURF_SECURE_ID, auth_options, classify, mfa_complete};
use crate::error::{AuthError, site_changed};

const MAX_STEPS: usize = 200;

/// Where users fix a missing or unusable 2FA method.
pub const SECURITY_INFO_URL: &str = "https://mysignins.microsoft.com/security-info";

#[derive(Clone)]
pub struct Credentials {
    pub username: String,
    pub password: String,
}

impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Credentials")
            .field("username", &self.username)
            .field("password", &"<redacted>")
            .finish()
    }
}

/// What the user has to do while the login waits for a second factor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MfaPrompt {
    /// Enter this number in Microsoft Authenticator and approve.
    Number(String),
    /// Approve the sign-in in Microsoft Authenticator (no number to enter).
    Approve { instructions: Option<String> },
    /// Answer the phone call and confirm (press #).
    Call { instructions: Option<String> },
}

/// How the user takes part in 2FA.
pub trait MfaHandler: Send + Sync {
    /// The user must act in Microsoft Authenticator or on the phone. Called again whenever the
    /// prompt changes (e.g. a new number).
    fn on_prompt(&self, prompt: &MfaPrompt);
    /// Ask for a verification code (authenticator app, hardware token or SMS). `instructions` is
    /// the page's own text, or the error after a wrong code. `None` when no code can be obtained.
    fn ask_code(&self, instructions: Option<&str>) -> impl Future<Output = Option<String>> + Send;
}

/// For silent re-authentication: never interacts.
pub struct NoInteraction;

impl MfaHandler for NoInteraction {
    fn on_prompt(&self, _prompt: &MfaPrompt) {}

    async fn ask_code(&self, _instructions: Option<&str>) -> Option<String> {
        None
    }
}

#[derive(Debug, Clone)]
pub struct AdfsOptions {
    pub poll_interval: Duration,
    pub timeout: Duration,
    pub max_code_attempts: u32,
}

impl Default for AdfsOptions {
    fn default() -> Self {
        Self {
            // the ADFS page's own script polls every 2500 ms
            poll_interval: Duration::from_millis(2500),
            timeout: Duration::from_secs(150),
            max_code_attempts: 3,
        }
    }
}

pub enum Mode<'a, H: MfaHandler> {
    /// Only accept an existing ADFS SSO session; anything else is `LoginRequired`.
    Silent,
    Interactive {
        creds: &'a Credentials,
        handler: &'a H,
        opts: &'a AdfsOptions,
    },
}

/// The SURFsecureID gateway (employees' second factor), reached through an ADFS auto-post.
pub fn is_surf_secure_id(url: &Url) -> bool {
    url.host_str() == Some("sa-gw.surfconext.nl") || url.path().starts_with("/second-factor-only/")
}

pub fn unsupported_surf_secure_id() -> AuthError {
    AuthError::UnsupportedSecondFactor {
        method: "SURFsecureID".into(),
        hint: "the SURFsecureID second factor for employee accounts needs a browser; log in with \
               a student account that uses Microsoft Authenticator"
            .into(),
    }
}

/// Follow the SSO hand-off; refuse the SURFsecureID gateway.
async fn finish(http: &Http, page: Page) -> Result<Page, AuthError> {
    let page = http.follow_autoposts(page).await?;
    if is_surf_secure_id(&page.url) {
        return Err(unsupported_surf_secure_id());
    }
    Ok(page)
}

/// Take an ADFS page to the end of the SSO hand-off and return the page after it.
pub async fn complete<H: MfaHandler>(
    http: &Http,
    page: Page,
    mode: &Mode<'_, H>,
) -> Result<Page, AuthError> {
    let Mode::Interactive {
        creds,
        handler,
        opts,
    } = mode
    else {
        return match classify(&page.body) {
            AdfsPage::Done => finish(http, page).await,
            _ => Err(AuthError::LoginRequired),
        };
    };
    let debug = std::env::var_os(DEBUG_ENV).is_some();
    let deadline = Instant::now() + opts.timeout;
    let mut page = page;
    let mut sent_password = false;
    let mut last_was_credentials = false;
    let mut method_chosen = false;
    // set once the user was asked to act (prompt shown or code asked)
    let mut mfa_started = false;
    let mut announced: Option<MfaPrompt> = None;
    let mut code_attempts = 0;
    let mut polled = false;
    // Set right after the approved sign-in was submitted; ADFS must not show the wait page again.
    let mut completion_sent = false;
    // The wait page's form as the browser keeps it while polling: only its Context follows the
    // poll responses (the page's script copies `#context`, nothing else).
    let mut mfa_form: Option<Form> = None;

    for _ in 0..MAX_STEPS {
        if Instant::now() >= deadline {
            return Err(AuthError::MfaTimeout(opts.timeout.as_secs()));
        }
        if is_surf_secure_id(&page.url) {
            return Err(unsupported_surf_secure_id());
        }
        let kind = classify(&page.body);
        let from_poll = std::mem::take(&mut polled);
        let after_completion = std::mem::take(&mut completion_sent);
        if debug {
            debug_line(&kind, &page, from_poll);
        }
        match kind {
            AdfsPage::Done => return finish(http, page).await,
            AdfsPage::Credentials(mut form) => {
                if sent_password {
                    return Err(AuthError::WrongPassword(
                        "the login form was shown again".into(),
                    ));
                }
                form.set("UserName", &creds.username);
                form.set("Password", &creds.password);
                form.set("AuthMethod", "FormsAuthentication");
                form.set("Kmsi", "true");
                sent_password = true;
                last_was_credentials = true;
                page = http.submit(&page.url, &form).await?;
            }
            AdfsPage::MethodChoice(mut form) => {
                last_was_credentials = false;
                if mfa_started {
                    // ADFS drops back to the method choice when the push was denied or expired
                    return Err(AuthError::MfaDenied(
                        "the 2FA request was denied or expired (ADFS returned to the method choice)"
                            .into(),
                    ));
                }
                if method_chosen {
                    return Err(site_changed(
                        &page,
                        "ADFS showed the 2FA method choice again before any 2FA step",
                    ));
                }
                let options = auth_options(&page.body);
                if !options.is_empty() && !options.iter().any(|o| o == AZURE_MFA) {
                    return Err(if options.iter().any(|o| o == SURF_SECURE_ID) {
                        unsupported_surf_secure_id()
                    } else {
                        AuthError::UnsupportedSecondFactor {
                            method: options.join(", "),
                            hint: format!(
                                "only Microsoft Authenticator (Azure MFA) is supported; check \
                                 your sign-in methods at {SECURITY_INFO_URL}"
                            ),
                        }
                    });
                }
                form.set("AuthMethod", AZURE_MFA);
                method_chosen = true;
                page = http.submit(&page.url, &form).await?;
            }
            AdfsPage::MfaWait { prompt, form } => {
                last_was_credentials = false;
                mfa_started = true;
                if after_completion {
                    // one completion submit per MFA round; resubmitting would loop without pause
                    return Err(site_changed(
                        &page,
                        "ADFS showed the 2FA wait page again after the approved sign-in was \
                         submitted",
                    ));
                }
                let mut base = from_poll
                    .then(|| mfa_form.take())
                    .flatten()
                    .unwrap_or_else(|| form.clone());
                if let Some(ctx) = form.get("Context") {
                    base.set("Context", ctx);
                }
                if mfa_complete(&page.body) {
                    // Approved: the script calls `loginForm.submit()` on the original form, so
                    // complete=False and __EVENTTARGET as before, with only the new Context.
                    page = http.submit(&page.url, &base).await?;
                    completion_sent = true;
                    continue;
                }
                if announced.as_ref() != Some(&prompt) {
                    handler.on_prompt(&prompt);
                    announced = Some(prompt);
                }
                tokio::time::sleep(opts.poll_interval).await;
                // Poll like the page's script: only AuthMethod and Context, to the page URL.
                // Re-submitting the full form would start a new MFA attempt (a new push).
                let poll = [
                    (
                        "AuthMethod".to_owned(),
                        base.get("AuthMethod").unwrap_or(AZURE_MFA).to_owned(),
                    ),
                    (
                        "Context".to_owned(),
                        base.get("Context").unwrap_or_default().to_owned(),
                    ),
                ];
                page = http.post_form(&page.url, &poll).await?;
                polled = true;
                mfa_form = Some(base);
            }
            AdfsPage::MfaCode {
                mut form,
                field,
                error,
                instructions,
            } => {
                if code_attempts >= opts.max_code_attempts {
                    return Err(AuthError::MfaDenied(
                        error.unwrap_or_else(|| "verification code rejected".into()),
                    ));
                }
                code_attempts += 1;
                last_was_credentials = false;
                mfa_started = true;
                let left = deadline.saturating_duration_since(Instant::now());
                let hint = error.as_deref().or(instructions.as_deref());
                let code = match tokio::time::timeout(left, handler.ask_code(hint)).await {
                    Err(_) => return Err(AuthError::MfaTimeout(opts.timeout.as_secs())),
                    Ok(None) => return Err(AuthError::CodeUnavailable),
                    Ok(Some(code)) => code.split_whitespace().collect::<String>(),
                };
                // never submit an empty code
                if code.is_empty() {
                    return Err(AuthError::CodeUnavailable);
                }
                // every field of the form (hidden inputs included) plus the code
                form.set(&field, code);
                page = http.submit(&page.url, &form).await?;
            }
            AdfsPage::NotRegistered(msg) => return Err(AuthError::MfaNotRegistered(msg)),
            AdfsPage::ServerError(msg) => return Err(AuthError::AdfsError(msg)),
            AdfsPage::SurfSecureId => return Err(unsupported_surf_secure_id()),
            // also a poll response that carries `#errorText` (the classifier puts the error before
            // the number), so a denied push ends the login instead of polling on
            AdfsPage::Error(msg) => {
                return Err(if last_was_credentials && !from_poll {
                    AuthError::WrongPassword(msg)
                } else {
                    AuthError::MfaDenied(msg)
                });
            }
            AdfsPage::Unknown => return Err(site_changed(&page, "unrecognised ADFS page")),
        }
    }
    Err(site_changed(
        &page,
        format!("ADFS did not finish after {MAX_STEPS} steps"),
    ))
}

/// Set this environment variable to print one line per login step to stderr.
pub const DEBUG_ENV: &str = "WINDESHEIM_DEBUG_LOGIN";

/// One diagnostic line: step, HTTP status, body length, `#complete`, shown number.
/// Never field values, URLs, cookies or the Context.
fn debug_line(kind: &AdfsPage, page: &Page, polled: bool) {
    let (step, number) = match kind {
        AdfsPage::Credentials(_) => ("Credentials", None),
        AdfsPage::MethodChoice(_) => ("MethodChoice", None),
        AdfsPage::MfaWait { prompt, .. } => {
            let step = if polled { "Poll" } else { "MfaWait" };
            match prompt {
                MfaPrompt::Number(n) => (step, Some(n.as_str())),
                MfaPrompt::Approve { .. } => (step, Some("approve")),
                MfaPrompt::Call { .. } => (step, Some("call")),
            }
        }
        AdfsPage::MfaCode { .. } => ("MfaCode", None),
        AdfsPage::NotRegistered(_) => ("NotRegistered", None),
        AdfsPage::ServerError(_) => ("ServerError", None),
        AdfsPage::SurfSecureId => ("SurfSecureId", None),
        AdfsPage::Done => ("Done", None),
        AdfsPage::Error(_) => ("Error", None),
        AdfsPage::Unknown => ("Unknown", None),
    };
    eprintln!(
        "[{DEBUG_ENV}] step={step} status={} len={} complete={} number={}",
        page.status,
        page.body.len(),
        mfa_complete(&page.body),
        number.unwrap_or("-"),
    );
}
```


- [ ] **Step 6: Errors, exports, SURFsecureID after SSO hand-offs**

```bash
git apply --ignore-whitespace <<'PATCH'
diff --git a/crates/wh-auth/src/error.rs b/crates/wh-auth/src/error.rs
index 52f13c8..77499cd 100644
--- a/crates/wh-auth/src/error.rs
+++ b/crates/wh-auth/src/error.rs
@@ -18,6 +18,14 @@ pub enum AuthError {
     MfaTimeout(u64),
     #[error("Windesheim asked for a verification code, but none was entered")]
     CodeUnavailable,
+    #[error(
+        "no 2FA method is registered for this account; register one at https://aka.ms/mfasetup and try again (Windesheim said: {0})"
+    )]
+    MfaNotRegistered(String),
+    #[error("the 2FA method {method} cannot be used without a browser: {hint}")]
+    UnsupportedSecondFactor { method: String, hint: String },
+    #[error("Windesheim's login server reported an error: {0}")]
+    AdfsError(String),
     #[error("Microsoft login error: {0}")]
     Entra(String),
     #[error("token request failed: {0}")]
diff --git a/crates/wh-auth/src/lib.rs b/crates/wh-auth/src/lib.rs
index 2c60d49..9a472a8 100644
--- a/crates/wh-auth/src/lib.rs
+++ b/crates/wh-auth/src/lib.rs
@@ -9,7 +9,7 @@ pub mod entra;
 pub mod error;
 pub mod sites;
 
-pub use adfs::{AdfsOptions, Credentials, MfaHandler, Mode, NoInteraction};
+pub use adfs::{AdfsOptions, Credentials, MfaHandler, MfaPrompt, Mode, NoInteraction};
 pub use adfs_page::{AdfsPage, classify, mfa_complete};
 pub use dump::PageDump;
 pub use endpoints::{Endpoints, EntraClient, is_adfs};
diff --git a/crates/wh-auth/src/sites.rs b/crates/wh-auth/src/sites.rs
index f620c96..437f750 100644
--- a/crates/wh-auth/src/sites.rs
+++ b/crates/wh-auth/src/sites.rs
@@ -20,6 +20,9 @@ pub async fn through_idp<H: MfaHandler>(
     let mut page = page;
     for _ in 0..3 {
         page = http.follow_autoposts(page).await?;
+        if adfs::is_surf_secure_id(&page.url) {
+            return Err(adfs::unsupported_surf_secure_id());
+        }
         if !is_adfs(&page.url) {
             return Ok(page);
         }
PATCH
```


- [ ] **Step 7: Terminal handler** — replace `crates/windesheim-mcp/src/terminal.rs` and add its test:

`crates/windesheim-mcp/src/terminal.rs`:

```rust
//! 2FA in the terminal: print what to do (and a desktop notification), read a code from stdin.

use std::io::Write;

use wh_auth::{MfaHandler, MfaPrompt};

pub struct TerminalMfa;

/// The lines shown for a prompt, and the notification's (summary, body).
pub fn prompt_text(prompt: &MfaPrompt) -> (Vec<String>, (String, String)) {
    match prompt {
        MfaPrompt::Number(number) => (
            vec![
                String::new(),
                "  ┌──────────────────────────────┐".into(),
                format!("  │   2FA number:  {number:>3}           │"),
                "  └──────────────────────────────┘".into(),
                format!(
                    "  Open Microsoft Authenticator, enter {number} and approve (within ~60 s)."
                ),
                String::new(),
            ],
            (
                format!("Windesheim 2FA: {number}"),
                format!("Enter {number} in Microsoft Authenticator and approve."),
            ),
        ),
        MfaPrompt::Approve { instructions } => {
            let text = instructions
                .clone()
                .unwrap_or_else(|| "Approve the sign-in in Microsoft Authenticator.".into());
            (
                vec![format!("  2FA: {text}")],
                ("Windesheim 2FA".into(), text),
            )
        }
        MfaPrompt::Call { instructions } => {
            let text = instructions
                .clone()
                .unwrap_or_else(|| "Answer the call from Microsoft and press #.".into());
            (
                vec![format!("  2FA: {text}")],
                ("Windesheim 2FA: phone call".into(), text),
            )
        }
    }
}

impl MfaHandler for TerminalMfa {
    fn on_prompt(&self, prompt: &MfaPrompt) {
        let (lines, (summary, body)) = prompt_text(prompt);
        for line in lines {
            println!("{line}");
        }
        let _ = notify_rust::Notification::new()
            .summary(&summary)
            .body(&body)
            .show();
    }

    async fn ask_code(&self, instructions: Option<&str>) -> Option<String> {
        println!(
            "Windesheim asks for a verification code: {}",
            instructions.unwrap_or("6 digits from your authenticator app, hardware token or SMS")
        );
        tokio::task::spawn_blocking(|| {
            print!("Code: ");
            std::io::stdout().flush().ok();
            let mut line = String::new();
            match std::io::stdin().read_line(&mut line) {
                Ok(n) if n > 0 => Some(line.trim().to_owned()),
                _ => None,
            }
        })
        .await
        .ok()
        .flatten()
    }
}
```


```bash
git apply --ignore-whitespace <<'PATCH'
diff --git a/crates/windesheim-mcp/src/main.rs b/crates/windesheim-mcp/src/main.rs
index 74cd777..faf840a 100644
--- a/crates/windesheim-mcp/src/main.rs
+++ b/crates/windesheim-mcp/src/main.rs
@@ -135,6 +135,28 @@ mod tests {
         );
     }
 
+    #[test]
+    fn renders_every_2fa_prompt() {
+        use wh_auth::MfaPrompt;
+        let (lines, (summary, _)) = terminal::prompt_text(&MfaPrompt::Number("79".into()));
+        assert!(
+            lines.iter().any(|l| l.contains("2FA number:   79")),
+            "{lines:?}"
+        );
+        assert_eq!(summary, "Windesheim 2FA: 79");
+        let (lines, (_, body)) = terminal::prompt_text(&MfaPrompt::Approve { instructions: None });
+        assert_eq!(
+            lines,
+            vec!["  2FA: Approve the sign-in in Microsoft Authenticator."]
+        );
+        assert_eq!(body, "Approve the sign-in in Microsoft Authenticator.");
+        let (lines, (summary, _)) = terminal::prompt_text(&MfaPrompt::Call {
+            instructions: Some("We bellen u.".into()),
+        });
+        assert_eq!(lines, vec!["  2FA: We bellen u."]);
+        assert_eq!(summary, "Windesheim 2FA: phone call");
+    }
+
     #[test]
     fn renders_key_storage() {
         use wh_session::KeyStorage;
PATCH
```


- [ ] **Step 8: Run the tests**

Run: `cargo test --workspace`
Expected: all pass — wh-auth unit 22, `adfs` 27, `entra` 6, `sites` 4; wh-http 10 + 3; wh-session unit 18, `manager` 16; windesheim-mcp 6.

- [ ] **Step 9: Lint and commit**

Run: `cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings`

```bash
git add crates/wh-auth crates/wh-session crates/windesheim-mcp
git commit -m "feat(wh-auth): every ADFS 2FA variant (push, call, code, unregistered, SURFsecureID)

MfaHandler::on_prompt(&MfaPrompt) replaces on_number; ask_code gets the page's
instructions. New fixtures are synthetic and listed in tests/fixtures/README.md.

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 3: Entra-side 2FA (`ConvergedTFA`) and proof-up

**Not observed at Windesheim:** today Entra trusts the ADFS 2FA and goes straight to the CMSI/KMSI interrupts (phase 1 live test). This path follows the 2FA research §5 (saml2aws, Entrance) and is implemented behind wiremock tests only; capture a real page before trusting it (research §8 item 5).

Flow: pick the default `arrUserProofs` method we can drive (else the first one): `PhoneAppNotification` (number from BeginAuth `Entropy`, or plain approve), `PhoneAppOTP` / `OneWaySMS` (code, max `max_code_attempts`, the SAS `ResultValue` is passed to the next `ask_code`), `TwoWayVoiceMobile|Office|AlternateMobile` (call). BeginAuth (JSON, headers `canary`=apiCanary, `client-request-id`, `hpgid`, `hpgact`) → EndAuth polled every `poll_interval` (`Retry: true` = pending; `Success` = done; else `MfaDenied(ResultValue)`) → ProcessAuth form (`type=19`, `request`=Ctx, `flowToken`, `mfaAuthMethod`, `canary`, `login`, `rememberMFA=false`, `otc` for codes). FIDO-only / unknown methods → `UnsupportedSecondFactor` with the security-info hint; `ConvergedProofUpRedirect` → `MfaNotRegistered`; in Silent mode any of these pages → `LoginRequired` (nothing is started at Microsoft). `SessionManager::login` now runs the mijn authorize in Interactive mode (the student is present; with today's tenant this changes nothing).

**Files:**
- Create: `crates/wh-auth/src/entra_mfa.rs`
- Modify: `crates/wh-auth/src/entra.rs`, `crates/wh-auth/src/lib.rs`, `crates/wh-session/src/manager.rs`, `crates/wh-auth/tests/fixtures/README.md`
- Create fixtures (synthetic): `entra_tfa_push.html`, `entra_tfa_otp.html`, `entra_tfa_sms.html`, `entra_tfa_fido.html`, `entra_proofup.html`
- Test: `crates/wh-auth/tests/entra.rs`, `crates/wh-session/tests/manager.rs` (append); unit tests in `entra_mfa.rs`

**Interfaces:**
- Consumes: `MfaHandler`, `MfaPrompt`, `AdfsOptions`, `SECURITY_INFO_URL` (Task 2), `site_changed` (Task 1).
- Produces:
  - `pub(crate) struct EstsConfig` gains `api_canary, correlation_id, username, url_begin_auth, url_end_auth: Option<String>`, `proofs: Vec<UserProof>`, `hpgid, hpgact: Option<serde_json::Value>`; `pub(crate) struct UserProof { auth_method_id: String, is_default: bool }`
  - `pub(crate) async fn entra_mfa::converged_tfa<H: MfaHandler>(http: &Http, page: &Page, cfg: &EstsConfig, handler: &H, opts: &AdfsOptions) -> Result<Page, AuthError>`
  - `entra::authorize` (signature unchanged) handles `ConvergedTFA` / `ConvergedProofUpRedirect` in Interactive mode.

- [ ] **Step 1: Add the synthetic fixtures**

`crates/wh-auth/tests/fixtures/entra_tfa_push.html`:

```html
<!DOCTYPE html><!-- SYNTHETIC fixture (see README.md): Entra ConvergedTFA, default method Authenticator push (2FA research §5). -->
<html><head><script type="text/javascript">//<![CDATA[
$Config={"pgid":"ConvergedTFA","urlPost":"/common/SAS/ProcessAuth","urlBeginAuth":"/common/SAS/BeginAuth","urlEndAuth":"/common/SAS/EndAuth","sCtx":"CTX-TFA","sFT":"FT-TFA","canary":"CAN-TFA","apiCanary":"APICAN-TFA","correlationId":"00000000-0000-0000-0000-000000000001","sPOST_Username":"s1234567@student.windesheim.nl","hpgid":1114,"hpgact":2000,"oPerAuthPollingInterval":{"PhoneAppNotification":1,"PhoneAppOTP":1},"arrUserProofs":[{"authMethodId":"PhoneAppNotification","data":"PhoneAppNotification","display":"+XX XXXXXXXX12","isDefault":true},{"authMethodId":"PhoneAppOTP","data":"PhoneAppOTP","display":"+XX XXXXXXXX12","isDefault":false}]};
//]]></script></head><body></body></html>
```


`crates/wh-auth/tests/fixtures/entra_tfa_otp.html`:

```html
<!DOCTYPE html><!-- SYNTHETIC fixture (see README.md): Entra ConvergedTFA, default method authenticator-app code (2FA research §5). -->
<html><head><script type="text/javascript">//<![CDATA[
$Config={"pgid":"ConvergedTFA","urlPost":"/common/SAS/ProcessAuth","urlBeginAuth":"/common/SAS/BeginAuth","urlEndAuth":"/common/SAS/EndAuth","sCtx":"CTX-TFA","sFT":"FT-TFA","canary":"CAN-TFA","apiCanary":"APICAN-TFA","correlationId":"00000000-0000-0000-0000-000000000001","sPOST_Username":"s1234567@student.windesheim.nl","hpgid":1114,"hpgact":2000,"oPerAuthPollingInterval":{"PhoneAppNotification":1,"PhoneAppOTP":1},"arrUserProofs":[{"authMethodId":"PhoneAppNotification","data":"PhoneAppNotification","display":"+XX XXXXXXXX12","isDefault":false},{"authMethodId":"PhoneAppOTP","data":"PhoneAppOTP","display":"+XX XXXXXXXX12","isDefault":true}]};
//]]></script></head><body></body></html>
```


`crates/wh-auth/tests/fixtures/entra_tfa_sms.html`:

```html
<!DOCTYPE html><!-- SYNTHETIC fixture (see README.md): Entra ConvergedTFA, default method SMS code (2FA research §5). -->
<html><head><script type="text/javascript">//<![CDATA[
$Config={"pgid":"ConvergedTFA","urlPost":"/common/SAS/ProcessAuth","urlBeginAuth":"/common/SAS/BeginAuth","urlEndAuth":"/common/SAS/EndAuth","sCtx":"CTX-TFA","sFT":"FT-TFA","canary":"CAN-TFA","apiCanary":"APICAN-TFA","correlationId":"00000000-0000-0000-0000-000000000001","sPOST_Username":"s1234567@student.windesheim.nl","arrUserProofs":[{"authMethodId":"OneWaySMS","data":"OneWaySMS","display":"+XX XXXXXXXX12","isDefault":true}]};
//]]></script></head><body></body></html>
```


`crates/wh-auth/tests/fixtures/entra_tfa_fido.html`:

```html
<!DOCTYPE html><!-- SYNTHETIC fixture (see README.md): Entra ConvergedTFA with only a security key (2FA research §5, not drivable). -->
<html><head><script type="text/javascript">//<![CDATA[
$Config={"pgid":"ConvergedTFA","urlPost":"/common/SAS/ProcessAuth","urlBeginAuth":"/common/SAS/BeginAuth","urlEndAuth":"/common/SAS/EndAuth","sCtx":"CTX-TFA","sFT":"FT-TFA","canary":"CAN-TFA","arrUserProofs":[{"authMethodId":"FidoKey","data":"FidoKey","display":"Security key","isDefault":true}]};
//]]></script></head><body></body></html>
```


`crates/wh-auth/tests/fixtures/entra_proofup.html`:

```html
<!DOCTYPE html><!-- SYNTHETIC fixture (see README.md): Entra asks to register sign-in methods (2FA research §5). -->
<html><head><script type="text/javascript">//<![CDATA[
$Config={"pgid":"ConvergedProofUpRedirect","urlPost":"/common/ProofUp","sCtx":"CTX-PU","sFT":"FT-PU","canary":"CAN-PU"};
//]]></script></head><body></body></html>
```


List them in the fixtures README (the row goes at the end of the "Synthetic" table, which ends the file):

```bash
cat >> crates/wh-auth/tests/fixtures/README.md <<'EOF2'
| `entra_tfa_push.html`, `entra_tfa_otp.html`, `entra_tfa_sms.html`, `entra_tfa_fido.html`, `entra_proofup.html` | Entra-side MFA (`ConvergedTFA`, `ConvergedProofUpRedirect`) | research §5 |
EOF2
```

- [ ] **Step 2: Write the failing tests**

```bash
git apply --ignore-whitespace <<'PATCH'
diff --git a/crates/wh-auth/tests/entra.rs b/crates/wh-auth/tests/entra.rs
index 697cf79..840bb21 100644
--- a/crates/wh-auth/tests/entra.rs
+++ b/crates/wh-auth/tests/entra.rs
@@ -205,3 +205,266 @@ async fn refresh_keeps_old_refresh_token_when_not_rotated() {
     assert_eq!(tok.access_token, "AT2");
     assert_eq!(tok.refresh_token.as_deref(), Some("OLD"));
 }
+
+fn sas_json(body: serde_json::Value) -> ResponseTemplate {
+    ResponseTemplate::new(200).set_body_json(body)
+}
+
+/// `/authorize` answers with the Entra 2FA page `page`; ProcessAuth hands out the code.
+async fn mount_tfa(server: &MockServer, page: &str) {
+    let base = server.uri();
+    Mock::given(method("GET"))
+        .and(path("/tenant/oauth2/v2.0/authorize"))
+        .respond_with(html(page.replace("__BASE__", &base)))
+        .mount(server)
+        .await;
+    Mock::given(method("POST"))
+        .and(path("/common/SAS/ProcessAuth"))
+        .respond_with(html(fixture("entra_code_formpost.html", &base)))
+        .mount(server)
+        .await;
+    Mock::given(method("POST"))
+        .and(path("/tenant/oauth2/v2.0/token"))
+        .respond_with(token_json())
+        .mount(server)
+        .await;
+}
+
+async fn begin_ok(server: &MockServer, method_id: &str, entropy: u32) {
+    Mock::given(method("POST"))
+        .and(path("/common/SAS/BeginAuth"))
+        .and(header("canary", "APICAN-TFA"))
+        .and(body_string_contains(format!(
+            r#""AuthMethodId":"{method_id}""#
+        )))
+        .and(body_string_contains(r#""Method":"BeginAuth""#))
+        .and(body_string_contains(r#""ctx":"CTX-TFA""#))
+        .respond_with(sas_json(serde_json::json!({
+            "Success": true, "Ctx": "C1", "FlowToken": "F1", "SessionId": "S1", "Entropy": entropy
+        })))
+        .mount(server)
+        .await;
+}
+
+async fn interactive_authorize(
+    server: &MockServer,
+    rec: &Recorder,
+) -> Result<wh_auth::TokenSet, AuthError> {
+    let ep = Endpoints::for_base(&server.uri().parse().unwrap());
+    let http = Http::with_empty_jar().unwrap();
+    let (c, o) = (creds(), fast());
+    authorize(
+        &http,
+        &ep,
+        &ep.mijn,
+        "s1234567@student.windesheim.nl",
+        &Mode::Interactive {
+            creds: &c,
+            handler: rec,
+            opts: &o,
+        },
+    )
+    .await
+}
+
+fn bodies(reqs: &[wiremock::Request], p: &str) -> Vec<String> {
+    reqs.iter()
+        .filter(|r| r.url.path() == p)
+        .map(|r| String::from_utf8(r.body.clone()).unwrap())
+        .collect()
+}
+
+#[tokio::test]
+async fn entra_push_with_number_polls_end_auth_then_processes() {
+    let server = MockServer::start().await;
+    mount_tfa(&server, &fixture("entra_tfa_push.html", "")).await;
+    begin_ok(&server, "PhoneAppNotification", 79).await;
+    Mock::given(method("POST"))
+        .and(path("/common/SAS/EndAuth"))
+        .respond_with(sas_json(serde_json::json!({
+            "Success": false, "Retry": true, "Ctx": "C2", "FlowToken": "F2"
+        })))
+        .up_to_n_times(2)
+        .with_priority(1)
+        .mount(&server)
+        .await;
+    Mock::given(method("POST"))
+        .and(path("/common/SAS/EndAuth"))
+        .respond_with(sas_json(serde_json::json!({
+            "Success": true, "Ctx": "C3", "FlowToken": "F3"
+        })))
+        .with_priority(2)
+        .mount(&server)
+        .await;
+
+    let rec = Recorder::default();
+    let tok = interactive_authorize(&server, &rec).await.unwrap();
+    assert_eq!(tok.access_token, "AT");
+    assert_eq!(
+        *rec.prompts.lock().unwrap(),
+        vec![wh_auth::MfaPrompt::Number("79".into())]
+    );
+    let reqs = server.received_requests().await.unwrap();
+    let ends = bodies(&reqs, "/common/SAS/EndAuth");
+    assert_eq!(ends.len(), 3, "{ends:?}");
+    assert!(ends[0].contains(r#""SessionId":"S1""#) && ends[0].contains(r#""Ctx":"C1""#));
+    assert!(ends[2].contains(r#""PollCount":3"#), "{}", ends[2]);
+    let process = bodies(&reqs, "/common/SAS/ProcessAuth");
+    assert_eq!(process.len(), 1);
+    for field in [
+        "type=19",
+        "request=C3",
+        "flowToken=F3",
+        "mfaAuthMethod=PhoneAppNotification",
+        "canary=CAN-TFA",
+    ] {
+        assert!(process[0].contains(field), "{field}: {}", process[0]);
+    }
+    assert!(!process[0].contains("otc="));
+}
+
+#[tokio::test]
+async fn entra_code_is_asked_again_after_a_wrong_one() {
+    let server = MockServer::start().await;
+    mount_tfa(&server, &fixture("entra_tfa_otp.html", "")).await;
+    begin_ok(&server, "PhoneAppOTP", 0).await;
+    Mock::given(method("POST"))
+        .and(path("/common/SAS/EndAuth"))
+        .and(body_string_contains(r#""AdditionalAuthData":"111111""#))
+        .respond_with(sas_json(serde_json::json!({
+            "Success": false, "ResultValue": "OathCodeIncorrect"
+        })))
+        .mount(&server)
+        .await;
+    Mock::given(method("POST"))
+        .and(path("/common/SAS/EndAuth"))
+        .and(body_string_contains(r#""AdditionalAuthData":"222222""#))
+        .respond_with(sas_json(serde_json::json!({
+            "Success": true, "Ctx": "C3", "FlowToken": "F3"
+        })))
+        .mount(&server)
+        .await;
+
+    let rec = Recorder::default();
+    *rec.codes.lock().unwrap() = vec!["222 222".into(), "111111".into()];
+    interactive_authorize(&server, &rec).await.unwrap();
+    assert!(rec.prompts.lock().unwrap().is_empty());
+    assert_eq!(
+        *rec.asked.lock().unwrap(),
+        vec![
+            Some("Enter the 6-digit code from your authenticator app.".into()),
+            Some("OathCodeIncorrect".into())
+        ]
+    );
+    let reqs = server.received_requests().await.unwrap();
+    let process = bodies(&reqs, "/common/SAS/ProcessAuth");
+    assert!(process[0].contains("otc=222222"), "{}", process[0]);
+    assert!(
+        process[0].contains("mfaAuthMethod=PhoneAppOTP"),
+        "{}",
+        process[0]
+    );
+}
+
+#[tokio::test]
+async fn entra_sms_code_names_the_text_message() {
+    let server = MockServer::start().await;
+    mount_tfa(&server, &fixture("entra_tfa_sms.html", "")).await;
+    begin_ok(&server, "OneWaySMS", 0).await;
+    Mock::given(method("POST"))
+        .and(path("/common/SAS/EndAuth"))
+        .and(body_string_contains(r#""AdditionalAuthData":"333333""#))
+        .respond_with(sas_json(serde_json::json!({ "Success": true })))
+        .mount(&server)
+        .await;
+    let rec = Recorder::default();
+    *rec.codes.lock().unwrap() = vec!["333333".into()];
+    interactive_authorize(&server, &rec).await.unwrap();
+    assert_eq!(
+        *rec.asked.lock().unwrap(),
+        vec![Some(
+            "Enter the code from the text message Microsoft sent you.".into()
+        )]
+    );
+}
+
+#[tokio::test]
+async fn entra_voice_call_is_announced() {
+    let server = MockServer::start().await;
+    let page =
+        fixture("entra_tfa_push.html", "").replace("PhoneAppNotification", "TwoWayVoiceMobile");
+    mount_tfa(&server, &page).await;
+    begin_ok(&server, "TwoWayVoiceMobile", 0).await;
+    Mock::given(method("POST"))
+        .and(path("/common/SAS/EndAuth"))
+        .respond_with(sas_json(serde_json::json!({ "Success": true })))
+        .mount(&server)
+        .await;
+    let rec = Recorder::default();
+    interactive_authorize(&server, &rec).await.unwrap();
+    assert_eq!(
+        *rec.prompts.lock().unwrap(),
+        vec![wh_auth::MfaPrompt::Call { instructions: None }]
+    );
+}
+
+#[tokio::test]
+async fn entra_denied_push_is_mfa_denied() {
+    let server = MockServer::start().await;
+    mount_tfa(&server, &fixture("entra_tfa_push.html", "")).await;
+    begin_ok(&server, "PhoneAppNotification", 79).await;
+    Mock::given(method("POST"))
+        .and(path("/common/SAS/EndAuth"))
+        .respond_with(sas_json(serde_json::json!({
+            "Success": false, "Retry": false, "ResultValue": "PhoneAppDenied"
+        })))
+        .mount(&server)
+        .await;
+    let err = interactive_authorize(&server, &Recorder::default())
+        .await
+        .unwrap_err();
+    assert!(
+        matches!(&err, AuthError::MfaDenied(m) if m == "PhoneAppDenied"),
+        "{err:?}"
+    );
+    let reqs = server.received_requests().await.unwrap();
+    assert!(bodies(&reqs, "/common/SAS/ProcessAuth").is_empty());
+}
+
+#[tokio::test]
+async fn entra_security_key_only_is_unsupported() {
+    let server = MockServer::start().await;
+    mount_tfa(&server, &fixture("entra_tfa_fido.html", "")).await;
+    let err = interactive_authorize(&server, &Recorder::default())
+        .await
+        .unwrap_err();
+    assert!(
+        matches!(&err, AuthError::UnsupportedSecondFactor { method, hint } if method == "FidoKey" && hint.contains("mysignins.microsoft.com")),
+        "{err:?}"
+    );
+}
+
+#[tokio::test]
+async fn entra_proof_up_is_mfa_not_registered() {
+    let server = MockServer::start().await;
+    mount_tfa(&server, &fixture("entra_proofup.html", "")).await;
+    let err = interactive_authorize(&server, &Recorder::default())
+        .await
+        .unwrap_err();
+    assert!(matches!(err, AuthError::MfaNotRegistered(_)), "{err:?}");
+}
+
+#[tokio::test]
+async fn entra_2fa_in_silent_mode_needs_login() {
+    let server = MockServer::start().await;
+    mount_tfa(&server, &fixture("entra_tfa_push.html", "")).await;
+    let ep = Endpoints::for_base(&server.uri().parse().unwrap());
+    let http = Http::with_empty_jar().unwrap();
+    let err = authorize(&http, &ep, &ep.mijn, "x", &Mode::<NoInteraction>::Silent)
+        .await
+        .unwrap_err();
+    assert!(matches!(err, AuthError::LoginRequired), "{err:?}");
+    // nothing was started at Microsoft
+    let reqs = server.received_requests().await.unwrap();
+    assert!(bodies(&reqs, "/common/SAS/BeginAuth").is_empty());
+}
diff --git a/crates/wh-session/tests/manager.rs b/crates/wh-session/tests/manager.rs
index f439bfe..0aafe60 100644
--- a/crates/wh-session/tests/manager.rs
+++ b/crates/wh-session/tests/manager.rs
@@ -589,3 +589,53 @@ async fn site_changed_during_silent_login_saves_a_redacted_dump() {
         "{text}"
     );
 }
+
+#[tokio::test]
+async fn login_answers_entra_2fa_for_mijn() {
+    let server = MockServer::start().await;
+    let base = server.uri();
+    mount_login_mocks(&server).await;
+    Mock::given(method("GET"))
+        .and(path("/tenant/oauth2/v2.0/authorize"))
+        .respond_with(html(fixture("entra_tfa_push.html", &base)))
+        .mount(&server)
+        .await;
+    Mock::given(method("POST"))
+        .and(path("/common/SAS/BeginAuth"))
+        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
+            "Success": true, "Ctx": "C1", "FlowToken": "F1", "SessionId": "S1", "Entropy": 42
+        })))
+        .mount(&server)
+        .await;
+    Mock::given(method("POST"))
+        .and(path("/common/SAS/EndAuth"))
+        .respond_with(
+            ResponseTemplate::new(200).set_body_json(serde_json::json!({ "Success": true })),
+        )
+        .mount(&server)
+        .await;
+    Mock::given(method("POST"))
+        .and(path("/common/SAS/ProcessAuth"))
+        .respond_with(html(fixture("entra_code_formpost.html", &base)))
+        .mount(&server)
+        .await;
+    Mock::given(method("POST"))
+        .and(path("/tenant/oauth2/v2.0/token"))
+        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
+            "access_token": "AT", "refresh_token": "RT", "expires_in": 3600, "scope": "s"
+        })))
+        .mount(&server)
+        .await;
+    let dir = tempfile::tempdir().unwrap();
+    let rec = Rec::default();
+    let report = manager(&server, dir.path())
+        .login(&rec, &fast_opts())
+        .await
+        .unwrap();
+    assert_eq!(
+        *rec.0.lock().unwrap(),
+        vec!["79".to_string(), "42".to_string()]
+    );
+    assert_eq!(report[2].source, Source::Mijn);
+    assert_eq!(report[2].state, SourceState::Active);
+}
PATCH
```


- [ ] **Step 3: Run them to see them fail**

Run: `cargo test -p wh-auth --test entra; cargo test -p wh-session --test manager login_answers_entra`
Expected: the new Entra tests fail at runtime (e.g. `SiteChanged { detail: "unexpected Microsoft page ConvergedTFA", .. }`); `entra_2fa_in_silent_mode_needs_login` already passes; `login_answers_entra_2fa_for_mijn` fails (mijn state `LoginRequired`, number `42` never shown).

- [ ] **Step 4: SAS driver**

`crates/wh-auth/src/entra_mfa.rs`:

```rust
//! Entra-side 2FA (`ConvergedTFA`, 2FA research §5): BeginAuth → EndAuth (poll, or with the
//! code) → ProcessAuth, as Microsoft's login page does with its SAS JSON endpoints.
//!
//! Not observed at Windesheim: today Entra trusts the ADFS 2FA and never shows this page. The
//! flow follows open-source clients (saml2aws, Entrance) and is covered by wiremock tests only.

use std::time::Instant;

use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;
use wh_http::{Http, Page};

use crate::adfs::{AdfsOptions, MfaHandler, MfaPrompt, SECURITY_INFO_URL};
use crate::entra::{EstsConfig, UserProof};
use crate::error::{AuthError, site_changed};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SasKind {
    /// Authenticator notification (with a number when `Entropy` is set).
    Push,
    /// Phone call: answer and press #.
    Call,
    /// A code from the app, a hardware token or an SMS.
    Code,
}

fn sas_kind(method: &str) -> Option<SasKind> {
    match method {
        "PhoneAppNotification" => Some(SasKind::Push),
        "PhoneAppOTP" | "OneWaySMS" => Some(SasKind::Code),
        "TwoWayVoiceMobile" | "TwoWayVoiceOffice" | "TwoWayVoiceAlternateMobile" => {
            Some(SasKind::Call)
        }
        _ => None,
    }
}

/// The default method when we can drive it, else the first one we can.
fn choose(proofs: &[UserProof]) -> Option<(&str, SasKind)> {
    proofs
        .iter()
        .filter(|p| p.is_default)
        .chain(proofs.iter())
        .find_map(|p| sas_kind(&p.auth_method_id).map(|k| (p.auth_method_id.as_str(), k)))
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct SasReply {
    success: bool,
    message: Option<String>,
    ctx: Option<String>,
    flow_token: Option<String>,
    session_id: Option<String>,
    entropy: Option<u32>,
    err_code: Option<i64>,
    retry: Option<bool>,
    result_value: Option<String>,
}

impl SasReply {
    fn reason(&self) -> String {
        let text = self
            .result_value
            .clone()
            .or_else(|| self.message.clone())
            .unwrap_or_else(|| "2FA failed".into());
        match self.err_code.filter(|c| *c != 0) {
            Some(code) => format!("{text} (error {code})"),
            None => text,
        }
    }
}

/// Ctx / FlowToken / SessionId as the latest SAS reply left them.
struct SasState {
    ctx: String,
    flow: String,
    session: String,
}

impl SasState {
    fn update(&mut self, reply: &SasReply) {
        if let Some(c) = &reply.ctx {
            self.ctx = c.clone();
        }
        if let Some(f) = &reply.flow_token {
            self.flow = f.clone();
        }
        if let Some(s) = &reply.session_id {
            self.session = s.clone();
        }
    }
}

fn header_value(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

async fn sas(http: &Http, url: &Url, cfg: &EstsConfig, body: Value) -> Result<SasReply, AuthError> {
    let mut req = http.client().post(url.clone()).json(&body);
    if let Some(c) = &cfg.api_canary {
        req = req.header("canary", c);
    }
    if let Some(id) = &cfg.correlation_id {
        req = req.header("client-request-id", id);
    }
    if let Some(v) = &cfg.hpgid {
        req = req.header("hpgid", header_value(v));
    }
    if let Some(v) = &cfg.hpgact {
        req = req.header("hpgact", header_value(v));
    }
    let resp = req.send().await?;
    let status = resp.status().as_u16();
    resp.json::<SasReply>().await.map_err(|_| {
        AuthError::Entra(format!(
            "unexpected reply from Microsoft's 2FA service (HTTP {status})"
        ))
    })
}

fn end_auth(method: &str, state: &SasState, poll: u32, code: Option<&str>) -> Value {
    let mut body = json!({
        "AuthMethodId": method,
        "Method": "EndAuth",
        "Ctx": state.ctx,
        "FlowToken": state.flow,
        "SessionId": state.session,
        "PollCount": poll,
    });
    if let Some(code) = code {
        body["AdditionalAuthData"] = json!(code);
    }
    body
}

fn code_hint(method: &str) -> &'static str {
    match method {
        "OneWaySMS" => "Enter the code from the text message Microsoft sent you.",
        _ => "Enter the 6-digit code from your authenticator app.",
    }
}

/// Drive a `ConvergedTFA` page; returns the page after ProcessAuth (the login continues there).
pub(crate) async fn converged_tfa<H: MfaHandler>(
    http: &Http,
    page: &Page,
    cfg: &EstsConfig,
    handler: &H,
    opts: &AdfsOptions,
) -> Result<Page, AuthError> {
    let Some((method, kind)) = choose(&cfg.proofs) else {
        let ids: Vec<&str> = cfg
            .proofs
            .iter()
            .map(|p| p.auth_method_id.as_str())
            .collect();
        return Err(AuthError::UnsupportedSecondFactor {
            method: if ids.is_empty() {
                "unknown".into()
            } else {
                ids.join(", ")
            },
            hint: format!(
                "set Microsoft Authenticator or an authenticator-app code as your default \
                 sign-in method at {SECURITY_INFO_URL}, then try again"
            ),
        });
    };
    let (Some(begin), Some(end), Some(post)) = (
        cfg.url_begin_auth.as_deref(),
        cfg.url_end_auth.as_deref(),
        cfg.url_post.as_deref(),
    ) else {
        return Err(site_changed(
            page,
            "Microsoft 2FA page without its endpoints",
        ));
    };
    let (begin, end, post) = (
        page.url.join(begin)?,
        page.url.join(end)?,
        page.url.join(post)?,
    );
    let deadline = Instant::now() + opts.timeout;
    let mut state = SasState {
        ctx: cfg.ctx.clone().unwrap_or_default(),
        flow: cfg.flow_token.clone().unwrap_or_default(),
        session: String::new(),
    };

    let begun = sas(
        http,
        &begin,
        cfg,
        json!({
            "AuthMethodId": method,
            "Method": "BeginAuth",
            "ctx": state.ctx,
            "flowToken": state.flow,
        }),
    )
    .await?;
    state.update(&begun);
    if !begun.success {
        return Err(AuthError::MfaDenied(begun.reason()));
    }

    let mut code: Option<String> = None;
    if kind == SasKind::Code {
        let mut hint = code_hint(method).to_owned();
        let mut attempts = 0;
        loop {
            if attempts >= opts.max_code_attempts {
                return Err(AuthError::MfaDenied(hint));
            }
            attempts += 1;
            let left = deadline.saturating_duration_since(Instant::now());
            let entered = match tokio::time::timeout(left, handler.ask_code(Some(&hint))).await {
                Err(_) => return Err(AuthError::MfaTimeout(opts.timeout.as_secs())),
                Ok(None) => return Err(AuthError::CodeUnavailable),
                Ok(Some(c)) => c.split_whitespace().collect::<String>(),
            };
            if entered.is_empty() {
                return Err(AuthError::CodeUnavailable);
            }
            let reply = sas(http, &end, cfg, end_auth(method, &state, 1, Some(&entered))).await?;
            state.update(&reply);
            if reply.success {
                code = Some(entered);
                break;
            }
            hint = reply.reason();
        }
    } else {
        let prompt = match (kind, begun.entropy.filter(|n| *n > 0)) {
            (SasKind::Push, Some(n)) => MfaPrompt::Number(n.to_string()),
            (SasKind::Push, None) => MfaPrompt::Approve { instructions: None },
            _ => MfaPrompt::Call { instructions: None },
        };
        handler.on_prompt(&prompt);
        let mut poll = 1;
        loop {
            if Instant::now() >= deadline {
                return Err(AuthError::MfaTimeout(opts.timeout.as_secs()));
            }
            tokio::time::sleep(opts.poll_interval).await;
            let reply = sas(http, &end, cfg, end_auth(method, &state, poll, None)).await?;
            state.update(&reply);
            if reply.success {
                break;
            }
            if reply.retry != Some(true) {
                return Err(AuthError::MfaDenied(reply.reason()));
            }
            poll += 1;
        }
    }

    let mut fields: Vec<(String, String)> = vec![
        ("type".into(), "19".into()),
        ("GeneralVerify".into(), "false".into()),
        ("request".into(), state.ctx.clone()),
        ("mfaAuthMethod".into(), method.into()),
        ("canary".into(), cfg.canary.clone().unwrap_or_default()),
        ("login".into(), cfg.username.clone().unwrap_or_default()),
        ("flowToken".into(), state.flow.clone()),
        ("rememberMFA".into(), "false".into()),
    ];
    if let Some(code) = code {
        fields.push(("otc".into(), code));
    }
    Ok(http.post_form(&post, &fields).await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proof(id: &str, is_default: bool) -> UserProof {
        UserProof {
            auth_method_id: id.into(),
            is_default,
        }
    }

    #[test]
    fn chooses_the_default_method_when_supported() {
        let proofs = [
            proof("PhoneAppOTP", false),
            proof("PhoneAppNotification", true),
        ];
        assert_eq!(
            choose(&proofs),
            Some(("PhoneAppNotification", SasKind::Push))
        );
        let proofs = [proof("FidoKey", true), proof("OneWaySMS", false)];
        assert_eq!(choose(&proofs), Some(("OneWaySMS", SasKind::Code)));
        assert_eq!(
            choose(&[proof("TwoWayVoiceMobile", true)]),
            Some(("TwoWayVoiceMobile", SasKind::Call))
        );
        assert_eq!(choose(&[proof("FidoKey", true)]), None);
        assert_eq!(choose(&[]), None);
    }

    #[test]
    fn reply_reason_prefers_result_value() {
        let r: SasReply = serde_json::from_str(
            r#"{"Success":false,"ResultValue":"PhoneAppDenied","Message":"m","ErrCode":500121}"#,
        )
        .unwrap();
        assert_eq!(r.reason(), "PhoneAppDenied (error 500121)");
        let r: SasReply = serde_json::from_str(r#"{"Success":false,"Message":"m"}"#).unwrap();
        assert_eq!(r.reason(), "m");
        assert_eq!(SasReply::default().reason(), "2FA failed");
    }
}
```


- [ ] **Step 5: Wire it into `authorize` and the login**

```bash
git apply --ignore-whitespace <<'PATCH'
diff --git a/crates/wh-auth/src/entra.rs b/crates/wh-auth/src/entra.rs
index 0cfcebe..73df51a 100644
--- a/crates/wh-auth/src/entra.rs
+++ b/crates/wh-auth/src/entra.rs
@@ -1,5 +1,6 @@
 //! Microsoft Entra auth code + PKCE for mijn.windesheim.nl (spec §3.4). Entra federates to the
-//! same ADFS, so an existing ADFS session gives a token without 2FA.
+//! same ADFS, so an existing ADFS session gives a token without 2FA. If Entra itself asks for
+//! 2FA (`ConvergedTFA`), [`entra_mfa`] drives it.
 
 use std::time::{SystemTime, UNIX_EPOCH};
 
@@ -11,6 +12,7 @@ use wh_http::{Http, Page, find_autopost, parse_forms};
 
 use crate::adfs::{self, MfaHandler, Mode};
 use crate::endpoints::{Endpoints, EntraClient, is_adfs};
+use crate::entra_mfa;
 use crate::error::{AuthError, site_changed};
 
 const MAX_STEPS: usize = 15;
@@ -68,19 +70,42 @@ fn pkce() -> Pkce {
     }
 }
 
-/// The `$Config` object Microsoft's login pages embed.
+/// The `$Config` object Microsoft's login pages embed (2FA research §5).
 #[derive(Deserialize)]
-struct EstsConfig {
-    pgid: Option<String>,
+pub(crate) struct EstsConfig {
+    pub pgid: Option<String>,
     #[serde(rename = "urlPost")]
-    url_post: Option<String>,
+    pub url_post: Option<String>,
     #[serde(rename = "sCtx")]
-    ctx: Option<String>,
+    pub ctx: Option<String>,
     #[serde(rename = "sFT")]
-    flow_token: Option<String>,
-    canary: Option<String>,
+    pub flow_token: Option<String>,
+    pub canary: Option<String>,
     #[serde(rename = "strServiceExceptionMessage")]
-    error: Option<String>,
+    pub error: Option<String>,
+    #[serde(rename = "apiCanary")]
+    pub api_canary: Option<String>,
+    #[serde(rename = "correlationId")]
+    pub correlation_id: Option<String>,
+    #[serde(rename = "sPOST_Username")]
+    pub username: Option<String>,
+    #[serde(rename = "urlBeginAuth")]
+    pub url_begin_auth: Option<String>,
+    #[serde(rename = "urlEndAuth")]
+    pub url_end_auth: Option<String>,
+    #[serde(rename = "arrUserProofs", default)]
+    pub proofs: Vec<UserProof>,
+    pub hpgid: Option<serde_json::Value>,
+    pub hpgact: Option<serde_json::Value>,
+}
+
+/// One registered sign-in method on a `ConvergedTFA` page.
+#[derive(Deserialize)]
+pub(crate) struct UserProof {
+    #[serde(rename = "authMethodId")]
+    pub auth_method_id: String,
+    #[serde(rename = "isDefault", default)]
+    pub is_default: bool,
 }
 
 fn ests_config(html: &str) -> Option<EstsConfig> {
@@ -155,10 +180,10 @@ pub async fn authorize<H: MfaHandler>(
             continue;
         }
         if let Some(cfg) = ests_config(&page.body) {
-            if let Some(err) = cfg.error.filter(|e| !e.is_empty()) {
-                return Err(AuthError::Entra(err));
+            if let Some(err) = cfg.error.as_ref().filter(|e| !e.is_empty()) {
+                return Err(AuthError::Entra(err.clone()));
             }
-            let pgid = cfg.pgid.unwrap_or_default();
+            let pgid = cfg.pgid.clone().unwrap_or_default();
             let mut fields: Vec<(String, String)> = match pgid.as_str() {
                 "CmsiInterrupt" => vec![
                     ("ContinueAuth".into(), "true".into()),
@@ -168,17 +193,35 @@ pub async fn authorize<H: MfaHandler>(
                     ("LoginOptions".into(), "1".into()),
                     ("type".into(), "28".into()),
                 ],
-                _ if matches!(mode, Mode::Silent) => return Err(AuthError::LoginRequired),
-                _ => {
-                    return Err(site_changed(
-                        &page,
-                        format!("unexpected Microsoft page {pgid}"),
-                    ));
-                }
+                // any other page (2FA, registration, sign-in) needs the user
+                _ => match mode {
+                    Mode::Silent => return Err(AuthError::LoginRequired),
+                    Mode::Interactive { handler, opts, .. } => match pgid.as_str() {
+                        "ConvergedTFA" => {
+                            page =
+                                entra_mfa::converged_tfa(http, &page, &cfg, *handler, opts).await?;
+                            continue;
+                        }
+                        "ConvergedProofUpRedirect" => {
+                            return Err(AuthError::MfaNotRegistered(
+                                "Microsoft asks to register more sign-in information".into(),
+                            ));
+                        }
+                        _ => {
+                            return Err(site_changed(
+                                &page,
+                                format!("unexpected Microsoft page {pgid}"),
+                            ));
+                        }
+                    },
+                },
             };
-            fields.push(("ctx".into(), cfg.ctx.unwrap_or_default()));
-            fields.push(("flowToken".into(), cfg.flow_token.unwrap_or_default()));
-            fields.push(("canary".into(), cfg.canary.unwrap_or_default()));
+            fields.push(("ctx".into(), cfg.ctx.clone().unwrap_or_default()));
+            fields.push((
+                "flowToken".into(),
+                cfg.flow_token.clone().unwrap_or_default(),
+            ));
+            fields.push(("canary".into(), cfg.canary.clone().unwrap_or_default()));
             let target = page.url.join(cfg.url_post.as_deref().unwrap_or_default())?;
             page = http.post_form(&target, &fields).await?;
             continue;
diff --git a/crates/wh-auth/src/lib.rs b/crates/wh-auth/src/lib.rs
index 9a472a8..ba3b997 100644
--- a/crates/wh-auth/src/lib.rs
+++ b/crates/wh-auth/src/lib.rs
@@ -6,6 +6,7 @@ pub mod adfs_page;
 pub mod dump;
 pub mod endpoints;
 pub mod entra;
+mod entra_mfa;
 pub mod error;
 pub mod sites;
 
diff --git a/crates/wh-session/src/manager.rs b/crates/wh-session/src/manager.rs
index b919d68..e04a000 100644
--- a/crates/wh-session/src/manager.rs
+++ b/crates/wh-session/src/manager.rs
@@ -235,8 +235,8 @@ impl<S: SecretStore> SessionManager<S> {
         self.file.save(&open.key, &open.data)
     }
 
-    /// Full login with 2FA: Ans first (sets up the ADFS session), then Brightspace and
-    /// mijn.windesheim silently on that session.
+    /// Full login with 2FA: Ans first (sets up the ADFS session), then Brightspace silently and
+    /// mijn.windesheim on that session (Entra's own 2FA, if it ever asks, goes to `handler`).
     pub async fn login<H: MfaHandler>(
         &self,
         handler: &H,
@@ -251,17 +251,14 @@ impl<S: SecretStore> SessionManager<S> {
             other => other?,
         };
         let creds = self.credentials()?;
-        let ans = login_ans(
-            &open.http,
-            &self.ep,
-            &Mode::Interactive {
-                creds: &creds,
-                handler,
-                opts,
-            },
-        )
-        .await
-        .map_err(|e| self.dumped(e));
+        let mode = Mode::Interactive {
+            creds: &creds,
+            handler,
+            opts,
+        };
+        let ans = login_ans(&open.http, &self.ep, &mode)
+            .await
+            .map_err(|e| self.dumped(e));
         if ans.is_ok() {
             open.data.logged_in_at = Some(now());
         }
@@ -273,7 +270,8 @@ impl<S: SecretStore> SessionManager<S> {
         let bs = login_brightspace(&open.http, &self.ep, &silent)
             .await
             .map_err(|e| self.dumped(e));
-        let mijn = entra::authorize(&open.http, &self.ep, &self.ep.mijn, &self.account, &silent)
+        // interactive: should Entra ask for its own 2FA, the user is still there to answer it
+        let mijn = entra::authorize(&open.http, &self.ep, &self.ep.mijn, &self.account, &mode)
             .await
             .map_err(|e| self.dumped(e));
         let mijn_state = match mijn {
PATCH
```


- [ ] **Step 6: Run the tests**

Run: `cargo test --workspace`
Expected: all pass — wh-auth unit 24, `adfs` 27, `entra` 14, `sites` 4; wh-http 10 + 3; wh-session unit 18, `manager` 17; windesheim-mcp 6.

- [ ] **Step 7: Lint and commit**

Run: `cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings`

```bash
git add crates/wh-auth crates/wh-session
git commit -m "feat(wh-auth): Entra-side 2FA (ConvergedTFA via SAS) and proof-up

Not observed at Windesheim yet; covered by wiremock tests on synthetic pages.

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 4: `SessionManager::with_session` (request under the session lock)

Spec §10 "Phase 2, first task". `with_session(source, f)` takes the session lock, makes sure the source has a session (cheap check: mijn needs a valid token; Ans/Brightspace need any cookie for their host, otherwise a silent login first), calls `f(Site)`; when `f` returns `SessionError::SignedOut` (the closure decides with `Site::signed_out(&page)`), it re-authenticates silently once and calls `f` again. The cookie jar is saved in every case. It returns `f`'s value plus a `Renewal`: `None`, `Silent`, or `SilentAnsRelogin` (Ans allows one session per user, so the student's browser session ended: phase 2b tools must say so, spec §6.3). A second `SignedOut` after a renewal is returned as `SignedOut` (no loop). Brightspace 403 is **not** "signed out" (read probe: a course without a grades tool answers 403).

**Files:**
- Modify: `crates/wh-session/Cargo.toml` (`url`), `crates/wh-session/src/error.rs`, `crates/wh-session/src/lib.rs`, `crates/wh-session/src/manager.rs`
- Test: `crates/wh-session/tests/manager.rs` (append); unit test `signed_out_pages` in `manager.rs`

**Interfaces:**
- Consumes: phase 1 `SessionManager` internals (`open`, `persist`, `ensure_mijn`, `login_ans`, `login_brightspace`), `dumped` (Task 1).
- Produces:
  - `pub enum Renewal { None, Silent, SilentAnsRelogin }` (`Serialize`, snake_case)
  - `#[derive(Clone)] pub struct Site { pub source: Source, pub http: Http, pub mijn_token: Option<TokenSet>, /* private */ ep: Endpoints }` with `endpoints(&self) -> &Endpoints` and `signed_out(&self, page: &Page) -> bool`
  - `pub async fn with_session<T, F, Fut>(&self, source: Source, f: F) -> Result<(T, Renewal), SessionError> where F: FnMut(Site) -> Fut, Fut: Future<Output = Result<T, SessionError>>`
  - `SessionError::SignedOut`
  - Exports: `wh_session::{Renewal, Site}`

- [ ] **Step 1: Write the failing tests**

```bash
git apply --ignore-whitespace <<'PATCH'
diff --git a/crates/wh-session/tests/manager.rs b/crates/wh-session/tests/manager.rs
index 0aafe60..1b246e0 100644
--- a/crates/wh-session/tests/manager.rs
+++ b/crates/wh-session/tests/manager.rs
@@ -639,3 +639,213 @@ async fn login_answers_entra_2fa_for_mijn() {
     assert_eq!(report[2].source, Source::Mijn);
     assert_eq!(report[2].state, SourceState::Active);
 }
+
+/// The stored session's cookie jar, decrypted with the test key.
+fn saved_cookies(dir: &std::path::Path) -> String {
+    wh_session::SessionFile::new(dir)
+        .load(&KEY)
+        .unwrap()
+        .cookies
+}
+
+/// GET `/api/thing` on the source; `SignedOut` when the site says so.
+async fn fetch_thing(site: wh_session::Site, url: &url::Url) -> Result<String, SessionError> {
+    let page = site.http.get(url).await?;
+    if site.signed_out(&page) {
+        return Err(SessionError::SignedOut);
+    }
+    Ok(page.body)
+}
+
+fn thing_url(server: &MockServer) -> url::Url {
+    format!("{}/api/thing", server.uri()).parse().unwrap()
+}
+
+#[tokio::test]
+async fn with_session_uses_the_stored_session_and_saves_rotated_cookies() {
+    let server = MockServer::start().await;
+    Mock::given(method("GET"))
+        .and(path("/api/thing"))
+        .respond_with(html("data".into()).insert_header("set-cookie", "ans_session=new; Path=/"))
+        .mount(&server)
+        .await;
+    let dir = tempfile::tempdir().unwrap();
+    let m = manager_with_session(&server, dir.path(), &["ans_session=old; Path=/"], None);
+    let url = thing_url(&server);
+    let url = &url;
+    let (body, renewal) = m
+        .with_session(Source::Ans, move |site| fetch_thing(site, url))
+        .await
+        .unwrap();
+    assert_eq!(body, "data");
+    assert_eq!(renewal, wh_session::Renewal::None);
+    let cookies = saved_cookies(dir.path());
+    assert!(
+        cookies.contains("new") && !cookies.contains("old"),
+        "{cookies}"
+    );
+    let reqs = server.received_requests().await.unwrap();
+    assert!(
+        reqs.iter().all(|r| r.url.path() == "/api/thing"),
+        "{reqs:?}"
+    );
+}
+
+/// Ans signs us out: `/api/thing` redirects to the sign-in page `signed_out_times` times.
+async fn ans_signed_out(server: &MockServer, signed_out_times: u64) {
+    Mock::given(method("GET"))
+        .and(path("/api/thing"))
+        .respond_with(redirect("/users/sign_in"))
+        .up_to_n_times(signed_out_times)
+        .with_priority(1)
+        .mount(server)
+        .await;
+    Mock::given(method("GET"))
+        .and(path("/api/thing"))
+        .respond_with(html("fresh".into()))
+        .with_priority(2)
+        .mount(server)
+        .await;
+    Mock::given(method("GET"))
+        .and(path("/users/sign_in"))
+        .respond_with(html("sign in".into()))
+        .mount(server)
+        .await;
+    Mock::given(method("GET"))
+        .and(path("/saml/surf/index"))
+        .respond_with(redirect("/adfs/ls/?SAMLRequest=REQ"))
+        .mount(server)
+        .await;
+}
+
+async fn adfs_sso(server: &MockServer) {
+    let base = server.uri();
+    Mock::given(method("GET"))
+        .and(path("/adfs/ls/"))
+        .respond_with(html(fixture("autopost_saml.html", &base)))
+        .mount(server)
+        .await;
+    Mock::given(method("POST"))
+        .and(path("/surf/consume"))
+        .respond_with(redirect("/"))
+        .mount(server)
+        .await;
+    Mock::given(method("GET"))
+        .and(path("/"))
+        .respond_with(html("ans".into()))
+        .mount(server)
+        .await;
+}
+
+#[tokio::test]
+async fn with_session_relogs_silently_once_when_signed_out() {
+    let server = MockServer::start().await;
+    ans_signed_out(&server, 1).await;
+    adfs_sso(&server).await;
+    let dir = tempfile::tempdir().unwrap();
+    let m = manager_with_session(&server, dir.path(), &["ans_session=old; Path=/"], None);
+    let url = thing_url(&server);
+    let url = &url;
+    let (body, renewal) = m
+        .with_session(Source::Ans, move |site| fetch_thing(site, url))
+        .await
+        .unwrap();
+    assert_eq!(body, "fresh");
+    assert_eq!(renewal, wh_session::Renewal::SilentAnsRelogin);
+    let reqs = server.received_requests().await.unwrap();
+    let things = reqs.iter().filter(|r| r.url.path() == "/api/thing").count();
+    assert_eq!(things, 2);
+}
+
+#[tokio::test]
+async fn with_session_retries_only_once() {
+    let server = MockServer::start().await;
+    ans_signed_out(&server, 5).await;
+    adfs_sso(&server).await;
+    let dir = tempfile::tempdir().unwrap();
+    let m = manager_with_session(&server, dir.path(), &["ans_session=old; Path=/"], None);
+    let url = thing_url(&server);
+    let url = &url;
+    let err = m
+        .with_session(Source::Ans, move |site| fetch_thing(site, url))
+        .await
+        .unwrap_err();
+    assert!(matches!(err, SessionError::SignedOut), "{err:?}");
+    let reqs = server.received_requests().await.unwrap();
+    assert_eq!(
+        reqs.iter().filter(|r| r.url.path() == "/api/thing").count(),
+        2
+    );
+}
+
+#[tokio::test]
+async fn with_session_without_sso_is_login_required_and_still_saves() {
+    let server = MockServer::start().await;
+    let base = server.uri();
+    ans_signed_out(&server, 5).await;
+    Mock::given(method("GET"))
+        .and(path("/adfs/ls/"))
+        .respond_with(html(fixture("adfs_login.html", &base)))
+        .mount(&server)
+        .await;
+    let dir = tempfile::tempdir().unwrap();
+    let m = manager_with_session(&server, dir.path(), &["ans_session=old; Path=/"], None);
+    std::fs::remove_file(dir.path().join("session.bin")).unwrap();
+    let url = thing_url(&server);
+    let url = &url;
+    let err = m
+        .with_session(Source::Ans, move |site| fetch_thing(site, url))
+        .await
+        .unwrap_err();
+    assert!(matches!(err, SessionError::LoginRequired), "{err:?}");
+    assert!(dir.path().join("session.bin").exists());
+}
+
+#[tokio::test]
+async fn with_session_saves_cookies_when_the_closure_fails() {
+    let server = MockServer::start().await;
+    Mock::given(method("GET"))
+        .and(path("/api/thing"))
+        .respond_with(html("data".into()).insert_header("set-cookie", "ans_session=new; Path=/"))
+        .mount(&server)
+        .await;
+    let dir = tempfile::tempdir().unwrap();
+    let m = manager_with_session(&server, dir.path(), &["ans_session=old; Path=/"], None);
+    let url = thing_url(&server);
+    let url = &url;
+    let err = m
+        .with_session(Source::Ans, move |site| async move {
+            site.http.get(url).await?;
+            Err::<(), _>(SessionError::Config("parse failed".into()))
+        })
+        .await
+        .unwrap_err();
+    assert!(matches!(err, SessionError::Config(ref m) if m == "parse failed"));
+    assert!(saved_cookies(dir.path()).contains("new"));
+}
+
+#[tokio::test]
+async fn with_session_refreshes_an_expired_mijn_token() {
+    let server = MockServer::start().await;
+    Mock::given(method("POST"))
+        .and(path("/tenant/oauth2/v2.0/token"))
+        .and(body_string_contains("refresh_token=rt"))
+        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
+            "access_token": "AT-NEW", "expires_in": 3600, "scope": "s"
+        })))
+        .mount(&server)
+        .await;
+    let dir = tempfile::tempdir().unwrap();
+    let m = manager_with_session(&server, dir.path(), &[], Some(expired_token(Some("rt"))));
+    let (token, renewal) = m
+        .with_session(Source::Mijn, |site| async move {
+            Ok(site.mijn_token.map(|t| t.access_token))
+        })
+        .await
+        .unwrap();
+    assert_eq!(token.as_deref(), Some("AT-NEW"));
+    assert_eq!(renewal, wh_session::Renewal::Silent);
+    // the new token is stored
+    let data = wh_session::SessionFile::new(dir.path()).load(&KEY).unwrap();
+    assert_eq!(data.mijn_token.unwrap().access_token, "AT-NEW");
+}
PATCH
```


- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p wh-session --test manager with_session`
Expected: compile errors: `unresolved import wh_session::Site`, `no method named with_session`, `no variant SignedOut`.

- [ ] **Step 3: Implement**

```bash
git apply --ignore-whitespace <<'PATCH'
diff --git a/crates/wh-session/Cargo.toml b/crates/wh-session/Cargo.toml
index 086f28b..27c588f 100644
--- a/crates/wh-session/Cargo.toml
+++ b/crates/wh-session/Cargo.toml
@@ -12,6 +12,7 @@ live = []
 [dependencies]
 wh-http.workspace = true
 wh-auth.workspace = true
+url.workspace = true
 serde.workspace = true
 serde_json.workspace = true
 thiserror.workspace = true
@@ -22,6 +23,7 @@ rand.workspace = true
 directories.workspace = true
 
 [dev-dependencies]
+url.workspace = true
 serde_json.workspace = true
 wiremock.workspace = true
 tempfile.workspace = true
diff --git a/crates/wh-session/src/error.rs b/crates/wh-session/src/error.rs
index 58870d5..1292f6c 100644
--- a/crates/wh-session/src/error.rs
+++ b/crates/wh-session/src/error.rs
@@ -23,6 +23,10 @@ pub enum SessionError {
     NoPassword,
     #[error("login required: run `windesheim-mcp login` (or call the `login` tool)")]
     LoginRequired,
+    #[error(
+        "the site ended the session and a silent re-login did not help; run `windesheim-mcp login` (or call the `login` tool)"
+    )]
+    SignedOut,
     #[error(
         "another windesheim-mcp process is busy with the session (a login may be waiting for your 2FA approval); try again shortly (lock file: {0})"
     )]
diff --git a/crates/wh-session/src/lib.rs b/crates/wh-session/src/lib.rs
index 992dbe8..f66ed16 100644
--- a/crates/wh-session/src/lib.rs
+++ b/crates/wh-session/src/lib.rs
@@ -9,7 +9,8 @@ pub mod store;
 
 pub use error::SessionError;
 pub use manager::{
-    KeyStorage, SessionManager, Source, SourceState, SourceStatus, Status, password_from,
+    KeyStorage, Renewal, SessionManager, Site, Source, SourceState, SourceStatus, Status,
+    password_from,
 };
 pub use paths::{Config, Paths, normalize_account};
 pub use secrets::{KeyringStore, MemoryStore, SESSION_KEY, SecretStore, password_key};
diff --git a/crates/wh-session/src/manager.rs b/crates/wh-session/src/manager.rs
index e04a000..c2ef55d 100644
--- a/crates/wh-session/src/manager.rs
+++ b/crates/wh-session/src/manager.rs
@@ -7,8 +7,10 @@ use std::time::Duration;
 use serde::Serialize;
 use wh_auth::entra::{self, TokenSet, now};
 use wh_auth::sites::{login_ans, login_brightspace, same_site};
-use wh_auth::{AdfsOptions, AuthError, Credentials, Endpoints, MfaHandler, Mode, NoInteraction};
-use wh_http::{Http, jar_from_json, jar_to_json};
+use wh_auth::{
+    AdfsOptions, AuthError, Credentials, Endpoints, MfaHandler, Mode, NoInteraction, is_adfs,
+};
+use wh_http::{Http, Page, jar_from_json, jar_to_json};
 
 use crate::error::SessionError;
 use crate::secrets::{SESSION_KEY, SecretStore, password_key};
@@ -82,6 +84,57 @@ pub struct Status {
     pub sources: Vec<SourceStatus>,
 }
 
+/// How [`SessionManager::with_session`] got a working session.
+#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
+#[serde(rename_all = "snake_case")]
+pub enum Renewal {
+    /// The stored session worked.
+    None,
+    /// Renewed without 2FA (ADFS SSO for Brightspace, refresh token or SSO for mijn).
+    Silent,
+    /// Ans was logged in again without 2FA. Ans allows one session per user, so this ended the
+    /// student's Ans session in the browser (spec §6.3): tools should say so.
+    SilentAnsRelogin,
+}
+
+/// What the closure of [`SessionManager::with_session`] works with: a client on the session's
+/// cookie jar (every cookie it receives is saved afterwards) and, for mijn, the access token.
+#[derive(Clone)]
+pub struct Site {
+    pub source: Source,
+    pub http: Http,
+    /// A valid mijn.windesheim access token (only for [`Source::Mijn`]).
+    pub mijn_token: Option<TokenSet>,
+    ep: Endpoints,
+}
+
+impl Site {
+    pub fn endpoints(&self) -> &Endpoints {
+        &self.ep
+    }
+
+    /// Whether `page` shows that the site's own session is gone, so that a silent re-login and
+    /// one retry can help: HTTP 401 anywhere; Ans redirecting to `/users/sign_in`; Brightspace
+    /// redirecting to `/d2l/login` or to ADFS. The closure then returns
+    /// [`SessionError::SignedOut`].
+    pub fn signed_out(&self, page: &Page) -> bool {
+        if page.status == 401 {
+            return true;
+        }
+        match self.source {
+            Source::Ans => {
+                same_site(&page.url, &self.ep.ans) && page.url.path().starts_with("/users/sign_in")
+            }
+            Source::Brightspace => {
+                is_adfs(&page.url)
+                    || (same_site(&page.url, &self.ep.brightspace)
+                        && page.url.path().starts_with("/d2l/login"))
+            }
+            Source::Mijn => false,
+        }
+    }
+}
+
 /// Where the session file's encryption key is kept.
 #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
 #[serde(rename_all = "snake_case")]
@@ -298,6 +351,101 @@ impl<S: SecretStore> SessionManager<S> {
         ])
     }
 
+    /// Run `f` against `source` while holding the session lock (spec §10, phase 2): make sure the
+    /// source has a session (silently), call `f`; when `f` returns [`SessionError::SignedOut`],
+    /// re-authenticate silently once and call it again. The cookie jar is saved afterwards in
+    /// every case (Ans rotates its session cookie on every response). Returns `f`'s value and how
+    /// the session was obtained.
+    ///
+    /// `f` is called at most twice, so it takes captured data by reference
+    /// (`let url = &url; m.with_session(src, move |site| async move { site.http.get(url).await ... })`).
+    pub async fn with_session<T, F, Fut>(
+        &self,
+        source: Source,
+        mut f: F,
+    ) -> Result<(T, Renewal), SessionError>
+    where
+        F: FnMut(Site) -> Fut,
+        Fut: Future<Output = Result<T, SessionError>>,
+    {
+        let mut open = self.open().await?;
+        let result = self.run_with(&mut open, source, &mut f).await;
+        self.persist(&mut open)?;
+        result
+    }
+
+    async fn run_with<T, F, Fut>(
+        &self,
+        open: &mut Open,
+        source: Source,
+        f: &mut F,
+    ) -> Result<(T, Renewal), SessionError>
+    where
+        F: FnMut(Site) -> Fut,
+        Fut: Future<Output = Result<T, SessionError>>,
+    {
+        let renewal = self.prepare(open, source).await?;
+        match f(self.site(open, source)).await {
+            // only worth one silent renewal, and only if none happened just now
+            Err(SessionError::SignedOut) if renewal == Renewal::None => {
+                let renewal = self.renew(open, source).await?;
+                let value = f(self.site(open, source)).await?;
+                Ok((value, renewal))
+            }
+            other => Ok((other?, renewal)),
+        }
+    }
+
+    fn site(&self, open: &Open, source: Source) -> Site {
+        Site {
+            source,
+            http: open.http.clone(),
+            mijn_token: match source {
+                Source::Mijn => open.data.mijn_token.clone(),
+                _ => None,
+            },
+            ep: self.ep.clone(),
+        }
+    }
+
+    /// Cheap check before the first request: mijn needs a valid token; Ans and Brightspace need
+    /// any cookie for their host (whether it still works shows in the response).
+    async fn prepare(&self, open: &mut Open, source: Source) -> Result<Renewal, SessionError> {
+        let ready = match source {
+            Source::Mijn => open
+                .data
+                .mijn_token
+                .as_ref()
+                .is_some_and(|t| t.valid_for(TOKEN_MARGIN_SECS)),
+            Source::Ans => self.has_cookies(&open.http, &self.ep.ans),
+            Source::Brightspace => self.has_cookies(&open.http, &self.ep.brightspace),
+        };
+        if ready {
+            Ok(Renewal::None)
+        } else {
+            self.renew(open, source).await
+        }
+    }
+
+    /// Re-authenticate `source` without 2FA, or `LoginRequired`.
+    async fn renew(&self, open: &mut Open, source: Source) -> Result<Renewal, SessionError> {
+        let silent = Mode::<NoInteraction>::Silent;
+        let result = match source {
+            Source::Ans => login_ans(&open.http, &self.ep, &silent)
+                .await
+                .map(|()| Renewal::SilentAnsRelogin),
+            Source::Brightspace => login_brightspace(&open.http, &self.ep, &silent)
+                .await
+                .map(|()| Renewal::Silent),
+            Source::Mijn => self.ensure_mijn(open, true).await.map(|()| Renewal::Silent),
+        };
+        result.map_err(|e| login_required(self.dumped(e)))
+    }
+
+    fn has_cookies(&self, http: &Http, site: &url::Url) -> bool {
+        wh_http::cookie_names(http.cookies(), site).is_ok_and(|names| !names.is_empty())
+    }
+
     /// Make sure `source` has a working session, re-authenticating silently when possible.
     pub async fn ensure(&self, source: Source) -> Result<(), SessionError> {
         let mut open = self.open().await?;
@@ -318,7 +466,7 @@ impl<S: SecretStore> SessionManager<S> {
                 Err(e) => Err(e),
             },
             Source::Mijn => self
-                .ensure_mijn(&mut open)
+                .ensure_mijn(&mut open, false)
                 .await
                 .map_err(|e| login_required(self.dumped(e))),
         };
@@ -327,12 +475,15 @@ impl<S: SecretStore> SessionManager<S> {
         result
     }
 
-    async fn ensure_mijn(&self, open: &mut Open) -> Result<(), AuthError> {
-        if open
-            .data
-            .mijn_token
-            .as_ref()
-            .is_some_and(|t| t.valid_for(TOKEN_MARGIN_SECS))
+    /// A valid mijn token: kept when still valid (unless `force`), else refreshed, else a silent
+    /// authorize on the ADFS session.
+    async fn ensure_mijn(&self, open: &mut Open, force: bool) -> Result<(), AuthError> {
+        if !force
+            && open
+                .data
+                .mijn_token
+                .as_ref()
+                .is_some_and(|t| t.valid_for(TOKEN_MARGIN_SECS))
         {
             return Ok(());
         }
@@ -455,6 +606,41 @@ mod tests {
         Err(SessionError::Keychain("no secret service".into()))
     }
 
+    fn site(source: Source) -> Site {
+        Site {
+            source,
+            http: Http::with_empty_jar().unwrap(),
+            mijn_token: None,
+            ep: Endpoints::for_base(&"https://site.example/".parse().unwrap()),
+        }
+    }
+
+    fn page(url: &str, status: u16) -> Page {
+        Page {
+            url: url.parse().unwrap(),
+            status,
+            body: String::new(),
+        }
+    }
+
+    #[test]
+    fn signed_out_pages() {
+        let ans = site(Source::Ans);
+        assert!(ans.signed_out(&page("https://site.example/users/sign_in", 200)));
+        assert!(ans.signed_out(&page("https://site.example/x", 401)));
+        assert!(!ans.signed_out(&page("https://site.example/my/results", 200)));
+        assert!(!ans.signed_out(&page("https://site.example/x", 403)));
+        let bs = site(Source::Brightspace);
+        assert!(bs.signed_out(&page("https://site.example/d2l/login?x=1", 200)));
+        assert!(bs.signed_out(&page("https://sts.example/adfs/ls/", 200)));
+        // a course without a grades tool answers 403: not a lost session
+        assert!(!bs.signed_out(&page("https://site.example/d2l/api/le/1.0/1/grades", 403)));
+        let mijn = site(Source::Mijn);
+        assert!(mijn.signed_out(&page("https://api.example/graphql", 401)));
+        assert!(!mijn.signed_out(&page("https://api.example/graphql", 200)));
+        assert_eq!(mijn.endpoints().ans.as_str(), "https://site.example/");
+    }
+
     #[test]
     fn env_password_wins_over_keychain() {
         let pw = password_from(Some("from-env".into()), || {
PATCH
```


- [ ] **Step 4: Run the tests**

Run: `cargo test --workspace`
Expected: all pass — wh-session unit 19, `manager` 23 (others unchanged).

- [ ] **Step 5: Lint and commit**

Run: `cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings`

```bash
git add Cargo.lock crates/wh-session
git commit -m "feat(wh-session): with_session runs site requests under the session lock

Silent re-login and one retry on a signed-out answer; cookies are saved in every
case; Renewal tells the tool whether the browser's Ans session was ended.

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 5: Separate `login.lock`

Spec §10 "Phase 2, first task". `login` holds `<state_dir>/login.lock` for the whole interactive login, so a second login (another process, or the MCP job and the CLI) fails fast with `LoginInProgress` instead of starting a second push. While it is held, `with_session`, `ensure`, `status` and `logout` fail fast with `LoginInProgress` (instead of waiting 30 s on the session lock). The session lock is only taken briefly to load the session and to save the login's results. A `check()` takes and drops the login lock in an instant, so `login` waits up to 1 s for it before giving up.

**Files:**
- Modify: `crates/wh-session/src/store.rs`, `crates/wh-session/src/error.rs`, `crates/wh-session/src/lib.rs`, `crates/wh-session/src/manager.rs`
- Test: `crates/wh-session/tests/manager.rs` (append); unit test in `store.rs`

**Interfaces:**
- Consumes: `LockGuard`, `create_private_dir` (phase 1).
- Produces:
  - `pub struct LoginLock` with `new(dir: &Path) -> Self`, `async acquire(&self, wait: Duration) -> Result<LockGuard, SessionError>`, `check(&self) -> Result<(), SessionError>`; exported as `wh_session::LoginLock`
  - `SessionError::LoginInProgress`
  - `SessionManager::login` (signature unchanged) no longer holds the session lock while waiting for 2FA; private `load_for_login(&self, key) -> Result<SessionData>` and `save_login(&self, key, &mut SessionData, &Http) -> Result<()>`.

- [ ] **Step 1: Write the failing test**

```bash
git apply --ignore-whitespace <<'PATCH'
diff --git a/crates/wh-session/tests/manager.rs b/crates/wh-session/tests/manager.rs
index 1b246e0..1be81fa 100644
--- a/crates/wh-session/tests/manager.rs
+++ b/crates/wh-session/tests/manager.rs
@@ -849,3 +849,98 @@ async fn with_session_refreshes_an_expired_mijn_token() {
     let data = wh_session::SessionFile::new(dir.path()).load(&KEY).unwrap();
     assert_eq!(data.mijn_token.unwrap().access_token, "AT-NEW");
 }
+
+/// A login whose 2FA number is never approved.
+async fn mount_unapproved_login(server: &MockServer) {
+    let base = server.uri();
+    Mock::given(method("GET"))
+        .and(path("/saml/surf/index"))
+        .respond_with(redirect("/adfs/ls/?SAMLRequest=REQ"))
+        .mount(server)
+        .await;
+    Mock::given(method("GET"))
+        .and(path("/adfs/ls/"))
+        .respond_with(html(fixture("adfs_login.html", &base)))
+        .mount(server)
+        .await;
+    Mock::given(method("POST"))
+        .and(path("/adfs/ls/"))
+        .respond_with(html(fixture("adfs_mfa_number.html", &base)))
+        .mount(server)
+        .await;
+}
+
+#[tokio::test]
+async fn a_running_login_makes_everything_else_fail_fast() {
+    let server = MockServer::start().await;
+    mount_unapproved_login(&server).await;
+    let dir = tempfile::tempdir().unwrap();
+    let m = manager(&server, dir.path());
+    let rec = Rec::default();
+    let opts = AdfsOptions {
+        poll_interval: Duration::from_millis(20),
+        timeout: Duration::from_secs(4),
+        max_code_attempts: 3,
+    };
+    let first = m.login(&rec, &opts);
+    let others = async {
+        for _ in 0..300 {
+            if !rec.0.lock().unwrap().is_empty() {
+                break;
+            }
+            tokio::time::sleep(Duration::from_millis(10)).await;
+        }
+        assert_eq!(*rec.0.lock().unwrap(), vec!["79".to_string()]);
+        let started = std::time::Instant::now();
+        let second = m.login(&Rec::default(), &opts).await;
+        let status = m.status().await;
+        let ensure = m.ensure(Source::Ans).await;
+        let with = m.with_session(Source::Ans, |_site| async { Ok(()) }).await;
+        let logout = m.logout(false).await;
+        // the session lock itself is free while the login waits for the 2FA
+        let session_lock = wh_session::SessionFile::new(dir.path())
+            .lock(Duration::from_millis(100))
+            .await;
+        let took = started.elapsed();
+        (
+            second.map(|_| ()),
+            status.map(|_| ()),
+            ensure,
+            with.map(|_| ()),
+            logout,
+            session_lock.is_ok(),
+            took,
+        )
+    };
+    let (first, (second, status, ensure, with, logout, session_lock_free, took)) =
+        tokio::join!(first, others);
+    assert!(
+        matches!(
+            first,
+            Err(SessionError::Auth(wh_auth::AuthError::MfaTimeout(_)))
+        ),
+        "{first:?}"
+    );
+    for (what, r) in [
+        ("second login", second),
+        ("status", status),
+        ("ensure", ensure),
+        ("with_session", with),
+        ("logout", logout),
+    ] {
+        assert!(
+            matches!(r, Err(SessionError::LoginInProgress)),
+            "{what}: {r:?}"
+        );
+    }
+    assert!(session_lock_free);
+    // one second of grace for the second login, everything else at once
+    assert!(took < Duration::from_secs(2), "{took:?}");
+    // the second login started no 2FA of its own
+    assert_eq!(*rec.0.lock().unwrap(), vec!["79".to_string()]);
+    // after the login ended, calls work again
+    assert!(!matches!(
+        m.ensure(Source::Ans).await,
+        Err(SessionError::LoginInProgress)
+    ));
+}
PATCH
```


- [ ] **Step 2: Run it to see it fail**

Run: `cargo test -p wh-session --test manager a_running_login`
Expected: compile error `no variant named LoginInProgress`.

- [ ] **Step 3: Implement**

```bash
git apply --ignore-whitespace <<'PATCH'
diff --git a/crates/wh-session/src/error.rs b/crates/wh-session/src/error.rs
index 1292f6c..1fee1a6 100644
--- a/crates/wh-session/src/error.rs
+++ b/crates/wh-session/src/error.rs
@@ -23,6 +23,10 @@ pub enum SessionError {
     NoPassword,
     #[error("login required: run `windesheim-mcp login` (or call the `login` tool)")]
     LoginRequired,
+    #[error(
+        "a login is in progress and waits for 2FA (approve it in Microsoft Authenticator, or call `login_wait`); try again when it is done"
+    )]
+    LoginInProgress,
     #[error(
         "the site ended the session and a silent re-login did not help; run `windesheim-mcp login` (or call the `login` tool)"
     )]
diff --git a/crates/wh-session/src/lib.rs b/crates/wh-session/src/lib.rs
index f66ed16..5e6df74 100644
--- a/crates/wh-session/src/lib.rs
+++ b/crates/wh-session/src/lib.rs
@@ -14,4 +14,4 @@ pub use manager::{
 };
 pub use paths::{Config, Paths, normalize_account};
 pub use secrets::{KeyringStore, MemoryStore, SESSION_KEY, SecretStore, password_key};
-pub use store::{KeyFile, LockGuard, SessionData, SessionFile};
+pub use store::{KeyFile, LockGuard, LoginLock, SessionData, SessionFile};
diff --git a/crates/wh-session/src/manager.rs b/crates/wh-session/src/manager.rs
index c2ef55d..cecf65d 100644
--- a/crates/wh-session/src/manager.rs
+++ b/crates/wh-session/src/manager.rs
@@ -14,9 +14,11 @@ use wh_http::{Http, Page, jar_from_json, jar_to_json};
 
 use crate::error::SessionError;
 use crate::secrets::{SESSION_KEY, SecretStore, password_key};
-use crate::store::{KeyFile, LockGuard, SessionData, SessionFile};
+use crate::store::{KeyFile, LockGuard, LoginLock, SessionData, SessionFile};
 
 const LOCK_WAIT: Duration = Duration::from_secs(30);
+/// How long a login waits for `login.lock` (only ever held briefly, unless another login runs).
+const LOGIN_LOCK_WAIT: Duration = Duration::from_secs(1);
 const TOKEN_MARGIN_SECS: u64 = 120;
 
 #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
@@ -158,6 +160,7 @@ pub struct SessionManager<S: SecretStore> {
     secrets: S,
     state_dir: PathBuf,
     file: SessionFile,
+    login_lock: LoginLock,
     key_file: KeyFile,
     /// Set once `key()` had to fall back to the key file.
     key_file_used: AtomicBool,
@@ -202,6 +205,7 @@ impl<S: SecretStore> SessionManager<S> {
             secrets,
             state_dir: state_dir.to_path_buf(),
             file: SessionFile::new(state_dir),
+            login_lock: LoginLock::new(state_dir),
             key_file: KeyFile::new(state_dir),
             key_file_used: AtomicBool::new(false),
             ep,
@@ -266,7 +270,9 @@ impl<S: SecretStore> SessionManager<S> {
         self.key_file.load_or_create()
     }
 
+    /// Lock and load the session; fails fast while an interactive login runs.
     async fn open(&self) -> Result<Open, SessionError> {
+        self.login_lock.check()?;
         let guard = self.file.lock(LOCK_WAIT).await?;
         let key = self.key()?;
         let data = self.file.load(&key)?;
@@ -290,51 +296,51 @@ impl<S: SecretStore> SessionManager<S> {
 
     /// Full login with 2FA: Ans first (sets up the ADFS session), then Brightspace silently and
     /// mijn.windesheim on that session (Entra's own 2FA, if it ever asks, goes to `handler`).
+    ///
+    /// Holds `login.lock` throughout, so a second login fails fast with `LoginInProgress` (no
+    /// second push). The session lock is only taken to load the session and to save the result,
+    /// so it is not held while the user approves the 2FA.
     pub async fn login<H: MfaHandler>(
         &self,
         handler: &H,
         opts: &AdfsOptions,
     ) -> Result<Vec<SourceStatus>, SessionError> {
-        // a corrupt or undecryptable session file must not block re-authentication
-        let mut open = match self.open().await {
-            Err(SessionError::Corrupt) => {
-                let guard = self.file.lock(LOCK_WAIT).await?;
-                Self::open_with(guard, self.key()?, SessionData::default())?
-            }
-            other => other?,
-        };
+        let _login = self.login_lock.acquire(LOGIN_LOCK_WAIT).await?;
+        let key = self.key()?;
+        let mut data = self.load_for_login(&key).await?;
+        let http = Http::new(jar_from_json(&data.cookies)?)?;
         let creds = self.credentials()?;
         let mode = Mode::Interactive {
             creds: &creds,
             handler,
             opts,
         };
-        let ans = login_ans(&open.http, &self.ep, &mode)
+        let ans = login_ans(&http, &self.ep, &mode)
             .await
             .map_err(|e| self.dumped(e));
         if ans.is_ok() {
-            open.data.logged_in_at = Some(now());
+            data.logged_in_at = Some(now());
         }
         // save even on failure: a half-finished ADFS session is still useful for a retry
-        self.persist(&mut open)?;
+        self.save_login(&key, &mut data, &http).await?;
         ans?;
 
         let silent = Mode::<NoInteraction>::Silent;
-        let bs = login_brightspace(&open.http, &self.ep, &silent)
+        let bs = login_brightspace(&http, &self.ep, &silent)
             .await
             .map_err(|e| self.dumped(e));
         // interactive: should Entra ask for its own 2FA, the user is still there to answer it
-        let mijn = entra::authorize(&open.http, &self.ep, &self.ep.mijn, &self.account, &mode)
+        let mijn = entra::authorize(&http, &self.ep, &self.ep.mijn, &self.account, &mode)
             .await
             .map_err(|e| self.dumped(e));
         let mijn_state = match mijn {
             Ok(token) => {
-                open.data.mijn_token = Some(token);
+                data.mijn_token = Some(token);
                 SourceState::Active
             }
             Err(e) => SourceState::from_auth(&Err(e)),
         };
-        self.persist(&mut open)?;
+        self.save_login(&key, &mut data, &http).await?;
         Ok(vec![
             SourceStatus {
                 source: Source::Ans,
@@ -351,6 +357,28 @@ impl<S: SecretStore> SessionManager<S> {
         ])
     }
 
+    /// Load the session for a login under the session lock, released right away. A corrupt or
+    /// undecryptable file must not block re-authentication: start from an empty session.
+    async fn load_for_login(&self, key: &[u8; 32]) -> Result<SessionData, SessionError> {
+        let _guard = self.file.lock(LOCK_WAIT).await?;
+        match self.file.load(key) {
+            Err(SessionError::Corrupt) => Ok(SessionData::default()),
+            other => other,
+        }
+    }
+
+    /// Save a login's cookies and data under the session lock.
+    async fn save_login(
+        &self,
+        key: &[u8; 32],
+        data: &mut SessionData,
+        http: &Http,
+    ) -> Result<(), SessionError> {
+        let _guard = self.file.lock(LOCK_WAIT).await?;
+        data.cookies = jar_to_json(http.cookies())?;
+        self.file.save(key, data)
+    }
+
     /// Run `f` against `source` while holding the session lock (spec §10, phase 2): make sure the
     /// source has a session (silently), call `f`; when `f` returns [`SessionError::SignedOut`],
     /// re-authenticate silently once and call it again. The cookie jar is saved afterwards in
@@ -589,6 +617,8 @@ impl<S: SecretStore> SessionManager<S> {
 
     /// Remove the session file under the session lock, so a concurrent login cannot resurrect it.
     pub async fn logout(&self, forget_password: bool) -> Result<(), SessionError> {
+        // a running login would write the session again when it finishes
+        self.login_lock.check()?;
         let _guard = self.file.lock(LOCK_WAIT).await?;
         self.file.remove()?;
         if forget_password {
diff --git a/crates/wh-session/src/store.rs b/crates/wh-session/src/store.rs
index 3fe5239..5ead0bd 100644
--- a/crates/wh-session/src/store.rs
+++ b/crates/wh-session/src/store.rs
@@ -117,6 +117,61 @@ impl SessionFile {
     }
 }
 
+/// `login.lock` in the state dir: held for the whole interactive login, so only one login (one
+/// 2FA push) runs at a time across processes, while the session lock stays free. Everything
+/// else fails fast with [`SessionError::LoginInProgress`] while it is held.
+pub struct LoginLock {
+    path: PathBuf,
+}
+
+impl LoginLock {
+    pub fn new(dir: &Path) -> Self {
+        Self {
+            path: dir.join("login.lock"),
+        }
+    }
+
+    fn try_lock(&self) -> Result<Option<LockGuard>, SessionError> {
+        if let Some(dir) = self.path.parent() {
+            create_private_dir(dir)?;
+        }
+        let file = OpenOptions::new()
+            .create(true)
+            .truncate(false)
+            .write(true)
+            .open(&self.path)?;
+        match file.try_lock() {
+            Ok(()) => Ok(Some(LockGuard { _file: file })),
+            Err(TryLockError::WouldBlock) => Ok(None),
+            Err(TryLockError::Error(e)) => Err(e.into()),
+        }
+    }
+
+    /// Take the lock for a login. Waits at most `wait` (a [`check`](Self::check) holds it for an
+    /// instant), then `LoginInProgress`.
+    pub async fn acquire(&self, wait: Duration) -> Result<LockGuard, SessionError> {
+        let deadline = Instant::now() + wait;
+        loop {
+            if let Some(guard) = self.try_lock()? {
+                return Ok(guard);
+            }
+            if Instant::now() >= deadline {
+                return Err(SessionError::LoginInProgress);
+            }
+            tokio::time::sleep(Duration::from_millis(20)).await;
+        }
+    }
+
+    /// `LoginInProgress` while a login holds the lock; otherwise `Ok` (the lock is released
+    /// again at once).
+    pub fn check(&self) -> Result<(), SessionError> {
+        match self.try_lock()? {
+            Some(_guard) => Ok(()),
+            None => Err(SessionError::LoginInProgress),
+        }
+    }
+}
+
 /// The session key on systems without a usable keychain: 32 random bytes in `session.key` in
 /// the state dir, owner-only (0600 on unix).
 pub struct KeyFile {
@@ -310,6 +365,26 @@ mod tests {
         b.lock(Duration::from_millis(120)).await.unwrap();
     }
 
+    #[tokio::test]
+    async fn login_lock_is_exclusive_and_checkable() {
+        let dir = tempfile::tempdir().unwrap();
+        let a = LoginLock::new(dir.path());
+        let b = LoginLock::new(dir.path());
+        a.check().unwrap();
+        let guard = a.acquire(Duration::from_millis(50)).await.unwrap();
+        assert!(dir.path().join("login.lock").exists());
+        assert!(matches!(b.check(), Err(SessionError::LoginInProgress)));
+        let started = Instant::now();
+        assert!(matches!(
+            b.acquire(Duration::from_millis(100)).await,
+            Err(SessionError::LoginInProgress)
+        ));
+        assert!(started.elapsed() >= Duration::from_millis(100));
+        drop(guard);
+        b.check().unwrap();
+        b.acquire(Duration::from_millis(50)).await.unwrap();
+    }
+
     #[test]
     fn key_file_is_created_once_and_reused() {
         let dir = tempfile::tempdir().unwrap();
PATCH
```


- [ ] **Step 4: Run the tests**

Run: `cargo test --workspace`
Expected: all pass — wh-session unit 20, `manager` 24 (the lock test takes about 4 s: it waits for the first login's 2FA timeout).

- [ ] **Step 5: Lint and commit**

Run: `cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings`

```bash
git add crates/wh-session
git commit -m "feat(wh-session): login.lock so a running login makes other calls fail fast

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 6: MCP server crate `wh-mcp` and `windesheim-mcp serve`

Decisions: an explicit `serve` subcommand (no TTY auto-detection); the README config uses `windesheim-mcp serve`. The server starts without a configured account; its tools then say to run `setup`. MCP Tasks extension: deferred (YAGNI for 2a); `login` + `login_wait` cover clients without tasks, as the spec's fallback describes.

Login job (one per server): `login` starts it (or reuses the running one) and returns as soon as the first step needs the student (number, approve, call, code) or the login finished/failed — at most `step_wait` (25 s). A `code_required` step is elicited right away when the client supports form elicitation; otherwise the result says to call `login_code`. `login_wait` waits (at most `wait`, 60 s) until the step changes from the one at the call (a new number, a code request, done, failed); a pending `code_required` or a finished job returns at once. `login_code(code)` hands the code over and waits like `login`. The number also goes to a desktop notification (never stdout).

Tool annotations: `login` and `login_code` — not read-only, not destructive, not idempotent, open world; `login_wait` and `status` — read-only, open world; `logout` — not read-only, not destructive, idempotent, closed world.

**Files:**
- Create: `crates/wh-mcp/Cargo.toml`, `crates/wh-mcp/src/lib.rs`, `crates/wh-mcp/src/output.rs`, `crates/wh-mcp/src/job.rs`, `crates/wh-mcp/src/server.rs`
- Modify: `Cargo.toml`, `crates/wh-session/src/secrets.rs`, `crates/windesheim-mcp/Cargo.toml`, `crates/windesheim-mcp/src/main.rs`, `crates/windesheim-mcp/src/commands.rs`, `README.md`

**Interfaces:**
- Consumes: `SessionManager::{login, status, logout, account}`, `SessionError::LoginInProgress` (Task 5), `MfaHandler`/`MfaPrompt` (Task 2), `SourceStatus`/`Status` (phase 1).
- Produces:
  - `impl<T: SecretStore + ?Sized> SecretStore for Arc<T>` (wh-session)
  - `wh_mcp::{DynStore = Arc<dyn SecretStore>, Manager = SessionManager<DynStore>}`
  - `pub struct ServerOptions { pub adfs: AdfsOptions, pub notify: bool, pub step_wait: Duration, pub wait: Duration }` (`Default`: 150 s ADFS timeout, notify on, 25 s, 60 s)
  - `#[derive(Clone)] pub struct WhServer` with `new(manager: Option<Manager>, opts: ServerOptions) -> Self`; tools `login`, `login_wait`, `login_code { code: String }`, `status`, `logout { forget_password: bool = false }`; `pub const INSTRUCTIONS: &str`
  - `pub async fn serve_stdio(manager: Option<Manager>, opts: ServerOptions) -> Result<(), Box<dyn Error + Send + Sync>>`
  - `wh_mcp::job::{Progress { Working, Prompt(MfaPrompt), CodeRequired(Option<String>), Finished(Result<Vec<SourceStatus>, String>) }, LoginJob { start(Arc<Manager>, AdfsOptions, notify: bool) -> Self, snapshot() -> Progress, is_finished() -> bool, async wait_until(Duration, impl Fn(&Progress) -> bool) -> Progress, async next_step(Duration) -> Progress, send_code(&str) -> Result<(), String> }}`
  - `wh_mcp::output::{LoginState { Idle, Working, ApproveNumber, Approve, AnswerCall, CodeRequired, Done, Failed }, LoginOutput { state, number, instructions, sources, error, message }, SourceOut { source, state, message }, StatusOutput { account, logged_in_at, login_in_progress, sources, message }, LogoutOutput { session_removed, password_forgotten, message }}` — all `Serialize + Deserialize + JsonSchema`, object roots
  - CLI: `windesheim-mcp serve`; `commands::serve() -> CliResult`

- [ ] **Step 1: A shared secret store is a store** (the server holds `Arc<dyn SecretStore>`; includes a unit test):

```bash
git apply --ignore-whitespace <<'PATCH'
diff --git a/crates/wh-session/src/secrets.rs b/crates/wh-session/src/secrets.rs
index d5d0359..e1b9089 100644
--- a/crates/wh-session/src/secrets.rs
+++ b/crates/wh-session/src/secrets.rs
@@ -17,6 +17,21 @@ pub trait SecretStore: Send + Sync {
     fn delete(&self, key: &str) -> Result<(), SessionError>;
 }
 
+/// A shared store (e.g. `Arc<dyn SecretStore>` in the MCP server) is a store too.
+impl<T: SecretStore + ?Sized> SecretStore for std::sync::Arc<T> {
+    fn get(&self, key: &str) -> Result<Option<Vec<u8>>, SessionError> {
+        (**self).get(key)
+    }
+
+    fn set(&self, key: &str, value: &[u8]) -> Result<(), SessionError> {
+        (**self).set(key, value)
+    }
+
+    fn delete(&self, key: &str) -> Result<(), SessionError> {
+        (**self).delete(key)
+    }
+}
+
 pub struct KeyringStore {
     service: String,
 }
@@ -94,3 +109,17 @@ impl SecretStore for MemoryStore {
         Ok(())
     }
 }
+
+#[cfg(test)]
+mod tests {
+    use super::*;
+
+    #[test]
+    fn shared_store_delegates() {
+        let store: std::sync::Arc<dyn SecretStore> = std::sync::Arc::new(MemoryStore::default());
+        store.set("k", b"v").unwrap();
+        assert_eq!(store.get("k").unwrap(), Some(b"v".to_vec()));
+        store.delete("k").unwrap();
+        assert_eq!(store.get("k").unwrap(), None);
+    }
+}
PATCH
```


Run: `cargo test -p wh-session --lib secrets`
Expected: `shared_store_delegates ... ok`.

- [ ] **Step 2: Workspace and crate manifest** (cargo cannot load the workspace again until Step 5 has created `crates/wh-mcp/src/lib.rs`; do Steps 2–5 before running cargo):

```bash
git apply --ignore-whitespace <<'PATCH'
diff --git a/Cargo.toml b/Cargo.toml
index c612450..a07a67a 100644
--- a/Cargo.toml
+++ b/Cargo.toml
@@ -1,6 +1,12 @@
 [workspace]
 resolver = "3"
-members = ["crates/wh-http", "crates/wh-auth", "crates/wh-session", "crates/windesheim-mcp"]
+members = [
+    "crates/wh-http",
+    "crates/wh-auth",
+    "crates/wh-session",
+    "crates/wh-mcp",
+    "crates/windesheim-mcp",
+]
 
 [workspace.package]
 version = "2.0.0-alpha.1"
@@ -13,7 +19,8 @@ repository = "https://github.com/SilkePilon/windesheim-mcp"
 wh-http = { path = "crates/wh-http" }
 wh-auth = { path = "crates/wh-auth" }
 wh-session = { path = "crates/wh-session" }
-tokio = { version = "1.54", features = ["macros", "rt-multi-thread", "time"] }
+wh-mcp = { path = "crates/wh-mcp" }
+tokio = { version = "1.54", features = ["macros", "rt-multi-thread", "time", "sync"] }
 reqwest = { version = "0.13", default-features = false, features = ["rustls", "cookies", "form", "json", "query"] }
 reqwest_cookie_store = "0.10"
 cookie_store = "0.22"
@@ -32,6 +39,8 @@ clap = { version = "4.6", features = ["derive"] }
 directories = "6"
 rpassword = "7"
 notify-rust = "4"
+rmcp = { version = "3.12", features = ["server", "macros", "schemars", "elicitation", "transport-io"] }
+schemars = "1.2"
 wiremock = "0.6"
 tempfile = "3"
 
PATCH
```


`crates/wh-mcp/Cargo.toml`:

```toml
[package]
name = "wh-mcp"
version.workspace = true
edition.workspace = true
rust-version.workspace = true
license.workspace = true
publish = false

[dependencies]
wh-auth.workspace = true
wh-session.workspace = true
rmcp.workspace = true
schemars.workspace = true
serde.workspace = true
serde_json.workspace = true
tokio.workspace = true
notify-rust.workspace = true

[dev-dependencies]
rmcp = { workspace = true, features = ["client"] }
wiremock.workspace = true
tempfile.workspace = true

[lints]
workspace = true
```


- [ ] **Step 3: Structured outputs** (with the mapping test):

`crates/wh-mcp/src/output.rs`:

```rust
//! Structured tool results (`outputSchema` + `structuredContent`).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use wh_auth::MfaPrompt;
use wh_session::{SourceState, SourceStatus, Status};

use crate::job::Progress;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LoginState {
    /// No login is running in this server.
    Idle,
    /// Signing in; nothing to do yet.
    Working,
    /// The student enters `number` in Microsoft Authenticator and approves.
    ApproveNumber,
    /// The student approves the sign-in in Microsoft Authenticator.
    Approve,
    /// The student answers the phone call and presses #.
    AnswerCall,
    /// A verification code is needed: call `login_code`.
    CodeRequired,
    Done,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SourceOut {
    /// `ans`, `brightspace` or `mijn`.
    pub source: String,
    /// `active`, `renewable` (renews without 2FA), `login_required` or `error`.
    pub state: String,
    /// The error, for state `error`.
    pub message: Option<String>,
}

impl From<&SourceStatus> for SourceOut {
    fn from(s: &SourceStatus) -> Self {
        let (state, message) = match &s.state {
            SourceState::Active => ("active", None),
            SourceState::Renewable => ("renewable", None),
            SourceState::LoginRequired => ("login_required", None),
            SourceState::Error { message } => ("error", Some(message.clone())),
        };
        Self {
            source: s.source.as_str().to_owned(),
            state: state.to_owned(),
            message,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LoginOutput {
    pub state: LoginState,
    /// The number to enter in Microsoft Authenticator (state `approve_number`).
    pub number: Option<String>,
    /// Windesheim's or Microsoft's own instruction text, when there is one.
    pub instructions: Option<String>,
    /// Per source, once the login is done.
    pub sources: Vec<SourceOut>,
    /// What went wrong (state `failed`).
    pub error: Option<String>,
    /// What to tell the student and what to call next.
    pub message: String,
}

impl LoginOutput {
    fn new(state: LoginState, message: impl Into<String>) -> Self {
        Self {
            state,
            number: None,
            instructions: None,
            sources: Vec::new(),
            error: None,
            message: message.into(),
        }
    }

    pub fn idle() -> Self {
        Self::new(
            LoginState::Idle,
            "No login is running in this server. Call `login` to start one.",
        )
    }

    pub fn from_progress(progress: &Progress) -> Self {
        match progress {
            Progress::Working => Self::new(
                LoginState::Working,
                "Signing in to Windesheim. Call `login_wait` for the next step.",
            ),
            Progress::Prompt(MfaPrompt::Number(n)) => Self {
                number: Some(n.clone()),
                ..Self::new(
                    LoginState::ApproveNumber,
                    format!(
                        "Tell the student to open Microsoft Authenticator, enter {n} and approve \
                         (within about a minute). Then call `login_wait`."
                    ),
                )
            },
            Progress::Prompt(MfaPrompt::Approve { instructions }) => Self {
                instructions: instructions.clone(),
                ..Self::new(
                    LoginState::Approve,
                    "Tell the student to approve the sign-in in Microsoft Authenticator. Then \
                     call `login_wait`.",
                )
            },
            Progress::Prompt(MfaPrompt::Call { instructions }) => Self {
                instructions: instructions.clone(),
                ..Self::new(
                    LoginState::AnswerCall,
                    "Tell the student to answer the phone call from Microsoft and press #. Then \
                     call `login_wait`.",
                )
            },
            Progress::CodeRequired(instructions) => Self {
                instructions: instructions.clone(),
                ..Self::new(
                    LoginState::CodeRequired,
                    "Ask the student for the verification code (from the authenticator app, a \
                     hardware token or a text message) and call `login_code` with it.",
                )
            },
            Progress::Finished(Ok(sources)) => Self {
                sources: sources.iter().map(SourceOut::from).collect(),
                ..Self::new(LoginState::Done, "Logged in to Windesheim.")
            },
            Progress::Finished(Err(error)) => Self {
                error: Some(error.clone()),
                ..Self::new(LoginState::Failed, format!("Login failed: {error}"))
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StatusOutput {
    pub account: String,
    /// Unix seconds of the last full login with 2FA.
    pub logged_in_at: Option<u64>,
    /// A login is waiting for 2FA; sources are not checked meanwhile.
    pub login_in_progress: bool,
    pub sources: Vec<SourceOut>,
    pub message: String,
}

impl StatusOutput {
    pub fn from_status(status: &Status) -> Self {
        let needs_login = status
            .sources
            .iter()
            .any(|s| s.state == SourceState::LoginRequired);
        Self {
            account: status.account.clone(),
            logged_in_at: status.logged_in_at,
            login_in_progress: false,
            sources: status.sources.iter().map(SourceOut::from).collect(),
            message: if needs_login {
                "Some sources need a login with 2FA: call `login`.".into()
            } else {
                "Every source works or renews without 2FA.".into()
            },
        }
    }

    pub fn login_in_progress(account: &str) -> Self {
        Self {
            account: account.to_owned(),
            logged_in_at: None,
            login_in_progress: true,
            sources: Vec::new(),
            message: "A login is waiting for 2FA; call `login_wait`.".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LogoutOutput {
    pub session_removed: bool,
    pub password_forgotten: bool,
    pub message: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use wh_session::Source;

    #[test]
    fn progress_maps_to_login_output() {
        let out = LoginOutput::from_progress(&Progress::Prompt(MfaPrompt::Number("79".into())));
        assert_eq!(out.state, LoginState::ApproveNumber);
        assert_eq!(out.number.as_deref(), Some("79"));
        assert!(out.message.contains("enter 79"), "{}", out.message);

        let out = LoginOutput::from_progress(&Progress::CodeRequired(Some("sms".into())));
        assert_eq!(out.state, LoginState::CodeRequired);
        assert_eq!(out.instructions.as_deref(), Some("sms"));
        assert!(out.message.contains("login_code"));

        let out = LoginOutput::from_progress(&Progress::Finished(Ok(vec![SourceStatus {
            source: Source::Mijn,
            state: SourceState::Error {
                message: "boom".into(),
            },
        }])));
        assert_eq!(out.state, LoginState::Done);
        assert_eq!(
            out.sources,
            vec![SourceOut {
                source: "mijn".into(),
                state: "error".into(),
                message: Some("boom".into())
            }]
        );

        let out = LoginOutput::from_progress(&Progress::Finished(Err("denied".into())));
        assert_eq!(out.state, LoginState::Failed);
        assert_eq!(out.error.as_deref(), Some("denied"));

        let json = serde_json::to_value(LoginOutput::idle()).unwrap();
        assert_eq!(json["state"], "idle");
    }
}
```


- [ ] **Step 4: The login job**

`crates/wh-mcp/src/job.rs`:

```rust
//! The interactive login as a background job inside the server (one at a time): tools start it,
//! wait for its next step and hand it a verification code.

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{Mutex, mpsc, watch};
use tokio::task::JoinHandle;
use wh_auth::{AdfsOptions, MfaHandler, MfaPrompt};
use wh_session::SourceStatus;

use crate::Manager;

/// Where the login is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Progress {
    /// Signing in; nothing for the student to do.
    Working,
    /// The student must act in Authenticator or on the phone.
    Prompt(MfaPrompt),
    /// A verification code is needed (with the page's instructions or the last error).
    CodeRequired(Option<String>),
    /// Done: per-source result, or the error text.
    Finished(Result<Vec<SourceStatus>, String>),
}

/// The 2FA side of a job: publishes prompts, waits for a code from `login_code`/elicitation.
struct JobMfa {
    progress: watch::Sender<Progress>,
    codes: Mutex<mpsc::Receiver<String>>,
    notify: bool,
}

impl MfaHandler for JobMfa {
    fn on_prompt(&self, prompt: &MfaPrompt) {
        self.progress.send_replace(Progress::Prompt(prompt.clone()));
        if self.notify {
            notify(prompt);
        }
    }

    async fn ask_code(&self, instructions: Option<&str>) -> Option<String> {
        self.progress
            .send_replace(Progress::CodeRequired(instructions.map(str::to_owned)));
        self.codes.lock().await.recv().await
    }
}

/// A desktop notification (never stdout: that is the MCP transport).
fn notify(prompt: &MfaPrompt) {
    let (summary, body) = match prompt {
        MfaPrompt::Number(n) => (
            format!("Windesheim 2FA: {n}"),
            format!("Enter {n} in Microsoft Authenticator and approve."),
        ),
        MfaPrompt::Approve { instructions } => (
            "Windesheim 2FA".to_owned(),
            instructions
                .clone()
                .unwrap_or_else(|| "Approve the sign-in in Microsoft Authenticator.".into()),
        ),
        MfaPrompt::Call { instructions } => (
            "Windesheim 2FA: phone call".to_owned(),
            instructions
                .clone()
                .unwrap_or_else(|| "Answer the call from Microsoft and press #.".into()),
        ),
    };
    // D-Bus / OS calls block: keep them off the async worker threads
    tokio::task::spawn_blocking(move || {
        let _ = notify_rust::Notification::new()
            .summary(&summary)
            .body(&body)
            .show();
    });
}

pub struct LoginJob {
    progress: watch::Sender<Progress>,
    codes: mpsc::Sender<String>,
    task: JoinHandle<()>,
}

impl LoginJob {
    /// Start `manager.login` in the background.
    pub fn start(manager: Arc<Manager>, opts: AdfsOptions, notify: bool) -> Self {
        let (progress, _) = watch::channel(Progress::Working);
        let (codes, code_rx) = mpsc::channel(1);
        let mfa = JobMfa {
            progress: progress.clone(),
            codes: Mutex::new(code_rx),
            notify,
        };
        let task = tokio::spawn(async move {
            let result = manager.login(&mfa, &opts).await.map_err(|e| e.to_string());
            mfa.progress.send_replace(Progress::Finished(result));
        });
        Self {
            progress,
            codes,
            task,
        }
    }

    /// The current step; a job whose task ended without a result counts as failed.
    pub fn snapshot(&self) -> Progress {
        let current = self.progress.borrow().clone();
        if !matches!(current, Progress::Finished(_)) && self.task.is_finished() {
            return Progress::Finished(Err("the login stopped unexpectedly".into()));
        }
        current
    }

    pub fn is_finished(&self) -> bool {
        matches!(self.snapshot(), Progress::Finished(_))
    }

    /// Wait until `ready` holds for the step, the job finishes, or `max` has passed; returns the
    /// step at that moment.
    pub async fn wait_until(&self, max: Duration, ready: impl Fn(&Progress) -> bool) -> Progress {
        let mut rx = self.progress.subscribe();
        let deadline = tokio::time::Instant::now() + max;
        loop {
            rx.borrow_and_update();
            let current = self.snapshot();
            if ready(&current) || matches!(current, Progress::Finished(_)) {
                return current;
            }
            // a finished task drops no sender (we hold one), so also wake up now and then
            let tick = (tokio::time::Instant::now() + Duration::from_millis(250)).min(deadline);
            if tokio::time::timeout_at(tick, rx.changed()).await.is_err()
                && tokio::time::Instant::now() >= deadline
            {
                return self.snapshot();
            }
        }
    }

    /// The next step the student has to act on (or the end): skips `Working`.
    pub async fn next_step(&self, max: Duration) -> Progress {
        self.wait_until(max, |p| !matches!(p, Progress::Working))
            .await
    }

    /// Hand a verification code to the waiting login.
    pub fn send_code(&self, code: &str) -> Result<(), String> {
        let code: String = code.split_whitespace().collect();
        if code.is_empty() {
            return Err("the verification code is empty".into());
        }
        if !matches!(self.snapshot(), Progress::CodeRequired(_)) {
            return Err("the login is not asking for a verification code right now".into());
        }
        // `Working` first, so the next wait does not see the old `CodeRequired`
        self.progress.send_replace(Progress::Working);
        self.codes
            .try_send(code)
            .map_err(|_| "the login is not asking for a verification code right now".to_string())
    }
}

impl Drop for LoginJob {
    fn drop(&mut self) {
        self.task.abort();
    }
}
```


- [ ] **Step 5: The server and the crate root**

`crates/wh-mcp/src/server.rs`:

```rust
//! The rmcp server and its session tools.

use std::sync::Arc;
use std::time::Duration;

use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::model::{Implementation, ServerCapabilities, ServerConfig};
use rmcp::service::{RequestContext, RoleServer};
use rmcp::{ServerHandler, ServiceExt, elicit_safe, schemars, tool, tool_handler, tool_router};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;
use wh_auth::AdfsOptions;
use wh_session::SessionError;

use crate::Manager;
use crate::job::{LoginJob, Progress};
use crate::output::{LoginOutput, LogoutOutput, StatusOutput};

pub const INSTRUCTIONS: &str = "Windesheim (Ans, Brightspace, mijn.windesheim.nl) for the student \
who set up this server. Sessions renew without 2FA whenever possible. When a tool says a login is \
required, call `login`. Its result says what the student must do: enter `number` in Microsoft \
Authenticator (tell them the number right away), approve the sign-in, answer a phone call, or \
give a verification code. Then call `login_wait` until `state` is `done` or `failed` (each call \
waits up to a minute). When `state` is `code_required`, ask the student for the code and call \
`login_code`. Never ask for the Windesheim password: `windesheim-mcp setup` stores it.";

const NO_ACCOUNT: &str =
    "no Windesheim account is configured; the student runs `windesheim-mcp setup` in a terminal";

#[derive(Debug, Clone)]
pub struct ServerOptions {
    pub adfs: AdfsOptions,
    /// Show a desktop notification with the 2FA number.
    pub notify: bool,
    /// How long `login` and `login_code` wait for the next step.
    pub step_wait: Duration,
    /// How long one `login_wait` call waits.
    pub wait: Duration,
}

impl Default for ServerOptions {
    fn default() -> Self {
        Self {
            adfs: AdfsOptions::default(),
            notify: true,
            step_wait: Duration::from_secs(25),
            wait: Duration::from_secs(60),
        }
    }
}

struct Inner {
    manager: Option<Arc<Manager>>,
    opts: ServerOptions,
    /// The current or last login job of this server.
    job: Mutex<Option<Arc<LoginJob>>>,
}

#[derive(Clone)]
pub struct WhServer {
    tool_router: ToolRouter<WhServer>,
    inner: Arc<Inner>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct CodeArgs {
    /// The verification code from the authenticator app, hardware token or text message.
    pub code: String,
}

#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
pub struct LogoutArgs {
    /// Also remove the stored password (default: keep it).
    #[serde(default)]
    pub forget_password: bool,
}

/// The form asked through elicitation when the login needs a code.
#[derive(Debug, Serialize, Deserialize, schemars::JsonSchema)]
pub struct CodeInput {
    /// Verification code (6 digits)
    pub code: String,
}
elicit_safe!(CodeInput);

#[tool_router]
impl WhServer {
    /// `manager` is `None` when no account is configured (every tool then says to run setup).
    pub fn new(manager: Option<Manager>, opts: ServerOptions) -> Self {
        Self {
            tool_router: Self::tool_router(),
            inner: Arc::new(Inner {
                manager: manager.map(Arc::new),
                opts,
                job: Mutex::new(None),
            }),
        }
    }

    fn manager(&self) -> Result<&Arc<Manager>, String> {
        self.inner
            .manager
            .as_ref()
            .ok_or_else(|| NO_ACCOUNT.to_owned())
    }

    async fn current_job(&self) -> Option<Arc<LoginJob>> {
        self.inner.job.lock().await.clone()
    }

    #[tool(
        description = "Log in to Windesheim with 2FA. Starts the login (or reports the one \
                       already running) and returns as soon as the student has to act: a number \
                       to enter in Microsoft Authenticator, a sign-in to approve, a phone call to \
                       answer, or a verification code. Then call `login_wait`.",
        annotations(
            title = "Log in to Windesheim",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn login(&self, ctx: RequestContext<RoleServer>) -> Result<Json<LoginOutput>, String> {
        let manager = self.manager()?.clone();
        let job = {
            let mut slot = self.inner.job.lock().await;
            match slot.as_ref() {
                Some(job) if !job.is_finished() => job.clone(),
                _ => {
                    let job = Arc::new(LoginJob::start(
                        manager,
                        self.inner.opts.adfs.clone(),
                        self.inner.opts.notify,
                    ));
                    *slot = Some(job.clone());
                    job
                }
            }
        };
        let mut step = job.next_step(self.inner.opts.step_wait).await;
        // a client with form elicitation asks the student for the code right here
        if let Progress::CodeRequired(instructions) = &step
            && let Some(code) = elicit_code(&ctx, instructions.as_deref()).await
        {
            job.send_code(&code)?;
            step = job.next_step(self.inner.opts.step_wait).await;
        }
        Ok(Json(LoginOutput::from_progress(&step)))
    }

    #[tool(
        description = "Wait (up to a minute) for the running login's next step: done, failed, a \
                       new number, or a verification code to ask for.",
        annotations(
            title = "Wait for the login",
            read_only_hint = true,
            open_world_hint = true
        )
    )]
    async fn login_wait(&self) -> Result<Json<LoginOutput>, String> {
        let Some(job) = self.current_job().await else {
            return Ok(Json(LoginOutput::idle()));
        };
        let start = job.snapshot();
        let step = match start {
            // the student has to act first; waiting would not change anything
            Progress::CodeRequired(_) | Progress::Finished(_) => start,
            _ => {
                job.wait_until(self.inner.opts.wait, |p| {
                    *p != start && !matches!(p, Progress::Working)
                })
                .await
            }
        };
        Ok(Json(LoginOutput::from_progress(&step)))
    }

    #[tool(
        description = "Give the running login the verification code the student entered (from \
                       the authenticator app, a hardware token or a text message).",
        annotations(
            title = "Enter the 2FA code",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn login_code(
        &self,
        Parameters(args): Parameters<CodeArgs>,
    ) -> Result<Json<LoginOutput>, String> {
        let job = self
            .current_job()
            .await
            .ok_or("no login is running; call `login` first")?;
        job.send_code(&args.code)?;
        let step = job.next_step(self.inner.opts.step_wait).await;
        Ok(Json(LoginOutput::from_progress(&step)))
    }

    #[tool(
        description = "The configured account and, per source (ans, brightspace, mijn), whether \
                       the session works, renews without 2FA, or needs `login`.",
        annotations(
            title = "Session status",
            read_only_hint = true,
            open_world_hint = true
        )
    )]
    async fn status(&self) -> Result<Json<StatusOutput>, String> {
        let manager = self.manager()?;
        match manager.status().await {
            Ok(status) => Ok(Json(StatusOutput::from_status(&status))),
            Err(SessionError::LoginInProgress) => {
                Ok(Json(StatusOutput::login_in_progress(manager.account())))
            }
            Err(e) => Err(e.to_string()),
        }
    }

    #[tool(
        description = "Remove the stored Windesheim session. The password stays stored unless \
                       `forget_password` is true.",
        annotations(
            title = "Log out",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn logout(
        &self,
        Parameters(args): Parameters<LogoutArgs>,
    ) -> Result<Json<LogoutOutput>, String> {
        let manager = self.manager()?;
        manager
            .logout(args.forget_password)
            .await
            .map_err(|e| e.to_string())?;
        Ok(Json(LogoutOutput {
            session_removed: true,
            password_forgotten: args.forget_password,
            message: if args.forget_password {
                "Session and stored password removed.".into()
            } else {
                "Session removed; the next tool call needs `login`.".into()
            },
        }))
    }
}

/// Ask the student for the code through the client (form elicitation). `None` when the client
/// cannot, or the student declined: `login_code` remains.
async fn elicit_code(
    ctx: &RequestContext<RoleServer>,
    instructions: Option<&str>,
) -> Option<String> {
    let message = format!(
        "Windesheim asks for a verification code. {}",
        instructions.unwrap_or(
            "Enter the code from your authenticator app, hardware token or text message."
        )
    );
    match ctx.peer.elicit::<CodeInput>(message).await {
        Ok(Some(input)) if !input.code.trim().is_empty() => Some(input.code),
        _ => None,
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for WhServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(
                "windesheim-mcp",
                env!("CARGO_PKG_VERSION"),
            ))
            .with_instructions(INSTRUCTIONS.to_owned())
    }
}

/// Serve on stdin/stdout until the client disconnects. Nothing else may write to stdout.
pub async fn serve_stdio(
    manager: Option<Manager>,
    opts: ServerOptions,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let running = WhServer::new(manager, opts)
        .serve(rmcp::transport::stdio())
        .await?;
    running.waiting().await?;
    Ok(())
}
```


`crates/wh-mcp/src/lib.rs`:

```rust
//! The MCP server (rmcp, stdio): session tools (`login`, `login_wait`, `login_code`, `status`,
//! `logout`). Source tools follow in later phases.

pub mod job;
pub mod output;
pub mod server;

use std::sync::Arc;

pub use server::{INSTRUCTIONS, ServerOptions, WhServer, serve_stdio};

/// The secret store the server's session manager uses (the OS keychain, or memory in tests).
pub type DynStore = Arc<dyn wh_session::SecretStore>;
/// The session manager the server shares with its login job.
pub type Manager = wh_session::SessionManager<DynStore>;
```


Run: `cargo test -p wh-mcp`
Expected: `progress_maps_to_login_output ... ok` (1 passed).

- [ ] **Step 6: `windesheim-mcp serve`** (the patch includes the parse test for `serve`):

```bash
git apply --ignore-whitespace <<'PATCH'
diff --git a/crates/windesheim-mcp/Cargo.toml b/crates/windesheim-mcp/Cargo.toml
index de03e19..3b75195 100644
--- a/crates/windesheim-mcp/Cargo.toml
+++ b/crates/windesheim-mcp/Cargo.toml
@@ -10,6 +10,7 @@ repository.workspace = true
 [dependencies]
 wh-auth.workspace = true
 wh-session.workspace = true
+wh-mcp.workspace = true
 tokio.workspace = true
 clap.workspace = true
 serde_json.workspace = true
diff --git a/crates/windesheim-mcp/src/commands.rs b/crates/windesheim-mcp/src/commands.rs
index a4055d5..4cc56f9 100644
--- a/crates/windesheim-mcp/src/commands.rs
+++ b/crates/windesheim-mcp/src/commands.rs
@@ -1,4 +1,5 @@
 use std::io::Write;
+use std::sync::Arc;
 
 use wh_auth::{AdfsOptions, Endpoints};
 use wh_session::{
@@ -42,6 +43,17 @@ pub fn key_storage_line(storage: KeyStorage) -> String {
     format!("Key store:  {storage}")
 }
 
+/// The MCP server on stdio. Without a configured account it still starts; its tools then say to
+/// run `setup`. Never print to stdout here: it belongs to the MCP transport.
+pub async fn serve() -> CliResult {
+    let paths = Paths::detect();
+    let store: wh_mcp::DynStore = Arc::new(KeyringStore::default());
+    let manager = Config::load(&paths)?
+        .account()
+        .map(|account| SessionManager::new(store, &paths.state_dir, Endpoints::default(), account));
+    wh_mcp::serve_stdio(manager, wh_mcp::ServerOptions::default()).await
+}
+
 pub async fn setup(account: Option<String>) -> CliResult {
     let paths = Paths::detect();
     let mut config = Config::load(&paths)?;
diff --git a/crates/windesheim-mcp/src/main.rs b/crates/windesheim-mcp/src/main.rs
index faf840a..ab36f88 100644
--- a/crates/windesheim-mcp/src/main.rs
+++ b/crates/windesheim-mcp/src/main.rs
@@ -20,6 +20,8 @@ struct Cli {
 
 #[derive(Debug, PartialEq, Eq, Subcommand)]
 enum Command {
+    /// Run the MCP server on stdin/stdout (this is what AI clients start)
+    Serve,
     /// Store your student number and password (the password goes to the OS keychain)
     Setup {
         /// Student number (s1234567) or full e-mail address
@@ -79,6 +81,7 @@ fn main() -> ExitCode {
                 use clap::CommandFactory;
                 Cli::command().print_help().map_err(Into::into)
             }
+            Some(Command::Serve) => commands::serve().await,
             Some(Command::Setup { account }) => commands::setup(account).await,
             Some(Command::Login) => commands::login().await,
             Some(Command::Status { json }) => commands::status(json).await,
@@ -116,6 +119,8 @@ mod tests {
 
     #[test]
     fn parses_subcommands() {
+        let cli = Cli::try_parse_from(["windesheim-mcp", "serve"]).unwrap();
+        assert_eq!(cli.command, Some(Command::Serve));
         let cli = Cli::try_parse_from(["windesheim-mcp", "status", "--json"]).unwrap();
         assert_eq!(cli.command, Some(Command::Status { json: true }));
         let cli = Cli::try_parse_from(["windesheim-mcp", "logout", "--forget-password"]).unwrap();
PATCH
```


- [ ] **Step 7: README**

```bash
git apply --ignore-whitespace <<'PATCH'
diff --git a/README.md b/README.md
index c2943c1..29b3206 100644
--- a/README.md
+++ b/README.md
@@ -3,7 +3,8 @@
 Rust rewrite of windesheim-mcp: a browser-free MCP server that gives AI agents access to your own Windesheim
 data on Ans, Brightspace and mijn.windesheim.nl.
 
-Status: phase 1 (login, session, CLI). Not ready for use yet; the Python version is tagged `v1`.
+Status: phase 2a (login with every 2FA variant, session, CLI, MCP server with session tools). Not
+ready for use yet; the Python version is tagged `v1`.
 
 Design: [docs/superpowers/specs/2026-12-01-windesheim-mcp-v2-design.md](docs/superpowers/specs/2026-12-01-windesheim-mcp-v2-design.md)
 
@@ -20,7 +21,21 @@ Design: [docs/superpowers/specs/2026-12-01-windesheim-mcp-v2-design.md](docs/sup
     cargo run -p windesheim-mcp -- status
     cargo run -p windesheim-mcp -- doctor
 
-Set `WINDESHEIM_DEBUG_LOGIN=1` to print one diagnostic line per login step (no secrets).
+Set `WINDESHEIM_DEBUG_LOGIN=1` to print one diagnostic line per login step (no secrets). When a login
+page is not recognised, a redacted copy is saved in the state dir under `debug/` and the error names
+the file.
+
+### Use it from an AI client (phase 2a: session tools only)
+
+After `setup`, register the server with your client; it runs `windesheim-mcp serve` over stdio:
+
+    claude mcp add windesheim -- windesheim-mcp serve
+
+or in a JSON client config:
+
+    { "mcpServers": { "windesheim": { "command": "windesheim-mcp", "args": ["serve"] } } }
+
+Tools: `login`, `login_wait`, `login_code`, `status`, `logout`.
 Live test (needs a prior login): `cargo test -p wh-session --features live --test live -- --nocapture`
 
 Unofficial student project. Not affiliated with or endorsed by Windesheim, Ans or D2L.
PATCH
```


- [ ] **Step 8: Run everything and smoke-test the stdio server**

Run: `cargo test --workspace`
Expected: all pass — wh-auth unit 24, `adfs` 27, `entra` 14, `sites` 4; wh-http 10 + 3; wh-mcp 1; wh-session unit 21, `manager` 24; windesheim-mcp 6.

Smoke test without touching the real config (temp dirs, no account):

```bash
cargo build -p windesheim-mcp
T=$(mktemp -d)
printf '%s\n' \
  '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"smoke","version":"0"}}}' \
  '{"jsonrpc":"2.0","method":"notifications/initialized"}' \
  '{"jsonrpc":"2.0","id":2,"method":"tools/list"}' \
  '{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"status","arguments":{}}}' \
  | WINDESHEIM_CONFIG_DIR=$T/c WINDESHEIM_STATE_DIR=$T/s timeout 5 ./target/debug/windesheim-mcp serve > $T/out.txt
python3 - "$T/out.txt" <<'PY'
import json, sys
for line in open(sys.argv[1]):
    m = json.loads(line)
    r = m["result"]
    if m["id"] == 1: print(1, r["serverInfo"]["name"])
    if m["id"] == 2: print(2, sorted(t["name"] for t in r["tools"]))
    if m["id"] == 3: print(3, r["isError"], r["content"][0]["text"])
PY
```

Expected (every stdout line parses as JSON):

```
1 windesheim-mcp
2 ['login', 'login_code', 'login_wait', 'logout', 'status']
3 True no Windesheim account is configured; the student runs `windesheim-mcp setup` in a terminal
```

- [ ] **Step 9: Lint and commit**

Run: `cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings`

```bash
git add Cargo.toml Cargo.lock README.md crates/wh-mcp crates/wh-session crates/windesheim-mcp
git commit -m "feat(wh-mcp): MCP server with session tools; windesheim-mcp serve

login runs as a background job (number, approve, call or code); login_wait,
login_code, status and logout; code via elicitation when the client supports it.

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 7: In-process MCP integration tests

An rmcp client talks to `WhServer` over `tokio::io::duplex`; the sites are wiremock; the session uses `MemoryStore` and a temp dir; `notify: false`. Covered: `tools/list` (five tools, annotations, object output schemas, `login_code` input schema), server info + instructions, no-account error, `status` structured content, full `login` → number `79` → `login_wait` → `done` (and `status` reports `login_in_progress` meanwhile), code page → `login` says `code_required` → `login_code` → `done`, elicitation with a `2025-11-25` client that answers the form, `login_wait` without a job, `logout`.

**Files:**
- Create: `crates/wh-mcp/tests/server.rs`

**Interfaces:**
- Consumes: `WhServer`, `ServerOptions`, `DynStore`, `Manager` (Task 6); fixtures from Tasks 1–2 (`adfs_login.html`, `adfs_method_choice.html`, `adfs_mfa_number.html`, `adfs_mfa_sms.html`, `autopost_saml.html`).
- Produces: tests only.

- [ ] **Step 1: Write the tests**

`crates/wh-mcp/tests/server.rs`:

```rust
//! The MCP layer end to end: an rmcp client talks to the server over an in-memory duplex pipe;
//! the Windesheim sites are wiremock (spec §7).

use std::sync::Arc;
use std::time::Duration;

use rmcp::ServiceExt;
use rmcp::model::{CallToolRequestParams, CallToolResult};
use rmcp::service::{RoleClient, RunningService};
use serde_json::{Value, json};
use wh_auth::{AdfsOptions, Endpoints};
use wh_mcp::{DynStore, Manager, ServerOptions, WhServer};
use wh_session::{MemoryStore, SecretStore, SessionManager, password_key};
use wiremock::matchers::{body_string_contains, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const ACCOUNT: &str = "s1234567@student.windesheim.nl";

fn fixture(name: &str, base: &str) -> String {
    let p = format!(
        "{}/../wh-auth/tests/fixtures/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read_to_string(&p)
        .unwrap()
        .replace("https://sts.windesheim.nl:443", base)
        .replace("__BASE__", base)
}

fn html(body: String) -> ResponseTemplate {
    ResponseTemplate::new(200)
        .insert_header("content-type", "text/html")
        .set_body_string(body)
}

fn redirect(to: &str) -> ResponseTemplate {
    ResponseTemplate::new(302).insert_header("location", to)
}

fn manager(server: &MockServer, dir: &std::path::Path) -> Manager {
    let store: DynStore = Arc::new(MemoryStore::default());
    store.set(&password_key(ACCOUNT), b"pw").unwrap();
    SessionManager::new(
        store,
        dir,
        Endpoints::for_base(&server.uri().parse().unwrap()),
        ACCOUNT.into(),
    )
}

fn opts() -> ServerOptions {
    ServerOptions {
        adfs: AdfsOptions {
            poll_interval: Duration::from_millis(50),
            timeout: Duration::from_secs(10),
            max_code_attempts: 3,
        },
        notify: false,
        step_wait: Duration::from_secs(5),
        wait: Duration::from_secs(10),
    }
}

/// A client without elicitation, connected to a fresh server.
async fn connect(manager: Option<Manager>) -> RunningService<RoleClient, ()> {
    let (server_io, client_io) = tokio::io::duplex(64 * 1024);
    let server = WhServer::new(manager, opts());
    tokio::spawn(async move {
        let running = server.serve(server_io).await.unwrap();
        let _ = running.waiting().await;
    });
    ().serve(client_io).await.unwrap()
}

async fn call(client: &RunningService<RoleClient, ()>, tool: &str, args: Value) -> CallToolResult {
    let mut params = CallToolRequestParams::new(tool.to_owned());
    if let Value::Object(map) = args {
        params = params.with_arguments(map);
    }
    client.call_tool(params).await.unwrap()
}

fn structured(result: &CallToolResult) -> &Value {
    assert_ne!(result.is_error, Some(true), "{result:?}");
    result
        .structured_content
        .as_ref()
        .expect("structured content")
}

#[tokio::test]
async fn lists_the_session_tools_with_annotations_and_schemas() {
    let client = connect(None).await;
    let info = client.peer_info().unwrap();
    assert_eq!(
        info.server_info.as_ref().map(|s| s.name.as_str()),
        Some("windesheim-mcp")
    );
    assert!(
        info.instructions.as_deref().unwrap().contains("login_wait"),
        "{info:?}"
    );

    let tools = client.list_all_tools().await.unwrap();
    let mut names: Vec<String> = tools.iter().map(|t| t.name.to_string()).collect();
    names.sort();
    assert_eq!(
        names,
        ["login", "login_code", "login_wait", "logout", "status"]
    );
    for tool in &tools {
        let schema = tool
            .output_schema
            .as_ref()
            .unwrap_or_else(|| panic!("{} has no outputSchema", tool.name));
        assert_eq!(schema.get("type"), Some(&json!("object")), "{}", tool.name);
    }
    let ann = |name: &str| {
        tools
            .iter()
            .find(|t| t.name == name)
            .and_then(|t| t.annotations.clone())
            .unwrap_or_else(|| panic!("{name} has no annotations"))
    };
    assert_eq!(ann("status").read_only_hint, Some(true));
    assert_eq!(ann("login_wait").read_only_hint, Some(true));
    assert_eq!(ann("login").read_only_hint, Some(false));
    assert_eq!(ann("login").open_world_hint, Some(true));
    assert_eq!(ann("login_code").read_only_hint, Some(false));
    assert_eq!(ann("logout").read_only_hint, Some(false));
    assert_eq!(ann("logout").destructive_hint, Some(false));
    let login_code = tools.iter().find(|t| t.name == "login_code").unwrap();
    let input = serde_json::to_value(&login_code.input_schema).unwrap();
    assert_eq!(input["required"], json!(["code"]), "{input}");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn without_an_account_tools_say_to_run_setup() {
    let client = connect(None).await;
    let result = call(&client, "status", json!({})).await;
    assert_eq!(result.is_error, Some(true));
    let text = format!("{:?}", result.content);
    assert!(text.contains("windesheim-mcp setup"), "{text}");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn status_returns_structured_content() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/my/results"))
        .respond_with(html("results".into()))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/d2l/api/lp/1.43/users/whoami"))
        .respond_with(ResponseTemplate::new(403).set_body_string("{ Errors: [] }"))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let client = connect(Some(manager(&server, dir.path()))).await;
    let result = call(&client, "status", json!({})).await;
    let out = structured(&result);
    assert_eq!(out["account"], ACCOUNT);
    assert_eq!(out["login_in_progress"], false);
    assert_eq!(
        out["sources"],
        json!([
            { "source": "ans", "state": "active", "message": null },
            { "source": "brightspace", "state": "login_required", "message": null },
            { "source": "mijn", "state": "login_required", "message": null },
        ])
    );
    client.cancel().await.unwrap();
}

/// Ans login through ADFS: password, method choice, then `mfa_page`.
async fn mount_login(server: &MockServer, mfa_page: &str) {
    let base = server.uri();
    Mock::given(method("GET"))
        .and(path("/saml/surf/index"))
        .respond_with(redirect("/adfs/ls/?SAMLRequest=REQ"))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/adfs/ls/"))
        .respond_with(html(fixture("adfs_login.html", &base)))
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path("/adfs/ls/"))
        .and(body_string_contains("Password=pw"))
        .respond_with(html(fixture("adfs_method_choice.html", &base)))
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path("/adfs/ls/"))
        .and(body_string_contains("AuthMethod=AzureMfaAuthentication"))
        .and(body_string_contains("UserName="))
        .respond_with(html(fixture(mfa_page, &base)))
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path("/surf/consume"))
        .respond_with(redirect("/"))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/"))
        .respond_with(html("ans".into()))
        .mount(server)
        .await;
}

#[tokio::test]
async fn login_surfaces_the_number_and_login_wait_finishes() {
    let server = MockServer::start().await;
    let base = server.uri();
    mount_login(&server, "adfs_mfa_number.html").await;
    // the push is approved after 10 polls (about half a second)
    Mock::given(method("POST"))
        .and(path("/adfs/ls/"))
        .and(body_string_contains("Context=CTX-REDACTED"))
        .respond_with(html(fixture("adfs_mfa_number.html", &base)))
        .up_to_n_times(10)
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/adfs/ls/"))
        .and(body_string_contains("Context=CTX-REDACTED"))
        .respond_with(html(fixture("autopost_saml.html", &base)))
        .with_priority(2)
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let client = connect(Some(manager(&server, dir.path()))).await;

    let result = call(&client, "login", json!({})).await;
    let out = structured(&result);
    assert_eq!(out["state"], "approve_number", "{out}");
    assert_eq!(out["number"], "79");
    assert!(
        out["message"].as_str().unwrap().contains("enter 79"),
        "{out}"
    );

    // while the login waits, status says so instead of blocking
    let status = call(&client, "status", json!({})).await;
    assert_eq!(structured(&status)["login_in_progress"], true);

    let result = call(&client, "login_wait", json!({})).await;
    let out = structured(&result);
    assert_eq!(out["state"], "done", "{out}");
    assert_eq!(
        out["sources"][0],
        json!({ "source": "ans", "state": "active", "message": null })
    );
    // Brightspace and Entra are not mocked: their errors are reported per source
    assert_eq!(out["sources"][1]["state"], "error");

    // a second login_wait reports the finished login again
    let again = call(&client, "login_wait", json!({})).await;
    assert_eq!(structured(&again)["state"], "done");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn login_asks_for_a_code_and_login_code_completes_it() {
    let server = MockServer::start().await;
    let base = server.uri();
    mount_login(&server, "adfs_mfa_sms.html").await;
    Mock::given(method("POST"))
        .and(path("/adfs/ls/"))
        .and(body_string_contains("VerificationCode=123456"))
        .respond_with(html(fixture("autopost_saml.html", &base)))
        .with_priority(1)
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let client = connect(Some(manager(&server, dir.path()))).await;

    // the test client has no elicitation: the code comes through `login_code`
    let result = call(&client, "login", json!({})).await;
    let out = structured(&result);
    assert_eq!(out["state"], "code_required", "{out}");
    assert!(
        out["instructions"]
            .as_str()
            .unwrap()
            .starts_with("We hebben een sms-bericht"),
        "{out}"
    );
    let wait = call(&client, "login_wait", json!({})).await;
    assert_eq!(structured(&wait)["state"], "code_required");

    let result = call(&client, "login_code", json!({ "code": "123 456" })).await;
    let out = structured(&result);
    assert_eq!(out["state"], "done", "{out}");
    assert_eq!(out["sources"][0]["state"], "active");

    // no login is waiting for a code any more
    let late = call(&client, "login_code", json!({ "code": "000000" })).await;
    assert_eq!(late.is_error, Some(true));
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn login_wait_without_a_login_is_idle_and_logout_removes_the_session() {
    let server = MockServer::start().await;
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("session.bin"), b"x").unwrap();
    let client = connect(Some(manager(&server, dir.path()))).await;
    let wait = call(&client, "login_wait", json!({})).await;
    assert_eq!(structured(&wait)["state"], "idle");
    let out = call(&client, "logout", json!({})).await;
    assert_eq!(structured(&out)["session_removed"], true);
    assert_eq!(structured(&out)["password_forgotten"], false);
    assert!(!dir.path().join("session.bin").exists());
    client.cancel().await.unwrap();
}

/// A client with form elicitation (protocol 2025-11-25, where servers may still ask): it answers
/// every form with `code` and records the messages it was shown.
#[derive(Clone, Default)]
struct CodeClient {
    asked: Arc<std::sync::Mutex<Vec<String>>>,
}

impl rmcp::ClientHandler for CodeClient {
    fn get_info(&self) -> rmcp::model::ClientConfig {
        rmcp::model::InitializeRequestParams::new(
            rmcp::model::ClientCapabilities::builder()
                .enable_elicitation()
                .build(),
            rmcp::model::Implementation::new("code-client", "0.0.0"),
        )
        .with_protocol_version(rmcp::model::ProtocolVersion::V_2025_11_25)
    }

    async fn create_elicitation(
        &self,
        request: rmcp::model::ElicitRequestParams,
        _context: rmcp::service::RequestContext<RoleClient>,
    ) -> Result<rmcp::model::ElicitResult, rmcp::ErrorData> {
        self.asked.lock().unwrap().push(format!("{request:?}"));
        Ok(
            rmcp::model::ElicitResult::new(rmcp::model::ElicitationAction::Accept)
                .with_content(json!({ "code": "123456" })),
        )
    }
}

#[tokio::test]
async fn login_elicits_the_code_when_the_client_can() {
    let server = MockServer::start().await;
    let base = server.uri();
    mount_login(&server, "adfs_mfa_sms.html").await;
    Mock::given(method("POST"))
        .and(path("/adfs/ls/"))
        .and(body_string_contains("VerificationCode=123456"))
        .respond_with(html(fixture("autopost_saml.html", &base)))
        .with_priority(1)
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let (server_io, client_io) = tokio::io::duplex(64 * 1024);
    let mcp = WhServer::new(Some(manager(&server, dir.path())), opts());
    tokio::spawn(async move {
        let running = mcp.serve(server_io).await.unwrap();
        let _ = running.waiting().await;
    });
    let handler = CodeClient::default();
    let client = handler.clone().serve(client_io).await.unwrap();

    let result = client
        .call_tool(CallToolRequestParams::new("login"))
        .await
        .unwrap();
    let out = structured(&result);
    assert_eq!(out["state"], "done", "{out}");
    let asked = handler.asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert!(asked[0].contains("We hebben een sms-bericht"), "{asked:?}");
    client.cancel().await.unwrap();
}
```


- [ ] **Step 2: Run them**

Run: `cargo test -p wh-mcp --test server`
Expected: 7 passed (about 1 s). If `login_surfaces_the_number_and_login_wait_finishes` reports `done` from `login` instead of `approve_number`, the job finished before the first wait: check that the ten pending polls are mounted with priority 1.

- [ ] **Step 3: Full check and commit**

Run: `cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings && cargo fmt --all --check`
Expected: all green; 141 tests in total (wh-mcp `server` 7).

```bash
git add crates/wh-mcp/tests
git commit -m "test(wh-mcp): in-process MCP client tests for the session tools

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

## Coverage check (spec and 2FA research)

| Item | Where |
|---|---|
| Spec §7 `SiteChanged` with redacted page in the debug dir | Task 1 |
| Research §7 row 1 SUCCESS_SAML, row 2 credentials, row 3 method choice | phase 1 + Task 2 (`auth_options`, SCSA-only) |
| Row 4 push with number / row 5 plain push / row 7 call | Task 2 (`MfaWait`, `MfaPrompt::{Number, Approve, Call}`) |
| Row 6/7 code page (TOTP, hardware token, SMS), retries, never empty | Task 2 (`MfaCode`, all form fields posted, `ask_code(instructions)`) |
| Row 8 unregistered → `MfaNotRegistered` (aka.ms/mfasetup) | Task 2 |
| Row 9 other ADFS error → `AdfsError` | Task 2 |
| Row 10 legacy MFA Server | not implemented (YAGNI; would classify as `Unknown` → dump) |
| Row 11 SURFsecureID → `UnsupportedSecondFactor` | Task 2 (choice, adapter form, gateway hand-off) |
| Rows 12–15 Entra TFA, KMSI, proof-up, FIDO-only | Task 3 (KMSI unchanged from phase 1: `LoginOptions=1` keeps the 90-day cookie) |
| Row 16 unknown page → dump | Task 1 |
| Denial while polling (error text or back to method choice) | Task 2 |
| Spec §10 `with_session` + `Renewal::SilentAnsRelogin` | Task 4 |
| Spec §10 `login.lock`, fail fast | Task 5 |
| Spec §5 session tools, §2 annotations / structured output / elicitation | Tasks 6–7 |

## Out of scope for this plan (follow-ups)

- MCP Tasks extension for `login` (spec §2): `login` + `login_wait` cover every client for now.
- MRTR (`InputRequiredResult`) so `2026-07-28` clients get the code form inside `login` (rmcp refuses server-to-client elicitation on that protocol); until then they use `login_code`.
- Short text summaries next to the JSON in tool results (spec §2 says "typed JSON plus a short text summary"; `Json<T>` puts the JSON in the text block, and every output has a `message` field).
- `status` could skip the network probes when nothing changed; `login` always starts a fresh login (the instructions say to call it only when a tool asks for a login).
- Letting the student pick another Entra method than the default (research §5: "offer others").
- Live captures of the synthetic variants (push without number, call, SMS, unregistered, Entra TFA) to replace the synthetic fixtures (research §8).
- The redacting `tracing` layer (spec §7) comes with logging; phase 2b uses `with_session` for the Ans tools.
