//! Submitting to a dropbox folder, against wiremock only (no request ever reaches the real
//! Brightspace in a test).

mod common;

use common::{COURSE, LE, answer, client, enrolled, fixture, json};
use serde_json::Value;
use wh_brightspace::{BsError, SubmissionRule};
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const FOLDER: u64 = 179673;

fn folders_at() -> String {
    format!("{LE}/{COURSE}/dropbox/folders/")
}

fn mine_at() -> String {
    format!("{LE}/{COURSE}/dropbox/folders/{FOLDER}/submissions/mysubmissions/")
}

/// The folder list with `edit` applied to folder 179673.
async fn folders_with(server: &MockServer, edit: impl Fn(&mut Value)) {
    let mut all: Value =
        serde_json::from_str(&fixture("dropbox_folders.json", &server.uri())).unwrap();
    for f in all.as_array_mut().unwrap() {
        if f["Id"] == FOLDER {
            edit(f);
        }
    }
    Mock::given(method("GET"))
        .and(path(folders_at()))
        .respond_with(json(all.to_string()))
        .mount(server)
        .await;
}

/// The student's submission list: empty `times` times, then with one submission of `name`.
async fn submissions(server: &MockServer, times: u64, name: &str) {
    if times > 0 {
        Mock::given(method("GET"))
            .and(path(mine_at()))
            .respond_with(json("[]".into()))
            .up_to_n_times(times)
            .with_priority(1)
            .mount(server)
            .await;
    }
    let after = fixture("mysubmissions_submitted.json", &server.uri())
        .replace("werkstuk-voorbeeld.pdf", name)
        .replace("2000001", "2000009");
    Mock::given(method("GET"))
        .and(path(mine_at()))
        .respond_with(json(after))
        .mount(server)
        .await;
}

fn local_file(dir: &std::path::Path, name: &str) -> std::path::PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, b"%PDF-1.7 synthetic").unwrap();
    p
}

async fn posts(server: &MockServer) -> Vec<Request> {
    server
        .received_requests()
        .await
        .unwrap_or_default()
        .into_iter()
        .filter(|r| r.method.as_str() == "POST")
        .collect()
}

#[tokio::test]
async fn a_preview_names_the_folder_and_the_file_and_sends_nothing() {
    let server = MockServer::start().await;
    enrolled(&server).await;
    folders_with(&server, |_| {}).await;
    submissions(&server, 10, "x").await;
    let dir = tempfile::tempdir().unwrap();
    let file = local_file(dir.path(), "verslag.pdf");
    let plan = client(&server, dir.path())
        .plan_submit("202642", FOLDER, &file)
        .await
        .unwrap()
        .result
        .unwrap();
    assert_eq!(plan.course, "Basisconcepten ICT 1 (26/27)");
    assert_eq!(plan.folder, "Insturen - boter-kaas-en-eieren");
    assert_eq!(plan.file_name, "verslag.pdf");
    assert_eq!(plan.size_bytes, 18);
    assert_eq!(plan.rule, Some(SubmissionRule::KeepAll));
    assert!(plan.earlier.is_empty());
    assert!(!plan.past_due && !plan.group);
    assert_eq!(plan.note, None);
    assert!(
        plan.fingerprint()
            .starts_with("bs_submit\n202642\n179673\n")
    );
    assert!(posts(&server).await.is_empty());
}

#[tokio::test]
async fn closed_text_only_and_one_time_folders_are_refused() {
    for (edit, earlier, expected) in [
        (
            r#"{"Availability":{"StartDate":null,"EndDate":"2026-11-01T12:00:00.000Z"}}"#,
            false,
            "is closed since 2026-11-01T13:00",
        ),
        (
            r#"{"Availability":{"StartDate":"2027-01-04T07:00:00.000Z","EndDate":null}}"#,
            false,
            "opens for submissions on 2027-01-04T08:00",
        ),
        (
            r#"{"SubmissionType":1}"#,
            false,
            "takes no file submissions",
        ),
        (r#"{"SubmissionsRule":4}"#, true, "allows one submission"),
        (
            r#"{"AllowableFileType":5,"CustomAllowableFileTypes":["docx",".odt"]}"#,
            false,
            "accepts only these file types: docx, odt",
        ),
    ] {
        let server = MockServer::start().await;
        enrolled(&server).await;
        let patch: Value = serde_json::from_str(edit).unwrap();
        folders_with(&server, |f| {
            for (k, v) in patch.as_object().unwrap() {
                f[k] = v.clone();
            }
        })
        .await;
        submissions(&server, if earlier { 0 } else { 10 }, "eerder.pdf").await;
        let dir = tempfile::tempdir().unwrap();
        let file = local_file(dir.path(), "verslag.pdf");
        let e = client(&server, dir.path())
            .plan_submit("202642", FOLDER, &file)
            .await
            .unwrap()
            .result
            .unwrap_err();
        assert!(
            matches!(&e, BsError::Refused(m) if m.contains(expected)),
            "{edit}: {e}"
        );
    }
}

#[tokio::test]
async fn an_unknown_file_type_limit_is_a_note_not_a_refusal() {
    let server = MockServer::start().await;
    enrolled(&server).await;
    folders_with(&server, |f| f["AllowableFileType"] = 2.into()).await;
    submissions(&server, 10, "x").await;
    let dir = tempfile::tempdir().unwrap();
    let file = local_file(dir.path(), "verslag.pdf");
    let plan = client(&server, dir.path())
        .plan_submit("202642", FOLDER, &file)
        .await
        .unwrap()
        .result
        .unwrap();
    assert!(plan.note.unwrap().contains("setting 2"));
}

/// Brightspace's side of a submission that works.
async fn accepting(server: &MockServer) {
    answer(server, "/d2l/lp/auth/xsrf-tokens", "xsrf_tokens.json").await;
    Mock::given(method("POST"))
        .and(path(mine_at()))
        .and(header("x-csrf-token", "XSRF-REFERRER-TOKEN"))
        .respond_with(ResponseTemplate::new(200))
        .mount(server)
        .await;
}

#[tokio::test]
async fn a_submission_is_posted_as_multipart_mixed_and_confirmed() {
    let server = MockServer::start().await;
    enrolled(&server).await;
    folders_with(&server, |_| {}).await;
    // empty for the preview and the check before the POST, then with the new submission
    submissions(&server, 2, "verslag.pdf").await;
    accepting(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let file = local_file(dir.path(), "verslag.pdf");
    let c = client(&server, dir.path());
    let plan = c
        .plan_submit("202642", FOLDER, &file)
        .await
        .unwrap()
        .result
        .unwrap();
    let done = c.submit(&plan).await.unwrap().result.unwrap();
    assert_eq!(done.submission.id, 2000009);
    assert_eq!(done.submission.files[0].name, "verslag.pdf");
    assert_eq!(done.submissions.len(), 1);

    let sent = posts(&server).await;
    assert_eq!(sent.len(), 1);
    let ct = sent[0]
        .headers
        .get("content-type")
        .unwrap()
        .to_str()
        .unwrap();
    let boundary = ct.strip_prefix("multipart/mixed; boundary=").unwrap();
    let body = String::from_utf8(sent[0].body.clone()).unwrap();
    assert_eq!(
        body,
        format!(
            "--{boundary}\r\nContent-Type: application/json\r\n\r\n{{\"Text\":\"\",\"Html\":null}}\r\n\
             --{boundary}\r\nContent-Disposition: form-data; name=\"\"; filename=\"verslag.pdf\"\r\n\
             Content-Type: application/pdf\r\n\r\n%PDF-1.7 synthetic\r\n--{boundary}--\r\n"
        )
    );
    assert_eq!(
        sent[0]
            .headers
            .get("content-length")
            .unwrap()
            .to_str()
            .unwrap(),
        body.len().to_string()
    );
}

#[tokio::test]
async fn brightspaces_refusal_is_a_refusal_and_other_failures_are_unconfirmed() {
    for (status, body, refused) in [
        (
            403,
            "Not currently authorized to submit to this dropbox folder",
            true,
        ),
        (500, "boom", false),
        (200, "", false),
    ] {
        let server = MockServer::start().await;
        enrolled(&server).await;
        folders_with(&server, |_| {}).await;
        // the list never shows the new submission
        submissions(&server, 100, "x").await;
        answer(&server, "/d2l/lp/auth/xsrf-tokens", "xsrf_tokens.json").await;
        Mock::given(method("POST"))
            .and(path(mine_at()))
            .respond_with(ResponseTemplate::new(status).set_body_string(body))
            .mount(&server)
            .await;
        let dir = tempfile::tempdir().unwrap();
        let file = local_file(dir.path(), "verslag.pdf");
        let c = client(&server, dir.path());
        let plan = c
            .plan_submit("202642", FOLDER, &file)
            .await
            .unwrap()
            .result
            .unwrap();
        let e = c.submit(&plan).await.unwrap().result.unwrap_err();
        if refused {
            assert!(
                matches!(&e, BsError::Refused(m) if m.contains("HTTP 403") && m.contains("Not currently authorized") && m.ends_with("nothing was submitted")),
                "{e}"
            );
        } else {
            assert!(
                matches!(&e, BsError::Unconfirmed(m) if m.contains("bs_assignments")),
                "{status}: {e}"
            );
        }
        assert_eq!(posts(&server).await.len(), 1);
    }
}

#[tokio::test]
async fn a_file_changed_after_the_preview_is_not_sent() {
    let server = MockServer::start().await;
    enrolled(&server).await;
    folders_with(&server, |_| {}).await;
    submissions(&server, 10, "x").await;
    accepting(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let file = local_file(dir.path(), "verslag.pdf");
    let c = client(&server, dir.path());
    let plan = c
        .plan_submit("202642", FOLDER, &file)
        .await
        .unwrap()
        .result
        .unwrap();
    std::fs::write(&file, b"another version").unwrap();
    let e = c.submit(&plan).await.unwrap().result.unwrap_err();
    assert!(
        matches!(&e, BsError::Refused(m) if m.contains("changed since the preview")),
        "{e}"
    );
    assert!(posts(&server).await.is_empty());
}

#[tokio::test]
async fn a_folder_that_closed_after_the_preview_is_not_sent_to() {
    let server = MockServer::start().await;
    enrolled(&server).await;
    // open for the preview, closed at the check before the POST
    let mut closed: Value =
        serde_json::from_str(&fixture("dropbox_folders.json", &server.uri())).unwrap();
    for f in closed.as_array_mut().unwrap() {
        f["Availability"] =
            serde_json::json!({"StartDate": null, "EndDate": "2026-12-01T00:00:00.000Z"});
    }
    Mock::given(method("GET"))
        .and(path(folders_at()))
        .respond_with(json(fixture("dropbox_folders.json", &server.uri())))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(folders_at()))
        .respond_with(json(closed.to_string()))
        .mount(&server)
        .await;
    submissions(&server, 10, "x").await;
    accepting(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let file = local_file(dir.path(), "verslag.pdf");
    let c = client(&server, dir.path());
    let plan = c
        .plan_submit("202642", FOLDER, &file)
        .await
        .unwrap()
        .result
        .unwrap();
    let e = c.submit(&plan).await.unwrap().result.unwrap_err();
    assert!(
        matches!(&e, BsError::Refused(m) if m.contains("closed")),
        "{e}"
    );
    assert!(posts(&server).await.is_empty());
}
