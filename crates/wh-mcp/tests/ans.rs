//! The Ans tools end to end: an rmcp client over an in-memory pipe, Ans on wiremock, the
//! anonymised fixtures of `wh-ans`.

use std::sync::Arc;
use std::time::Duration;

use rmcp::ServiceExt;
use rmcp::model::{CallToolRequestParams, CallToolResult, ContentBlock};
use rmcp::service::{RoleClient, RunningService};
use serde_json::{Value, json};
use wh_auth::Endpoints;
use wh_mcp::confirm::{ConfirmCode, Notifier};
use wh_mcp::errors::ANS_RELOGIN_NOTICE;
use wh_mcp::{DynStore, Manager, ServerOptions, WhServer};
use wh_session::{MemoryStore, SecretStore, SessionManager, password_key};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const ACCOUNT: &str = "s1234567@student.windesheim.nl";
const KEY: [u8; 32] = [3; 32];
const COURSE: &str = "/universities/178/courses/716245";

fn fixture(name: &str, base: &str) -> String {
    let p = format!(
        "{}/../wh-ans/tests/fixtures/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read_to_string(&p)
        .unwrap_or_else(|e| panic!("{p}: {e}"))
        .replace("https://ans.app", base)
        .replace(
            "https://d7e0acfd15964dc2a2412dbfcdebc202.objectstore.eu",
            base,
        )
}

fn html(body: String) -> ResponseTemplate {
    ResponseTemplate::new(200)
        .insert_header("content-type", "text/html; charset=utf-8")
        .set_body_string(body)
}

fn redirect(to: &str) -> ResponseTemplate {
    ResponseTemplate::new(302).insert_header("location", to)
}

async fn page(server: &MockServer, at: &str, body: String) {
    Mock::given(method("GET"))
        .and(path(at))
        .respond_with(html(body))
        .mount(server)
        .await;
}

/// A manager whose stored session has an Ans cookie (`ans_cookie`) for the mock server.
fn manager(
    server: &MockServer,
    dir: &std::path::Path,
    ans_cookie: bool,
) -> Result<Manager, String> {
    let ep = Endpoints::for_base(&server.uri().parse().unwrap());
    let jar = wh_http::jar_from_json("").unwrap();
    if ans_cookie {
        jar.lock()
            .unwrap()
            .parse("__Host-ans_session=old; Path=/", &ep.ans)
            .unwrap();
    }
    let data = wh_session::SessionData {
        cookies: wh_http::jar_to_json(&jar).unwrap(),
        mijn_token: None,
        logged_in_at: Some(1),
    };
    wh_session::SessionFile::new(dir).save(&KEY, &data).unwrap();
    let store: DynStore = Arc::new(MemoryStore::default());
    store.set(wh_session::SESSION_KEY, &KEY).unwrap();
    store.set(&password_key(ACCOUNT), b"pw").unwrap();
    Ok(SessionManager::new(store, dir, ep, ACCOUNT.into()))
}

fn fixed_now() -> i64 {
    // 2026-12-02 08:30 UTC: 09:30 in the Netherlands
    1_796_200_200
}

/// The confirmation codes the server showed the student (instead of desktop notifications).
type Codes = Arc<std::sync::Mutex<Vec<ConfirmCode>>>;

/// Options whose confirmation codes land in the returned list.
pub fn opts_codes() -> (ServerOptions, Codes) {
    let codes = Codes::default();
    let seen = codes.clone();
    let opts = ServerOptions {
        notify: false,
        step_wait: Duration::from_secs(5),
        wait: Duration::from_secs(5),
        now: fixed_now,
        confirm_notifier: Notifier::new(move |code: &ConfirmCode| {
            seen.lock().unwrap().push(code.clone());
            Ok(())
        }),
        ..ServerOptions::default()
    };
    (opts, codes)
}

pub fn opts() -> ServerOptions {
    opts_codes().0
}

/// The one code shown so far.
fn shown(codes: &Codes) -> ConfirmCode {
    let codes = codes.lock().unwrap();
    assert_eq!(codes.len(), 1, "{codes:?}");
    codes[0].clone()
}

async fn connect_with<H: rmcp::ClientHandler>(
    manager: Result<Manager, String>,
    opts: ServerOptions,
    handler: H,
) -> RunningService<RoleClient, H> {
    let (server_io, client_io) = tokio::io::duplex(256 * 1024);
    let server = WhServer::new(manager, opts);
    tokio::spawn(async move {
        let running = server.serve(server_io).await.unwrap();
        let _ = running.waiting().await;
    });
    handler.serve(client_io).await.unwrap()
}

/// A client without elicitation.
async fn connect(manager: Result<Manager, String>) -> RunningService<RoleClient, ()> {
    connect_with(manager, opts(), ()).await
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

fn error_text(result: &CallToolResult) -> String {
    assert_eq!(result.is_error, Some(true), "{result:?}");
    format!("{:?}", result.content)
}

async fn course_pages(server: &MockServer) {
    let base = server.uri();
    page(
        server,
        "/universities/178/courses",
        fixture("courses.html", &base),
    )
    .await;
    page(
        server,
        &format!("{COURSE}/assignments"),
        fixture("assignments.html", &base),
    )
    .await;
}

#[tokio::test]
async fn assignments_of_every_course_with_their_phase() {
    let server = MockServer::start().await;
    course_pages(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let client = connect(manager(&server, dir.path(), true)).await;

    let out = structured(&call(&client, "ans_courses", json!({})).await).clone();
    assert_eq!(out["courses"][0]["id"], 716245);
    assert_eq!(out["notice"], Value::Null);

    let out = structured(&call(&client, "ans_assignments", json!({})).await).clone();
    assert_eq!(out["now"], "2026-12-02T09:30");
    let all = out["assignments"].as_array().unwrap();
    assert_eq!(all.len(), 29);
    let dp18 = all.iter().find(|a| a["id"] == 1947974).unwrap();
    assert_eq!(dp18["phase"], "open");
    assert_eq!(dp18["ends_at"], "2026-12-15T17:00");
    assert_eq!(dp18["course"], "TN ICT Propedeuse BC1 september 26/27");

    // by part of the course name, only open ones
    let out = structured(
        &call(
            &client,
            "ans_assignments",
            json!({ "course": "bc1", "status": "open" }),
        )
        .await,
    )
    .clone();
    let open: Vec<u64> = out["assignments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["id"].as_u64().unwrap())
        .collect();
    assert_eq!(open, [1947974, 1947976, 1947973, 1947977]);
    assert!(out["message"].as_str().unwrap().contains("4 open"), "{out}");

    // by course id: no course list needed
    let out = structured(
        &call(
            &client,
            "ans_assignments",
            json!({ "course": "716245", "status": "upcoming" }),
        )
        .await,
    )
    .clone();
    assert_eq!(out["assignments"].as_array().unwrap().len(), 5);

    let text = error_text(&call(&client, "ans_assignments", json!({ "course": "Wiskunde" })).await);
    assert!(
        text.contains("no Ans course matches") && text.contains("BC1"),
        "{text}"
    );
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_graded_result_in_full() {
    let server = MockServer::start().await;
    let base = server.uri();
    Mock::given(method("GET"))
        .and(path("/routing/assignments/1947974"))
        .respond_with(redirect(&format!("{COURSE}/assignments/1947974/uploads")))
        .mount(&server)
        .await;
    page(
        &server,
        &format!("{COURSE}/assignments/1947974/uploads"),
        fixture("uploads_submitted.html", &base),
    )
    .await;
    page(&server, "/results/10000001", fixture("result.html", &base)).await;
    page(
        &server,
        &format!("{COURSE}/assignments/1947974/grading/view/20000001"),
        fixture("grading.html", &base),
    )
    .await;
    page(
        &server,
        &format!("{COURSE}/assignments/1947974/grading/view/20000002"),
        fixture("grading_comment.html", &base),
    )
    .await;
    page(
        &server,
        &format!("{COURSE}/assignments/1947974/results/10000001/files"),
        fixture("result_files.html", &base),
    )
    .await;
    let dir = tempfile::tempdir().unwrap();
    let client = connect(manager(&server, dir.path(), true)).await;

    let out =
        structured(&call(&client, "ans_result", json!({ "assignment": 1947974 })).await).clone();
    assert_eq!(out["state"], "graded");
    assert_eq!(out["title"], "Zwolle - Infrastructuur - DP18 - IP Plan");
    assert_eq!(out["result"]["points"]["achieved"], "6.0");
    let q = &out["result"]["questions"];
    assert_eq!(q[0]["chosen_level"], "Op niveau");
    assert_eq!(q[0]["levels"].as_array().unwrap().len(), 5);
    assert_eq!(
        q[1]["comments"][0],
        "Synthetische opmerking van de docent bij dit criterium."
    );
    assert_eq!(out["result"]["files"][0]["upload_id"], 30000001);
    assert_eq!(
        out["message"],
        "\"Zwolle - Infrastructuur - DP18 - IP Plan\" is graded: 6.0 / 8.0 (75%)."
    );
    // the reference `deadlines`, `whats_new` and `search` give is taken as well
    for reference in [json!("ans:assignment/1947974"), json!("1947974")] {
        let again =
            structured(&call(&client, "ans_result", json!({ "assignment": reference })).await)
                .clone();
        assert_eq!(again["title"], out["title"]);
    }
    for bad in [
        json!("ans:result/10000001"),
        json!("brightspace:folder/1/2"),
        json!(-1),
    ] {
        let result = call(&client, "ans_result", json!({ "assignment": bad })).await;
        assert_eq!(result.is_error, Some(true), "{bad}: {result:?}");
    }
    client.cancel().await.unwrap();
}

/// Ans' sign-in page and a silent SSO re-login on the mock server.
async fn silent_relogin(server: &MockServer) {
    let base = server.uri();
    page(server, "/users/sign_in", "<form>Inloggen</form>".into()).await;
    Mock::given(method("GET"))
        .and(path("/saml/surf/index"))
        .respond_with(redirect("/adfs/ls/?SAMLRequest=REQ"))
        .mount(server)
        .await;
    let autopost = std::fs::read_to_string(format!(
        "{}/../wh-auth/tests/fixtures/autopost_saml.html",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
    .replace("__BASE__", &base);
    page(server, "/adfs/ls/", autopost).await;
    Mock::given(method("POST"))
        .and(path("/surf/consume"))
        .respond_with(redirect("/"))
        .mount(server)
        .await;
    page(server, "/", "ans".into()).await;
}

#[tokio::test]
async fn a_silent_ans_relogin_is_reported_as_a_notice() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/universities/178/courses"))
        .respond_with(redirect("/users/sign_in?reason=session_limited"))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    course_pages(&server).await;
    silent_relogin(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let client = connect(manager(&server, dir.path(), true)).await;
    let out = structured(&call(&client, "ans_courses", json!({})).await).clone();
    assert_eq!(out["courses"][0]["id"], 716245);
    assert_eq!(out["notice"], ANS_RELOGIN_NOTICE);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn without_a_working_session_the_tool_says_to_log_in() {
    let server = MockServer::start().await;
    let base = server.uri();
    // no Ans cookie, and ADFS shows its login form: no SSO session, a 2FA login is needed
    Mock::given(method("GET"))
        .and(path("/saml/surf/index"))
        .respond_with(redirect("/adfs/ls/?SAMLRequest=REQ"))
        .mount(&server)
        .await;
    let login_form = std::fs::read_to_string(format!(
        "{}/../wh-auth/tests/fixtures/adfs_login.html",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
    .replace("https://sts.windesheim.nl:443", &base);
    page(&server, "/adfs/ls/", login_form).await;
    let dir = tempfile::tempdir().unwrap();
    let client = connect(manager(&server, dir.path(), false)).await;
    let text = error_text(&call(&client, "ans_result", json!({ "assignment": 1947974 })).await);
    assert!(text.contains("call `login`"), "{text}");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_changed_ans_page_is_a_clear_error() {
    let server = MockServer::start().await;
    page(
        &server,
        "/universities/178/courses",
        "<html><body>nieuw</body></html>".into(),
    )
    .await;
    let dir = tempfile::tempdir().unwrap();
    let client = connect(manager(&server, dir.path(), true)).await;
    let text = error_text(&call(&client, "ans_courses", json!({})).await);
    assert!(
        text.contains("courses page has changed") && text.contains("page outline saved"),
        "{text}"
    );
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_download_returns_the_path_and_a_resource_link() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/uploads/30000001/download"))
        .respond_with(redirect("/ans/x/werkstuk-voorbeeld.pdf"))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/ans/x/werkstuk-voorbeeld.pdf"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "application/pdf")
                .insert_header(
                    "content-disposition",
                    r#"attachment; filename="werkstuk-voorbeeld.pdf""#,
                )
                .set_body_bytes(b"%PDF synthetic".as_slice()),
        )
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let target = tempfile::tempdir().unwrap();
    let client = connect(manager(&server, dir.path(), true)).await;

    let result = call(
        &client,
        "ans_download",
        json!({ "file": "/uploads/30000001/download", "dir": target.path() }),
    )
    .await;
    let out = structured(&result).clone();
    // the saved path has symlinks resolved (macOS: /var is /private/var)
    let saved = dunce::canonicalize(target.path())
        .unwrap()
        .join("werkstuk-voorbeeld.pdf");
    assert_eq!(out["path"], saved.to_string_lossy().as_ref());
    assert_eq!(out["size_bytes"], 14);
    assert_eq!(std::fs::read(&saved).unwrap(), b"%PDF synthetic");
    let link = result
        .content
        .iter()
        .find_map(|c| match c {
            ContentBlock::ResourceLink(r) => Some(r.clone()),
            _ => None,
        })
        .expect("a resource link");
    assert_eq!(link.uri, out["uri"].as_str().unwrap());
    assert!(link.uri.starts_with("file://") && link.uri.ends_with("/werkstuk-voorbeeld.pdf"));
    assert_eq!(link.mime_type.as_deref(), Some("application/pdf"));
    assert_eq!(link.size, Some(14));

    // without `dir`: the downloads directory in the state dir
    let out =
        structured(&call(&client, "ans_download", json!({ "file": "30000001" })).await).clone();
    assert!(
        out["path"].as_str().unwrap().starts_with(
            dunce::canonicalize(dir.path())
                .unwrap()
                .join("downloads")
                .to_str()
                .unwrap()
        ),
        "{out}"
    );

    let text = error_text(
        &call(
            &client,
            "ans_download",
            json!({ "file": "30000001", "dir": "relatief" }),
        )
        .await,
    );
    assert!(text.contains("absolute path"), "{text}");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_download_link_to_another_host_is_refused() {
    let server = MockServer::start().await;
    let dir = tempfile::tempdir().unwrap();
    let client = connect(manager(&server, dir.path(), true)).await;
    for link in [
        "https://evil.example/uploads/30000001/download",
        "http://127.0.0.1:1/uploads/30000001/download",
    ] {
        let text = error_text(&call(&client, "ans_download", json!({ "file": link })).await);
        assert!(text.contains("not an Ans link"), "{text}");
    }
    assert!(server.received_requests().await.unwrap().is_empty());
    client.cancel().await.unwrap();
}

// ---------------------------------------------------------------- write tools (wiremock only)

const UPLOADS: &str = "/universities/178/courses/716245/assignments/1947976/uploads";
const OBJECT: &str = "/ans/178-716245-1947976/00000000-0000-4000-8000-000000000001/";
const READY: &str = "/universities/178/courses/716245/assignments/1947976/results/10000002/ready";

/// How [`ConfirmClient`] answers the confirmation form.
#[derive(Clone, Copy, Default)]
enum Answer {
    /// Ticks `confirm` (or not).
    Confirm(bool),
    /// Declines the form.
    #[default]
    Decline,
    /// Accepts with content that is not the form's.
    Garbage,
    /// Never answers in time.
    Hang,
}

/// A client with form elicitation that answers the confirmation form, and records the messages
/// it was shown.
#[derive(Clone, Default)]
struct ConfirmClient {
    answer: Answer,
    asked: Arc<std::sync::Mutex<Vec<String>>>,
}

impl ConfirmClient {
    fn new(answer: Answer) -> Self {
        Self {
            answer,
            ..Self::default()
        }
    }
}

impl rmcp::ClientHandler for ConfirmClient {
    fn get_info(&self) -> rmcp::model::ClientConfig {
        rmcp::model::InitializeRequestParams::new(
            rmcp::model::ClientCapabilities::builder()
                .enable_elicitation()
                .build(),
            rmcp::model::Implementation::new("confirm-client", "0.0.0"),
        )
        .with_protocol_version(rmcp::model::ProtocolVersion::V_2025_11_25)
    }

    async fn create_elicitation(
        &self,
        request: rmcp::model::ElicitRequestParams,
        _context: rmcp::service::RequestContext<RoleClient>,
    ) -> Result<rmcp::model::ElicitResult, rmcp::ErrorData> {
        self.asked.lock().unwrap().push(format!("{request:?}"));
        use rmcp::model::{ElicitResult, ElicitationAction};
        Ok(match self.answer {
            Answer::Confirm(confirm) => ElicitResult::new(ElicitationAction::Accept)
                .with_content(json!({ "confirm": confirm })),
            Answer::Decline => ElicitResult::new(ElicitationAction::Decline),
            Answer::Garbage => ElicitResult::new(ElicitationAction::Accept)
                .with_content(json!({ "confirm": "yes please" })),
            Answer::Hang => {
                tokio::time::sleep(Duration::from_secs(30)).await;
                ElicitResult::new(ElicitationAction::Accept)
                    .with_content(json!({ "confirm": true }))
            }
        })
    }
}

/// DP19's uploads page: `first` for the first `times` requests, then `after`; the object store
/// and Ans' upload notice and submit form answer as on Ans.
async fn dp19(server: &MockServer, first: String, times: u64, after: String) {
    Mock::given(method("GET"))
        .and(path("/routing/assignments/1947976"))
        .respond_with(redirect(UPLOADS))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path(UPLOADS))
        .respond_with(html(first))
        .up_to_n_times(times)
        .with_priority(1)
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path(UPLOADS))
        .respond_with(html(after))
        .with_priority(2)
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path(OBJECT))
        .respond_with(ResponseTemplate::new(201))
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path("/uploads"))
        .respond_with(ResponseTemplate::new(200).set_body_string("/* js */"))
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path(READY))
        .respond_with(redirect(UPLOADS))
        .mount(server)
        .await;
}

/// The page after uploading `name`.
fn with_file(base: &str, name: &str) -> String {
    fixture("uploads_ready.html", base).replace("concept-versie.pdf", name)
}

/// The page after submitting.
fn submitted(base: &str) -> String {
    let page = fixture("uploads_ready.html", base);
    let start = page.find(r#"<form class="mt-3" method="post""#).unwrap();
    let end = start + page[start..].find("</form>").unwrap() + "</form>".len();
    format!(
        "{}<button type=\"button\" class=\"button-secondary mt-3\" disabled>Ingeleverd</button>{}",
        &page[..start],
        &page[end..]
    )
}

async fn posts(server: &MockServer, at: &str) -> usize {
    server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.method.as_str() == "POST" && r.url.path() == at)
        .count()
}

#[tokio::test]
async fn an_upload_the_student_confirms_in_the_form() {
    let server = MockServer::start().await;
    let base = server.uri();
    // preview and upload see the empty page, the check afterwards the file
    dp19(
        &server,
        fixture("uploads_open.html", &base),
        2,
        with_file(&base, "verslag.pdf"),
    )
    .await;
    let dir = tempfile::tempdir().unwrap();
    // the file to upload lives outside the server's state dir
    let files = tempfile::tempdir().unwrap();
    let file = files.path().join("verslag.pdf");
    std::fs::write(&file, b"%PDF synthetic").unwrap();
    let handler = ConfirmClient::new(Answer::Confirm(true));
    let (options, codes) = opts_codes();
    let client = connect_with(manager(&server, dir.path(), true), options, handler.clone()).await;
    // `deadlines` keeps the assignment list; the upload makes it read the list again
    course_pages(&server).await;
    let course_reads = || async {
        server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .filter(|r| r.url.path() == "/universities/178/courses")
            .count()
    };
    structured(&call(&client, "deadlines", json!({})).await);
    structured(&call(&client, "deadlines", json!({})).await);
    assert_eq!(course_reads().await, 1);

    let out = structured(
        &call(
            &client,
            "ans_upload",
            json!({ "assignment": 1947976, "path": file }),
        )
        .await,
    )
    .clone();
    assert_eq!(out["state"], "done", "{out}");
    assert_eq!(out["upload"]["name"], "verslag.pdf");
    structured(&call(&client, "deadlines", json!({})).await);
    assert_eq!(course_reads().await, 2);
    assert!(out.get("confirm_token").is_none(), "{out}");
    assert!(codes.lock().unwrap().is_empty());
    let asked = handler.asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 1);
    assert!(
        asked[0].contains("verslag.pdf")
            && asked[0].contains("Simulatie Packet Tracer")
            && asked[0].contains("TN ICT Propedeuse BC1 september 26/27"),
        "{asked:?}"
    );
    assert_eq!(posts(&server, OBJECT).await, 1);
    assert_eq!(posts(&server, "/uploads").await, 1);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_declined_unticked_or_unanswered_form_uploads_nothing() {
    for answer in [
        Answer::Decline,
        Answer::Confirm(false),
        Answer::Garbage,
        Answer::Hang,
    ] {
        let server = MockServer::start().await;
        let base = server.uri();
        dp19(
            &server,
            fixture("uploads_open.html", &base),
            9,
            fixture("uploads_open.html", &base),
        )
        .await;
        let dir = tempfile::tempdir().unwrap();
        // the file to upload lives outside the server's state dir
        let files = tempfile::tempdir().unwrap();
        let file = files.path().join("verslag.pdf");
        std::fs::write(&file, b"x").unwrap();
        let (options, codes) = opts_codes();
        let options = ServerOptions {
            elicit_wait: Duration::from_millis(300),
            ..options
        };
        let client = connect_with(
            manager(&server, dir.path(), true),
            options,
            ConfirmClient::new(answer),
        )
        .await;
        let out = structured(
            &call(
                &client,
                "ans_upload",
                json!({ "assignment": 1947976, "path": file }),
            )
            .await,
        )
        .clone();
        // a form that went wrong is no reason to hand out a code
        assert_eq!(out["state"], "cancelled", "{out}");
        assert!(codes.lock().unwrap().is_empty());
        assert_eq!(posts(&server, OBJECT).await, 0);
        assert_eq!(posts(&server, "/uploads").await, 0);
        client.cancel().await.unwrap();
    }
}

#[tokio::test]
async fn a_declined_or_unticked_form_submits_nothing() {
    for answer in [Answer::Decline, Answer::Confirm(false), Answer::Garbage] {
        let server = MockServer::start().await;
        let base = server.uri();
        dp19(
            &server,
            fixture("uploads_ready.html", &base),
            9,
            submitted(&base),
        )
        .await;
        let dir = tempfile::tempdir().unwrap();
        let (options, codes) = opts_codes();
        let client = connect_with(
            manager(&server, dir.path(), true),
            options,
            ConfirmClient::new(answer),
        )
        .await;
        let out = structured(&call(&client, "ans_submit", json!({ "assignment": 1947976 })).await)
            .clone();
        assert_eq!(out["state"], "cancelled", "{out}");
        assert!(codes.lock().unwrap().is_empty());
        assert_eq!(posts(&server, READY).await, 0);
        client.cancel().await.unwrap();
    }
}

#[tokio::test]
async fn without_forms_a_code_on_the_students_screen_confirms_the_exact_upload() {
    let server = MockServer::start().await;
    let base = server.uri();
    // every call reads a preview first (5 calls), and the upload reads the page once more
    // before sending: six times the empty page, then the page with the file
    dp19(
        &server,
        fixture("uploads_open.html", &base),
        6,
        with_file(&base, "verslag.pdf"),
    )
    .await;
    let dir = tempfile::tempdir().unwrap();
    // the file to upload lives outside the server's state dir
    let files = tempfile::tempdir().unwrap();
    let file = files.path().join("verslag.pdf");
    std::fs::write(&file, b"%PDF synthetic").unwrap();
    let other = files.path().join("ander.pdf");
    std::fs::write(&other, b"other").unwrap();
    let (options, codes) = opts_codes();
    let client = connect_with(manager(&server, dir.path(), true), options, ()).await;
    let args = json!({ "assignment": 1947976, "path": file });

    let result = call(&client, "ans_upload", args.clone()).await;
    let out = structured(&result).clone();
    assert_eq!(out["state"], "confirmation_required", "{out}");
    let summary = out["summary"].as_str().unwrap();
    assert!(
        summary.contains("\"verslag.pdf\" (14 bytes)")
            && summary.contains("\"TN ICT Propedeuse BC1 september 26/27\""),
        "{out}"
    );
    assert!(
        out["message"]
            .as_str()
            .unwrap()
            .contains("shown on the student's screen"),
        "{out}"
    );
    assert_eq!(out["expires_in_secs"], 600);
    // the code went only to the student's screen
    let shown_code = shown(&codes);
    assert_eq!(shown_code.tool, "ans_upload");
    assert_eq!(shown_code.summary, summary);
    let code = shown_code.code.clone();
    assert_eq!(code.len(), 8, "{code}");
    assert!(
        code.chars()
            .all(|c| "0123456789ABCDEFGHJKMNPQRSTVWXYZ".contains(c)),
        "{code}"
    );
    assert!(out.get("confirm_token").is_none(), "{out}");
    assert!(!format!("{result:?}").contains(&code), "{result:?}");
    assert_eq!(posts(&server, OBJECT).await, 0);

    // a code for this file does not upload another one, and is used up by trying
    let text = error_text(
        &call(
            &client,
            "ans_upload",
            json!({ "assignment": 1947976, "path": other, "confirm_token": code }),
        )
        .await,
    );
    assert!(text.contains("different action"), "{text}");
    let text = error_text(
        &call(
            &client,
            "ans_upload",
            json!({ "assignment": 1947976, "path": file, "confirm_token": code }),
        )
        .await,
    );
    assert!(text.contains("unknown or was already used"), "{text}");
    assert_eq!(posts(&server, OBJECT).await, 0);
    assert_eq!(posts(&server, "/uploads").await, 0);

    // a fresh preview, then its code as the student types it
    codes.lock().unwrap().clear();
    structured(&call(&client, "ans_upload", args.clone()).await);
    let code = shown(&codes).code;
    let typed = format!("{}-{}", &code[..4], &code[4..]).to_lowercase();
    let mut confirmed = args.clone();
    confirmed["confirm_token"] = json!(typed);
    let out = structured(&call(&client, "ans_upload", confirmed.clone()).await).clone();
    assert_eq!(out["state"], "done", "{out}");
    assert_eq!(posts(&server, OBJECT).await, 1);
    // the code worked once
    let text = error_text(&call(&client, "ans_upload", confirmed).await);
    assert!(text.contains("unknown or was already used"), "{text}");
    assert_eq!(posts(&server, OBJECT).await, 1);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_wrong_code_uses_up_the_actions_code() {
    let server = MockServer::start().await;
    let base = server.uri();
    dp19(
        &server,
        fixture("uploads_ready.html", &base),
        9,
        submitted(&base),
    )
    .await;
    let dir = tempfile::tempdir().unwrap();
    let (options, codes) = opts_codes();
    let client = connect_with(manager(&server, dir.path(), true), options, ()).await;
    structured(&call(&client, "ans_submit", json!({ "assignment": 1947976 })).await);
    let code = shown(&codes).code;
    let wrong = if code == "AAAAAAAA" {
        "BBBBBBBB"
    } else {
        "AAAAAAAA"
    };
    for token in [wrong, code.as_str()] {
        let text = error_text(
            &call(
                &client,
                "ans_submit",
                json!({ "assignment": 1947976, "confirm_token": token }),
            )
            .await,
        );
        assert!(text.contains("unknown or was already used"), "{text}");
    }
    assert_eq!(posts(&server, READY).await, 0);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn without_a_way_to_show_the_code_nothing_is_offered() {
    let server = MockServer::start().await;
    let base = server.uri();
    dp19(
        &server,
        fixture("uploads_ready.html", &base),
        9,
        submitted(&base),
    )
    .await;
    let dir = tempfile::tempdir().unwrap();
    let options = ServerOptions {
        confirm_notifier: Notifier::new(|_: &ConfirmCode| Err("no notification daemon".into())),
        ..opts()
    };
    let client = connect_with(manager(&server, dir.path(), true), options, ()).await;
    let result = call(&client, "ans_submit", json!({ "assignment": 1947976 })).await;
    let text = error_text(&result);
    assert!(
        text.contains("no way to show the confirmation code")
            && text.contains("supports confirmation forms"),
        "{text}"
    );
    assert!(result.structured_content.is_none(), "{result:?}");
    assert_eq!(posts(&server, READY).await, 0);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_file_changed_after_the_preview_is_refused() {
    let server = MockServer::start().await;
    let base = server.uri();
    dp19(
        &server,
        fixture("uploads_open.html", &base),
        9,
        fixture("uploads_open.html", &base),
    )
    .await;
    let dir = tempfile::tempdir().unwrap();
    // the file to upload lives outside the server's state dir
    let files = tempfile::tempdir().unwrap();
    let file = files.path().join("verslag.pdf");
    std::fs::write(&file, b"first").unwrap();
    let (options, codes) = opts_codes();
    let client = connect_with(manager(&server, dir.path(), true), options, ()).await;
    let args = json!({ "assignment": 1947976, "path": file });
    structured(&call(&client, "ans_upload", args.clone()).await);
    let code = shown(&codes).code;
    std::fs::write(&file, b"second version").unwrap();
    let mut confirmed = args;
    confirmed["confirm_token"] = json!(code);
    let text = error_text(&call(&client, "ans_upload", confirmed).await);
    assert!(text.contains("different action"), "{text}");
    assert_eq!(posts(&server, OBJECT).await, 0);
    assert_eq!(posts(&server, "/uploads").await, 0);
    client.cancel().await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn a_symlink_pointed_elsewhere_after_the_preview_is_refused() {
    let server = MockServer::start().await;
    let base = server.uri();
    dp19(
        &server,
        fixture("uploads_open.html", &base),
        9,
        fixture("uploads_open.html", &base),
    )
    .await;
    let dir = tempfile::tempdir().unwrap();
    // the file to upload lives outside the server's state dir
    let files = tempfile::tempdir().unwrap();
    let a = files.path().join("a.pdf");
    let b = files.path().join("b.pdf");
    std::fs::write(&a, b"same").unwrap();
    std::fs::write(&b, b"same").unwrap();
    let link = files.path().join("verslag.pdf");
    std::os::unix::fs::symlink(&a, &link).unwrap();
    let (options, codes) = opts_codes();
    let client = connect_with(manager(&server, dir.path(), true), options, ()).await;
    let args = json!({ "assignment": 1947976, "path": link });
    structured(&call(&client, "ans_upload", args.clone()).await);
    let code = shown(&codes).code;
    std::fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(&b, &link).unwrap();
    let mut confirmed = args;
    confirmed["confirm_token"] = json!(code);
    let text = error_text(&call(&client, "ans_upload", confirmed).await);
    assert!(text.contains("different action"), "{text}");
    assert_eq!(posts(&server, OBJECT).await, 0);
    assert_eq!(posts(&server, "/uploads").await, 0);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_relogin_during_the_preview_is_reported_with_a_later_write_error() {
    let server = MockServer::start().await;
    let base = server.uri();
    // the preview's first read finds Ans signed out (a silent re-login follows)
    Mock::given(method("GET"))
        .and(path("/routing/assignments/1947976"))
        .respond_with(redirect("/users/sign_in?reason=session_limited"))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/routing/assignments/1947976"))
        .respond_with(redirect(UPLOADS))
        .with_priority(2)
        .mount(&server)
        .await;
    page(&server, UPLOADS, fixture("uploads_open.html", &base)).await;
    silent_relogin(&server).await;
    // the object store refuses the file
    Mock::given(method("POST"))
        .and(path(OBJECT))
        .respond_with(ResponseTemplate::new(401).set_body_string("Invalid Signature"))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    // the file to upload lives outside the server's state dir
    let files = tempfile::tempdir().unwrap();
    let file = files.path().join("verslag.pdf");
    std::fs::write(&file, b"x").unwrap();
    let client = connect_with(
        manager(&server, dir.path(), true),
        opts(),
        ConfirmClient::new(Answer::Confirm(true)),
    )
    .await;
    let text = error_text(
        &call(
            &client,
            "ans_upload",
            json!({ "assignment": 1947976, "path": file }),
        )
        .await,
    );
    assert!(text.contains("Invalid Signature"), "{text}");
    assert!(text.contains(ANS_RELOGIN_NOTICE), "{text}");
    assert_eq!(text.matches("browser").count(), 1, "{text}");
    assert_eq!(posts(&server, "/uploads").await, 0);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_session_renewed_before_the_write_sends_nothing_and_asks_for_a_new_preview() {
    let server = MockServer::start().await;
    let base = server.uri();
    // the preview reads normally; the write's first read finds Ans signed out
    Mock::given(method("GET"))
        .and(path("/routing/assignments/1947976"))
        .respond_with(redirect(UPLOADS))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/routing/assignments/1947976"))
        .respond_with(redirect("/users/sign_in?reason=session_limited"))
        .up_to_n_times(1)
        .with_priority(2)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/routing/assignments/1947976"))
        .respond_with(redirect(UPLOADS))
        .with_priority(3)
        .mount(&server)
        .await;
    page(&server, UPLOADS, fixture("uploads_ready.html", &base)).await;
    silent_relogin(&server).await;
    Mock::given(method("POST"))
        .and(path(READY))
        .respond_with(redirect(UPLOADS))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let client = connect_with(
        manager(&server, dir.path(), true),
        opts(),
        ConfirmClient::new(Answer::Confirm(true)),
    )
    .await;
    let text = error_text(&call(&client, "ans_submit", json!({ "assignment": 1947976 })).await);
    assert!(
        text.contains("nothing was sent") && text.contains("`ans_submit` without `confirm_token`"),
        "{text}"
    );
    assert!(!text.contains("run it again"), "{text}");
    assert!(text.contains(ANS_RELOGIN_NOTICE), "{text}");
    assert_eq!(posts(&server, READY).await, 0);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn an_expired_token_does_nothing() {
    let server = MockServer::start().await;
    let base = server.uri();
    dp19(
        &server,
        fixture("uploads_ready.html", &base),
        9,
        submitted(&base),
    )
    .await;
    let dir = tempfile::tempdir().unwrap();
    let (options, codes) = opts_codes();
    let options = ServerOptions {
        confirm_ttl: Duration::ZERO,
        ..options
    };
    let client = connect_with(manager(&server, dir.path(), true), options, ()).await;
    structured(&call(&client, "ans_submit", json!({ "assignment": 1947976 })).await);
    let token = shown(&codes).code;
    let text = error_text(
        &call(
            &client,
            "ans_submit",
            json!({ "assignment": 1947976, "confirm_token": token }),
        )
        .await,
    );
    assert!(text.contains("expired"), "{text}");
    assert_eq!(posts(&server, READY).await, 0);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_submit_with_its_token() {
    let server = MockServer::start().await;
    let base = server.uri();
    // four calls read a preview, the submit reads the page once more before posting: five
    // times the page with the file, then "Ingeleverd"
    dp19(
        &server,
        fixture("uploads_ready.html", &base),
        5,
        submitted(&base),
    )
    .await;
    let dir = tempfile::tempdir().unwrap();
    // the file to upload lives outside the server's state dir
    let files = tempfile::tempdir().unwrap();
    let (options, codes) = opts_codes();
    let client = connect_with(manager(&server, dir.path(), true), options, ()).await;

    let out =
        structured(&call(&client, "ans_submit", json!({ "assignment": 1947976 })).await).clone();
    assert_eq!(out["state"], "confirmation_required", "{out}");
    let summary = out["summary"].as_str().unwrap();
    assert!(
        summary.contains("\"concept-versie.pdf\"")
            && summary.contains("\"TN ICT Propedeuse BC1 september 26/27\"")
            && summary.contains("cannot be undone"),
        "{summary}"
    );
    let token = shown(&codes).code;
    codes.lock().unwrap().clear();
    // a token of a submit is not one of an upload
    let file = files.path().join("x.pdf");
    std::fs::write(&file, b"x").unwrap();
    let text = error_text(
        &call(
            &client,
            "ans_upload",
            json!({ "assignment": 1947976, "path": file, "confirm_token": token }),
        )
        .await,
    );
    assert!(text.contains("different action"), "{text}");
    assert_eq!(posts(&server, OBJECT).await, 0);
    assert_eq!(posts(&server, "/uploads").await, 0);
    assert_eq!(posts(&server, READY).await, 0);

    structured(&call(&client, "ans_submit", json!({ "assignment": 1947976 })).await);
    let token = shown(&codes).code;
    let out = structured(
        &call(
            &client,
            "ans_submit",
            json!({ "assignment": 1947976, "confirm_token": token }),
        )
        .await,
    )
    .clone();
    assert_eq!(out["state"], "done", "{out}");
    assert_eq!(
        out["message"],
        "\"Zwolle - Infrastructuur - DP19 - Simulatie Packet Tracer\" is submitted."
    );
    assert_eq!(posts(&server, READY).await, 1);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn an_upload_needs_an_absolute_path() {
    let server = MockServer::start().await;
    let dir = tempfile::tempdir().unwrap();
    let client = connect(manager(&server, dir.path(), true)).await;
    let text = error_text(
        &call(
            &client,
            "ans_upload",
            json!({ "assignment": 1947976, "path": "verslag.pdf" }),
        )
        .await,
    );
    assert!(text.contains("absolute path"), "{text}");
    assert!(server.received_requests().await.unwrap().is_empty());
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_2026_07_28_client_gets_the_code_on_screen_and_no_form() {
    let server = MockServer::start().await;
    let base = server.uri();
    dp19(
        &server,
        fixture("uploads_ready.html", &base),
        // two previews and the submit's own read, then "Ingeleverd"
        3,
        submitted(&base),
    )
    .await;
    let dir = tempfile::tempdir().unwrap();
    let (options, codes) = opts_codes();
    let (server_io, client_io) = tokio::io::duplex(256 * 1024);
    let wh = WhServer::new(manager(&server, dir.path(), true), options);
    tokio::spawn(async move {
        let running = wh.serve(server_io).await.unwrap();
        let _ = running.waiting().await;
    });
    // the client could answer forms, but on 2026-07-28 the server must not send it one
    let handler = ConfirmClient::new(Answer::Confirm(true));
    use rmcp::ClientServiceExt;
    let client = handler
        .clone()
        .serve_with_lifecycle(
            client_io,
            rmcp::ClientLifecycleMode::Discover {
                preferred_versions: vec![rmcp::model::ProtocolVersion::V_2026_07_28],
            },
        )
        .await
        .unwrap();
    let out =
        structured(&call(&client, "ans_submit", json!({ "assignment": 1947976 })).await).clone();
    assert_eq!(out["state"], "confirmation_required", "{out}");
    assert!(handler.asked.lock().unwrap().is_empty());
    let code = shown(&codes).code;
    let out = structured(
        &call(
            &client,
            "ans_submit",
            json!({ "assignment": 1947976, "confirm_token": code }),
        )
        .await,
    )
    .clone();
    assert_eq!(out["state"], "done", "{out}");
    assert_eq!(posts(&server, READY).await, 1);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn the_default_options_show_no_real_notification() {
    let opts = ServerOptions::default();
    // checked before `show`, so a wrong default never pops a notification in a test
    assert_eq!(
        format!("{:?}", opts.confirm_notifier),
        "Notifier(unavailable)"
    );
    let shown = opts
        .confirm_notifier
        .show(ConfirmCode {
            tool: "ans_upload".into(),
            code: "ABCD1234".into(),
            summary: "test".into(),
        })
        .await;
    assert!(shown.is_err());
    assert_eq!(format!("{:?}", Notifier::desktop()), "Notifier(desktop)");
}

#[tokio::test]
async fn an_upload_from_the_servers_own_directories_is_refused() {
    let server = MockServer::start().await;
    let state = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(state.path().join("downloads")).unwrap();
    let in_state = state.path().join("downloads").join("verslag.pdf");
    let in_config = config.path().join("config.toml");
    std::fs::write(&in_state, b"x").unwrap();
    std::fs::write(&in_config, b"x").unwrap();
    let options = ServerOptions {
        config_dir: Some(config.path().to_owned()),
        ..opts()
    };
    let client = connect_with(manager(&server, state.path(), true), options, ()).await;
    for file in [&in_state, &in_config] {
        let text = error_text(
            &call(
                &client,
                "ans_upload",
                json!({ "assignment": 1947976, "path": file }),
            )
            .await,
        );
        assert!(text.contains("directory"), "{text}");
    }
    // a symlink elsewhere that leads into the state dir is refused as well
    #[cfg(unix)]
    {
        let elsewhere = tempfile::tempdir().unwrap();
        let link = elsewhere.path().join("verslag.pdf");
        std::os::unix::fs::symlink(&in_state, &link).unwrap();
        let text = error_text(
            &call(
                &client,
                "ans_upload",
                json!({ "assignment": 1947976, "path": link }),
            )
            .await,
        );
        assert!(text.contains("directory"), "{text}");
    }
    assert!(server.received_requests().await.unwrap().is_empty());
    client.cancel().await.unwrap();
}
