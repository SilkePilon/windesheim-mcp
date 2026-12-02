//! Upload and submit against wiremock only. No automated test ever sends a write request to Ans
//! itself (the endpoints below are the mock server's).

mod common;

use common::{client, fixture, hits, redirect, silent_relogin};
use wh_ans::AnsError;
use wh_session::SessionError;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const UPLOADS: &str = "/universities/178/courses/716245/assignments/1947976/uploads";
const OBJECT: &str = "/ans/178-716245-1947976/00000000-0000-4000-8000-000000000001/";
const READY: &str = "/universities/178/courses/716245/assignments/1947976/results/10000002/ready";

/// The routing link of DP19 leads to its uploads page, which shows `first` `times` times, then
/// `after`.
async fn uploads_page(server: &MockServer, first: String, times: u64, after: String) {
    Mock::given(method("GET"))
        .and(path("/routing/assignments/1947976"))
        .respond_with(redirect(UPLOADS))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path(UPLOADS))
        .respond_with(common::html(first))
        .up_to_n_times(times)
        .with_priority(1)
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path(UPLOADS))
        .respond_with(common::html(after))
        .with_priority(2)
        .mount(server)
        .await;
}

/// `uploads_ready.html` listing `name` as its uploaded file.
fn ready_with(base: &str, name: &str) -> String {
    fixture("uploads_ready.html", base).replace("concept-versie.pdf", name)
}

/// `uploads_ready.html` after submitting: the submit form replaced by Ans' "Ingeleverd" button.
fn submitted(base: &str) -> String {
    let page = fixture("uploads_ready.html", base);
    let start = page.find(r#"<form class="mt-3" method="post""#).unwrap();
    let end = start + page[start..].find("</form>").unwrap() + "</form>".len();
    format!(
        "{}<button type=\"button\" class=\"button-secondary mt-3\" disabled>Ingeleverd</button>{}",
        &page[..start],
        &page[end..]
    )
}

async fn mount_store_and_ans(server: &MockServer) {
    Mock::given(method("POST"))
        .and(path(OBJECT))
        .respond_with(ResponseTemplate::new(201))
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path("/uploads"))
        .and(header("x-csrf-token", "CSRF-META-TOKEN"))
        .and(header("x-requested-with", "XMLHttpRequest"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/javascript")
                .set_body_string("/* turbo */"),
        )
        .mount(server)
        .await;
}

fn local_file(dir: &std::path::Path, name: &str, body: &[u8]) -> std::path::PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, body).unwrap();
    p
}

async fn requests(server: &MockServer, m: &str, at: &str) -> Vec<Request> {
    server
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .filter(|r| r.method.as_str() == m && r.url.path() == at)
        .collect()
}

#[tokio::test]
async fn an_upload_goes_to_the_object_store_and_is_announced_to_ans() {
    let server = MockServer::start().await;
    let base = server.uri();
    // the preview and the upload see the empty page; the check afterwards sees the file
    uploads_page(
        &server,
        fixture("uploads_open.html", &base),
        2,
        ready_with(&base, "verslag.pdf"),
    )
    .await;
    mount_store_and_ans(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let file = local_file(dir.path(), "verslag.pdf", b"%PDF synthetic");
    let c = client(&server, dir.path());

    let plan = c.plan_upload(1947976, &file).await.unwrap().result.unwrap();
    assert_eq!(
        plan.title,
        "Zwolle - Infrastructuur - DP19 - Simulatie Packet Tracer"
    );
    assert_eq!(
        plan.course.as_deref(),
        Some("TN ICT Propedeuse BC1 september 26/27")
    );
    assert_eq!(plan.file_name, "verslag.pdf");
    assert_eq!(plan.size_bytes, 14);
    assert!(plan.existing.is_empty());
    // the preview sent nothing
    assert!(
        server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .all(|r| r.method.as_str() == "GET")
    );

    let done = c.upload(&plan).await.unwrap().result.unwrap();
    assert_eq!(done.upload.upload_id, 30000002);
    assert_eq!(done.upload.name, "verslag.pdf");

    let store = requests(&server, "POST", OBJECT).await;
    assert_eq!(store.len(), 1);
    let body = String::from_utf8_lossy(&store[0].body).into_owned();
    // the form's hidden fields in order, then the file
    let order: Vec<usize> = [
        "name=\"redirect\"",
        "name=\"max_file_size\"",
        "name=\"max_file_count\"",
        "name=\"expires\"",
        "name=\"bucket\"",
        "name=\"signature\"\r\n\r\nSIGNATURE-REDACTED",
        "name=\"file\"; filename=\"20",
    ]
    .iter()
    .map(|needle| {
        body.find(needle)
            .unwrap_or_else(|| panic!("{needle} missing in {body}"))
    })
    .collect();
    assert!(order.windows(2).all(|w| w[0] < w[1]), "{order:?}");
    assert!(
        body.contains("Z/verslag.pdf\"\r\nContent-Type: application/pdf\r\n\r\n%PDF synthetic"),
        "{body}"
    );

    let notice = requests(&server, "POST", "/uploads").await;
    assert_eq!(notice.len(), 1);
    let form: Vec<(String, String)> = url::form_urlencoded::parse(&notice[0].body)
        .into_owned()
        .collect();
    let value = |k: &str| {
        form.iter()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.as_str())
            .unwrap_or_else(|| panic!("{k}: {form:?}"))
    };
    assert_eq!(value("upload[assignment_id]"), "1947976");
    assert_eq!(value("upload[result_id]"), "10000002");
    assert_eq!(value("upload[type]"), "StudentUpload");
    assert_eq!(value("upload[bucket]"), "ans");
    assert_eq!(value("upload[file_name]"), "verslag.pdf");
    assert_eq!(value("upload[file_size]"), "14");
    assert_eq!(value("upload[file_content_type]"), "application/pdf");
    let key = value("upload[key]");
    assert!(
        key.starts_with("178-716245-1947976/00000000-0000-4000-8000-000000000001/20")
            && key.ends_with("Z/verslag.pdf"),
        "{key}"
    );
    assert_eq!(value("uuid").len(), 36);
    let mut names: Vec<&str> = form.iter().map(|(k, _)| k.as_str()).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "upload[assignment_id]",
            "upload[bucket]",
            "upload[file_name]",
            "upload[file_size]",
            "upload[file_content_type]",
            "upload[key]",
            "upload[result_id]",
            "upload[type]",
            "uuid",
        ]
        .iter()
        .copied()
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>()
    );
    let accept = notice[0].headers.get("accept").unwrap().to_str().unwrap();
    assert!(
        accept.starts_with("text/javascript, application/javascript")
            && accept.ends_with("*/*; q=0.01"),
        "{accept}"
    );
    // the object store first, then Ans
    let all = server.received_requests().await.unwrap();
    let pos = |p: &str| {
        all.iter()
            .position(|r| r.method.as_str() == "POST" && r.url.path() == p)
            .unwrap()
    };
    assert!(pos(OBJECT) < pos("/uploads"));
}

#[tokio::test]
async fn previews_refuse_what_ans_would_refuse_and_send_nothing() {
    let server = MockServer::start().await;
    let base = server.uri();
    Mock::given(method("GET"))
        .and(path("/routing/assignments/1947974"))
        .respond_with(redirect(
            "/universities/178/courses/716245/assignments/1947974/uploads",
        ))
        .mount(&server)
        .await;
    common::page(
        &server,
        "/universities/178/courses/716245/assignments/1947974/uploads",
        fixture("uploads_submitted.html", &base),
    )
    .await;
    uploads_page(
        &server,
        fixture("uploads_open.html", &base),
        1,
        fixture("uploads_open.html", &base),
    )
    .await;
    let dir = tempfile::tempdir().unwrap();
    let c = client(&server, dir.path());
    let pdf = local_file(dir.path(), "a.pdf", b"x");
    let exe = local_file(dir.path(), "tool.EXE", b"x");

    let err = c
        .plan_upload(1947974, &pdf)
        .await
        .unwrap()
        .result
        .unwrap_err();
    assert!(
        matches!(err, AnsError::Refused(ref m) if m.contains("already submitted")),
        "{err}"
    );
    let err = c
        .plan_upload(1947976, &exe)
        .await
        .unwrap()
        .result
        .unwrap_err();
    assert!(
        matches!(err, AnsError::Refused(ref m) if m.contains(".exe")),
        "{err}"
    );
    let err = c
        .plan_upload(1947976, &dir.path().join("missing.pdf"))
        .await
        .unwrap()
        .result
        .unwrap_err();
    assert!(
        matches!(err, AnsError::Refused(ref m) if m.contains("missing.pdf")),
        "{err}"
    );
    let err = c.plan_submit(1947976).await.unwrap().result.unwrap_err();
    assert!(
        matches!(err, AnsError::Refused(ref m) if m.contains("no uploaded file")),
        "{err}"
    );
    let err = c.plan_submit(1947974).await.unwrap().result.unwrap_err();
    assert!(
        matches!(err, AnsError::Refused(ref m) if m.contains("already submitted")),
        "{err}"
    );
    assert!(
        server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .all(|r| r.method.as_str() == "GET")
    );
}

#[tokio::test]
async fn a_file_changed_after_the_preview_is_not_uploaded() {
    let server = MockServer::start().await;
    let base = server.uri();
    uploads_page(
        &server,
        fixture("uploads_open.html", &base),
        1,
        fixture("uploads_open.html", &base),
    )
    .await;
    mount_store_and_ans(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let file = local_file(dir.path(), "verslag.pdf", b"first");
    let c = client(&server, dir.path());
    let plan = c.plan_upload(1947976, &file).await.unwrap().result.unwrap();
    std::fs::write(&file, b"second version").unwrap();
    let err = c.upload(&plan).await.unwrap().result.unwrap_err();
    assert!(
        matches!(err, AnsError::Refused(ref m) if m.contains("changed")),
        "{err}"
    );
    assert_eq!(requests(&server, "POST", OBJECT).await.len(), 0);
}

#[tokio::test]
async fn an_upload_ans_does_not_list_is_unconfirmed() {
    let server = MockServer::start().await;
    let base = server.uri();
    uploads_page(
        &server,
        fixture("uploads_open.html", &base),
        1,
        fixture("uploads_open.html", &base),
    )
    .await;
    mount_store_and_ans(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let file = local_file(dir.path(), "verslag.pdf", b"x");
    let c = client(&server, dir.path());
    let plan = c.plan_upload(1947976, &file).await.unwrap().result.unwrap();
    let err = c.upload(&plan).await.unwrap().result.unwrap_err();
    assert!(matches!(err, AnsError::Unconfirmed(_)), "{err}");
}

#[tokio::test]
async fn an_object_store_error_stops_before_ans_is_told() {
    let server = MockServer::start().await;
    let base = server.uri();
    uploads_page(
        &server,
        fixture("uploads_open.html", &base),
        1,
        fixture("uploads_open.html", &base),
    )
    .await;
    Mock::given(method("POST"))
        .and(path(OBJECT))
        .respond_with(ResponseTemplate::new(401).set_body_string("FormPost: Invalid Signature"))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let file = local_file(dir.path(), "verslag.pdf", b"x");
    let c = client(&server, dir.path());
    let plan = c.plan_upload(1947976, &file).await.unwrap().result.unwrap();
    let err = c.upload(&plan).await.unwrap().result.unwrap_err();
    let AnsError::Refused(ref m) = err else {
        panic!("{err}")
    };
    assert!(m.contains("401") && m.contains("Invalid Signature"), "{m}");
    assert!(
        m.contains("nothing was registered") && m.contains("safe"),
        "{m}"
    );
    assert_eq!(requests(&server, "POST", "/uploads").await.len(), 0);
}

#[tokio::test]
async fn a_write_after_ans_ended_the_session_is_not_repeated() {
    let server = MockServer::start().await;
    let base = server.uri();
    // the preview works; then the student logs in to Ans in the browser
    Mock::given(method("GET"))
        .and(path("/routing/assignments/1947976"))
        .respond_with(redirect("/users/sign_in?reason=session_limited"))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    uploads_page(
        &server,
        fixture("uploads_ready.html", &base),
        1,
        fixture("uploads_ready.html", &base),
    )
    .await;
    silent_relogin(&server).await;
    Mock::given(method("POST"))
        .and(path(READY))
        .respond_with(redirect(UPLOADS))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let c = client(&server, dir.path());
    let plan = wh_ans::SubmitPlan {
        assignment_id: 1947976,
        title: "Zwolle - Infrastructuur - DP19 - Simulatie Packet Tracer".into(),
        course: None,
        uploads: vec![wh_ans::Upload {
            upload_id: 30000002,
            name: "concept-versie.pdf".into(),
            uploaded_at: None,
        }],
    };
    let err = c.submit(&plan).await.unwrap_err();
    assert!(
        matches!(err.root(), SessionError::SessionRenewed),
        "{err:?}"
    );
    assert_eq!(err.renewal(), wh_session::Renewal::SilentAnsRelogin);
    assert_eq!(hits(&server, "/saml/surf/index").await, 1);
    assert_eq!(requests(&server, "POST", READY).await.len(), 0);
}

#[tokio::test]
async fn submit_posts_the_ready_form_and_checks_the_result() {
    let server = MockServer::start().await;
    let base = server.uri();
    let ready = fixture("uploads_ready.html", &base);
    Mock::given(method("GET"))
        .and(path("/routing/assignments/1947976"))
        .respond_with(redirect(UPLOADS))
        .mount(&server)
        .await;
    // the page shows the file until the submit, then "Ingeleverd"
    Mock::given(method("GET"))
        .and(path(UPLOADS))
        .respond_with(common::html(ready))
        .up_to_n_times(2)
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(UPLOADS))
        .respond_with(common::html(submitted(&base)))
        .with_priority(2)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(READY))
        .respond_with(redirect(UPLOADS))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let c = client(&server, dir.path());
    let plan = c.plan_submit(1947976).await.unwrap().result.unwrap();
    assert_eq!(plan.uploads.len(), 1);
    assert_eq!(plan.uploads[0].name, "concept-versie.pdf");
    let done = c.submit(&plan).await.unwrap().result.unwrap();
    assert_eq!(done.assignment_id, 1947976);
    assert_eq!(done.uploads.len(), 1);
    let posts = requests(&server, "POST", READY).await;
    assert_eq!(posts.len(), 1);
    assert_eq!(
        String::from_utf8_lossy(&posts[0].body),
        "authenticity_token=READY-FORM-TOKEN"
    );
}

#[tokio::test]
async fn submit_refuses_when_the_files_changed_and_reports_an_unconfirmed_submit() {
    let server = MockServer::start().await;
    let base = server.uri();
    // the preview sees concept-versie.pdf; by the submit another file has replaced it
    uploads_page(
        &server,
        fixture("uploads_ready.html", &base),
        1,
        ready_with(&base, "ander.pdf").replace("30000002", "30000003"),
    )
    .await;
    Mock::given(method("POST"))
        .and(path(READY))
        .respond_with(redirect(UPLOADS))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let c = client(&server, dir.path());
    let plan = c.plan_submit(1947976).await.unwrap().result.unwrap();
    let err = c.submit(&plan).await.unwrap().result.unwrap_err();
    assert!(
        matches!(err, AnsError::Refused(ref m) if m.contains("changed")),
        "{err}"
    );
    assert_eq!(requests(&server, "POST", READY).await.len(), 0);

    // the same files, but Ans still shows the submit button afterwards
    let server = MockServer::start().await;
    let base = server.uri();
    let page = fixture("uploads_ready.html", &base);
    uploads_page(&server, page.clone(), 1, page).await;
    Mock::given(method("POST"))
        .and(path(READY))
        .respond_with(redirect(UPLOADS))
        .mount(&server)
        .await;
    let c = client(&server, dir.path());
    let plan = c.plan_submit(1947976).await.unwrap().result.unwrap();
    let err = c.submit(&plan).await.unwrap().result.unwrap_err();
    assert!(matches!(err, AnsError::Unconfirmed(_)), "{err}");
}

/// The preview and the upload's own read see `ok_reads` normal pages; later reads are signed out.
async fn signed_out_after(server: &MockServer, ok_reads: u64, page: String) {
    Mock::given(method("GET"))
        .and(path("/routing/assignments/1947976"))
        .respond_with(redirect(UPLOADS))
        .up_to_n_times(ok_reads)
        .with_priority(1)
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/routing/assignments/1947976"))
        .respond_with(redirect("/users/sign_in"))
        .with_priority(2)
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path(UPLOADS))
        .respond_with(common::html(page))
        .mount(server)
        .await;
}

fn unconfirmed(err: AnsError) -> String {
    match err {
        AnsError::Unconfirmed(m) => m,
        other => panic!("not Unconfirmed: {other}"),
    }
}

#[tokio::test]
async fn a_sign_out_while_checking_an_upload_is_unconfirmed_not_run_it_again() {
    let server = MockServer::start().await;
    signed_out_after(&server, 2, fixture("uploads_open.html", &server.uri())).await;
    mount_store_and_ans(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let file = local_file(dir.path(), "verslag.pdf", b"x");
    let c = client(&server, dir.path());
    let plan = c.plan_upload(1947976, &file).await.unwrap().result.unwrap();
    let err = c.upload(&plan).await.unwrap().result.unwrap_err();
    let m = unconfirmed(err);
    assert!(
        m.contains("object store") && m.contains("ans_result"),
        "{m}"
    );
    assert_eq!(requests(&server, "POST", OBJECT).await.len(), 1);
    assert_eq!(requests(&server, "POST", "/uploads").await.len(), 1);
}

#[tokio::test]
async fn ans_failing_after_the_object_store_is_unconfirmed() {
    for (name, response) in [
        ("500", ResponseTemplate::new(500)),
        (
            "stall",
            ResponseTemplate::new(200).set_delay(std::time::Duration::from_secs(3)),
        ),
    ] {
        let server = MockServer::start().await;
        let base = server.uri();
        uploads_page(
            &server,
            fixture("uploads_open.html", &base),
            2,
            fixture("uploads_open.html", &base),
        )
        .await;
        Mock::given(method("POST"))
            .and(path(OBJECT))
            .respond_with(ResponseTemplate::new(201))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/uploads"))
            .respond_with(response)
            .mount(&server)
            .await;
        let dir = tempfile::tempdir().unwrap();
        let file = local_file(dir.path(), "verslag.pdf", b"x");
        let c =
            client(&server, dir.path()).with_transfer_idle(std::time::Duration::from_millis(300));
        let plan = c.plan_upload(1947976, &file).await.unwrap().result.unwrap();
        let err = c.upload(&plan).await.unwrap().result.unwrap_err();
        let m = unconfirmed(err);
        assert!(
            m.contains("may or may not have registered") && m.contains("ans_result"),
            "{name}: {m}"
        );
    }
}

#[tokio::test]
async fn a_stalled_object_store_is_cut_off_and_nothing_is_announced() {
    let server = MockServer::start().await;
    let base = server.uri();
    uploads_page(
        &server,
        fixture("uploads_open.html", &base),
        2,
        fixture("uploads_open.html", &base),
    )
    .await;
    Mock::given(method("POST"))
        .and(path(OBJECT))
        .respond_with(ResponseTemplate::new(201).set_delay(std::time::Duration::from_secs(5)))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let file = local_file(dir.path(), "verslag.pdf", b"x");
    let c = client(&server, dir.path()).with_transfer_idle(std::time::Duration::from_millis(300));
    let plan = c.plan_upload(1947976, &file).await.unwrap().result.unwrap();
    let started = std::time::Instant::now();
    let err = c.upload(&plan).await.unwrap().result.unwrap_err();
    assert!(started.elapsed() < std::time::Duration::from_secs(4));
    // nothing reached Ans: trying again is safe, so this is a refusal, not "unconfirmed"
    let AnsError::Refused(m) = err else {
        panic!("not Refused: {err}")
    };
    assert!(
        m.contains("nothing was registered") && m.contains("safe"),
        "{m}"
    );
    assert_eq!(requests(&server, "POST", "/uploads").await.len(), 0);
}

#[tokio::test]
async fn a_sign_out_while_checking_a_submit_is_unconfirmed() {
    let server = MockServer::start().await;
    signed_out_after(&server, 2, fixture("uploads_ready.html", &server.uri())).await;
    Mock::given(method("POST"))
        .and(path(READY))
        .respond_with(redirect(UPLOADS))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let c = client(&server, dir.path());
    let plan = c.plan_submit(1947976).await.unwrap().result.unwrap();
    let err = c.submit(&plan).await.unwrap().result.unwrap_err();
    let m = unconfirmed(err);
    assert!(
        m.contains("submit request may have been sent") && m.contains("ans_result"),
        "{m}"
    );
    assert_eq!(requests(&server, "POST", READY).await.len(), 1);
}

#[tokio::test]
async fn more_refusals_before_anything_is_sent() {
    let server = MockServer::start().await;
    let base = server.uri();
    let dir = tempfile::tempdir().unwrap();
    let file = local_file(dir.path(), "a.pdf", b"x");

    // size limit
    let small = fixture("uploads_open.html", &base)
        .replace(r#"data-js-size-limit="1024""#, r#"data-js-size-limit="0""#);
    uploads_page(&server, small.clone(), 1, small).await;
    let c = client(&server, dir.path());
    let err = c
        .plan_upload(1947976, &file)
        .await
        .unwrap()
        .result
        .unwrap_err();
    assert!(
        matches!(err, AnsError::Refused(ref m) if m.contains("at most 0 MiB")),
        "{err}"
    );
    // a name multipart escaping would get wrong (Windows does not allow `"` in file names)
    #[cfg(unix)]
    {
        let quoted = local_file(dir.path(), "a\"b.pdf", b"x");
        let err = c
            .plan_upload(1947976, &quoted)
            .await
            .unwrap()
            .result
            .unwrap_err();
        assert!(
            matches!(err, AnsError::Refused(ref m) if m.contains("quote")),
            "{err}"
        );
    }

    // no upload form
    let server2 = MockServer::start().await;
    let none = fixture("uploads_open.html", &server2.uri()).replace(r#"data-js-dropzone="""#, "");
    uploads_page(&server2, none.clone(), 1, none).await;
    let err = client(&server2, dir.path())
        .plan_upload(1947976, &file)
        .await
        .unwrap()
        .result
        .unwrap_err();
    assert!(
        matches!(err, AnsError::Refused(ref m) if m.contains("no upload button")),
        "{err}"
    );

    // a disabled submit button, with files
    let server3 = MockServer::start().await;
    let disabled = fixture("uploads_ready.html", &server3.uri()).replace(
        r#"data-js-submit="""#,
        r#"data-js-submit="" disabled="disabled""#,
    );
    uploads_page(&server3, disabled.clone(), 1, disabled).await;
    let err = client(&server3, dir.path())
        .plan_submit(1947976)
        .await
        .unwrap()
        .result
        .unwrap_err();
    assert!(
        matches!(err, AnsError::Refused(ref m) if m.contains("disabled")),
        "{err}"
    );
    for s in [&server, &server2, &server3] {
        assert!(
            s.received_requests()
                .await
                .unwrap()
                .iter()
                .all(|r| r.method.as_str() == "GET")
        );
    }
}

#[tokio::test]
async fn an_upload_plan_with_another_name_than_its_path_is_refused() {
    let server = MockServer::start().await;
    let base = server.uri();
    uploads_page(
        &server,
        fixture("uploads_open.html", &base),
        2,
        fixture("uploads_open.html", &base),
    )
    .await;
    mount_store_and_ans(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let file = local_file(dir.path(), "verslag.pdf", b"x");
    let c = client(&server, dir.path());
    let mut plan = c.plan_upload(1947976, &file).await.unwrap().result.unwrap();
    plan.file_name = "ander.pdf".into();
    let err = c.upload(&plan).await.unwrap().result.unwrap_err();
    assert!(
        matches!(err, AnsError::Refused(ref m) if m.contains("ander.pdf")),
        "{err}"
    );
    assert_eq!(requests(&server, "POST", OBJECT).await.len(), 0);
}

#[tokio::test]
async fn a_same_size_change_with_a_new_modification_time_is_noticed() {
    let server = MockServer::start().await;
    let base = server.uri();
    uploads_page(
        &server,
        fixture("uploads_open.html", &base),
        2,
        fixture("uploads_open.html", &base),
    )
    .await;
    mount_store_and_ans(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let file = local_file(dir.path(), "verslag.pdf", b"aaaa");
    let c = client(&server, dir.path());
    let plan = c.plan_upload(1947976, &file).await.unwrap().result.unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(&file, b"bbbb").unwrap();
    let err = c.upload(&plan).await.unwrap().result.unwrap_err();
    assert!(
        matches!(err, AnsError::Refused(ref m) if m.contains("changed")),
        "{err}"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn a_file_replaced_with_the_same_size_and_time_is_not_uploaded() {
    let server = MockServer::start().await;
    let base = server.uri();
    uploads_page(
        &server,
        fixture("uploads_open.html", &base),
        2,
        fixture("uploads_open.html", &base),
    )
    .await;
    mount_store_and_ans(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let file = local_file(dir.path(), "verslag.pdf", b"aaaa");
    let c = client(&server, dir.path());
    let plan = c.plan_upload(1947976, &file).await.unwrap().result.unwrap();
    assert!(plan.file_id.is_some(), "{plan:?}");
    // another file with the same size and modification time takes its place
    let mtime = std::fs::metadata(&file).unwrap().modified().unwrap();
    let other = local_file(dir.path(), "other.tmp", b"bbbb");
    std::fs::File::options()
        .write(true)
        .open(&other)
        .unwrap()
        .set_modified(mtime)
        .unwrap();
    std::fs::rename(&other, &file).unwrap();
    let err = c.upload(&plan).await.unwrap().result.unwrap_err();
    assert!(
        matches!(err, AnsError::Refused(ref m) if m.contains("changed")),
        "{err}"
    );
    assert_eq!(requests(&server, "POST", OBJECT).await.len(), 0);
}

#[tokio::test]
async fn a_foreign_upload_notice_target_is_refused_before_the_object_store() {
    let server = MockServer::start().await;
    let base = server.uri();
    let foreign = fixture("uploads_open.html", &base).replace(
        r#"data-js-dropzone="""#,
        r#"data-js-dropzone="" data-url="https://evil.example/uploads""#,
    );
    uploads_page(&server, foreign.clone(), 2, foreign).await;
    mount_store_and_ans(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let file = local_file(dir.path(), "verslag.pdf", b"x");
    let c = client(&server, dir.path());
    let plan = c.plan_upload(1947976, &file).await.unwrap().result.unwrap();
    let err = c.upload(&plan).await.unwrap().result.unwrap_err();
    assert!(matches!(err, AnsError::ForeignLink(_)), "{err}");
    assert_eq!(requests(&server, "POST", OBJECT).await.len(), 0);
    assert_eq!(requests(&server, "POST", "/uploads").await.len(), 0);
}

#[tokio::test]
async fn a_submit_plan_names_the_course() {
    let server = MockServer::start().await;
    let base = server.uri();
    uploads_page(
        &server,
        fixture("uploads_ready.html", &base),
        1,
        fixture("uploads_ready.html", &base),
    )
    .await;
    let dir = tempfile::tempdir().unwrap();
    let plan = client(&server, dir.path())
        .plan_submit(1947976)
        .await
        .unwrap()
        .result
        .unwrap();
    assert_eq!(
        plan.course.as_deref(),
        Some("TN ICT Propedeuse BC1 september 26/27")
    );
}

#[tokio::test]
async fn the_object_store_gets_no_ans_cookie_or_csrf_header() {
    let server = MockServer::start().await;
    let base = server.uri();
    uploads_page(
        &server,
        fixture("uploads_open.html", &base),
        2,
        ready_with(&base, "verslag.pdf"),
    )
    .await;
    mount_store_and_ans(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let file = local_file(dir.path(), "verslag.pdf", b"%PDF synthetic");
    let c = client(&server, dir.path());
    let plan = c.plan_upload(1947976, &file).await.unwrap().result.unwrap();
    c.upload(&plan).await.unwrap().result.unwrap();
    let store = requests(&server, "POST", OBJECT).await;
    assert_eq!(store.len(), 1);
    assert!(
        store[0].headers.get("cookie").is_none(),
        "{:?}",
        store[0].headers
    );
    assert!(store[0].headers.get("x-csrf-token").is_none());
    // Ans itself is told with the session and its CSRF token
    let notice = requests(&server, "POST", "/uploads").await;
    assert!(notice[0].headers.get("cookie").is_some());
}

#[tokio::test]
async fn another_call_runs_while_an_upload_streams() {
    let server = MockServer::start().await;
    let base = server.uri();
    uploads_page(
        &server,
        fixture("uploads_open.html", &base),
        2,
        ready_with(&base, "verslag.pdf"),
    )
    .await;
    common::page(
        &server,
        "/universities/178/courses",
        fixture("courses.html", &base),
    )
    .await;
    // a slow object store
    Mock::given(method("POST"))
        .and(path(OBJECT))
        .respond_with(ResponseTemplate::new(201).set_delay(std::time::Duration::from_secs(3)))
        .with_priority(1)
        .mount(&server)
        .await;
    mount_store_and_ans(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let file = local_file(dir.path(), "verslag.pdf", b"%PDF synthetic");
    let c = client(&server, dir.path()).with_transfer_idle(std::time::Duration::from_secs(20));
    let plan = c.plan_upload(1947976, &file).await.unwrap().result.unwrap();
    let uploading = c.clone();
    let task = tokio::spawn(async move { uploading.upload(&plan).await });
    let started = std::time::Instant::now();
    while requests(&server, "POST", OBJECT).await.is_empty() {
        assert!(
            started.elapsed() < std::time::Duration::from_secs(5),
            "no upload"
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let courses = tokio::time::timeout(std::time::Duration::from_secs(2), c.courses(None))
        .await
        .expect("courses() waited for the upload's session lock")
        .unwrap()
        .result
        .unwrap();
    assert!(!courses.is_empty());
    assert!(!task.is_finished());
    let done = task.await.unwrap().unwrap().result.unwrap();
    assert_eq!(done.upload.name, "verslag.pdf");
}

#[tokio::test]
async fn an_unreachable_object_store_is_refused_and_retry_is_safe() {
    let server = MockServer::start().await;
    let base = server.uri();
    // a port nothing listens on
    let closed = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap()
    };
    let page = fixture("uploads_open.html", &base)
        .replace(&format!("{base}/ans/"), &format!("http://{closed}/ans/"));
    uploads_page(&server, page.clone(), 2, page).await;
    let dir = tempfile::tempdir().unwrap();
    let file = local_file(dir.path(), "verslag.pdf", b"x");
    let c = client(&server, dir.path());
    let plan = c.plan_upload(1947976, &file).await.unwrap().result.unwrap();
    let err = c.upload(&plan).await.unwrap().result.unwrap_err();
    let AnsError::Refused(m) = err else {
        panic!("not Refused: {err}")
    };
    assert!(m.contains("safe"), "{m}");
    assert_eq!(requests(&server, "POST", "/uploads").await.len(), 0);
}

#[tokio::test]
async fn an_upload_form_with_user_info_in_its_action_is_refused() {
    let server = MockServer::start().await;
    let base = server.uri();
    let host = base.trim_start_matches("http://");
    let page = fixture("uploads_open.html", &base).replace(
        &format!("{base}/ans/"),
        &format!("http://user:secret@{host}/ans/"),
    );
    uploads_page(&server, page.clone(), 2, page).await;
    let dir = tempfile::tempdir().unwrap();
    let file = local_file(dir.path(), "verslag.pdf", b"x");
    let err = client(&server, dir.path())
        .plan_upload(1947976, &file)
        .await
        .unwrap()
        .result
        .unwrap_err();
    assert!(matches!(err, AnsError::Refused(_)), "{err}");
    assert!(!err.to_string().contains("secret"), "{err}");
}

#[tokio::test]
async fn a_huge_size_limit_does_not_overflow() {
    let server = MockServer::start().await;
    let base = server.uri();
    let page = fixture("uploads_open.html", &base).replace(
        r#"data-js-size-limit="1024""#,
        &format!(r#"data-js-size-limit="{}""#, u64::MAX),
    );
    uploads_page(&server, page.clone(), 1, page).await;
    let dir = tempfile::tempdir().unwrap();
    let file = local_file(dir.path(), "verslag.pdf", b"x");
    let plan = client(&server, dir.path())
        .plan_upload(1947976, &file)
        .await
        .unwrap()
        .result
        .unwrap();
    assert_eq!(plan.size_bytes, 1);
}

#[tokio::test]
async fn a_single_file_assignment_says_so_in_the_plan() {
    let server = MockServer::start().await;
    let base = server.uri();
    let ready = fixture("uploads_ready.html", &base);
    uploads_page(&server, ready.clone(), 1, ready.clone()).await;
    let dir = tempfile::tempdir().unwrap();
    let file = local_file(dir.path(), "verslag.pdf", b"x");
    let c = client(&server, dir.path());
    let plan = c.plan_upload(1947976, &file).await.unwrap().result.unwrap();
    assert!(plan.single_file);
    assert_eq!(plan.existing[0].name, "concept-versie.pdf");

    let server = MockServer::start().await;
    let many = fixture("uploads_ready.html", &server.uri())
        .replace(r#"data-js-multiple="false""#, r#"data-js-multiple="true""#);
    uploads_page(&server, many.clone(), 1, many).await;
    let plan = client(&server, dir.path())
        .plan_upload(1947976, &file)
        .await
        .unwrap()
        .result
        .unwrap();
    assert!(!plan.single_file);
}
