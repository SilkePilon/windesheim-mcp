//! The cross-source tools and the prompts end to end: Ans, Brightspace and mijn.windesheim on
//! one mock server with the anonymised fixtures of the source crates.

use std::sync::Arc;
use std::time::Duration;

use rmcp::ServiceExt;
use rmcp::model::{CallToolRequestParams, CallToolResult, GetPromptRequestParams};
use rmcp::service::{RoleClient, RunningService};
use serde_json::{Value, json};
use wh_auth::Endpoints;
use wh_mcp::{DynStore, Manager, ServerOptions, WhServer};
use wh_session::{MemoryStore, SecretStore, SessionManager, password_key};
use wiremock::matchers::{body_string_contains, method, path, path_regex};
use wiremock::{Mock, MockServer, ResponseTemplate};

const ACCOUNT: &str = "s1234567@student.windesheim.nl";
const KEY: [u8; 32] = [9; 32];
const LE: &str = "/d2l/api/le/1.98";
const LP: &str = "/d2l/api/lp/1.57";

fn fixture(krate: &str, name: &str, base: &str) -> String {
    let p = format!(
        "{}/../{krate}/tests/fixtures/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read_to_string(&p)
        .unwrap_or_else(|e| panic!("{p}: {e}"))
        .replace("https://ans.app", base)
        .replace("https://leren.windesheim.nl", base)
}

fn body(content_type: &str, text: String) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(text.into_bytes(), content_type)
}

async fn ans(server: &MockServer) {
    let base = server.uri();
    for (at, name) in [
        ("/universities/178/courses", "courses.html"),
        (
            "/universities/178/courses/716245/assignments",
            "assignments.html",
        ),
        ("/my/results", "my_results.turbo_stream.html"),
    ] {
        Mock::given(method("GET"))
            .and(path(at))
            .respond_with(body(
                "text/html; charset=utf-8",
                fixture("wh-ans", name, &base),
            ))
            .mount(server)
            .await;
    }
}

async fn brightspace(server: &MockServer) {
    let base = server.uri();
    for (at, name) in [
        (
            format!("{LP}/enrollments/myenrollments/"),
            "myenrollments.json",
        ),
        (format!("{LP}/users/whoami"), "whoami.json"),
        (
            format!("{LE}/202642/dropbox/folders/"),
            "dropbox_folders.json",
        ),
        (format!("{LE}/calendar/events/myEvents/"), "calendar.json"),
        (format!("{LE}/202642/news/"), "news.json"),
        (format!("{LE}/202642/content/toc"), "toc.json"),
    ] {
        Mock::given(method("GET"))
            .and(path(at))
            .respond_with(body(
                "application/json",
                fixture("wh-brightspace", name, &base),
            ))
            .mount(server)
            .await;
    }
    Mock::given(method("GET"))
        .and(path_regex(r"/mysubmissions/$"))
        .respond_with(body(
            "application/json",
            fixture("wh-brightspace", "mysubmissions_empty.json", &base),
        ))
        .mount(server)
        .await;
}

async fn mijn(server: &MockServer) {
    for (needle, name) in [
        ("query Me {", "me.json"),
        ("query Progress", "study_progress.json"),
        ("query Courses", "course_results.json"),
        ("query Tests", "test_results.json"),
        ("query Latest", "latest_test_results.json"),
        ("query News", "news.json"),
        ("query Announcements", "announcements_page2.json"),
        ("query Messages", "user_messages.json"),
    ] {
        Mock::given(method("POST"))
            .and(path("/api/graphql"))
            .and(body_string_contains(needle))
            .respond_with(body("application/json", fixture("wh-mijn", name, "")))
            .mount(server)
            .await;
    }
}

/// A session that works for all three sources (`mijn`: a valid token, or none at all).
fn manager(
    server: &MockServer,
    dir: &std::path::Path,
    mijn_token: bool,
) -> Result<Manager, String> {
    manager_with(server, dir, mijn_token, true)
}

/// [`manager`], with or without an Ans session cookie.
fn manager_with(
    server: &MockServer,
    dir: &std::path::Path,
    mijn_token: bool,
    ans_cookie: bool,
) -> Result<Manager, String> {
    let ep = Endpoints::for_base(&server.uri().parse().unwrap());
    let jar = wh_http::jar_from_json("").unwrap();
    {
        let mut jar = jar.lock().unwrap();
        if ans_cookie {
            jar.parse("__Host-ans_session=old; Path=/", &ep.ans)
                .unwrap();
        }
        jar.parse("d2lSessionVal=old; Path=/", &ep.brightspace)
            .unwrap();
    }
    let data = wh_session::SessionData {
        cookies: wh_http::jar_to_json(&jar).unwrap(),
        mijn_token: mijn_token.then(|| wh_auth::TokenSet {
            access_token: "AT".into(),
            refresh_token: None,
            expires_at: wh_auth::entra::now() + 3600,
            scope: "s".into(),
        }),
        logged_in_at: Some(1),
    };
    wh_session::SessionFile::new(dir).save(&KEY, &data).unwrap();
    let store: DynStore = Arc::new(MemoryStore::default());
    store.set(wh_session::SESSION_KEY, &KEY).unwrap();
    store.set(&password_key(ACCOUNT), b"pw").unwrap();
    Ok(SessionManager::new(store, dir, ep, ACCOUNT.into()))
}

fn fixed_unix() -> i64 {
    // 2026-12-02 08:30 UTC
    1_796_200_200
}

async fn connect(manager: Result<Manager, String>) -> RunningService<RoleClient, ()> {
    let (server_io, client_io) = tokio::io::duplex(1024 * 1024);
    let opts = ServerOptions {
        notify: false,
        step_wait: Duration::from_secs(5),
        wait: Duration::from_secs(5),
        now: fixed_unix,
        ..ServerOptions::default()
    };
    let server = WhServer::new(manager, opts);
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

fn structured(result: &CallToolResult) -> Value {
    assert_ne!(result.is_error, Some(true), "{result:?}");
    result
        .structured_content
        .clone()
        .expect("structured content")
}

#[tokio::test]
async fn deadlines_whats_new_and_search_answer_from_every_source() {
    let server = MockServer::start().await;
    ans(&server).await;
    brightspace(&server).await;
    mijn(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let client = connect(manager(&server, dir.path(), true)).await;

    let out = structured(
        &call(
            &client,
            "deadlines",
            json!({ "from": "2026-12-01", "to": "2026-12-31" }),
        )
        .await,
    );
    assert_eq!(
        (out["from"].as_str(), out["to"].as_str()),
        (Some("2026-12-01"), Some("2026-12-31"))
    );
    let first = &out["items"][0];
    assert_eq!(first["source"], "ans");
    assert_eq!(first["kind"], "assignment");
    assert_eq!(first["at"], "2026-12-03T17:00");
    assert!(first["at_unix"].is_i64());
    assert!(
        first["reference"]
            .as_str()
            .unwrap()
            .starts_with("ans:assignment/")
    );
    let states: Vec<&str> = out["sources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["state"].as_str().unwrap())
        .collect();
    assert_eq!(states, vec!["ok", "ok", "ok"]);
    assert!(
        out["message"]
            .as_str()
            .unwrap()
            .starts_with("7 deadline(s)"),
        "{out}"
    );

    let out = structured(&call(&client, "whats_new", json!({})).await);
    assert_eq!(
        out["marked"],
        json!({ "ans": true, "brightspace": true, "mijn": true })
    );
    assert_eq!(out["first_look"], json!(["ans", "brightspace", "mijn"]));
    assert_eq!(out["since"]["mijn"], "2026-11-25T09:30");
    assert!(!out["items"].as_array().unwrap().is_empty());

    let out = structured(&call(&client, "search", json!({ "query": "IP-plan" })).await);
    assert!(out["total"].as_u64().unwrap() >= 2, "{out}");
    let file = out["hits"]
        .as_array()
        .unwrap()
        .iter()
        .find(|h| h["kind"] == "file")
        .unwrap();
    assert!(
        file["reference"]
            .as_str()
            .unwrap()
            .starts_with("topic/202642/")
    );
    let bad = call(
        &client,
        "search",
        json!({ "query": "x", "sources": ["outlook"] }),
    )
    .await;
    assert_eq!(bad.is_error, Some(true), "{bad:?}");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_source_without_a_session_is_reported_not_fatal() {
    let server = MockServer::start().await;
    ans(&server).await;
    brightspace(&server).await;
    // no mijn token and no way to renew it without 2FA (Entra answers 400)
    Mock::given(method("GET"))
        .and(path_regex(r"/oauth2/v2.0/authorize$"))
        .respond_with(ResponseTemplate::new(400))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let client = connect(manager(&server, dir.path(), false)).await;
    let out = structured(&call(&client, "whats_new", json!({ "since": "2026-11-01" })).await);
    assert_eq!(
        out["marked"],
        json!({ "ans": false, "brightspace": false, "mijn": false })
    );
    let mijn: Vec<&Value> = out["sources"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|s| s["source"] == "mijn")
        .collect();
    assert_eq!(mijn.len(), 2);
    assert!(mijn.iter().all(|s| s["state"] != "ok"), "{mijn:?}");
    assert!(
        out["sources"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|s| s["source"] != "mijn")
            .all(|s| s["state"] == "ok"),
        "{out}"
    );
    assert!(
        out["message"].as_str().unwrap().contains("Not complete"),
        "{out}"
    );
    assert!(
        out["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["source"] == "ans")
    );
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_source_that_needs_a_login_is_login_required_and_read_once() {
    let server = MockServer::start().await;
    let base = server.uri();
    brightspace(&server).await;
    mijn(&server).await;
    // Ans has ended the session, and ADFS shows its login form: only a 2FA login helps
    for at in ["/my/results", "/universities/178/courses"] {
        Mock::given(method("GET"))
            .and(path(at))
            .respond_with(ResponseTemplate::new(401))
            .mount(&server)
            .await;
    }
    Mock::given(method("GET"))
        .and(path("/saml/surf/index"))
        .respond_with(
            ResponseTemplate::new(302).insert_header("location", "/adfs/ls/?SAMLRequest=REQ"),
        )
        .mount(&server)
        .await;
    let login_form = std::fs::read_to_string(format!(
        "{}/../wh-auth/tests/fixtures/adfs_login.html",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
    .replace("https://sts.windesheim.nl:443", &base);
    Mock::given(method("GET"))
        .and(path("/adfs/ls/"))
        .respond_with(body("text/html; charset=utf-8", login_form))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let client = connect(manager_with(&server, dir.path(), true, false)).await;
    let out = structured(&call(&client, "whats_new", json!({ "since": "2026-11-01" })).await);
    let ans: Vec<&Value> = out["sources"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|s| s["source"] == "ans")
        .collect();
    assert_eq!(ans.len(), 2, "{out}");
    assert!(
        ans.iter().all(|s| s["state"] == "login_required"),
        "{ans:?}"
    );
    assert!(
        ans.iter()
            .all(|s| s["message"].as_str().unwrap().contains("login")),
        "{ans:?}"
    );
    // the second Ans read was not tried: one way through the login pages only
    let adfs = server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.path() == "/saml/surf/index")
        .count();
    assert_eq!(adfs, 1);
    assert!(
        out["sources"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|s| s["source"] != "ans")
            .all(|s| s["state"] == "ok"),
        "{out}"
    );
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn prompts_name_the_week_and_the_tools() {
    let server = MockServer::start().await;
    let dir = tempfile::tempdir().unwrap();
    let client = connect(manager(&server, dir.path(), true)).await;
    let mut params = GetPromptRequestParams::new("weekplanning");
    params = params.with_arguments(serde_json::Map::from_iter([(
        "week".to_owned(),
        json!("next"),
    )]));
    let prompt = client.get_prompt(params).await.unwrap();
    let text = &prompt.messages[0].content.as_text().expect("text").text;
    assert!(text.contains("from 2026-12-07 to 2026-12-13"), "{text}");
    assert!(
        text.contains("`deadlines`") && text.contains("`schedule`"),
        "{text}"
    );
    // `whats_new` looks back to Monday: the markers stay where they are
    assert!(text.contains("`whats_new` with since=2026-12-07"), "{text}");
    let mut params = GetPromptRequestParams::new("feedback_samenvatting");
    params = params.with_arguments(serde_json::Map::from_iter([
        ("course".to_owned(), json!("Infrastructuur")),
        ("assignment".to_owned(), json!("DP18")),
    ]));
    let prompt = client.get_prompt(params).await.unwrap();
    let text = &prompt.messages[0].content.as_text().expect("text").text;
    assert!(
        text.contains("the assignment \"DP18\" of the course \"Infrastructuur\""),
        "{text}"
    );
    let prompt = client
        .get_prompt(GetPromptRequestParams::new("feedback_samenvatting"))
        .await
        .unwrap();
    let text = &prompt.messages[0].content.as_text().expect("text").text;
    assert!(
        text.contains("all my courses") && text.contains("`ans_result`"),
        "{text}"
    );
    let bad = GetPromptRequestParams::new("weekplanning").with_arguments(
        serde_json::Map::from_iter([("week".to_owned(), json!("volgende"))]),
    );
    assert!(client.get_prompt(bad).await.is_err());
    client.cancel().await.unwrap();
}
