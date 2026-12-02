//! Pure conversions from the wire shapes to the tools' shapes.

use wh_http::clock;

use crate::error::MijnError;
use crate::graphql::{
    WireActivity, WireAnnouncement, WireCourseResult, WireLocation, WireMessage, WireNews,
    WireStudy, WireTestResult,
};
use crate::model::{Activity, ActivityKind, CourseResult, NewsItem, NewsKind, Study, TestResult};

/// A UTC time from the API as local Dutch time (`None` when empty); a time in an unknown format
/// is a changed answer of `what` (spec §7: never guess, never pass raw text on as a time).
pub fn local(what: &'static str, utc: Option<&str>) -> Result<Option<String>, MijnError> {
    let Some(t) = utc.map(str::trim).filter(|t| !t.is_empty()) else {
        return Ok(None);
    };
    clock::local_from_utc(t)
        .map(Some)
        .ok_or_else(|| MijnError::SiteChanged {
            what,
            detail: format!("unknown time format {t:?}"),
        })
}

/// `items` without repeats (also those that are not next to each other), in their first order.
fn unique(items: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(items.len());
    for i in items {
        if !out.contains(&i) {
            out.push(i);
        }
    }
    out
}

/// The date of a date-only value (`2026-11-06T00:00:00Z` → `2026-11-06`).
pub fn date(value: Option<&str>) -> Option<String> {
    let t = value?.trim();
    t.get(..10).filter(|d| d.len() == 10).map(str::to_owned)
}

/// Text without the timetable's trailing separators (`BC1 3.2a , .` → `BC1 3.2a`).
pub fn clean(s: &str) -> String {
    s.trim()
        .trim_end_matches(|c: char| c == ',' || c == '.' || c.is_whitespace())
        .trim()
        .to_owned()
}

/// Timetable text, cleaned; `None` when empty.
fn some(s: Option<&str>) -> Option<String> {
    s.map(clean).filter(|s| !s.is_empty())
}

/// Other text, trimmed; `None` when empty.
fn trimmed(s: Option<&str>) -> Option<String> {
    s.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// HTML (announcement content) as text, whitespace collapsed.
pub fn html_text(html: Option<&str>) -> Option<String> {
    let html = html?.trim();
    if html.is_empty() {
        return None;
    }
    wh_http::text_of(html, "body")
}

fn place(l: &WireLocation) -> String {
    match l
        .location_city
        .as_deref()
        .map(str::trim)
        .filter(|c| !c.is_empty())
    {
        Some(city) => format!("{} ({city})", l.location_name.trim()),
        None => l.location_name.trim().to_owned(),
    }
}

/// A timetable entry; `None` for a union member this version does not ask for (its type name is
/// reported instead).
pub fn activity(a: WireActivity) -> Result<Option<Activity>, MijnError> {
    let kind = match a.typename.as_str() {
        "EducationalActivity" | "OrwEducationalActivity" => ActivityKind::Lesson,
        "TestActivity" => ActivityKind::Test,
        "StudentCounsellingActivity" => ActivityKind::Counselling,
        "HolidayActivity" => ActivityKind::Holiday,
        "DomainWideActivity" => ActivityKind::Event,
        _ => return Ok(None),
    };
    let id = a
        .activity_id
        .clone()
        .ok_or_else(|| MijnError::SiteChanged {
            what: "schedule",
            detail: format!("{} without activityId", a.typename),
        })?;
    let base = some(a.study_activity.as_deref());
    let title = some(a.educational_activity_name.as_deref())
        .or_else(|| a.test.as_ref().and_then(|t| some(t.test_name.as_deref())))
        .or(base.clone())
        .unwrap_or_else(|| a.typename.clone());
    let mut locations: Vec<String> = Vec::new();
    if let Some(room) = some(a.room.as_deref()) {
        locations.push(room);
    }
    if let Some(l) = &a.location {
        locations.push(place(l));
    }
    for l in a.locations.iter().flatten() {
        locations.push(place(l));
    }
    let locations = unique(locations);
    let teachers: Vec<String> = a
        .lecturer_names
        .iter()
        .flatten()
        .flatten()
        .map(|t| t.trim().to_owned())
        .chain(
            a.lecturer_refs
                .iter()
                .flatten()
                .map(|l| l.lecturer_name.trim().to_owned()),
        )
        .filter(|t| !t.is_empty())
        .collect();
    let teachers = unique(teachers);
    let mut groups: Vec<String> = a
        .class_code
        .as_deref()
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|g| !g.is_empty())
        .map(str::to_owned)
        .collect();
    groups.extend(a.groups.iter().flatten().cloned());
    let groups = unique(groups);
    let note = some(a.publication_text.as_deref())
        .or_else(|| some(a.comment.as_deref()).filter(|c| Some(c) != base.as_ref() && *c != title));
    Ok(Some(Activity {
        id,
        kind,
        title,
        course_code: some(a.course_code.as_deref()),
        course: some(a.course_name.as_deref()),
        starts_at: local("schedule", a.start_time.as_deref())?,
        ends_at: local("schedule", a.end_time.as_deref())?,
        location: (!locations.is_empty()).then(|| locations.join(", ")),
        teachers,
        groups,
        note,
    }))
}

pub fn study(s: WireStudy) -> Study {
    Study {
        isat_code: s.isat_code,
        name: s.description,
        ects_achieved: s.ects_achieved,
        ects_total: s.ects_to_be_achieved,
        propaedeutic_ects_achieved: s.ects_achieved_propaedeutic,
        propaedeutic_ects_total: s.ects_to_be_achieved_propaedeutic,
    }
}

/// A course result; an empty score and the status `-` mean "none yet".
pub fn course_result(c: WireCourseResult, isat_code: &str) -> CourseResult {
    let none_yet = |s: &str| {
        let s = s.trim();
        (!s.is_empty() && s != "-").then(|| s.to_owned())
    };
    CourseResult {
        id: c.id,
        name: c.course_name,
        ects: c.course_ects,
        grade: none_yet(&c.score),
        status: none_yet(&c.status),
        tested_on: date(c.test_date.as_deref()),
        isat_code: isat_code.to_owned(),
    }
}

pub fn test_result(t: WireTestResult) -> Result<TestResult, MijnError> {
    let modified_at = local("test results", t.last_modified.as_deref())?;
    Ok(TestResult {
        id: t.id,
        course_code: t.course.as_ref().map(|c| c.abbreviation.clone()),
        course: t.course.map(|c| c.name),
        test: t.description,
        grade: t.result,
        status: t.status,
        current: t.current_situation,
        tested_on: date(t.test_date.as_deref()),
        modified_at,
    })
}

pub fn news(n: WireNews) -> Result<NewsItem, MijnError> {
    let published_at = local("news", Some(&n.publication_date))?;
    Ok(NewsItem {
        id: n.id,
        kind: NewsKind::News,
        title: n.title.trim().to_owned(),
        text: html_text(n.content.as_deref()).or_else(|| trimmed(n.lead.as_deref())),
        published_at,
        url: trimmed(n.url.as_deref()),
        urgent: n.urgent,
        read: None,
        audience: trimmed(n.target.as_deref()),
        category: trimmed(n.message_type.as_deref()),
    })
}

/// An announcement. The API gives no publication date for announcements (the schema's
/// `Announcement` has only `lastModified`), so `published_at` is the last change.
pub fn announcement(a: WireAnnouncement) -> Result<NewsItem, MijnError> {
    let targets: Vec<String> = a.targets.into_iter().flatten().collect();
    let published_at = local("announcements", Some(&a.last_modified))?;
    Ok(NewsItem {
        id: a.id,
        kind: NewsKind::Announcement,
        title: a.title.trim().to_owned(),
        text: html_text(a.content.as_deref()),
        published_at,
        url: None,
        urgent: a.urgent,
        read: None,
        audience: (!targets.is_empty()).then(|| targets.join("; ")),
        category: trimmed(a.source.as_deref()).or_else(|| trimmed(a.message_type.as_deref())),
    })
}

/// A personal message; `None` for one without an id (it could not be referred to).
pub fn message(m: WireMessage) -> Result<Option<NewsItem>, MijnError> {
    let Some(id) = m
        .user_message_id
        .map(|i| i.trim().to_owned())
        .filter(|i| !i.is_empty())
    else {
        return Ok(None);
    };
    let published_at = local("messages", Some(&m.created_at))?;
    Ok(Some(NewsItem {
        id,
        kind: NewsKind::Message,
        title: m.title.trim().to_owned(),
        text: trimmed(Some(&m.message)),
        published_at,
        url: None,
        urgent: false,
        read: Some(m.read),
        audience: None,
        category: trimmed(m.communication_subject.as_deref()),
    }))
}

/// Newest first; items without a time last.
pub fn newest_first(items: &mut [NewsItem]) {
    items.sort_by(|a, b| b.published_at.cmp(&a.published_at));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timetable_text_loses_its_trailing_separators() {
        assert_eq!(clean("BC1 3.2a , ."), "BC1 3.2a");
        assert_eq!(clean("Kerstvakantie   "), "Kerstvakantie");
        assert_eq!(clean("Winnovation , "), "Winnovation");
        assert_eq!(clean(" , ."), "");
    }

    #[test]
    fn dates_and_times() {
        assert_eq!(
            date(Some("2026-11-06T00:00:00Z")).as_deref(),
            Some("2026-11-06")
        );
        assert_eq!(date(Some("2026")), None);
        assert_eq!(
            local("x", Some("2026-12-01T09:30:00Z")).unwrap().as_deref(),
            Some("2026-12-01T10:30")
        );
        assert!(matches!(
            local("x", Some("morgen")),
            Err(MijnError::SiteChanged { what: "x", .. })
        ));
        assert_eq!(local("x", Some(" ")), Ok(None));
    }
}
