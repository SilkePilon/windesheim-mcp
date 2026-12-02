//! The mijn.windesheim tools end to end: an rmcp client over an in-memory pipe, the GraphQL API
//! on wiremock, the anonymised fixtures of `wh-mijn`.

use std::sync::Arc;
use std::time::Duration;

use rmcp::ServiceExt;
use rmcp::model::{CallToolRequestParams, CallToolResult};
use rmcp::service::{RoleClient, RunningService};
use serde_json::{Value, json};
use wh_auth::Endpoints;
use wh_mcp::{DynStore, Manager, ServerOptions, WhServer};
use wh_session::{MemoryStore, SecretStore, SessionManager, password_key};
use wiremock::matchers::{body_string_contains, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const ACCOUNT: &str = "s1234567@student.windesheim.nl";
const KEY: [u8; 32] = [6; 32];
const API: &str = "/api/graphql";

fn fixture(name: &str) -> String {
    let p = format!(
        "{}/../wh-mijn/tests/fixtures/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{p}: {e}"))
}

async fn answer(server: &MockServer, needle: &str, name: &str) {
    Mock::given(method("POST"))
        .and(path(API))
        .and(body_string_contains(needle))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(fixture(name).into_bytes(), "application/json"),
        )
        .mount(server)
        .await;
}

/// A manager whose stored session has a valid mijn token.
fn manager(server: &MockServer, dir: &std::path::Path) -> Result<Manager, String> {
    let ep = Endpoints::for_base(&server.uri().parse().unwrap());
    let data = wh_session::SessionData {
        cookies: String::new(),
        mijn_token: Some(wh_auth::TokenSet {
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
    let (server_io, client_io) = tokio::io::duplex(256 * 1024);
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

#[tokio::test]
async fn schedule_gives_the_week_in_local_time() {
    let server = MockServer::start().await;
    answer(&server, "query Schedule", "schedule.json").await;
    let dir = tempfile::tempdir().unwrap();
    let client = connect(manager(&server, dir.path())).await;
    let out = structured(&call(&client, "schedule", json!({})).await).clone();
    assert_eq!(out["from"], "2026-12-02");
    assert_eq!(out["to"], "2026-12-08");
    assert_eq!(out["activities"][0]["starts_at"], "2026-12-01T10:30");
    assert_eq!(out["activities"][0]["kind"], "lesson");
    assert_eq!(out["notice"], Value::Null);
    let message = out["message"].as_str().unwrap();
    assert!(message.starts_with("5 timetable entries"), "{message}");
    assert!(message.contains("1 holiday day(s)"), "{message}");
    let bad = call(&client, "schedule", json!({ "from": "morgen" })).await;
    assert!(error_text(&bad).contains("not a date"));
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn progress_results_and_news() {
    let server = MockServer::start().await;
    answer(&server, "query Me {", "me.json").await;
    answer(&server, "query Progress", "study_progress.json").await;
    answer(&server, "query Courses", "course_results.json").await;
    answer(&server, "query Tests", "test_results.json").await;
    answer(&server, "query Latest", "latest_test_results.json").await;
    answer(&server, "query News", "news.json").await;
    answer(&server, "query Announcements", "announcements_page2.json").await;
    answer(&server, "query Messages", "user_messages.json").await;
    let dir = tempfile::tempdir().unwrap();
    let client = connect(manager(&server, dir.path())).await;

    let out = structured(&call(&client, "study_progress", json!({})).await).clone();
    assert_eq!(out["studies"][0]["ects_total"], 240);
    assert_eq!(
        out["message"],
        "\"B ICT\": 0 of 240 ECTS (propaedeutic phase 0 of 60)."
    );

    let out = structured(&call(&client, "official_results", json!({})).await).clone();
    assert_eq!(out["courses"][0]["id"], "V.ICTBC1");
    assert_eq!(out["tests"][0]["grade"], "7,5");
    assert!(out["message"].as_str().unwrap().contains("Osiris"));

    let out = structured(&call(&client, "mijn_news", json!({})).await).clone();
    assert_eq!(out["items"].as_array().unwrap().len(), 2 + 1 + 1);
    assert!(
        out["message"]
            .as_str()
            .unwrap()
            .contains("1 personal message(s) (1 unread)")
    );
    let out = structured(&call(&client, "mijn_news", json!({ "kind": "message" })).await).clone();
    assert_eq!(out["items"][0]["kind"], "message");
    let bad = call(&client, "mijn_news", json!({ "kind": "mail" })).await;
    assert_eq!(bad.is_error, Some(true), "{bad:?}");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn graphql_and_session_errors_are_tool_errors() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(API))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("error_authorization.json").into_bytes(),
            "application/json",
        ))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let client = connect(manager(&server, dir.path())).await;
    let text = error_text(&call(&client, "study_progress", json!({})).await);
    assert!(
        text.contains("does not give this student me (AUTHORIZATION)"),
        "{text}"
    );
    client.cancel().await.unwrap();
}
