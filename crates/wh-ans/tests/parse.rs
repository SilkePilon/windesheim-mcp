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

#[test]
fn a_graded_result_with_points_per_question() {
    let r = parse::result(&fixture("result.html")).unwrap();
    assert_eq!(r.result_id, 10000001);
    assert_eq!(r.assignment_id, Some(1947974));
    assert_eq!(r.title, "Zwolle - Infrastructuur - DP18 - IP Plan");
    assert_eq!(r.submitted_at.as_deref(), Some("1 dec, 09:15"));
    let points = r.points.as_ref().unwrap();
    assert_eq!(
        (
            points.achieved.as_str(),
            points.max.as_str(),
            points.percent.as_deref()
        ),
        ("6.0", "8.0", Some("75%"))
    );
    assert_eq!(r.facts.len(), 2);
    let codes: Vec<(&str, &str, &str)> = r
        .questions
        .iter()
        .map(|q| {
            let s = q.score.as_ref().unwrap();
            (q.code.as_str(), q.title.as_str(), s.achieved.as_str())
        })
        .collect();
    assert_eq!(
        codes,
        [
            ("1a", "IP plan", "2"),
            ("1b", "Mondelinge toelichting", "4")
        ]
    );
    assert_eq!(
        r.questions[0].section,
        "Zwolle - Infrastructuur - DP18 - IP Plan"
    );
    assert_eq!(
        r.questions[0].grading_path,
        "/universities/178/courses/716245/assignments/1947974/grading/view/20000001?nav=result"
    );
    let total = r.total.as_ref().unwrap();
    assert_eq!((total.achieved.as_str(), total.max.as_str()), ("6", "8"));
    assert!(r.notices.is_empty());
    assert_eq!(
        r.files_path.as_deref(),
        Some("/universities/178/courses/716245/assignments/1947974/results/10000001/files")
    );
}

#[test]
fn a_result_without_review_keeps_its_notice() {
    let r = parse::result(&fixture("result_no_review.html")).unwrap();
    assert_eq!(r.result_id, 10000006);
    assert_eq!(
        r.title,
        "Zwolle - Organisatieprocessen - DP15 - Veranderkundige aanpak"
    );
    assert_eq!(r.points, None);
    assert!(r.questions.is_empty());
    assert_eq!(r.notices, ["Geen toetsinzage"]);
    let labels: Vec<&str> = r.facts.iter().map(|f| f.label.as_str()).collect();
    assert_eq!(labels, ["Begonnen op", "Ingeleverd op"]);
    assert_eq!(r.submitted_at.as_deref(), Some("13 nov, 12:05"));
}

#[test]
fn the_grading_view_has_every_level_and_the_chosen_one() {
    let g = parse::grading(&fixture("grading.html")).unwrap();
    assert_eq!((g.submission_id, g.result_id), (20000001, 10000001));
    assert_eq!(g.question, "IP plan");
    assert_eq!(g.objectives.len(), 1);
    assert_eq!(
        g.objectives[0].name,
        "Infrastructuur - Realisatie - Subnetten"
    );
    assert_eq!(g.objectives[0].code, "LUP-RE1-INF");
    let score = g.score.as_ref().unwrap();
    assert_eq!((score.achieved.as_str(), score.max.as_str()), ("2.0", "4"));
    let levels: Vec<(&str, &str, bool)> = g
        .levels
        .iter()
        .map(|l| (l.name.as_str(), l.points.as_str(), l.selected))
        .collect();
    assert_eq!(
        levels,
        [
            ("Niet beoordeelbaar", "0 ptn", false),
            ("In ontwikkeling", "1 pt", false),
            ("Op niveau", "2 ptn", true),
            ("Boven niveau", "4 ptn", false),
            ("Geen van de bovenstaande", "0 ptn", false),
        ]
    );
    assert!(
        g.levels[2]
            .description
            .starts_with("Het IP-plan bevat voor alle benodigde netwerken")
    );
    assert!(g.levels.iter().all(|l| l.comments.is_empty()));
    assert!(g.comments.is_empty());
}

#[test]
fn a_teacher_comment_belongs_to_the_chosen_level() {
    let g = parse::grading(&fixture("grading_comment.html")).unwrap();
    let chosen: Vec<&wh_ans::Level> = g.levels.iter().filter(|l| l.selected).collect();
    assert_eq!(chosen.len(), 1);
    assert_eq!(chosen[0].name, "In ontwikkeling");
    assert_eq!(
        chosen[0].comments,
        ["Synthetische opmerking van de docent bij dit criterium."]
    );
    assert_eq!(g.score.as_ref().unwrap().achieved, "1.0");
    assert!(g.comments.is_empty());
}

#[test]
fn a_page_without_a_review_panel_is_not_a_grading_view() {
    let err = parse::grading(&fixture("result.html")).unwrap_err();
    assert_eq!(err.page, "grading");
}

#[test]
fn result_files_with_upload_ids() {
    let files = parse::result_files(&fixture("result_files.html")).unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].upload_id, 30000001);
    assert_eq!(files[0].name, "werkstuk-voorbeeld.pdf");
    assert_eq!(
        files[0].uploaded_at.as_deref(),
        Some("2026-12-01 09:14:20 +0100")
    );
    assert_eq!(files[0].uploaded_by.as_deref(), Some("Student, Test"));
}

#[test]
fn a_submitted_assignment_links_its_result() {
    let p = parse::uploads(&fixture("uploads_submitted.html")).unwrap();
    assert_eq!(p.assignment_id, 1947974);
    assert_eq!(p.title, "Zwolle - Infrastructuur - DP18 - IP Plan");
    assert_eq!(
        p.course.as_deref(),
        Some("TN ICT Propedeuse BC1 september 26/27")
    );
    assert_eq!(p.state, wh_ans::UploadState::Submitted);
    assert_eq!(p.result_id, Some(10000001));
    assert_eq!(p.uploads.len(), 1);
    assert_eq!(p.uploads[0].upload_id, 30000001);
    assert_eq!(p.uploads[0].name, "werkstuk-voorbeeld.pdf");
    assert_eq!(p.uploads[0].uploaded_at.as_deref(), Some("1 dec, 09:14"));
    assert!(p.ready.is_none() && p.dropzone.is_none());
}

#[test]
fn an_open_assignment_has_the_upload_and_submit_forms() {
    let p = parse::uploads(&fixture("uploads_open.html")).unwrap();
    assert_eq!(p.assignment_id, 1947976);
    assert_eq!(
        p.course.as_deref(),
        Some("TN ICT Propedeuse BC1 september 26/27")
    );
    assert_eq!(p.state, wh_ans::UploadState::Open);
    assert_eq!(p.result_id, None);
    assert!(p.uploads.is_empty());
    assert_eq!(p.csrf_token.as_ref().unwrap().0, "CSRF-META-TOKEN");
    let ready = p.ready.as_ref().unwrap();
    assert_eq!(
        ready.action,
        "/universities/178/courses/716245/assignments/1947976/results/10000002/ready"
    );
    assert_eq!(ready.token.0, "READY-FORM-TOKEN");
    assert!(
        !ready.enabled,
        "Ans disables the button until a file is uploaded"
    );
    let dz = p.dropzone.as_ref().unwrap();
    assert_eq!(dz.multiple, Some(false));
    assert_eq!(
        dz.action,
        "https://d7e0acfd15964dc2a2412dbfcdebc202.objectstore.eu/ans/178-716245-1947976/00000000-0000-4000-8000-000000000001/"
    );
    let names: Vec<&str> = dz.fields.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(
        names,
        [
            "redirect",
            "max_file_size",
            "max_file_count",
            "expires",
            "bucket",
            "signature"
        ]
    );
    assert_eq!(dz.field("bucket"), Some("ans"));
    assert_eq!(dz.field("signature"), Some("SIGNATURE-REDACTED"));
    assert_eq!(
        dz.params,
        [
            ("assignment_id".to_owned(), "1947976".to_owned()),
            ("result_id".to_owned(), "10000002".to_owned()),
            ("type".to_owned(), "StudentUpload".to_owned()),
        ]
    );
    assert!(dz.with_timestamp);
    assert_eq!(dz.size_limit_mb, Some(1024));
    assert!(dz.blocked_extensions.contains(&".exe".to_owned()));
    assert_eq!(dz.upload_url, None);
    // tokens never show in debug output
    let shown = format!("{p:?}");
    assert!(
        !shown.contains("READY-FORM-TOKEN") && !shown.contains("SIGNATURE-REDACTED"),
        "{shown}"
    );
}

#[test]
fn an_uploaded_file_enables_the_submit_button() {
    let p = parse::uploads(&fixture("uploads_ready.html")).unwrap();
    assert_eq!(p.state, wh_ans::UploadState::Open);
    assert!(p.ready.as_ref().unwrap().enabled);
    assert_eq!(p.uploads.len(), 1);
    assert_eq!(p.uploads[0].upload_id, 30000002);
    assert_eq!(p.uploads[0].name, "concept-versie.pdf");
}

#[test]
fn an_uploads_page_without_a_known_state_is_a_parse_error() {
    let html = fixture("uploads_submitted.html").replace("Ingeleverd", "Iets nieuws");
    let err = parse::uploads(&html).unwrap_err();
    assert!(err.missing.contains("neither"), "{err}");
}

// ---- fix round 1: parsers fail loudly on changed layouts ----

#[test]
fn a_feed_template_with_attributes_is_still_read() {
    let html =
        fixture("my_results.turbo_stream.html").replace("<template>", "<template data-x=\"1\">");
    let feed = parse::results_feed(&html).unwrap();
    assert_eq!(feed.entries.len(), 1);
    assert!(feed.older.is_some());
}

#[test]
fn a_feed_with_result_links_but_no_entry_is_an_error() {
    // the date heading class changed: the links would silently vanish
    let html =
        fixture("my_results.turbo_stream.html").replace("text-body capitalize", "text-body upper");
    let err = parse::results_feed(&html).unwrap_err();
    assert_eq!(err.page, "results feed");
}

#[test]
fn a_feed_with_a_group_lacking_its_heading_is_an_error() {
    let html = fixture("my_results.turbo_stream.html");
    let extra = r#"<div class="d-flex flex-column gap-1"><a href="/results/10000002"><span data-controller="tooltip">a</span><span data-controller="tooltip">b</span></a></div></template>"#;
    let html = html.replacen("</template>", extra, 1);
    assert!(parse::results_feed(&html).is_err());
}

fn broken_result(from: &str, to: &str) -> String {
    let html = fixture("result.html");
    assert!(html.contains(from), "fixture lacks {from}");
    html.replacen(from, to, 1)
}

#[test]
fn an_unparseable_points_row_is_an_error() {
    assert!(parse::result(&broken_result("6.0<span", "zes<span")).is_err());
}

#[test]
fn points_without_questions_is_an_error() {
    assert!(parse::result(&broken_result("data-js-subsets", "data-x")).is_err());
}

#[test]
fn a_result_with_nothing_to_show_is_an_error() {
    let html = fixture("result_no_review.html").replace("blankslate", "emptyish");
    assert!(parse::result(&html).is_err());
}

#[test]
fn a_question_title_is_its_first_line_as_ans_shows_it() {
    // A teacher's question text over two lines: Ans clamps it to the first one.
    let html = broken_result(
        "</strong></div></article>",
        "</strong></div><div>Omschrijving</div></article>",
    );
    let r = parse::result(&html).unwrap();
    assert_eq!(r.questions[0].title, "IP plan");
}

#[test]
fn a_question_title_without_blocks_is_its_whole_text() {
    let html = broken_result("<div><strong>IP plan", "IP <em>plan</em><div><strong>");
    assert_eq!(parse::result(&html).unwrap().questions[0].title, "IP plan");
}

#[test]
fn a_question_without_title_is_an_error() {
    assert!(parse::result(&broken_result("class=\"line-clamp-1\"", "class=\"x\"")).is_err());
}

#[test]
fn the_assignment_id_comes_from_the_side_navigation() {
    let html = broken_result(
        "<main id=\"main-content\" class=\"main-content mdc-layout-grid p-6\">",
        "<main id=\"main-content\" class=\"main-content mdc-layout-grid p-6\"><a href=\"/universities/1/courses/2/assignments/999\">x</a>",
    );
    assert_eq!(parse::result(&html).unwrap().assignment_id, Some(1947974));
}

fn broken_grading(from: &str, to: &str) -> String {
    let html = fixture("grading.html");
    assert!(html.contains(from), "fixture lacks {from}");
    html.replacen(from, to, 1)
}

#[test]
fn a_score_without_rubric_levels_is_a_question_without_a_rubric() {
    let html = broken_grading("id=\"criteria_submission_20000001\"", "id=\"x_20000001\"")
        .replace("data-cy=\"none-above-score\"", "data-cy=\"x\"");
    let g = parse::grading(&html).unwrap();
    assert!(g.levels.is_empty());
    assert_eq!(g.score.unwrap().achieved, "2.0");
}

#[test]
fn a_score_without_a_selected_level_is_an_error() {
    assert!(
        parse::grading(&broken_grading(
            "score score--selected score--positive",
            "score score--positive"
        ))
        .is_err()
    );
}

#[test]
fn two_selected_levels_are_an_error() {
    assert!(
        parse::grading(&broken_grading(
            "score score--negative",
            "score score--selected score--negative"
        ))
        .is_err()
    );
}

#[test]
fn levels_nested_in_a_wrapper_are_found() {
    let html = broken_grading(
        "<div id=\"criteria_submission_20000001\" class=\"d-flex flex-column gap-2\">",
        "<div id=\"criteria_submission_20000001\" class=\"d-flex flex-column gap-2\"><div class=\"wrap\">",
    );
    let g = parse::grading(&html).unwrap();
    assert_eq!(g.levels.len(), 5);
    assert_eq!(g.levels.iter().filter(|l| l.selected).count(), 1);
}

#[test]
fn a_none_of_the_above_level_without_points_is_an_error() {
    assert!(parse::grading(&broken_grading("<div>0 ptn</div>", "")).is_err());
}

#[test]
fn an_upload_form_needs_the_csrf_token() {
    let html = fixture("uploads_open.html")
        .replace(r#"<meta name="csrf-token""#, r#"<meta name="x-token""#);
    let err = parse::uploads(&html).unwrap_err();
    assert!(err.missing.contains("csrf-token"), "{err}");
}
