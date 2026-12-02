//! The pure conversions on the anonymised fixtures (`tests/fixtures/README.md`).

use url::Url;
use wh_brightspace::valence::{
    CalendarEvent, DropboxFolder, EntityDropbox, GradeValue, MyOrgUnitInfo, NewsItem,
    ObjectListPage, PagedResultSet, Toc,
};
use wh_brightspace::{Item, Phase, SubmissionRule, SubmissionState, parse};
use wh_http::clock::unix_from_utc;

fn fixture(name: &str) -> String {
    let p = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{p}: {e}"))
}

fn origin() -> Url {
    "https://leren.windesheim.nl/".parse().unwrap()
}

fn now() -> i64 {
    unix_from_utc("2026-12-02T08:30:00.000Z").unwrap()
}

#[test]
fn only_course_offerings_are_courses() {
    let page: PagedResultSet<MyOrgUnitInfo> =
        parse::json("enrollments", &fixture("myenrollments.json")).unwrap();
    assert!(!page.paging_info.has_more_items);
    assert_eq!(page.items.len(), 3);
    let courses = parse::courses(page.items);
    assert_eq!(courses.len(), 1);
    let c = &courses[0];
    assert_eq!(c.id, 202642);
    assert_eq!(c.name, "Basisconcepten ICT 1 (26/27)");
    assert_eq!(c.code.as_deref(), Some("V.ICTBC1_2627"));
    assert!(c.active && c.can_access);
    assert_eq!(c.last_accessed.as_deref(), Some("2026-12-01T11:00"));
}

#[test]
fn a_changed_answer_is_a_parse_error() {
    let e =
        parse::json::<PagedResultSet<MyOrgUnitInfo>>("enrollments", r#"{"Items":[]}"#).unwrap_err();
    assert_eq!(e.what, "enrollments");
    assert!(e.detail.contains("PagingInfo"), "{e}");
    let e = parse::json::<Vec<DropboxFolder>>("dropbox folders", r#"[{"Id":1}]"#).unwrap_err();
    assert!(e.detail.contains("Name"), "{e}");
}

#[test]
fn the_content_tree_with_files_and_links() {
    let toc: Toc = parse::json("content", &fixture("toc.json")).unwrap();
    let modules = parse::content(202642, toc, &origin());
    assert_eq!(modules.len(), 1);
    let root = &modules[0];
    assert_eq!(root.title, "September 26/27");
    assert_eq!(root.modules.len(), 2);
    let algemeen = &root.modules[0];
    assert_eq!(algemeen.topics.len(), 4);
    let casus = &algemeen.topics[0];
    assert_eq!(casus.id, 1698579);
    assert_eq!(casus.kind, "file");
    assert_eq!(casus.download.as_deref(), Some("topic/202642/1698579"));
    assert_eq!(
        casus.url.as_deref(),
        Some("https://leren.windesheim.nl/content/enforced/202642-V.ICTBC1_2627/Untitled.html")
    );
    assert_eq!(casus.modified_at.as_deref(), Some("2026-08-27T14:19"));
    fn topics(m: &wh_brightspace::ContentModule) -> Vec<&wh_brightspace::ContentTopic> {
        m.topics
            .iter()
            .chain(m.modules.iter().flat_map(topics))
            .collect()
    }
    let all = topics(root);
    assert_eq!(all.len(), 14);
    let link = all.iter().find(|t| t.kind == "link").unwrap();
    assert_eq!(link.id, 1698986);
    assert_eq!(link.download, None);
    assert_eq!(
        link.url.as_deref(),
        Some("https://ans.app/universities/178/courses/716245/assignments/1947973/uploads")
    );
}

#[test]
fn a_module_by_id_title_or_path() {
    let toc: Toc = parse::json("content", &fixture("toc.json")).unwrap();
    let modules = parse::content(202642, toc, &origin());
    let (path, m) = parse::select(&modules, "1698568").unwrap();
    assert_eq!(m.title, "Casusinformatie");
    assert_eq!(
        path,
        [
            "September 26/27",
            "📩 Infrastructuur (IN)",
            "Casusinformatie"
        ]
    );
    let (_, m) = parse::select(&modules, "casusinfo").unwrap();
    assert_eq!(m.id, 1698568);
    let (_, m) = parse::select(
        &modules,
        "September 26/27 > 📩 Infrastructuur (IN) > Week 2",
    )
    .unwrap();
    assert_eq!(m.id, 1698570);
    let e = parse::select(&modules, "nergens").unwrap_err();
    assert!(
        e.contains("no module matches") && e.contains("💡 Algemeen"),
        "{e}"
    );
    let e = parse::select(&modules, "in").unwrap_err();
    assert!(e.contains("several modules"), "{e}");
    let e = parse::select(&modules, "42").unwrap_err();
    assert!(e.contains("no module with id 42"), "{e}");
}

#[test]
fn folders_with_their_rule_attachments_and_dates() {
    let folders: Vec<DropboxFolder> =
        parse::json("dropbox folders", &fixture("dropbox_folders.json")).unwrap();
    assert_eq!(folders.len(), 4);
    assert!(folders.iter().all(|f| f.submissions_rule == Some(2)));
    let mine: Vec<EntityDropbox> =
        parse::json("submissions", &fixture("mysubmissions_empty.json")).unwrap();
    let with_file = folders.iter().find(|f| f.id == 179674).unwrap().clone();
    let a = parse::assignment(202642, "BC1", with_file, mine, now(), &origin());
    assert_eq!(a.state, SubmissionState::NotSubmitted);
    assert_eq!(a.phase, Phase::Open);
    assert!(!a.past_due);
    assert!(!a.submitted_late);
    assert_eq!(a.rule, Some(SubmissionRule::KeepAll));
    assert_eq!(a.submission_type, "file");
    assert!(!a.group);
    assert_eq!(
        a.instructions.as_deref(),
        Some("Synthetische instructie bij deze opdracht.")
    );
    assert_eq!(a.attachments.len(), 1);
    assert_eq!(a.attachments[0].name, "voorbeeld-bijlage.drawio");
    assert_eq!(a.attachments[0].download, "folder/202642/179674/3900001");
}

#[test]
fn a_submission_and_published_feedback() {
    let folders: Vec<DropboxFolder> =
        parse::json("dropbox folders", &fixture("dropbox_folders.json")).unwrap();
    let folder = folders.iter().find(|f| f.id == 179672).unwrap().clone();
    let mine: Vec<EntityDropbox> =
        parse::json("submissions", &fixture("mysubmissions_feedback.json")).unwrap();
    let a = parse::assignment(202642, "BC1", folder, mine, now(), &origin());
    assert_eq!(a.due_at.as_deref(), Some("2026-10-30T17:00"));
    assert!(a.past_due);
    assert!(!a.submitted_late, "submitted 15:00, due 17:00");
    assert_eq!(a.state, SubmissionState::Feedback);
    assert_eq!(a.submissions.len(), 1);
    let s = &a.submissions[0];
    assert_eq!(s.id, 2000002);
    assert_eq!(s.submitted_at.as_deref(), Some("2026-10-30T15:00"));
    assert_eq!(s.comment, None);
    assert_eq!(s.files[0].name, "zelfevaluatie-voorbeeld.docx");
    assert_eq!(
        s.files[0].download,
        "submission/202642/179672/2000002/3000002"
    );
    let f = a.feedback.unwrap();
    assert!(f.graded);
    assert_eq!(f.score, None);
    assert_eq!(
        f.files[0].download,
        "feedback/202642/179672/user/1000001/3000003"
    );

    let mine: Vec<EntityDropbox> =
        parse::json("submissions", &fixture("mysubmissions_submitted.json")).unwrap();
    let folder = folders.iter().find(|f| f.id == 179670).unwrap().clone();
    let a = parse::assignment(202642, "BC1", folder, mine, now(), &origin());
    assert_eq!(a.state, SubmissionState::Submitted);
    assert_eq!(a.feedback, None);
    assert_eq!(a.submissions[0].files[0].name, "werkstuk-voorbeeld.pdf");
    assert_eq!(a.submissions[0].files_removed, 0);

    // a deleted file is not listed, but counted
    let deleted = fixture("mysubmissions_submitted.json")
        .replace(r#""IsDeleted": false"#, r#""IsDeleted": true"#);
    let mine: Vec<EntityDropbox> = parse::json("submissions", &deleted).unwrap();
    let folder = folders.iter().find(|f| f.id == 179670).unwrap().clone();
    let a = parse::assignment(202642, "BC1", folder, mine, now(), &origin());
    assert!(a.submissions[0].files.is_empty());
    assert_eq!(a.submissions[0].files_removed, 1);
}

#[test]
fn availability_dates_decide_the_phase() {
    let folders: Vec<DropboxFolder> =
        parse::json("dropbox folders", &fixture("dropbox_folders.json")).unwrap();
    let mut f = folders[0].clone();
    f.availability = Some(wh_brightspace::valence::Availability {
        start_date: Some("2026-12-03T08:00:00.000Z".into()),
        end_date: Some("2026-12-10T16:00:00.000Z".into()),
    });
    assert_eq!(parse::phase(&f, now()), Phase::Upcoming);
    let t = |s: &str| unix_from_utc(s).unwrap();
    assert_eq!(parse::phase(&f, t("2026-12-03T08:00:00.000Z")), Phase::Open);
    assert_eq!(
        parse::phase(&f, t("2026-12-10T16:00:00.000Z")),
        Phase::Closed
    );
}

#[test]
fn grades_news_and_calendar() {
    let values: Vec<GradeValue> = parse::json("grades", &fixture("grades.json")).unwrap();
    let grades = parse::grades(values);
    assert_eq!(grades.len(), 2);
    assert_eq!(grades[0].kind, "numeric");
    assert_eq!(grades[0].points, Some(7.5));
    assert_eq!(grades[0].out_of, Some(10.0));
    assert_eq!(grades[0].displayed.as_deref(), Some("7,5 / 10"));
    assert_eq!(
        grades[0].comment.as_deref(),
        Some("Synthetische opmerking bij dit cijfer.")
    );
    assert_eq!(grades[0].released_at.as_deref(), Some("2026-11-21T09:00"));
    assert_eq!(grades[1].kind, "text");
    assert_eq!(grades[1].points, None);

    let news: Vec<NewsItem> = parse::json("news", &fixture("news.json")).unwrap();
    let a = parse::announcement(202642, "BC1", news[0].clone());
    assert_eq!(a.title, "Synthetische mededeling met bijlage");
    assert_eq!(
        a.text.as_deref(),
        Some("Synthetische tekst van een mededeling.")
    );
    assert_eq!(a.published_at.as_deref(), Some("2026-11-30T09:00"));
    assert!(a.pinned);
    assert_eq!(a.attachments[0].download, "news/202642/600001/3800001");
    assert_eq!(a.attachments[0].size_bytes, Some(45678));

    let page: ObjectListPage<CalendarEvent> =
        parse::json("calendar", &fixture("calendar.json")).unwrap();
    assert_eq!(page.next, None);
    let events: Vec<_> = page.objects.into_iter().map(parse::event).collect();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].title, "Inleverpunt DP0.3");
    assert_eq!(events[0].starts_at.as_deref(), Some("2026-11-06T17:00"));
    assert_eq!(
        events[0].course.as_deref(),
        Some("Basisconcepten ICT 1 (26/27)")
    );
    assert_eq!(events[0].location, None);
    assert_eq!(
        events[0].link.as_deref(),
        Some("https://leren.windesheim.nl/d2l/le/content/202642/viewContent/1781388/View")
    );
}

#[test]
fn download_references_round_trip() {
    for text in [
        "topic/202642/1698579",
        "folder/202642/179674/3900001",
        "submission/202642/179672/2000002/3000002",
        "feedback/202642/179672/user/1000001/3000003",
        "feedback/202642/179672/group/77/3000003",
        "news/202642/600001/3800001",
    ] {
        let item: Item = text.parse().unwrap();
        assert_eq!(item.to_string(), text);
    }
    let item: Item = "topic/202642/1698579".parse().unwrap();
    assert_eq!(
        item.path("1.98"),
        "/d2l/api/le/1.98/202642/content/topics/1698579/file?stream=false"
    );
    let item: Item = "feedback/202642/179672/user/1000001/3000003"
        .parse()
        .unwrap();
    assert_eq!(
        item.path("1.98"),
        "/d2l/api/le/1.98/202642/dropbox/folders/179672/feedback/user/1000001/attachments/3000003"
    );
    for bad in [
        "",
        "topic/1",
        "topic/a/b",
        "feedback/1/2/team/3/4",
        "https://leren.windesheim.nl/x",
    ] {
        let e = bad.parse::<Item>().unwrap_err();
        assert!(
            e.contains("not a Brightspace download reference"),
            "{bad}: {e}"
        );
    }
}

/// A renamed key must be a parse error, not an empty list or a visible item.
#[test]
fn a_renamed_key_the_crate_relies_on_is_a_parse_error() {
    let folders = fixture("dropbox_folders.json");
    for (key, doc) in [
        (
            "Attachments",
            folders.replace(r#""Attachments""#, r#""Bijlagen""#),
        ),
        (
            "IsHidden",
            folders.replace(r#""IsHidden""#, r#""Verborgen""#),
        ),
    ] {
        let e = parse::json::<Vec<DropboxFolder>>("dropbox folders", &doc).unwrap_err();
        assert!(e.detail.contains(key), "{key}: {e}");
    }
    let toc = fixture("toc.json");
    for (key, doc) in [
        ("Modules", toc.replace(r#""Modules""#, r#""Onderdelen""#)),
        ("Topics", toc.replace(r#""Topics""#, r#""Onderwerpen""#)),
        ("IsHidden", toc.replace(r#""IsHidden""#, r#""Verborgen""#)),
    ] {
        let e = parse::json::<Toc>("content", &doc).unwrap_err();
        assert!(e.detail.contains(key), "{key}: {e}");
    }
    let mine = fixture("mysubmissions_feedback.json");
    let doc = mine.replace(r#""Submissions""#, r#""Ingeleverd""#);
    let e = parse::json::<Vec<EntityDropbox>>("submissions", &doc).unwrap_err();
    assert!(e.detail.contains("Submissions"), "{e}");
    // `Files` of the submission and of the feedback
    let one = r#"[{"Entity":{"EntityId":1,"EntityType":"User"},"Status":1,"Feedback":null,"CompletionDate":null,
        "Submissions":[{"Id":1,"SubmissionDate":null,"Comment":null}]}]"#;
    let e = parse::json::<Vec<EntityDropbox>>("submissions", one).unwrap_err();
    assert!(e.detail.contains("Files"), "{e}");
    let fb = r#"[{"Entity":{"EntityId":1,"EntityType":"User"},"Status":3,"CompletionDate":null,"Submissions":[],
        "Feedback":{"Score":null,"Feedback":null,"RubricAssessments":[],"IsGraded":true,"Links":[],"GradedSymbol":null}}]"#;
    let e = parse::json::<Vec<EntityDropbox>>("submissions", fb).unwrap_err();
    assert!(e.detail.contains("Files"), "{e}");
    let news = fixture("news.json").replace(r#""IsHidden""#, r#""Verborgen""#);
    let e = parse::json::<Vec<NewsItem>>("news", &news).unwrap_err();
    assert!(e.detail.contains("IsHidden"), "{e}");
}

#[test]
fn late_is_per_submission_against_the_due_date() {
    let folders: Vec<DropboxFolder> =
        parse::json("dropbox folders", &fixture("dropbox_folders.json")).unwrap();
    let folder = folders.iter().find(|f| f.id == 179672).unwrap().clone();
    // due 2026-10-30T16:00Z; the fixture's submission is at 14:00Z
    let doc = fixture("mysubmissions_feedback.json")
        .replace("2026-10-30T14:00:00.000Z", "2026-10-30T16:30:00.000Z");
    let mine: Vec<EntityDropbox> = parse::json("submissions", &doc).unwrap();
    let a = parse::assignment(202642, "BC1", folder, mine, now(), &origin());
    assert!(a.past_due);
    assert!(a.submitted_late);
    assert!(a.submissions[0].late);
}
