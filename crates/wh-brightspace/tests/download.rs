//! Downloads against wiremock: the file from Brightspace itself, a redirect to another host
//! (fetched without cookies), and every refusal.

mod common;

use common::{COURSE, LE, client, enrolled, forbidden_text, redirect};
use wh_brightspace::{BsError, Item};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn topic() -> Item {
    "topic/202642/1698579".parse().unwrap()
}

fn topic_path() -> String {
    format!("{LE}/{COURSE}/content/topics/1698579/file")
}

/// Like Brightspace's answer for an HTML file topic (live headers of 2026-12-02).
fn html_file(body: &str) -> ResponseTemplate {
    ResponseTemplate::new(200)
        .set_body_raw(body.as_bytes().to_vec(), "text/html")
        .insert_header(
            "content-disposition",
            r#"attachment; filename*=UTF-8''Untitled.html; filename="Untitled.html""#,
        )
}

fn files_in(dir: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map(|d| {
            d.filter_map(Result::ok)
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

#[tokio::test]
async fn a_file_topic_is_saved_under_its_own_name_and_never_overwritten() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(topic_path()))
        .respond_with(html_file("<p>casus</p>"))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("downloads");
    let c = client(&server, dir.path());
    let first = c.download(topic(), &out).await.unwrap().result.unwrap();
    assert_eq!(first.item, "topic/202642/1698579");
    assert_eq!(first.file_name, "Untitled.html");
    assert_eq!(first.size_bytes, 12);
    assert_eq!(first.content_type.as_deref(), Some("text/html"));
    assert_eq!(
        std::fs::read_to_string(&first.path).unwrap(),
        "<p>casus</p>"
    );
    let second = c.download(topic(), &out).await.unwrap().result.unwrap();
    assert_eq!(second.file_name, "Untitled (1).html");
    assert_eq!(files_in(&out), ["Untitled (1).html", "Untitled.html"]);
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests[0].url.query(), Some("stream=false"));
    assert!(requests[0].headers.get("cookie").is_some());
}

#[tokio::test]
async fn a_file_on_another_host_is_fetched_without_brightspaces_cookies() {
    let server = MockServer::start().await;
    let host = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(topic_path()))
        .respond_with(redirect(&format!("{}/blob/verslag.pdf", host.uri())))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/blob/verslag.pdf"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"%PDF".to_vec()))
        .mount(&host)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let d = client(&server, dir.path())
        .download(topic(), dir.path())
        .await
        .unwrap()
        .result
        .unwrap();
    assert_eq!(d.file_name, "verslag.pdf");
    let requests = host.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    assert!(requests[0].headers.get("cookie").is_none());
}

#[tokio::test]
async fn a_redirect_with_user_info_is_refused() {
    let server = MockServer::start().await;
    let target = server.uri().replace("http://", "http://user:pw@");
    Mock::given(method("GET"))
        .and(path(format!(
            "{LE}/{COURSE}/news/600001/attachments/3800001"
        )))
        .respond_with(redirect(&format!("{target}/x.pdf")))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let item: Item = "news/202642/600001/3800001".parse().unwrap();
    let e = client(&server, dir.path())
        .download(item, &dir.path().join("out"))
        .await
        .unwrap()
        .result
        .unwrap_err();
    assert!(
        matches!(&e, BsError::Refused(m) if m.contains("user info") && m.contains("nothing was downloaded")),
        "{e}"
    );
    assert!(files_in(&dir.path().join("out")).is_empty());
}

#[tokio::test]
async fn a_web_page_instead_of_a_file_is_a_changed_site_and_leaves_no_file() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(topic_path()))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            b"<html>Brightspace</html>".to_vec(),
            "text/html; charset=utf-8",
        ))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out");
    let e = client(&server, dir.path())
        .download(topic(), &out)
        .await
        .unwrap()
        .result
        .unwrap_err();
    assert!(
        matches!(
            &e,
            BsError::SiteChanged {
                what: "download",
                ..
            }
        ),
        "{e}"
    );
    assert!(files_in(&out).is_empty());
}

#[tokio::test]
async fn missing_and_forbidden_files() {
    let server = MockServer::start().await;
    enrolled(&server).await;
    Mock::given(method("GET"))
        .and(path(format!(
            "{LE}/{COURSE}/dropbox/folders/179674/attachments/1"
        )))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "{LE}/{COURSE}/dropbox/folders/179674/attachments/2"
        )))
        .respond_with(forbidden_text())
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let c = client(&server, dir.path());
    let e = c
        .download("folder/202642/179674/1".parse().unwrap(), dir.path())
        .await
        .unwrap()
        .result
        .unwrap_err();
    assert!(
        matches!(&e, BsError::NotFound(m) if m == "folder/202642/179674/1"),
        "{e}"
    );
    let e = c
        .download("folder/202642/179674/2".parse().unwrap(), dir.path())
        .await
        .unwrap()
        .result
        .unwrap_err();
    assert!(matches!(&e, BsError::Forbidden(_)), "{e}");
}
