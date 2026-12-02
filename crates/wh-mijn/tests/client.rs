//! The mijn.windesheim client against wiremock: headers, variables, the WOS query chain, paging,
//! errors and the token renewal on 401.

mod common;

use common::{API, answer, bodies, client, fixture, json};
use serde_json::json;
use wh_mijn::{ActivityKind, MijnError, NewsKind};
use wh_session::Renewal;
use wiremock::matchers::{body_string_contains, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

#[tokio::test]
async fn schedule_sends_token_version_and_the_local_week_in_utc() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(API))
        .and(header("authorization", "Bearer AT"))
        .and(header("x-app-version", "3.0.0"))
        .and(body_string_contains("query Schedule"))
        .respond_with(json(fixture("schedule.json")))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let answer = client(&server, dir.path())
        .schedule(None, None)
        .await
        .unwrap();
    assert_eq!(answer.renewal, Renewal::None);
    let s = answer.result.unwrap();
    assert_eq!(
        (s.from.as_str(), s.to.as_str()),
        ("2026-12-02", "2026-12-08")
    );
    assert_eq!(s.activities.len(), 5);
    assert_eq!(
        s.activities[0].starts_at.as_deref(),
        Some("2026-12-01T10:30")
    );
    assert!(s.unknown_kinds.is_empty());
    let sent = bodies(&server).await;
    assert_eq!(
        sent[0]["variables"],
        json!({
            "from": "2026-12-01T23:00:00.000Z",
            "to": "2026-12-08T23:00:00.000Z",
            "sources": "All"
        })
    );
    let origin = server.received_requests().await.unwrap()[0]
        .headers
        .get("origin")
        .map(|v| v.to_str().unwrap().to_owned());
    assert_eq!(origin.as_deref(), Some(server.uri().as_str()));
}

#[tokio::test]
async fn a_bad_schedule_range_asks_nothing() {
    let server = MockServer::start().await;
    let dir = tempfile::tempdir().unwrap();
    let c = client(&server, dir.path());
    for (from, to, want) in [
        (Some("2-12-2026"), None, "not a date"),
        (Some("2026-12-10"), Some("2026-12-01"), "before"),
        (Some("2026-01-01"), Some("2026-12-31"), "at most 92 days"),
    ] {
        let e = c.schedule(from, to).await.unwrap().result.unwrap_err();
        assert!(
            matches!(&e, MijnError::Invalid(m) if m.contains(want)),
            "{e:?}"
        );
    }
    assert!(server.received_requests().await.unwrap().is_empty());
}

async fn wos(server: &MockServer) {
    answer(server, "query Me {", "me.json").await;
    answer(server, "query Progress", "study_progress.json").await;
    answer(server, "query Courses", "course_results.json").await;
    answer(server, "query Tests", "test_results.json").await;
    answer(server, "query Latest", "latest_test_results.json").await;
}

#[tokio::test]
async fn official_results_follow_the_wos_chain_and_remember_the_id() {
    let server = MockServer::start().await;
    wos(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let c = client(&server, dir.path());
    let r = c.official_results(None).await.unwrap().result.unwrap();
    assert_eq!(r.courses.len(), 1);
    assert_eq!(r.courses[0].isat_code, "30020");
    assert_eq!(r.tests.len(), 2);
    assert_eq!(r.latest.len(), 1);
    let sent = bodies(&server).await;
    let tests = sent
        .iter()
        .find(|b| b["query"].as_str().unwrap().contains("query Tests"))
        .unwrap();
    assert_eq!(
        tests["variables"],
        json!({ "id": "s1234567", "isat": "30020", "course": "V.ICTBC1" })
    );
    // a second call asks `me` no more
    let progress = c.study_progress().await.unwrap().result.unwrap();
    assert_eq!(progress[0].ects_total, 240);
    let me_calls = bodies(&server)
        .await
        .iter()
        .filter(|b| b["query"].as_str().unwrap().contains("query Me {"))
        .count();
    assert_eq!(me_calls, 1);
}

#[tokio::test]
async fn an_unknown_course_names_the_courses() {
    let server = MockServer::start().await;
    wos(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let e = client(&server, dir.path())
        .official_results(Some("wiskunde"))
        .await
        .unwrap()
        .result
        .unwrap_err();
    assert!(
        matches!(&e, MijnError::NotFound(m) if m.contains("Basisconcepten ICT 1 (V.ICTBC1)")),
        "{e:?}"
    );
    let r = client(&server, dir.path())
        .official_results(Some("ictbc1"))
        .await
        .unwrap()
        .result
        .unwrap();
    assert_eq!(r.courses.len(), 1);
}

#[tokio::test]
async fn news_reads_every_announcement_page_and_the_messages() {
    let server = MockServer::start().await;
    answer(&server, "query News", "news.json").await;
    Mock::given(method("POST"))
        .and(path(API))
        .and(body_string_contains("query Announcements"))
        .and(body_string_contains("\"after\":null"))
        .respond_with(json(fixture("announcements.json")))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(API))
        .and(body_string_contains("V0RILkFOTi0xNDg="))
        .respond_with(json(fixture("announcements_page2.json")))
        .mount(&server)
        .await;
    answer(&server, "query Me {", "me.json").await;
    answer(&server, "query Messages", "user_messages.json").await;
    let dir = tempfile::tempdir().unwrap();
    let c = client(&server, dir.path());
    let all = c.news(None, None).await.unwrap().result.unwrap().items;
    assert_eq!(all.len(), 2 + 3 + 1);
    assert!(
        all.windows(2)
            .all(|w| w[0].published_at >= w[1].published_at)
    );
    let since = c
        .news(None, Some("2026-11-27"))
        .await
        .unwrap()
        .result
        .unwrap()
        .items;
    assert!(
        since
            .iter()
            .all(|i| i.published_at.as_deref() >= Some("2026-11-27"))
    );
    assert!(!since.iter().any(|i| i.kind == NewsKind::Message));
    let before = server.received_requests().await.unwrap().len();
    let only = c
        .news(Some(NewsKind::News), None)
        .await
        .unwrap()
        .result
        .unwrap()
        .items;
    assert!(only.iter().all(|i| i.kind == NewsKind::News));
    assert_eq!(server.received_requests().await.unwrap().len(), before + 1);
}

#[tokio::test]
async fn graphql_errors_reach_the_caller() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(API))
        .respond_with(json(fixture("error_outdated.json")))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let e = client(&server, dir.path())
        .me()
        .await
        .unwrap()
        .result
        .unwrap_err();
    assert!(matches!(e, MijnError::Outdated(_)), "{e:?}");
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(API))
        .respond_with(ResponseTemplate::new(502).set_body_string("Bad Gateway"))
        .mount(&server)
        .await;
    let e = client(&server, dir.path())
        .me()
        .await
        .unwrap()
        .result
        .unwrap_err();
    assert_eq!(
        e,
        MijnError::Upstream {
            status: 502,
            what: "me"
        }
    );
}

#[tokio::test]
async fn a_401_renews_the_token_once_and_retries() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(API))
        .and(header("authorization", "Bearer AT"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/tenant/oauth2/v2.0/token"))
        .and(body_string_contains("refresh_token=rt"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "AT2", "refresh_token": "rt", "expires_in": 3600, "scope": "s"
        })))
        .expect(1)
        .mount(&server)
        .await;
    for (needle, name) in [
        ("query Me {", "me.json"),
        ("query Progress", "study_progress.json"),
    ] {
        Mock::given(method("POST"))
            .and(path(API))
            .and(header("authorization", "Bearer AT2"))
            .and(body_string_contains(needle))
            .respond_with(json(fixture(name)))
            .mount(&server)
            .await;
    }
    let dir = tempfile::tempdir().unwrap();
    let answer = client(&server, dir.path()).study_progress().await.unwrap();
    assert_eq!(answer.renewal, Renewal::Silent);
    assert_eq!(answer.result.unwrap()[0].isat_code, "30020");
}

#[tokio::test]
async fn kinds_of_activity_are_named() {
    let server = MockServer::start().await;
    answer(&server, "query Schedule", "schedule_synthetic.json").await;
    let dir = tempfile::tempdir().unwrap();
    let s = client(&server, dir.path())
        .schedule(Some("2027-01-18"), Some("2027-01-31"))
        .await
        .unwrap()
        .result
        .unwrap();
    let kinds: Vec<ActivityKind> = s.activities.iter().map(|a| a.kind).collect();
    assert_eq!(
        kinds,
        vec![
            ActivityKind::Test,
            ActivityKind::Lesson,
            ActivityKind::Counselling
        ]
    );
}

#[tokio::test]
async fn unknown_kinds_are_named_once_and_left_out() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(API))
        .and(body_string_contains("query Schedule"))
        .respond_with(json(
            r#"{"data":{"schedule":[{"__typename":"StudentJourneyActivity"},
            {"__typename":"HolidayActivity","activityId":"h1","startTime":"2026-12-24T23:00:00Z",
            "endTime":"2026-12-25T23:00:00Z","studyActivity":"Kerstvakantie","source":"HOLIDAY"},
            {"__typename":"StudentJourneyActivity"},{"__typename":"OtherActivity"}]}}"#
                .to_owned(),
        ))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let s = client(&server, dir.path())
        .schedule(Some("2026-12-21"), Some("2026-12-27"))
        .await
        .unwrap()
        .result
        .unwrap();
    assert_eq!(s.activities.len(), 1);
    assert_eq!(
        s.unknown_kinds,
        vec!["StudentJourneyActivity", "OtherActivity"]
    );
}

#[tokio::test]
async fn a_message_without_id_is_left_out_with_a_note() {
    let server = MockServer::start().await;
    answer(&server, "query Me {", "me.json").await;
    Mock::given(method("POST"))
        .and(path(API))
        .and(body_string_contains("query Messages"))
        .respond_with(json(
            r#"{"data":{"userMessages":[
            {"userMessageId":"m1","communicationSubject":"TestResultNew","createdAt":"2026-11-20T14:06:00Z","title":"A","message":"x","read":false},
            {"userMessageId":null,"communicationSubject":null,"createdAt":"2026-11-21T14:06:00Z","title":"B","message":"y","read":true}]}}"#
                .to_owned(),
        ))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let news = client(&server, dir.path())
        .news(Some(NewsKind::Message), None)
        .await
        .unwrap()
        .result
        .unwrap();
    let ids: Vec<&str> = news.items.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(ids, vec!["m1"]);
    assert_eq!(news.notes.len(), 1, "{:?}", news.notes);
    assert!(news.notes[0].contains("without an id"), "{:?}", news.notes);
}

#[tokio::test]
async fn hitting_the_news_cap_with_since_says_so() {
    let server = MockServer::start().await;
    let items: Vec<serde_json::Value> = (0..20)
        .map(|i| {
            json!({ "id": format!("n{i}"), "title": format!("Nieuws {i}"),
                    "publicationDate": format!("2026-11-{:02}T09:00:00Z", 30 - i), "urgent": false })
        })
        .collect();
    Mock::given(method("POST"))
        .and(path(API))
        .and(body_string_contains("query News"))
        .respond_with(json(json!({ "data": { "news": items } }).to_string()))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let c = client(&server, dir.path());
    let news = c
        .news(Some(NewsKind::News), Some("2026-11-01"))
        .await
        .unwrap()
        .result
        .unwrap();
    assert_eq!(news.items.len(), 20);
    assert!(
        news.notes.iter().any(|n| n.contains("newest 20")),
        "{:?}",
        news.notes
    );
    // a `since` within the 20 items: nothing was cut
    let news = c
        .news(Some(NewsKind::News), Some("2026-11-25"))
        .await
        .unwrap()
        .result
        .unwrap();
    assert!(news.notes.is_empty(), "{:?}", news.notes);
}

#[tokio::test]
async fn only_the_kinds_asked_for_are_read() {
    let server = MockServer::start().await;
    answer(&server, "query News", "news.json").await;
    answer(&server, "query Announcements", "announcements_page2.json").await;
    let dir = tempfile::tempdir().unwrap();
    let news = client(&server, dir.path())
        .news_of(&[NewsKind::News, NewsKind::Announcement], None)
        .await
        .unwrap()
        .result
        .unwrap();
    assert!(news.items.iter().all(|i| i.kind != NewsKind::Message));
    let sent = bodies(&server).await;
    assert!(
        !sent
            .iter()
            .any(|b| b["query"].as_str().unwrap().contains("query Me {")
                || b["query"].as_str().unwrap().contains("query Messages")),
        "{sent:?}"
    );
}
