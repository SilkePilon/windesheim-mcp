mod common;

use common::*;
use wh_auth::sites::{login_ans, login_brightspace};
use wh_auth::{AuthError, Endpoints, Mode, NoInteraction};
use wh_http::Http;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer};

async fn mount_sso(server: &MockServer, after_consume: &str) {
    let base = server.uri();
    Mock::given(method("GET"))
        .and(path("/adfs/ls/"))
        .respond_with(html(fixture("autopost_saml.html", &base)))
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path("/surf/consume"))
        .respond_with(redirect(after_consume))
        .mount(server)
        .await;
}

#[tokio::test]
async fn ans_silent_sso() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/saml/surf/index"))
        .respond_with(redirect("/adfs/ls/?SAMLRequest=REQ"))
        .mount(&server)
        .await;
    mount_sso(&server, "/").await;
    Mock::given(method("GET"))
        .and(path("/"))
        .respond_with(html("<p>Ans</p>".into()))
        .mount(&server)
        .await;
    let ep = Endpoints::for_base(&server.uri().parse().unwrap());
    let http = Http::with_empty_jar().unwrap();
    login_ans(&http, &ep, &Mode::<NoInteraction>::Silent)
        .await
        .unwrap();
}

#[tokio::test]
async fn ans_silent_without_sso_needs_login() {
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
    let ep = Endpoints::for_base(&server.uri().parse().unwrap());
    let http = Http::with_empty_jar().unwrap();
    let err = login_ans(&http, &ep, &Mode::<NoInteraction>::Silent)
        .await
        .unwrap_err();
    assert!(matches!(err, AuthError::LoginRequired), "{err:?}");
}

#[tokio::test]
async fn ans_landing_on_sign_in_is_site_changed() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/saml/surf/index"))
        .respond_with(redirect("/adfs/ls/?SAMLRequest=REQ"))
        .mount(&server)
        .await;
    mount_sso(&server, "/users/sign_in").await;
    Mock::given(method("GET"))
        .and(path("/users/sign_in"))
        .respond_with(html("sign in".into()))
        .mount(&server)
        .await;
    let ep = Endpoints::for_base(&server.uri().parse().unwrap());
    let http = Http::with_empty_jar().unwrap();
    let err = login_ans(&http, &ep, &Mode::<NoInteraction>::Silent)
        .await
        .unwrap_err();
    assert!(matches!(err, AuthError::SiteChanged { .. }), "{err:?}");
}

#[tokio::test]
async fn brightspace_silent_sso_runs_login_actions() {
    let server = MockServer::start().await;
    let base = server.uri();
    Mock::given(method("GET"))
        .and(path("/d2l/login"))
        .respond_with(redirect("/adfs/ls/?SAMLRequest=REQ"))
        .mount(&server)
        .await;
    mount_sso(&server, "/d2l/shibbolethSSO/lelogin.d2l").await;
    Mock::given(method("GET"))
        .and(path("/d2l/shibbolethSSO/lelogin.d2l"))
        .respond_with(html(fixture("bs_lelogin.html", &base)))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/d2l/lp/auth/login/ProcessLoginActions.d2l"))
        .respond_with(redirect("/d2l/home"))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/d2l/home"))
        .respond_with(html("home".into()))
        .mount(&server)
        .await;
    let ep = Endpoints::for_base(&server.uri().parse().unwrap());
    let http = Http::with_empty_jar().unwrap();
    login_brightspace(&http, &ep, &Mode::<NoInteraction>::Silent)
        .await
        .unwrap();
}
