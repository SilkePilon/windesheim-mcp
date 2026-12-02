//! A session with a valid mijn token, and the GraphQL endpoint on wiremock.
#![allow(dead_code)]

use std::sync::Arc;

use wh_auth::Endpoints;
use wh_mijn::MijnClient;
use wh_session::{MemoryStore, SecretStore, SessionManager, password_key};
use wiremock::matchers::{body_string_contains, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

pub const ACCOUNT: &str = "s1234567@student.windesheim.nl";
pub const KEY: [u8; 32] = [5; 32];
pub const API: &str = "/api/graphql";

pub fn fixture(name: &str) -> String {
    let p = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{p}: {e}"))
}

pub fn token(access: &str, expires_in: u64) -> wh_auth::TokenSet {
    wh_auth::TokenSet {
        access_token: access.into(),
        refresh_token: Some("rt".into()),
        expires_at: wh_auth::entra::now() + expires_in,
        scope: "s".into(),
    }
}

/// A manager whose stored session has a mijn token `AT` valid for an hour.
pub fn manager(server: &MockServer, dir: &std::path::Path) -> SessionManager<MemoryStore> {
    let ep = Endpoints::for_base(&server.uri().parse().unwrap());
    let data = wh_session::SessionData {
        cookies: String::new(),
        mijn_token: Some(token("AT", 3600)),
        logged_in_at: Some(1),
    };
    wh_session::SessionFile::new(dir).save(&KEY, &data).unwrap();
    let store = MemoryStore::default();
    store.set(wh_session::SESSION_KEY, &KEY).unwrap();
    store.set(&password_key(ACCOUNT), b"pw").unwrap();
    SessionManager::new(store, dir, ep, ACCOUNT.into())
}

/// 2026-12-02 08:30 UTC (09:30 in Amsterdam).
pub fn fixed_unix() -> i64 {
    1_796_200_200
}

pub fn client(server: &MockServer, dir: &std::path::Path) -> MijnClient<MemoryStore> {
    MijnClient::new(Arc::new(manager(server, dir))).with_clock(fixed_unix)
}

pub fn json(body: String) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(body.into_bytes(), "application/json")
}

/// Answer the query whose document contains `needle` with the fixture `name`.
pub async fn answer(server: &MockServer, needle: &str, name: &str) {
    Mock::given(method("POST"))
        .and(path(API))
        .and(body_string_contains(needle))
        .respond_with(json(fixture(name)))
        .mount(server)
        .await;
}

/// Every GraphQL request the server received, as JSON bodies.
pub async fn bodies(server: &MockServer) -> Vec<serde_json::Value> {
    server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.path() == API)
        .map(|r| serde_json::from_slice(&r.body).unwrap())
        .collect()
}
