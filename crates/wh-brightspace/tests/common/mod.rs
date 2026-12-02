#![allow(dead_code)]

use std::path::Path;
use std::sync::Arc;

use wh_auth::Endpoints;
use wh_brightspace::BsClient;
use wh_session::{MemoryStore, SecretStore, SessionManager};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

pub const ACCOUNT: &str = "s1234567@student.windesheim.nl";
pub const LE: &str = "/d2l/api/le/1.98";
pub const LP: &str = "/d2l/api/lp/1.57";
pub const COURSE: u64 = 202642;
const KEY: [u8; 32] = [7; 32];

/// A Brightspace fixture with its Brightspace URLs pointing at the mock server.
pub fn fixture(name: &str, base: &str) -> String {
    let p = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&p)
        .unwrap_or_else(|e| panic!("{p}: {e}"))
        .replace("https://leren.windesheim.nl", base)
}

pub fn json(body: String) -> ResponseTemplate {
    ResponseTemplate::new(200)
        .insert_header("content-type", "application/json; charset=UTF-8")
        .set_body_string(body)
}

pub fn redirect(to: &str) -> ResponseTemplate {
    ResponseTemplate::new(302).insert_header("location", to)
}

/// What Brightspace answers a course without a grades tool (and a lost session).
pub fn forbidden_text() -> ResponseTemplate {
    ResponseTemplate::new(403)
        .insert_header("content-type", "text/html; charset=utf-8")
        .set_body_string("Forbidden")
}

/// 2 Dec 2026, 08:30 UTC (09:30 in the Netherlands).
pub fn fixed_now() -> i64 {
    1_796_200_200
}

/// A session manager whose stored session has a Brightspace cookie for the mock server.
pub fn manager(server: &MockServer, dir: &Path) -> Arc<SessionManager<MemoryStore>> {
    let ep = Endpoints::for_base(&server.uri().parse().unwrap());
    let jar = wh_http::jar_from_json("").unwrap();
    jar.lock()
        .unwrap()
        .parse("d2lSessionVal=old; Path=/", &ep.brightspace)
        .unwrap();
    let data = wh_session::SessionData {
        cookies: wh_http::jar_to_json(&jar).unwrap(),
        mijn_token: None,
        logged_in_at: Some(1),
    };
    wh_session::SessionFile::new(dir).save(&KEY, &data).unwrap();
    let secrets = MemoryStore::default();
    secrets.set(wh_session::SESSION_KEY, &KEY).unwrap();
    secrets
        .set(&wh_session::password_key(ACCOUNT), b"pw")
        .unwrap();
    Arc::new(SessionManager::new(secrets, dir, ep, ACCOUNT.into()))
}

pub fn client(server: &MockServer, dir: &Path) -> BsClient<MemoryStore> {
    BsClient::new(manager(server, dir)).with_clock(fixed_now)
}

/// `at` answers with the fixture `name`.
pub async fn answer(server: &MockServer, at: &str, name: &str) {
    Mock::given(method("GET"))
        .and(path(at))
        .respond_with(json(fixture(name, &server.uri())))
        .mount(server)
        .await;
}

/// The enrollments and `whoami` (every client call reads the courses first).
pub async fn enrolled(server: &MockServer) {
    answer(
        server,
        &format!("{LP}/enrollments/myenrollments/"),
        "myenrollments.json",
    )
    .await;
    answer(server, &format!("{LP}/users/whoami"), "whoami.json").await;
}

/// A silent Brightspace re-login over ADFS SSO (no 2FA): `/d2l/login` goes straight home.
pub async fn silent_relogin(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path("/d2l/login"))
        .respond_with(redirect("/d2l/home"))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/d2l/home"))
        .respond_with(ResponseTemplate::new(200).set_body_string("home"))
        .mount(server)
        .await;
}

/// How many requests reached `at` (path only).
pub async fn hits(server: &MockServer, at: &str) -> usize {
    server
        .received_requests()
        .await
        .unwrap_or_default()
        .iter()
        .filter(|r| r.url.path() == at)
        .count()
}

/// No ADFS SSO session: `/d2l/login` ends on ADFS' login form (a 2FA login is needed).
pub async fn login_needed(server: &MockServer) {
    let base = server.uri();
    Mock::given(method("GET"))
        .and(path("/d2l/login"))
        .respond_with(redirect("/adfs/ls/?SAMLRequest=REQ"))
        .mount(server)
        .await;
    let form = std::fs::read_to_string(format!(
        "{}/../wh-auth/tests/fixtures/adfs_login.html",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
    .replace("https://sts.windesheim.nl:443", &base);
    Mock::given(method("GET"))
        .and(path("/adfs/ls/"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/html; charset=utf-8")
                .set_body_string(form),
        )
        .mount(server)
        .await;
}
