//! Downloads against wiremock: streamed to the chosen directory, safe names, no overwrite.

mod common;

use common::{client, redirect};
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
    assert!(std::path::Path::new(&d.path).starts_with(target.path()));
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
