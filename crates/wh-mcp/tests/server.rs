//! The MCP layer end to end: an rmcp client talks to the server over an in-memory duplex pipe;
//! the Windesheim sites are wiremock (spec §7).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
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

fn manager(server: &MockServer, dir: &std::path::Path) -> Result<Manager, String> {
    let store: DynStore = Arc::new(MemoryStore::default());
    store.set(&password_key(ACCOUNT), b"pw").unwrap();
    Ok(SessionManager::new(
        store,
        dir,
        Endpoints::for_base(&server.uri().parse().unwrap()),
        ACCOUNT.into(),
    ))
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
        elicit_wait: Duration::from_secs(50),
        ..ServerOptions::default()
    }
}

/// Connect `handler` to a fresh server over an in-memory pipe.
async fn connect_with<H: rmcp::ClientHandler>(
    manager: Result<Manager, String>,
    opts: ServerOptions,
    handler: H,
) -> RunningService<RoleClient, H> {
    let (server_io, client_io) = tokio::io::duplex(64 * 1024);
    let server = WhServer::new(manager, opts);
    tokio::spawn(async move {
        let running = server.serve(server_io).await.unwrap();
        let _ = running.waiting().await;
    });
    handler.serve(client_io).await.unwrap()
}

/// A client without elicitation, connected to a fresh server.
async fn connect(manager: Result<Manager, String>) -> RunningService<RoleClient, ()> {
    connect_with(manager, opts(), ()).await
}

fn no_account() -> Result<Manager, String> {
    Err(wh_mcp::server::NO_ACCOUNT.to_owned())
}

async fn call<H: rmcp::ClientHandler>(
    client: &RunningService<RoleClient, H>,
    tool: &str,
    args: Value,
) -> CallToolResult {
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

/// Annotation hints: (readOnly, destructive, idempotent, openWorld).
type Hints = (Option<bool>, Option<bool>, Option<bool>, Option<bool>);

/// Every tool with its hints.
const TOOLS: &[(&str, Hints)] = &[
    (
        "ans_assignments",
        (Some(true), Some(false), Some(true), Some(true)),
    ),
    (
        "ans_courses",
        (Some(true), Some(false), Some(true), Some(true)),
    ),
    // reads Ans, but writes a new local file
    (
        "ans_download",
        (Some(false), Some(false), Some(false), Some(true)),
    ),
    (
        "ans_result",
        (Some(true), Some(false), Some(true), Some(true)),
    ),
    // submitting cannot be undone
    (
        "ans_submit",
        (Some(false), Some(true), Some(false), Some(true)),
    ),
    (
        "ans_upload",
        (Some(false), Some(false), Some(false), Some(true)),
    ),
    (
        "bs_announcements",
        (Some(true), Some(false), Some(true), Some(true)),
    ),
    (
        "bs_assignments",
        (Some(true), Some(false), Some(true), Some(true)),
    ),
    (
        "bs_calendar",
        (Some(true), Some(false), Some(true), Some(true)),
    ),
    (
        "bs_content",
        (Some(true), Some(false), Some(true), Some(true)),
    ),
    (
        "bs_courses",
        (Some(true), Some(false), Some(true), Some(true)),
    ),
    // reads Brightspace, but writes a new local file
    (
        "bs_download",
        (Some(false), Some(false), Some(false), Some(true)),
    ),
    (
        "bs_grades",
        (Some(true), Some(false), Some(true), Some(true)),
    ),
    // a submission cannot be withdrawn and may replace the earlier one
    (
        "bs_submit",
        (Some(false), Some(true), Some(false), Some(true)),
    ),
    (
        "deadlines",
        (Some(true), Some(false), Some(true), Some(true)),
    ),
    ("login", (Some(false), Some(false), Some(false), Some(true))),
    (
        "login_code",
        (Some(false), Some(false), Some(false), Some(true)),
    ),
    ("login_wait", (Some(true), None, None, Some(true))),
    // `forget_password` removes the stored password
    ("logout", (Some(false), Some(true), Some(true), Some(false))),
    (
        "mijn_news",
        (Some(true), Some(false), Some(true), Some(true)),
    ),
    (
        "official_results",
        (Some(true), Some(false), Some(true), Some(true)),
    ),
    (
        "schedule",
        (Some(true), Some(false), Some(true), Some(true)),
    ),
    ("search", (Some(true), Some(false), Some(true), Some(true))),
    ("status", (Some(true), None, None, Some(true))),
    (
        "study_progress",
        (Some(true), Some(false), Some(true), Some(true)),
    ),
    // only a local "last seen" marker changes
    (
        "whats_new",
        (Some(false), Some(false), Some(false), Some(true)),
    ),
];

#[tokio::test]
async fn lists_every_tool_with_annotations_and_schemas() {
    let client = connect(no_account()).await;
    let info = client.peer_info().unwrap();
    assert_eq!(
        info.server_info.as_ref().map(|s| s.name.as_str()),
        Some("windesheim-mcp")
    );
    let instructions = info.instructions.as_deref().unwrap();
    assert!(instructions.contains("login_wait"), "{info:?}");
    assert!(instructions.contains("ans_result"), "{info:?}");
    assert!(instructions.contains("bs_download"), "{info:?}");
    assert!(instructions.contains("official_results"), "{info:?}");

    let tools = client.list_all_tools().await.unwrap();
    let mut names: Vec<String> = tools.iter().map(|t| t.name.to_string()).collect();
    names.sort();
    let expected: Vec<&str> = TOOLS.iter().map(|(name, _)| *name).collect();
    assert_eq!(names, expected);
    for &(name, hints) in TOOLS {
        let tool = tools.iter().find(|t| t.name == name).unwrap();
        let schema = tool
            .output_schema
            .as_ref()
            .unwrap_or_else(|| panic!("{name} has no outputSchema"));
        assert_eq!(schema.get("type"), Some(&json!("object")), "{name}");
        let ann = tool
            .annotations
            .clone()
            .unwrap_or_else(|| panic!("{name} has no annotations"));
        assert_eq!(
            (
                ann.read_only_hint,
                ann.destructive_hint,
                ann.idempotent_hint,
                ann.open_world_hint
            ),
            hints,
            "{name}"
        );
        assert!(ann.title.is_some(), "{name} has no title");
    }
    let prompts = client.list_all_prompts().await.unwrap();
    let mut names: Vec<&str> = prompts.iter().map(|p| p.name.as_str()).collect();
    names.sort();
    assert_eq!(names, vec!["feedback_samenvatting", "weekplanning"]);
    let login_code = tools.iter().find(|t| t.name == "login_code").unwrap();
    let input = serde_json::to_value(&login_code.input_schema).unwrap();
    assert_eq!(input["required"], json!(["code"]), "{input}");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn without_an_account_tools_say_to_run_setup() {
    let client = connect(no_account()).await;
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
    let client = connect(manager(&server, dir.path())).await;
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

/// The 2FA poll: pending (`pending`) until the test sets `approved`, then `done`.
struct ApproveWhen {
    approved: Arc<AtomicBool>,
    pending: ResponseTemplate,
    done: ResponseTemplate,
}

impl wiremock::Respond for ApproveWhen {
    fn respond(&self, _request: &wiremock::Request) -> ResponseTemplate {
        if self.approved.load(Ordering::SeqCst) {
            self.done.clone()
        } else {
            self.pending.clone()
        }
    }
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
    // the push stays pending until the test approves it (after checking `status`)
    let approved = Arc::new(AtomicBool::new(false));
    Mock::given(method("POST"))
        .and(path("/adfs/ls/"))
        .and(body_string_contains("Context=CTX-REDACTED"))
        .respond_with(ApproveWhen {
            approved: approved.clone(),
            pending: html(fixture("adfs_mfa_number.html", &base)),
            done: html(fixture("autopost_saml.html", &base)),
        })
        .with_priority(1)
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let client = connect(manager(&server, dir.path())).await;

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
    approved.store(true, Ordering::SeqCst);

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
    let client = connect(manager(&server, dir.path())).await;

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
    let client = connect(manager(&server, dir.path())).await;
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
    decline: bool,
    cancel: bool,
    /// Never answer the form.
    hang: bool,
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
        if self.hang {
            std::future::pending::<()>().await;
        }
        if self.cancel {
            return Ok(rmcp::model::ElicitResult::new(
                rmcp::model::ElicitationAction::Cancel,
            ));
        }
        if self.decline {
            return Ok(rmcp::model::ElicitResult::new(
                rmcp::model::ElicitationAction::Decline,
            ));
        }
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
    let handler = CodeClient::default();
    let client = connect_with(manager(&server, dir.path()), opts(), handler.clone()).await;

    let result = call(&client, "login", json!({})).await;
    let out = structured(&result);
    assert_eq!(out["state"], "done", "{out}");
    assert_eq!(out["sources"][0]["state"], "active", "{out}");
    let asked = handler.asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert!(asked[0].contains("We hebben een sms-bericht"), "{asked:?}");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn declined_elicitation_falls_back_to_login_code() {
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
    let handler = CodeClient {
        decline: true,
        ..CodeClient::default()
    };
    let client = connect_with(manager(&server, dir.path()), opts(), handler.clone()).await;

    let result = call(&client, "login", json!({})).await;
    let out = structured(&result);
    assert_eq!(out["state"], "code_required", "{out}");
    assert!(
        out["message"].as_str().unwrap().contains("login_code"),
        "{out}"
    );
    assert_eq!(handler.asked.lock().unwrap().len(), 1);

    let result = call(&client, "login_code", json!({ "code": "123456" })).await;
    let out = structured(&result);
    assert_eq!(out["state"], "done", "{out}");
    assert_eq!(out["sources"][0]["state"], "active", "{out}");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn login_wait_returns_at_once_for_a_step_nobody_has_seen() {
    let server = MockServer::start().await;
    let base = server.uri();
    // the first request is slow, so `login` gives up waiting before the number is known
    Mock::given(method("GET"))
        .and(path("/saml/surf/index"))
        .respond_with(redirect("/adfs/ls/?SAMLRequest=REQ").set_delay(Duration::from_secs(1)))
        .with_priority(1)
        .mount(&server)
        .await;
    mount_login(&server, "adfs_mfa_number.html").await;
    // the push is never approved within the test
    Mock::given(method("POST"))
        .and(path("/adfs/ls/"))
        .and(body_string_contains("Context=CTX-REDACTED"))
        .respond_with(html(fixture("adfs_mfa_number.html", &base)))
        .with_priority(1)
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let mut options = opts();
    options.step_wait = Duration::from_millis(100);
    options.wait = Duration::from_secs(30);
    let client = connect_with(manager(&server, dir.path()), options, ()).await;

    let result = call(&client, "login", json!({})).await;
    assert_eq!(structured(&result)["state"], "working");

    // The job polls only after it published the number: wait for the first poll request. No
    // client call has reported the number meanwhile (`status` does not).
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        let polled = server
            .received_requests()
            .await
            .unwrap_or_default()
            .iter()
            .any(|r| String::from_utf8_lossy(&r.body).contains("Context=CTX-REDACTED"));
        if polled {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "no poll request");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(
        structured(&call(&client, "status", json!({})).await)["login_in_progress"],
        true
    );

    let started = std::time::Instant::now();
    let result = call(&client, "login_wait", json!({})).await;
    let out = structured(&result);
    assert_eq!(out["state"], "approve_number", "{out}");
    assert_eq!(out["number"], "79");
    assert!(
        started.elapsed() < Duration::from_millis(500),
        "login_wait blocked for {:?}",
        started.elapsed()
    );
    client.cancel().await.unwrap();
}

/// `login` against the SMS page with a client whose form answer is `handler`'s; short timeouts.
async fn login_with_unhelpful_client(handler: CodeClient) -> (Value, Duration) {
    let server = MockServer::start().await;
    mount_login(&server, "adfs_mfa_sms.html").await;
    let dir = tempfile::tempdir().unwrap();
    let mut options = opts();
    options.adfs.timeout = Duration::from_secs(1);
    options.step_wait = Duration::from_secs(2);
    let client = connect_with(manager(&server, dir.path()), options, handler).await;
    let started = std::time::Instant::now();
    let result = tokio::time::timeout(
        Duration::from_secs(8),
        client.call_tool(CallToolRequestParams::new("login")),
    )
    .await
    .expect("login hung")
    .unwrap();
    let elapsed = started.elapsed();
    let out = structured(&result).clone();
    client.cancel().await.ok();
    (out, elapsed)
}

#[tokio::test]
async fn cancelled_elicitation_does_not_hang_login() {
    let handler = CodeClient {
        cancel: true,
        ..CodeClient::default()
    };
    let (out, elapsed) = login_with_unhelpful_client(handler).await;
    assert_eq!(out["state"], "code_required", "{out}");
    assert!(elapsed < Duration::from_secs(3), "{elapsed:?}");
}

#[tokio::test]
async fn unanswered_elicitation_does_not_hang_login() {
    let handler = CodeClient {
        hang: true,
        ..CodeClient::default()
    };
    let (out, elapsed) = login_with_unhelpful_client(handler).await;
    // either the request timed out (code_required, use login_code) or the job gave up first
    assert!(
        matches!(out["state"].as_str(), Some("code_required" | "failed")),
        "{out}"
    );
    assert!(elapsed < Duration::from_secs(6), "{elapsed:?}");
}

#[tokio::test]
async fn an_unanswered_code_form_is_given_up_after_the_elicitation_cap() {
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
    let mut options = opts();
    // the login itself would wait 10 s for the code; the form only 300 ms
    options.elicit_wait = Duration::from_millis(300);
    let handler = CodeClient {
        hang: true,
        ..CodeClient::default()
    };
    let client = connect_with(manager(&server, dir.path()), options, handler.clone()).await;
    let started = std::time::Instant::now();
    let result = tokio::time::timeout(
        Duration::from_secs(5),
        client.call_tool(CallToolRequestParams::new("login")),
    )
    .await
    .expect("login waited for the form beyond the cap")
    .unwrap();
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "{:?}",
        started.elapsed()
    );
    let out = structured(&result);
    assert_eq!(out["state"], "code_required", "{out}");
    assert!(
        out["message"].as_str().unwrap().contains("login_code"),
        "{out}"
    );
    assert_eq!(handler.asked.lock().unwrap().len(), 1);
    // the login still waits for the code: `login_code` finishes it
    let result = call(&client, "login_code", json!({ "code": "123456" })).await;
    assert_eq!(structured(&result)["state"], "done");
    client.cancel().await.unwrap();
}

/// A manager whose stored session has a valid mijn token (Ans and Brightspace answer per mock).
fn logged_in_manager(server: &MockServer, dir: &std::path::Path) -> Result<Manager, String> {
    const KEY: [u8; 32] = [7; 32];
    let store: DynStore = Arc::new(MemoryStore::default());
    store.set(&password_key(ACCOUNT), b"pw").unwrap();
    store.set(wh_session::SESSION_KEY, &KEY).unwrap();
    let data = wh_session::SessionData {
        cookies: String::new(),
        mijn_token: Some(wh_auth::TokenSet {
            access_token: "at".into(),
            refresh_token: Some("rt".into()),
            expires_at: wh_auth::entra::now() + 3600,
            scope: "s".into(),
        }),
        logged_in_at: Some(1),
    };
    wh_session::SessionFile::new(dir).save(&KEY, &data).unwrap();
    Ok(SessionManager::new(
        store,
        dir,
        Endpoints::for_base(&server.uri().parse().unwrap()),
        ACCOUNT.into(),
    ))
}

#[tokio::test]
async fn login_while_every_source_works_does_not_log_in_again_unless_forced() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/my/results"))
        .respond_with(html("results".into()))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/d2l/api/lp/1.43/users/whoami"))
        .respond_with(ResponseTemplate::new(200).set_body_string("{\"Identifier\":\"1\"}"))
        .mount(&server)
        .await;
    mount_login(&server, "adfs_mfa_number.html").await;
    let dir = tempfile::tempdir().unwrap();
    let client = connect(logged_in_manager(&server, dir.path())).await;

    let result = call(&client, "login", json!({})).await;
    let out = structured(&result);
    assert_eq!(out["state"], "already_logged_in", "{out}");
    assert!(out["message"].as_str().unwrap().contains("force"), "{out}");
    let states: Vec<&str> = out["sources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["state"].as_str().unwrap())
        .collect();
    assert_eq!(states, ["active", "active", "active"], "{out}");
    // no login was started (it would end the student's Ans session in the browser)
    let started = |reqs: &[wiremock::Request]| {
        reqs.iter()
            .any(|r| r.url.path() == "/saml/surf/index" || r.url.path() == "/adfs/ls/")
    };
    assert!(!started(&server.received_requests().await.unwrap()));
    assert_eq!(
        structured(&call(&client, "login_wait", json!({})).await)["state"],
        "idle"
    );

    // `force: true` logs in again with 2FA
    let result = call(&client, "login", json!({ "force": true })).await;
    let out = structured(&result);
    assert_eq!(out["state"], "approve_number", "{out}");
    assert!(started(&server.received_requests().await.unwrap()));
    client.cancel().await.unwrap();
}

/// A 2026-07-28 client (`server/discover`, no server-to-client requests): the server cannot ask
/// for the code with a form, so `login` returns `code_required` and `login_code` finishes it.
#[tokio::test]
async fn a_2026_07_28_client_gets_code_required_and_uses_login_code() {
    use rmcp::{ClientLifecycleMode, ClientServiceExt};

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
    let wh = WhServer::new(manager(&server, dir.path()), opts());
    tokio::spawn(async move {
        let running = wh.serve(server_io).await.unwrap();
        let _ = running.waiting().await;
    });
    // the client could answer forms, but on 2026-07-28 the server must not send it one
    let handler = CodeClient::default();
    let client = handler
        .clone()
        .serve_with_lifecycle(
            client_io,
            ClientLifecycleMode::Discover {
                preferred_versions: vec![rmcp::model::ProtocolVersion::V_2026_07_28],
            },
        )
        .await
        .unwrap();

    let started = std::time::Instant::now();
    let result = call(&client, "login", json!({})).await;
    let out = structured(&result);
    assert_eq!(out["state"], "code_required", "{out}");
    assert!(
        out["message"].as_str().unwrap().contains("login_code"),
        "{out}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "{:?}",
        started.elapsed()
    );
    assert!(handler.asked.lock().unwrap().is_empty());

    let result = call(&client, "login_code", json!({ "code": "123456" })).await;
    let out = structured(&result);
    assert_eq!(out["state"], "done", "{out}");
    assert_eq!(out["sources"][0]["state"], "active", "{out}");
    client.cancel().await.unwrap();
}
