//! The normalised cross-source item and the pure conversions from each source's own shapes.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use wh_http::clock;

/// Where an item comes from.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Ans,
    Brightspace,
    Mijn,
}

impl Origin {
    pub fn as_str(self) -> &'static str {
        match self {
            Origin::Ans => "ans",
            Origin::Brightspace => "brightspace",
            Origin::Mijn => "mijn",
        }
    }
}

impl std::str::FromStr for Origin {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        match s.trim().to_lowercase().as_str() {
            "ans" => Ok(Self::Ans),
            "brightspace" | "bs" => Ok(Self::Brightspace),
            "mijn" => Ok(Self::Mijn),
            other => Err(format!(
                "unknown source {other:?}: use ans, brightspace or mijn"
            )),
        }
    }
}

/// What an item is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// An Ans assignment (its end is the deadline).
    Assignment,
    /// A Brightspace dropbox folder (its due date is the deadline).
    Dropbox,
    /// A Brightspace calendar event.
    Event,
    /// A result published on Ans.
    Result,
    /// An official (Osiris) test result from mijn.windesheim.
    OfficialResult,
    /// A course announcement (Brightspace) or a Windesheim announcement (mijn).
    Announcement,
    /// Windesheim news (mijn).
    News,
    /// A personal message (mijn).
    Message,
    /// An assignment or dropbox folder that was not listed the last time.
    NewAssignment,
}

/// One item of an aggregated tool, whatever its source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Item {
    pub source: Origin,
    pub kind: Kind,
    pub course: Option<String>,
    pub title: String,
    /// The moment the item is about, local Dutch time (`2026-12-15T17:00`, or a date): the
    /// deadline (`deadlines`), the publication or change (`whats_new`).
    pub at: Option<String>,
    /// The same moment in Unix seconds, for sorting and comparing across sources.
    pub at_unix: Option<i64>,
    /// When it opens (Ans start, Brightspace availability), local time.
    pub starts_at: Option<String>,
    pub detail: Option<String>,
    /// The item in its source: `ans:assignment/<id>` (→ `ans_result`, which takes the whole
    /// reference or the number; an Ans result whose assignment is known has this reference too),
    /// `ans:result/<result id>` (an Ans result whose assignment was not found: look it up with
    /// `ans_assignments`), `brightspace:folder/<course>/<id>` (→ `bs_assignments` with the course
    /// id), `brightspace:event/<id>` (→ `bs_calendar`), `brightspace:news/<course>/<id>`
    /// (→ `bs_announcements`), `mijn:test/<id>` (→ `official_results`), `mijn:news/<id>`,
    /// `mijn:announcement/<id>`, `mijn:message/<id>` (→ `mijn_news`).
    pub reference: String,
    pub url: Option<String>,
    /// References of the same item in other sources (merged into this one).
    pub also: Vec<String>,
}

impl Item {
    fn new(source: Origin, kind: Kind, title: &str, reference: String) -> Self {
        Self {
            source,
            kind,
            course: None,
            title: title.trim().to_owned(),
            at: None,
            at_unix: None,
            starts_at: None,
            detail: None,
            reference,
            url: None,
            also: Vec::new(),
        }
    }

    /// Set `at` (local text) and `at_unix` from it.
    fn at(mut self, local: Option<&str>) -> Self {
        self.at = local.map(str::to_owned);
        self.at_unix = local.and_then(clock::unix_from_local);
        self
    }
}

fn join(parts: &[Option<String>]) -> Option<String> {
    let parts: Vec<&str> = parts
        .iter()
        .flatten()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    (!parts.is_empty()).then(|| parts.join("; "))
}

/// An Ans assignment, due at its end.
pub fn ans_assignment(a: &wh_ans::Assignment) -> Item {
    let mut item = Item::new(
        Origin::Ans,
        Kind::Assignment,
        &a.title,
        format!("ans:assignment/{}", a.id),
    )
    .at(a.ends_at.as_deref());
    item.course = Some(a.course.clone());
    item.starts_at = a.starts_at.clone();
    item.detail = join(&[a.kind.clone(), a.location.clone(), a.ans_status.clone()]);
    item
}

/// A Brightspace dropbox folder, due at its due date (else its end).
pub fn bs_folder(a: &wh_brightspace::Assignment) -> Item {
    let due = a.due_at.as_deref().or(a.available_until.as_deref());
    let mut item = Item::new(
        Origin::Brightspace,
        Kind::Dropbox,
        &a.name,
        format!("brightspace:folder/{}/{}", a.course_id, a.id),
    )
    .at(due);
    item.course = Some(a.course.clone());
    item.starts_at = a.available_from.clone();
    let state = serde_json::to_value(a.state)
        .ok()
        .and_then(|v| v.as_str().map(|s| s.replace('_', " ")));
    item.detail = join(&[
        state,
        a.past_due.then(|| "past due".to_owned()),
        a.submitted_late.then(|| "submitted late".to_owned()),
    ]);
    item
}

/// A Brightspace calendar event, at its start.
pub fn bs_event(e: &wh_brightspace::Event) -> Item {
    let mut item = Item::new(
        Origin::Brightspace,
        Kind::Event,
        &e.title,
        format!("brightspace:event/{}", e.id),
    )
    .at(e.starts_at.as_deref());
    item.course = e.course.clone();
    item.detail = join(&[e.location.clone(), e.description.clone()]);
    item.url = e.url.clone();
    item
}

/// A result in Ans' results feed (a date only). With the id of its assignment (when the
/// assignment list names it) the reference is `ans:assignment/<id>`, which `ans_result` takes;
/// else `ans:result/<result id>`.
pub fn ans_feed(f: &wh_ans::FeedEntry, assignment: Option<u64>) -> Item {
    let reference = match assignment {
        Some(id) => format!("ans:assignment/{id}"),
        None => format!("ans:result/{}", f.result_id),
    };
    let mut item =
        Item::new(Origin::Ans, Kind::Result, &f.assignment, reference).at(f.day.as_deref());
    item.course = Some(f.course.clone());
    item.detail = Some(format!(
        "result {} published {} (date only)",
        f.result_id, f.date
    ));
    item
}

/// A Brightspace announcement.
pub fn bs_announcement(a: &wh_brightspace::Announcement) -> Item {
    let mut item = Item::new(
        Origin::Brightspace,
        Kind::Announcement,
        &a.title,
        format!("brightspace:news/{}/{}", a.course_id, a.id),
    )
    .at(a.published_at.as_deref());
    item.course = Some(a.course.clone());
    item.detail = a.text.clone();
    item
}

/// An official test result, at its last change (else its test date).
pub fn mijn_test(t: &wh_mijn::TestResult) -> Item {
    let mut item = Item::new(
        Origin::Mijn,
        Kind::OfficialResult,
        &t.test,
        format!("mijn:test/{}", t.id),
    )
    .at(t.modified_at.as_deref().or(t.tested_on.as_deref()));
    item.course = t.course.clone();
    item.detail = Some(format!("{} ({})", t.grade, t.status));
    item
}

/// A news item, announcement or personal message from mijn.windesheim.
pub fn mijn_news(n: &wh_mijn::NewsItem) -> Item {
    let (kind, prefix) = match n.kind {
        wh_mijn::NewsKind::News => (Kind::News, "news"),
        wh_mijn::NewsKind::Announcement => (Kind::Announcement, "announcement"),
        wh_mijn::NewsKind::Message => (Kind::Message, "message"),
    };
    let mut item = Item::new(
        Origin::Mijn,
        kind,
        &n.title,
        format!("mijn:{prefix}/{}", n.id),
    )
    .at(n.published_at.as_deref());
    item.detail = n.text.clone();
    item.url = n.url.clone();
    item
}

/// `item` as a newly listed assignment (`whats_new`): no moment of its own (the list does not say
/// when it appeared); its deadline goes into the detail.
pub fn as_new(mut item: Item) -> Item {
    let due = item.at.take().map(|d| format!("due {d}"));
    item.at_unix = None;
    item.detail = join(&[due, item.detail.take()]);
    item.kind = Kind::NewAssignment;
    item
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sources_parse_by_name() {
        assert_eq!("BS".parse::<Origin>(), Ok(Origin::Brightspace));
        assert_eq!("mijn".parse::<Origin>(), Ok(Origin::Mijn));
        assert!("outlook".parse::<Origin>().is_err());
    }

    #[test]
    fn a_local_moment_also_gets_its_unix_time() {
        let item = Item::new(Origin::Ans, Kind::Assignment, " T ", "r".into())
            .at(Some("2026-12-15T17:00"));
        assert_eq!(item.title, "T");
        assert_eq!(item.at_unix, clock::unix_from_local("2026-12-15T17:00"));
        let item = Item::new(Origin::Ans, Kind::Assignment, "T", "r".into()).at(Some("soon"));
        assert_eq!((item.at.as_deref(), item.at_unix), (Some("soon"), None));
    }
}
