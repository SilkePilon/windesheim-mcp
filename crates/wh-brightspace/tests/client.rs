//! The Brightspace client against wiremock: reads, paging, 403 answers and the session ladder.

mod common;

use common::{COURSE, LE, LP, answer, client, enrolled, fixture, forbidden_text, hits, json};
use wh_brightspace::{BsError, Phase, SubmissionState};
use wh_session::{Renewal, SessionError};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

#[tokio::test]
async fn courses_are_the_course_offerings() {
    let server = MockServer::start().await;
    enrolled(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let answer = client(&server, dir.path()).courses(false).await.unwrap();
    assert_eq!(answer.renewal, Renewal::None);
    let courses = answer.result.unwrap();
    assert_eq!(courses.len(), 1);
    assert_eq!(courses[0].id, COURSE);
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests[0].url.query(), Some("orgUnitTypeId=3"));
}

#[tokio::test]
async fn every_page_of_the_enrollments_is_read() {
    let server = MockServer::start().await;
    let base = server.uri();
    let first = fixture("myenrollments.json", &base)
        .replace(r#""HasMoreItems": false"#, r#""HasMoreItems": true"#);
    let second = r#"{"PagingInfo":{"Bookmark":"999","HasMoreItems":false},"Items":[{"OrgUnit":{"Id":300001,"Type":{"Id":3,"Code":"Course Offering","Name":"Course Offering"},"Name":"Aardrijkskunde","Code":null,"HomeUrl":null,"ImageUrl":null},"Access":{"IsActive":false,"StartDate":null,"EndDate":null,"CanAccess":true,"ClasslistRoleName":"Student","LISRoles":[],"LastAccessed":null},"PinDate":null}]}"#;
    Mock::given(method("GET"))
        .and(path(format!("{LP}/enrollments/myenrollments/")))
        .and(query_param("bookmark", "232373"))
        .respond_with(json(second.into()))
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("{LP}/enrollments/myenrollments/")))
        .respond_with(json(first))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let c = client(&server, dir.path());
    let all = c.courses(true).await.unwrap().result.unwrap();
    let names: Vec<&str> = all.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["Aardrijkskunde", "Basisconcepten ICT 1 (26/27)"]);
    // an inactive course only with `all`
    assert_eq!(c.courses(false).await.unwrap().result.unwrap().len(), 1);
}

#[tokio::test]
async fn more_items_without_a_bookmark_is_a_changed_answer() {
    let server = MockServer::start().await;
    let body = fixture("myenrollments.json", &server.uri())
        .replace(r#""HasMoreItems": false"#, r#""HasMoreItems": true"#)
        .replace(r#""Bookmark": "232373""#, r#""Bookmark": null"#);
    Mock::given(method("GET"))
        .and(path(format!("{LP}/enrollments/myenrollments/")))
        .respond_with(json(body))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let e = client(&server, dir.path())
        .courses(false)
        .await
        .unwrap()
        .result
        .unwrap_err();
    assert!(
        matches!(&e, BsError::SiteChanged { what: "enrollments", detail, .. } if detail.contains("bookmark")),
        "{e}"
    );
}

#[tokio::test]
async fn content_of_a_course_and_of_one_module() {
    let server = MockServer::start().await;
    enrolled(&server).await;
    answer(&server, &format!("{LE}/{COURSE}/content/toc"), "toc.json").await;
    let dir = tempfile::tempdir().unwrap();
    let c = client(&server, dir.path());
    let all = c
        .content("basisconcepten", None)
        .await
        .unwrap()
        .result
        .unwrap();
    assert_eq!(all.course_id, COURSE);
    assert!(all.path.is_empty());
    assert_eq!(all.modules[0].title, "September 26/27");
    let one = c
        .content("202642", Some("Casusinformatie"))
        .await
        .unwrap()
        .result
        .unwrap();
    assert_eq!(one.path.last().map(String::as_str), Some("Casusinformatie"));
    assert_eq!(one.topics.len(), 2);
    assert!(one.modules.is_empty());
    let e = c
        .content("wiskunde", None)
        .await
        .unwrap()
        .result
        .unwrap_err();
    assert!(
        matches!(&e, BsError::NotFound(m) if m.contains("Basisconcepten ICT 1 (26/27)")),
        "{e}"
    );
}

#[tokio::test]
async fn assignments_with_submissions_and_feedback() {
    let server = MockServer::start().await;
    enrolled(&server).await;
    let folders = format!("{LE}/{COURSE}/dropbox/folders");
    answer(&server, &format!("{folders}/"), "dropbox_folders.json").await;
    for (id, name) in [
        (179670, "mysubmissions_submitted.json"),
        (179672, "mysubmissions_feedback.json"),
        (179673, "mysubmissions_empty.json"),
        (179674, "mysubmissions_empty.json"),
    ] {
        answer(
            &server,
            &format!("{folders}/{id}/submissions/mysubmissions/"),
            name,
        )
        .await;
    }
    let dir = tempfile::tempdir().unwrap();
    let all = client(&server, dir.path())
        .assignments(None)
        .await
        .unwrap()
        .result
        .unwrap();
    assert_eq!(all.len(), 4);
    let fb = all.iter().find(|a| a.id == 179672).unwrap();
    assert_eq!(fb.course, "Basisconcepten ICT 1 (26/27)");
    assert_eq!(fb.state, SubmissionState::Feedback);
    assert_eq!(fb.phase, Phase::Open);
    assert!(fb.past_due);
    assert!(!fb.submitted_late);
    assert_eq!(
        all.iter()
            .filter(|a| a.state == SubmissionState::NotSubmitted)
            .count(),
        2
    );
}

#[tokio::test]
async fn a_course_without_grades_is_not_an_error() {
    let server = MockServer::start().await;
    enrolled(&server).await;
    let grades = format!("{LE}/{COURSE}/grades/values/myGradeValues/");
    Mock::given(method("GET"))
        .and(path(&grades))
        .respond_with(forbidden_text())
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let answer = client(&server, dir.path()).grades(None).await.unwrap();
    assert_eq!(answer.renewal, Renewal::None);
    let out = answer.result.unwrap();
    assert_eq!(out.len(), 1);
    assert!(!out[0].available);
    assert!(out[0].grades.is_empty());
    // the 403 was checked against whoami, and no re-login happened
    assert_eq!(hits(&server, &format!("{LP}/users/whoami")).await, 1);
    assert_eq!(hits(&server, "/d2l/login").await, 0);
}

#[tokio::test]
async fn grades_of_a_course_with_a_grades_tool() {
    let server = MockServer::start().await;
    enrolled(&server).await;
    answer(
        &server,
        &format!("{LE}/{COURSE}/grades/values/myGradeValues/"),
        "grades.json",
    )
    .await;
    let dir = tempfile::tempdir().unwrap();
    let out = client(&server, dir.path())
        .grades(Some("ICTBC1"))
        .await
        .unwrap()
        .result
        .unwrap();
    assert!(out[0].available);
    assert_eq!(out[0].grades.len(), 2);
}

#[tokio::test]
async fn a_403_without_a_working_whoami_is_a_lost_session() {
    let server = MockServer::start().await;
    // whoami fails once (session gone), then works after the silent re-login
    Mock::given(method("GET"))
        .and(path(format!("{LP}/users/whoami")))
        .respond_with(forbidden_text())
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("{LP}/enrollments/myenrollments/")))
        .respond_with(forbidden_text())
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    enrolled(&server).await;
    common::silent_relogin(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let answer = client(&server, dir.path()).courses(false).await.unwrap();
    assert_eq!(answer.renewal, Renewal::Silent);
    assert_eq!(answer.result.unwrap().len(), 1);
    assert_eq!(hits(&server, "/d2l/login").await, 1);
}

#[tokio::test]
async fn a_lost_session_that_cannot_be_renewed_needs_a_login() {
    let server = MockServer::start().await;
    common::login_needed(&server).await;
    // every API call answers 403, whoami too
    Mock::given(method("GET"))
        .respond_with(forbidden_text())
        .with_priority(10)
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let e = client(&server, dir.path())
        .courses(false)
        .await
        .unwrap_err();
    assert!(matches!(e.root(), SessionError::LoginRequired), "{e}");
}

#[tokio::test]
async fn not_authorized_is_brightspaces_answer() {
    let server = MockServer::start().await;
    enrolled(&server).await;
    Mock::given(method("GET"))
        .and(path(format!("{LE}/{COURSE}/content/toc")))
        .respond_with(
            ResponseTemplate::new(403)
                .insert_header("content-type", "application/json; charset=UTF-8")
                .set_body_string(r#"{"Errors":[{"Message":"Not Authorized"}]}"#),
        )
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let e = client(&server, dir.path())
        .content("202642", None)
        .await
        .unwrap()
        .result
        .unwrap_err();
    assert!(
        matches!(&e, BsError::Forbidden(m) if m.contains("content/toc")),
        "{e}"
    );
    // the body alone proves nothing: one `whoami` confirms the session works
    assert_eq!(hits(&server, &format!("{LP}/users/whoami")).await, 1);
}

#[tokio::test]
async fn not_authorized_with_a_lost_session_is_a_sign_out() {
    let server = MockServer::start().await;
    common::login_needed(&server).await;
    // every API call answers 403 "Not Authorized", whoami too
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(403)
                .insert_header("content-type", "application/json; charset=UTF-8")
                .set_body_string(r#"{"Errors":[{"Message":"Not Authorized"}]}"#),
        )
        .with_priority(10)
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let e = client(&server, dir.path())
        .courses(false)
        .await
        .unwrap_err();
    assert!(matches!(e.root(), SessionError::LoginRequired), "{e}");
}

#[tokio::test]
async fn announcements_newest_first_since_a_date() {
    let server = MockServer::start().await;
    enrolled(&server).await;
    Mock::given(method("GET"))
        .and(path(format!("{LE}/{COURSE}/news/")))
        .and(query_param("since", "2026-10-31T23:00:00.000Z"))
        .respond_with(json(fixture("news.json", &server.uri())))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let c = client(&server, dir.path());
    let out = c
        .announcements(None, Some("2026-11-01"))
        .await
        .unwrap()
        .result
        .unwrap();
    assert_eq!(out.len(), 2);
    assert_eq!(out[0].id, 600001);
    assert_eq!(out[1].id, 600002);
    let e = c
        .announcements(None, Some("gisteren"))
        .await
        .unwrap()
        .result
        .unwrap_err();
    assert!(
        matches!(&e, BsError::Invalid(m) if m.contains("since")),
        "{e}"
    );
}

#[tokio::test]
async fn the_calendar_of_a_date_range() {
    let server = MockServer::start().await;
    enrolled(&server).await;
    let at = format!("{LE}/calendar/events/myEvents/");
    Mock::given(method("GET"))
        .and(path(&at))
        .and(query_param("startDateTime", "2026-10-31T23:00:00.000Z"))
        .and(query_param("endDateTime", "2026-12-01T23:00:00.000Z"))
        .and(query_param("orgUnitIdsCSV", "202642"))
        .respond_with(json(fixture("calendar.json", &server.uri())))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let c = client(&server, dir.path());
    let out = c
        .calendar(Some("2026-11-01"), Some("2026-12-01"))
        .await
        .unwrap()
        .result
        .unwrap();
    assert_eq!(out.len(), 2);
    assert_eq!(out[0].title, "Inleverpunt DP0.3");
    assert!(out[0].starts_at <= out[1].starts_at);
    let e = c
        .calendar(Some("2026-12-01"), Some("2026-11-01"))
        .await
        .unwrap()
        .result
        .unwrap_err();
    assert!(
        matches!(&e, BsError::Invalid(m) if m.contains("before")),
        "{e}"
    );
}

#[tokio::test]
async fn the_calendar_follows_next_pages_on_brightspace_only() {
    let server = MockServer::start().await;
    enrolled(&server).await;
    let at = format!("{LE}/calendar/events/myEvents/");
    let base = server.uri();
    let first = fixture("calendar.json", &base).replace(
        r#""Next": null"#,
        &format!(r#""Next": "{base}{at}?page=2""#),
    );
    Mock::given(method("GET"))
        .and(path(&at))
        .and(query_param("page", "2"))
        .respond_with(json(
            r#"{"Objects":[],"Next":"https://evil.example/x"}"#.into(),
        ))
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(&at))
        .respond_with(json(first))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let e = client(&server, dir.path())
        .calendar(None, None)
        .await
        .unwrap()
        .result
        .unwrap_err();
    assert!(
        matches!(&e, BsError::ForeignLink(l) if l.contains("evil.example")),
        "{e}"
    );
    assert_eq!(hits(&server, &at).await, 2);
}

#[tokio::test]
async fn the_last_calendar_day_ends_at_local_midnight_also_on_a_25_hour_day() {
    let server = MockServer::start().await;
    enrolled(&server).await;
    let at = format!("{LE}/calendar/events/myEvents/");
    // 2026-10-25: the clocks go back, the day has 25 hours (CEST 00:00 = 22:00Z, CET 26th 00:00 = 23:00Z)
    Mock::given(method("GET"))
        .and(path(&at))
        .and(query_param("startDateTime", "2026-10-24T22:00:00.000Z"))
        .and(query_param("endDateTime", "2026-10-25T23:00:00.000Z"))
        .respond_with(json(fixture("calendar.json", &server.uri())))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let out = client(&server, dir.path())
        .calendar(Some("2026-10-25"), Some("2026-10-25"))
        .await
        .unwrap()
        .result
        .unwrap();
    assert_eq!(out.len(), 2);
}

#[tokio::test]
async fn the_default_calendar_range_is_28_local_days() {
    let server = MockServer::start().await;
    enrolled(&server).await;
    let at = format!("{LE}/calendar/events/myEvents/");
    answer(&server, &at, "calendar.json").await;
    let dir = tempfile::tempdir().unwrap();
    client(&server, dir.path())
        .calendar(None, None)
        .await
        .unwrap()
        .result
        .unwrap();
    let requests = server.received_requests().await.unwrap();
    let r = requests.iter().find(|r| r.url.path() == at).unwrap();
    // today = 2026-12-02 (CET) .. 2026-12-29 inclusive
    let q: std::collections::HashMap<_, _> = r.url.query_pairs().into_owned().collect();
    assert_eq!(q["startDateTime"], "2026-12-01T23:00:00.000Z");
    assert_eq!(q["endDateTime"], "2026-12-29T23:00:00.000Z");
}

#[tokio::test]
async fn a_whoami_that_fails_with_a_server_error_is_not_a_lost_session() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("{LP}/users/whoami")))
        .respond_with(ResponseTemplate::new(503))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("{LP}/enrollments/myenrollments/")))
        .respond_with(forbidden_text())
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let e = client(&server, dir.path())
        .courses(false)
        .await
        .unwrap()
        .result
        .unwrap_err();
    assert!(matches!(&e, BsError::Upstream { status: 503, .. }), "{e}");
    assert_eq!(hits(&server, "/d2l/login").await, 0);
}

#[tokio::test]
async fn one_unreadable_folder_does_not_fail_the_others() {
    let server = MockServer::start().await;
    enrolled(&server).await;
    let folders = format!("{LE}/{COURSE}/dropbox/folders");
    answer(&server, &format!("{folders}/"), "dropbox_folders.json").await;
    for (id, name) in [
        (179670, "mysubmissions_submitted.json"),
        (179672, "mysubmissions_feedback.json"),
        (179673, "mysubmissions_empty.json"),
    ] {
        answer(
            &server,
            &format!("{folders}/{id}/submissions/mysubmissions/"),
            name,
        )
        .await;
    }
    Mock::given(method("GET"))
        .and(path(format!("{folders}/179674/submissions/mysubmissions/")))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let all = client(&server, dir.path())
        .assignments(None)
        .await
        .unwrap()
        .result
        .unwrap();
    assert_eq!(all.len(), 4);
    let bad = all.iter().find(|a| a.id == 179674).unwrap();
    assert_eq!(bad.state, SubmissionState::Unknown);
    assert!(bad.note.as_deref().unwrap().contains("not readable"));
    assert_eq!(all.iter().filter(|a| a.note.is_none()).count(), 3);
}

#[tokio::test]
async fn an_all_digit_argument_that_is_no_id_matches_names_and_codes() {
    let server = MockServer::start().await;
    enrolled(&server).await;
    answer(&server, &format!("{LE}/{COURSE}/content/toc"), "toc.json").await;
    let dir = tempfile::tempdir().unwrap();
    // "26" is part of "(26/27)", not a course id
    let c = client(&server, dir.path())
        .content("26", None)
        .await
        .unwrap()
        .result
        .unwrap();
    assert_eq!(c.course_id, COURSE);
}
