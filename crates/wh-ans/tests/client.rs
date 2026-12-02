//! The Ans client against wiremock: reads, routing, paging and the session ladder.

mod common;

use common::{client, fixture, hits, page, redirect, silent_relogin};
use wh_ans::{AnsError, ResultState};
use wh_session::{Renewal, SessionError};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const COURSE: &str = "/universities/178/courses/716245";

#[tokio::test]
async fn courses_come_from_the_course_list() {
    let server = MockServer::start().await;
    page(
        &server,
        "/universities/178/courses",
        fixture("courses.html", &server.uri()),
    )
    .await;
    let dir = tempfile::tempdir().unwrap();
    let answer = client(&server, dir.path()).courses(None).await.unwrap();
    assert_eq!(answer.renewal, Renewal::None);
    let courses = answer.result.unwrap();
    assert_eq!(courses[0].id, 716245);
}

#[tokio::test]
async fn a_school_year_is_a_query_parameter() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/universities/178/courses"))
        .and(query_param("q[year]", "2025"))
        .respond_with(common::html(fixture("courses.html", &server.uri())))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let answer = client(&server, dir.path())
        .courses(Some(2025))
        .await
        .unwrap();
    assert_eq!(answer.result.unwrap().len(), 1);
}

#[tokio::test]
async fn assignments_of_every_page() {
    let server = MockServer::start().await;
    let base = server.uri();
    let first = fixture("assignments.html", &base).replace(
        r#"<div data-js-pagy-load-more=""></div>"#,
        r#"<div data-js-pagy-load-more=""><a href="/universities/178/courses/716245/assignments?page=2">Meer</a></div>"#,
    );
    Mock::given(method("GET"))
        .and(path(format!("{COURSE}/assignments")))
        .and(query_param("page", "2"))
        .respond_with(common::html(fixture("assignments.html", &base)))
        .with_priority(1)
        .mount(&server)
        .await;
    page(&server, &format!("{COURSE}/assignments"), first).await;
    let dir = tempfile::tempdir().unwrap();
    let all = client(&server, dir.path())
        .assignments(716245)
        .await
        .unwrap()
        .result
        .unwrap();
    assert_eq!(all.len(), 58);
    assert_eq!(hits(&server, &format!("{COURSE}/assignments")).await, 2);
}

/// The routing link of the graded assignment opens its uploads page; the result tab leads on.
async fn graded_assignment(server: &MockServer) {
    let base = server.uri();
    Mock::given(method("GET"))
        .and(path("/routing/assignments/1947974"))
        .respond_with(redirect(&format!("{COURSE}/assignments/1947974/uploads")))
        .mount(server)
        .await;
    page(
        server,
        &format!("{COURSE}/assignments/1947974/uploads"),
        fixture("uploads_submitted.html", &base),
    )
    .await;
    page(server, "/results/10000001", fixture("result.html", &base)).await;
    page(
        server,
        &format!("{COURSE}/assignments/1947974/grading/view/20000001"),
        fixture("grading.html", &base),
    )
    .await;
    page(
        server,
        &format!("{COURSE}/assignments/1947974/grading/view/20000002"),
        fixture("grading_comment.html", &base),
    )
    .await;
    page(
        server,
        &format!("{COURSE}/assignments/1947974/results/10000001/files"),
        fixture("result_files.html", &base),
    )
    .await;
}

#[tokio::test]
async fn a_graded_assignment_has_points_levels_comments_and_files() {
    let server = MockServer::start().await;
    graded_assignment(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let r = client(&server, dir.path())
        .result(1947974)
        .await
        .unwrap()
        .result
        .unwrap();
    assert_eq!(r.state, ResultState::Graded);
    assert_eq!(r.title, "Zwolle - Infrastructuur - DP18 - IP Plan");
    assert_eq!(r.uploads.len(), 1);
    let detail = r.result.unwrap();
    assert_eq!(detail.result_id, 10000001);
    assert_eq!(detail.points.unwrap().achieved, "6.0");
    assert_eq!(detail.questions.len(), 2);
    let q1 = &detail.questions[0];
    assert_eq!(q1.code, "1a");
    assert_eq!(q1.score.as_ref().unwrap().achieved, "2");
    assert_eq!(q1.chosen_level.as_deref(), Some("Op niveau"));
    assert_eq!(q1.levels.len(), 5);
    assert_eq!(q1.objectives[0].code, "LUP-RE1-INF");
    let q2 = &detail.questions[1];
    assert_eq!(q2.chosen_level.as_deref(), Some("In ontwikkeling"));
    assert_eq!(
        q2.comments,
        ["Synthetische opmerking van de docent bij dit criterium."]
    );
    assert_eq!(detail.files[0].upload_id, 30000001);
}

#[tokio::test]
async fn one_unreadable_question_does_not_hide_the_result() {
    for broken in [
        // a changed layout
        common::html(
            fixture("grading_comment.html", "http://x").replace("data-js-review-panel", "x"),
        ),
        // a grading view that is gone
        ResponseTemplate::new(404),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path(format!(
                "{COURSE}/assignments/1947974/grading/view/20000002"
            )))
            .respond_with(broken)
            .with_priority(1)
            .mount(&server)
            .await;
        graded_assignment(&server).await;
        let dir = tempfile::tempdir().unwrap();
        let r = client(&server, dir.path())
            .result(1947974)
            .await
            .unwrap()
            .result
            .unwrap();
        assert_eq!(r.state, ResultState::Graded);
        let detail = r.result.unwrap();
        assert_eq!(detail.points.unwrap().achieved, "6.0");
        assert_eq!(detail.files[0].upload_id, 30000001);
        let (q1, q2) = (&detail.questions[0], &detail.questions[1]);
        assert_eq!(q1.chosen_level.as_deref(), Some("Op niveau"));
        assert_eq!(q1.detail_unavailable, None);
        // the result page's points stay; the detail says why it is missing
        assert_eq!(q2.code, "1b");
        assert!(q2.score.is_some());
        assert!(q2.levels.is_empty() && q2.chosen_level.is_none());
        let why = q2.detail_unavailable.as_deref().unwrap();
        assert!(
            why.contains("grading") || why.contains("not found"),
            "{why}"
        );
    }
}

#[tokio::test]
async fn an_open_assignment_has_no_result() {
    let server = MockServer::start().await;
    let base = server.uri();
    Mock::given(method("GET"))
        .and(path("/routing/assignments/1947976"))
        .respond_with(redirect(&format!("{COURSE}/assignments/1947976/uploads")))
        .mount(&server)
        .await;
    page(
        &server,
        &format!("{COURSE}/assignments/1947976/uploads"),
        fixture("uploads_open.html", &base),
    )
    .await;
    let dir = tempfile::tempdir().unwrap();
    let r = client(&server, dir.path())
        .result(1947976)
        .await
        .unwrap()
        .result
        .unwrap();
    assert_eq!(r.state, ResultState::Open);
    assert!(r.result.is_none() && r.uploads.is_empty());
    // a result id in the submit form is no result: nothing else was fetched
    assert_eq!(server.received_requests().await.unwrap().len(), 2);
}

#[tokio::test]
async fn a_digital_test_routes_straight_to_its_result() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/routing/assignments/1973282"))
        .respond_with(redirect("/results/10000006"))
        .mount(&server)
        .await;
    page(
        &server,
        "/results/10000006",
        fixture("result_no_review.html", &server.uri()),
    )
    .await;
    let dir = tempfile::tempdir().unwrap();
    let r = client(&server, dir.path())
        .result(1973282)
        .await
        .unwrap()
        .result
        .unwrap();
    assert_eq!(r.state, ResultState::Submitted);
    assert_eq!(
        r.title,
        "Zwolle - Organisatieprocessen - DP15 - Veranderkundige aanpak"
    );
    let detail = r.result.unwrap();
    assert_eq!(detail.notices, ["Geen toetsinzage"]);
    assert!(detail.questions.is_empty() && detail.files.is_empty());
}

#[tokio::test]
async fn an_assignment_elsewhere_is_unavailable_with_its_landing_path() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/routing/assignments/1947971"))
        .respond_with(redirect("/schoolyear/exams/x/workspaces/new"))
        .mount(&server)
        .await;
    page(
        &server,
        "/schoolyear/exams/x/workspaces/new",
        "<html><head><title>Toets · Zwolle - DP16</title></head><body>Schoolyear</body></html>"
            .into(),
    )
    .await;
    let dir = tempfile::tempdir().unwrap();
    let r = client(&server, dir.path())
        .result(1947971)
        .await
        .unwrap()
        .result
        .unwrap();
    assert_eq!(r.state, ResultState::Unavailable);
    assert_eq!(
        r.landing.as_deref(),
        Some("/schoolyear/exams/x/workspaces/new")
    );
    assert_eq!(r.title, "Zwolle - DP16");
}

#[tokio::test]
async fn a_session_ended_elsewhere_is_renewed_silently_and_reported() {
    let server = MockServer::start().await;
    // the student logged in to Ans in the browser: Ans allows one session per user
    Mock::given(method("GET"))
        .and(path("/universities/178/courses"))
        .respond_with(redirect("/users/sign_in?reason=session_limited"))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    page(
        &server,
        "/universities/178/courses",
        fixture("courses.html", &server.uri()),
    )
    .await;
    silent_relogin(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let answer = client(&server, dir.path()).courses(None).await.unwrap();
    assert_eq!(answer.renewal, Renewal::SilentAnsRelogin);
    assert_eq!(answer.result.unwrap().len(), 1);
    assert_eq!(hits(&server, "/saml/surf/index").await, 1);
    assert_eq!(hits(&server, "/universities/178/courses").await, 2);
}

#[tokio::test]
async fn a_session_that_stays_signed_out_is_signed_out() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/universities/178/courses"))
        .respond_with(redirect("/users/sign_in?reason=session_limited"))
        .mount(&server)
        .await;
    silent_relogin(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let err = client(&server, dir.path()).courses(None).await.unwrap_err();
    assert!(matches!(err.root(), SessionError::SignedOut), "{err:?}");
    assert_eq!(err.renewal(), Renewal::SilentAnsRelogin);
}

#[tokio::test]
async fn a_changed_page_is_site_changed_with_a_saved_outline() {
    let server = MockServer::start().await;
    page(
        &server,
        "/universities/178/courses",
        "<html><body><p>Nieuw ontwerp</p></body></html>".into(),
    )
    .await;
    let dir = tempfile::tempdir().unwrap();
    let answer = client(&server, dir.path()).courses(None).await.unwrap();
    let Err(AnsError::SiteChanged {
        page,
        detail,
        url,
        dump,
    }) = answer.result
    else {
        panic!("{:?}", answer.result)
    };
    assert_eq!(page, "courses");
    assert!(detail.contains("data-js-courses"), "{detail}");
    assert!(url.ends_with("/universities/178/courses"), "{url}");
    let dump = dump.expect("outline saved");
    assert!(dump.starts_with(dir.path().join("debug")), "{dump:?}");
    assert!(
        std::fs::read_to_string(dump)
            .unwrap()
            .contains("Nieuw ontwerp")
    );
}

#[tokio::test]
async fn not_found_and_server_errors_are_ans_answers() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/routing/assignments/1"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/my/schedule"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let c = client(&server, dir.path());
    let err = c.result(1).await.unwrap().result.unwrap_err();
    assert!(
        matches!(err, AnsError::NotFound(ref p) if p == "/routing/assignments/1"),
        "{err}"
    );
    let err = c.schedule(None).await.unwrap().result.unwrap_err();
    assert!(
        matches!(err, AnsError::Upstream { status: 500, .. }),
        "{err}"
    );
}

#[tokio::test]
async fn the_feed_and_the_schedule_take_their_period() {
    let server = MockServer::start().await;
    let base = server.uri();
    Mock::given(method("GET"))
        .and(path("/my/results.turbo_stream"))
        .and(query_param("month", "2026-11-26"))
        .respond_with(common::html(fixture("my_results.turbo_stream.html", &base)))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/my/schedule"))
        .and(query_param("date", "2026-12-08"))
        .respond_with(common::html(fixture("my_schedule.html", &base)))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let c = client(&server, dir.path());
    let feed = c
        .results_feed(Some("2026-11-26"))
        .await
        .unwrap()
        .result
        .unwrap();
    assert_eq!(feed.entries[0].result_id, 10000001);
    let week = c
        .schedule(Some("2026-12-08"))
        .await
        .unwrap()
        .result
        .unwrap();
    assert_eq!(week.week, "Week 49");
}

#[tokio::test]
async fn a_next_page_link_off_ans_is_not_followed() {
    let server = MockServer::start().await;
    let first = fixture("assignments.html", &server.uri()).replace(
        r#"<div data-js-pagy-load-more=""></div>"#,
        r#"<div data-js-pagy-load-more=""><a href="https://evil.example/universities/178/courses/716245/assignments?page=2">Meer</a></div>"#,
    );
    page(&server, &format!("{COURSE}/assignments"), first).await;
    let dir = tempfile::tempdir().unwrap();
    let out = client(&server, dir.path())
        .assignments(716245)
        .await
        .unwrap()
        .result;
    assert!(matches!(out, Err(AnsError::ForeignLink(_))));
    assert_eq!(hits(&server, &format!("{COURSE}/assignments")).await, 1);
}

#[tokio::test]
async fn a_pagination_loop_is_site_changed_not_refused() {
    let server = MockServer::start().await;
    let first = fixture("assignments.html", &server.uri()).replace(
        r#"<div data-js-pagy-load-more=""></div>"#,
        r#"<div data-js-pagy-load-more=""><a href="/universities/178/courses/716245/assignments?page=2">Meer</a></div>"#,
    );
    // every page links to a next page
    page(&server, &format!("{COURSE}/assignments"), first).await;
    let dir = tempfile::tempdir().unwrap();
    let out = client(&server, dir.path())
        .assignments(716245)
        .await
        .unwrap()
        .result;
    assert!(matches!(out, Err(AnsError::SiteChanged { .. })));
    assert_eq!(hits(&server, &format!("{COURSE}/assignments")).await, 20);
}

#[tokio::test]
async fn assignments_by_course_name_or_id() {
    let server = MockServer::start().await;
    let base = server.uri();
    page(
        &server,
        "/universities/178/courses",
        fixture("courses.html", &base),
    )
    .await;
    page(
        &server,
        &format!("{COURSE}/assignments"),
        fixture("assignments.html", &base),
    )
    .await;
    let dir = tempfile::tempdir().unwrap();
    let c = client(&server, dir.path());
    let all = c.find_assignments(None).await.unwrap().result.unwrap();
    assert_eq!(all.len(), 29);
    let by_name = c
        .find_assignments(Some("propedeuse bc1"))
        .await
        .unwrap()
        .result
        .unwrap();
    assert_eq!(by_name.len(), 29);
    let by_id = c
        .find_assignments(Some("716245"))
        .await
        .unwrap()
        .result
        .unwrap();
    assert_eq!(by_id.len(), 29);
    // the course list was read twice (no id given), the assignments three times
    assert_eq!(hits(&server, "/universities/178/courses").await, 2);
    let err = c
        .find_assignments(Some("Wiskunde"))
        .await
        .unwrap()
        .result
        .unwrap_err();
    assert!(
        matches!(err, AnsError::NotFound(ref m) if m.contains("\"wiskunde\"") && m.contains("BC1")),
        "{err}"
    );
}

#[tokio::test]
async fn a_relogin_is_still_reported_when_a_later_course_fails() {
    let server = MockServer::start().await;
    let base = server.uri();
    // the course list needs a silent Ans re-login, then the assignments page loops
    Mock::given(method("GET"))
        .and(path("/universities/178/courses"))
        .respond_with(redirect("/users/sign_in?reason=session_limited"))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    page(
        &server,
        "/universities/178/courses",
        fixture("courses.html", &base),
    )
    .await;
    Mock::given(method("GET"))
        .and(path(format!("{COURSE}/assignments")))
        .respond_with(redirect(&format!("{COURSE}/assignments")))
        .mount(&server)
        .await;
    silent_relogin(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let err = client(&server, dir.path())
        .find_assignments(None)
        .await
        .unwrap_err();
    assert!(matches!(err.root(), SessionError::Http(_)), "{err:?}");
    assert_eq!(err.renewal(), Renewal::SilentAnsRelogin);
}
