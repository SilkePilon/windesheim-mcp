//! What the mijn tools return. Texts are Windesheim's own (mostly Dutch); times are local Dutch
//! time (`2026-12-01T10:30`), dates `2026-11-06`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The student as `me` names them (only what other queries need).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Me {
    pub windesheim_id: String,
    pub display_name: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ActivityKind {
    /// A lesson, lecture or other teaching activity.
    Lesson,
    /// A test (toets) with its location.
    Test,
    /// A study counselling appointment.
    Counselling,
    /// A holiday (one entry per day).
    Holiday,
    /// An event for the whole school or faculty.
    Event,
}

/// One entry of the timetable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Activity {
    pub id: String,
    pub kind: ActivityKind,
    pub title: String,
    pub course_code: Option<String>,
    pub course: Option<String>,
    pub starts_at: Option<String>,
    pub ends_at: Option<String>,
    /// Room or location (`T4.03`, `G1 en G2 (Zwolle)`).
    pub location: Option<String>,
    pub teachers: Vec<String>,
    /// Class groups (`ICTBC1x`).
    pub groups: Vec<String>,
    /// Extra text from the timetable (publication text or a comment that is not the title).
    pub note: Option<String>,
}

/// The timetable of a date range.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Schedule {
    /// First and last day (local dates, inclusive).
    pub from: String,
    pub to: String,
    pub activities: Vec<Activity>,
    /// Kinds of entries this version cannot read yet (GraphQL type names), left out.
    pub unknown_kinds: Vec<String>,
}

/// Progress in one study (WOS: `studyProgressWOS`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Study {
    pub isat_code: String,
    pub name: String,
    pub ects_achieved: i64,
    pub ects_total: i64,
    pub propaedeutic_ects_achieved: i64,
    pub propaedeutic_ects_total: i64,
}

/// The final result of a course (Osiris).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CourseResult {
    /// The course id (`V.ICTBC1`), also its code.
    pub id: String,
    pub name: String,
    pub ects: i64,
    /// The grade, when there is one.
    pub grade: Option<String>,
    pub status: Option<String>,
    pub tested_on: Option<String>,
    pub isat_code: String,
}

/// One official test result (Osiris).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TestResult {
    pub id: String,
    pub course_code: Option<String>,
    pub course: Option<String>,
    pub test: String,
    pub grade: String,
    /// `Definitief`, `Voorlopig`, …
    pub status: String,
    /// The result that counts now (an older attempt is `false`).
    pub current: bool,
    pub tested_on: Option<String>,
    /// When the result last changed (local time).
    pub modified_at: Option<String>,
}

/// Course results, the test results per course, and the latest test results.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OfficialResults {
    pub courses: Vec<CourseResult>,
    pub tests: Vec<TestResult>,
    pub latest: Vec<TestResult>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NewsKind {
    /// Windesheim news.
    News,
    /// Announcements (mededelingen).
    Announcement,
    /// Personal messages (results, enrollments).
    Message,
}

impl std::str::FromStr for NewsKind {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        match s.trim().to_lowercase().as_str() {
            "news" => Ok(Self::News),
            "announcement" | "announcements" => Ok(Self::Announcement),
            "message" | "messages" => Ok(Self::Message),
            other => Err(format!(
                "unknown kind {other:?}: use news, announcement or message"
            )),
        }
    }
}

/// A news item, announcement or personal message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NewsItem {
    pub id: String,
    pub kind: NewsKind,
    pub title: String,
    pub text: Option<String>,
    /// When it was published (local time). For announcements the API only gives the last
    /// change, so it is that.
    pub published_at: Option<String>,
    pub url: Option<String>,
    pub urgent: bool,
    /// Personal messages only: whether the student read it in mijn.windesheim.
    pub read: Option<bool>,
    /// Who it is for (`Studenten Zwolle`), for news and announcements.
    pub audience: Option<String>,
    /// `Standaard`, `Mededeling`, `Huishoudelijk`, `TestResultNew`, …
    pub category: Option<String>,
}

/// News, announcements and messages, with what the reader should know about the list itself
/// (items left out, a cap that was reached).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct News {
    /// Newest first.
    pub items: Vec<NewsItem>,
    /// Remarks about the list (e.g. "only the newest 20 news items were read").
    pub notes: Vec<String>,
}
