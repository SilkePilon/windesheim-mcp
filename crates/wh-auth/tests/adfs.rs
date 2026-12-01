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
    assert_eq!(
        *rec.prompts.lock().unwrap(),
        vec![wh_auth::MfaPrompt::Number("79".into())]
    );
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
    fn on_prompt(&self, _prompt: &wh_auth::MfaPrompt) {}

    async fn ask_code(&self, _instructions: Option<&str>) -> Option<String> {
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

/// Bodies of all POSTs to `/adfs/ls/` that came after the method choice (no `UserName=`).
async fn mfa_post_bodies(server: &MockServer) -> Vec<String> {
    server
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .filter(|r| r.method.as_str() == "POST" && r.url.path() == "/adfs/ls/")
        .map(|r| String::from_utf8(r.body).unwrap())
        .filter(|b| !b.contains("UserName="))
        .collect()
}

async fn mount_number_page_after_choice(server: &MockServer) {
    let base = server.uri();
    mount_password_and_choice(server).await;
    Mock::given(method("POST"))
        .and(path("/adfs/ls/"))
        .and(body_string_contains("AuthMethod=AzureMfaAuthentication"))
        .and(body_string_contains("UserName="))
        .respond_with(html(fixture("adfs_mfa_number.html", &base)))
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path("/surf/consume"))
        .respond_with(html("<p>Welkom</p>".into()))
        .mount(server)
        .await;
}

/// The poll response once the push is approved: `#complete` is `True` and ADFS hands out a new Context.
fn number_page_complete(base: &str) -> String {
    fixture("adfs_mfa_number.html", base)
        .replace(
            r#"id="complete" value="False""#,
            r#"id="complete" value="True""#,
        )
        .replace(r#"value="CTX-REDACTED""#, r#"value="CTX-NEW""#)
}

#[tokio::test]
async fn poll_sends_only_auth_method_and_context() {
    let server = MockServer::start().await;
    let base = server.uri();
    mount_number_page_after_choice(&server).await;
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

    let http = Http::with_empty_jar().unwrap();
    let (c, o, rec) = (creds(), fast(), Recorder::default());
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
    let polls = mfa_post_bodies(&server).await;
    assert_eq!(polls.len(), 3, "{polls:?}");
    for body in &polls {
        assert!(body.contains("AuthMethod=AzureMfaAuthentication"), "{body}");
        assert!(body.contains("Context="), "{body}");
        assert!(!body.contains("complete="), "{body}");
        assert!(!body.contains("__EVENTTARGET"), "{body}");
    }
}

#[tokio::test]
async fn complete_true_submits_the_original_form_with_the_new_context_once() {
    let server = MockServer::start().await;
    let base = server.uri();
    mount_number_page_after_choice(&server).await;
    Mock::given(method("POST"))
        .and(path("/adfs/ls/"))
        .and(body_string_contains("complete=False"))
        .and(body_string_contains("Context=CTX-NEW"))
        .respond_with(html(fixture("autopost_saml.html", &base)))
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/adfs/ls/"))
        .and(body_string_contains("Context=CTX-REDACTED"))
        .respond_with(html(fixture("adfs_mfa_number.html", &base)))
        .up_to_n_times(2)
        .with_priority(2)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/adfs/ls/"))
        .and(body_string_contains("Context=CTX-REDACTED"))
        .respond_with(html(number_page_complete(&base)))
        .with_priority(3)
        .mount(&server)
        .await;

    let http = Http::with_empty_jar().unwrap();
    let (c, o, rec) = (creds(), fast(), Recorder::default());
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
    let bodies = mfa_post_bodies(&server).await;
    // three polls (never `complete=`), then exactly one full-form submit, like the page's
    // `loginForm.submit()`: the original form (complete=False) with only the Context replaced
    assert_eq!(bodies.len(), 4, "{bodies:?}");
    let with_complete: Vec<_> = bodies.iter().filter(|b| b.contains("complete=")).collect();
    assert_eq!(with_complete.len(), 1, "{bodies:?}");
    let submit = &bodies[3];
    assert!(submit.contains("complete=False"), "{submit}");
    assert!(submit.contains("Context=CTX-NEW"), "{submit}");
    assert!(!submit.contains("CTX-REDACTED"), "{submit}");
    assert!(
        submit.contains("AuthMethod=AzureMfaAuthentication"),
        "{submit}"
    );
    assert!(submit.contains("__EVENTTARGET="), "{submit}");
    assert_eq!(rec.numbers(), vec!["79".to_string()]);
}

#[tokio::test]
async fn changed_number_is_announced_again() {
    let server = MockServer::start().await;
    let base = server.uri();
    mount_number_page_after_choice(&server).await;
    Mock::given(method("POST"))
        .and(path("/adfs/ls/"))
        .and(body_string_contains("Context=CTX-REDACTED"))
        .respond_with(html(
            fixture("adfs_mfa_number.html", &base).replace(">79<", ">12<"),
        ))
        .up_to_n_times(1)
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

    let http = Http::with_empty_jar().unwrap();
    let (c, o, rec) = (creds(), fast(), Recorder::default());
    complete(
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
    assert_eq!(rec.numbers(), vec!["79".to_string(), "12".to_string()]);
}

/// The number page with an ADFS error message in `#errorText` (e.g. the push was denied).
fn number_page_with_error(base: &str, msg: &str) -> String {
    let page = fixture("adfs_mfa_number.html", base);
    let tag = r#"<form method="post" id="loginForm" autocomplete="off">"#;
    assert!(page.contains(tag));
    page.replace(tag, &format!(r#"{tag}<span id="errorText">{msg}</span>"#))
}

#[tokio::test]
async fn poll_response_with_error_text_is_mfa_denied() {
    let server = MockServer::start().await;
    let base = server.uri();
    mount_number_page_after_choice(&server).await;
    Mock::given(method("POST"))
        .and(path("/adfs/ls/"))
        .and(body_string_contains("Context=CTX-REDACTED"))
        .respond_with(html(number_page_with_error(&base, "Aanmelding geweigerd.")))
        .with_priority(1)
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
        matches!(err, AuthError::MfaDenied(ref m) if m == "Aanmelding geweigerd."),
        "{err:?}"
    );
    // denied on the first poll: no further polling
    assert_eq!(mfa_post_bodies(&server).await.len(), 1);
}

/// After the approved number page, the completion submit gets `after` back.
async fn completion_answered_with(after: String) -> (AuthError, Vec<String>) {
    let server = MockServer::start().await;
    let base = server.uri();
    mount_number_page_after_choice(&server).await;
    Mock::given(method("POST"))
        .and(path("/adfs/ls/"))
        .and(body_string_contains("Context=CTX-NEW"))
        .respond_with(html(after.replace("__BASE__", &base)))
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/adfs/ls/"))
        .and(body_string_contains("Context=CTX-REDACTED"))
        .respond_with(html(number_page_complete(&base)))
        .with_priority(2)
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
    (err, mfa_post_bodies(&server).await)
}

fn assert_single_completion(err: &AuthError, bodies: &[String]) {
    assert!(
        matches!(err, AuthError::SiteChanged { detail, .. } if detail.contains("again after")),
        "{err:?}"
    );
    let submits = bodies.iter().filter(|b| b.contains("complete=")).count();
    assert_eq!(submits, 1, "{bodies:?}");
}

#[tokio::test]
async fn completion_answered_with_complete_page_again_is_site_changed() {
    let (err, bodies) = completion_answered_with(number_page_complete("__BASE__")).await;
    assert_single_completion(&err, &bodies);
}

#[tokio::test]
async fn completion_answered_with_number_page_again_is_site_changed() {
    let page = fixture("adfs_mfa_number.html", "__BASE__")
        .replace(r#"value="CTX-REDACTED""#, r#"value="CTX-NEW""#);
    let (err, bodies) = completion_answered_with(page).await;
    assert_single_completion(&err, &bodies);
}

#[tokio::test]
async fn unknown_page_is_site_changed_with_a_redacted_dump() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/adfs/ls/"))
        .respond_with(html(
            r#"<form id="somethingNew"><input name="Context" value="SECRET-CTX"></form><p>s1234567</p>"#
                .into(),
        ))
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
    let AuthError::SiteChanged {
        detail,
        dump: Some(d),
        ..
    } = &err
    else {
        panic!("{err:?}")
    };
    assert_eq!(detail, "unrecognised ADFS page");
    assert_eq!(d.url, format!("{}/adfs/ls/", server.uri()));
    assert!(d.html.contains("form#somethingNew"), "{}", d.html);
    assert!(
        d.html.contains("input name=Context value=<10 chars>"),
        "{}",
        d.html
    );
    assert!(!d.html.contains("SECRET-CTX") && !d.html.contains("s1234567"));
    assert!(d.saved_to.is_none());
}

/// Password and method choice, then `mfa_page` after the choice.
async fn mount_after_choice(server: &MockServer, mfa_page: &str) {
    let base = server.uri();
    mount_password_and_choice(server).await;
    Mock::given(method("POST"))
        .and(path("/adfs/ls/"))
        .and(body_string_contains("AuthMethod=AzureMfaAuthentication"))
        .and(body_string_contains("UserName="))
        .respond_with(html(fixture(mfa_page, &base)))
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path("/surf/consume"))
        .respond_with(html("<p>Welkom</p>".into()))
        .mount(server)
        .await;
}

async fn interactive(server: &MockServer, rec: &Recorder) -> Result<wh_http::Page, AuthError> {
    let http = Http::with_empty_jar().unwrap();
    let (c, o) = (creds(), fast());
    let page = start(server, &http).await;
    complete(
        &http,
        page,
        &Mode::Interactive {
            creds: &c,
            handler: rec,
            opts: &o,
        },
    )
    .await
}

/// Polls with `context` stay pending `pending` times, then ADFS answers with the SAML hand-off.
async fn mount_polls(server: &MockServer, page: &str, context: &str, pending: u64) {
    let base = server.uri();
    Mock::given(method("POST"))
        .and(path("/adfs/ls/"))
        .and(body_string_contains(format!("Context={context}")))
        .respond_with(html(fixture(page, &base)))
        .up_to_n_times(pending)
        .with_priority(1)
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path("/adfs/ls/"))
        .and(body_string_contains(format!("Context={context}")))
        .respond_with(html(fixture("autopost_saml.html", &base)))
        .with_priority(2)
        .mount(server)
        .await;
}

#[tokio::test]
async fn plain_push_asks_to_approve_and_polls() {
    let server = MockServer::start().await;
    mount_after_choice(&server, "adfs_mfa_push_plain.html").await;
    mount_polls(&server, "adfs_mfa_push_plain.html", "CTX-PLAIN", 2).await;
    let rec = Recorder::default();
    let page = interactive(&server, &rec).await.unwrap();
    assert_eq!(page.url.path(), "/surf/consume");
    assert_eq!(
        *rec.prompts.lock().unwrap(),
        vec![wh_auth::MfaPrompt::Approve {
            instructions: Some(
                "Open uw Microsoft Authenticator-app en keur de aanmelding goed.".into()
            )
        }]
    );
    let polls = mfa_post_bodies(&server).await;
    assert_eq!(polls.len(), 3, "{polls:?}");
    assert!(polls.iter().all(|b| !b.contains("complete=")), "{polls:?}");
}

#[tokio::test]
async fn phone_call_is_announced_and_polled() {
    let server = MockServer::start().await;
    mount_after_choice(&server, "adfs_mfa_call.html").await;
    mount_polls(&server, "adfs_mfa_call.html", "CTX-CALL", 1).await;
    let rec = Recorder::default();
    interactive(&server, &rec).await.unwrap();
    let prompts = rec.prompts.lock().unwrap().clone();
    assert!(
        matches!(&prompts[..], [wh_auth::MfaPrompt::Call { instructions: Some(t) }] if t.starts_with("We bellen")),
        "{prompts:?}"
    );
}

#[tokio::test]
async fn sms_code_is_posted_with_every_form_field() {
    let server = MockServer::start().await;
    let base = server.uri();
    mount_after_choice(&server, "adfs_mfa_sms.html").await;
    Mock::given(method("POST"))
        .and(path("/adfs/ls/"))
        .and(body_string_contains("VerificationCode=123456"))
        .respond_with(html(fixture("autopost_saml.html", &base)))
        .with_priority(1)
        .mount(&server)
        .await;
    let rec = Recorder::default();
    *rec.codes.lock().unwrap() = vec!["123 456".into()];
    let page = interactive(&server, &rec).await.unwrap();
    assert_eq!(page.url.path(), "/surf/consume");
    assert_eq!(
        *rec.asked.lock().unwrap(),
        vec![Some(
            "We hebben een sms-bericht met een verificatiecode naar uw telefoon gestuurd.".into()
        )]
    );
    let bodies = mfa_post_bodies(&server).await;
    assert_eq!(bodies.len(), 1, "{bodies:?}");
    for field in [
        "AuthMethod=AzureMfaAuthentication",
        "Context=CTX-SMS",
        "complete=False",
        "__EVENTTARGET=",
        "VerificationCode=123456",
    ] {
        assert!(bodies[0].contains(field), "{field} missing: {}", bodies[0]);
    }
}

#[tokio::test]
async fn wrong_code_passes_the_error_to_the_next_code_request() {
    let server = MockServer::start().await;
    let base = server.uri();
    mount_code_page(&server).await;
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
    let rec = Recorder::default();
    *rec.codes.lock().unwrap() = vec!["222222".into(), "111111".into()];
    interactive(&server, &rec).await.unwrap();
    assert_eq!(
        *rec.asked.lock().unwrap(),
        vec![None, Some("De verificatiecode is onjuist.".into())]
    );
}

#[tokio::test]
async fn unregistered_account_is_mfa_not_registered() {
    let server = MockServer::start().await;
    mount_after_choice(&server, "adfs_mfa_not_registered.html").await;
    let err = interactive(&server, &Recorder::default())
        .await
        .unwrap_err();
    assert!(
        matches!(&err, AuthError::MfaNotRegistered(m) if m.contains("niet beschikbaar")),
        "{err:?}"
    );
    assert!(err.to_string().contains("https://aka.ms/mfasetup"), "{err}");
}

#[tokio::test]
async fn other_adfs_error_page_is_reported() {
    let server = MockServer::start().await;
    mount_after_choice(&server, "adfs_error_other.html").await;
    let err = interactive(&server, &Recorder::default())
        .await
        .unwrap_err();
    assert!(
        matches!(&err, AuthError::AdfsError(m) if m.starts_with("Er is een fout opgetreden.")),
        "{err:?}"
    );
}

#[tokio::test]
async fn surf_secure_id_only_choice_is_unsupported() {
    let server = MockServer::start().await;
    let base = server.uri();
    Mock::given(method("GET"))
        .and(path("/adfs/ls/"))
        .respond_with(html(fixture("adfs_login.html", &base)))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/adfs/ls/"))
        .and(body_string_contains("Password=pw"))
        .respond_with(html(fixture("adfs_method_choice_scsa_only.html", &base)))
        .mount(&server)
        .await;
    let err = interactive(&server, &Recorder::default())
        .await
        .unwrap_err();
    assert!(
        matches!(&err, AuthError::UnsupportedSecondFactor { method, .. } if method == "SURFsecureID"),
        "{err:?}"
    );
    // no second factor was requested
    assert!(mfa_post_bodies(&server).await.is_empty());
}

#[tokio::test]
async fn hand_off_to_the_surf_secure_id_gateway_is_unsupported() {
    let server = MockServer::start().await;
    let base = server.uri();
    Mock::given(method("GET"))
        .and(path("/adfs/ls/"))
        .respond_with(html(fixture("surf_sfo_autopost.html", &base)))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/second-factor-only/single-sign-on"))
        .respond_with(html("<p>SURFsecureID</p>".into()))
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
    assert!(
        matches!(&err, AuthError::UnsupportedSecondFactor { method, .. } if method == "SURFsecureID"),
        "{err:?}"
    );
}

#[tokio::test]
async fn return_to_the_method_choice_while_polling_is_mfa_denied() {
    let server = MockServer::start().await;
    mount_number_page_after_choice(&server).await;
    let base = server.uri();
    Mock::given(method("POST"))
        .and(path("/adfs/ls/"))
        .and(body_string_contains("Context=CTX-REDACTED"))
        .respond_with(html(fixture("adfs_method_choice.html", &base)))
        .with_priority(1)
        .mount(&server)
        .await;
    let rec = Recorder::default();
    let err = interactive(&server, &rec).await.unwrap_err();
    assert!(matches!(err, AuthError::MfaDenied(_)), "{err:?}");
    assert_eq!(rec.numbers(), vec!["79".to_string()]);
    // denied after one poll: no new push was started by choosing the method again
    assert_eq!(mfa_post_bodies(&server).await.len(), 1);
}

#[tokio::test]
async fn empty_code_is_never_submitted() {
    let server = MockServer::start().await;
    mount_code_page(&server).await;
    let rec = Recorder::default();
    *rec.codes.lock().unwrap() = vec!["  ".into()];
    let err = interactive(&server, &rec).await.unwrap_err();
    assert!(matches!(err, AuthError::CodeUnavailable), "{err:?}");
    assert!(
        mfa_post_bodies(&server)
            .await
            .iter()
            .all(|b| !b.contains("VerificationCode")),
    );
}

#[tokio::test]
async fn an_error_on_the_login_form_before_the_password_is_a_login_form_error() {
    let server = MockServer::start().await;
    let base = server.uri();
    // ADFS shows its login form with an error before we sent anything (e.g. a locked account)
    Mock::given(method("GET"))
        .and(path("/adfs/ls/"))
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
        matches!(err, AuthError::AdfsError(ref m) if m.contains("Onjuiste")),
        "{err:?}"
    );
    // neither a password nor anything else was posted
    let reqs = server.received_requests().await.unwrap();
    assert!(reqs.iter().all(|r| r.method.as_str() == "GET"), "{reqs:?}");
}
