# Phase 1 — Auth, Session and CLI Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A browser-free Rust login for Windesheim (ADFS + Azure MFA → Ans, Brightspace, mijn.windesheim.nl) with an encrypted shared session and a CLI (`setup`, `login`, `status`, `doctor`, `logout`).

**Architecture:** Cargo workspace. `wh-http` = HTTP client + HTML form helpers. `wh-auth` = pure ADFS/Entra page logic + login flows, configurable endpoints so every flow is tested against `wiremock`. `wh-session` = keychain, encrypted session file with a file lock, and a `SessionManager` with the re-auth ladder. `windesheim-mcp` = CLI binary. The MCP server itself comes in phase 2.

**Tech Stack:** Rust 2024, tokio 1.54, reqwest 0.13 (rustls), reqwest_cookie_store 0.10 / cookie_store 0.22, scraper 0.29, keyring 4.2, chacha20poly1305 0.11, clap 4.6, wiremock 0.6.

Spec: `docs/superpowers/specs/2026-12-01-windesheim-mcp-v2-design.md` (§3 spike findings, §4 architecture, §6 login/session, §7 errors/testing).

## Global Constraints

- Work in the worktree `~/.local/share/windesheim-mcp-v2` (branch `v2`). **Never** switch branches in `~/.local/share/windesheim-mcp`: the author's running v1 server uses that checkout.
- Edition 2024, `rust-version = "1.89"` (std `File::try_lock`), workspace lints: `unsafe_code = "forbid"`, clippy `all = warn`; CI runs `clippy -D warnings`.
- No browser, no Playwright, no Python in this branch.
- Never log or print passwords, cookies, tokens or SAML payloads. `Credentials` has a redacting `Debug`.
- Browser User-Agent string: `Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0`.
- Keychain service name: `windesheim-mcp-v2`. Account format: `s1234567@student.windesheim.nl`.
- Code, comments, CLI output, commit messages in English. End every commit message with the `Co-Authored-By:` trailer naming the model that actually wrote the commit (as your harness specifies; the plan's examples show `Claude Opus 5.5`).
- Test fixtures live in `crates/wh-auth/tests/fixtures/` (already committed, anonymised). Real ADFS fixtures contain the absolute host `https://sts.windesheim.nl:443`; synthetic ones contain `__BASE__`. Tests replace both with the mock server URI.
- Edition 2024 makes `std::env::set_var` unsafe: tests must not mutate environment variables.

---

### Task 1: Workspace scaffold, CI, remove Python

**Files:**
- Delete: `src/`, `pyproject.toml`, `uv.lock`
- Create: `Cargo.toml`, `.github/workflows/ci.yml`
- Replace: `.gitignore`, `README.md`
- Create: `crates/wh-http/Cargo.toml`, `crates/wh-http/src/lib.rs`
- Create: `crates/wh-auth/Cargo.toml`, `crates/wh-auth/src/lib.rs`
- Create: `crates/wh-session/Cargo.toml`, `crates/wh-session/src/lib.rs`
- Create: `crates/windesheim-mcp/Cargo.toml`, `crates/windesheim-mcp/src/main.rs`

**Interfaces:**
- Produces: workspace with crates `wh-http`, `wh-auth`, `wh-session`, `windesheim-mcp`; binary `windesheim-mcp` with clap `Cli` (subcommands added in Task 10).

- [ ] **Step 1: Remove the Python code**

```bash
cd ~/.local/share/windesheim-mcp-v2
git rm -r -q src pyproject.toml uv.lock
git rm -r -q --ignore-unmatch tests
```

- [ ] **Step 2: Write `.gitignore`**

```gitignore
/target
**/*.rs.bk
*.tmp
```

- [ ] **Step 3: Write the workspace `Cargo.toml`**

```toml
[workspace]
resolver = "3"
members = ["crates/wh-http", "crates/wh-auth", "crates/wh-session", "crates/windesheim-mcp"]

[workspace.package]
version = "2.0.0-alpha.1"
edition = "2024"
rust-version = "1.89"
license = "MIT"
repository = "https://github.com/SilkePilon/windesheim-mcp"

[workspace.dependencies]
wh-http = { path = "crates/wh-http" }
wh-auth = { path = "crates/wh-auth" }
wh-session = { path = "crates/wh-session" }
tokio = { version = "1.54", features = ["macros", "rt-multi-thread", "time"] }
reqwest = { version = "0.13", default-features = false, features = ["rustls", "cookies", "form", "json", "query"] }
reqwest_cookie_store = "0.10"
cookie_store = "0.22"
scraper = "0.29"
url = { version = "2.5", features = ["serde"] }
serde = { version = "1", features = ["derive"] }
serde_json = "1"
thiserror = "2"
keyring = "4.2"
chacha20poly1305 = "0.11"
base64 = "0.22"
sha2 = "0.11"
rand = "0.10"
clap = { version = "4.6", features = ["derive"] }
directories = "6"
rpassword = "7"
notify-rust = "4"
wiremock = "0.6"
tempfile = "3"

[workspace.lints.rust]
unsafe_code = "forbid"

[workspace.lints.clippy]
all = { level = "warn", priority = -1 }
```

- [ ] **Step 4: Write the four crate manifests**

`crates/wh-http/Cargo.toml`:

```toml
[package]
name = "wh-http"
version.workspace = true
edition.workspace = true
rust-version.workspace = true
license.workspace = true
publish = false

[dependencies]
reqwest.workspace = true
reqwest_cookie_store.workspace = true
cookie_store.workspace = true
scraper.workspace = true
url.workspace = true
thiserror.workspace = true

[dev-dependencies]
tokio.workspace = true
wiremock.workspace = true

[lints]
workspace = true
```

`crates/wh-auth/Cargo.toml`:

```toml
[package]
name = "wh-auth"
version.workspace = true
edition.workspace = true
rust-version.workspace = true
license.workspace = true
publish = false

[dependencies]
wh-http.workspace = true
reqwest.workspace = true
scraper.workspace = true
url.workspace = true
serde.workspace = true
serde_json.workspace = true
thiserror.workspace = true
tokio.workspace = true
base64.workspace = true
sha2.workspace = true
rand.workspace = true

[dev-dependencies]
wiremock.workspace = true

[lints]
workspace = true
```

`crates/wh-session/Cargo.toml`:

```toml
[package]
name = "wh-session"
version.workspace = true
edition.workspace = true
rust-version.workspace = true
license.workspace = true
publish = false

[features]
live = []

[dependencies]
wh-http.workspace = true
wh-auth.workspace = true
serde.workspace = true
serde_json.workspace = true
thiserror.workspace = true
tokio.workspace = true
keyring.workspace = true
chacha20poly1305.workspace = true
rand.workspace = true
directories.workspace = true

[dev-dependencies]
wiremock.workspace = true
tempfile.workspace = true

[lints]
workspace = true
```

`crates/windesheim-mcp/Cargo.toml`:

```toml
[package]
name = "windesheim-mcp"
description = "Windesheim (Ans, Brightspace, mijn.windesheim.nl) for AI agents via MCP"
version.workspace = true
edition.workspace = true
rust-version.workspace = true
license.workspace = true
repository.workspace = true

[dependencies]
wh-auth.workspace = true
wh-session.workspace = true
tokio.workspace = true
clap.workspace = true
serde_json.workspace = true
rpassword.workspace = true
notify-rust.workspace = true

[lints]
workspace = true
```

- [ ] **Step 5: Write the library stubs and the CLI skeleton**

`crates/wh-http/src/lib.rs`, `crates/wh-auth/src/lib.rs`, `crates/wh-session/src/lib.rs` (same content in all three for now):

```rust
//! Part of windesheim-mcp v2. See docs/superpowers/specs/2026-12-01-windesheim-mcp-v2-design.md.
```

`crates/windesheim-mcp/src/main.rs`:

```rust
use clap::Parser;

#[derive(Debug, Parser)]
#[command(name = "windesheim-mcp", version, about = "Windesheim (Ans, Brightspace, mijn.windesheim.nl) for AI agents via MCP")]
struct Cli {}

fn main() {
    let _cli = Cli::parse();
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }
}
```

- [ ] **Step 6: Write CI** — `.github/workflows/ci.yml`

```yaml
name: ci
on:
  push:
    branches: [main, v2]
  pull_request:

jobs:
  test:
    strategy:
      fail-fast: false
      matrix:
        os: [ubuntu-latest, macos-latest, windows-latest]
    runs-on: ${{ matrix.os }}
    steps:
      - uses: actions/checkout@v5
      - uses: dtolnay/rust-toolchain@stable
        with:
          components: rustfmt, clippy
      - uses: Swatinem/rust-cache@v2
      - run: cargo fmt --all --check
      - run: cargo clippy --workspace --all-targets -- -D warnings
      - run: cargo test --workspace
```

- [ ] **Step 7: Replace `README.md`**

```markdown
# windesheim-mcp v2 (in development)

Rust rewrite of windesheim-mcp: a browser-free MCP server that gives AI agents access to your own Windesheim
data on Ans, Brightspace and mijn.windesheim.nl.

Status: phase 1 (login, session, CLI). Not ready for use yet; the Python version is tagged `v1`.

Design: [docs/superpowers/specs/2026-12-01-windesheim-mcp-v2-design.md](docs/superpowers/specs/2026-12-01-windesheim-mcp-v2-design.md)

## Development

    cargo test --workspace
    cargo clippy --workspace --all-targets -- -D warnings
    cargo run -p windesheim-mcp -- --help

Unofficial student project. Not affiliated with or endorsed by Windesheim, Ans or D2L.
```

- [ ] **Step 8: Build, test, lint**

Run: `cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings && cargo fmt --all --check`
Expected: `test tests::cli_definition_is_valid ... ok`, no clippy warnings, fmt clean.

- [ ] **Step 9: Commit**

```bash
git add -A
git commit -m "chore: Rust workspace scaffold for v2, CI, remove Python v1 code

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 2: `wh-http` form helpers

**Files:**
- Create: `crates/wh-http/src/forms.rs`
- Modify: `crates/wh-http/src/lib.rs`

**Interfaces:**
- Produces:
  - `pub struct Form { pub id: Option<String>, pub action: Option<String>, pub method: String, pub fields: Vec<(String, String)> }`
  - `Form::get(&self, name: &str) -> Option<&str>`, `Form::has(&self, name: &str) -> bool`, `Form::set(&mut self, name: &str, value: impl Into<String>)`, `Form::target(&self, page_url: &Url) -> Result<Url, url::ParseError>`
  - `pub const AUTOPOST_FIELDS: [&str; 3]`
  - `pub fn parse_forms(html: &str) -> Vec<Form>`
  - `pub fn find_autopost(html: &str) -> Option<Form>`
  - `pub fn text_of(html: &str, css: &str) -> Option<String>`

- [ ] **Step 1: Write the failing tests** — create `crates/wh-http/src/forms.rs` with only the test module:

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_fields_with_gt_and_entities() {
        let html = r#"<form id="f" action="/x" method="POST">
            <input type="hidden" name="wresult" value="<a>b>c</a>">
            <input type="hidden" name="wctx" value="a=1&amp;b=2">
            <input type="submit" value="Go">
            <input type="checkbox" name="Kmsi" value="true">
            <input type="checkbox" name="Remember" value="yes" checked>
        </form>"#;
        let forms = parse_forms(html);
        assert_eq!(forms.len(), 1);
        let f = &forms[0];
        assert_eq!(f.id.as_deref(), Some("f"));
        assert_eq!(f.method, "post");
        assert_eq!(
            f.fields,
            vec![
                ("wresult".to_string(), "<a>b>c</a>".to_string()),
                ("wctx".to_string(), "a=1&b=2".to_string()),
                ("Remember".to_string(), "yes".to_string()),
            ]
        );
    }

    #[test]
    fn set_replaces_or_appends() {
        let mut f = parse_forms(r#"<form><input name="a" value="1"></form>"#).remove(0);
        f.set("a", "2");
        f.set("b", "3");
        assert_eq!(f.get("a"), Some("2"));
        assert_eq!(f.get("b"), Some("3"));
        assert!(f.has("b"));
        assert_eq!(f.method, "get");
    }

    #[test]
    fn target_resolves_relative_and_missing_action() {
        let page = Url::parse("https://sts.example/adfs/ls/?x=1").unwrap();
        let rel = parse_forms(r#"<form action="/adfs/ls/?y=2"></form>"#).remove(0);
        assert_eq!(rel.target(&page).unwrap().as_str(), "https://sts.example/adfs/ls/?y=2");
        let none = parse_forms(r#"<form></form>"#).remove(0);
        assert_eq!(none.target(&page).unwrap(), page);
    }

    #[test]
    fn finds_autopost_form_only_for_sso_fields() {
        let saml = r#"<form id="login"><input name="UserName"></form>
                      <form action="https://sp/acs"><input type="hidden" name="SAMLResponse" value="x"></form>"#;
        assert_eq!(find_autopost(saml).unwrap().action.as_deref(), Some("https://sp/acs"));
        let code = r#"<form action="https://app/auth"><input name="code" value="c"></form>"#;
        assert!(find_autopost(code).is_none());
    }

    #[test]
    fn text_of_collapses_whitespace_and_skips_empty() {
        let html = r#"<p id="n">  7
            9 </p><span id="e"> </span>"#;
        assert_eq!(text_of(html, "#n").as_deref(), Some("7 9"));
        assert_eq!(text_of(html, "#e"), None);
        assert_eq!(text_of(html, "#missing"), None);
    }
}
```

Add to `crates/wh-http/src/lib.rs`:

```rust
//! HTTP client and HTML form helpers shared by all windesheim-mcp crates.

pub mod forms;

pub use forms::{AUTOPOST_FIELDS, Form, find_autopost, parse_forms, text_of};
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p wh-http`
Expected: compile errors (`cannot find function parse_forms`, `cannot find type Url`).

- [ ] **Step 3: Implement** — put this above the test module in `crates/wh-http/src/forms.rs`:

```rust
//! HTML forms: parsing with a real HTML parser (SSO values contain unescaped `>`), detecting SSO
//! auto-submit forms, and reading element text.

use scraper::{ElementRef, Html, Selector};
use url::Url;

/// Field names that mark a form as an automatic SSO hand-off (SAML POST binding or WS-Federation).
/// OAuth `code` forms are deliberately not included: the Entra flow reads them itself.
pub const AUTOPOST_FIELDS: [&str; 3] = ["SAMLResponse", "SAMLRequest", "wresult"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Form {
    pub id: Option<String>,
    pub action: Option<String>,
    /// Lowercase HTTP method (`get` when the form has none).
    pub method: String,
    /// Successful controls in document order (submit buttons and unchecked boxes excluded).
    pub fields: Vec<(String, String)>,
}

impl Form {
    pub fn get(&self, name: &str) -> Option<&str> {
        self.fields.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    pub fn has(&self, name: &str) -> bool {
        self.get(name).is_some()
    }

    pub fn set(&mut self, name: &str, value: impl Into<String>) {
        let value = value.into();
        match self.fields.iter_mut().find(|(k, _)| k == name) {
            Some(field) => field.1 = value,
            None => self.fields.push((name.to_owned(), value)),
        }
    }

    /// Where the form submits to; a missing or empty action means the page itself.
    pub fn target(&self, page_url: &Url) -> Result<Url, url::ParseError> {
        match self.action.as_deref() {
            None | Some("") => Ok(page_url.clone()),
            Some(action) => page_url.join(action),
        }
    }
}

fn selector(css: &str) -> Selector {
    Selector::parse(css).unwrap_or_else(|e| panic!("invalid static selector {css}: {e}"))
}

pub fn parse_forms(html: &str) -> Vec<Form> {
    let doc = Html::parse_document(html);
    let inputs = selector("input[name], textarea[name]");
    doc.select(&selector("form")).map(|form| read_form(form, &inputs)).collect()
}

fn read_form(form: ElementRef<'_>, inputs: &Selector) -> Form {
    let el = form.value();
    let fields = form
        .select(inputs)
        .filter_map(|input| {
            let i = input.value();
            let kind = i.attr("type").unwrap_or("text").to_ascii_lowercase();
            if matches!(kind.as_str(), "submit" | "button" | "image" | "reset") {
                return None;
            }
            if matches!(kind.as_str(), "checkbox" | "radio") && i.attr("checked").is_none() {
                return None;
            }
            let name = i.attr("name")?.to_owned();
            let value = if i.name() == "textarea" {
                input.text().collect()
            } else {
                i.attr("value").unwrap_or("").to_owned()
            };
            Some((name, value))
        })
        .collect();
    Form {
        id: el.attr("id").map(str::to_owned),
        action: el.attr("action").map(str::to_owned),
        method: el.attr("method").unwrap_or("get").to_ascii_lowercase(),
        fields,
    }
}

/// The first form that hands an SSO assertion to the next party (see [`AUTOPOST_FIELDS`]).
pub fn find_autopost(html: &str) -> Option<Form> {
    parse_forms(html).into_iter().find(|f| AUTOPOST_FIELDS.iter().any(|k| f.has(k)))
}

/// Text of the first element matching `css`, whitespace collapsed; `None` when missing or empty.
pub fn text_of(html: &str, css: &str) -> Option<String> {
    let doc = Html::parse_document(html);
    let sel = Selector::parse(css).ok()?;
    let el = doc.select(&sel).next()?;
    let text = el.text().flat_map(str::split_whitespace).collect::<Vec<_>>().join(" ");
    (!text.is_empty()).then_some(text)
}
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p wh-http`
Expected: 5 passed.

- [ ] **Step 5: Commit**

```bash
git add crates/wh-http
git commit -m "feat(wh-http): HTML form parsing, SSO auto-post detection, element text

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 3: `wh-http` client with cookie jar and auto-post follower

**Files:**
- Create: `crates/wh-http/src/client.rs`
- Modify: `crates/wh-http/src/lib.rs`
- Test: `crates/wh-http/tests/client.rs`

**Interfaces:**
- Consumes: `Form`, `find_autopost` (Task 2).
- Produces:
  - `pub const USER_AGENT: &str`
  - `pub type CookieJar = Arc<reqwest_cookie_store::CookieStoreMutex>`
  - `pub enum HttpError { Request(reqwest::Error), Url(url::ParseError), TooManyAutoposts, Cookies(String) }`
  - `pub struct Page { pub url: Url, pub status: u16, pub body: String }`
  - `pub struct Http` (Clone) with `Http::new(CookieJar) -> Result<Http, HttpError>`, `Http::with_empty_jar()`, `cookies(&self) -> &CookieJar`, `client(&self) -> &reqwest::Client`, `async get(&Url) -> Result<Page>`, `async post_form(&Url, &[(String, String)]) -> Result<Page>`, `async submit(&Url, &Form) -> Result<Page>`, `async follow_autoposts(Page) -> Result<Page>`
  - `pub fn jar_to_json(&CookieJar) -> Result<String, HttpError>`, `pub fn jar_from_json(&str) -> Result<CookieJar, HttpError>`

- [ ] **Step 1: Write the failing test** — `crates/wh-http/tests/client.rs`:

```rust
use wh_http::{Http, HttpError, jar_from_json, jar_to_json};
use wiremock::matchers::{body_string_contains, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn html(body: String) -> ResponseTemplate {
    ResponseTemplate::new(200).insert_header("content-type", "text/html; charset=utf-8").set_body_string(body)
}

#[tokio::test]
async fn follows_saml_autopost_and_keeps_cookies() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/start"))
        .respond_with(html(format!(
            r#"<form method="post" action="{}/acs"><input type="hidden" name="SAMLResponse" value="abc"><input type="hidden" name="RelayState" value="r>1"></form>"#,
            server.uri()
        )))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/acs"))
        .and(body_string_contains("SAMLResponse=abc"))
        .and(body_string_contains("RelayState=r%3E1"))
        .respond_with(html("<p>home</p>".into()).insert_header("set-cookie", "sid=1; Path=/"))
        .mount(&server)
        .await;

    let http = Http::with_empty_jar().unwrap();
    let start = http.get(&format!("{}/start", server.uri()).parse().unwrap()).await.unwrap();
    let page = http.follow_autoposts(start).await.unwrap();
    assert_eq!(page.url.path(), "/acs");
    assert_eq!(page.status, 200);
    assert!(page.body.contains("home"));

    let json = jar_to_json(http.cookies()).unwrap();
    assert!(json.contains("sid"));
    let restored = jar_from_json(&json).unwrap();
    assert!(restored.lock().unwrap().iter_any().any(|c| c.name() == "sid"));
    assert!(jar_from_json("").unwrap().lock().unwrap().iter_any().next().is_none());
}

#[tokio::test]
async fn stops_an_autopost_loop() {
    let server = MockServer::start().await;
    let looping = format!(r#"<form method="post" action="{}/loop"><input name="SAMLRequest" value="x"></form>"#, server.uri());
    Mock::given(path("/loop")).respond_with(html(looping)).mount(&server).await;
    let http = Http::with_empty_jar().unwrap();
    let page = http.get(&format!("{}/loop", server.uri()).parse().unwrap()).await.unwrap();
    assert!(matches!(http.follow_autoposts(page).await, Err(HttpError::TooManyAutoposts)));
}

#[tokio::test]
async fn submits_get_forms_as_query() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/search"))
        .and(wiremock::matchers::query_param("q", "a b"))
        .respond_with(html("found".into()))
        .mount(&server)
        .await;
    let http = Http::with_empty_jar().unwrap();
    let base: url::Url = server.uri().parse().unwrap();
    let form = wh_http::parse_forms(r#"<form action="/search"><input name="q" value="a b"></form>"#).remove(0);
    let page = http.submit(&base, &form).await.unwrap();
    assert_eq!(page.body, "found");
}
```

Add `url.workspace = true` to `[dev-dependencies]` of `crates/wh-http/Cargo.toml`.

- [ ] **Step 2: Run to verify it fails**

Run: `cargo test -p wh-http --test client`
Expected: compile error `unresolved import wh_http::Http`.

- [ ] **Step 3: Implement** — `crates/wh-http/src/client.rs`:

```rust
//! One reqwest client per session, sharing a cookie jar that can be saved and restored.

use std::sync::Arc;
use std::time::Duration;

use cookie_store::CookieStore;
use reqwest::header::{ACCEPT_LANGUAGE, HeaderMap, HeaderValue};
use reqwest_cookie_store::CookieStoreMutex;
use url::Url;

use crate::forms::{Form, find_autopost};

pub const USER_AGENT: &str = "Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0";
const MAX_AUTOPOSTS: usize = 10;

pub type CookieJar = Arc<CookieStoreMutex>;

#[derive(Debug, thiserror::Error)]
pub enum HttpError {
    #[error("HTTP request failed: {0}")]
    Request(#[from] reqwest::Error),
    #[error("invalid URL: {0}")]
    Url(#[from] url::ParseError),
    #[error("too many automatic form posts in a row (login loop?)")]
    TooManyAutoposts,
    #[error("cookie store: {0}")]
    Cookies(String),
}

/// A fetched page: final URL after redirects, status and body text.
#[derive(Debug, Clone)]
pub struct Page {
    pub url: Url,
    pub status: u16,
    pub body: String,
}

#[derive(Clone)]
pub struct Http {
    client: reqwest::Client,
    cookies: CookieJar,
}

impl Http {
    pub fn new(cookies: CookieJar) -> Result<Self, HttpError> {
        let mut headers = HeaderMap::new();
        headers.insert(ACCEPT_LANGUAGE, HeaderValue::from_static("nl-NL,nl;q=0.9,en;q=0.8"));
        let client = reqwest::Client::builder()
            .cookie_provider(cookies.clone())
            .user_agent(USER_AGENT)
            .default_headers(headers)
            .timeout(Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::limited(20))
            .build()?;
        Ok(Self { client, cookies })
    }

    pub fn with_empty_jar() -> Result<Self, HttpError> {
        Self::new(Arc::new(CookieStoreMutex::new(CookieStore::default())))
    }

    pub fn cookies(&self) -> &CookieJar {
        &self.cookies
    }

    pub fn client(&self) -> &reqwest::Client {
        &self.client
    }

    pub async fn get(&self, url: &Url) -> Result<Page, HttpError> {
        Self::page(self.client.get(url.clone()).send().await?).await
    }

    pub async fn post_form(&self, url: &Url, fields: &[(String, String)]) -> Result<Page, HttpError> {
        Self::page(self.client.post(url.clone()).form(fields).send().await?).await
    }

    /// Submit `form` as found on the page at `page_url`.
    pub async fn submit(&self, page_url: &Url, form: &Form) -> Result<Page, HttpError> {
        let mut target = form.target(page_url)?;
        if form.method == "get" {
            target.query_pairs_mut().extend_pairs(form.fields.iter());
            self.get(&target).await
        } else {
            self.post_form(&target, &form.fields).await
        }
    }

    /// Keep submitting SSO auto-post forms (SAML / WS-Fed) until a page without one is reached.
    pub async fn follow_autoposts(&self, mut page: Page) -> Result<Page, HttpError> {
        for _ in 0..MAX_AUTOPOSTS {
            match find_autopost(&page.body) {
                Some(form) => page = self.submit(&page.url, &form).await?,
                None => return Ok(page),
            }
        }
        Err(HttpError::TooManyAutoposts)
    }

    async fn page(resp: reqwest::Response) -> Result<Page, HttpError> {
        let url = resp.url().clone();
        let status = resp.status().as_u16();
        let body = resp.text().await?;
        Ok(Page { url, status, body })
    }
}

/// Serialise all cookies, including session cookies (ADFS only uses those).
pub fn jar_to_json(jar: &CookieJar) -> Result<String, HttpError> {
    let store = jar.lock().map_err(|e| HttpError::Cookies(e.to_string()))?;
    let mut buf = Vec::new();
    cookie_store::serde::json::save_incl_expired_and_nonpersistent(&store, &mut buf)
        .map_err(|e| HttpError::Cookies(e.to_string()))?;
    String::from_utf8(buf).map_err(|e| HttpError::Cookies(e.to_string()))
}

pub fn jar_from_json(json: &str) -> Result<CookieJar, HttpError> {
    let store = if json.trim().is_empty() {
        CookieStore::default()
    } else {
        cookie_store::serde::json::load_all(std::io::BufReader::new(json.as_bytes()))
            .map_err(|e| HttpError::Cookies(e.to_string()))?
    };
    Ok(Arc::new(CookieStoreMutex::new(store)))
}
```

Replace `crates/wh-http/src/lib.rs` with:

```rust
//! HTTP client and HTML form helpers shared by all windesheim-mcp crates.

pub mod client;
pub mod forms;

pub use client::{CookieJar, Http, HttpError, Page, USER_AGENT, jar_from_json, jar_to_json};
pub use forms::{AUTOPOST_FIELDS, Form, find_autopost, parse_forms, text_of};
```

- [ ] **Step 4: Run tests**

Run: `cargo test -p wh-http`
Expected: 5 unit + 3 integration tests pass.

- [ ] **Step 5: Commit**

```bash
git add crates/wh-http
git commit -m "feat(wh-http): client with shared cookie jar, form submit, SSO auto-post follower

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 4: `wh-auth` endpoints, errors and ADFS page classifier

**Files:**
- Create: `crates/wh-auth/src/endpoints.rs`, `crates/wh-auth/src/error.rs`, `crates/wh-auth/src/adfs_page.rs`
- Modify: `crates/wh-auth/src/lib.rs`
- Fixtures (already present): `crates/wh-auth/tests/fixtures/adfs_*.html`, `autopost_saml.html`

**Interfaces:**
- Consumes: `wh_http::{parse_forms, find_autopost, text_of, Form, HttpError}`.
- Produces:
  - `pub struct EntraClient { pub client_id: String, pub redirect_uri: Url, pub scope: String, pub origin: Option<String> }`
  - `pub struct Endpoints { pub ans: Url, pub surf_idp: String, pub brightspace: Url, pub entra: Url, pub tenant: String, pub mijn: EntraClient }` with `Default` (production), `Endpoints::for_base(&Url)`, `ans_login_url(&self) -> Url`, `entra_path(&self, tail: &str) -> Url`
  - `pub fn is_adfs(url: &Url) -> bool`
  - `pub enum AuthError { Http(HttpError), Url(url::ParseError), LoginRequired, WrongPassword(String), MfaDenied(String), MfaTimeout(u64), CodeUnavailable, Entra(String), Token(String), SiteChanged { url: String, detail: String } }`
  - `pub enum AdfsPage { Credentials(Form), MethodChoice(Form), MfaNumber { number: String, form: Form }, MfaCode { form: Form, field: String, error: Option<String> }, Error(String), Done, Unknown }`
  - `pub fn classify(html: &str) -> AdfsPage`

- [ ] **Step 1: Write the failing tests** — create `crates/wh-auth/src/adfs_page.rs` with the test module only:

```rust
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

    #[test]
    fn credentials_page() {
        let AdfsPage::Credentials(form) = classify(LOGIN) else { panic!("{:?}", classify(LOGIN)) };
        assert!(form.has("UserName") && form.has("Password"));
        assert_eq!(form.id.as_deref(), Some("loginForm"));
    }

    #[test]
    fn method_choice_page() {
        let AdfsPage::MethodChoice(form) = classify(CHOICE) else { panic!("{:?}", classify(CHOICE)) };
        assert!(form.has("AuthMethod"));
    }

    #[test]
    fn mfa_number_page() {
        let AdfsPage::MfaNumber { number, form } = classify(NUMBER) else { panic!("{:?}", classify(NUMBER)) };
        assert_eq!(number, "79");
        assert_eq!(form.get("Context"), Some("CTX-REDACTED"));
        assert_eq!(form.get("AuthMethod"), Some("AzureMfaAuthentication"));
    }

    #[test]
    fn mfa_code_pages() {
        assert_eq!(
            classify(CODE),
            AdfsPage::MfaCode { form: parse_forms(CODE).remove(0), field: "VerificationCode".into(), error: None }
        );
        let AdfsPage::MfaCode { error, .. } = classify(CODE_ERR) else { panic!() };
        assert_eq!(error.as_deref(), Some("De verificatiecode is onjuist."));
    }

    #[test]
    fn error_done_unknown() {
        let AdfsPage::Error(msg) = classify(WRONG_PW) else { panic!("{:?}", classify(WRONG_PW)) };
        assert!(msg.starts_with("Onjuiste gebruikers-ID"));
        assert_eq!(classify(AUTOPOST), AdfsPage::Done);
        assert_eq!(classify("<html><body>hi</body></html>"), AdfsPage::Unknown);
    }
}
```

Replace `crates/wh-auth/src/lib.rs` with:

```rust
//! Browser-free Windesheim login: ADFS (sts.windesheim.nl) with Azure MFA, SURFconext, Ans,
//! Brightspace and Microsoft Entra (mijn.windesheim.nl).

pub mod adfs_page;
pub mod endpoints;
pub mod error;

pub use adfs_page::{AdfsPage, classify};
pub use endpoints::{EntraClient, Endpoints, is_adfs};
pub use error::AuthError;
```

- [ ] **Step 2: Run to verify failure**

Run: `cargo test -p wh-auth`
Expected: compile errors (missing `endpoints`, `error`, `classify`).

- [ ] **Step 3: Implement endpoints** — `crates/wh-auth/src/endpoints.rs`:

```rust
//! All Windesheim hosts and identifiers (spec §3). Tests point everything at one mock server.

use url::Url;

/// An Entra ID public client used with auth code + PKCE.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntraClient {
    pub client_id: String,
    pub redirect_uri: Url,
    pub scope: String,
    /// Sent as `Origin` on the token request (required for SPA clients).
    pub origin: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoints {
    pub ans: Url,
    /// SURFconext single-sign-on URL for the Windesheim IdP, as Ans uses it.
    pub surf_idp: String,
    pub brightspace: Url,
    pub entra: Url,
    pub tenant: String,
    pub mijn: EntraClient,
}

fn url(s: &str) -> Url {
    Url::parse(s).unwrap_or_else(|e| panic!("invalid static URL {s}: {e}"))
}

impl Default for Endpoints {
    fn default() -> Self {
        Self {
            ans: url("https://ans.app/"),
            surf_idp: "https://engine.surfconext.nl/authentication/idp/single-sign-on/key:20230503/7c588283e83a906442b0591b722db36b".into(),
            brightspace: url("https://leren.windesheim.nl/"),
            entra: url("https://login.microsoftonline.com/"),
            tenant: "e36377b7-70c4-4493-a338-095918d327e9".into(),
            mijn: EntraClient {
                client_id: "65c5ba5a-cc2d-4778-bdbe-5ea6c96383b2".into(),
                redirect_uri: url("https://mijn.windesheim.nl/auth"),
                scope: "api://65c5ba5a-cc2d-4778-bdbe-5ea6c96383b2/Studenten_Role_Test openid profile offline_access".into(),
                origin: Some("https://mijn.windesheim.nl".into()),
            },
        }
    }
}

impl Endpoints {
    /// Every site on one base URL (a wiremock server in tests).
    pub fn for_base(base: &Url) -> Self {
        let join = |p: &str| base.join(p).unwrap_or_else(|e| panic!("join {p}: {e}"));
        Self {
            ans: base.clone(),
            surf_idp: join("/surf/sso").to_string(),
            brightspace: base.clone(),
            entra: base.clone(),
            tenant: "tenant".into(),
            mijn: EntraClient {
                client_id: "client".into(),
                redirect_uri: join("/auth"),
                scope: "api://client/scope offline_access".into(),
                origin: Some(base.as_str().trim_end_matches('/').to_owned()),
            },
        }
    }

    /// Ans' SURFconext entry for Windesheim (skips the school picker).
    pub fn ans_login_url(&self) -> Url {
        let mut u = self.ans.join("/saml/surf/index").unwrap_or_else(|e| panic!("static path: {e}"));
        u.query_pairs_mut().append_pair("idp_sso_target_url", &self.surf_idp);
        u
    }

    /// `{entra}/{tenant}/oauth2/v2.0/{tail}`
    pub fn entra_path(&self, tail: &str) -> Url {
        self.entra
            .join(&format!("/{}/oauth2/v2.0/{tail}", self.tenant))
            .unwrap_or_else(|e| panic!("static path: {e}"))
    }
}

/// ADFS pages all live under `/adfs/` (production host sts.windesheim.nl).
pub fn is_adfs(url: &Url) -> bool {
    url.path().starts_with("/adfs/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ans_login_url_carries_idp() {
        let u = Endpoints::default().ans_login_url();
        assert_eq!(u.path(), "/saml/surf/index");
        assert!(u.query().unwrap().contains("idp_sso_target_url=https%3A%2F%2Fengine.surfconext.nl"));
    }

    #[test]
    fn entra_path_and_adfs_detection() {
        let ep = Endpoints::default();
        assert_eq!(
            ep.entra_path("token").as_str(),
            "https://login.microsoftonline.com/e36377b7-70c4-4493-a338-095918d327e9/oauth2/v2.0/token"
        );
        assert!(is_adfs(&url("https://sts.windesheim.nl/adfs/ls/?x")));
        assert!(!is_adfs(&url("https://ans.app/adfsx")));
    }
}
```

- [ ] **Step 4: Implement errors** — `crates/wh-auth/src/error.rs`:

```rust
use wh_http::HttpError;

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
    #[error("the login page changed unexpectedly at {url}: {detail}")]
    SiteChanged { url: String, detail: String },
}

impl From<reqwest::Error> for AuthError {
    fn from(e: reqwest::Error) -> Self {
        Self::Http(HttpError::Request(e))
    }
}
```

- [ ] **Step 5: Implement the classifier** — put above the tests in `crates/wh-auth/src/adfs_page.rs`:

```rust
//! Recognise which ADFS page we are on (spec §3.1). Pure function, tested on real fixtures.

use wh_http::{Form, find_autopost, parse_forms, text_of};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdfsPage {
    /// Username/password form (`form#loginForm` with `Password`).
    Credentials(Form),
    /// Choose the second factor (`form#options`).
    MethodChoice(Form),
    /// Number matching: show `number`, then re-submit `form` until approved.
    MfaNumber { number: String, form: Form },
    /// Verification code; `field` is the input name, `error` the message after a wrong code.
    MfaCode { form: Form, field: String, error: Option<String> },
    /// ADFS shows an error (`#errorText`).
    Error(String),
    /// An SSO auto-post form: ADFS is done.
    Done,
    Unknown,
}

pub fn classify(html: &str) -> AdfsPage {
    if find_autopost(html).is_some() {
        return AdfsPage::Done;
    }
    let forms = parse_forms(html);
    let by_id = |id: &str| forms.iter().find(|f| f.id.as_deref() == Some(id)).cloned();
    let error = text_of(html, "#errorText");

    if let Some(form) = by_id("loginForm") {
        if let Some(field) = code_field(html) {
            return AdfsPage::MfaCode { form, field, error };
        }
        let number = text_of(html, "#validEntropyNumber")
            .or_else(|| text_of(html, "#validationEntropyNumber"))
            .filter(|n| (1..=3).contains(&n.len()) && n.chars().all(|c| c.is_ascii_digit()));
        if let Some(number) = number {
            return AdfsPage::MfaNumber { number, form };
        }
        if let Some(msg) = error {
            return AdfsPage::Error(msg);
        }
        if form.has("Password") {
            return AdfsPage::Credentials(form);
        }
    } else if let Some(msg) = error {
        return AdfsPage::Error(msg);
    }
    match by_id("options") {
        Some(form) => AdfsPage::MethodChoice(form),
        None => AdfsPage::Unknown,
    }
}

fn code_field(html: &str) -> Option<String> {
    let doc = scraper::Html::parse_document(html);
    let sel = scraper::Selector::parse("#verificationCodeInput").ok()?;
    doc.select(&sel).next().map(|el| el.value().attr("name").unwrap_or("VerificationCode").to_owned())
}
```

- [ ] **Step 6: Run tests**

Run: `cargo test -p wh-auth`
Expected: 7 passed (5 classifier + 2 endpoints).

- [ ] **Step 7: Commit**

```bash
git add crates/wh-auth
git commit -m "feat(wh-auth): endpoints, auth errors and ADFS page classifier

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 5: ADFS login flow (password, number matching, verification code, silent SSO)

**Files:**
- Create: `crates/wh-auth/src/adfs.rs`
- Modify: `crates/wh-auth/src/lib.rs`
- Test: `crates/wh-auth/tests/common/mod.rs`, `crates/wh-auth/tests/adfs.rs`

**Interfaces:**
- Consumes: `classify`, `AdfsPage`, `AuthError` (Task 4); `Http`, `Page` (Task 3).
- Produces:
  - `pub struct Credentials { pub username: String, pub password: String }` (redacting `Debug`)
  - `pub trait MfaHandler: Send + Sync { fn on_number(&self, number: &str); fn ask_code(&self) -> impl Future<Output = Option<String>> + Send; }`
  - `pub struct NoInteraction;` (implements `MfaHandler`)
  - `pub struct AdfsOptions { pub poll_interval: Duration, pub timeout: Duration, pub max_code_attempts: u32 }` (`Default`: 3 s, 150 s, 3)
  - `pub enum Mode<'a, H: MfaHandler> { Silent, Interactive { creds: &'a Credentials, handler: &'a H, opts: &'a AdfsOptions } }`
  - `pub async fn complete<H: MfaHandler>(http: &Http, page: Page, mode: &Mode<'_, H>) -> Result<Page, AuthError>`

- [ ] **Step 1: Write the shared test helpers** — `crates/wh-auth/tests/common/mod.rs`:

```rust
#![allow(dead_code)]

use std::sync::Mutex;
use std::time::Duration;

use wh_auth::adfs::{AdfsOptions, MfaHandler};
use wiremock::ResponseTemplate;

/// Load a fixture and point its absolute URLs at the mock server.
pub fn fixture(name: &str, base: &str) -> String {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    let raw = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    raw.replace("https://sts.windesheim.nl:443", base).replace("__BASE__", base)
}

pub fn html(body: String) -> ResponseTemplate {
    ResponseTemplate::new(200).insert_header("content-type", "text/html; charset=utf-8").set_body_string(body)
}

pub fn redirect(to: &str) -> ResponseTemplate {
    ResponseTemplate::new(302).insert_header("location", to)
}

#[derive(Default)]
pub struct Recorder {
    pub numbers: Mutex<Vec<String>>,
    /// Codes handed out last-first (`pop`).
    pub codes: Mutex<Vec<String>>,
}

impl MfaHandler for Recorder {
    fn on_number(&self, number: &str) {
        self.numbers.lock().unwrap().push(number.to_owned());
    }

    async fn ask_code(&self) -> Option<String> {
        self.codes.lock().unwrap().pop()
    }
}

pub fn fast() -> AdfsOptions {
    AdfsOptions { poll_interval: Duration::from_millis(10), timeout: Duration::from_secs(5), max_code_attempts: 3 }
}

pub fn creds() -> wh_auth::adfs::Credentials {
    wh_auth::adfs::Credentials { username: "s1234567@student.windesheim.nl".into(), password: "pw".into() }
}
```

- [ ] **Step 2: Write the failing tests** — `crates/wh-auth/tests/adfs.rs`:

```rust
mod common;

use common::*;
use wh_auth::AuthError;
use wh_auth::adfs::{Mode, NoInteraction, complete};
use wh_http::Http;
use wiremock::matchers::{body_string_contains, method, path};
use wiremock::{Mock, MockServer};

async fn start(server: &MockServer, http: &Http) -> wh_http::Page {
    http.get(&format!("{}/adfs/ls/?SAMLRequest=REQ", server.uri()).parse().unwrap()).await.unwrap()
}

async fn mount_password_and_choice(server: &MockServer) {
    let base = server.uri();
    Mock::given(method("GET")).and(path("/adfs/ls/")).respond_with(html(fixture("adfs_login.html", &base))).mount(server).await;
    Mock::given(method("POST"))
        .and(path("/adfs/ls/"))
        .and(body_string_contains("Password=pw"))
        .and(body_string_contains("AuthMethod=FormsAuthentication"))
        .and(body_string_contains("Kmsi=true"))
        .respond_with(html(fixture("adfs_method_choice.html", &base)))
        .mount(server)
        .await;
}

#[tokio::test]
async fn number_matching_login_polls_until_approved() {
    let server = MockServer::start().await;
    let base = server.uri();
    mount_password_and_choice(&server).await;
    Mock::given(method("POST"))
        .and(path("/adfs/ls/"))
        .and(body_string_contains("AuthMethod=AzureMfaAuthentication"))
        .and(body_string_contains("UserName="))
        .respond_with(html(fixture("adfs_mfa_number.html", &base)))
        .mount(&server)
        .await;
    // two polls still pending, then approved
    Mock::given(method("POST"))
        .and(path("/adfs/ls/"))
        .and(body_string_contains("Context=CTX-REDACTED"))
        .respond_with(html(fixture("adfs_mfa_number.html", &base)))
        .up_to_n_times(2)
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
    Mock::given(method("POST")).and(path("/surf/consume")).respond_with(html("<p>Welkom</p>".into())).mount(&server).await;

    let http = Http::with_empty_jar().unwrap();
    let rec = Recorder::default();
    let (c, o) = (creds(), fast());
    let page = complete(&http, start(&server, &http).await, &Mode::Interactive { creds: &c, handler: &rec, opts: &o })
        .await
        .unwrap();
    assert_eq!(page.url.path(), "/surf/consume");
    assert_eq!(*rec.numbers.lock().unwrap(), vec!["79".to_string()]);
}

#[tokio::test]
async fn verification_code_retries_after_wrong_code() {
    let server = MockServer::start().await;
    let base = server.uri();
    mount_password_and_choice(&server).await;
    Mock::given(method("POST"))
        .and(path("/adfs/ls/"))
        .and(body_string_contains("UserName="))
        .and(body_string_contains("AuthMethod=AzureMfaAuthentication"))
        .respond_with(html(fixture("adfs_mfa_code.html", &base)))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(body_string_contains("VerificationCode=111111"))
        .respond_with(html(fixture("adfs_mfa_code_error.html", &base)))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(body_string_contains("VerificationCode=222222"))
        .respond_with(html(fixture("autopost_saml.html", &base)))
        .mount(&server)
        .await;
    Mock::given(method("POST")).and(path("/surf/consume")).respond_with(html("ok".into())).mount(&server).await;

    let http = Http::with_empty_jar().unwrap();
    let rec = Recorder::default();
    *rec.codes.lock().unwrap() = vec!["222 222".into(), "111111".into()];
    let (c, o) = (creds(), fast());
    let page = complete(&http, start(&server, &http).await, &Mode::Interactive { creds: &c, handler: &rec, opts: &o })
        .await
        .unwrap();
    assert_eq!(page.body, "ok");
}

#[tokio::test]
async fn wrong_password_is_reported() {
    let server = MockServer::start().await;
    let base = server.uri();
    Mock::given(method("GET")).and(path("/adfs/ls/")).respond_with(html(fixture("adfs_login.html", &base))).mount(&server).await;
    Mock::given(method("POST")).respond_with(html(fixture("adfs_wrong_password.html", &base))).mount(&server).await;
    let http = Http::with_empty_jar().unwrap();
    let (c, o, rec) = (creds(), fast(), Recorder::default());
    let err = complete(&http, start(&server, &http).await, &Mode::Interactive { creds: &c, handler: &rec, opts: &o })
        .await
        .unwrap_err();
    assert!(matches!(err, AuthError::WrongPassword(m) if m.starts_with("Onjuiste")), "{err:?}");
}

#[tokio::test]
async fn mfa_times_out() {
    let server = MockServer::start().await;
    let base = server.uri();
    Mock::given(method("GET")).and(path("/adfs/ls/")).respond_with(html(fixture("adfs_mfa_number.html", &base))).mount(&server).await;
    Mock::given(method("POST")).respond_with(html(fixture("adfs_mfa_number.html", &base))).mount(&server).await;
    let http = Http::with_empty_jar().unwrap();
    let rec = Recorder::default();
    let c = creds();
    let mut o = fast();
    o.timeout = std::time::Duration::from_millis(100);
    let err = complete(&http, start(&server, &http).await, &Mode::Interactive { creds: &c, handler: &rec, opts: &o })
        .await
        .unwrap_err();
    assert!(matches!(err, AuthError::MfaTimeout(_)), "{err:?}");
}

#[tokio::test]
async fn silent_mode_needs_an_sso_session() {
    let server = MockServer::start().await;
    let base = server.uri();
    Mock::given(method("GET")).and(path("/adfs/ls/")).respond_with(html(fixture("adfs_login.html", &base))).mount(&server).await;
    let http = Http::with_empty_jar().unwrap();
    let err = complete(&http, start(&server, &http).await, &Mode::<NoInteraction>::Silent).await.unwrap_err();
    assert!(matches!(err, AuthError::LoginRequired));
}

#[tokio::test]
async fn silent_mode_follows_sso_handoff() {
    let server = MockServer::start().await;
    let base = server.uri();
    Mock::given(method("GET")).and(path("/adfs/ls/")).respond_with(html(fixture("autopost_saml.html", &base))).mount(&server).await;
    Mock::given(method("POST")).and(path("/surf/consume")).respond_with(html("sso".into())).mount(&server).await;
    let http = Http::with_empty_jar().unwrap();
    let page = complete(&http, start(&server, &http).await, &Mode::<NoInteraction>::Silent).await.unwrap();
    assert_eq!(page.body, "sso");
}
```

- [ ] **Step 3: Run to verify failure**

Run: `cargo test -p wh-auth --test adfs`
Expected: compile error `could not find adfs in wh_auth`.

- [ ] **Step 4: Implement** — `crates/wh-auth/src/adfs.rs`:

```rust
//! Drive the ADFS login (spec §3.1): password → choose Azure MFA → number matching (poll) or
//! verification code → SSO auto-post.

use std::future::Future;
use std::time::{Duration, Instant};

use wh_http::{Http, Page};

use crate::adfs_page::{AdfsPage, classify};
use crate::error::AuthError;

const MAX_STEPS: usize = 200;

#[derive(Clone)]
pub struct Credentials {
    pub username: String,
    pub password: String,
}

impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Credentials").field("username", &self.username).field("password", &"<redacted>").finish()
    }
}

/// How the user takes part in 2FA.
pub trait MfaHandler: Send + Sync {
    /// Called once with the number to enter in Microsoft Authenticator.
    fn on_number(&self, number: &str);
    /// Ask for a 6-digit verification code; `None` when it cannot be obtained.
    fn ask_code(&self) -> impl Future<Output = Option<String>> + Send;
}

/// For silent re-authentication: never interacts.
pub struct NoInteraction;

impl MfaHandler for NoInteraction {
    fn on_number(&self, _number: &str) {}

    async fn ask_code(&self) -> Option<String> {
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
        Self { poll_interval: Duration::from_secs(3), timeout: Duration::from_secs(150), max_code_attempts: 3 }
    }
}

pub enum Mode<'a, H: MfaHandler> {
    /// Only accept an existing ADFS SSO session; anything else is `LoginRequired`.
    Silent,
    Interactive { creds: &'a Credentials, handler: &'a H, opts: &'a AdfsOptions },
}

/// Take an ADFS page to the end of the SSO hand-off and return the page after it.
pub async fn complete<H: MfaHandler>(http: &Http, page: Page, mode: &Mode<'_, H>) -> Result<Page, AuthError> {
    let Mode::Interactive { creds, handler, opts } = mode else {
        return match classify(&page.body) {
            AdfsPage::Done => Ok(http.follow_autoposts(page).await?),
            _ => Err(AuthError::LoginRequired),
        };
    };
    let deadline = Instant::now() + opts.timeout;
    let mut page = page;
    let mut sent_password = false;
    let mut announced = false;
    let mut code_attempts = 0;

    for _ in 0..MAX_STEPS {
        if Instant::now() >= deadline {
            return Err(AuthError::MfaTimeout(opts.timeout.as_secs()));
        }
        match classify(&page.body) {
            AdfsPage::Done => return Ok(http.follow_autoposts(page).await?),
            AdfsPage::Credentials(mut form) => {
                if sent_password {
                    return Err(AuthError::WrongPassword("the login form was shown again".into()));
                }
                form.set("UserName", &creds.username);
                form.set("Password", &creds.password);
                form.set("AuthMethod", "FormsAuthentication");
                form.set("Kmsi", "true");
                sent_password = true;
                page = http.submit(&page.url, &form).await?;
            }
            AdfsPage::MethodChoice(mut form) => {
                form.set("AuthMethod", "AzureMfaAuthentication");
                page = http.submit(&page.url, &form).await?;
            }
            AdfsPage::MfaNumber { number, form } => {
                if !announced {
                    handler.on_number(&number);
                    announced = true;
                }
                tokio::time::sleep(opts.poll_interval).await;
                page = http.submit(&page.url, &form).await?;
            }
            AdfsPage::MfaCode { mut form, field, error } => {
                if code_attempts >= opts.max_code_attempts {
                    return Err(AuthError::MfaDenied(error.unwrap_or_else(|| "verification code rejected".into())));
                }
                code_attempts += 1;
                let left = deadline.saturating_duration_since(Instant::now());
                let code = tokio::time::timeout(left, handler.ask_code())
                    .await
                    .ok()
                    .flatten()
                    .ok_or(AuthError::CodeUnavailable)?;
                form.set(&field, code.split_whitespace().collect::<String>());
                page = http.submit(&page.url, &form).await?;
            }
            AdfsPage::Error(msg) => {
                let wrong_password = sent_password && !announced && code_attempts == 0;
                return Err(if wrong_password { AuthError::WrongPassword(msg) } else { AuthError::MfaDenied(msg) });
            }
            AdfsPage::Unknown => {
                return Err(AuthError::SiteChanged { url: page.url.to_string(), detail: "unrecognised ADFS page".into() });
            }
        }
    }
    Err(AuthError::SiteChanged { url: page.url.to_string(), detail: format!("ADFS did not finish after {MAX_STEPS} steps") })
}
```

Add to `crates/wh-auth/src/lib.rs`: `pub mod adfs;` and `pub use adfs::{AdfsOptions, Credentials, MfaHandler, Mode, NoInteraction};`.

- [ ] **Step 5: Run tests**

Run: `cargo test -p wh-auth`
Expected: all pass (6 new in `tests/adfs.rs`).

- [ ] **Step 6: Commit**

```bash
git add crates/wh-auth
git commit -m "feat(wh-auth): ADFS login with number matching, verification code and silent SSO

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 6: Ans and Brightspace login flows

**Files:**
- Create: `crates/wh-auth/src/sites.rs`
- Modify: `crates/wh-auth/src/lib.rs`
- Test: `crates/wh-auth/tests/sites.rs`

**Interfaces:**
- Consumes: `adfs::complete`, `Mode`, `MfaHandler`, `Endpoints`, `is_adfs`.
- Produces:
  - `pub async fn through_idp<H: MfaHandler>(http: &Http, page: Page, mode: &Mode<'_, H>) -> Result<Page, AuthError>`
  - `pub async fn login_ans<H: MfaHandler>(http: &Http, ep: &Endpoints, mode: &Mode<'_, H>) -> Result<(), AuthError>`
  - `pub async fn login_brightspace<H: MfaHandler>(http: &Http, ep: &Endpoints, mode: &Mode<'_, H>) -> Result<(), AuthError>`
  - `pub fn same_site(a: &Url, b: &Url) -> bool`

- [ ] **Step 1: Write the failing tests** — `crates/wh-auth/tests/sites.rs`:

```rust
mod common;

use common::*;
use wh_auth::{AuthError, Endpoints, Mode, NoInteraction};
use wh_auth::sites::{login_ans, login_brightspace};
use wh_http::Http;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer};

async fn mount_sso(server: &MockServer, after_consume: &str) {
    let base = server.uri();
    Mock::given(method("GET")).and(path("/adfs/ls/")).respond_with(html(fixture("autopost_saml.html", &base))).mount(server).await;
    Mock::given(method("POST")).and(path("/surf/consume")).respond_with(redirect(after_consume)).mount(server).await;
}

#[tokio::test]
async fn ans_silent_sso() {
    let server = MockServer::start().await;
    Mock::given(method("GET")).and(path("/saml/surf/index")).respond_with(redirect("/adfs/ls/?SAMLRequest=REQ")).mount(&server).await;
    mount_sso(&server, "/").await;
    Mock::given(method("GET")).and(path("/")).respond_with(html("<p>Ans</p>".into())).mount(&server).await;
    let ep = Endpoints::for_base(&server.uri().parse().unwrap());
    let http = Http::with_empty_jar().unwrap();
    login_ans(&http, &ep, &Mode::<NoInteraction>::Silent).await.unwrap();
}

#[tokio::test]
async fn ans_silent_without_sso_needs_login() {
    let server = MockServer::start().await;
    let base = server.uri();
    Mock::given(method("GET")).and(path("/saml/surf/index")).respond_with(redirect("/adfs/ls/?SAMLRequest=REQ")).mount(&server).await;
    Mock::given(method("GET")).and(path("/adfs/ls/")).respond_with(html(fixture("adfs_login.html", &base))).mount(&server).await;
    let ep = Endpoints::for_base(&server.uri().parse().unwrap());
    let http = Http::with_empty_jar().unwrap();
    let err = login_ans(&http, &ep, &Mode::<NoInteraction>::Silent).await.unwrap_err();
    assert!(matches!(err, AuthError::LoginRequired), "{err:?}");
}

#[tokio::test]
async fn ans_landing_on_sign_in_is_site_changed() {
    let server = MockServer::start().await;
    Mock::given(method("GET")).and(path("/saml/surf/index")).respond_with(redirect("/adfs/ls/?SAMLRequest=REQ")).mount(&server).await;
    mount_sso(&server, "/users/sign_in").await;
    Mock::given(method("GET")).and(path("/users/sign_in")).respond_with(html("sign in".into())).mount(&server).await;
    let ep = Endpoints::for_base(&server.uri().parse().unwrap());
    let http = Http::with_empty_jar().unwrap();
    let err = login_ans(&http, &ep, &Mode::<NoInteraction>::Silent).await.unwrap_err();
    assert!(matches!(err, AuthError::SiteChanged { .. }), "{err:?}");
}

#[tokio::test]
async fn brightspace_silent_sso_runs_login_actions() {
    let server = MockServer::start().await;
    let base = server.uri();
    Mock::given(method("GET")).and(path("/d2l/login")).respond_with(redirect("/adfs/ls/?SAMLRequest=REQ")).mount(&server).await;
    mount_sso(&server, "/d2l/shibbolethSSO/lelogin.d2l").await;
    Mock::given(method("GET"))
        .and(path("/d2l/shibbolethSSO/lelogin.d2l"))
        .respond_with(html(fixture("bs_lelogin.html", &base)))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/d2l/lp/auth/login/ProcessLoginActions.d2l"))
        .respond_with(redirect("/d2l/home"))
        .mount(&server)
        .await;
    Mock::given(method("GET")).and(path("/d2l/home")).respond_with(html("home".into())).mount(&server).await;
    let ep = Endpoints::for_base(&server.uri().parse().unwrap());
    let http = Http::with_empty_jar().unwrap();
    login_brightspace(&http, &ep, &Mode::<NoInteraction>::Silent).await.unwrap();
}
```

- [ ] **Step 2: Run to verify failure**

Run: `cargo test -p wh-auth --test sites`
Expected: compile error `could not find sites in wh_auth`.

- [ ] **Step 3: Implement** — `crates/wh-auth/src/sites.rs`:

```rust
//! Ans and Brightspace sign-in via SURFconext and ADFS (spec §3.1–3.3).

use url::Url;
use wh_http::{Http, Page};

use crate::adfs::{self, MfaHandler, Mode};
use crate::endpoints::{Endpoints, is_adfs};
use crate::error::AuthError;

pub fn same_site(a: &Url, b: &Url) -> bool {
    a.host_str() == b.host_str() && a.port_or_known_default() == b.port_or_known_default()
}

fn site_changed(page: &Page, detail: &str) -> AuthError {
    AuthError::SiteChanged { url: page.url.to_string(), detail: detail.into() }
}

/// Follow SSO hand-offs; when ADFS shows a page, let [`adfs::complete`] handle it.
pub async fn through_idp<H: MfaHandler>(http: &Http, page: Page, mode: &Mode<'_, H>) -> Result<Page, AuthError> {
    let mut page = page;
    for _ in 0..3 {
        page = http.follow_autoposts(page).await?;
        if !is_adfs(&page.url) {
            return Ok(page);
        }
        page = adfs::complete(http, page, mode).await?;
    }
    Err(site_changed(&page, "login kept returning to ADFS"))
}

pub async fn login_ans<H: MfaHandler>(http: &Http, ep: &Endpoints, mode: &Mode<'_, H>) -> Result<(), AuthError> {
    let page = http.get(&ep.ans_login_url()).await?;
    let page = through_idp(http, page, mode).await?;
    if same_site(&page.url, &ep.ans) && !page.url.path().starts_with("/users/sign_in") {
        Ok(())
    } else {
        Err(site_changed(&page, "Ans login did not end on a signed-in Ans page"))
    }
}

pub async fn login_brightspace<H: MfaHandler>(http: &Http, ep: &Endpoints, mode: &Mode<'_, H>) -> Result<(), AuthError> {
    let page = http.get(&ep.brightspace.join("/d2l/login")?).await?;
    let mut page = through_idp(http, page, mode).await?;
    // lelogin.d2l only redirects with JavaScript
    if page.body.contains("ProcessLoginActions.d2l") {
        page = http.get(&ep.brightspace.join("/d2l/lp/auth/login/ProcessLoginActions.d2l")?).await?;
    }
    if same_site(&page.url, &ep.brightspace) && page.url.path().starts_with("/d2l/home") {
        Ok(())
    } else {
        Err(site_changed(&page, "Brightspace login did not reach /d2l/home"))
    }
}
```

Add to `crates/wh-auth/src/lib.rs`: `pub mod sites;`.

- [ ] **Step 4: Run tests**

Run: `cargo test -p wh-auth`
Expected: all pass (4 new).

- [ ] **Step 5: Commit**

```bash
git add crates/wh-auth
git commit -m "feat(wh-auth): Ans and Brightspace sign-in through SURFconext/ADFS

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 7: Entra (mijn.windesheim.nl) auth code + PKCE and refresh

**Files:**
- Create: `crates/wh-auth/src/entra.rs`
- Modify: `crates/wh-auth/src/lib.rs`
- Test: `crates/wh-auth/tests/entra.rs`

**Interfaces:**
- Consumes: `adfs::complete`, `Mode`, `Endpoints::entra_path`, `EntraClient`, `is_adfs`, `wh_http::{parse_forms, find_autopost}`.
- Produces:
  - `pub struct TokenSet { pub access_token: String, pub refresh_token: Option<String>, pub expires_at: u64, pub scope: String }` (serde, `valid_for(&self, secs: u64) -> bool`)
  - `pub fn now() -> u64` (unix seconds)
  - `pub async fn authorize<H: MfaHandler>(http: &Http, ep: &Endpoints, client: &EntraClient, login_hint: &str, mode: &Mode<'_, H>) -> Result<TokenSet, AuthError>`
  - `pub async fn refresh(http: &Http, ep: &Endpoints, client: &EntraClient, refresh_token: &str) -> Result<TokenSet, AuthError>`

- [ ] **Step 1: Write the failing tests** — `crates/wh-auth/tests/entra.rs`:

```rust
mod common;

use common::*;
use wh_auth::entra::{authorize, refresh};
use wh_auth::{AuthError, Endpoints, Mode, NoInteraction};
use wh_http::Http;
use wiremock::matchers::{body_string_contains, header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn token_json() -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(serde_json::json!({
        "token_type": "Bearer", "access_token": "AT", "refresh_token": "RT", "expires_in": 3600, "scope": "api://client/scope"
    }))
}

async fn mount_until_login_srf(server: &MockServer) {
    let base = server.uri();
    Mock::given(method("GET"))
        .and(path("/tenant/oauth2/v2.0/authorize"))
        .and(query_param("client_id", "client"))
        .and(query_param("response_mode", "form_post"))
        .and(query_param("code_challenge_method", "S256"))
        .respond_with(redirect("/adfs/ls/?wa=wsignin1.0"))
        .mount(server)
        .await;
    Mock::given(method("GET")).and(path("/adfs/ls/")).respond_with(html(fixture("entra_wsfed.html", &base))).mount(server).await;
}

#[tokio::test]
async fn silent_authorize_passes_interrupts_and_redeems_code() {
    let server = MockServer::start().await;
    let base = server.uri();
    mount_until_login_srf(&server).await;
    Mock::given(method("POST"))
        .and(path("/login.srf"))
        .and(body_string_contains("wresult="))
        .respond_with(html(fixture("entra_cmsi.html", &base)))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/appverify"))
        .and(body_string_contains("ContinueAuth=true"))
        .and(body_string_contains("ctx=CTX1"))
        .and(body_string_contains("flowToken=FT1"))
        .respond_with(html(fixture("entra_kmsi.html", &base)))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/kmsi"))
        .and(body_string_contains("LoginOptions=1"))
        .respond_with(html(fixture("entra_code_formpost.html", &base)))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/tenant/oauth2/v2.0/token"))
        .and(header("origin", base.as_str()))
        .and(body_string_contains("grant_type=authorization_code"))
        .and(body_string_contains("code=CODE123"))
        .and(body_string_contains("code_verifier="))
        .respond_with(token_json())
        .mount(&server)
        .await;

    let ep = Endpoints::for_base(&base.parse().unwrap());
    let http = Http::with_empty_jar().unwrap();
    let tok = authorize(&http, &ep, &ep.mijn, "s1234567@student.windesheim.nl", &Mode::<NoInteraction>::Silent)
        .await
        .unwrap();
    assert_eq!(tok.access_token, "AT");
    assert_eq!(tok.refresh_token.as_deref(), Some("RT"));
    assert!(tok.valid_for(3000));
}

#[tokio::test]
async fn entra_error_page_is_reported() {
    let server = MockServer::start().await;
    let base = server.uri();
    mount_until_login_srf(&server).await;
    Mock::given(method("POST")).and(path("/login.srf")).respond_with(html(fixture("entra_error.html", &base))).mount(&server).await;
    let ep = Endpoints::for_base(&base.parse().unwrap());
    let http = Http::with_empty_jar().unwrap();
    let err = authorize(&http, &ep, &ep.mijn, "x", &Mode::<NoInteraction>::Silent).await.unwrap_err();
    assert!(matches!(&err, AuthError::Entra(m) if m.contains("AADSTS90094")), "{err:?}");
}

#[tokio::test]
async fn sign_in_page_in_silent_mode_needs_login() {
    let server = MockServer::start().await;
    let base = server.uri();
    Mock::given(method("GET"))
        .and(path("/tenant/oauth2/v2.0/authorize"))
        .respond_with(html(fixture("entra_signin.html", &base)))
        .mount(&server)
        .await;
    let ep = Endpoints::for_base(&base.parse().unwrap());
    let http = Http::with_empty_jar().unwrap();
    let err = authorize(&http, &ep, &ep.mijn, "x", &Mode::<NoInteraction>::Silent).await.unwrap_err();
    assert!(matches!(err, AuthError::LoginRequired), "{err:?}");
}

#[tokio::test]
async fn refresh_token_grant() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/tenant/oauth2/v2.0/token"))
        .and(body_string_contains("grant_type=refresh_token"))
        .and(body_string_contains("refresh_token=OLD"))
        .respond_with(token_json())
        .mount(&server)
        .await;
    let ep = Endpoints::for_base(&server.uri().parse().unwrap());
    let http = Http::with_empty_jar().unwrap();
    assert_eq!(refresh(&http, &ep, &ep.mijn, "OLD").await.unwrap().access_token, "AT");
}

#[tokio::test]
async fn token_error_is_reported() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/tenant/oauth2/v2.0/token"))
        .respond_with(ResponseTemplate::new(400).set_body_json(serde_json::json!({
            "error": "invalid_grant", "error_description": "AADSTS700084: refresh token expired"
        })))
        .mount(&server)
        .await;
    let ep = Endpoints::for_base(&server.uri().parse().unwrap());
    let http = Http::with_empty_jar().unwrap();
    let err = refresh(&http, &ep, &ep.mijn, "OLD").await.unwrap_err();
    assert!(matches!(&err, AuthError::Token(m) if m.starts_with("invalid_grant")), "{err:?}");
}
```

Add `serde_json.workspace = true` to `[dev-dependencies]` of `crates/wh-auth/Cargo.toml`.

- [ ] **Step 2: Run to verify failure**

Run: `cargo test -p wh-auth --test entra`
Expected: compile error `could not find entra in wh_auth`.

- [ ] **Step 3: Implement** — `crates/wh-auth/src/entra.rs`:

```rust
//! Microsoft Entra auth code + PKCE for mijn.windesheim.nl (spec §3.4). Entra federates to the
//! same ADFS, so an existing ADFS session gives a token without 2FA.

use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use sha2::Digest;
use wh_http::{Http, Page, find_autopost, parse_forms};

use crate::adfs::{self, MfaHandler, Mode};
use crate::endpoints::{EntraClient, Endpoints, is_adfs};
use crate::error::AuthError;

const MAX_STEPS: usize = 15;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenSet {
    pub access_token: String,
    pub refresh_token: Option<String>,
    /// Unix seconds.
    pub expires_at: u64,
    pub scope: String,
}

impl TokenSet {
    /// Still valid for at least `secs` seconds.
    pub fn valid_for(&self, secs: u64) -> bool {
        self.expires_at > now() + secs
    }
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

struct Pkce {
    verifier: String,
    challenge: String,
}

fn pkce() -> Pkce {
    let mut raw = [0u8; 32];
    rand::fill(&mut raw);
    let verifier = URL_SAFE_NO_PAD.encode(raw);
    let challenge = URL_SAFE_NO_PAD.encode(sha2::Sha256::digest(verifier.as_bytes()));
    Pkce { verifier, challenge }
}

/// The `$Config` object Microsoft's login pages embed.
#[derive(Debug, Deserialize)]
struct EstsConfig {
    pgid: Option<String>,
    #[serde(rename = "urlPost")]
    url_post: Option<String>,
    #[serde(rename = "sCtx")]
    ctx: Option<String>,
    #[serde(rename = "sFT")]
    flow_token: Option<String>,
    canary: Option<String>,
    #[serde(rename = "strServiceExceptionMessage")]
    error: Option<String>,
}

fn ests_config(html: &str) -> Option<EstsConfig> {
    let start = html.find("$Config=")? + "$Config=".len();
    serde_json::Deserializer::from_str(&html[start..]).into_iter::<EstsConfig>().next()?.ok()
}

/// A `form_post` back to our redirect URI: the authorization code (or an OAuth error).
fn code_form(page: &Page, client: &EntraClient) -> Result<Option<String>, AuthError> {
    for form in parse_forms(&page.body) {
        let Ok(target) = form.target(&page.url) else { continue };
        if target.origin() != client.redirect_uri.origin() || target.path() != client.redirect_uri.path() {
            continue;
        }
        if let Some(err) = form.get("error") {
            return Err(AuthError::Entra(format!("{err}: {}", form.get("error_description").unwrap_or(""))));
        }
        if let Some(code) = form.get("code") {
            return Ok(Some(code.to_owned()));
        }
    }
    Ok(None)
}

pub async fn authorize<H: MfaHandler>(
    http: &Http,
    ep: &Endpoints,
    client: &EntraClient,
    login_hint: &str,
    mode: &Mode<'_, H>,
) -> Result<TokenSet, AuthError> {
    let pk = pkce();
    let mut url = ep.entra_path("authorize");
    url.query_pairs_mut()
        .append_pair("client_id", &client.client_id)
        .append_pair("response_type", "code")
        .append_pair("redirect_uri", client.redirect_uri.as_str())
        .append_pair("scope", &client.scope)
        .append_pair("code_challenge", &pk.challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("response_mode", "form_post")
        .append_pair("login_hint", login_hint);
    let mut page = http.get(&url).await?;

    for _ in 0..MAX_STEPS {
        if let Some(code) = code_form(&page, client)? {
            return token_request(
                http,
                ep,
                client,
                vec![
                    ("grant_type".into(), "authorization_code".into()),
                    ("code".into(), code),
                    ("redirect_uri".into(), client.redirect_uri.to_string()),
                    ("code_verifier".into(), pk.verifier),
                ],
            )
            .await;
        }
        if is_adfs(&page.url) {
            page = adfs::complete(http, page, mode).await?;
            continue;
        }
        if let Some(cfg) = ests_config(&page.body) {
            if let Some(err) = cfg.error.filter(|e| !e.is_empty()) {
                return Err(AuthError::Entra(err));
            }
            let pgid = cfg.pgid.unwrap_or_default();
            let mut fields: Vec<(String, String)> = match pgid.as_str() {
                "CmsiInterrupt" => vec![("ContinueAuth".into(), "true".into()), ("iscsrfspeedbump".into(), "false".into())],
                "KmsiInterrupt" => vec![("LoginOptions".into(), "1".into()), ("type".into(), "28".into())],
                _ if matches!(mode, Mode::Silent) => return Err(AuthError::LoginRequired),
                _ => {
                    return Err(AuthError::SiteChanged {
                        url: page.url.to_string(),
                        detail: format!("unexpected Microsoft page {pgid}"),
                    });
                }
            };
            fields.push(("ctx".into(), cfg.ctx.unwrap_or_default()));
            fields.push(("flowToken".into(), cfg.flow_token.unwrap_or_default()));
            fields.push(("canary".into(), cfg.canary.unwrap_or_default()));
            let target = page.url.join(cfg.url_post.as_deref().unwrap_or_default())?;
            page = http.post_form(&target, &fields).await?;
            continue;
        }
        if find_autopost(&page.body).is_some() {
            page = http.follow_autoposts(page).await?;
            continue;
        }
        return Err(AuthError::SiteChanged { url: page.url.to_string(), detail: "unrecognised Microsoft login page".into() });
    }
    Err(AuthError::SiteChanged { url: page.url.to_string(), detail: "Microsoft login did not finish".into() })
}

pub async fn refresh(http: &Http, ep: &Endpoints, client: &EntraClient, refresh_token: &str) -> Result<TokenSet, AuthError> {
    token_request(
        http,
        ep,
        client,
        vec![("grant_type".into(), "refresh_token".into()), ("refresh_token".into(), refresh_token.into())],
    )
    .await
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: Option<String>,
    refresh_token: Option<String>,
    expires_in: Option<u64>,
    scope: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
}

async fn token_request(
    http: &Http,
    ep: &Endpoints,
    client: &EntraClient,
    mut fields: Vec<(String, String)>,
) -> Result<TokenSet, AuthError> {
    fields.push(("client_id".into(), client.client_id.clone()));
    fields.push(("scope".into(), client.scope.clone()));
    let mut req = http.client().post(ep.entra_path("token")).form(&fields);
    if let Some(origin) = &client.origin {
        req = req.header(reqwest::header::ORIGIN, origin);
    }
    let resp: TokenResponse = req.send().await?.json().await?;
    match resp.access_token {
        Some(access_token) => Ok(TokenSet {
            access_token,
            refresh_token: resp.refresh_token,
            expires_at: now() + resp.expires_in.unwrap_or(3600),
            scope: resp.scope.unwrap_or_default(),
        }),
        None => Err(AuthError::Token(format!(
            "{}: {}",
            resp.error.unwrap_or_default(),
            resp.error_description.unwrap_or_default()
        ))),
    }
}
```

Add to `crates/wh-auth/src/lib.rs`: `pub mod entra;` and `pub use entra::TokenSet;`.

- [ ] **Step 4: Run tests**

Run: `cargo test -p wh-auth`
Expected: all pass (5 new).

- [ ] **Step 5: Commit**

```bash
git add crates/wh-auth
git commit -m "feat(wh-auth): Entra auth code + PKCE with interrupts, refresh grant

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 8: `wh-session` secrets, paths/config and encrypted session file with lock

**Files:**
- Create: `crates/wh-session/src/error.rs`, `crates/wh-session/src/secrets.rs`, `crates/wh-session/src/paths.rs`, `crates/wh-session/src/store.rs`
- Modify: `crates/wh-session/src/lib.rs`

**Interfaces:**
- Consumes: `wh_auth::{AuthError, TokenSet}`, `wh_http::HttpError`.
- Produces:
  - `pub enum SessionError { Auth(AuthError), Http(HttpError), Keychain(String), Io(std::io::Error), Corrupt, NoAccount, NoPassword, LoginRequired, LockTimeout(String) }`
  - `pub trait SecretStore: Send + Sync { fn get(&self, key: &str) -> Result<Option<Vec<u8>>, SessionError>; fn set(&self, key: &str, value: &[u8]) -> Result<(), SessionError>; fn delete(&self, key: &str) -> Result<(), SessionError>; }`
  - `pub struct KeyringStore` (`Default` = service `windesheim-mcp-v2`), `pub struct MemoryStore` (`Default`)
  - `pub const SESSION_KEY: &str`, `pub fn password_key(account: &str) -> String`
  - `pub struct Paths { pub config_dir: PathBuf, pub state_dir: PathBuf }` with `Paths::detect()`, `Paths::in_dir(&Path)`
  - `pub struct Config { pub account: Option<String> }` with `Config::load(&Paths)`, `save(&self, &Paths)`, `account(&self) -> Option<String>`; `pub fn normalize_account(&str) -> String`
  - `pub struct SessionData { pub cookies: String, pub mijn_token: Option<TokenSet>, pub logged_in_at: Option<u64> }`
  - `pub struct SessionFile` with `new(&Path)`, `load(&[u8; 32]) -> Result<SessionData>`, `save(&[u8; 32], &SessionData)`, `remove()`, `async lock(Duration) -> Result<LockGuard>`

- [ ] **Step 1: Write the failing tests** — `crates/wh-session/src/store.rs` (test module only for now):

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const KEY: [u8; 32] = [7; 32];

    #[test]
    fn roundtrip_and_missing_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = SessionFile::new(dir.path());
        assert_eq!(file.load(&KEY).unwrap(), SessionData::default());
        let data = SessionData { cookies: "[]".into(), mijn_token: None, logged_in_at: Some(42) };
        file.save(&KEY, &data).unwrap();
        assert_eq!(file.load(&KEY).unwrap(), data);
        let raw = std::fs::read(dir.path().join("session.bin")).unwrap();
        assert_eq!(&raw[..4], b"WHS1");
        assert!(!String::from_utf8_lossy(&raw).contains("logged_in_at"));
    }

    #[test]
    fn wrong_key_is_corrupt() {
        let dir = tempfile::tempdir().unwrap();
        let file = SessionFile::new(dir.path());
        file.save(&KEY, &SessionData::default()).unwrap();
        assert!(matches!(file.load(&[8; 32]), Err(SessionError::Corrupt)));
    }

    #[cfg(unix)]
    #[test]
    fn file_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let file = SessionFile::new(dir.path());
        file.save(&KEY, &SessionData::default()).unwrap();
        let mode = std::fs::metadata(dir.path().join("session.bin")).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[tokio::test]
    async fn second_lock_waits_then_times_out() {
        let dir = tempfile::tempdir().unwrap();
        let a = SessionFile::new(dir.path());
        let b = SessionFile::new(dir.path());
        let guard = a.lock(Duration::from_secs(1)).await.unwrap();
        assert!(matches!(b.lock(Duration::from_millis(120)).await, Err(SessionError::LockTimeout(_))));
        drop(guard);
        b.lock(Duration::from_millis(120)).await.unwrap();
    }
}
```

- [ ] **Step 2: Implement errors** — `crates/wh-session/src/error.rs`:

```rust
use wh_auth::AuthError;
use wh_http::HttpError;

#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error(transparent)]
    Auth(#[from] AuthError),
    #[error(transparent)]
    Http(#[from] HttpError),
    #[error("keychain: {0}")]
    Keychain(String),
    #[error("session file: {0}")]
    Io(#[from] std::io::Error),
    #[error("the session file is corrupt or was encrypted with another key")]
    Corrupt,
    #[error("no account configured; run `windesheim-mcp setup`")]
    NoAccount,
    #[error("no password stored; run `windesheim-mcp setup`")]
    NoPassword,
    #[error("login required: run `windesheim-mcp login` (or call the `login` tool)")]
    LoginRequired,
    #[error("timed out waiting for the session lock {0}")]
    LockTimeout(String),
}
```

- [ ] **Step 3: Implement secrets** — `crates/wh-session/src/secrets.rs`:

```rust
//! Secrets live in the OS keychain (Windows Credential Manager, macOS Keychain, Secret Service).

use std::collections::HashMap;
use std::sync::Mutex;

use crate::error::SessionError;

pub const SESSION_KEY: &str = "session-key";

pub fn password_key(account: &str) -> String {
    format!("password:{account}")
}

pub trait SecretStore: Send + Sync {
    fn get(&self, key: &str) -> Result<Option<Vec<u8>>, SessionError>;
    fn set(&self, key: &str, value: &[u8]) -> Result<(), SessionError>;
    fn delete(&self, key: &str) -> Result<(), SessionError>;
}

pub struct KeyringStore {
    service: String,
}

impl KeyringStore {
    pub fn new(service: impl Into<String>) -> Self {
        Self { service: service.into() }
    }

    fn entry(&self, key: &str) -> Result<keyring::Entry, SessionError> {
        keyring::Entry::new(&self.service, key).map_err(keychain)
    }
}

impl Default for KeyringStore {
    fn default() -> Self {
        Self::new("windesheim-mcp-v2")
    }
}

fn keychain(e: keyring::Error) -> SessionError {
    SessionError::Keychain(e.to_string())
}

impl SecretStore for KeyringStore {
    fn get(&self, key: &str) -> Result<Option<Vec<u8>>, SessionError> {
        match self.entry(key)?.get_secret() {
            Ok(v) => Ok(Some(v)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(keychain(e)),
        }
    }

    fn set(&self, key: &str, value: &[u8]) -> Result<(), SessionError> {
        self.entry(key)?.set_secret(value).map_err(keychain)
    }

    fn delete(&self, key: &str) -> Result<(), SessionError> {
        match self.entry(key)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(keychain(e)),
        }
    }
}

/// In-memory store for tests.
#[derive(Default)]
pub struct MemoryStore(Mutex<HashMap<String, Vec<u8>>>);

impl SecretStore for MemoryStore {
    fn get(&self, key: &str) -> Result<Option<Vec<u8>>, SessionError> {
        Ok(self.0.lock().map_err(|e| SessionError::Keychain(e.to_string()))?.get(key).cloned())
    }

    fn set(&self, key: &str, value: &[u8]) -> Result<(), SessionError> {
        self.0.lock().map_err(|e| SessionError::Keychain(e.to_string()))?.insert(key.into(), value.to_vec());
        Ok(())
    }

    fn delete(&self, key: &str) -> Result<(), SessionError> {
        self.0.lock().map_err(|e| SessionError::Keychain(e.to_string()))?.remove(key);
        Ok(())
    }
}
```

- [ ] **Step 4: Implement paths and config** — `crates/wh-session/src/paths.rs`:

```rust
//! Where config and session live. `WINDESHEIM_CONFIG_DIR` / `WINDESHEIM_STATE_DIR` override.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::SessionError;

#[derive(Debug, Clone)]
pub struct Paths {
    pub config_dir: PathBuf,
    pub state_dir: PathBuf,
}

impl Paths {
    pub fn detect() -> Self {
        let dirs = directories::ProjectDirs::from("", "", "windesheim-mcp");
        let env = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
        let config_dir = env("WINDESHEIM_CONFIG_DIR")
            .or_else(|| dirs.as_ref().map(|d| d.config_dir().to_path_buf()))
            .unwrap_or_else(|| PathBuf::from(".windesheim-mcp"));
        let state_dir = env("WINDESHEIM_STATE_DIR")
            .or_else(|| dirs.as_ref().map(|d| d.state_dir().unwrap_or(d.data_local_dir()).to_path_buf()))
            .unwrap_or_else(|| PathBuf::from(".windesheim-mcp"));
        Self { config_dir, state_dir }
    }

    /// Both dirs inside `dir` (tests).
    pub fn in_dir(dir: &Path) -> Self {
        Self { config_dir: dir.join("config"), state_dir: dir.join("state") }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    pub account: Option<String>,
}

impl Config {
    fn path(paths: &Paths) -> PathBuf {
        paths.config_dir.join("config.json")
    }

    pub fn load(paths: &Paths) -> Result<Self, SessionError> {
        match std::fs::read(Self::path(paths)) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| SessionError::Corrupt),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.into()),
        }
    }

    pub fn save(&self, paths: &Paths) -> Result<(), SessionError> {
        std::fs::create_dir_all(&paths.config_dir)?;
        let json = serde_json::to_vec_pretty(self).map_err(|_| SessionError::Corrupt)?;
        std::fs::write(Self::path(paths), json)?;
        Ok(())
    }

    /// `WINDESHEIM_ACCOUNT` wins over the config file.
    pub fn account(&self) -> Option<String> {
        std::env::var("WINDESHEIM_ACCOUNT")
            .ok()
            .filter(|a| !a.trim().is_empty())
            .map(|a| normalize_account(&a))
            .or_else(|| self.account.clone())
    }
}

/// `S1234567` → `s1234567@student.windesheim.nl`; full addresses are lowercased.
pub fn normalize_account(input: &str) -> String {
    let t = input.trim().to_ascii_lowercase();
    if t.contains('@') { t } else { format!("{t}@student.windesheim.nl") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_accounts() {
        assert_eq!(normalize_account(" S1234567 "), "s1234567@student.windesheim.nl");
        assert_eq!(normalize_account("P1@Windesheim.nl"), "p1@windesheim.nl");
    }

    #[test]
    fn config_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::in_dir(dir.path());
        assert_eq!(Config::load(&paths).unwrap(), Config::default());
        let cfg = Config { account: Some("s1234567@student.windesheim.nl".into()) };
        cfg.save(&paths).unwrap();
        assert_eq!(Config::load(&paths).unwrap(), cfg);
    }
}
```

- [ ] **Step 5: Implement the session file** — put above the tests in `crates/wh-session/src/store.rs`:

```rust
//! Encrypted session file (XChaCha20-Poly1305, key in the keychain) plus a lock file, so several
//! server processes share one session (spec §6.2). Format: `WHS1` | 24-byte nonce | ciphertext.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use chacha20poly1305::aead::{Aead, Generate, Key, KeyInit};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};
use wh_auth::TokenSet;

use crate::error::SessionError;

const MAGIC: &[u8; 4] = b"WHS1";
const NONCE_LEN: usize = 24;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionData {
    /// cookie_store JSON (see `wh_http::jar_to_json`).
    pub cookies: String,
    pub mijn_token: Option<TokenSet>,
    pub logged_in_at: Option<u64>,
}

pub struct SessionFile {
    path: PathBuf,
    lock_path: PathBuf,
}

/// Holds the exclusive lock until dropped.
pub struct LockGuard {
    _file: File,
}

impl SessionFile {
    pub fn new(dir: &Path) -> Self {
        Self { path: dir.join("session.bin"), lock_path: dir.join("session.lock") }
    }

    pub fn exists(&self) -> bool {
        self.path.exists()
    }

    pub fn load(&self, key: &[u8; 32]) -> Result<SessionData, SessionError> {
        let bytes = match std::fs::read(&self.path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(SessionData::default()),
            Err(e) => return Err(e.into()),
        };
        let plain = decrypt(key, &bytes)?;
        serde_json::from_slice(&plain).map_err(|_| SessionError::Corrupt)
    }

    pub fn save(&self, key: &[u8; 32], data: &SessionData) -> Result<(), SessionError> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let plain = serde_json::to_vec(data).map_err(|_| SessionError::Corrupt)?;
        let tmp = self.path.with_extension("tmp");
        write_private(&tmp, &encrypt(key, &plain)?)?;
        std::fs::rename(&tmp, &self.path)?;
        Ok(())
    }

    pub fn remove(&self) -> Result<(), SessionError> {
        match std::fs::remove_file(&self.path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    /// Exclusive lock across processes; polls every 50 ms until `wait` has passed.
    pub async fn lock(&self, wait: Duration) -> Result<LockGuard, SessionError> {
        if let Some(dir) = self.lock_path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let file = OpenOptions::new().create(true).truncate(false).write(true).open(&self.lock_path)?;
        let deadline = Instant::now() + wait;
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(LockGuard { _file: file }),
                Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                Err(TryLockError::WouldBlock) => {
                    return Err(SessionError::LockTimeout(self.lock_path.display().to_string()));
                }
                Err(TryLockError::Error(e)) => return Err(e.into()),
            }
        }
    }
}

fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut opts = OpenOptions::new();
    opts.create(true).truncate(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(path)?;
    f.write_all(bytes)?;
    f.sync_all()
}

fn cipher(key: &[u8; 32]) -> Result<XChaCha20Poly1305, SessionError> {
    let key = Key::<XChaCha20Poly1305>::try_from(&key[..]).map_err(|_| SessionError::Corrupt)?;
    Ok(XChaCha20Poly1305::new(&key))
}

fn encrypt(key: &[u8; 32], plain: &[u8]) -> Result<Vec<u8>, SessionError> {
    let nonce = XNonce::generate();
    let ct = cipher(key)?.encrypt(&nonce, plain).map_err(|_| SessionError::Corrupt)?;
    let mut out = Vec::with_capacity(MAGIC.len() + NONCE_LEN + ct.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(nonce.as_slice());
    out.extend_from_slice(&ct);
    Ok(out)
}

fn decrypt(key: &[u8; 32], bytes: &[u8]) -> Result<Vec<u8>, SessionError> {
    if bytes.len() < MAGIC.len() + NONCE_LEN || &bytes[..MAGIC.len()] != MAGIC {
        return Err(SessionError::Corrupt);
    }
    let nonce = XNonce::try_from(&bytes[MAGIC.len()..MAGIC.len() + NONCE_LEN]).map_err(|_| SessionError::Corrupt)?;
    cipher(key)?.decrypt(&nonce, &bytes[MAGIC.len() + NONCE_LEN..]).map_err(|_| SessionError::Corrupt)
}
```

Replace `crates/wh-session/src/lib.rs`:

```rust
//! Credentials, the encrypted shared session, and the re-authentication ladder (spec §6).

pub mod error;
pub mod paths;
pub mod secrets;
pub mod store;

pub use error::SessionError;
pub use paths::{Config, Paths, normalize_account};
pub use secrets::{KeyringStore, MemoryStore, SESSION_KEY, SecretStore, password_key};
pub use store::{LockGuard, SessionData, SessionFile};
```

- [ ] **Step 6: Run tests**

Run: `cargo test -p wh-session`
Expected: 6 passed (4 store, 2 paths). If the `Key::try_from` / `XNonce::try_from` slice conversions fail to compile on chacha20poly1305 0.11, check `cargo doc -p chacha20poly1305 --open` for the `hybrid_array::Array` `TryFrom<&[u8]>` impl; the API was verified to compile on 2026-12-01.

- [ ] **Step 7: Commit**

```bash
git add crates/wh-session
git commit -m "feat(wh-session): keychain secrets, config/paths, encrypted session file with lock

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 9: `SessionManager` — login, re-auth ladder, status, logout

**Files:**
- Create: `crates/wh-session/src/manager.rs`
- Modify: `crates/wh-session/src/lib.rs`
- Test: `crates/wh-session/tests/manager.rs`, `crates/wh-session/tests/fixtures` (symlink-free: tests read `../wh-auth/tests/fixtures`)

**Interfaces:**
- Consumes: everything from Tasks 3–8.
- Produces:
  - `pub enum Source { Ans, Brightspace, Mijn }` (`Source::ALL`, `as_str()`, `Display`, serde `snake_case`)
  - `pub enum SourceState { Active, LoginRequired, Error { message: String } }` (serde tag `state`)
  - `pub struct SourceStatus { pub source: Source, pub state: SourceState }`
  - `pub struct Status { pub account: String, pub logged_in_at: Option<u64>, pub sources: Vec<SourceStatus> }`
  - `pub struct SessionManager<S: SecretStore>` with `new(secrets: S, state_dir: &Path, ep: Endpoints, account: String)`, `account(&self) -> &str`, `credentials(&self) -> Result<Credentials>`, `store_password(&self, &str)`, `async login<H: MfaHandler>(&self, &H, &AdfsOptions) -> Result<Vec<SourceStatus>>`, `async ensure(&self, Source) -> Result<()>`, `async status(&self) -> Result<Status>`, `logout(&self, forget_password: bool)`

- [ ] **Step 1: Write the failing tests** — `crates/wh-session/tests/manager.rs`:

```rust
use std::sync::Mutex;
use std::time::Duration;

use wh_auth::{AdfsOptions, Endpoints, MfaHandler};
use wh_session::manager::{SessionManager, Source, SourceState};
use wh_session::{MemoryStore, SecretStore, SessionError, password_key};
use wiremock::matchers::{body_string_contains, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const ACCOUNT: &str = "s1234567@student.windesheim.nl";

fn fixture(name: &str, base: &str) -> String {
    let p = format!("{}/../wh-auth/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&p).unwrap().replace("https://sts.windesheim.nl:443", base).replace("__BASE__", base)
}
fn html(body: String) -> ResponseTemplate {
    ResponseTemplate::new(200).insert_header("content-type", "text/html").set_body_string(body)
}
fn redirect(to: &str) -> ResponseTemplate {
    ResponseTemplate::new(302).insert_header("location", to)
}

fn manager(server: &MockServer, dir: &std::path::Path) -> SessionManager<MemoryStore> {
    let secrets = MemoryStore::default();
    secrets.set(&password_key(ACCOUNT), b"pw").unwrap();
    SessionManager::new(secrets, dir, Endpoints::for_base(&server.uri().parse().unwrap()), ACCOUNT.into())
}

#[derive(Default)]
struct Rec(Mutex<Vec<String>>);
impl MfaHandler for Rec {
    fn on_number(&self, n: &str) {
        self.0.lock().unwrap().push(n.into());
    }
    async fn ask_code(&self) -> Option<String> {
        None
    }
}

#[tokio::test]
async fn credentials_come_from_the_keychain() {
    let server = MockServer::start().await;
    let dir = tempfile::tempdir().unwrap();
    let m = manager(&server, dir.path());
    assert_eq!(m.credentials().unwrap().password, "pw");
    let empty = SessionManager::new(MemoryStore::default(), dir.path(), Endpoints::default(), ACCOUNT.into());
    // only fails when WINDESHEIM_PASSWORD is not set in the test environment
    if std::env::var_os("WINDESHEIM_PASSWORD").is_none() {
        assert!(matches!(empty.credentials(), Err(SessionError::NoPassword)));
    }
}

#[tokio::test]
async fn ensure_ans_with_live_session_does_not_log_in() {
    let server = MockServer::start().await;
    Mock::given(method("GET")).and(path("/my/results")).respond_with(html("results".into())).mount(&server).await;
    let dir = tempfile::tempdir().unwrap();
    manager(&server, dir.path()).ensure(Source::Ans).await.unwrap();
}

#[tokio::test]
async fn ensure_ans_relogs_silently_via_adfs_sso() {
    let server = MockServer::start().await;
    let base = server.uri();
    Mock::given(method("GET")).and(path("/my/results")).respond_with(redirect("/users/sign_in")).mount(&server).await;
    Mock::given(method("GET")).and(path("/users/sign_in")).respond_with(html("sign in".into())).mount(&server).await;
    Mock::given(method("GET")).and(path("/saml/surf/index")).respond_with(redirect("/adfs/ls/?SAMLRequest=REQ")).mount(&server).await;
    Mock::given(method("GET")).and(path("/adfs/ls/")).respond_with(html(fixture("autopost_saml.html", &base))).mount(&server).await;
    Mock::given(method("POST"))
        .and(path("/surf/consume"))
        .respond_with(redirect("/").insert_header("set-cookie", "__Host-ans_session=abc; Path=/"))
        .mount(&server)
        .await;
    Mock::given(method("GET")).and(path("/")).respond_with(html("ans".into())).mount(&server).await;
    let dir = tempfile::tempdir().unwrap();
    manager(&server, dir.path()).ensure(Source::Ans).await.unwrap();
    assert!(dir.path().join("session.bin").exists());
}

#[tokio::test]
async fn ensure_without_sso_returns_login_required() {
    let server = MockServer::start().await;
    let base = server.uri();
    Mock::given(method("GET")).and(path("/my/results")).respond_with(redirect("/users/sign_in")).mount(&server).await;
    Mock::given(method("GET")).and(path("/users/sign_in")).respond_with(html("sign in".into())).mount(&server).await;
    Mock::given(method("GET")).and(path("/saml/surf/index")).respond_with(redirect("/adfs/ls/?SAMLRequest=REQ")).mount(&server).await;
    Mock::given(method("GET")).and(path("/adfs/ls/")).respond_with(html(fixture("adfs_login.html", &base))).mount(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let err = manager(&server, dir.path()).ensure(Source::Ans).await.unwrap_err();
    assert!(matches!(err, SessionError::LoginRequired), "{err:?}");
}

#[tokio::test]
async fn login_reports_every_source() {
    let server = MockServer::start().await;
    let base = server.uri();
    Mock::given(method("GET")).and(path("/saml/surf/index")).respond_with(redirect("/adfs/ls/?SAMLRequest=REQ")).mount(&server).await;
    Mock::given(method("GET")).and(path("/adfs/ls/")).respond_with(html(fixture("adfs_login.html", &base))).mount(&server).await;
    Mock::given(method("POST"))
        .and(path("/adfs/ls/"))
        .and(body_string_contains("Password=pw"))
        .respond_with(html(fixture("adfs_mfa_number.html", &base)))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/adfs/ls/"))
        .and(body_string_contains("Context="))
        .respond_with(html(fixture("autopost_saml.html", &base)))
        .mount(&server)
        .await;
    Mock::given(method("POST")).and(path("/surf/consume")).respond_with(redirect("/")).mount(&server).await;
    Mock::given(method("GET")).and(path("/")).respond_with(html("ans".into())).mount(&server).await;
    // Brightspace and Entra are not mocked: wiremock answers 404, which must become an error state.
    let dir = tempfile::tempdir().unwrap();
    let rec = Rec::default();
    let opts = AdfsOptions { poll_interval: Duration::from_millis(10), timeout: Duration::from_secs(5), max_code_attempts: 3 };
    let report = manager(&server, dir.path()).login(&rec, &opts).await.unwrap();
    assert_eq!(*rec.0.lock().unwrap(), vec!["79".to_string()]);
    assert_eq!(report[0].source, Source::Ans);
    assert_eq!(report[0].state, SourceState::Active);
    assert!(matches!(report[1].state, SourceState::Error { .. }), "{:?}", report[1]);
    assert!(matches!(report[2].state, SourceState::Error { .. }), "{:?}", report[2]);
}

#[tokio::test]
async fn status_probes_without_logging_in() {
    let server = MockServer::start().await;
    Mock::given(method("GET")).and(path("/my/results")).respond_with(html("results".into())).mount(&server).await;
    Mock::given(method("GET"))
        .and(path("/d2l/api/lp/1.43/users/whoami"))
        .respond_with(ResponseTemplate::new(403).set_body_string("{ Errors: [] }"))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let st = manager(&server, dir.path()).status().await.unwrap();
    assert_eq!(st.account, ACCOUNT);
    let states: Vec<_> = st.sources.iter().map(|s| (s.source, s.state.clone())).collect();
    assert_eq!(
        states,
        vec![
            (Source::Ans, SourceState::Active),
            (Source::Brightspace, SourceState::LoginRequired),
            (Source::Mijn, SourceState::LoginRequired),
        ]
    );
}

#[tokio::test]
async fn logout_removes_session_and_optionally_password() {
    let server = MockServer::start().await;
    Mock::given(method("GET")).and(path("/my/results")).respond_with(html("r".into())).mount(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let m = manager(&server, dir.path());
    m.ensure(Source::Ans).await.unwrap();
    assert!(dir.path().join("session.bin").exists());
    m.logout(false).unwrap();
    assert!(!dir.path().join("session.bin").exists());
    assert!(m.credentials().is_ok());
    m.logout(true).unwrap();
    if std::env::var_os("WINDESHEIM_PASSWORD").is_none() {
        assert!(matches!(m.credentials(), Err(SessionError::NoPassword)));
    }
}
```

- [ ] **Step 2: Run to verify failure**

Run: `cargo test -p wh-session --test manager`
Expected: compile error `could not find manager in wh_session`.

- [ ] **Step 3: Implement** — `crates/wh-session/src/manager.rs`:

```rust
//! The re-auth ladder (spec §6.3): current session → silent ADFS SSO → silent Entra → LoginRequired.

use std::path::Path;
use std::time::Duration;

use serde::Serialize;
use wh_auth::entra::{self, TokenSet, now};
use wh_auth::sites::{login_ans, login_brightspace, same_site};
use wh_auth::{AdfsOptions, AuthError, Credentials, Endpoints, MfaHandler, Mode, NoInteraction};
use wh_http::{Http, jar_from_json, jar_to_json};

use crate::error::SessionError;
use crate::secrets::{SESSION_KEY, SecretStore, password_key};
use crate::store::{LockGuard, SessionData, SessionFile};

const LOCK_WAIT: Duration = Duration::from_secs(30);
const TOKEN_MARGIN_SECS: u64 = 120;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Ans,
    Brightspace,
    Mijn,
}

impl Source {
    pub const ALL: [Source; 3] = [Source::Ans, Source::Brightspace, Source::Mijn];

    pub fn as_str(self) -> &'static str {
        match self {
            Source::Ans => "ans",
            Source::Brightspace => "brightspace",
            Source::Mijn => "mijn",
        }
    }
}

impl std::fmt::Display for Source {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum SourceState {
    Active,
    LoginRequired,
    Error { message: String },
}

impl SourceState {
    fn from_auth(result: &Result<(), AuthError>) -> Self {
        match result {
            Ok(()) => SourceState::Active,
            Err(AuthError::LoginRequired) => SourceState::LoginRequired,
            Err(e) => SourceState::Error { message: e.to_string() },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SourceStatus {
    pub source: Source,
    #[serde(flatten)]
    pub state: SourceState,
}

#[derive(Debug, Clone, Serialize)]
pub struct Status {
    pub account: String,
    pub logged_in_at: Option<u64>,
    pub sources: Vec<SourceStatus>,
}

pub struct SessionManager<S: SecretStore> {
    secrets: S,
    file: SessionFile,
    ep: Endpoints,
    account: String,
}

/// An open session: holds the lock until dropped.
struct Open {
    _guard: LockGuard,
    key: [u8; 32],
    data: SessionData,
    http: Http,
}

fn login_required(e: AuthError) -> SessionError {
    match e {
        AuthError::LoginRequired => SessionError::LoginRequired,
        other => other.into(),
    }
}

impl<S: SecretStore> SessionManager<S> {
    pub fn new(secrets: S, state_dir: &Path, ep: Endpoints, account: String) -> Self {
        Self { secrets, file: SessionFile::new(state_dir), ep, account }
    }

    pub fn account(&self) -> &str {
        &self.account
    }

    pub fn credentials(&self) -> Result<Credentials, SessionError> {
        let password = match self.secrets.get(&password_key(&self.account))? {
            Some(bytes) => String::from_utf8(bytes).map_err(|_| SessionError::Corrupt)?,
            None => std::env::var("WINDESHEIM_PASSWORD").ok().filter(|p| !p.is_empty()).ok_or(SessionError::NoPassword)?,
        };
        Ok(Credentials { username: self.account.clone(), password })
    }

    pub fn store_password(&self, password: &str) -> Result<(), SessionError> {
        self.secrets.set(&password_key(&self.account), password.as_bytes())
    }

    fn key(&self) -> Result<[u8; 32], SessionError> {
        if let Some(k) = self.secrets.get(SESSION_KEY)? {
            return k.try_into().map_err(|_| SessionError::Corrupt);
        }
        let mut k = [0u8; 32];
        rand::fill(&mut k);
        self.secrets.set(SESSION_KEY, &k)?;
        Ok(k)
    }

    async fn open(&self) -> Result<Open, SessionError> {
        let guard = self.file.lock(LOCK_WAIT).await?;
        let key = self.key()?;
        let data = self.file.load(&key)?;
        let http = Http::new(jar_from_json(&data.cookies)?)?;
        Ok(Open { _guard: guard, key, data, http })
    }

    fn persist(&self, open: &mut Open) -> Result<(), SessionError> {
        open.data.cookies = jar_to_json(open.http.cookies())?;
        self.file.save(&open.key, &open.data)
    }

    /// Full login with 2FA: Ans first (sets up the ADFS session), then Brightspace and
    /// mijn.windesheim silently on that session.
    pub async fn login<H: MfaHandler>(&self, handler: &H, opts: &AdfsOptions) -> Result<Vec<SourceStatus>, SessionError> {
        let mut open = self.open().await?;
        let creds = self.credentials()?;
        let ans = login_ans(&open.http, &self.ep, &Mode::Interactive { creds: &creds, handler, opts }).await;
        if ans.is_ok() {
            open.data.logged_in_at = Some(now());
        }
        // save even on failure: a half-finished ADFS session is still useful for a retry
        self.persist(&mut open)?;
        ans?;

        let silent = Mode::<NoInteraction>::Silent;
        let bs = login_brightspace(&open.http, &self.ep, &silent).await;
        let mijn = entra::authorize(&open.http, &self.ep, &self.ep.mijn, &self.account, &silent).await;
        let mijn_state = match mijn {
            Ok(token) => {
                open.data.mijn_token = Some(token);
                SourceState::Active
            }
            Err(e) => SourceState::from_auth(&Err(e)),
        };
        self.persist(&mut open)?;
        Ok(vec![
            SourceStatus { source: Source::Ans, state: SourceState::Active },
            SourceStatus { source: Source::Brightspace, state: SourceState::from_auth(&bs) },
            SourceStatus { source: Source::Mijn, state: mijn_state },
        ])
    }

    /// Make sure `source` has a working session, re-authenticating silently when possible.
    pub async fn ensure(&self, source: Source) -> Result<(), SessionError> {
        let mut open = self.open().await?;
        let silent = Mode::<NoInteraction>::Silent;
        let result = match source {
            Source::Ans => {
                if self.probe_ans(&open.http).await? {
                    Ok(())
                } else {
                    login_ans(&open.http, &self.ep, &silent).await
                }
            }
            Source::Brightspace => {
                if self.probe_brightspace(&open.http).await? {
                    Ok(())
                } else {
                    login_brightspace(&open.http, &self.ep, &silent).await
                }
            }
            Source::Mijn => self.ensure_mijn(&mut open).await,
        };
        self.persist(&mut open)?;
        result.map_err(login_required)
    }

    async fn ensure_mijn(&self, open: &mut Open) -> Result<(), AuthError> {
        if open.data.mijn_token.as_ref().is_some_and(|t| t.valid_for(TOKEN_MARGIN_SECS)) {
            return Ok(());
        }
        let refreshed = match open.data.mijn_token.as_ref().and_then(|t| t.refresh_token.clone()) {
            Some(rt) => entra::refresh(&open.http, &self.ep, &self.ep.mijn, &rt).await.ok(),
            None => None,
        };
        let token: TokenSet = match refreshed {
            Some(t) => t,
            None => {
                entra::authorize(&open.http, &self.ep, &self.ep.mijn, &self.account, &Mode::<NoInteraction>::Silent).await?
            }
        };
        open.data.mijn_token = Some(token);
        Ok(())
    }

    /// Ans answers `/my/results` with a redirect to `/users/sign_in` when the session is gone.
    async fn probe_ans(&self, http: &Http) -> Result<bool, SessionError> {
        let page = http.get(&self.ep.ans.join("/my/results").map_err(AuthError::from)?).await?;
        Ok(page.status == 200 && same_site(&page.url, &self.ep.ans) && !page.url.path().starts_with("/users/sign_in"))
    }

    async fn probe_brightspace(&self, http: &Http) -> Result<bool, SessionError> {
        let url = self.ep.brightspace.join("/d2l/api/lp/1.43/users/whoami").map_err(AuthError::from)?;
        let page = http.get(&url).await?;
        Ok(page.status == 200 && page.body.trim_start().starts_with('{'))
    }

    /// Current state per source, without any login attempt.
    pub async fn status(&self) -> Result<Status, SessionError> {
        let mut open = self.open().await?;
        let state = |r: Result<bool, SessionError>| match r {
            Ok(true) => SourceState::Active,
            Ok(false) => SourceState::LoginRequired,
            Err(e) => SourceState::Error { message: e.to_string() },
        };
        let ans = state(self.probe_ans(&open.http).await);
        let bs = state(self.probe_brightspace(&open.http).await);
        let mijn = if open.data.mijn_token.as_ref().is_some_and(|t| t.valid_for(0)) {
            SourceState::Active
        } else {
            SourceState::LoginRequired
        };
        self.persist(&mut open)?;
        Ok(Status {
            account: self.account.clone(),
            logged_in_at: open.data.logged_in_at,
            sources: vec![
                SourceStatus { source: Source::Ans, state: ans },
                SourceStatus { source: Source::Brightspace, state: bs },
                SourceStatus { source: Source::Mijn, state: mijn },
            ],
        })
    }

    pub fn logout(&self, forget_password: bool) -> Result<(), SessionError> {
        self.file.remove()?;
        if forget_password {
            self.secrets.delete(&password_key(&self.account))?;
        }
        Ok(())
    }
}
```

Add to `crates/wh-session/src/lib.rs`: `pub mod manager;` and `pub use manager::{SessionManager, Source, SourceState, SourceStatus, Status};`. Add `wh-http.workspace = true` is already present; add `url.workspace = true` only if the compiler asks for it (it should not).

- [ ] **Step 4: Run tests**

Run: `cargo test -p wh-session`
Expected: all pass (7 new). Note: `status` persists the rotated Ans cookie even though it never logs in — that is intended (spec §3.2).

- [ ] **Step 5: Commit**

```bash
git add crates/wh-session
git commit -m "feat(wh-session): SessionManager with login, silent re-auth ladder, status, logout

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 10: CLI — `setup`, `login`, `status`, `doctor`, `logout`

**Files:**
- Modify: `crates/windesheim-mcp/src/main.rs`
- Create: `crates/windesheim-mcp/src/commands.rs`, `crates/windesheim-mcp/src/terminal.rs`

**Interfaces:**
- Consumes: `wh_session::{Paths, Config, normalize_account, KeyringStore, SessionManager, Source, SourceState, SourceStatus, Status, SessionError}`, `wh_auth::{AdfsOptions, Endpoints, MfaHandler}`.
- Produces: binary subcommands; `pub fn render_sources(&[SourceStatus]) -> String` (tested).

- [ ] **Step 1: Write the failing tests** — replace `crates/windesheim-mcp/src/main.rs` with:

```rust
mod commands;
mod terminal;

use std::process::ExitCode;

use clap::{Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(name = "windesheim-mcp", version, about = "Windesheim (Ans, Brightspace, mijn.windesheim.nl) for AI agents via MCP")]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, PartialEq, Eq, Subcommand)]
enum Command {
    /// Store your student number and password (the password goes to the OS keychain)
    Setup {
        /// Student number (s1234567) or full e-mail address
        #[arg(long)]
        account: Option<String>,
    },
    /// Log in now; shows the 2FA number to approve in Microsoft Authenticator
    Login,
    /// Show which sources have an active session
    Status {
        #[arg(long)]
        json: bool,
    },
    /// Check keychain, session and every source (re-authenticates silently where possible)
    Doctor,
    /// Remove the stored session
    Logout {
        /// Also remove the password from the keychain
        #[arg(long)]
        forget_password: bool,
    },
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = match cli.command {
        None => {
            use clap::CommandFactory;
            Cli::command().print_help().map_err(Into::into)
        }
        Some(Command::Setup { account }) => commands::setup(account).await,
        Some(Command::Login) => commands::login().await,
        Some(Command::Status { json }) => commands::status(json).await,
        Some(Command::Doctor) => commands::doctor().await,
        Some(Command::Logout { forget_password }) => commands::logout(forget_password),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn parses_subcommands() {
        let cli = Cli::try_parse_from(["windesheim-mcp", "status", "--json"]).unwrap();
        assert_eq!(cli.command, Some(Command::Status { json: true }));
        let cli = Cli::try_parse_from(["windesheim-mcp", "logout", "--forget-password"]).unwrap();
        assert_eq!(cli.command, Some(Command::Logout { forget_password: true }));
        let cli = Cli::try_parse_from(["windesheim-mcp", "setup", "--account", "s1234567"]).unwrap();
        assert_eq!(cli.command, Some(Command::Setup { account: Some("s1234567".into()) }));
    }

    #[test]
    fn renders_sources() {
        use wh_session::{Source, SourceState, SourceStatus};
        let out = commands::render_sources(&[
            SourceStatus { source: Source::Ans, state: SourceState::Active },
            SourceStatus { source: Source::Mijn, state: SourceState::Error { message: "boom".into() } },
        ]);
        assert_eq!(out, "  ans           active\n  mijn          error: boom\n");
    }
}
```

- [ ] **Step 2: Run to verify failure**

Run: `cargo test -p windesheim-mcp`
Expected: compile error `file not found for module commands`.

- [ ] **Step 3: Implement the terminal 2FA handler** — `crates/windesheim-mcp/src/terminal.rs`:

```rust
//! 2FA in the terminal: print the number (and a desktop notification), read a code from stdin.

use std::io::Write;

use wh_auth::MfaHandler;

pub struct TerminalMfa;

impl MfaHandler for TerminalMfa {
    fn on_number(&self, number: &str) {
        println!();
        println!("  ┌──────────────────────────────┐");
        println!("  │   2FA number:  {number:>3}           │");
        println!("  └──────────────────────────────┘");
        println!("  Open Microsoft Authenticator, enter {number} and approve (within ~60 s).");
        println!();
        let _ = notify_rust::Notification::new()
            .summary(&format!("Windesheim 2FA: {number}"))
            .body(&format!("Enter {number} in Microsoft Authenticator and approve."))
            .show();
    }

    async fn ask_code(&self) -> Option<String> {
        println!("Windesheim asks for a verification code (6 digits from your authenticator app).");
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

- [ ] **Step 4: Implement the commands** — `crates/windesheim-mcp/src/commands.rs`:

```rust
use std::io::Write;

use wh_auth::{AdfsOptions, Endpoints};
use wh_session::{
    Config, KeyringStore, Paths, SessionError, SessionManager, Source, SourceState, SourceStatus, normalize_account,
};

use crate::terminal::TerminalMfa;

pub type CliResult = Result<(), Box<dyn std::error::Error + Send + Sync>>;

fn manager(paths: &Paths) -> Result<SessionManager<KeyringStore>, SessionError> {
    let account = Config::load(paths)?.account().ok_or(SessionError::NoAccount)?;
    Ok(SessionManager::new(KeyringStore::default(), &paths.state_dir, Endpoints::default(), account))
}

pub fn render_sources(sources: &[SourceStatus]) -> String {
    sources
        .iter()
        .map(|s| {
            let state = match &s.state {
                SourceState::Active => "active".to_owned(),
                SourceState::LoginRequired => "login required".to_owned(),
                SourceState::Error { message } => format!("error: {message}"),
            };
            format!("  {:<13} {state}\n", s.source.as_str())
        })
        .collect()
}

pub async fn setup(account: Option<String>) -> CliResult {
    let paths = Paths::detect();
    let mut config = Config::load(&paths)?;
    let account = match account {
        Some(a) => normalize_account(&a),
        None => {
            let current = config.account().unwrap_or_default();
            print!("Student number or e-mail [{current}]: ");
            std::io::stdout().flush()?;
            let mut line = String::new();
            std::io::stdin().read_line(&mut line)?;
            let line = line.trim();
            if line.is_empty() && current.is_empty() {
                return Err("no account given".into());
            }
            if line.is_empty() { current } else { normalize_account(line) }
        }
    };
    config.account = Some(account.clone());
    config.save(&paths)?;
    println!("Account saved: {account}");

    let password = rpassword::prompt_password("Windesheim password (stored in your OS keychain): ")?;
    if password.is_empty() {
        return Err("no password given".into());
    }
    manager(&paths)?.store_password(&password)?;
    println!("Password stored in the keychain.\nNext: windesheim-mcp login");
    Ok(())
}

pub async fn login() -> CliResult {
    let m = manager(&Paths::detect())?;
    println!("Logging in as {} ... the 2FA number appears below.", m.account());
    let report = m.login(&TerminalMfa, &AdfsOptions::default()).await?;
    print!("{}", render_sources(&report));
    Ok(())
}

pub async fn status(json: bool) -> CliResult {
    let status = manager(&Paths::detect())?.status().await?;
    if json {
        println!("{}", serde_json::to_string_pretty(&status)?);
    } else {
        println!("Account: {}", status.account);
        if let Some(t) = status.logged_in_at {
            println!("Last full login: {} min ago", wh_auth::entra::now().saturating_sub(t) / 60);
        }
        print!("{}", render_sources(&status.sources));
    }
    Ok(())
}

pub async fn doctor() -> CliResult {
    let paths = Paths::detect();
    println!("Config dir: {}", paths.config_dir.display());
    println!("State dir:  {}", paths.state_dir.display());
    let m = manager(&paths)?;
    println!("Account:    {}", m.account());
    match m.credentials() {
        Ok(_) => println!("Password:   found"),
        Err(e) => println!("Password:   {e}"),
    }
    let mut checks = Vec::new();
    for source in Source::ALL {
        let state = match m.ensure(source).await {
            Ok(()) => SourceState::Active,
            Err(SessionError::LoginRequired) => SourceState::LoginRequired,
            Err(e) => SourceState::Error { message: e.to_string() },
        };
        checks.push(SourceStatus { source, state });
    }
    print!("{}", render_sources(&checks));
    Ok(())
}

pub fn logout(forget_password: bool) -> CliResult {
    manager(&Paths::detect())?.logout(forget_password)?;
    println!("Session removed{}.", if forget_password { " and password forgotten" } else { "" });
    Ok(())
}
```

Add `serde_json.workspace = true` (already present) and make sure `crates/windesheim-mcp/Cargo.toml` lists `wh-auth`, `wh-session`, `tokio`, `clap`, `serde_json`, `rpassword`, `notify-rust` (Task 1 did).

- [ ] **Step 5: Run tests and lint**

Run: `cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings && cargo fmt --all --check`
Expected: all pass, no warnings.

- [ ] **Step 6: Smoke-test the binary without network**

Run: `WINDESHEIM_CONFIG_DIR=$(mktemp -d) cargo run -q -p windesheim-mcp -- status`
Expected: `error: no account configured; run \`windesheim-mcp setup\`` and exit code 1.

- [ ] **Step 7: Commit**

```bash
git add crates/windesheim-mcp
git commit -m "feat(cli): setup, login, status, doctor and logout commands

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 11: Live check with a real account, live test, docs

This task needs the author (Silke) present to approve 2FA. It talks to the real Windesheim services; do not run it in CI.

**Files:**
- Create: `crates/wh-session/tests/live.rs`
- Modify: `README.md`, `docs/superpowers/specs/2026-12-01-windesheim-mcp-v2-design.md` (§10 open points)

**Interfaces:**
- Consumes: CLI from Task 10; `SessionManager`, `KeyringStore`, `Paths`, `Config`.

- [ ] **Step 1: Write the live test** — `crates/wh-session/tests/live.rs`:

```rust
//! Real-account check. Run after `windesheim-mcp login`:
//! `cargo test -p wh-session --features live --test live -- --nocapture`
#![cfg(feature = "live")]

use wh_auth::Endpoints;
use wh_session::{Config, KeyringStore, Paths, SessionManager, Source, SourceState};

#[tokio::test]
async fn every_source_is_active_after_login() {
    let paths = Paths::detect();
    let account = Config::load(&paths).unwrap().account().expect("run `windesheim-mcp setup` first");
    let m = SessionManager::new(KeyringStore::default(), &paths.state_dir, Endpoints::default(), account);
    for source in Source::ALL {
        m.ensure(source).await.unwrap_or_else(|e| panic!("{source}: {e}"));
    }
    let status = m.status().await.unwrap();
    println!("{}", serde_json::to_string_pretty(&status).unwrap());
    assert!(status.sources.iter().all(|s| s.state == SourceState::Active), "{status:?}");
}
```

Add `serde_json.workspace = true` to `[dev-dependencies]` of `crates/wh-session/Cargo.toml`.

- [ ] **Step 2: Build and confirm the live test is skipped by default**

Run: `cargo test -p wh-session`
Expected: passes; `live` test not compiled (0 tests in `live.rs`).

- [ ] **Step 3: Real login (author approves 2FA)**

```bash
cargo build --release -p windesheim-mcp
./target/release/windesheim-mcp setup      # student number + password → keychain
./target/release/windesheim-mcp login      # number appears; author approves in Authenticator
./target/release/windesheim-mcp status
```

Expected after login: `ans active`, `brightspace active`, `mijn active`. Note: this login ends the author's Ans session in the browser (one session per user, spec §3.2) — tell the author before running.

If Brightspace shows an error mentioning SURFconext, record the page (`status` output and the URL) for spec §10; do not work around it in this task.

- [ ] **Step 4: Run the live test and doctor**

```bash
cargo test -p wh-session --features live --test live -- --nocapture
./target/release/windesheim-mcp doctor
```

Expected: test passes; doctor shows all three sources `active`. Write down the time of the full login; run `status` again after several hours to measure how long the ADFS session lasts (spec §10, "Exact ADFS SSO lifetime").

- [ ] **Step 5: Update docs**

In `README.md`, under `## Development`, add:

```markdown
### Try the login (phase 1)

    cargo run -p windesheim-mcp -- setup     # student number + password (OS keychain)
    cargo run -p windesheim-mcp -- login     # approve the 2FA number in Microsoft Authenticator
    cargo run -p windesheim-mcp -- status
    cargo run -p windesheim-mcp -- doctor

Live test (needs a prior login): `cargo test -p wh-session --features live --test live -- --nocapture`
```

In the spec §10, replace the "Exact ADFS SSO lifetime" bullet with the measured result (e.g. "ADFS SSO session lasted N hours on 2026-12-0X") and add any Brightspace/SURFconext finding from Step 3.

- [ ] **Step 6: Final checks and commit**

Run: `cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings && cargo fmt --all --check`

```bash
git add README.md docs crates/wh-session
git commit -m "test: live real-account check; docs for trying the phase 1 login

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

## Out of scope for this plan (later phases)

MCP server (`serve`, tools, elicitation, tasks) — phase 2 starts it together with the Ans tools; Ans/Brightspace/mijn data clients; release pipeline. Saving redacted pages to the debug dir on `SiteChanged` and the redacting `tracing` layer (spec §7) arrive in phase 2 together with logging. Pushing branch `v2` to GitHub happens only when the author asks.
