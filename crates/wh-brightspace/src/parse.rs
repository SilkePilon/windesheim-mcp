//! Pure functions from Valence answers to the tools' shapes (spec §4: parsers are pure and
//! tested on fixtures).

use serde::de::DeserializeOwned;
use url::Url;
use wh_http::clock;

use crate::error::ParseError;
use crate::model::{
    Announcement, Assignment, ContentModule, ContentTopic, Course, Event, FeedbackOut, FileRef,
    Grade, Item, LinkRef, Phase, SubmissionOut, SubmissionRule, SubmissionState,
};
use crate::valence::{
    CalendarEvent, DropboxFolder, EntityDropbox, GradeValue, LinkBlock, MyOrgUnitInfo, NewsItem,
    RichText, Toc, TocModule, TocTopic,
};

/// Windesheim's org unit type for courses (`Course Offering`; the other enrollments are the
/// organization and class groups).
pub const COURSE_OFFERING: u64 = 3;

/// A Valence answer as `T`; a missing field Brightspace should have sent is a [`ParseError`].
pub fn json<T: DeserializeOwned>(what: &'static str, body: &str) -> Result<T, ParseError> {
    serde_json::from_str(body).map_err(|e| ParseError::new(what, e.to_string()))
}

/// A UTC time from Brightspace as local Dutch time; a time in another format is kept as sent.
fn local(utc: Option<&str>) -> Option<String> {
    let t = utc?.trim();
    if t.is_empty() {
        return None;
    }
    Some(clock::local_from_utc(t).unwrap_or_else(|| t.to_owned()))
}

/// The text of a `RichText`: the plain form, else the HTML form as text; `None` when empty.
pub fn text(rich: Option<&RichText>) -> Option<String> {
    let rich = rich?;
    let plain = rich.text.as_deref().map(str::trim).unwrap_or_default();
    if !plain.is_empty() {
        return Some(plain.to_owned());
    }
    let html = rich.html.as_deref().unwrap_or_default();
    let doc = scraper::Html::parse_fragment(html);
    let words: Vec<&str> = doc
        .root_element()
        .text()
        .flat_map(str::split_whitespace)
        .collect();
    (!words.is_empty()).then(|| words.join(" "))
}

fn absolute(origin: &Url, link: Option<&str>) -> Option<String> {
    let link = link?.trim();
    if link.is_empty() {
        return None;
    }
    Some(
        origin
            .join(link)
            .map_or_else(|_| link.to_owned(), |u| u.to_string()),
    )
}

/// The student's course offerings among their enrollments, by name.
pub fn courses(items: Vec<MyOrgUnitInfo>) -> Vec<Course> {
    let mut out: Vec<Course> = items
        .into_iter()
        .filter(|i| i.org_unit.kind.id == COURSE_OFFERING)
        .map(|i| Course {
            id: i.org_unit.id,
            name: i.org_unit.name,
            code: i.org_unit.code,
            active: i.access.is_active,
            can_access: i.access.can_access,
            last_accessed: local(i.access.last_accessed.as_deref()),
            home_url: i.org_unit.home_url,
        })
        .collect();
    out.sort_by_key(|c| c.name.to_lowercase());
    out
}

fn topic(course: u64, t: TocTopic, origin: &Url) -> ContentTopic {
    let kind = t.type_identifier.to_lowercase();
    let download = (kind == "file").then(|| {
        Item::Topic {
            course,
            topic: t.topic_id,
        }
        .to_string()
    });
    ContentTopic {
        id: t.topic_id,
        title: t.title,
        url: absolute(origin, t.url.as_deref()),
        download,
        kind,
        hidden: t.is_hidden,
        locked: t.is_locked,
        broken: t.is_broken,
        unread: t.unread,
        starts_at: local(t.start_date_time.as_deref()),
        ends_at: local(t.end_date_time.as_deref()),
        modified_at: local(t.last_modified_date.as_deref()),
        description: text(t.description.as_ref()),
    }
}

fn module(course: u64, m: TocModule, origin: &Url) -> ContentModule {
    ContentModule {
        id: m.module_id,
        title: m.title,
        description: text(m.description.as_ref()),
        hidden: m.is_hidden,
        locked: m.is_locked,
        starts_at: local(m.start_date_time.as_deref()),
        ends_at: local(m.end_date_time.as_deref()),
        modules: m
            .modules
            .into_iter()
            .map(|m| module(course, m, origin))
            .collect(),
        topics: m
            .topics
            .into_iter()
            .map(|t| topic(course, t, origin))
            .collect(),
    }
}

/// A course's content tree; links are made absolute on `origin` (Brightspace).
pub fn content(course: u64, toc: Toc, origin: &Url) -> Vec<ContentModule> {
    toc.modules
        .into_iter()
        .map(|m| module(course, m, origin))
        .collect()
}

/// Every module with the titles leading to it.
fn all_modules<'a>(
    modules: &'a [ContentModule],
    above: &[String],
    out: &mut Vec<(Vec<String>, &'a ContentModule)>,
) {
    for m in modules {
        let mut path = above.to_vec();
        path.push(m.title.clone());
        all_modules(&m.modules, &path, out);
        out.push((path, m));
    }
}

/// The module `path` names: its id, or titles separated by ` > ` (each level the exact title,
/// else the one title containing it, ignoring case), or one title anywhere in the tree. Returns
/// the module and the titles leading to it; an unknown or ambiguous path is an error naming the
/// candidates.
pub fn select(
    modules: &[ContentModule],
    path: &str,
) -> Result<(Vec<String>, ContentModule), String> {
    let path = path.trim();
    let mut all = Vec::new();
    all_modules(modules, &[], &mut all);
    let listed = |found: &[&(Vec<String>, &ContentModule)]| {
        found
            .iter()
            .map(|(p, m)| format!("{:?} (id {})", p.join(" > "), m.id))
            .collect::<Vec<_>>()
            .join("; ")
    };
    if let Ok(id) = path.parse::<u64>() {
        return all
            .iter()
            .find(|(_, m)| m.id == id)
            .map(|(p, m)| (p.clone(), (*m).clone()))
            .ok_or_else(|| format!("no module with id {id} in this course"));
    }
    let wanted: Vec<String> = path.split(" > ").map(|s| s.trim().to_lowercase()).collect();
    let level_matches = |title: &str, want: &str, exact: bool| {
        let title = title.trim().to_lowercase();
        if exact {
            title == want
        } else {
            title.contains(want)
        }
    };
    let matches = |p: &[String], exact: bool| {
        p.len() >= wanted.len()
            && p[p.len() - wanted.len()..]
                .iter()
                .zip(&wanted)
                .all(|(t, w)| level_matches(t, w, exact))
            && (wanted.len() == 1 || p.len() == wanted.len())
    };
    for exact in [true, false] {
        let found: Vec<&(Vec<String>, &ContentModule)> =
            all.iter().filter(|(p, _)| matches(p, exact)).collect();
        match found.as_slice() {
            [] => continue,
            [(p, m)] => return Ok((p.clone(), (*m).clone())),
            many => {
                return Err(format!(
                    "{path:?} matches several modules: {}; name one by its id",
                    listed(many)
                ));
            }
        }
    }
    let top: Vec<&(Vec<String>, &ContentModule)> =
        all.iter().filter(|(p, _)| p.len() <= 2).collect();
    Err(format!(
        "no module matches {path:?}; the top modules are: {}",
        listed(&top)
    ))
}

fn files(blocks: &[crate::valence::FileBlock], item: impl Fn(u64) -> Item) -> Vec<FileRef> {
    blocks
        .iter()
        .map(|f| FileRef {
            name: f.file_name.clone(),
            size_bytes: f.size,
            download: item(f.file_id).to_string(),
        })
        .collect()
}

fn links(blocks: &[LinkBlock], origin: &Url) -> Vec<LinkRef> {
    blocks
        .iter()
        .filter_map(|l| {
            Some(LinkRef {
                name: l.link_name.clone(),
                url: absolute(origin, l.href.as_deref())?,
            })
        })
        .collect()
}

/// Whether the folder takes submissions at `now` (Unix seconds): before its start date
/// upcoming, from its end date closed; a folder without availability dates is open.
pub fn phase(folder: &DropboxFolder, now: i64) -> Phase {
    let at = |t: &Option<String>| t.as_deref().and_then(clock::unix_from_utc);
    let availability = folder.availability.as_ref();
    if let Some(start) = availability.and_then(|a| at(&a.start_date))
        && now < start
    {
        return Phase::Upcoming;
    }
    if let Some(end) = availability.and_then(|a| at(&a.end_date))
        && now >= end
    {
        return Phase::Closed;
    }
    Phase::Open
}

pub fn rule(code: Option<u8>) -> Option<SubmissionRule> {
    code.map(|c| match c {
        2 => SubmissionRule::KeepAll,
        3 => SubmissionRule::Overwrite,
        4 => SubmissionRule::OnlyOne,
        _ => SubmissionRule::Unknown,
    })
}

pub fn submission_type(code: u8) -> String {
    match code {
        0 => "file",
        1 => "text",
        2 => "on_paper",
        3 => "observed",
        4 => "file_or_text",
        _ => "unknown",
    }
    .to_owned()
}

/// A folder and the student's own entry in it (`mine`: the `mysubmissions` answer).
pub fn assignment(
    course_id: u64,
    course: &str,
    folder: DropboxFolder,
    mine: Vec<EntityDropbox>,
    now: i64,
    origin: &Url,
) -> Assignment {
    let entry = mine.into_iter().next();
    let state = match entry.as_ref().map(|e| e.status) {
        None | Some(0) => SubmissionState::NotSubmitted,
        Some(1) => SubmissionState::Submitted,
        Some(2) => SubmissionState::Draft,
        Some(3) => SubmissionState::Feedback,
        Some(_) => SubmissionState::Unknown,
    };
    let out_of = folder.assessment.as_ref().and_then(|a| a.score_denominator);
    let fid = folder.id;
    let due = folder.due_date.as_deref().and_then(clock::unix_from_utc);
    let is_late = |s: &crate::valence::Submission| match (
        due,
        s.submission_date.as_deref().and_then(clock::unix_from_utc),
    ) {
        (Some(d), Some(t)) => t > d,
        _ => false,
    };
    let mut submitted_late = false;
    let (submissions, feedback) = match entry {
        None => (Vec::new(), None),
        Some(e) => {
            submitted_late = e.submissions.iter().any(is_late);
            let submissions = e
                .submissions
                .iter()
                .map(|s| SubmissionOut {
                    id: s.id,
                    submitted_at: local(s.submission_date.as_deref()),
                    late: is_late(s),
                    comment: text(s.comment.as_ref()),
                    files: s
                        .files
                        .iter()
                        .filter(|f| !f.is_deleted)
                        .map(|f| FileRef {
                            name: f.file_name.clone(),
                            size_bytes: f.size,
                            download: Item::SubmissionFile {
                                course: course_id,
                                folder: fid,
                                submission: s.id,
                                file: f.file_id,
                            }
                            .to_string(),
                        })
                        .collect(),
                    files_removed: s.files.iter().filter(|f| f.is_deleted).count() as u64,
                })
                .collect();
            let group = e.entity.entity_type.eq_ignore_ascii_case("group");
            let entity = e.entity.entity_id;
            let feedback = e.feedback.map(|f| FeedbackOut {
                graded: f.is_graded,
                score: f.score,
                out_of,
                symbol: f.graded_symbol.clone(),
                text: text(f.feedback.as_ref()),
                files: files(&f.files, |file| Item::FeedbackFile {
                    course: course_id,
                    folder: fid,
                    group,
                    entity,
                    file,
                }),
                links: links(&f.links, origin),
                rubrics: f.rubric_assessments.len(),
            });
            (submissions, feedback)
        }
    };
    Assignment {
        id: fid,
        course_id,
        course: course.to_owned(),
        phase: phase(&folder, now),
        past_due: due.is_some_and(|d| now > d),
        submitted_late,
        note: None,
        name: folder.name,
        instructions: text(folder.custom_instructions.as_ref()),
        due_at: local(folder.due_date.as_deref()),
        available_from: local(
            folder
                .availability
                .as_ref()
                .and_then(|a| a.start_date.as_deref()),
        ),
        available_until: local(
            folder
                .availability
                .as_ref()
                .and_then(|a| a.end_date.as_deref()),
        ),
        submission_type: submission_type(folder.submission_type),
        group: folder.dropbox_type == 1,
        rule: rule(folder.submissions_rule),
        out_of,
        attachments: files(&folder.attachments, |file| Item::FolderFile {
            course: course_id,
            folder: fid,
            file,
        }),
        links: links(&folder.link_attachments, origin),
        state,
        submissions,
        feedback,
    }
}

/// The student's grade values.
pub fn grades(values: Vec<GradeValue>) -> Vec<Grade> {
    values
        .into_iter()
        .map(|g| Grade {
            kind: match g.grade_object_type {
                1 => "numeric",
                2 => "pass_fail",
                3 => "select_box",
                4 => "text",
                5 => "calculated",
                6 => "formula",
                7 => "final_calculated",
                8 => "final_adjusted",
                9 => "category",
                _ => "unknown",
            }
            .to_owned(),
            id: g.grade_object_identifier,
            name: g.grade_object_name,
            displayed: g.displayed_grade.filter(|d| !d.trim().is_empty()),
            points: g.points_numerator,
            out_of: g.points_denominator,
            comment: text(g.comments.as_ref()),
            released_at: local(g.released_date.as_deref()),
            modified_at: local(g.last_modified.as_deref()),
        })
        .collect()
}

/// An announcement of course `course_id`; hidden items are left out by the caller.
pub fn announcement(course_id: u64, course: &str, n: NewsItem) -> Announcement {
    let news = n.id;
    Announcement {
        id: n.id,
        course_id,
        course: course.to_owned(),
        text: text(n.body.as_ref()),
        published_at: local(n.start_date.as_deref().or(n.created_date.as_deref())),
        pinned: n.is_pinned,
        attachments: files(&n.attachments, |file| Item::NewsFile {
            course: course_id,
            news,
            file,
        }),
        title: n.title,
    }
}

pub fn event(e: CalendarEvent) -> Event {
    Event {
        id: e.calendar_event_id,
        course_id: e.org_unit_id,
        course: e.org_unit_name.filter(|n| !n.is_empty()),
        title: e.title,
        description: e.description.filter(|d| !d.trim().is_empty()),
        starts_at: local(e.start_date_time.as_deref()),
        ends_at: local(e.end_date_time.as_deref()),
        all_day: e.is_all_day_event,
        location: e.location_name.filter(|l| !l.trim().is_empty()),
        url: e.calendar_event_view_url,
        link: e.associated_entity.and_then(|a| a.link),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rich_text_prefers_plain_text_and_reads_html_otherwise() {
        let r = |t: Option<&str>, h: Option<&str>| RichText {
            text: t.map(Into::into),
            html: h.map(Into::into),
        };
        assert_eq!(
            text(Some(&r(Some(" a "), Some("<p>b</p>")))).as_deref(),
            Some("a")
        );
        assert_eq!(
            text(Some(&r(Some(""), Some("<p>b <b>c</b></p>\n<p>d</p>")))).as_deref(),
            Some("b c d")
        );
        assert_eq!(text(Some(&r(Some(""), Some("")))), None);
        assert_eq!(text(None), None);
    }

    #[test]
    fn times_become_local_and_unknown_formats_stay() {
        assert_eq!(
            local(Some("2026-10-30T16:00:00.000Z")).as_deref(),
            Some("2026-10-30T17:00")
        );
        assert_eq!(local(Some("morgen")).as_deref(), Some("morgen"));
        assert_eq!(local(Some(" ")), None);
    }
}
