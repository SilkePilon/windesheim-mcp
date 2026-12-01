mod common;

use common::*;
use wh_auth::AuthError;
use wh_auth::adfs::{Mode, NoInteraction, complete};
use wh_http::Http;
use wiremock::matchers::{body_string_contains, method, path};
use wiremock::{Mock, MockServer};

async fn start(server: &MockServer, http: &Http) -> wh_http::Page {
    http.get(
        &format!("{}/adfs/ls/?SAMLRequest=REQ", server.uri())
            .parse()
            .unwrap(),
    )
    .await
    .unwrap()
}

async fn mount_password_and_choice(server: &MockServer) {
    let base = server.uri();
    Mock::given(method("GET"))
        .and(path("/adfs/ls/"))
        .respond_with(html(fixture("adfs_login.html", &base)))
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path("/adfs/ls/"))
        .and(body_string_contains("Password=pw"))
        .and(body_string_contains("AuthMethod=FormsAuthentication"))
        .and(body_string_contains("Kmsi=true"))
        .respond_with(html(fixture("adfs_method_choice.html", &base)))
        .mount(server)
        .await;
}

#[tokio::test]
async fn number_matching_login_polls_until_approved() {
    let server = MockServer::start().await;
    let base = server.uri();
    mount_password_and_choice(&server).await;
    Mock::given(method("POST"))
        .and(path("/adfs/ls/"))
        .and(body_string_contains("AuthMethod=AzureMfaAuthentication"))
        .and(body_string_contains("UserName="))
        .respond_with(html(fixture("adfs_mfa_number.html", &base)))
        .mount(&server)
        .await;
    // two polls still pending, then approved
    Mock::given(method("POST"))
        .and(path("/adfs/ls/"))
        .and(body_string_contains("Context=CTX-REDACTED"))
        .respond_with(html(fixture("adfs_mfa_number.html", &base)))
        .up_to_n_times(2)
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/adfs/ls/"))
        .and(body_string_contains("Context=CTX-REDACTED"))
        .respond_with(html(fixture("autopost_saml.html", &base)))
        .with_priority(2)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/surf/consume"))
        .respond_with(html("<p>Welkom</p>".into()))
        .mount(&server)
        .await;

    let http = Http::with_empty_jar().unwrap();
    let rec = Recorder::default();
    let (c, o) = (creds(), fast());
    let page = complete(
        &http,
        start(&server, &http).await,
        &Mode::Interactive {
            creds: &c,
            handler: &rec,
            opts: &o,
        },
    )
    .await
    .unwrap();
    assert_eq!(page.url.path(), "/surf/consume");
    assert_eq!(*rec.numbers.lock().unwrap(), vec!["79".to_string()]);
}

#[tokio::test]
async fn verification_code_retries_after_wrong_code() {
    let server = MockServer::start().await;
    let base = server.uri();
    mount_password_and_choice(&server).await;
    Mock::given(method("POST"))
        .and(path("/adfs/ls/"))
        .and(body_string_contains("UserName="))
        .and(body_string_contains("AuthMethod=AzureMfaAuthentication"))
        .respond_with(html(fixture("adfs_mfa_code.html", &base)))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(body_string_contains("VerificationCode=111111"))
        .respond_with(html(fixture("adfs_mfa_code_error.html", &base)))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(body_string_contains("VerificationCode=222222"))
        .respond_with(html(fixture("autopost_saml.html", &base)))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/surf/consume"))
        .respond_with(html("ok".into()))
        .mount(&server)
        .await;

    let http = Http::with_empty_jar().unwrap();
    let rec = Recorder::default();
    *rec.codes.lock().unwrap() = vec!["222 222".into(), "111111".into()];
    let (c, o) = (creds(), fast());
    let page = complete(
        &http,
        start(&server, &http).await,
        &Mode::Interactive {
            creds: &c,
            handler: &rec,
            opts: &o,
        },
    )
    .await
    .unwrap();
    assert_eq!(page.body, "ok");
}

#[tokio::test]
async fn wrong_password_is_reported() {
    let server = MockServer::start().await;
    let base = server.uri();
    Mock::given(method("GET"))
        .and(path("/adfs/ls/"))
        .respond_with(html(fixture("adfs_login.html", &base)))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .respond_with(html(fixture("adfs_wrong_password.html", &base)))
        .mount(&server)
        .await;
    let http = Http::with_empty_jar().unwrap();
    let (c, o, rec) = (creds(), fast(), Recorder::default());
    let err = complete(
        &http,
        start(&server, &http).await,
        &Mode::Interactive {
            creds: &c,
            handler: &rec,
            opts: &o,
        },
    )
    .await
    .unwrap_err();
    assert!(
        matches!(err, AuthError::WrongPassword(ref m) if m.starts_with("Onjuiste")),
        "{err:?}"
    );
}

#[tokio::test]
async fn mfa_times_out() {
    let server = MockServer::start().await;
    let base = server.uri();
    Mock::given(method("GET"))
        .and(path("/adfs/ls/"))
        .respond_with(html(fixture("adfs_mfa_number.html", &base)))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .respond_with(html(fixture("adfs_mfa_number.html", &base)))
        .mount(&server)
        .await;
    let http = Http::with_empty_jar().unwrap();
    let rec = Recorder::default();
    let c = creds();
    let mut o = fast();
    o.timeout = std::time::Duration::from_millis(100);
    let err = complete(
        &http,
        start(&server, &http).await,
        &Mode::Interactive {
            creds: &c,
            handler: &rec,
            opts: &o,
        },
    )
    .await
    .unwrap_err();
    assert!(matches!(err, AuthError::MfaTimeout(_)), "{err:?}");
}

#[tokio::test]
async fn silent_mode_needs_an_sso_session() {
    let server = MockServer::start().await;
    let base = server.uri();
    Mock::given(method("GET"))
        .and(path("/adfs/ls/"))
        .respond_with(html(fixture("adfs_login.html", &base)))
        .mount(&server)
        .await;
    let http = Http::with_empty_jar().unwrap();
    let err = complete(
        &http,
        start(&server, &http).await,
        &Mode::<NoInteraction>::Silent,
    )
    .await
    .unwrap_err();
    assert!(matches!(err, AuthError::LoginRequired));
}

#[tokio::test]
async fn silent_mode_follows_sso_handoff() {
    let server = MockServer::start().await;
    let base = server.uri();
    Mock::given(method("GET"))
        .and(path("/adfs/ls/"))
        .respond_with(html(fixture("autopost_saml.html", &base)))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/surf/consume"))
        .respond_with(html("sso".into()))
        .mount(&server)
        .await;
    let http = Http::with_empty_jar().unwrap();
    let page = complete(
        &http,
        start(&server, &http).await,
        &Mode::<NoInteraction>::Silent,
    )
    .await
    .unwrap();
    assert_eq!(page.body, "sso");
}

struct SlowHandler;

impl wh_auth::adfs::MfaHandler for SlowHandler {
    fn on_number(&self, _number: &str) {}

    async fn ask_code(&self) -> Option<String> {
        tokio::time::sleep(std::time::Duration::from_secs(10)).await;
        None
    }
}

async fn mount_code_page(server: &MockServer) {
    let base = server.uri();
    mount_password_and_choice(server).await;
    Mock::given(method("POST"))
        .and(path("/adfs/ls/"))
        .and(body_string_contains("UserName="))
        .and(body_string_contains("AuthMethod=AzureMfaAuthentication"))
        .respond_with(html(fixture("adfs_mfa_code.html", &base)))
        .mount(server)
        .await;
}

#[tokio::test]
async fn code_wait_timeout_is_mfa_timeout() {
    let server = MockServer::start().await;
    mount_code_page(&server).await;
    let http = Http::with_empty_jar().unwrap();
    let c = creds();
    let mut o = fast();
    o.timeout = std::time::Duration::from_millis(200);
    let err = complete(
        &http,
        start(&server, &http).await,
        &Mode::Interactive {
            creds: &c,
            handler: &SlowHandler,
            opts: &o,
        },
    )
    .await
    .unwrap_err();
    assert!(matches!(err, AuthError::MfaTimeout(_)), "{err:?}");
}

#[tokio::test]
async fn missing_code_is_code_unavailable() {
    let server = MockServer::start().await;
    mount_code_page(&server).await;
    let http = Http::with_empty_jar().unwrap();
    let (c, o, rec) = (creds(), fast(), Recorder::default());
    let err = complete(
        &http,
        start(&server, &http).await,
        &Mode::Interactive {
            creds: &c,
            handler: &rec,
            opts: &o,
        },
    )
    .await
    .unwrap_err();
    assert!(matches!(err, AuthError::CodeUnavailable), "{err:?}");
}

#[tokio::test]
async fn error_after_method_choice_is_mfa_denied() {
    let server = MockServer::start().await;
    let base = server.uri();
    mount_password_and_choice(&server).await;
    Mock::given(method("POST"))
        .and(path("/adfs/ls/"))
        .and(body_string_contains("UserName="))
        .and(body_string_contains("AuthMethod=AzureMfaAuthentication"))
        .respond_with(html(fixture("adfs_wrong_password.html", &base)))
        .mount(&server)
        .await;
    let http = Http::with_empty_jar().unwrap();
    let (c, o, rec) = (creds(), fast(), Recorder::default());
    let err = complete(
        &http,
        start(&server, &http).await,
        &Mode::Interactive {
            creds: &c,
            handler: &rec,
            opts: &o,
        },
    )
    .await
    .unwrap_err();
    assert!(matches!(err, AuthError::MfaDenied(_)), "{err:?}");
}

#[tokio::test]
async fn code_attempts_exhausted_is_mfa_denied() {
    let server = MockServer::start().await;
    let base = server.uri();
    mount_code_page(&server).await;
    Mock::given(method("POST"))
        .and(body_string_contains("VerificationCode="))
        .respond_with(html(fixture("adfs_mfa_code_error.html", &base)))
        .with_priority(1)
        .mount(&server)
        .await;
    let http = Http::with_empty_jar().unwrap();
    let (c, o, rec) = (creds(), fast(), Recorder::default());
    *rec.codes.lock().unwrap() = vec!["111111".into(); 4];
    let err = complete(
        &http,
        start(&server, &http).await,
        &Mode::Interactive {
            creds: &c,
            handler: &rec,
            opts: &o,
        },
    )
    .await
    .unwrap_err();
    assert!(
        matches!(err, AuthError::MfaDenied(ref m) if m == "De verificatiecode is onjuist."),
        "{err:?}"
    );
}
