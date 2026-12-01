#![allow(dead_code)]

use std::path::Path;
use std::sync::Arc;

use wh_ans::AnsClient;
use wh_auth::Endpoints;
use wh_session::{MemoryStore, SecretStore, SessionManager};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

pub const ACCOUNT: &str = "s1234567@student.windesheim.nl";
pub const OBJECTSTORE: &str = "https://d7e0acfd15964dc2a2412dbfcdebc202.objectstore.eu";
const KEY: [u8; 32] = [5; 32];

/// An Ans fixture with Ans' and the object store's absolute URLs pointing at the mock server.
pub fn fixture(name: &str, base: &str) -> String {
    let p = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&p)
        .unwrap_or_else(|e| panic!("{p}: {e}"))
        .replace("https://ans.app", base)
        .replace(OBJECTSTORE, base)
}

/// A fixture of `wh-auth` (the SSO auto-post of a silent re-login).
pub fn auth_fixture(name: &str, base: &str) -> String {
    let p = format!(
        "{}/../wh-auth/tests/fixtures/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read_to_string(&p)
        .unwrap_or_else(|e| panic!("{p}: {e}"))
        .replace("__BASE__", base)
}

pub fn html(body: String) -> ResponseTemplate {
    ResponseTemplate::new(200)
        .insert_header("content-type", "text/html; charset=utf-8")
        .set_body_string(body)
}

pub fn redirect(to: &str) -> ResponseTemplate {
    ResponseTemplate::new(302).insert_header("location", to)
}

/// A session manager whose stored session has an Ans cookie for the mock server.
pub fn manager(server: &MockServer, dir: &Path) -> Arc<SessionManager<MemoryStore>> {
    let ep = Endpoints::for_base(&server.uri().parse().unwrap());
    let jar = wh_http::jar_from_json("").unwrap();
    jar.lock()
        .unwrap()
        .parse("__Host-ans_session=old; Path=/", &ep.ans)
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

pub fn client(server: &MockServer, dir: &Path) -> AnsClient<MemoryStore> {
    AnsClient::new(manager(server, dir))
}

/// `path` answers with `body` (a fixture already pointed at the server).
pub async fn page(server: &MockServer, at: &str, body: String) {
    Mock::given(method("GET"))
        .and(path(at))
        .respond_with(html(body))
        .mount(server)
        .await;
}

/// A silent Ans re-login over ADFS SSO (no 2FA): SURFconext entry → ADFS answers the SAML
/// auto-post at once → Ans consumes it and lands on `/`.
pub async fn silent_relogin(server: &MockServer) {
    let base = server.uri();
    Mock::given(method("GET"))
        .and(path("/users/sign_in"))
        .respond_with(html("<form>Inloggen</form>".into()))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/saml/surf/index"))
        .respond_with(redirect("/adfs/ls/?SAMLRequest=REQ"))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/adfs/ls/"))
        .respond_with(html(auth_fixture("autopost_saml.html", &base)))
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
