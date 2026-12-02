//! Ans, Brightspace and mijn.windesheim on one wiremock server, with the anonymised fixtures of
//! the source crates, and a session that works for all three.
#![allow(dead_code)]

use std::path::Path;
use std::sync::Arc;

use wh_ans::AnsClient;
use wh_auth::Endpoints;
use wh_brightspace::BsClient;
use wh_core::Core;
use wh_mijn::MijnClient;
use wh_session::{MemoryStore, SecretStore, SessionManager, password_key};
use wiremock::matchers::{body_string_contains, method, path, path_regex};
use wiremock::{Mock, MockServer, ResponseTemplate};

pub const ACCOUNT: &str = "s1234567@student.windesheim.nl";
const KEY: [u8; 32] = [8; 32];
pub const LE: &str = "/d2l/api/le/1.98";
pub const LP: &str = "/d2l/api/lp/1.57";

/// 2026-12-02 08:30 UTC (09:30 in Amsterdam).
pub fn fixed_now() -> i64 {
    1_796_200_200
}

pub fn fixture(krate: &str, name: &str, base: &str) -> String {
    let p = format!(
        "{}/../{krate}/tests/fixtures/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read_to_string(&p)
        .unwrap_or_else(|e| panic!("{p}: {e}"))
        .replace("https://ans.app", base)
        .replace("https://leren.windesheim.nl", base)
}

fn html(body: String) -> ResponseTemplate {
    ResponseTemplate::new(200)
        .insert_header("content-type", "text/html; charset=utf-8")
        .set_body_string(body)
}

fn json(body: String) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(body.into_bytes(), "application/json; charset=UTF-8")
}

pub fn manager(server: &MockServer, dir: &Path) -> Arc<SessionManager<MemoryStore>> {
    let ep = Endpoints::for_base(&server.uri().parse().unwrap());
    let jar = wh_http::jar_from_json("").unwrap();
    {
        let mut jar = jar.lock().unwrap();
        jar.parse("__Host-ans_session=old; Path=/", &ep.ans)
            .unwrap();
        jar.parse("d2lSessionVal=old; Path=/", &ep.brightspace)
            .unwrap();
    }
    let data = wh_session::SessionData {
        cookies: wh_http::jar_to_json(&jar).unwrap(),
        mijn_token: Some(wh_auth::TokenSet {
            access_token: "AT".into(),
            refresh_token: None,
            expires_at: wh_auth::entra::now() + 3600,
            scope: "s".into(),
        }),
        logged_in_at: Some(1),
    };
    wh_session::SessionFile::new(dir).save(&KEY, &data).unwrap();
    let store = MemoryStore::default();
    store.set(wh_session::SESSION_KEY, &KEY).unwrap();
    store.set(&password_key(ACCOUNT), b"pw").unwrap();
    Arc::new(SessionManager::new(store, dir, ep, ACCOUNT.into()))
}

pub fn core(server: &MockServer, dir: &Path) -> Core<MemoryStore> {
    core_at(server, dir, fixed_now)
}

/// [`core`] with its own clock (the session file is written again).
pub fn core_at(server: &MockServer, dir: &Path, now: fn() -> i64) -> Core<MemoryStore> {
    let m = manager(server, dir);
    Core::new(
        AnsClient::new(m.clone()),
        BsClient::new(m.clone()).with_clock(fixed_now),
        MijnClient::new(m).with_clock(fixed_now),
        dir,
    )
    .with_clock(now)
}

pub async fn ans(server: &MockServer) {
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
            .respond_with(html(fixture("wh-ans", name, &base)))
            .mount(server)
            .await;
    }
}

pub async fn brightspace(server: &MockServer) {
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
            .respond_with(json(fixture("wh-brightspace", name, &base)))
            .mount(server)
            .await;
    }
    Mock::given(method("GET"))
        .and(path_regex(r"/mysubmissions/$"))
        .respond_with(json(fixture(
            "wh-brightspace",
            "mysubmissions_empty.json",
            &base,
        )))
        .mount(server)
        .await;
}

pub async fn mijn(server: &MockServer) {
    for (needle, name) in [
        ("query Me {", "me.json"),
        ("query Progress", "study_progress.json"),
        ("query Courses", "course_results.json"),
        ("query Tests", "test_results.json"),
        ("query Latest", "latest_test_results.json"),
        ("query News", "news.json"),
        ("query Announcements", "announcements_page2.json"),
        ("query Messages", "user_messages.json"),
        ("query Schedule", "schedule.json"),
    ] {
        Mock::given(method("POST"))
            .and(path("/api/graphql"))
            .and(body_string_contains(needle))
            .respond_with(json(fixture("wh-mijn", name, "")))
            .mount(server)
            .await;
    }
}

/// GET requests to `at` the server received.
pub async fn hits(server: &MockServer, at: &str) -> usize {
    server
        .received_requests()
        .await
        .unwrap_or_default()
        .iter()
        .filter(|r| r.url.path() == at)
        .count()
}

/// Every request the server received.
pub async fn requests(server: &MockServer) -> usize {
    server.received_requests().await.unwrap_or_default().len()
}
