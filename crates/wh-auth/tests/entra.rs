mod common;

use common::*;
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
