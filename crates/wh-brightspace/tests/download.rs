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

#[tokio::test]
async fn a_redirect_on_brightspace_is_followed_with_the_cookies() {
    let server = MockServer::start().await;
    let real = format!("{LE}/{COURSE}/content/real/verslag.pdf");
    Mock::given(method("GET"))
        .and(path(topic_path()))
        .respond_with(redirect(&real))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(&real))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(b"%PDF".to_vec(), "application/pdf")
                .insert_header(
                    "content-disposition",
                    r#"attachment; filename="verslag.pdf""#,
                ),
        )
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let d = client(&server, dir.path())
        .download(topic(), dir.path())
        .await
        .unwrap()
        .result
        .unwrap();
    assert_eq!(d.file_name, "verslag.pdf");
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 2);
    assert!(requests[1].headers.get("cookie").is_some());
}

#[tokio::test]
async fn at_most_three_redirects_on_brightspace_are_followed() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(topic_path()))
        .respond_with(redirect(&format!("{}{}", server.uri(), topic_path())))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let e = client(&server, dir.path())
        .download(topic(), dir.path())
        .await
        .unwrap()
        .result
        .unwrap_err();
    assert!(
        matches!(&e, BsError::SiteChanged { what: "download", detail, .. } if detail.contains("3 redirects")),
        "{e}"
    );
    // the first request plus three followed redirects
    assert_eq!(server.received_requests().await.unwrap().len(), 4);
}

#[tokio::test]
async fn a_redirect_to_the_login_page_renews_the_session() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(topic_path()))
        .respond_with(redirect("/d2l/login?next=x"))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(topic_path()))
        .respond_with(html_file("<p>casus</p>"))
        .mount(&server)
        .await;
    common::silent_relogin(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let answer = client(&server, dir.path())
        .download(topic(), dir.path())
        .await
        .unwrap();
    assert_eq!(answer.renewal, wh_session::Renewal::Silent);
    assert_eq!(answer.result.unwrap().size_bytes, 12);
}

#[tokio::test]
async fn a_web_page_on_another_host_is_a_changed_site() {
    let server = MockServer::start().await;
    let host = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(topic_path()))
        .respond_with(redirect(&format!("{}/page", host.uri())))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/page"))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(b"<html>login</html>".to_vec(), "text/html"),
        )
        .mount(&host)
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
async fn a_body_that_breaks_off_leaves_no_file() {
    use tokio::io::AsyncWriteExt;
    let server = MockServer::start().await;
    // a file host that promises 100 bytes, sends 10 and closes the connection
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        let mut buf = [0u8; 2048];
        let _ = tokio::io::AsyncReadExt::read(&mut sock, &mut buf).await;
        let _ = sock
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: application/pdf\r\nContent-Length: 100\r\n\r\n0123456789",
            )
            .await;
        let _ = sock.shutdown().await;
    });
    Mock::given(method("GET"))
        .and(path(topic_path()))
        .respond_with(redirect(&format!(
            "http://127.0.0.1:{port}/blob/verslag.pdf"
        )))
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
        matches!(&e, BsError::Io(m) if m.contains("broke off")),
        "{e}"
    );
    assert!(files_in(&out).is_empty(), "{:?}", files_in(&out));
}
