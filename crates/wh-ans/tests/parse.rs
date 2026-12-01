//! Parsers on the anonymised fixtures (`tests/fixtures/README.md`).

use wh_ans::{Phase, parse};

fn fixture(name: &str) -> String {
    let p = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{p}: {e}"))
}

#[test]
fn courses_of_the_current_year() {
    let courses = parse::courses(&fixture("courses.html")).unwrap();
    assert_eq!(courses.len(), 1);
    assert_eq!(courses[0].id, 716245);
    assert_eq!(courses[0].name, "TN ICT Propedeuse BC1 september 26/27");
}

#[test]
fn a_page_without_a_course_list_is_a_parse_error() {
    let err = parse::courses(&fixture("assignments.html")).unwrap_err();
    assert_eq!(err.page, "courses");
    assert!(err.missing.contains("data-js-courses"), "{err}");
}

#[test]
fn assignments_with_kind_status_dates_and_location() {
    let page = parse::assignments(&fixture("assignments.html")).unwrap();
    assert_eq!(page.assignments.len(), 29);
    assert_eq!(page.next_page, None);
    let dp18 = page.assignments.iter().find(|a| a.id == 1947974).unwrap();
    assert_eq!(dp18.course_id, 716245);
    assert_eq!(dp18.course, "TN ICT Propedeuse BC1 september 26/27");
    assert_eq!(dp18.title, "Zwolle - Infrastructuur - DP18 - IP Plan");
    assert_eq!(dp18.kind.as_deref(), Some("Inleveropdracht"));
    assert_eq!(dp18.ans_status.as_deref(), Some("Bezig"));
    assert_eq!(
        dp18.dates.as_deref(),
        Some("30 nov, 2026, 09:00-15 dec, 2026, 17:00")
    );
    assert_eq!(dp18.starts_at.as_deref(), Some("2026-11-30T09:00"));
    assert_eq!(dp18.ends_at.as_deref(), Some("2026-12-15T17:00"));
    assert_eq!(dp18.location, None);

    let km1 = page.assignments.iter().find(|a| a.id == 1866003).unwrap();
    assert_eq!(km1.kind.as_deref(), Some("Digitale toets"));
    assert_eq!(km1.ans_status, None);
    assert_eq!(km1.location.as_deref(), Some("Zwolle TC computers"));
    assert_eq!(km1.ends_at.as_deref(), Some("2026-09-07T12:35"));

    assert_eq!(
        page.assignments
            .iter()
            .filter(|a| a.ans_status.is_some())
            .count(),
        4
    );
    assert!(page.assignments.iter().all(|a| a.ends_at.is_some()));
}

#[test]
fn phases_follow_the_dates() {
    let page = parse::assignments(&fixture("assignments.html")).unwrap();
    let dp18 = page.assignments.iter().find(|a| a.id == 1947974).unwrap();
    assert_eq!(dp18.phase("2026-11-29T23:59"), Phase::Upcoming);
    assert_eq!(dp18.phase("2026-11-30T09:00"), Phase::Open);
    assert_eq!(dp18.phase("2026-12-15T16:59"), Phase::Open);
    assert_eq!(dp18.phase("2026-12-15T17:00"), Phase::Closed);
    let mut undated = dp18.clone();
    undated.starts_at = None;
    undated.ends_at = None;
    assert_eq!(undated.phase("2026-12-01T00:00"), Phase::Unknown);
}

#[test]
fn a_next_page_link_is_followed_and_unknown_pagination_is_an_error() {
    let html = fixture("assignments.html");
    let marker = r#"<div data-js-pagy-load-more=""></div>"#;
    assert!(html.contains(marker));
    let linked = html.replace(
        marker,
        r#"<div data-js-pagy-load-more=""><a href="/universities/178/courses/716245/assignments?page=2">Meer</a></div>"#,
    );
    let page = parse::assignments(&linked).unwrap();
    assert_eq!(
        page.next_page.as_deref(),
        Some("/universities/178/courses/716245/assignments?page=2")
    );
    let unknown = html.replace(
        marker,
        r#"<div data-js-pagy-load-more=""><button>Meer laden</button></div>"#,
    );
    let err = parse::assignments(&unknown).unwrap_err();
    assert!(err.missing.contains("unknown pagination"), "{err}");
}

#[test]
fn the_results_feed_lists_results_and_the_older_period() {
    let feed = parse::results_feed(&fixture("my_results.turbo_stream.html")).unwrap();
    assert_eq!(feed.entries.len(), 1);
    let e = &feed.entries[0];
    assert_eq!(e.result_id, 10000001);
    assert_eq!(e.date, "1 dec, 2026");
    assert_eq!(e.day.as_deref(), Some("2026-12-01"));
    assert_eq!(e.course, "TN ICT Propedeuse BC1 september");
    assert_eq!(e.assignment, "Zwolle - Infrastructuur - DP18 - IP Plan");
    assert_eq!(
        feed.older.as_deref(),
        Some("/my/results.turbo_stream?month=2026-11-26")
    );
    // an HTML page is not the feed
    assert!(parse::results_feed(&fixture("courses.html")).is_err());
}

#[test]
fn the_schedule_has_exact_times_per_assignment() {
    let s = parse::schedule(&fixture("my_schedule.html")).unwrap();
    assert_eq!(s.week, "Week 49");
    assert_eq!(s.previous.as_deref(), Some("/my/schedule?date=2026-11-24"));
    assert_eq!(s.next.as_deref(), Some("/my/schedule?date=2026-12-08"));
    assert_eq!(s.items.len(), 18);
    let dp17 = &s.items[0];
    assert_eq!(dp17.assignment_id, 1947973);
    assert_eq!(dp17.course, "TN ICT Propedeuse BC1 september");
    assert_eq!(
        dp17.title,
        "Zwolle - Infrastructuur - DP17 - Layer 3 Ontwerp"
    );
    assert_eq!(dp17.starts_at, "2026-11-23T09:00:00+01:00");
    assert_eq!(dp17.ends_at, "2026-12-03T17:00:00+01:00");
    assert_eq!(dp17.when, "23 nov, 09:00-do, 3 dec, 17:00");
    // summer time offsets are kept as Ans writes them
    let dp16 = s.items.iter().find(|i| i.assignment_id == 1947971).unwrap();
    assert_eq!(dp16.ends_at, "2027-08-31T15:23:00+02:00");
    // one item per assignment, also when an event spans several days
    let mut ids: Vec<u64> = s.items.iter().map(|i| i.assignment_id).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), 18);
}
