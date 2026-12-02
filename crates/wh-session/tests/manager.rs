use std::sync::Mutex;
use std::time::Duration;

use wh_auth::{AdfsOptions, Endpoints, MfaHandler, MfaPrompt};
use wh_session::manager::{KeyStorage, SessionManager, Source, SourceState};
use wh_session::{MemoryStore, SecretStore, SessionError, password_key};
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

fn manager(server: &MockServer, dir: &std::path::Path) -> SessionManager<MemoryStore> {
    let secrets = MemoryStore::default();
    secrets.set(&password_key(ACCOUNT), b"pw").unwrap();
    SessionManager::new(
        secrets,
        dir,
        Endpoints::for_base(&server.uri().parse().unwrap()),
        ACCOUNT.into(),
    )
}

#[derive(Default)]
struct Rec(Mutex<Vec<String>>);
impl MfaHandler for Rec {
    fn on_prompt(&self, prompt: &MfaPrompt) {
        if let MfaPrompt::Number(n) = prompt {
            self.0.lock().unwrap().push(n.clone());
        }
    }
    async fn ask_code(&self, _instructions: Option<&str>) -> Option<String> {
        None
    }
}

#[tokio::test]
async fn credentials_come_from_the_keychain() {
    let server = MockServer::start().await;
    let dir = tempfile::tempdir().unwrap();
    let m = manager(&server, dir.path());
    // WINDESHEIM_PASSWORD wins over the keychain (see `password_from` unit tests)
    if std::env::var_os("WINDESHEIM_PASSWORD").is_none() {
        assert_eq!(m.credentials().unwrap().password, "pw");
    }
    let empty = SessionManager::new(
        MemoryStore::default(),
        dir.path(),
        Endpoints::default(),
        ACCOUNT.into(),
    );
    // only fails when WINDESHEIM_PASSWORD is not set in the test environment
    if std::env::var_os("WINDESHEIM_PASSWORD").is_none() {
        assert!(matches!(empty.credentials(), Err(SessionError::NoPassword)));
    }
}

#[tokio::test]
async fn ensure_ans_with_live_session_does_not_log_in() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/my/results"))
        .respond_with(html("results".into()))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    manager(&server, dir.path())
        .ensure(Source::Ans)
        .await
        .unwrap();
}

#[tokio::test]
async fn ensure_ans_relogs_silently_via_adfs_sso() {
    let server = MockServer::start().await;
    let base = server.uri();
    Mock::given(method("GET"))
        .and(path("/my/results"))
        .respond_with(redirect("/users/sign_in"))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/users/sign_in"))
        .respond_with(html("sign in".into()))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/saml/surf/index"))
        .respond_with(redirect("/adfs/ls/?SAMLRequest=REQ"))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/adfs/ls/"))
        .respond_with(html(fixture("autopost_saml.html", &base)))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/surf/consume"))
        .respond_with(redirect("/").insert_header("set-cookie", "__Host-ans_session=abc; Path=/"))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/"))
        .respond_with(html("ans".into()))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    manager(&server, dir.path())
        .ensure(Source::Ans)
        .await
        .unwrap();
    assert!(dir.path().join("session.bin").exists());
}

#[tokio::test]
async fn ensure_without_sso_returns_login_required() {
    let server = MockServer::start().await;
    let base = server.uri();
    Mock::given(method("GET"))
        .and(path("/my/results"))
        .respond_with(redirect("/users/sign_in"))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/users/sign_in"))
        .respond_with(html("sign in".into()))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/saml/surf/index"))
        .respond_with(redirect("/adfs/ls/?SAMLRequest=REQ"))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/adfs/ls/"))
        .respond_with(html(fixture("adfs_login.html", &base)))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let err = manager(&server, dir.path())
        .ensure(Source::Ans)
        .await
        .unwrap_err();
    assert!(matches!(err, SessionError::LoginRequired), "{err:?}");
}

async fn mount_login_mocks(server: &MockServer) {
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
        .respond_with(html(fixture("adfs_mfa_number.html", &base)))
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path("/adfs/ls/"))
        .and(body_string_contains("Context="))
        .respond_with(html(fixture("autopost_saml.html", &base)))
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

fn fast_opts() -> AdfsOptions {
    AdfsOptions {
        poll_interval: Duration::from_millis(10),
        timeout: Duration::from_secs(5),
        max_code_attempts: 3,
    }
}

#[tokio::test]
async fn login_reports_every_source() {
    let server = MockServer::start().await;
    mount_login_mocks(&server).await;
    // Brightspace and Entra are not mocked: wiremock answers 404, which must become an error state.
    let dir = tempfile::tempdir().unwrap();
    let rec = Rec::default();
    let opts = fast_opts();
    let report = manager(&server, dir.path())
        .login(&rec, &opts)
        .await
        .unwrap();
    assert_eq!(*rec.0.lock().unwrap(), vec!["79".to_string()]);
    assert_eq!(report[0].source, Source::Ans);
    assert_eq!(report[0].state, SourceState::Active);
    assert!(
        matches!(report[1].state, SourceState::Error { .. }),
        "{:?}",
        report[1]
    );
    assert!(
        matches!(report[2].state, SourceState::Error { .. }),
        "{:?}",
        report[2]
    );
}

#[tokio::test]
async fn status_probes_without_logging_in() {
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
    let st = manager(&server, dir.path()).status().await.unwrap();
    assert_eq!(st.account, ACCOUNT);
    let states: Vec<_> = st
        .sources
        .iter()
        .map(|s| (s.source, s.state.clone()))
        .collect();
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
    Mock::given(method("GET"))
        .and(path("/my/results"))
        .respond_with(html("r".into()))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let m = manager(&server, dir.path());
    m.ensure(Source::Ans).await.unwrap();
    assert!(dir.path().join("session.bin").exists());
    m.logout(false).await.unwrap();
    assert!(!dir.path().join("session.bin").exists());
    assert!(m.credentials().is_ok());
    m.logout(true).await.unwrap();
    if std::env::var_os("WINDESHEIM_PASSWORD").is_none() {
        assert!(matches!(m.credentials(), Err(SessionError::NoPassword)));
    }
}

#[tokio::test]
async fn logout_waits_for_the_session_lock() {
    let server = MockServer::start().await;
    let dir = tempfile::tempdir().unwrap();
    let m = manager(&server, dir.path());
    std::fs::write(dir.path().join("session.bin"), b"x").unwrap();
    let guard = wh_session::store::SessionFile::new(dir.path())
        .lock(Duration::from_secs(1))
        .await
        .unwrap();
    let mut task = Box::pin(m.logout(false));
    let early = tokio::time::timeout(Duration::from_millis(300), &mut task).await;
    assert!(early.is_err(), "logout finished while the lock was held");
    assert!(dir.path().join("session.bin").exists());
    drop(guard);
    task.await.unwrap();
    assert!(!dir.path().join("session.bin").exists());
}

#[tokio::test]
async fn login_recovers_from_a_corrupt_session_file() {
    let server = MockServer::start().await;
    mount_login_mocks(&server).await;
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("session.bin"), b"garbage garbage garbage").unwrap();
    let m = manager(&server, dir.path());
    assert!(matches!(
        m.ensure(Source::Ans).await,
        Err(SessionError::Corrupt)
    ));
    let report = m.login(&Rec::default(), &fast_opts()).await.unwrap();
    assert_eq!(report[0].state, SourceState::Active);
}

struct Shared(std::sync::Arc<MemoryStore>);
impl SecretStore for Shared {
    fn get(&self, key: &str) -> Result<Option<Vec<u8>>, SessionError> {
        self.0.get(key)
    }
    fn set(&self, key: &str, value: &[u8]) -> Result<(), SessionError> {
        self.0.set(key, value)
    }
    fn delete(&self, key: &str) -> Result<(), SessionError> {
        self.0.delete(key)
    }
}

#[tokio::test]
async fn ensure_persists_cookies_when_a_probe_fails() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/my/results"))
        .respond_with(html("r".into()))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let secrets = std::sync::Arc::new(MemoryStore::default());
    let ep = Endpoints::for_base(&server.uri().parse().unwrap());
    let m = SessionManager::new(Shared(secrets.clone()), dir.path(), ep, ACCOUNT.into());
    m.ensure(Source::Ans).await.unwrap();
    let before = std::fs::read(dir.path().join("session.bin")).unwrap();
    // same session and key, but the site is unreachable: the probe errors
    let dead = Endpoints::for_base(&"http://127.0.0.1:1".parse().unwrap());
    let m2 = SessionManager::new(Shared(secrets), dir.path(), dead, ACCOUNT.into());
    assert!(m2.ensure(Source::Ans).await.is_err());
    // the file is rewritten (fresh nonce) even though the probe failed
    let after = std::fs::read(dir.path().join("session.bin")).unwrap();
    assert_ne!(before, after);
}

/// A system without a usable keychain: every call fails like keyring does there.
struct NoKeychain;
impl SecretStore for NoKeychain {
    fn get(&self, _key: &str) -> Result<Option<Vec<u8>>, SessionError> {
        Err(SessionError::Keychain("no secret service".into()))
    }
    fn set(&self, _key: &str, _value: &[u8]) -> Result<(), SessionError> {
        Err(SessionError::Keychain("no secret service".into()))
    }
    fn delete(&self, _key: &str) -> Result<(), SessionError> {
        Err(SessionError::Keychain("no secret service".into()))
    }
}

async fn ans_ok_server() -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/my/results"))
        .respond_with(html("results".into()))
        .mount(&server)
        .await;
    server
}

#[tokio::test]
async fn session_key_falls_back_to_a_key_file_without_keychain() {
    let server = ans_ok_server().await;
    let dir = tempfile::tempdir().unwrap();
    let ep = Endpoints::for_base(&server.uri().parse().unwrap());
    let m = SessionManager::new(NoKeychain, dir.path(), ep.clone(), ACCOUNT.into());
    assert_eq!(m.key_storage(), KeyStorage::KeyFile);
    m.ensure(Source::Ans).await.unwrap();
    let key = std::fs::read(dir.path().join("session.key")).unwrap();
    assert_eq!(key.len(), 32);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(dir.path().join("session.key"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    // a second process reads the same key file and can decrypt the session
    let m2 = SessionManager::new(NoKeychain, dir.path(), ep, ACCOUNT.into());
    m2.ensure(Source::Ans).await.unwrap();
    m2.status().await.unwrap();
    assert_eq!(std::fs::read(dir.path().join("session.key")).unwrap(), key);
}

#[tokio::test]
async fn keychain_session_key_is_used_when_available() {
    let server = ans_ok_server().await;
    let dir = tempfile::tempdir().unwrap();
    let secrets = std::sync::Arc::new(MemoryStore::default());
    let ep = Endpoints::for_base(&server.uri().parse().unwrap());
    let m = SessionManager::new(Shared(secrets.clone()), dir.path(), ep, ACCOUNT.into());
    assert_eq!(m.key_storage(), KeyStorage::Keychain);
    m.ensure(Source::Ans).await.unwrap();
    assert_eq!(
        secrets.get(wh_session::SESSION_KEY).unwrap().unwrap().len(),
        32
    );
    assert!(!dir.path().join("session.key").exists());
    assert_eq!(m.key_storage(), KeyStorage::Keychain);
}

#[test]
fn key_storage_describes_itself() {
    assert_eq!(KeyStorage::Keychain.to_string(), "keychain");
    assert_eq!(
        KeyStorage::KeyFile.to_string(),
        "key file (no keychain available)"
    );
}

const KEY: [u8; 32] = [9; 32];

/// A manager whose stored session has `cookies` (set on the ADFS host) and `mijn_token`.
fn manager_with_session(
    server: &MockServer,
    dir: &std::path::Path,
    adfs_cookies: &[&str],
    mijn_token: Option<wh_auth::TokenSet>,
) -> SessionManager<MemoryStore> {
    let ep = Endpoints::for_base(&server.uri().parse().unwrap());
    let jar = wh_http::jar_from_json("").unwrap();
    let adfs_url = ep.adfs.join("/adfs/ls/").unwrap();
    for c in adfs_cookies {
        jar.lock().unwrap().parse(c, &adfs_url).unwrap();
    }
    let data = wh_session::SessionData {
        cookies: wh_http::jar_to_json(&jar).unwrap(),
        mijn_token,
        logged_in_at: Some(1),
    };
    wh_session::SessionFile::new(dir).save(&KEY, &data).unwrap();
    let secrets = MemoryStore::default();
    secrets.set(wh_session::SESSION_KEY, &KEY).unwrap();
    SessionManager::new(secrets, dir, ep, ACCOUNT.into())
}

fn expired_token(refresh: Option<&str>) -> wh_auth::TokenSet {
    wh_auth::TokenSet {
        access_token: "at".into(),
        refresh_token: refresh.map(str::to_owned),
        expires_at: 1,
        scope: "s".into(),
    }
}

/// Ans and Brightspace both answer as if their own session is gone.
async fn sites_logged_out() -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/my/results"))
        .respond_with(redirect("/users/sign_in"))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/users/sign_in"))
        .respond_with(html("sign in".into()))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/d2l/api/lp/1.43/users/whoami"))
        .respond_with(ResponseTemplate::new(403).set_body_string("{ Errors: [] }"))
        .mount(&server)
        .await;
    server
}

fn states(st: &wh_session::Status) -> Vec<(Source, SourceState)> {
    st.sources
        .iter()
        .map(|s| (s.source, s.state.clone()))
        .collect()
}

/// Ans and Brightspace start their sign-in at ADFS (as through SURFconext with a known IdP).
async fn sign_in_starts_at_adfs(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path("/saml/surf/index"))
        .respond_with(redirect("/adfs/ls/?SAMLRequest=REQ"))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/d2l/login"))
        .respond_with(redirect("/adfs/ls/?SAMLRequest=REQ2"))
        .mount(server)
        .await;
}

async fn refresh_ok(server: &MockServer) {
    Mock::given(method("POST"))
        .and(path("/tenant/oauth2/v2.0/token"))
        .and(body_string_contains("refresh_token=rt"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "access_token": "AT-NEW", "expires_in": 3600, "scope": "s"
        })))
        .mount(server)
        .await;
}

async fn posts_to(server: &MockServer, at: &str) -> usize {
    server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.method.as_str() == "POST" && r.url.path() == at)
        .count()
}

#[tokio::test]
async fn status_reports_renewable_sessions_without_starting_one() {
    let server = sites_logged_out().await;
    sign_in_starts_at_adfs(&server).await;
    let base = server.uri();
    Mock::given(method("GET"))
        .and(path("/adfs/ls/"))
        .respond_with(html(fixture("autopost_saml.html", &base)))
        .mount(&server)
        .await;
    refresh_ok(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let m = manager_with_session(
        &server,
        dir.path(),
        &["MSISAuth=sso; Path=/adfs"],
        Some(expired_token(Some("rt"))),
    );
    let st = m.status().await.unwrap();
    assert_eq!(
        states(&st),
        vec![
            (Source::Ans, SourceState::Renewable),
            (Source::Brightspace, SourceState::Renewable),
            // an expired mijn token is renewed right away
            (Source::Mijn, SourceState::Active),
        ]
    );
    let json = serde_json::to_value(&st.sources[0]).unwrap();
    assert_eq!(json["state"], "renewable");
    // ADFS's hand-off is never posted on: no new site session (Ans allows one per user)
    assert_eq!(posts_to(&server, "/surf/consume").await, 0);
    let data = wh_session::SessionFile::new(dir.path()).load(&KEY).unwrap();
    assert_eq!(data.mijn_token.unwrap().access_token, "AT-NEW");
}

#[tokio::test]
async fn status_is_login_required_when_adfs_asks_for_a_login_despite_stored_sso_cookies() {
    // the stored ADFS SSO cookies outlived the ADFS session: ADFS shows its login form again
    let server = sites_logged_out().await;
    sign_in_starts_at_adfs(&server).await;
    let base = server.uri();
    Mock::given(method("GET"))
        .and(path("/adfs/ls/"))
        .respond_with(html(fixture("adfs_login.html", &base)))
        .mount(&server)
        .await;
    // the mijn refresh token expired too, and its silent sign-in also ends at the ADFS login
    Mock::given(method("POST"))
        .and(path("/tenant/oauth2/v2.0/token"))
        .respond_with(ResponseTemplate::new(400).set_body_json(serde_json::json!({
            "error": "invalid_grant"
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/tenant/oauth2/v2.0/authorize"))
        .respond_with(redirect("/adfs/ls/?wa=wsignin1.0"))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let m = manager_with_session(
        &server,
        dir.path(),
        &["MSISAuth=sso; Path=/adfs", "MSISAuth1=sso2; Path=/adfs"],
        Some(expired_token(Some("rt"))),
    );
    let st = m.status().await.unwrap();
    assert_eq!(
        states(&st),
        vec![
            (Source::Ans, SourceState::LoginRequired),
            (Source::Brightspace, SourceState::LoginRequired),
            (Source::Mijn, SourceState::LoginRequired),
        ]
    );
    assert_eq!(
        posts_to(&server, "/adfs/ls/").await,
        0,
        "no password was sent"
    );
}

#[tokio::test]
async fn status_is_login_required_at_surfconexts_account_picker() {
    // SURFconext's own session is gone: it asks which account to use (Brightspace's entry)
    let server = sites_logged_out().await;
    Mock::given(method("GET"))
        .and(path("/d2l/login"))
        .respond_with(redirect("/authentication/idp/single-sign-on"))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/authentication/idp/single-sign-on"))
        .respond_with(html(
            r#"<form class="wayf__search" method="post" action="/authentication/idp/process-wayf"><input type="hidden" name="ID" value="x"><input name="idp" value=""></form>"#.into(),
        ))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let m = manager_with_session(&server, dir.path(), &["MSISAuth=sso; Path=/adfs"], None);
    let st = m.status().await.unwrap();
    assert_eq!(st.sources[1].state, SourceState::LoginRequired);
    assert_eq!(
        posts_to(&server, "/authentication/idp/process-wayf").await,
        0
    );
}

#[tokio::test]
async fn status_is_renewable_when_the_identity_provider_hands_back_to_the_site_at_once() {
    // SURFconext still knows the student and answers Ans directly; that answer is not posted
    let server = sites_logged_out().await;
    let base = server.uri();
    Mock::given(method("GET"))
        .and(path("/saml/surf/index"))
        .respond_with(html(fixture("autopost_saml.html", &base)))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let st = manager_with_session(&server, dir.path(), &[], None)
        .status()
        .await
        .unwrap();
    assert_eq!(st.sources[0].state, SourceState::Renewable);
    assert_eq!(posts_to(&server, "/surf/consume").await, 0);
}

#[tokio::test]
async fn site_changed_during_silent_login_saves_a_redacted_dump() {
    let server = MockServer::start().await;
    let base = server.uri();
    Mock::given(method("GET"))
        .and(path("/my/results"))
        .respond_with(redirect("/users/sign_in"))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/users/sign_in"))
        .respond_with(html(
            r#"<form><input name="authenticity_token" value="SECRET-TOKEN"></form><p>s1234567</p>"#
                .into(),
        ))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/saml/surf/index"))
        .respond_with(redirect("/adfs/ls/?SAMLRequest=REQ"))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/adfs/ls/"))
        .respond_with(html(fixture("autopost_saml.html", &base)))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/surf/consume"))
        .respond_with(redirect("/users/sign_in"))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let err = manager(&server, dir.path())
        .ensure(Source::Ans)
        .await
        .unwrap_err();
    let SessionError::Auth(wh_auth::AuthError::SiteChanged { dump: Some(d), .. }) = &err else {
        panic!("{err:?}")
    };
    let saved = d.saved_to.clone().expect("dump saved");
    assert!(saved.starts_with(dir.path().join("debug")), "{saved:?}");
    assert!(err.to_string().contains("redacted page saved to"), "{err}");
    let text = std::fs::read_to_string(&saved).unwrap();
    assert!(text.contains("authenticity_token"), "{text}");
    assert!(
        !text.contains("SECRET-TOKEN") && !text.contains("s1234567"),
        "{text}"
    );
}

#[tokio::test]
async fn login_answers_entra_2fa_for_mijn() {
    let server = MockServer::start().await;
    let base = server.uri();
    mount_login_mocks(&server).await;
    Mock::given(method("GET"))
        .and(path("/tenant/oauth2/v2.0/authorize"))
        .respond_with(html(fixture("entra_tfa_push.html", &base)))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/common/SAS/BeginAuth"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "Success": true, "Ctx": "C1", "FlowToken": "F1", "SessionId": "S1", "Entropy": 42
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/common/SAS/EndAuth"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(serde_json::json!({ "Success": true })),
        )
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/common/SAS/ProcessAuth"))
        .respond_with(html(fixture("entra_code_formpost.html", &base)))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/tenant/oauth2/v2.0/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "access_token": "AT", "refresh_token": "RT", "expires_in": 3600, "scope": "s"
        })))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let rec = Rec::default();
    let report = manager(&server, dir.path())
        .login(&rec, &fast_opts())
        .await
        .unwrap();
    assert_eq!(
        *rec.0.lock().unwrap(),
        vec!["79".to_string(), "42".to_string()]
    );
    assert_eq!(report[2].source, Source::Mijn);
    assert_eq!(report[2].state, SourceState::Active);
}

/// The stored session's cookie jar, decrypted with the test key.
fn saved_cookies(dir: &std::path::Path) -> String {
    wh_session::SessionFile::new(dir)
        .load(&KEY)
        .unwrap()
        .cookies
}

/// GET `/api/thing` on the source; `SignedOut` when the site says so.
async fn fetch_thing(site: wh_session::Site, url: &url::Url) -> Result<String, SessionError> {
    let page = site.http.get(url).await?;
    if site.signed_out(&page) {
        return Err(SessionError::SignedOut);
    }
    Ok(page.body)
}

fn thing_url(server: &MockServer) -> url::Url {
    format!("{}/api/thing", server.uri()).parse().unwrap()
}

#[tokio::test]
async fn with_session_uses_the_stored_session_and_saves_rotated_cookies() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/thing"))
        .respond_with(html("data".into()).insert_header("set-cookie", "ans_session=new; Path=/"))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let m = manager_with_session(&server, dir.path(), &["ans_session=old; Path=/"], None);
    let url = thing_url(&server);
    let url = &url;
    let (body, renewal) = m
        .with_session(Source::Ans, move |site| fetch_thing(site, url))
        .await
        .unwrap();
    assert_eq!(body, "data");
    assert_eq!(renewal, wh_session::Renewal::None);
    let cookies = saved_cookies(dir.path());
    assert!(
        cookies.contains("new") && !cookies.contains("old"),
        "{cookies}"
    );
    let reqs = server.received_requests().await.unwrap();
    assert!(
        reqs.iter().all(|r| r.url.path() == "/api/thing"),
        "{reqs:?}"
    );
}

/// Ans signs us out: `/api/thing` redirects to the sign-in page `signed_out_times` times.
async fn ans_signed_out(server: &MockServer, signed_out_times: u64) {
    Mock::given(method("GET"))
        .and(path("/api/thing"))
        .respond_with(redirect("/users/sign_in"))
        .up_to_n_times(signed_out_times)
        .with_priority(1)
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/thing"))
        .respond_with(html("fresh".into()))
        .with_priority(2)
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/users/sign_in"))
        .respond_with(html("sign in".into()))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/saml/surf/index"))
        .respond_with(redirect("/adfs/ls/?SAMLRequest=REQ"))
        .mount(server)
        .await;
}

async fn adfs_sso(server: &MockServer) {
    let base = server.uri();
    Mock::given(method("GET"))
        .and(path("/adfs/ls/"))
        .respond_with(html(fixture("autopost_saml.html", &base)))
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
async fn with_session_relogs_silently_once_when_signed_out() {
    let server = MockServer::start().await;
    ans_signed_out(&server, 1).await;
    adfs_sso(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let m = manager_with_session(&server, dir.path(), &["ans_session=old; Path=/"], None);
    let url = thing_url(&server);
    let url = &url;
    let (body, renewal) = m
        .with_session(Source::Ans, move |site| fetch_thing(site, url))
        .await
        .unwrap();
    assert_eq!(body, "fresh");
    assert_eq!(renewal, wh_session::Renewal::SilentAnsRelogin);
    let reqs = server.received_requests().await.unwrap();
    let things = reqs.iter().filter(|r| r.url.path() == "/api/thing").count();
    assert_eq!(things, 2);
}

#[tokio::test]
async fn with_session_retries_only_once() {
    let server = MockServer::start().await;
    ans_signed_out(&server, 5).await;
    adfs_sso(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let m = manager_with_session(&server, dir.path(), &["ans_session=old; Path=/"], None);
    let url = thing_url(&server);
    let url = &url;
    let err = m
        .with_session(Source::Ans, move |site| fetch_thing(site, url))
        .await
        .unwrap_err();
    assert!(matches!(err.root(), SessionError::SignedOut), "{err:?}");
    assert_eq!(err.renewal(), wh_session::Renewal::SilentAnsRelogin);
    assert!(
        err.to_string()
            .ends_with(" (note: a silent Ans re-login ended your Ans session in the browser)"),
        "{err}"
    );
    let reqs = server.received_requests().await.unwrap();
    assert_eq!(
        reqs.iter().filter(|r| r.url.path() == "/api/thing").count(),
        2
    );
}

#[tokio::test]
async fn with_session_without_sso_is_login_required_and_still_saves() {
    let server = MockServer::start().await;
    let base = server.uri();
    ans_signed_out(&server, 5).await;
    Mock::given(method("GET"))
        .and(path("/adfs/ls/"))
        .respond_with(html(fixture("adfs_login.html", &base)))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let m = manager_with_session(&server, dir.path(), &["ans_session=old; Path=/"], None);
    std::fs::remove_file(dir.path().join("session.bin")).unwrap();
    let url = thing_url(&server);
    let url = &url;
    let err = m
        .with_session(Source::Ans, move |site| fetch_thing(site, url))
        .await
        .unwrap_err();
    assert!(matches!(err, SessionError::LoginRequired), "{err:?}");
    assert!(dir.path().join("session.bin").exists());
}

#[tokio::test]
async fn with_session_saves_cookies_when_the_closure_fails() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/thing"))
        .respond_with(html("data".into()).insert_header("set-cookie", "ans_session=new; Path=/"))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let m = manager_with_session(&server, dir.path(), &["ans_session=old; Path=/"], None);
    let url = thing_url(&server);
    let url = &url;
    let err = m
        .with_session(Source::Ans, move |site| async move {
            site.http.get(url).await?;
            Err::<(), _>(SessionError::Config("parse failed".into()))
        })
        .await
        .unwrap_err();
    assert!(matches!(err, SessionError::Config(ref m) if m == "parse failed"));
    assert!(saved_cookies(dir.path()).contains("new"));
}

#[tokio::test]
async fn with_session_refreshes_an_expired_mijn_token() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/tenant/oauth2/v2.0/token"))
        .and(body_string_contains("refresh_token=rt"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "access_token": "AT-NEW", "expires_in": 3600, "scope": "s"
        })))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let m = manager_with_session(&server, dir.path(), &[], Some(expired_token(Some("rt"))));
    let (token, renewal) = m
        .with_session(Source::Mijn, |site| async move {
            Ok(site.mijn_token.map(|t| t.access_token))
        })
        .await
        .unwrap();
    assert_eq!(token.as_deref(), Some("AT-NEW"));
    assert_eq!(renewal, wh_session::Renewal::Silent);
    // the new token is stored
    let data = wh_session::SessionFile::new(dir.path()).load(&KEY).unwrap();
    assert_eq!(data.mijn_token.unwrap().access_token, "AT-NEW");
}

/// `/api/thing` answers with a new Ans session cookie.
async fn thing_sets_new_cookie(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path("/api/thing"))
        .respond_with(html("data".into()).insert_header("set-cookie", "ans_session=new; Path=/"))
        .mount(server)
        .await;
}

#[tokio::test]
async fn with_session_saves_cookies_when_cancelled() {
    let server = MockServer::start().await;
    thing_sets_new_cookie(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let m = manager_with_session(&server, dir.path(), &["ans_session=old; Path=/"], None);
    let url = thing_url(&server);
    let url = &url;
    let call = m.with_session(Source::Ans, move |site| async move {
        site.http.get(url).await?;
        std::future::pending::<Result<(), SessionError>>().await
    });
    let timed_out = tokio::time::timeout(Duration::from_millis(500), call).await;
    assert!(timed_out.is_err(), "the closure never finishes");
    let cookies = saved_cookies(dir.path());
    assert!(
        cookies.contains("new") && !cookies.contains("old"),
        "{cookies}"
    );
}

#[tokio::test]
async fn with_session_saves_a_refreshed_mijn_token_when_cancelled() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/tenant/oauth2/v2.0/token"))
        .and(body_string_contains("refresh_token=rt"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "access_token": "AT-NEW", "expires_in": 3600, "scope": "s"
        })))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let m = manager_with_session(&server, dir.path(), &[], Some(expired_token(Some("rt"))));
    let call = m.with_session(Source::Mijn, |_site| {
        std::future::pending::<Result<(), SessionError>>()
    });
    let timed_out = tokio::time::timeout(Duration::from_millis(500), call).await;
    assert!(timed_out.is_err());
    let data = wh_session::SessionFile::new(dir.path()).load(&KEY).unwrap();
    assert_eq!(data.mijn_token.unwrap().access_token, "AT-NEW");
}

#[tokio::test]
async fn with_session_saves_cookies_when_the_closure_panics() {
    let server = MockServer::start().await;
    thing_sets_new_cookie(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let m = std::sync::Arc::new(manager_with_session(
        &server,
        dir.path(),
        &["ans_session=old; Path=/"],
        None,
    ));
    let url = thing_url(&server);
    let task = tokio::spawn(async move {
        m.with_session(Source::Ans, move |site| {
            let url = url.clone();
            async move {
                site.http.get(&url).await?;
                panic!("closure panics after the request");
                #[allow(unreachable_code)]
                Ok::<(), SessionError>(())
            }
        })
        .await
    });
    assert!(task.await.unwrap_err().is_panic());
    let cookies = saved_cookies(dir.path());
    assert!(
        cookies.contains("new") && !cookies.contains("old"),
        "{cookies}"
    );
}

/// Makes the next save fail: a directory where the session file goes.
fn block_session_file(dir: &std::path::Path) {
    let file = dir.join("session.bin");
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir(&file).unwrap();
}

#[tokio::test]
async fn with_session_returns_the_value_when_saving_fails() {
    let server = MockServer::start().await;
    thing_sets_new_cookie(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let m = manager_with_session(&server, dir.path(), &["ans_session=old; Path=/"], None);
    let url = thing_url(&server);
    let url = &url;
    let d = dir.path();
    let (body, renewal) = m
        .with_session(Source::Ans, move |site| async move {
            let body = fetch_thing(site, url).await?;
            block_session_file(d);
            Ok(body)
        })
        .await
        .unwrap();
    assert_eq!(body, "data");
    assert_eq!(renewal, wh_session::Renewal::None);
}

#[tokio::test]
async fn with_session_returns_the_closure_error_when_saving_fails_too() {
    let server = MockServer::start().await;
    thing_sets_new_cookie(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let m = manager_with_session(&server, dir.path(), &["ans_session=old; Path=/"], None);
    let url = thing_url(&server);
    let url = &url;
    let d = dir.path();
    let err = m
        .with_session(Source::Ans, move |site| async move {
            fetch_thing(site, url).await?;
            block_session_file(d);
            Err::<(), _>(SessionError::Config("parse failed".into()))
        })
        .await
        .unwrap_err();
    assert!(
        matches!(err, SessionError::Config(ref m) if m == "parse failed"),
        "{err:?}"
    );
}

/// How many requests the server got for `p`.
async fn hits(server: &MockServer, p: &str) -> usize {
    let reqs = server.received_requests().await.unwrap();
    reqs.iter().filter(|r| r.url.path() == p).count()
}

#[tokio::test]
async fn with_session_once_renews_but_does_not_repeat_the_closure() {
    let server = MockServer::start().await;
    ans_signed_out(&server, 1).await;
    adfs_sso(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let m = manager_with_session(&server, dir.path(), &["ans_session=old; Path=/"], None);
    let url = thing_url(&server);
    let url = &url;
    let calls = std::sync::atomic::AtomicUsize::new(0);
    let calls = &calls;
    let err = m
        .with_session_once(Source::Ans, move |site| {
            calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            fetch_thing(site, url)
        })
        .await
        .unwrap_err();
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert!(
        matches!(err.root(), SessionError::SessionRenewed),
        "{err:?}"
    );
    assert!(err.to_string().contains("run it again"), "{err}");
    assert_eq!(err.renewal(), wh_session::Renewal::SilentAnsRelogin);
    assert_eq!(hits(&server, "/api/thing").await, 1);
    // renewed, so the next call works without another login
    assert_eq!(hits(&server, "/saml/surf/index").await, 1);
    let (body, renewal) = m
        .with_session_once(Source::Ans, move |site| fetch_thing(site, url))
        .await
        .unwrap();
    assert_eq!(body, "fresh");
    assert_eq!(renewal, wh_session::Renewal::None);
    assert_eq!(hits(&server, "/saml/surf/index").await, 1);
}

#[tokio::test]
async fn with_session_does_not_retry_other_errors() {
    let server = MockServer::start().await;
    thing_sets_new_cookie(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let m = manager_with_session(&server, dir.path(), &["ans_session=old; Path=/"], None);
    let url = thing_url(&server);
    let url = &url;
    let err = m
        .with_session(Source::Ans, move |site| async move {
            site.http.get(url).await?;
            Err::<(), _>(SessionError::Config("parse failed".into()))
        })
        .await
        .unwrap_err();
    assert!(matches!(err, SessionError::Config(_)), "{err:?}");
    assert_eq!(err.renewal(), wh_session::Renewal::None);
    assert!(std::ptr::eq(err.root(), &err));
    assert_eq!(hits(&server, "/api/thing").await, 1);
}

#[tokio::test]
async fn with_session_does_not_renew_twice_after_prepare_renewed() {
    let server = MockServer::start().await;
    ans_signed_out(&server, 5).await;
    adfs_sso(&server).await;
    let dir = tempfile::tempdir().unwrap();
    // no cookie for Ans: prepare logs in silently first
    let m = manager_with_session(&server, dir.path(), &[], None);
    let url = thing_url(&server);
    let url = &url;
    let err = m
        .with_session(Source::Ans, move |site| fetch_thing(site, url))
        .await
        .unwrap_err();
    assert!(matches!(err.root(), SessionError::SignedOut), "{err:?}");
    assert_eq!(err.renewal(), wh_session::Renewal::SilentAnsRelogin);
    assert_eq!(hits(&server, "/saml/surf/index").await, 1);
    assert_eq!(hits(&server, "/api/thing").await, 1);
}

#[tokio::test]
async fn with_session_retries_brightspace_after_a_401() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/thing"))
        .respond_with(ResponseTemplate::new(401))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/thing"))
        .respond_with(html("fresh".into()))
        .with_priority(2)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/d2l/login"))
        .respond_with(redirect("/d2l/home"))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/d2l/home"))
        .respond_with(html("home".into()))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let m = manager_with_session(&server, dir.path(), &["d2lSessionVal=old; Path=/"], None);
    let url = thing_url(&server);
    let url = &url;
    let (body, renewal) = m
        .with_session(Source::Brightspace, move |site| fetch_thing(site, url))
        .await
        .unwrap();
    assert_eq!(body, "fresh");
    assert_eq!(renewal, wh_session::Renewal::Silent);
    assert_eq!(hits(&server, "/d2l/login").await, 1);
    assert_eq!(hits(&server, "/api/thing").await, 2);
}

#[tokio::test]
async fn with_session_refreshes_the_mijn_token_after_a_401() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/graphql"))
        .and(wiremock::matchers::header("authorization", "Bearer AT-OLD"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/graphql"))
        .and(wiremock::matchers::header("authorization", "Bearer AT-NEW"))
        .respond_with(ResponseTemplate::new(200).set_body_string("mijn data"))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/tenant/oauth2/v2.0/token"))
        .and(body_string_contains("refresh_token=rt"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "access_token": "AT-NEW", "expires_in": 3600, "scope": "s"
        })))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    // still valid, so only the 401 makes it refresh
    let token = wh_auth::TokenSet {
        access_token: "AT-OLD".into(),
        refresh_token: Some("rt".into()),
        expires_at: wh_auth::entra::now() + 3600,
        scope: "s".into(),
    };
    let m = manager_with_session(&server, dir.path(), &[], Some(token));
    let url = format!("{}/graphql", server.uri());
    let url = &url;
    let (body, renewal) = m
        .with_session(Source::Mijn, move |site| async move {
            let token = site.mijn_token.expect("mijn token").access_token;
            let resp = site
                .http
                .client()
                .get(url)
                .bearer_auth(token)
                .send()
                .await
                .map_err(|e| SessionError::Config(e.to_string()))?;
            if resp.status().as_u16() == 401 {
                return Err(SessionError::SignedOut);
            }
            resp.text()
                .await
                .map_err(|e| SessionError::Config(e.to_string()))
        })
        .await
        .unwrap();
    assert_eq!(body, "mijn data");
    assert_eq!(renewal, wh_session::Renewal::Silent);
    assert_eq!(hits(&server, "/tenant/oauth2/v2.0/token").await, 1);
    assert_eq!(hits(&server, "/graphql").await, 2);
}

#[tokio::test]
async fn status_saves_cookies_when_cancelled() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/my/results"))
        .respond_with(html("results".into()).insert_header("set-cookie", "ans_session=new; Path=/"))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/d2l/api/lp/1.43/users/whoami"))
        .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_secs(30)))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let m = manager_with_session(&server, dir.path(), &["ans_session=old; Path=/"], None);
    let timed_out = tokio::time::timeout(Duration::from_millis(500), m.status()).await;
    assert!(timed_out.is_err(), "the Brightspace probe never answers");
    let cookies = saved_cookies(dir.path());
    assert!(
        cookies.contains("new") && !cookies.contains("old"),
        "{cookies}"
    );
}

/// A login whose 2FA number is never approved.
async fn mount_unapproved_login(server: &MockServer) {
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
        .respond_with(html(fixture("adfs_mfa_number.html", &base)))
        .mount(server)
        .await;
}

#[tokio::test]
async fn a_running_login_makes_everything_else_fail_fast() {
    let server = MockServer::start().await;
    mount_unapproved_login(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let m = manager(&server, dir.path());
    let rec = Rec::default();
    let opts = AdfsOptions {
        poll_interval: Duration::from_millis(20),
        timeout: Duration::from_secs(4),
        max_code_attempts: 3,
    };
    let second_rec = Rec::default();
    let first = m.login(&rec, &opts);
    let others = async {
        for _ in 0..300 {
            if !rec.0.lock().unwrap().is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(*rec.0.lock().unwrap(), vec!["79".to_string()]);
        let started = std::time::Instant::now();
        let second = m.login(&second_rec, &opts).await;
        let status = m.status().await;
        let ensure = m.ensure(Source::Ans).await;
        let with = m.with_session(Source::Ans, |_site| async { Ok(()) }).await;
        let once = m
            .with_session_once(Source::Ans, |_site| async { Ok(()) })
            .await;
        let logout = m.logout(false).await;
        // the session lock itself is free while the login waits for the 2FA
        let session_lock = wh_session::SessionFile::new(dir.path())
            .lock(Duration::from_millis(100))
            .await;
        let took = started.elapsed();
        (
            second.map(|_| ()),
            status.map(|_| ()),
            ensure,
            with.map(|_| ()),
            once.map(|_| ()),
            logout,
            session_lock.is_ok(),
            took,
        )
    };
    let (first, (second, status, ensure, with, once, logout, session_lock_free, took)) =
        tokio::join!(first, others);
    assert!(
        matches!(
            first,
            Err(SessionError::Auth(wh_auth::AuthError::MfaTimeout(_)))
        ),
        "{first:?}"
    );
    for (what, r) in [
        ("second login", second),
        ("status", status),
        ("ensure", ensure),
        ("with_session", with),
        ("with_session_once", once),
        ("logout", logout),
    ] {
        assert!(
            matches!(r, Err(SessionError::LoginInProgress)),
            "{what}: {r:?}"
        );
    }
    assert!(session_lock_free);
    // one second of grace for the second login, everything else at once
    assert!(took < Duration::from_secs(2), "{took:?}");
    // the second login started no 2FA of its own: no prompt, one single credentials POST
    assert_eq!(*rec.0.lock().unwrap(), vec!["79".to_string()]);
    assert!(second_rec.0.lock().unwrap().is_empty());
    let posts = server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| {
            r.method.as_str() == "POST"
                && r.url.path() == "/adfs/ls/"
                && String::from_utf8_lossy(&r.body).contains("Password")
        })
        .count();
    assert_eq!(posts, 1, "one login, one credentials POST");
    // after the login ended, calls work again
    assert!(!matches!(
        m.ensure(Source::Ans).await,
        Err(SessionError::LoginInProgress)
    ));
}

/// A manager with a known session key (so tests can read the file) and optionally a password.
fn keyed_manager(
    server: &MockServer,
    dir: &std::path::Path,
    password: bool,
) -> SessionManager<MemoryStore> {
    let secrets = MemoryStore::default();
    secrets.set(wh_session::SESSION_KEY, &KEY).unwrap();
    if password {
        secrets.set(&password_key(ACCOUNT), b"pw").unwrap();
    }
    SessionManager::new(
        secrets,
        dir,
        Endpoints::for_base(&server.uri().parse().unwrap()),
        ACCOUNT.into(),
    )
}

fn short_2fa() -> AdfsOptions {
    AdfsOptions {
        poll_interval: Duration::from_millis(20),
        timeout: Duration::from_secs(1),
        max_code_attempts: 3,
    }
}

#[tokio::test]
async fn a_call_that_waited_for_the_session_lock_still_sees_the_login() {
    let server = MockServer::start().await;
    mount_unapproved_login(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let m = keyed_manager(&server, dir.path(), true);
    let held = wh_session::SessionFile::new(dir.path())
        .lock(Duration::from_millis(100))
        .await
        .unwrap();
    let with = m.with_session(Source::Ans, |_site| async { Ok(()) });
    let logout = m.logout(false);
    let (rec, opts) = (Rec::default(), short_2fa());
    let login = m.login(&rec, &opts);
    let release = async {
        // the login has taken login.lock and waits for the session lock by now
        tokio::time::sleep(Duration::from_millis(300)).await;
        drop(held);
    };
    let (with, logout, login, ()) = tokio::join!(with, logout, login, release);
    assert!(
        matches!(with, Err(SessionError::LoginInProgress)),
        "{with:?}"
    );
    assert!(
        matches!(logout, Err(SessionError::LoginInProgress)),
        "{logout:?}"
    );
    assert!(
        matches!(
            login,
            Err(SessionError::Auth(wh_auth::AuthError::MfaTimeout(_)))
        ),
        "{login:?}"
    );
}

#[tokio::test]
async fn a_cancelled_login_still_saves_its_cookies() {
    let server = MockServer::start().await;
    let base = server.uri();
    Mock::given(method("GET"))
        .and(path("/saml/surf/index"))
        .respond_with(redirect("/adfs/ls/?SAMLRequest=REQ"))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/adfs/ls/"))
        .respond_with(html(fixture("adfs_login.html", &base)))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/adfs/ls/"))
        .respond_with(
            html(fixture("adfs_mfa_number.html", &base))
                .insert_header("set-cookie", "MSISAuth=pending; Path=/adfs"),
        )
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let m = keyed_manager(&server, dir.path(), true);
    let rec = Rec::default();
    let opts = AdfsOptions {
        poll_interval: Duration::from_millis(20),
        timeout: Duration::from_secs(10),
        max_code_attempts: 3,
    };
    let cancelled = async {
        let login = m.login(&rec, &opts);
        let seen = async {
            while rec.0.lock().unwrap().is_empty() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        tokio::select! {
            r = login => panic!("login ended: {r:?}"),
            () = seen => {}
        }
    };
    cancelled.await;
    assert!(saved_cookies(dir.path()).contains("MSISAuth"));
    // and the login lock is free again
    m.login(&Rec::default(), &short_2fa()).await.ok();
}

#[tokio::test]
async fn a_login_without_a_password_leaves_the_session_file_alone() {
    let server = MockServer::start().await;
    let dir = tempfile::tempdir().unwrap();
    let data = wh_session::SessionData {
        cookies: String::new(),
        mijn_token: Some(expired_token(Some("rt"))),
        logged_in_at: Some(7),
    };
    wh_session::SessionFile::new(dir.path())
        .save(&KEY, &data)
        .unwrap();
    let m = keyed_manager(&server, dir.path(), false);
    let r = m.login(&Rec::default(), &short_2fa()).await;
    assert!(matches!(r, Err(SessionError::NoPassword)), "{r:?}");
    let loaded = wh_session::SessionFile::new(dir.path()).load(&KEY).unwrap();
    assert_eq!(loaded.logged_in_at, Some(7));
    assert!(loaded.mijn_token.is_some());
}

#[tokio::test]
async fn parallel_calls_in_one_process_queue_instead_of_timing_out() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/thing"))
        .respond_with(html("data".into()))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    // every call takes longer than another call may wait for the lock file
    let m = manager_with_session(&server, dir.path(), &["ans_session=old; Path=/"], None)
        .with_lock_wait(Duration::from_millis(100));
    let url = thing_url(&server);
    let order = Mutex::new(Vec::new());
    let call = |i: usize| {
        let (m, url, order) = (&m, &url, &order);
        async move {
            m.with_session(Source::Ans, move |site| async move {
                order.lock().unwrap().push(i);
                tokio::time::sleep(Duration::from_millis(150)).await;
                fetch_thing(site, url).await
            })
            .await
        }
    };
    let started = std::time::Instant::now();
    let (a, b, c, d, e) = tokio::join!(call(0), call(1), call(2), call(3), call(4));
    let results = [a, b, c, d, e];
    for r in &results {
        assert!(matches!(r, Ok((body, _)) if body == "data"), "{r:?}");
    }
    assert!(started.elapsed() >= Duration::from_millis(750));
    assert_eq!(*order.lock().unwrap(), vec![0, 1, 2, 3, 4]);
}

/// A store that records whether the session key was read while nobody held `session.lock`.
struct LockProbe {
    inner: MemoryStore,
    lock_path: std::path::PathBuf,
    unlocked_key_reads: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

impl SecretStore for LockProbe {
    fn get(&self, key: &str) -> Result<Option<Vec<u8>>, SessionError> {
        if key == wh_session::SESSION_KEY {
            let file = std::fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(&self.lock_path)
                .unwrap();
            if file.try_lock().is_ok() {
                self.unlocked_key_reads
                    .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
        }
        self.inner.get(key)
    }
    fn set(&self, key: &str, value: &[u8]) -> Result<(), SessionError> {
        self.inner.set(key, value)
    }
    fn delete(&self, key: &str) -> Result<(), SessionError> {
        self.inner.delete(key)
    }
}

#[tokio::test]
async fn the_session_key_is_read_under_the_session_lock() {
    let server = MockServer::start().await;
    let dir = tempfile::tempdir().unwrap();
    let inner = MemoryStore::default();
    inner.set(&password_key(ACCOUNT), b"pw").unwrap();
    let unlocked = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let store = LockProbe {
        inner,
        lock_path: dir.path().join("session.lock"),
        unlocked_key_reads: unlocked.clone(),
    };
    let m = SessionManager::new(
        store,
        dir.path(),
        Endpoints::for_base(&server.uri().parse().unwrap()),
        ACCOUNT.into(),
    );
    // first run: no key yet; the site is not mocked, so the logins fail after the key is read
    let _ = m.login(&Rec::default(), &short_2fa()).await;
    let _ = m.ensure(Source::Ans).await;
    let _ = m.status().await;
    assert_eq!(unlocked.load(std::sync::atomic::Ordering::SeqCst), 0);
}

/// A store that records the threads its calls run on.
struct ThreadProbe {
    inner: MemoryStore,
    threads: std::sync::Arc<Mutex<Vec<std::thread::ThreadId>>>,
}

impl ThreadProbe {
    fn record(&self) {
        self.threads
            .lock()
            .unwrap()
            .push(std::thread::current().id());
    }
}

impl SecretStore for ThreadProbe {
    fn get(&self, key: &str) -> Result<Option<Vec<u8>>, SessionError> {
        self.record();
        self.inner.get(key)
    }
    fn set(&self, key: &str, value: &[u8]) -> Result<(), SessionError> {
        self.record();
        self.inner.set(key, value)
    }
    fn delete(&self, key: &str) -> Result<(), SessionError> {
        self.record();
        self.inner.delete(key)
    }
}

/// Keychain backends block (D-Bus, Security framework): the async API runs them off the runtime
/// thread (here the test's own thread, a current-thread runtime).
#[tokio::test]
async fn keychain_calls_run_off_the_runtime_thread() {
    let server = ans_ok_server().await;
    let dir = tempfile::tempdir().unwrap();
    let inner = MemoryStore::default();
    inner.set(&password_key(ACCOUNT), b"pw").unwrap();
    let threads = std::sync::Arc::new(Mutex::new(Vec::new()));
    let m = SessionManager::new(
        ThreadProbe {
            inner,
            threads: threads.clone(),
        },
        dir.path(),
        Endpoints::for_base(&server.uri().parse().unwrap()),
        ACCOUNT.into(),
    );
    let _ = m.login(&Rec::default(), &short_2fa()).await;
    m.ensure(Source::Ans).await.unwrap();
    m.status().await.unwrap();
    m.with_session(Source::Ans, |_site| async { Ok(()) })
        .await
        .unwrap();
    m.logout(true).await.unwrap();
    let me = std::thread::current().id();
    let threads = threads.lock().unwrap();
    // login: password + key; ensure, status, with_session: key; logout: delete
    assert!(threads.len() >= 6, "{threads:?}");
    assert!(threads.iter().all(|t| *t != me), "{threads:?}");
}
