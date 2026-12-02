//! Downloads against wiremock: streamed to the chosen directory, safe names, no overwrite.

mod common;

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::{client, redirect};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use wh_ans::AnsError;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const BODY: &[u8] = b"%PDF-1.7 synthetic test file";

/// `/uploads/30000001/download` redirects to the object store, as on Ans.
async fn file(server: &MockServer, disposition: Option<&str>) {
    Mock::given(method("GET"))
        .and(path("/uploads/30000001/download"))
        .respond_with(redirect(
            "/ans/178-716245-1947974/x/2026-12-01T08%3A14%3A18.123Z/werkstuk-voorbeeld.pdf",
        ))
        .mount(server)
        .await;
    let mut file = ResponseTemplate::new(200)
        .insert_header("content-type", "application/pdf")
        .set_body_bytes(BODY);
    if let Some(d) = disposition {
        file = file.insert_header("content-disposition", d);
    }
    // wiremock matches the path as sent: percent-encoded, like Ans' object keys
    Mock::given(method("GET"))
        .and(path(
            "/ans/178-716245-1947974/x/2026-12-01T08%3A14%3A18.123Z/werkstuk-voorbeeld.pdf",
        ))
        .respond_with(file)
        .mount(server)
        .await;
}

#[tokio::test]
async fn a_file_is_streamed_to_the_directory_with_its_own_name() {
    let server = MockServer::start().await;
    file(
        &server,
        Some(r#"attachment; filename="werkstuk-voorbeeld.pdf"; filename*=UTF-8''werkstuk-voorbeeld.pdf"#),
    )
    .await;
    let state = tempfile::tempdir().unwrap();
    let target = tempfile::tempdir().unwrap();
    let dir = target.path().join("nieuw");
    let c = client(&server, state.path());
    let d = c.download(30000001, &dir).await.unwrap().result.unwrap();
    assert_eq!(d.upload_id, 30000001);
    assert_eq!(d.file_name, "werkstuk-voorbeeld.pdf");
    assert_eq!(d.size_bytes, BODY.len() as u64);
    assert_eq!(d.content_type.as_deref(), Some("application/pdf"));
    // the saved path has symlinks resolved (macOS: /var is /private/var)
    let dir = dunce::canonicalize(&dir).unwrap();
    assert_eq!(d.path, dir.join("werkstuk-voorbeeld.pdf").to_string_lossy());
    assert_eq!(std::fs::read(&d.path).unwrap(), BODY);

    // a second download never overwrites the first
    let again = c.download(30000001, &dir).await.unwrap().result.unwrap();
    assert_eq!(again.file_name, "werkstuk-voorbeeld (1).pdf");
    assert_eq!(std::fs::read(&d.path).unwrap(), BODY);
}

#[tokio::test]
async fn without_a_disposition_the_url_names_the_file_and_unsafe_names_are_cleaned() {
    let server = MockServer::start().await;
    file(&server, None).await;
    let state = tempfile::tempdir().unwrap();
    let c = client(&server, state.path());
    let d = c
        .download(30000001, state.path())
        .await
        .unwrap()
        .result
        .unwrap();
    assert_eq!(d.file_name, "werkstuk-voorbeeld.pdf");

    let server = MockServer::start().await;
    file(
        &server,
        Some("attachment; filename*=UTF-8''..%2F..%2Fevil%3F.sh"),
    )
    .await;
    let c = client(&server, state.path());
    let target = tempfile::tempdir().unwrap();
    let d = c
        .download(30000001, target.path())
        .await
        .unwrap()
        .result
        .unwrap();
    assert_eq!(d.file_name, "evil_.sh");
    assert!(std::path::Path::new(&d.path).starts_with(dunce::canonicalize(target.path()).unwrap()));
}

#[tokio::test]
async fn a_missing_upload_is_not_found_and_creates_nothing() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/uploads/9/download"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    let state = tempfile::tempdir().unwrap();
    let target = tempfile::tempdir().unwrap();
    let err = client(&server, state.path())
        .download(9, target.path())
        .await
        .unwrap()
        .result
        .unwrap_err();
    assert!(matches!(err, AnsError::NotFound(_)), "{err}");
    assert_eq!(std::fs::read_dir(target.path()).unwrap().count(), 0);
}

/// How the raw object-store server treats a download: the body stops after 10 of 1000 bytes
/// and the connection closes, or it stays open without more data.
#[derive(Clone, Copy)]
enum Body {
    Truncated,
    Stalled,
}

/// A raw HTTP server (wiremock cannot stream a body slowly). Every request gets the head of a
/// 1000-byte file and the first 10 bytes of it.
async fn raw_server(body: Body) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                return;
            };
            tokio::spawn(async move {
                let mut seen = Vec::new();
                let mut buf = [0u8; 1024];
                while !seen.windows(4).any(|w| w == b"\r\n\r\n") {
                    match sock.read(&mut buf).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => seen.extend_from_slice(&buf[..n]),
                    }
                }
                let head = "HTTP/1.1 200 OK\r\nContent-Type: application/pdf\r\n\
                            Content-Length: 1000\r\nConnection: close\r\n\r\n";
                let _ = sock.write_all(head.as_bytes()).await;
                let _ = sock.write_all(&[b'x'; 10]).await;
                match body {
                    Body::Truncated => {
                        let _ = sock.shutdown().await;
                    }
                    Body::Stalled => tokio::time::sleep(Duration::from_secs(120)).await,
                }
            });
        }
    });
    addr
}

/// Ans answers the download request with a redirect to the raw server.
async fn ans_redirects_to_raw(server: &MockServer, addr: SocketAddr) {
    Mock::given(method("GET"))
        .and(path("/uploads/30000001/download"))
        .respond_with(redirect(&format!("http://{addr}/file.pdf")))
        .mount(server)
        .await;
}

fn entries(dir: &Path) -> usize {
    std::fs::read_dir(dir).map(|d| d.count()).unwrap_or(0)
}

#[tokio::test]
async fn a_truncated_body_leaves_no_file() {
    let addr = raw_server(Body::Truncated).await;
    let server = MockServer::start().await;
    ans_redirects_to_raw(&server, addr).await;
    let state = tempfile::tempdir().unwrap();
    let target = tempfile::tempdir().unwrap();
    let out = client(&server, state.path())
        .download(30000001, target.path())
        .await;
    assert!(out.ok().and_then(|a| a.result.ok()).is_none());
    assert_eq!(entries(target.path()), 0);
}

#[tokio::test]
async fn a_stalled_stream_ends_after_the_idle_timeout_and_leaves_no_file() {
    let addr = raw_server(Body::Stalled).await;
    let server = MockServer::start().await;
    ans_redirects_to_raw(&server, addr).await;
    let state = tempfile::tempdir().unwrap();
    let target = tempfile::tempdir().unwrap();
    let c = client(&server, state.path()).with_transfer_idle(Duration::from_millis(300));
    let out = tokio::time::timeout(Duration::from_secs(10), c.download(30000001, target.path()))
        .await
        .expect("the stalled download returns, which releases the session lock");
    assert!(out.ok().and_then(|a| a.result.ok()).is_none());
    assert_eq!(entries(target.path()), 0);
}

#[tokio::test]
async fn a_cancelled_download_leaves_no_file() {
    let addr = raw_server(Body::Stalled).await;
    let server = MockServer::start().await;
    ans_redirects_to_raw(&server, addr).await;
    let state = tempfile::tempdir().unwrap();
    let target = tempfile::tempdir().unwrap();
    let c = client(&server, state.path());
    let dir = target.path().to_owned();
    let task = tokio::spawn(async move { c.download(30000001, &dir).await });
    // the partial file exists while the body is still awaited
    let started = Instant::now();
    while entries(target.path()) == 0 {
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "no partial file"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    task.abort();
    let _ = task.await;
    assert_eq!(entries(target.path()), 0);
}

#[tokio::test]
async fn a_relative_directory_gives_an_absolute_path() {
    let server = MockServer::start().await;
    file(&server, None).await;
    let state = tempfile::tempdir().unwrap();
    let c = client(&server, state.path());
    let rel = format!("relative-download-test-{}", std::process::id());
    let d = c
        .download(30000001, Path::new(&rel))
        .await
        .unwrap()
        .result
        .unwrap();
    let got = PathBuf::from(&d.path);
    let ok = got.is_absolute() && got.exists();
    let _ = std::fs::remove_dir_all(&rel);
    assert!(ok, "{}", d.path);
    assert_eq!(got.file_name().unwrap(), "werkstuk-voorbeeld.pdf");
}

#[tokio::test]
async fn a_download_that_gets_no_answer_ends_after_the_idle_timeout() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/uploads/30000001/download"))
        .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_secs(5)))
        .mount(&server)
        .await;
    let state = tempfile::tempdir().unwrap();
    let target = tempfile::tempdir().unwrap();
    let c = client(&server, state.path()).with_transfer_idle(Duration::from_millis(300));
    let started = Instant::now();
    let out = c.download(30000001, target.path()).await.unwrap().result;
    assert!(matches!(out, Err(AnsError::Io(_))), "{out:?}");
    assert!(started.elapsed() < Duration::from_secs(4));
    assert_eq!(entries(target.path()), 0);
}

/// The requests that reached `at`.
async fn requests_to(server: &MockServer, at: &str) -> Vec<wiremock::Request> {
    server
        .received_requests()
        .await
        .unwrap_or_default()
        .into_iter()
        .filter(|r| r.url.path() == at)
        .collect()
}

#[tokio::test]
async fn the_file_host_gets_no_ans_cookie_or_csrf_header() {
    let server = MockServer::start().await;
    file(&server, None).await;
    let state = tempfile::tempdir().unwrap();
    let target = tempfile::tempdir().unwrap();
    client(&server, state.path())
        .download(30000001, target.path())
        .await
        .unwrap()
        .result
        .unwrap();
    // Ans itself gets the session cookie
    let ans = requests_to(&server, "/uploads/30000001/download").await;
    assert!(ans[0].headers.get("cookie").is_some());
    // the object store (here on the same mock host) gets neither cookie nor CSRF token
    let store = requests_to(
        &server,
        "/ans/178-716245-1947974/x/2026-12-01T08%3A14%3A18.123Z/werkstuk-voorbeeld.pdf",
    )
    .await;
    assert_eq!(store.len(), 1);
    assert!(
        store[0].headers.get("cookie").is_none(),
        "{:?}",
        store[0].headers
    );
    assert!(store[0].headers.get("x-csrf-token").is_none());
}

#[tokio::test]
async fn another_call_runs_while_a_download_streams() {
    let addr = raw_server(Body::Stalled).await;
    let server = MockServer::start().await;
    ans_redirects_to_raw(&server, addr).await;
    common::page(
        &server,
        "/universities/178/courses",
        common::fixture("courses.html", &server.uri()),
    )
    .await;
    let state = tempfile::tempdir().unwrap();
    let target = tempfile::tempdir().unwrap();
    let c = client(&server, state.path()).with_transfer_idle(Duration::from_secs(20));
    let downloading = c.clone();
    let dir = target.path().to_owned();
    let task = tokio::spawn(async move { downloading.download(30000001, &dir).await });
    // the download is streaming (its part file exists) ...
    let started = Instant::now();
    while entries(target.path()) == 0 {
        assert!(started.elapsed() < Duration::from_secs(10), "no part file");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // ... and a read of Ans does not wait for it
    let courses = tokio::time::timeout(Duration::from_secs(3), c.courses(None))
        .await
        .expect("courses() waited for the download's session lock")
        .unwrap()
        .result
        .unwrap();
    assert!(!courses.is_empty());
    assert!(!task.is_finished());
    task.abort();
    let _ = task.await;
    assert_eq!(entries(target.path()), 0);
}

#[tokio::test]
async fn a_redirect_with_user_info_or_another_scheme_is_refused() {
    for location in [
        "http://user:secret@127.0.0.1:9/file.pdf".to_owned(),
        "ftp://127.0.0.1/file.pdf".to_owned(),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/uploads/30000001/download"))
            .respond_with(redirect(&location))
            .mount(&server)
            .await;
        let state = tempfile::tempdir().unwrap();
        let target = tempfile::tempdir().unwrap();
        let answer = client(&server, state.path())
            .download(30000001, target.path())
            .await
            .unwrap();
        let err = answer.result.unwrap_err();
        assert!(matches!(err, AnsError::Refused(_)), "{location}: {err}");
        assert!(!err.to_string().contains("secret"), "{err}");
        assert_eq!(entries(target.path()), 0);
    }
}

#[tokio::test]
async fn an_html_page_from_ans_is_site_changed_not_a_file() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/uploads/30000001/download"))
        // `set_body_raw`: wiremock's `set_body_string` would make it text/plain
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            "<html><body>Er ging iets mis</body></html>",
            "text/html; charset=utf-8",
        ))
        .mount(&server)
        .await;
    let state = tempfile::tempdir().unwrap();
    let target = tempfile::tempdir().unwrap();
    let err = client(&server, state.path())
        .download(30000001, target.path())
        .await
        .unwrap()
        .result
        .unwrap_err();
    assert!(matches!(err, AnsError::SiteChanged { .. }), "{err}");
    assert_eq!(entries(target.path()), 0);
}

#[tokio::test]
async fn a_download_after_ans_ended_the_session_relogs_in_silently() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/uploads/30000001/download"))
        .respond_with(redirect("/users/sign_in"))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    file(&server, None).await;
    common::silent_relogin(&server).await;
    let state = tempfile::tempdir().unwrap();
    let target = tempfile::tempdir().unwrap();
    let answer = client(&server, state.path())
        .download(30000001, target.path())
        .await
        .unwrap();
    assert_eq!(answer.renewal, wh_session::Renewal::SilentAnsRelogin);
    assert_eq!(answer.result.unwrap().size_bytes, BODY.len() as u64);
}
