//! The Ans tools end to end: an rmcp client over an in-memory pipe, Ans on wiremock, the
//! anonymised fixtures of `wh-ans`.

use std::sync::Arc;
use std::time::Duration;

use rmcp::ServiceExt;
use rmcp::model::{CallToolRequestParams, CallToolResult, ContentBlock};
use rmcp::service::{RoleClient, RunningService};
use serde_json::{Value, json};
use wh_auth::Endpoints;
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

fn fixed_now() -> String {
    "2026-12-02T09:30".into()
}

pub fn opts() -> ServerOptions {
    ServerOptions {
        notify: false,
        step_wait: Duration::from_secs(5),
        wait: Duration::from_secs(5),
        now: fixed_now,
        ..ServerOptions::default()
    }
}

async fn connect(manager: Result<Manager, String>) -> RunningService<RoleClient, ()> {
    let (server_io, client_io) = tokio::io::duplex(256 * 1024);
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
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_silent_ans_relogin_is_reported_as_a_notice() {
    let server = MockServer::start().await;
    let base = server.uri();
    Mock::given(method("GET"))
        .and(path("/universities/178/courses"))
        .respond_with(redirect("/users/sign_in?reason=session_limited"))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    course_pages(&server).await;
    page(&server, "/users/sign_in", "<form>Inloggen</form>".into()).await;
    Mock::given(method("GET"))
        .and(path("/saml/surf/index"))
        .respond_with(redirect("/adfs/ls/?SAMLRequest=REQ"))
        .mount(&server)
        .await;
    let autopost = std::fs::read_to_string(format!(
        "{}/../wh-auth/tests/fixtures/autopost_saml.html",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
    .replace("__BASE__", &base);
    page(&server, "/adfs/ls/", autopost).await;
    Mock::given(method("POST"))
        .and(path("/surf/consume"))
        .respond_with(redirect("/"))
        .mount(&server)
        .await;
    page(&server, "/", "ans".into()).await;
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
    let saved = target.path().join("werkstuk-voorbeeld.pdf");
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
        out["path"]
            .as_str()
            .unwrap()
            .starts_with(dir.path().join("downloads").to_str().unwrap()),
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
