use wh_http::{Http, HttpError, jar_from_json, jar_to_json};
use wiremock::matchers::{body_string_contains, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn html(body: String) -> ResponseTemplate {
    ResponseTemplate::new(200)
        .insert_header("content-type", "text/html; charset=utf-8")
        .set_body_string(body)
}

#[tokio::test]
async fn follows_saml_autopost_and_keeps_cookies() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/start"))
        .respond_with(html(format!(
            r#"<form method="post" action="{}/acs"><input type="hidden" name="SAMLResponse" value="abc"><input type="hidden" name="RelayState" value="r>1"></form>"#,
            server.uri()
        )))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/acs"))
        .and(body_string_contains("SAMLResponse=abc"))
        .and(body_string_contains("RelayState=r%3E1"))
        .respond_with(html("<p>home</p>".into()).insert_header("set-cookie", "sid=1; Path=/"))
        .mount(&server)
        .await;

    let http = Http::with_empty_jar().unwrap();
    let start = http
        .get(&format!("{}/start", server.uri()).parse().unwrap())
        .await
        .unwrap();
    let page = http.follow_autoposts(start).await.unwrap();
    assert_eq!(page.url.path(), "/acs");
    assert_eq!(page.status, 200);
    assert!(page.body.contains("home"));

    let json = jar_to_json(http.cookies()).unwrap();
    assert!(json.contains("sid"));
    let restored = jar_from_json(&json).unwrap();
    assert!(
        restored
            .lock()
            .unwrap()
            .iter_any()
            .any(|c| c.name() == "sid")
    );
    assert!(
        jar_from_json("")
            .unwrap()
            .lock()
            .unwrap()
            .iter_any()
            .next()
            .is_none()
    );
}

#[tokio::test]
async fn stops_an_autopost_loop() {
    let server = MockServer::start().await;
    let looping = format!(
        r#"<form method="post" action="{}/loop"><input name="SAMLRequest" value="x"></form>"#,
        server.uri()
    );
    Mock::given(path("/loop"))
        .respond_with(html(looping))
        .mount(&server)
        .await;
    let http = Http::with_empty_jar().unwrap();
    let page = http
        .get(&format!("{}/loop", server.uri()).parse().unwrap())
        .await
        .unwrap();
    assert!(matches!(
        http.follow_autoposts(page).await,
        Err(HttpError::TooManyAutoposts)
    ));
}

#[tokio::test]
async fn submits_get_forms_as_query() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/search"))
        .and(wiremock::matchers::query_param("q", "a b"))
        .respond_with(html("found".into()))
        .mount(&server)
        .await;
    let http = Http::with_empty_jar().unwrap();
    let base: url::Url = server.uri().parse().unwrap();
    let form =
        wh_http::parse_forms(r#"<form action="/search"><input name="q" value="a b"></form>"#)
            .remove(0);
    let page = http.submit(&base, &form).await.unwrap();
    assert_eq!(page.body, "found");
}
