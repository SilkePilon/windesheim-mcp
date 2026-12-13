//! The Brightspace tools end to end: an rmcp client over an in-memory pipe, Brightspace on
//! wiremock, the anonymised fixtures of `wh-brightspace`.

use std::sync::Arc;
use std::time::Duration;

use rmcp::ServiceExt;
use rmcp::model::{CallToolRequestParams, CallToolResult, ContentBlock};
use rmcp::service::{RoleClient, RunningService};
use serde_json::{Value, json};
use wh_auth::Endpoints;
use wh_mcp::confirm::{ConfirmCode, Notifier};
use wh_mcp::{DynStore, Manager, ServerOptions, WhServer};
use wh_session::{MemoryStore, SecretStore, SessionManager, password_key};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const ACCOUNT: &str = "s1234567@student.windesheim.nl";
const KEY: [u8; 32] = [4; 32];
const LE: &str = "/d2l/api/le/1.98/202642";
const LP: &str = "/d2l/api/lp/1.57";

fn fixture(name: &str, base: &str) -> String {
    let p = format!(
        "{}/../wh-brightspace/tests/fixtures/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read_to_string(&p)
        .unwrap_or_else(|e| panic!("{p}: {e}"))
        .replace("https://leren.windesheim.nl", base)
}

fn json_body(body: String) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(body.into_bytes(), "application/json; charset=UTF-8")
}

async fn answer(server: &MockServer, at: &str, name: &str) {
    Mock::given(method("GET"))
        .and(path(at))
        .respond_with(json_body(fixture(name, &server.uri())))
        .mount(server)
        .await;
}

async fn enrolled(server: &MockServer) {
    answer(
        server,
        &format!("{LP}/enrollments/myenrollments/"),
        "myenrollments.json",
    )
    .await;
    answer(server, &format!("{LP}/users/whoami"), "whoami.json").await;
}

/// A manager whose stored session has a Brightspace cookie for the mock server.
fn manager(server: &MockServer, dir: &std::path::Path) -> Result<Manager, String> {
    let ep = Endpoints::for_base(&server.uri().parse().unwrap());
    let jar = wh_http::jar_from_json("").unwrap();
    jar.lock()
        .unwrap()
        .parse("d2lSessionVal=old; Path=/", &ep.brightspace)
        .unwrap();
    let data = wh_session::SessionData {
        cookies: wh_http::jar_to_json(&jar).unwrap(),
        mijn_token: None,
        logged_in_at: Some(1),
    };
    wh_session::SessionFile::new(dir).save(&KEY, &data).unwrap();
    let store: DynStore = Arc::new(MemoryStore::default());
    store.set(wh_session::SESSION_KEY, &KEY).unwrap();
    store.set(&password_key(ACCOUNT), b"pw").unwrap();
    Ok(SessionManager::new(store, dir, ep, ACCOUNT.into()))
}

fn fixed_unix() -> i64 {
    // 2026-12-02 08:30 UTC
    1_796_200_200
}

/// The confirmation codes the server showed the student (instead of desktop notifications).
type Codes = Arc<std::sync::Mutex<Vec<ConfirmCode>>>;

pub fn opts_codes() -> (ServerOptions, Codes) {
    let codes = Codes::default();
    let seen = codes.clone();
    let opts = ServerOptions {
        notify: false,
        step_wait: Duration::from_secs(5),
        wait: Duration::from_secs(5),
        now: fixed_unix,
        confirm_notifier: Notifier::new(move |code: &ConfirmCode| {
            seen.lock().unwrap().push(code.clone());
            Ok(())
        }),
        ..ServerOptions::default()
    };
    (opts, codes)
}

async fn connect(manager: Result<Manager, String>) -> RunningService<RoleClient, ()> {
    connect_with(manager, opts_codes().0, ()).await
}

async fn connect_with<H: rmcp::ClientHandler>(
    manager: Result<Manager, String>,
    opts: ServerOptions,
    handler: H,
) -> RunningService<RoleClient, H> {
    let (server_io, client_io) = tokio::io::duplex(256 * 1024);
    let server = WhServer::new(manager, opts);
    tokio::spawn(async move {
        let running = server.serve(server_io).await.unwrap();
        let _ = running.waiting().await;
    });
    handler.serve(client_io).await.unwrap()
}

async fn call<H: rmcp::ClientHandler>(
    client: &RunningService<RoleClient, H>,
    tool: &str,
    args: Value,
) -> CallToolResult {
    let mut params = CallToolRequestParams::new(tool.to_owned());
    if let Value::Object(map) = args {
        params = params.with_arguments(map);
    }
    client.call_tool(params).await.unwrap()
}

fn structured(result: &CallToolResult) -> &Value {
    assert_ne!(result.is_error, Some(true), "{result:?}");
    result
        .structured_content
        .as_ref()
        .expect("structured content")
}

fn error_text(result: &CallToolResult) -> String {
    assert_eq!(result.is_error, Some(true), "{result:?}");
    format!("{:?}", result.content)
}

#[tokio::test]
async fn courses_content_and_assignments() {
    let server = MockServer::start().await;
    enrolled(&server).await;
    answer(&server, &format!("{LE}/content/toc"), "toc.json").await;
    answer(
        &server,
        &format!("{LE}/dropbox/folders/"),
        "dropbox_folders.json",
    )
    .await;
    for (id, name) in [
        (179670, "mysubmissions_submitted.json"),
        (179672, "mysubmissions_feedback.json"),
        (179673, "mysubmissions_empty.json"),
        (179674, "mysubmissions_empty.json"),
    ] {
        answer(
            &server,
            &format!("{LE}/dropbox/folders/{id}/submissions/mysubmissions/"),
            name,
        )
        .await;
    }
    let dir = tempfile::tempdir().unwrap();
    let client = connect(manager(&server, dir.path())).await;

    let out = structured(&call(&client, "bs_courses", json!({})).await).clone();
    assert_eq!(out["courses"][0]["id"], 202642);
    assert_eq!(out["message"], "1 Brightspace course(s).");

    let out = structured(
        &call(
            &client,
            "bs_content",
            json!({ "course": "ICT", "path": "casusinformatie" }),
        )
        .await,
    )
    .clone();
    assert_eq!(out["course_id"], 202642);
    assert_eq!(out["topics"].as_array().unwrap().len(), 2);
    assert_eq!(
        out["message"],
        "\"Casusinformatie\" in \"Basisconcepten ICT 1 (26/27)\": 0 module(s), 2 topic(s), 2 \
         file(s). Save a file with `bs_download` and its `download` reference."
    );

    let out = structured(&call(&client, "bs_assignments", json!({})).await).clone();
    let all = out["assignments"].as_array().unwrap();
    assert_eq!(all.len(), 4);
    let fb = all.iter().find(|a| a["id"] == 179672).unwrap();
    assert_eq!(fb["state"], "feedback");
    assert_eq!(fb["due_at"], "2026-10-30T17:00");
    assert_eq!(fb["past_due"], true);
    assert_eq!(fb["submitted_late"], false);
    assert_eq!(
        fb["feedback"]["files"][0]["download"],
        "feedback/202642/179672/user/1000001/3000003"
    );
    assert_eq!(
        out["message"],
        "4 dropbox folder(s): 4 open, 2 with a submission of the student, 1 with feedback."
    );
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_course_without_grades_says_so() {
    let server = MockServer::start().await;
    enrolled(&server).await;
    Mock::given(method("GET"))
        .and(path(format!("{LE}/grades/values/myGradeValues/")))
        .respond_with(ResponseTemplate::new(403).set_body_raw(b"Forbidden".to_vec(), "text/html"))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let client = connect(manager(&server, dir.path())).await;
    let out = structured(&call(&client, "bs_grades", json!({})).await).clone();
    assert_eq!(out["courses"][0]["available"], false);
    assert_eq!(
        out["message"],
        "0 grade(s) on Brightspace. No grades in \"Basisconcepten ICT 1 (26/27)\" (the course \
         shows the student none)."
    );
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn announcements_and_the_calendar() {
    let server = MockServer::start().await;
    enrolled(&server).await;
    answer(&server, &format!("{LE}/news/"), "news.json").await;
    answer(
        &server,
        "/d2l/api/le/1.98/calendar/events/myEvents/",
        "calendar.json",
    )
    .await;
    let dir = tempfile::tempdir().unwrap();
    let client = connect(manager(&server, dir.path())).await;
    let out = structured(&call(&client, "bs_announcements", json!({})).await).clone();
    assert_eq!(
        out["announcements"][0]["attachments"][0]["download"],
        "news/202642/600001/3800001"
    );
    let out = structured(
        &call(
            &client,
            "bs_calendar",
            json!({ "from": "2026-11-01", "to": "2026-11-30" }),
        )
        .await,
    )
    .clone();
    assert_eq!(out["events"].as_array().unwrap().len(), 2);
    let text = error_text(&call(&client, "bs_calendar", json!({ "from": "1 nov" })).await);
    assert!(text.contains("not a date like 2026-12-02"), "{text}");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_download_returns_the_path_and_a_resource_link() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("{LE}/content/topics/1698579/file")))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(b"<p>casus</p>".to_vec(), "text/html")
                .insert_header(
                    "content-disposition",
                    r#"attachment; filename*=UTF-8''Untitled.html; filename="Untitled.html""#,
                ),
        )
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let out_dir = dir.path().join("out");
    let client = connect(manager(&server, dir.path())).await;
    let result = call(
        &client,
        "bs_download",
        json!({ "item": "topic/202642/1698579", "dir": out_dir.to_string_lossy() }),
    )
    .await;
    let out = structured(&result).clone();
    assert_eq!(out["file_name"], "Untitled.html");
    assert_eq!(out["item"], "topic/202642/1698579");
    let link = result
        .content
        .iter()
        .find_map(|c| match c {
            ContentBlock::ResourceLink(r) => Some(r.clone()),
            _ => None,
        })
        .expect("a resource link");
    assert_eq!(link.uri, out["uri"].as_str().unwrap());
    assert!(link.uri.ends_with("/out/Untitled.html"), "{link:?}");
    assert_eq!(link.mime_type.as_deref(), Some("text/html"));

    let text = error_text(
        &call(
            &client,
            "bs_download",
            json!({ "item": "../../etc/passwd" }),
        )
        .await,
    );
    assert!(
        text.contains("not a Brightspace download reference"),
        "{text}"
    );
    let text = error_text(
        &call(
            &client,
            "bs_download",
            json!({ "item": "topic/1/2", "dir": "relative" }),
        )
        .await,
    );
    assert!(text.contains("absolute path"), "{text}");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_changed_answer_is_a_clear_error() {
    let server = MockServer::start().await;
    enrolled(&server).await;
    Mock::given(method("GET"))
        .and(path(format!("{LE}/content/toc")))
        .respond_with(json_body(r#"{"Chapters":[]}"#.into()))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let client = connect(manager(&server, dir.path())).await;
    let text = error_text(&call(&client, "bs_content", json!({ "course": "202642" })).await);
    assert!(
        text.contains("Modules") && text.contains("cannot read"),
        "{text}"
    );
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn an_unreadable_own_entry_is_state_unknown_with_a_note() {
    let server = MockServer::start().await;
    enrolled(&server).await;
    answer(
        &server,
        &format!("{LE}/dropbox/folders/"),
        "dropbox_folders.json",
    )
    .await;
    Mock::given(method("GET"))
        .and(wiremock::matchers::path_regex(
            r"/dropbox/folders/\d+/submissions/mysubmissions/$",
        ))
        .respond_with(ResponseTemplate::new(403).set_body_raw(b"Forbidden".to_vec(), "text/html"))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let client = connect(manager(&server, dir.path())).await;
    let out = structured(&call(&client, "bs_assignments", json!({})).await).clone();
    let first = &out["assignments"][0];
    assert_eq!(first["state"], "unknown", "{out}");
    assert!(
        first["note"]
            .as_str()
            .unwrap()
            .starts_with("own submissions not readable"),
        "{out}"
    );
    assert!(
        out["message"]
            .as_str()
            .unwrap()
            .contains("State unknown for \""),
        "{out}"
    );
    client.cancel().await.unwrap();
}

/// A folder that takes the submission: empty `times` times, then listing `verslag.pdf`.
async fn accepting_folder(server: &MockServer, times: u64) {
    answer(
        server,
        &format!("{LE}/dropbox/folders/"),
        "dropbox_folders.json",
    )
    .await;
    let mine = format!("{LE}/dropbox/folders/179673/submissions/mysubmissions/");
    Mock::given(method("GET"))
        .and(path(&mine))
        .respond_with(json_body("[]".into()))
        .up_to_n_times(times)
        .with_priority(1)
        .mount(server)
        .await;
    let after = fixture("mysubmissions_submitted.json", &server.uri())
        .replace("werkstuk-voorbeeld.pdf", "verslag.pdf")
        .replace("2000001", "2000009");
    Mock::given(method("GET"))
        .and(path(&mine))
        .respond_with(json_body(after))
        .mount(server)
        .await;
    answer(server, "/d2l/lp/auth/xsrf-tokens", "xsrf_tokens.json").await;
    Mock::given(method("POST"))
        .and(path(&mine))
        .respond_with(ResponseTemplate::new(200))
        .mount(server)
        .await;
}

async fn posts(server: &MockServer) -> usize {
    server
        .received_requests()
        .await
        .unwrap_or_default()
        .iter()
        .filter(|r| r.method.as_str() == "POST")
        .count()
}

#[tokio::test]
async fn without_forms_a_code_on_the_students_screen_confirms_the_submission() {
    let server = MockServer::start().await;
    enrolled(&server).await;
    // empty for two previews and the check before the POST
    accepting_folder(&server, 3).await;
    let dir = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let file = work.path().join("verslag.pdf");
    std::fs::write(&file, b"%PDF synthetic").unwrap();
    let (opts, codes) = opts_codes();
    let client = connect_with(manager(&server, dir.path()), opts, ()).await;
    let args = json!({ "course": "202642", "folder": 179673, "path": file.to_string_lossy() });

    let out = structured(&call(&client, "bs_submit", args.clone()).await).clone();
    assert_eq!(out["state"], "confirmation_required");
    assert!(
        out["summary"].as_str().unwrap().contains(
            r#"to the Brightspace dropbox folder "Insturen - boter-kaas-en-eieren" (id 179673)"#
        ),
        "{out}"
    );
    assert_eq!(posts(&server).await, 0);
    let code = {
        let codes = codes.lock().unwrap();
        assert_eq!(codes.len(), 1);
        assert_eq!(codes[0].tool, "bs_submit");
        codes[0].code.clone()
    };
    // the code is never in the result
    assert!(!out.to_string().contains(&code));

    let mut confirmed = args.clone();
    confirmed["confirm_token"] = json!(code);
    let out = structured(&call(&client, "bs_submit", confirmed).await).clone();
    assert_eq!(out["state"], "done", "{out}");
    assert_eq!(out["submission"]["id"], 2000009);
    assert_eq!(
        out["message"],
        r#"Submitted "verslag.pdf" to "Insturen - boter-kaas-en-eieren" on Brightspace."#
    );
    assert_eq!(posts(&server).await, 1);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_submission_needs_an_absolute_path_outside_the_servers_own_directories() {
    let server = MockServer::start().await;
    let dir = tempfile::tempdir().unwrap();
    let client = connect(manager(&server, dir.path())).await;
    let text = error_text(
        &call(
            &client,
            "bs_submit",
            json!({ "course": "202642", "folder": 179673, "path": "verslag.pdf" }),
        )
        .await,
    );
    assert!(text.contains("absolute path"), "{text}");
    let own = dir.path().join("session.json");
    std::fs::write(&own, b"x").unwrap();
    let text = error_text(
        &call(
            &client,
            "bs_submit",
            json!({ "course": "202642", "folder": 179673, "path": own.to_string_lossy() }),
        )
        .await,
    );
    assert!(text.contains("own directory"), "{text}");
    assert!(server.received_requests().await.unwrap().is_empty());
    client.cancel().await.unwrap();
}

/// A client with form elicitation that answers the confirmation form.
#[derive(Clone)]
struct FormClient(Option<bool>);

impl rmcp::ClientHandler for FormClient {
    fn get_info(&self) -> rmcp::model::ClientConfig {
        rmcp::model::InitializeRequestParams::new(
            rmcp::model::ClientCapabilities::builder()
                .enable_elicitation()
                .build(),
            rmcp::model::Implementation::new("form-client", "0.0.0"),
        )
        .with_protocol_version(rmcp::model::ProtocolVersion::V_2025_11_25)
    }

    async fn create_elicitation(
        &self,
        _request: rmcp::model::ElicitRequestParams,
        _context: rmcp::service::RequestContext<RoleClient>,
    ) -> Result<rmcp::model::ElicitResult, rmcp::ErrorData> {
        use rmcp::model::{ElicitResult, ElicitationAction};
        Ok(match self.0 {
            Some(confirm) => ElicitResult::new(ElicitationAction::Accept)
                .with_content(json!({ "confirm": confirm })),
            None => ElicitResult::new(ElicitationAction::Decline),
        })
    }
}

/// A file outside the server's directories; the args to submit it.
fn submit_args(work: &std::path::Path, name: &str) -> (std::path::PathBuf, Value) {
    let file = work.join(name);
    std::fs::write(&file, format!("%PDF synthetic {name}")).unwrap();
    let args = json!({ "course": "202642", "folder": 179673, "path": file.to_string_lossy() });
    (file, args)
}

#[tokio::test]
async fn a_confirmed_form_submits_once() {
    let server = MockServer::start().await;
    enrolled(&server).await;
    // empty for the preview and the check before the POST
    accepting_folder(&server, 2).await;
    let (dir, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (opts, codes) = opts_codes();
    let client = connect_with(manager(&server, dir.path()), opts, FormClient(Some(true))).await;
    let (_, args) = submit_args(work.path(), "verslag.pdf");
    let out = structured(&call(&client, "bs_submit", args).await).clone();
    assert_eq!(out["state"], "done", "{out}");
    assert!(codes.lock().unwrap().is_empty());
    assert_eq!(posts(&server).await, 1);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_declined_or_unticked_form_submits_nothing() {
    for answer in [None, Some(false)] {
        let server = MockServer::start().await;
        enrolled(&server).await;
        accepting_folder(&server, 10).await;
        let (dir, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (opts, codes) = opts_codes();
        let client = connect_with(manager(&server, dir.path()), opts, FormClient(answer)).await;
        let (_, args) = submit_args(work.path(), "verslag.pdf");
        let out = structured(&call(&client, "bs_submit", args).await).clone();
        assert_eq!(out["state"], "cancelled", "{out}");
        assert!(codes.lock().unwrap().is_empty());
        assert_eq!(posts(&server).await, 0);
        client.cancel().await.unwrap();
    }
}

#[tokio::test]
async fn a_wrong_reused_or_mismatched_code_submits_nothing() {
    let server = MockServer::start().await;
    enrolled(&server).await;
    accepting_folder(&server, 100).await;
    let (dir, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (opts, codes) = opts_codes();
    let client = connect_with(manager(&server, dir.path()), opts, ()).await;
    let (_, args) = submit_args(work.path(), "verslag.pdf");
    let (_, other) = submit_args(work.path(), "ander.pdf");
    let code = || codes.lock().unwrap().last().unwrap().code.clone();

    // a code for another file
    call(&client, "bs_submit", args.clone()).await;
    let mut wrong = other.clone();
    wrong["confirm_token"] = json!(code());
    error_text(&call(&client, "bs_submit", wrong).await);
    // a code nobody issued
    call(&client, "bs_submit", args.clone()).await;
    let mut guess = args.clone();
    guess["confirm_token"] = json!(if code() == "0000" { "1111" } else { "0000" });
    error_text(&call(&client, "bs_submit", guess).await);
    // the failed guess used up the real code too
    let mut used = args.clone();
    used["confirm_token"] = json!(code());
    error_text(&call(&client, "bs_submit", used).await);
    assert_eq!(posts(&server).await, 0);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_used_code_cannot_submit_twice() {
    let server = MockServer::start().await;
    enrolled(&server).await;
    // the folder keeps listing no submission, so the same preview comes back
    accepting_folder(&server, 100).await;
    Mock::given(method("POST"))
        .and(path(format!(
            "{LE}/dropbox/folders/179673/submissions/mysubmissions/"
        )))
        .respond_with(ResponseTemplate::new(403).set_body_string("no"))
        .with_priority(1)
        .mount(&server)
        .await;
    let (dir, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (opts, codes) = opts_codes();
    let client = connect_with(manager(&server, dir.path()), opts, ()).await;
    let (_, args) = submit_args(work.path(), "verslag.pdf");
    call(&client, "bs_submit", args.clone()).await;
    let mut confirmed = args.clone();
    confirmed["confirm_token"] = json!(codes.lock().unwrap()[0].code.clone());
    // Brightspace refuses: the one POST happened
    error_text(&call(&client, "bs_submit", confirmed.clone()).await);
    assert_eq!(posts(&server).await, 1);
    // the same code again: used up, no second POST
    let text = error_text(&call(&client, "bs_submit", confirmed).await);
    assert!(text.contains("unknown or was already used"), "{text}");
    assert_eq!(posts(&server).await, 1);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_folder_that_takes_no_submission_is_refused_without_a_code() {
    let server = MockServer::start().await;
    enrolled(&server).await;
    let mut closed: Value =
        serde_json::from_str(&fixture("dropbox_folders.json", &server.uri())).unwrap();
    for f in closed.as_array_mut().unwrap() {
        f["Availability"] = json!({"StartDate": null, "EndDate": "2026-12-01T00:00:00.000Z"});
    }
    Mock::given(method("GET"))
        .and(path(format!("{LE}/dropbox/folders/")))
        .respond_with(json_body(closed.to_string()))
        .with_priority(1)
        .mount(&server)
        .await;
    accepting_folder(&server, 100).await;
    let (dir, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (opts, codes) = opts_codes();
    let client = connect_with(manager(&server, dir.path()), opts, ()).await;
    let (_, args) = submit_args(work.path(), "verslag.pdf");
    let text = error_text(&call(&client, "bs_submit", args).await);
    assert!(text.contains("is closed"), "{text}");
    assert!(codes.lock().unwrap().is_empty());
    assert_eq!(posts(&server).await, 0);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn an_unconfirmed_submission_is_an_error_naming_bs_assignments() {
    let server = MockServer::start().await;
    enrolled(&server).await;
    accepting_folder(&server, 100).await;
    Mock::given(method("POST"))
        .and(path(format!(
            "{LE}/dropbox/folders/179673/submissions/mysubmissions/"
        )))
        .respond_with(ResponseTemplate::new(500))
        .with_priority(1)
        .mount(&server)
        .await;
    let (dir, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let client = connect_with(
        manager(&server, dir.path()),
        opts_codes().0,
        FormClient(Some(true)),
    )
    .await;
    let (_, args) = submit_args(work.path(), "verslag.pdf");
    let text = error_text(&call(&client, "bs_submit", args).await);
    assert!(text.contains("bs_assignments"), "{text}");
    assert_eq!(posts(&server).await, 1);
    client.cancel().await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn a_symlink_to_the_servers_own_files_is_refused() {
    let server = MockServer::start().await;
    let dir = tempfile::tempdir().unwrap();
    let client = connect(manager(&server, dir.path())).await;
    let own = dir.path().join("session.json");
    std::fs::write(&own, b"x").unwrap();
    let work = tempfile::tempdir().unwrap();
    let link = work.path().join("verslag.pdf");
    std::os::unix::fs::symlink(&own, &link).unwrap();
    let text = error_text(
        &call(
            &client,
            "bs_submit",
            json!({ "course": "202642", "folder": 179673, "path": link.to_string_lossy() }),
        )
        .await,
    );
    assert!(text.contains("own directory"), "{text}");
    assert!(server.received_requests().await.unwrap().is_empty());
    client.cancel().await.unwrap();
}
