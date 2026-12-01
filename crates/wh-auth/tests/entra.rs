mod common;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::*;
use sha2::{Digest, Sha256};
use wh_auth::entra::{authorize, refresh};
use wh_auth::{AuthError, Endpoints, Mode, NoInteraction};
use wh_http::Http;
use wiremock::matchers::{body_string_contains, header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn token_json() -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(serde_json::json!({
        "token_type": "Bearer", "access_token": "AT", "refresh_token": "RT", "expires_in": 3600, "scope": "api://client/scope"
    }))
}

async fn mount_until_login_srf(server: &MockServer) {
    let base = server.uri();
    Mock::given(method("GET"))
        .and(path("/tenant/oauth2/v2.0/authorize"))
        .and(query_param("client_id", "client"))
        .and(query_param("response_mode", "form_post"))
        .and(query_param("code_challenge_method", "S256"))
        .respond_with(redirect("/adfs/ls/?wa=wsignin1.0"))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/adfs/ls/"))
        .respond_with(html(fixture("entra_wsfed.html", &base)))
        .mount(server)
        .await;
}

#[tokio::test]
async fn silent_authorize_passes_interrupts_and_redeems_code() {
    let server = MockServer::start().await;
    let base = server.uri();
    mount_until_login_srf(&server).await;
    Mock::given(method("POST"))
        .and(path("/login.srf"))
        .and(body_string_contains("wresult="))
        .respond_with(html(fixture("entra_cmsi.html", &base)))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/appverify"))
        .and(body_string_contains("ContinueAuth=true"))
        .and(body_string_contains("ctx=CTX1"))
        .and(body_string_contains("flowToken=FT1"))
        .respond_with(html(fixture("entra_kmsi.html", &base)))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/kmsi"))
        .and(body_string_contains("LoginOptions=1"))
        .respond_with(html(fixture("entra_code_formpost.html", &base)))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/tenant/oauth2/v2.0/token"))
        .and(header("origin", base.as_str()))
        .and(body_string_contains("grant_type=authorization_code"))
        .and(body_string_contains("code=CODE123"))
        .and(body_string_contains("code_verifier="))
        .respond_with(token_json())
        .mount(&server)
        .await;

    let ep = Endpoints::for_base(&base.parse().unwrap());
    let http = Http::with_empty_jar().unwrap();
    let tok = authorize(
        &http,
        &ep,
        &ep.mijn,
        "s1234567@student.windesheim.nl",
        &Mode::<NoInteraction>::Silent,
    )
    .await
    .unwrap();
    assert_eq!(tok.access_token, "AT");
    assert_eq!(tok.refresh_token.as_deref(), Some("RT"));
    assert!(tok.valid_for(3000));

    let reqs = server.received_requests().await.unwrap();
    let authorize_req = reqs
        .iter()
        .find(|r| r.url.path() == "/tenant/oauth2/v2.0/authorize")
        .expect("authorize request");
    let challenge = authorize_req
        .url
        .query_pairs()
        .find(|(k, _)| k == "code_challenge")
        .map(|(_, v)| v.into_owned())
        .expect("code_challenge");
    let token_req = reqs
        .iter()
        .find(|r| r.url.path() == "/tenant/oauth2/v2.0/token")
        .expect("token request");
    let verifier = url::form_urlencoded::parse(&token_req.body)
        .find(|(k, _)| k == "code_verifier")
        .map(|(_, v)| v.into_owned())
        .expect("code_verifier");
    assert!(
        verifier.len() >= 43,
        "verifier too short: {}",
        verifier.len()
    );
    let expected = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    assert_eq!(challenge, expected);
}

#[tokio::test]
async fn entra_error_page_is_reported() {
    let server = MockServer::start().await;
    let base = server.uri();
    mount_until_login_srf(&server).await;
    Mock::given(method("POST"))
        .and(path("/login.srf"))
        .respond_with(html(fixture("entra_error.html", &base)))
        .mount(&server)
        .await;
    let ep = Endpoints::for_base(&base.parse().unwrap());
    let http = Http::with_empty_jar().unwrap();
    let err = authorize(&http, &ep, &ep.mijn, "x", &Mode::<NoInteraction>::Silent)
        .await
        .unwrap_err();
    assert!(
        matches!(&err, AuthError::Entra(m) if m.contains("AADSTS90094")),
        "{err:?}"
    );
}

#[tokio::test]
async fn sign_in_page_in_silent_mode_needs_login() {
    let server = MockServer::start().await;
    let base = server.uri();
    Mock::given(method("GET"))
        .and(path("/tenant/oauth2/v2.0/authorize"))
        .respond_with(html(fixture("entra_signin.html", &base)))
        .mount(&server)
        .await;
    let ep = Endpoints::for_base(&base.parse().unwrap());
    let http = Http::with_empty_jar().unwrap();
    let err = authorize(&http, &ep, &ep.mijn, "x", &Mode::<NoInteraction>::Silent)
        .await
        .unwrap_err();
    assert!(matches!(err, AuthError::LoginRequired), "{err:?}");
}

#[tokio::test]
async fn refresh_token_grant() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/tenant/oauth2/v2.0/token"))
        .and(body_string_contains("grant_type=refresh_token"))
        .and(body_string_contains("refresh_token=OLD"))
        .respond_with(token_json())
        .mount(&server)
        .await;
    let ep = Endpoints::for_base(&server.uri().parse().unwrap());
    let http = Http::with_empty_jar().unwrap();
    assert_eq!(
        refresh(&http, &ep, &ep.mijn, "OLD")
            .await
            .unwrap()
            .access_token,
        "AT"
    );
}

#[tokio::test]
async fn token_error_is_reported() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/tenant/oauth2/v2.0/token"))
        .respond_with(ResponseTemplate::new(400).set_body_json(serde_json::json!({
            "error": "invalid_grant", "error_description": "AADSTS700084: refresh token expired"
        })))
        .mount(&server)
        .await;
    let ep = Endpoints::for_base(&server.uri().parse().unwrap());
    let http = Http::with_empty_jar().unwrap();
    let err = refresh(&http, &ep, &ep.mijn, "OLD").await.unwrap_err();
    assert!(
        matches!(&err, AuthError::Token(m) if m.starts_with("invalid_grant")),
        "{err:?}"
    );
}

#[tokio::test]
async fn refresh_keeps_old_refresh_token_when_not_rotated() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/tenant/oauth2/v2.0/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "token_type": "Bearer", "access_token": "AT2", "expires_in": 3600, "scope": "s"
        })))
        .mount(&server)
        .await;
    let ep = Endpoints::for_base(&server.uri().parse().unwrap());
    let http = Http::with_empty_jar().unwrap();
    let tok = refresh(&http, &ep, &ep.mijn, "OLD").await.unwrap();
    assert_eq!(tok.access_token, "AT2");
    assert_eq!(tok.refresh_token.as_deref(), Some("OLD"));
}

fn sas_json(body: serde_json::Value) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(body)
}

/// `/authorize` answers with the Entra 2FA page `page`; ProcessAuth hands out the code.
async fn mount_tfa(server: &MockServer, page: &str) {
    let base = server.uri();
    Mock::given(method("GET"))
        .and(path("/tenant/oauth2/v2.0/authorize"))
        .respond_with(html(page.replace("__BASE__", &base)))
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path("/common/SAS/ProcessAuth"))
        .respond_with(html(fixture("entra_code_formpost.html", &base)))
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path("/tenant/oauth2/v2.0/token"))
        .respond_with(token_json())
        .mount(server)
        .await;
}

async fn begin_ok(server: &MockServer, method_id: &str, entropy: u32) {
    Mock::given(method("POST"))
        .and(path("/common/SAS/BeginAuth"))
        .and(header("canary", "APICAN-TFA"))
        .and(body_string_contains(format!(
            r#""AuthMethodId":"{method_id}""#
        )))
        .and(body_string_contains(r#""Method":"BeginAuth""#))
        .and(body_string_contains(r#""ctx":"CTX-TFA""#))
        .respond_with(sas_json(serde_json::json!({
            "Success": true, "Ctx": "C1", "FlowToken": "F1", "SessionId": "S1", "Entropy": entropy
        })))
        .mount(server)
        .await;
}

async fn interactive_authorize(
    server: &MockServer,
    rec: &Recorder,
) -> Result<wh_auth::TokenSet, AuthError> {
    let ep = Endpoints::for_base(&server.uri().parse().unwrap());
    let http = Http::with_empty_jar().unwrap();
    let (c, o) = (creds(), fast());
    authorize(
        &http,
        &ep,
        &ep.mijn,
        "s1234567@student.windesheim.nl",
        &Mode::Interactive {
            creds: &c,
            handler: rec,
            opts: &o,
        },
    )
    .await
}

fn bodies(reqs: &[wiremock::Request], p: &str) -> Vec<String> {
    reqs.iter()
        .filter(|r| r.url.path() == p)
        .map(|r| String::from_utf8(r.body.clone()).unwrap())
        .collect()
}

#[tokio::test]
async fn entra_push_with_number_polls_end_auth_then_processes() {
    let server = MockServer::start().await;
    mount_tfa(&server, &fixture("entra_tfa_push.html", "")).await;
    begin_ok(&server, "PhoneAppNotification", 79).await;
    Mock::given(method("POST"))
        .and(path("/common/SAS/EndAuth"))
        .respond_with(sas_json(serde_json::json!({
            "Success": false, "Retry": true, "Ctx": "C2", "FlowToken": "F2"
        })))
        .up_to_n_times(2)
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/common/SAS/EndAuth"))
        .respond_with(sas_json(serde_json::json!({
            "Success": true, "Ctx": "C3", "FlowToken": "F3"
        })))
        .with_priority(2)
        .mount(&server)
        .await;

    let rec = Recorder::default();
    let tok = interactive_authorize(&server, &rec).await.unwrap();
    assert_eq!(tok.access_token, "AT");
    assert_eq!(
        *rec.prompts.lock().unwrap(),
        vec![wh_auth::MfaPrompt::Number("79".into())]
    );
    let reqs = server.received_requests().await.unwrap();
    let ends = bodies(&reqs, "/common/SAS/EndAuth");
    assert_eq!(ends.len(), 3, "{ends:?}");
    assert!(ends[0].contains(r#""SessionId":"S1""#) && ends[0].contains(r#""Ctx":"C1""#));
    assert!(ends[2].contains(r#""PollCount":3"#), "{}", ends[2]);
    let process = bodies(&reqs, "/common/SAS/ProcessAuth");
    assert_eq!(process.len(), 1);
    for field in [
        "type=19",
        "request=C3",
        "flowToken=F3",
        "mfaAuthMethod=PhoneAppNotification",
        "canary=CAN-TFA",
    ] {
        assert!(process[0].contains(field), "{field}: {}", process[0]);
    }
    assert!(!process[0].contains("otc="));
}

#[tokio::test]
async fn entra_code_is_asked_again_after_a_wrong_one() {
    let server = MockServer::start().await;
    mount_tfa(&server, &fixture("entra_tfa_otp.html", "")).await;
    begin_ok(&server, "PhoneAppOTP", 0).await;
    Mock::given(method("POST"))
        .and(path("/common/SAS/EndAuth"))
        .and(body_string_contains(r#""AdditionalAuthData":"111111""#))
        .respond_with(sas_json(serde_json::json!({
            "Success": false, "ResultValue": "OathCodeIncorrect"
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/common/SAS/EndAuth"))
        .and(body_string_contains(r#""AdditionalAuthData":"222222""#))
        .respond_with(sas_json(serde_json::json!({
            "Success": true, "Ctx": "C3", "FlowToken": "F3"
        })))
        .mount(&server)
        .await;

    let rec = Recorder::default();
    *rec.codes.lock().unwrap() = vec!["222 222".into(), "111111".into()];
    interactive_authorize(&server, &rec).await.unwrap();
    assert!(rec.prompts.lock().unwrap().is_empty());
    assert_eq!(
        *rec.asked.lock().unwrap(),
        vec![
            Some("Enter the 6-digit code from your authenticator app.".into()),
            Some("OathCodeIncorrect".into())
        ]
    );
    let reqs = server.received_requests().await.unwrap();
    let process = bodies(&reqs, "/common/SAS/ProcessAuth");
    assert!(process[0].contains("otc=222222"), "{}", process[0]);
    assert!(
        process[0].contains("mfaAuthMethod=PhoneAppOTP"),
        "{}",
        process[0]
    );
}

#[tokio::test]
async fn entra_sms_code_names_the_text_message() {
    let server = MockServer::start().await;
    mount_tfa(&server, &fixture("entra_tfa_sms.html", "")).await;
    begin_ok(&server, "OneWaySMS", 0).await;
    Mock::given(method("POST"))
        .and(path("/common/SAS/EndAuth"))
        .and(body_string_contains(r#""AdditionalAuthData":"333333""#))
        .respond_with(sas_json(serde_json::json!({ "Success": true })))
        .mount(&server)
        .await;
    let rec = Recorder::default();
    *rec.codes.lock().unwrap() = vec!["333333".into()];
    interactive_authorize(&server, &rec).await.unwrap();
    assert_eq!(
        *rec.asked.lock().unwrap(),
        vec![Some(
            "Enter the code from the text message Microsoft sent you.".into()
        )]
    );
}

#[tokio::test]
async fn entra_voice_call_is_announced() {
    let server = MockServer::start().await;
    let page =
        fixture("entra_tfa_push.html", "").replace("PhoneAppNotification", "TwoWayVoiceMobile");
    mount_tfa(&server, &page).await;
    begin_ok(&server, "TwoWayVoiceMobile", 0).await;
    Mock::given(method("POST"))
        .and(path("/common/SAS/EndAuth"))
        .respond_with(sas_json(serde_json::json!({ "Success": true })))
        .mount(&server)
        .await;
    let rec = Recorder::default();
    interactive_authorize(&server, &rec).await.unwrap();
    assert_eq!(
        *rec.prompts.lock().unwrap(),
        vec![wh_auth::MfaPrompt::Call { instructions: None }]
    );
}

#[tokio::test]
async fn entra_denied_push_is_mfa_denied() {
    let server = MockServer::start().await;
    mount_tfa(&server, &fixture("entra_tfa_push.html", "")).await;
    begin_ok(&server, "PhoneAppNotification", 79).await;
    Mock::given(method("POST"))
        .and(path("/common/SAS/EndAuth"))
        .respond_with(sas_json(serde_json::json!({
            "Success": false, "Retry": false, "ResultValue": "PhoneAppDenied"
        })))
        .mount(&server)
        .await;
    let err = interactive_authorize(&server, &Recorder::default())
        .await
        .unwrap_err();
    assert!(
        matches!(&err, AuthError::MfaDenied(m) if m == "PhoneAppDenied"),
        "{err:?}"
    );
    let reqs = server.received_requests().await.unwrap();
    assert!(bodies(&reqs, "/common/SAS/ProcessAuth").is_empty());
}

#[tokio::test]
async fn entra_security_key_only_is_unsupported() {
    let server = MockServer::start().await;
    mount_tfa(&server, &fixture("entra_tfa_fido.html", "")).await;
    let err = interactive_authorize(&server, &Recorder::default())
        .await
        .unwrap_err();
    assert!(
        matches!(&err, AuthError::UnsupportedSecondFactor { method, hint } if method == "FidoKey" && hint.contains("mysignins.microsoft.com")),
        "{err:?}"
    );
}

#[tokio::test]
async fn entra_proof_up_is_mfa_not_registered() {
    let server = MockServer::start().await;
    mount_tfa(&server, &fixture("entra_proofup.html", "")).await;
    let err = interactive_authorize(&server, &Recorder::default())
        .await
        .unwrap_err();
    assert!(matches!(err, AuthError::MfaNotRegistered(_)), "{err:?}");
}

#[tokio::test]
async fn entra_2fa_in_silent_mode_needs_login() {
    let server = MockServer::start().await;
    mount_tfa(&server, &fixture("entra_tfa_push.html", "")).await;
    let ep = Endpoints::for_base(&server.uri().parse().unwrap());
    let http = Http::with_empty_jar().unwrap();
    let err = authorize(&http, &ep, &ep.mijn, "x", &Mode::<NoInteraction>::Silent)
        .await
        .unwrap_err();
    assert!(matches!(err, AuthError::LoginRequired), "{err:?}");
    // nothing was started at Microsoft
    let reqs = server.received_requests().await.unwrap();
    assert!(bodies(&reqs, "/common/SAS/BeginAuth").is_empty());
}

#[tokio::test]
async fn a_second_entra_2fa_page_is_site_changed_without_a_second_push() {
    let server = MockServer::start().await;
    let base = server.uri();
    let tfa = fixture("entra_tfa_push.html", "");
    // ProcessAuth answers with the 2FA page again instead of the code
    Mock::given(method("POST"))
        .and(path("/common/SAS/ProcessAuth"))
        .respond_with(html(tfa.replace("__BASE__", &base)))
        .with_priority(1)
        .mount(&server)
        .await;
    mount_tfa(&server, &tfa).await;
    begin_ok(&server, "PhoneAppNotification", 79).await;
    Mock::given(method("POST"))
        .and(path("/common/SAS/EndAuth"))
        .respond_with(sas_json(serde_json::json!({ "Success": true })))
        .mount(&server)
        .await;
    let err = interactive_authorize(&server, &Recorder::default())
        .await
        .unwrap_err();
    assert!(
        matches!(&err, AuthError::SiteChanged { detail, dump, .. } if detail.contains("2FA") && dump.is_some()),
        "{err:?}"
    );
    let reqs = server.received_requests().await.unwrap();
    assert_eq!(bodies(&reqs, "/common/SAS/BeginAuth").len(), 1);
}
