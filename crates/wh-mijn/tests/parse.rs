//! The envelope check and the pure conversions on the anonymised fixtures.

use wh_mijn::graphql::{
    AnnouncementsData, CourseResultsData, MeData, MessagesData, NewsData, ProgressData,
    ScheduleData, TestResultsData, decode,
};
use wh_mijn::{ActivityKind, MijnError, NewsKind, parse};

fn fixture(name: &str) -> String {
    let p = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{p}: {e}"))
}

#[test]
fn me_gives_the_windesheim_id() {
    let me: MeData = decode("me", &fixture("me.json")).unwrap();
    assert_eq!(me.me.profile.windesheim_id, "s1234567");
}

#[test]
fn lessons_and_holidays_become_activities_in_local_time() {
    let data: ScheduleData = decode("schedule", &fixture("schedule.json")).unwrap();
    let all: Vec<_> = data
        .schedule
        .into_iter()
        .map(|a| parse::activity(a).unwrap().unwrap())
        .collect();
    assert_eq!(all.len(), 5);
    let first = &all[0];
    assert_eq!(first.kind, ActivityKind::Lesson);
    assert_eq!(first.title, "BC1 3.2a");
    assert_eq!(first.starts_at.as_deref(), Some("2026-12-01T10:30"));
    assert_eq!(first.ends_at.as_deref(), Some("2026-12-01T12:30"));
    assert_eq!(first.location.as_deref(), Some("T4.03"));
    assert_eq!(first.teachers, vec!["AB Docent"]);
    assert_eq!(first.groups, vec!["ICTBC1x"]);
    assert_eq!(first.course_code.as_deref(), Some("V.ICTBC1"));
    // the comment only repeats the title
    assert_eq!(first.note, None);
    let holiday = &all[4];
    assert_eq!(holiday.kind, ActivityKind::Holiday);
    assert_eq!(holiday.title, "Kerstvakantie");
    assert!(holiday.teachers.is_empty() && holiday.location.is_none());
}

#[test]
fn tests_and_other_kinds_take_their_own_names_and_places() {
    let data: ScheduleData = decode("schedule", &fixture("schedule_synthetic.json")).unwrap();
    let all: Vec<_> = data
        .schedule
        .into_iter()
        .map(|a| parse::activity(a).unwrap().unwrap())
        .collect();
    assert_eq!(all[0].kind, ActivityKind::Test);
    assert_eq!(all[0].title, "Kennistoets BC1");
    assert_eq!(all[0].location.as_deref(), Some("G1 en G2 (Zwolle)"));
    assert_eq!(all[1].kind, ActivityKind::Lesson);
    assert_eq!(all[1].title, "Werkcollege netwerken");
    assert_eq!(all[1].teachers, vec!["EF Docent"]);
    assert_eq!(all[1].location.as_deref(), Some("T4.03 (Zwolle)"));
    assert_eq!(all[2].kind, ActivityKind::Counselling);
    assert_eq!(all[2].location, None);
}

#[test]
fn an_unknown_union_member_is_left_out_and_a_missing_id_is_a_change() {
    let data: ScheduleData = decode(
        "schedule",
        r#"{"data":{"schedule":[{"__typename":"NewActivity"}]}}"#,
    )
    .unwrap();
    let a = data.schedule.into_iter().next().unwrap();
    assert_eq!(parse::activity(a), Ok(None));
    let data: ScheduleData = decode(
        "schedule",
        r#"{"data":{"schedule":[{"__typename":"HolidayActivity"}]}}"#,
    )
    .unwrap();
    let a = data.schedule.into_iter().next().unwrap();
    assert!(matches!(
        parse::activity(a),
        Err(MijnError::SiteChanged {
            what: "schedule",
            ..
        })
    ));
}

#[test]
fn study_progress_course_and_test_results() {
    let p: ProgressData = decode("study progress", &fixture("study_progress.json")).unwrap();
    let s = parse::study(p.study_progress_wos.into_iter().next().unwrap());
    assert_eq!((s.isat_code.as_str(), s.ects_total), ("30020", 240));
    assert_eq!(s.propaedeutic_ects_total, 60);

    let c: CourseResultsData = decode("course results", &fixture("course_results.json")).unwrap();
    let c = parse::course_result(c.course_results.into_iter().next().unwrap(), "30020");
    assert_eq!(c.id, "V.ICTBC1");
    assert_eq!((c.grade, c.status, c.tested_on), (None, None, None));
    assert_eq!(c.ects, 30);

    let t: TestResultsData = decode("test results", &fixture("test_results.json")).unwrap();
    let t: Vec<_> = t
        .test_results
        .into_iter()
        .map(|t| parse::test_result(t).unwrap())
        .collect();
    assert_eq!(t[0].grade, "7,5");
    assert_eq!(t[0].tested_on.as_deref(), Some("2026-11-06"));
    assert_eq!(t[0].modified_at.as_deref(), Some("2026-11-20T15:05"));
    assert_eq!(t[0].course_code.as_deref(), Some("V.ICTBC1"));
    assert_eq!(t[1].modified_at, None);
}

#[test]
fn news_announcements_and_messages() {
    let n: NewsData = decode("news", &fixture("news.json")).unwrap();
    let n: Vec<_> = n
        .news
        .into_iter()
        .map(|n| parse::news(n).unwrap())
        .collect();
    assert_eq!(n[0].kind, NewsKind::News);
    assert_eq!(n[0].title, "Voorbeeldnieuws 1");
    assert_eq!(
        n[0].text.as_deref(),
        Some("Synthetische inleiding van dit nieuwsbericht.")
    );
    assert!(n[0].url.as_deref().unwrap().starts_with("https://"));

    let a: AnnouncementsData = decode("announcements", &fixture("announcements.json")).unwrap();
    let a = a.announcements.unwrap();
    assert!(a.page_info.has_next_page);
    let a: Vec<_> = a
        .items
        .unwrap()
        .into_iter()
        .flatten()
        .map(|a| parse::announcement(a).unwrap())
        .collect();
    assert_eq!(
        a[0].text.as_deref(),
        Some("Synthetische mededeling 1. Tweede regel.")
    );
    assert_eq!(a[0].category.as_deref(), Some("Huishoudelijk"));

    let m: MessagesData = decode("messages", &fixture("user_messages.json")).unwrap();
    let m = parse::message(m.user_messages.into_iter().next().unwrap())
        .unwrap()
        .unwrap();
    assert_eq!((m.kind, m.read), (NewsKind::Message, Some(false)));
    assert_eq!(m.category.as_deref(), Some("TestResultNew"));
    assert_eq!(m.published_at.as_deref(), Some("2026-11-20T15:06"));
}

#[test]
fn graphql_errors_are_typed() {
    let e = decode::<serde_json::Value>("testResultsOrw", &fixture("error_authorization.json"));
    assert_eq!(
        e,
        Err(MijnError::NotAuthorized {
            what: "testResultsOrw"
        })
    );
    match decode::<serde_json::Value>("me", &fixture("error_outdated.json")) {
        Err(MijnError::Outdated(text)) => assert!(text.contains("verouderd"), "{text}"),
        other => panic!("{other:?}"),
    }
    match decode::<serde_json::Value>("messages", &fixture("error_argument_null.json")) {
        Err(MijnError::Graphql { code, message, .. }) => {
            assert_eq!(code, "ARGUMENT_NULL");
            assert_eq!(message, "Er is een onverwachte fout opgetreden.");
        }
        other => panic!("{other:?}"),
    }
    // a validation error has no `path`: the query no longer fits the API
    assert!(matches!(
        decode::<serde_json::Value>("me", &fixture("error_validation.json")),
        Err(MijnError::SiteChanged { what: "me", detail }) if detail.contains("FIELDS_ON_CORRECT_TYPE")
    ));
    assert!(matches!(
        decode::<MeData>("me", "<html>"),
        Err(MijnError::SiteChanged { what: "me", .. })
    ));
    assert!(matches!(
        decode::<MeData>("me", r#"{"data":{"me":{}}}"#),
        Err(MijnError::SiteChanged { what: "me", .. })
    ));
}

#[test]
fn a_query_the_api_no_longer_accepts_is_a_changed_api() {
    // a validation error (no `path`) means the query itself no longer fits the schema
    match decode::<serde_json::Value>("me", &fixture("error_validation.json")) {
        Err(MijnError::SiteChanged { what: "me", detail }) => {
            assert!(detail.contains("FIELDS_ON_CORRECT_TYPE"), "{detail}");
            assert!(detail.contains("Cannot query field"), "{detail}");
        }
        other => panic!("{other:?}"),
    }
    // an error without `path` and without a code is a changed API as well
    let e = decode::<serde_json::Value>("news", r#"{"errors":[{"message":"Syntax Error"}]}"#);
    assert!(
        matches!(&e, Err(MijnError::SiteChanged { what: "news", .. })),
        "{e:?}"
    );
}

#[test]
fn an_unreadable_time_is_a_changed_site_not_raw_text() {
    assert_eq!(
        parse::local("news", Some("morgen")),
        Err(MijnError::SiteChanged {
            what: "news",
            detail: "unknown time format \"morgen\"".into()
        })
    );
    assert_eq!(parse::local("news", Some(" ")), Ok(None));
    assert_eq!(parse::local("news", None), Ok(None));
    let n: NewsData = decode(
        "news",
        r#"{"data":{"news":[{"id":"1","title":"T","publicationDate":"gisteren","urgent":false}]}}"#,
    )
    .unwrap();
    let e = parse::news(n.news.into_iter().next().unwrap()).unwrap_err();
    assert!(
        matches!(e, MijnError::SiteChanged { what: "news", .. }),
        "{e:?}"
    );
}

#[test]
fn summer_time_is_two_hours_ahead_of_utc() {
    assert_eq!(
        parse::local("schedule", Some("2026-07-01T08:30:00Z"))
            .unwrap()
            .as_deref(),
        Some("2026-07-01T10:30")
    );
    // the night of the change to winter time (2026-10-25 03:00 → 02:00)
    assert_eq!(
        parse::local("schedule", Some("2026-10-25T00:30:00Z"))
            .unwrap()
            .as_deref(),
        Some("2026-10-25T02:30")
    );
    assert_eq!(
        parse::local("schedule", Some("2026-10-25T01:30:00Z"))
            .unwrap()
            .as_deref(),
        Some("2026-10-25T02:30")
    );
}

#[test]
fn duplicate_places_and_teachers_are_listed_once() {
    let data: ScheduleData = decode(
        "schedule",
        r#"{"data":{"schedule":[{"__typename":"OrwEducationalActivity","activityId":"a1",
        "startTime":"2026-12-01T09:30:00Z","endTime":"2026-12-01T11:30:00Z","room":"T4.03",
        "lecturerRefs":[{"lecturerName":"AB Docent"},{"lecturerName":"CD Docent"},{"lecturerName":"AB Docent"}],
        "locations":[{"locationName":"T4.03"},{"locationName":"G1"},{"locationName":"T4.03"}],
        "classCode":"ICTBC1x, ICTBC1d, ICTBC1x"}]}}"#,
    )
    .unwrap();
    let a = parse::activity(data.schedule.into_iter().next().unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(a.teachers, vec!["AB Docent", "CD Docent"]);
    assert_eq!(a.location.as_deref(), Some("T4.03, G1"));
    assert_eq!(a.groups, vec!["ICTBC1x", "ICTBC1d"]);
}
