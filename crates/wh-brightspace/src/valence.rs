//! Valence API answers as Brightspace sends them (PascalCase JSON). Fields this crate does not use
//! are ignored; a field it relies on is required, so a changed answer is a parse error instead
//! of an empty list. Shapes were checked against the live answers of 2026-12-02 (`lp` 1.57, `le`
//! 1.98; `tests/fixtures/README.md`) and the Valence reference.

use serde::Deserialize;

/// One page of a `PagedResultSet` (enrollments): the next page is the same request with
/// `bookmark=<Bookmark>` while `HasMoreItems` is true.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct PagedResultSet<T> {
    pub paging_info: PagingInfo,
    pub items: Vec<T>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct PagingInfo {
    pub bookmark: Option<String>,
    pub has_more_items: bool,
}

/// One page of an `ObjectListPage` (calendar): `Next` is the URL of the next page, or null.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct ObjectListPage<T> {
    pub next: Option<String>,
    pub objects: Vec<T>,
}

/// Valence `RichText`: both forms of a text.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct RichText {
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub html: Option<String>,
}

/// `GET /d2l/api/lp/(v)/users/whoami`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct WhoAmI {
    pub identifier: String,
    pub unique_name: Option<String>,
}

/// One enrollment (`MyOrgUnitInfo`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct MyOrgUnitInfo {
    pub org_unit: OrgUnitInfo,
    pub access: AccessInfo,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct OrgUnitInfo {
    pub id: u64,
    #[serde(rename = "Type")]
    pub kind: OrgUnitType,
    pub name: String,
    pub code: Option<String>,
    pub home_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct OrgUnitType {
    pub id: u64,
    pub code: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct AccessInfo {
    pub is_active: bool,
    pub start_date: Option<String>,
    pub end_date: Option<String>,
    pub can_access: bool,
    pub last_accessed: Option<String>,
}

/// `GET /d2l/api/le/(v)/(orgUnitId)/content/toc`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Toc {
    pub modules: Vec<TocModule>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct TocModule {
    pub module_id: u64,
    pub title: String,
    pub description: Option<RichText>,
    pub is_hidden: bool,
    #[serde(default)]
    pub is_locked: bool,
    pub start_date_time: Option<String>,
    pub end_date_time: Option<String>,
    pub modules: Vec<TocModule>,
    pub topics: Vec<TocTopic>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct TocTopic {
    pub topic_id: u64,
    pub title: String,
    /// `File`, `Link`, … (Brightspace's own names).
    pub type_identifier: String,
    pub url: Option<String>,
    pub is_hidden: bool,
    #[serde(default)]
    pub is_locked: bool,
    #[serde(default)]
    pub is_broken: bool,
    #[serde(default)]
    pub unread: bool,
    pub start_date_time: Option<String>,
    pub end_date_time: Option<String>,
    pub last_modified_date: Option<String>,
    pub description: Option<RichText>,
}

/// A file block (`FileId`, `FileName`, `Size`; news attachments call the size `FileSize`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct FileBlock {
    pub file_id: u64,
    pub file_name: String,
    #[serde(alias = "FileSize")]
    pub size: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct LinkBlock {
    pub link_name: Option<String>,
    pub href: Option<String>,
}

/// `GET /d2l/api/le/(v)/(orgUnitId)/dropbox/folders/` (one folder).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct DropboxFolder {
    pub id: u64,
    pub name: String,
    pub custom_instructions: Option<RichText>,
    pub attachments: Vec<FileBlock>,
    #[serde(default)]
    pub link_attachments: Vec<LinkBlock>,
    /// Null: always available.
    pub availability: Option<Availability>,
    pub due_date: Option<String>,
    pub assessment: Option<Assessment>,
    pub is_hidden: bool,
    /// 1 group, 2 individual.
    pub dropbox_type: u8,
    /// 0 file, 1 text, 2 on paper, 3 observed, 4 file or text.
    pub submission_type: u8,
    /// `le` 1.98+: 2 keep all, 3 overwrite, 4 only one. Live answers spell it `SubmissionsRule`,
    /// the reference `SubmissionRule`.
    #[serde(alias = "SubmissionRule")]
    pub submissions_rule: Option<u8>,
    /// 0 = any file type (the only value seen live); other values are not documented.
    pub allowable_file_type: Option<i64>,
    pub custom_allowable_file_types: Option<serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Availability {
    pub start_date: Option<String>,
    pub end_date: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Assessment {
    pub score_denominator: Option<f64>,
}

/// `GET …/dropbox/folders/(folderId)/submissions/mysubmissions/` (one entity: the student, or
/// their group).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct EntityDropbox {
    pub entity: Entity,
    /// 0 unsubmitted, 1 submitted, 2 draft, 3 published (feedback).
    pub status: u8,
    pub feedback: Option<Feedback>,
    pub submissions: Vec<Submission>,
    pub completion_date: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Entity {
    pub entity_id: u64,
    /// `User` or `Group`.
    pub entity_type: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Submission {
    pub id: u64,
    pub submission_date: Option<String>,
    pub comment: Option<RichText>,
    pub files: Vec<SubmissionFile>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct SubmissionFile {
    pub file_id: u64,
    pub file_name: String,
    pub size: Option<u64>,
    #[serde(default)]
    pub is_deleted: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Feedback {
    pub score: Option<f64>,
    pub feedback: Option<RichText>,
    #[serde(default)]
    pub rubric_assessments: Vec<serde_json::Value>,
    #[serde(default)]
    pub is_graded: bool,
    pub files: Vec<FileBlock>,
    #[serde(default)]
    pub links: Vec<LinkBlock>,
    pub graded_symbol: Option<String>,
}

/// `GET /d2l/api/le/(v)/(orgUnitId)/grades/values/myGradeValues/` (one value).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct GradeValue {
    pub grade_object_identifier: String,
    pub grade_object_name: String,
    pub grade_object_type: u8,
    pub grade_object_type_name: Option<String>,
    pub displayed_grade: Option<String>,
    pub points_numerator: Option<f64>,
    pub points_denominator: Option<f64>,
    pub comments: Option<RichText>,
    pub last_modified: Option<String>,
    pub released_date: Option<String>,
}

/// `GET /d2l/api/le/(v)/(orgUnitId)/news/` (one item).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct NewsItem {
    pub id: u64,
    pub is_hidden: bool,
    pub attachments: Vec<FileBlock>,
    pub title: String,
    pub body: Option<RichText>,
    pub created_date: Option<String>,
    pub start_date: Option<String>,
    #[serde(default)]
    pub is_pinned: bool,
}

/// `GET /d2l/api/le/(v)/calendar/events/myEvents/` (one event).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct CalendarEvent {
    pub calendar_event_id: u64,
    pub org_unit_id: Option<u64>,
    pub org_unit_name: Option<String>,
    pub title: String,
    pub description: Option<String>,
    pub start_date_time: Option<String>,
    pub end_date_time: Option<String>,
    #[serde(default)]
    pub is_all_day_event: bool,
    pub location_name: Option<String>,
    pub calendar_event_view_url: Option<String>,
    pub associated_entity: Option<AssociatedEntity>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct AssociatedEntity {
    pub associated_entity_type: Option<String>,
    pub link: Option<String>,
}

/// `GET /d2l/lp/auth/xsrf-tokens` (not part of the documented Valence API: Brightspace's own
/// pages use it; D2L staff describe it as the XSRF token of a browser-session for calls other
/// than GET). No `Debug`: the token is a secret.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct XsrfTokens {
    #[serde(rename = "referrerToken")]
    pub referrer_token: String,
}
