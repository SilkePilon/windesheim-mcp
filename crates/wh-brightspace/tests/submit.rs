//! Submitting to a dropbox folder, against wiremock only (no request ever reaches the real
//! Brightspace in a test).

mod common;

use common::{COURSE, LE, LP, answer, client, enrolled, fixture, json};
use serde_json::Value;
use wh_brightspace::{BsError, SubmissionRule};
use wh_session::SessionError;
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
        (
            r#"{"DropboxType":1}"#,
            false,
            "group submissions are not supported yet",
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
        assert!(posts(&server).await.is_empty(), "{edit}");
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

/// A previewed plan for `verslag.pdf` against a folder edited by `first`, then by `second`
/// (the folder as the check before the POST sees it).
async fn plan_then_folder_changes(
    first: &str,
    second: &str,
) -> (MockServer, wh_brightspace::SubmitPlan, BsError) {
    let server = MockServer::start().await;
    enrolled(&server).await;
    let at = |edit: &str| {
        let mut all: Value =
            serde_json::from_str(&fixture("dropbox_folders.json", &server.uri())).unwrap();
        let patch: Value = serde_json::from_str(edit).unwrap();
        for f in all.as_array_mut().unwrap() {
            for (k, v) in patch.as_object().unwrap() {
                f[k] = v.clone();
            }
        }
        all.to_string()
    };
    Mock::given(method("GET"))
        .and(path(folders_at()))
        .respond_with(json(at(first)))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(folders_at()))
        .respond_with(json(at(second)))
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
    (server, plan, e)
}

#[tokio::test]
async fn a_deadline_or_rule_change_after_the_preview_is_not_sent_to() {
    for (first, second) in [
        // the due date passed (now: 2026-12-02T08:30Z)
        (
            r#"{"DueDate":"2027-01-01T00:00:00.000Z"}"#,
            r#"{"DueDate":"2026-12-01T00:00:00.000Z"}"#,
        ),
        (r#"{"SubmissionsRule":2}"#, r#"{"SubmissionsRule":3}"#),
    ] {
        let (server, plan, e) = plan_then_folder_changes(first, second).await;
        assert!(!plan.past_due || first.contains("2026"), "{first}");
        assert!(
            matches!(&e, BsError::Refused(m) if m.contains("changed since the preview") && m.contains("new preview")),
            "{second}: {e}"
        );
        assert!(posts(&server).await.is_empty(), "{second}");
    }
}

#[tokio::test]
async fn the_confirmation_is_bound_to_deadline_rule_and_group() {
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
    let base = plan.fingerprint();
    let mut other = plan.clone();
    other.past_due = !other.past_due;
    assert_ne!(other.fingerprint(), base);
    let mut other = plan.clone();
    other.group = !other.group;
    assert_ne!(other.fingerprint(), base);
    let mut other = plan.clone();
    other.rule = Some(SubmissionRule::Overwrite);
    assert_ne!(other.fingerprint(), base);
}

#[tokio::test]
async fn submissions_that_changed_after_the_preview_are_not_sent_to() {
    let server = MockServer::start().await;
    enrolled(&server).await;
    folders_with(&server, |_| {}).await;
    // empty for the preview, a submission by the time of the check
    submissions(&server, 1, "ander.pdf").await;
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
        matches!(&e, BsError::Refused(m) if m.contains("changed since the preview")),
        "{e}"
    );
    assert!(posts(&server).await.is_empty());
}

/// A preview that works, then `xsrf` as the answer of the token request.
async fn submit_with_token_answer(xsrf: ResponseTemplate) -> (MockServer, BsError) {
    let server = MockServer::start().await;
    enrolled(&server).await;
    folders_with(&server, |_| {}).await;
    submissions(&server, 10, "x").await;
    Mock::given(method("GET"))
        .and(path("/d2l/lp/auth/xsrf-tokens"))
        .respond_with(xsrf)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(mine_at()))
        .respond_with(ResponseTemplate::new(200))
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
    (server, e)
}

#[tokio::test]
async fn a_failing_token_request_sends_nothing() {
    let (server, e) = submit_with_token_answer(ResponseTemplate::new(500)).await;
    assert!(matches!(e, BsError::Upstream { status: 500, .. }), "{e}");
    assert!(posts(&server).await.is_empty());
}

#[tokio::test]
async fn an_unusable_token_is_site_changed_and_never_quoted() {
    for body in [
        r#"{"referrerToken":"bad\ntoken"}"#,
        r#"{"referrerToken":""}"#,
        r#"{"referrerToken":123456789}"#,
        r#"{"other":1}"#,
    ] {
        let (server, e) = submit_with_token_answer(json(body.into())).await;
        assert!(
            matches!(
                &e,
                BsError::SiteChanged {
                    what: "xsrf token",
                    ..
                }
            ),
            "{body}: {e}"
        );
        assert!(!e.to_string().contains("123456789"), "{e}");
        assert!(posts(&server).await.is_empty(), "{body}");
    }
}

#[tokio::test]
async fn a_sign_out_before_the_post_renews_the_session_and_sends_nothing() {
    let server = MockServer::start().await;
    enrolled(&server).await;
    // the preview sees the folders; the check before the POST is told the session is gone
    Mock::given(method("GET"))
        .and(path(folders_at()))
        .respond_with(json(fixture("dropbox_folders.json", &server.uri())))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(folders_at()))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    common::silent_relogin(&server).await;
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
    let e = c.submit(&plan).await.unwrap_err();
    assert!(matches!(e.root(), SessionError::SessionRenewed), "{e}");
    assert!(posts(&server).await.is_empty());
}

#[tokio::test]
async fn a_login_page_answering_the_post_is_unconfirmed() {
    let server = MockServer::start().await;
    enrolled(&server).await;
    folders_with(&server, |_| {}).await;
    submissions(&server, 100, "x").await;
    answer(&server, "/d2l/lp/auth/xsrf-tokens", "xsrf_tokens.json").await;
    Mock::given(method("POST"))
        .and(path(mine_at()))
        .respond_with(common::redirect("/d2l/login"))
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
    assert!(
        matches!(&e, BsError::Unconfirmed(m) if m.contains("bs_assignments") && m.contains("ended the session")),
        "{e}"
    );
    assert_eq!(posts(&server).await.len(), 1);
    // the redirect after the POST is not followed
    assert_eq!(common::hits(&server, "/d2l/login").await, 0);
}

#[tokio::test]
async fn a_redirect_after_the_post_is_not_followed_to_another_host() {
    let server = MockServer::start().await;
    let elsewhere = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_string("elsewhere"))
        .mount(&elsewhere)
        .await;
    enrolled(&server).await;
    folders_with(&server, |_| {}).await;
    submissions(&server, 100, "x").await;
    answer(&server, "/d2l/lp/auth/xsrf-tokens", "xsrf_tokens.json").await;
    Mock::given(method("POST"))
        .and(path(mine_at()))
        .respond_with(common::redirect(&format!("{}/landing", elsewhere.uri())))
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
    assert!(
        matches!(&e, BsError::Unconfirmed(m) if m.contains("bs_assignments") && m.contains("HTTP 302")),
        "{e}"
    );
    assert_eq!(posts(&server).await.len(), 1);
    assert!(
        elsewhere
            .received_requests()
            .await
            .unwrap_or_default()
            .is_empty(),
        "the other host got a request"
    );
}

#[tokio::test]
async fn a_403_on_the_post_with_a_lost_session_is_unconfirmed() {
    let server = MockServer::start().await;
    // enrollments work, whoami does not (the session is gone by the time of the 403)
    answer(
        &server,
        &format!("{LP}/enrollments/myenrollments/"),
        "myenrollments.json",
    )
    .await;
    Mock::given(method("GET"))
        .and(path(format!("{LP}/users/whoami")))
        .respond_with(common::forbidden_text())
        .mount(&server)
        .await;
    folders_with(&server, |_| {}).await;
    submissions(&server, 100, "x").await;
    answer(&server, "/d2l/lp/auth/xsrf-tokens", "xsrf_tokens.json").await;
    Mock::given(method("POST"))
        .and(path(mine_at()))
        .respond_with(ResponseTemplate::new(403).set_body_string("Forbidden"))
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
    assert!(
        matches!(&e, BsError::Unconfirmed(m) if m.contains("log in again") && m.contains("bs_assignments")),
        "{e}"
    );
}

/// A clock the test moves (only the lock test uses it).
static MOVING_NOW: std::sync::atomic::AtomicI64 =
    std::sync::atomic::AtomicI64::new(common::FIXED_NOW);

fn moving_now() -> i64 {
    MOVING_NOW.load(std::sync::atomic::Ordering::SeqCst)
}

#[tokio::test]
async fn the_deadline_is_checked_when_the_session_lock_is_held_not_before() {
    let server = MockServer::start().await;
    enrolled(&server).await;
    // due two minutes after the preview
    folders_with(&server, |f| {
        f["DueDate"] = "2026-12-02T08:32:00.000Z".into();
    })
    .await;
    submissions(&server, 100, "x").await;
    accepting(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let file = local_file(dir.path(), "verslag.pdf");
    let manager = common::manager(&server, dir.path());
    let c = wh_brightspace::BsClient::new(manager.clone()).with_clock(moving_now);
    let plan = c
        .plan_submit("202642", FOLDER, &file)
        .await
        .unwrap()
        .result
        .unwrap();
    assert!(!plan.past_due);
    assert!(plan.due_soon, "two minutes before the due date");
    // another call holds the session while the due date passes
    let (held_tx, held_rx) = tokio::sync::oneshot::channel();
    let holder = {
        let manager = manager.clone();
        tokio::spawn(async move {
            let mut held = Some(held_tx);
            manager
                .with_session(wh_session::Source::Brightspace, move |_site| {
                    let held = held.take();
                    async move {
                        if let Some(tx) = held {
                            let _ = tx.send(());
                        }
                        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
                        Ok(Ok::<(), BsError>(()))
                    }
                })
                .await
        })
    };
    held_rx.await.unwrap();
    let submit = tokio::spawn({
        let c = c.clone();
        let plan = plan.clone();
        async move { c.submit(&plan).await }
    });
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    MOVING_NOW.store(common::FIXED_NOW + 600, std::sync::atomic::Ordering::SeqCst);
    let (held, _) = holder.await.unwrap().unwrap();
    held.unwrap();
    let e = submit.await.unwrap().unwrap().result.unwrap_err();
    assert!(
        matches!(&e, BsError::Refused(m) if m.contains("due date") && m.contains("nothing was submitted")),
        "{e}"
    );
    assert!(posts(&server).await.is_empty());
}
