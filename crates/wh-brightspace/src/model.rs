//! What the Brightspace tools return (snake_case JSON with a schema). Times are local Dutch time
//! (`2026-10-30T17:00`) unless a field says UTC. Files carry a `download` reference for
//! `bs_download` ([`Item`]).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// A course offering the student is enrolled in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Course {
    /// The org unit id (used by every other Brightspace tool).
    pub id: u64,
    pub name: String,
    pub code: Option<String>,
    /// Brightspace's own "active" flag of the enrollment.
    pub active: bool,
    pub can_access: bool,
    /// When the student last opened the course (local time).
    pub last_accessed: Option<String>,
    pub home_url: Option<String>,
}

/// A module of a course's content, with its sub-modules and topics.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ContentModule {
    pub id: u64,
    pub title: String,
    pub description: Option<String>,
    pub hidden: bool,
    pub locked: bool,
    pub starts_at: Option<String>,
    pub ends_at: Option<String>,
    pub modules: Vec<ContentModule>,
    pub topics: Vec<ContentTopic>,
}

/// A content topic: a file (downloadable), a link, or another kind Brightspace names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ContentTopic {
    pub id: u64,
    pub title: String,
    /// `file`, `link`, or Brightspace's own name in lower case.
    pub kind: String,
    /// For a link: where it goes. For a file: its address on Brightspace (needs the session; use
    /// `download`).
    pub url: Option<String>,
    /// For a file: the reference for `bs_download`.
    pub download: Option<String>,
    pub hidden: bool,
    pub locked: bool,
    /// Brightspace marks the topic as broken (a missing file or link).
    pub broken: bool,
    /// Brightspace shows the topic as new for the student.
    pub unread: bool,
    pub starts_at: Option<String>,
    pub ends_at: Option<String>,
    pub modified_at: Option<String>,
    pub description: Option<String>,
}

/// A course's content, or one module of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CourseContent {
    pub course_id: u64,
    pub course: String,
    /// The titles leading to the module shown (empty: the whole course).
    pub path: Vec<String>,
    pub modules: Vec<ContentModule>,
    /// The module's own topics (empty for the whole course: its topics sit in modules).
    pub topics: Vec<ContentTopic>,
}

/// A file on Brightspace and how to download it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FileRef {
    pub name: String,
    pub size_bytes: Option<u64>,
    /// The reference for `bs_download`.
    pub download: String,
}

/// A link (in a folder or in feedback).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LinkRef {
    pub name: Option<String>,
    pub url: String,
}

/// Whether the folder takes submissions now ([`Assignment::phase`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// Before the folder's start date.
    Upcoming,
    /// Submissions possible (after the due date they are late, see `past_due`).
    Open,
    /// After the folder's end date.
    Closed,
}

/// The student's state in a folder (Valence `Status`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SubmissionState {
    NotSubmitted,
    Submitted,
    Draft,
    /// Feedback (and maybe a score) is published.
    Feedback,
    Unknown,
}

/// What a later submission does to earlier ones (Valence `SubmissionsRule`, `le` 1.98+).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SubmissionRule {
    /// Every submission is kept.
    KeepAll,
    /// A new submission replaces the earlier one.
    Overwrite,
    /// Only one submission is allowed.
    OnlyOne,
    Unknown,
}

/// A dropbox folder (assignment) with the student's submissions and feedback.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Assignment {
    /// The folder id.
    pub id: u64,
    pub course_id: u64,
    pub course: String,
    pub name: String,
    pub instructions: Option<String>,
    /// The deadline (local time); after it a submission is late.
    pub due_at: Option<String>,
    pub available_from: Option<String>,
    /// After this (local time) the folder takes no submissions.
    pub available_until: Option<String>,
    pub phase: Phase,
    /// The due date has passed (a folder flag, whatever the student did).
    pub past_due: bool,
    /// At least one submission came in after the due date.
    pub submitted_late: bool,
    /// Why `state` is `unknown`, when the student's own entry could not be read.
    pub note: Option<String>,
    /// `file`, `text`, `on_paper`, `observed`, `file_or_text`.
    pub submission_type: String,
    /// A group folder: one submission for the whole group.
    pub group: bool,
    pub rule: Option<SubmissionRule>,
    /// The maximum score, when the folder has one.
    pub out_of: Option<f64>,
    pub attachments: Vec<FileRef>,
    pub links: Vec<LinkRef>,
    pub state: SubmissionState,
    pub submissions: Vec<SubmissionOut>,
    pub feedback: Option<FeedbackOut>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SubmissionOut {
    pub id: u64,
    pub submitted_at: Option<String>,
    /// Submitted after the folder's due date.
    pub late: bool,
    pub comment: Option<String>,
    pub files: Vec<FileRef>,
    /// How many of the submission's files were deleted (they are not in `files`).
    #[serde(default)]
    pub files_removed: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FeedbackOut {
    /// False: the feedback is still a draft.
    pub graded: bool,
    pub score: Option<f64>,
    pub out_of: Option<f64>,
    /// The grade scheme symbol, when the folder uses one.
    pub symbol: Option<String>,
    pub text: Option<String>,
    pub files: Vec<FileRef>,
    pub links: Vec<LinkRef>,
    /// How many rubric assessments Brightspace returned (their content is not read yet).
    pub rubrics: usize,
}

/// The student's grades in one course.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CourseGrades {
    pub course_id: u64,
    pub course: String,
    /// False: the course shows the student no grades (no grades tool, or none released).
    pub available: bool,
    pub grades: Vec<Grade>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Grade {
    pub id: String,
    pub name: String,
    /// `numeric`, `pass_fail`, `select_box`, `text`, `calculated`, `formula`,
    /// `final_calculated`, `final_adjusted`, `category`.
    pub kind: String,
    /// The grade as Brightspace shows it.
    pub displayed: Option<String>,
    pub points: Option<f64>,
    pub out_of: Option<f64>,
    pub comment: Option<String>,
    pub released_at: Option<String>,
    pub modified_at: Option<String>,
}

/// An announcement (news item).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Announcement {
    pub id: u64,
    pub course_id: u64,
    pub course: String,
    pub title: String,
    pub text: Option<String>,
    /// When it was published (its start date, else its creation date; local time).
    pub published_at: Option<String>,
    pub pinned: bool,
    pub attachments: Vec<FileRef>,
}

/// A calendar event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Event {
    pub id: u64,
    pub course_id: Option<u64>,
    pub course: Option<String>,
    pub title: String,
    pub description: Option<String>,
    pub starts_at: Option<String>,
    pub ends_at: Option<String>,
    pub all_day: bool,
    pub location: Option<String>,
    /// The event on Brightspace.
    pub url: Option<String>,
    /// What the event belongs to (a content topic, a folder, …) on Brightspace.
    pub link: Option<String>,
}

/// What `bs_submit` will do (shown to the student before anything is sent).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SubmitPlan {
    pub course_id: u64,
    pub course: String,
    pub folder_id: u64,
    pub folder: String,
    /// Absolute path of the local file, without symlinks.
    pub path: String,
    pub file_name: String,
    pub size_bytes: u64,
    /// Modification time (nanoseconds since the Unix epoch, as text).
    pub modified: String,
    /// `dev:ino` (Unix only).
    pub file_id: Option<String>,
    pub due_at: Option<String>,
    /// The deadline has passed: Brightspace marks the submission late.
    pub past_due: bool,
    /// The due date is less than 5 minutes away: once it passes, the submission is refused (a
    /// new preview is needed).
    pub due_soon: bool,
    /// A group folder: the submission counts for the whole group.
    pub group: bool,
    pub rule: Option<SubmissionRule>,
    /// The student's submissions in this folder so far.
    pub earlier: Vec<SubmissionOut>,
    /// Something the student should know before confirming (an unknown file type limit).
    pub note: Option<String>,
}

impl SubmitPlan {
    /// What the confirmation is bound to: the folder, exactly this file, and the submissions
    /// the summary named (a folder that changed needs a new confirmation).
    pub fn fingerprint(&self) -> String {
        let mut earlier: Vec<u64> = self.earlier.iter().map(|s| s.id).collect();
        earlier.sort_unstable();
        format!(
            "bs_submit\n{}\n{}\n{}\n{}\n{}\n{}\n{earlier:?}\n{:?}\n{}\n{}",
            self.course_id,
            self.folder_id,
            self.path,
            self.size_bytes,
            self.modified,
            self.file_id.as_deref().unwrap_or("-"),
            self.rule,
            self.group,
            self.past_due
        )
    }
}

/// A confirmed submission: the new one and every submission now in the folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SubmitDone {
    pub submission: SubmissionOut,
    pub submissions: Vec<SubmissionOut>,
}

/// A downloaded file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Downloaded {
    /// The reference it was downloaded by.
    pub item: String,
    /// Absolute path of the new file.
    pub path: String,
    pub file_name: String,
    pub size_bytes: u64,
    pub content_type: Option<String>,
}

/// Something `bs_download` can fetch. Its text form (`topic/202642/1698579`) is what the read
/// tools put in `download`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item {
    /// A content file topic.
    Topic { course: u64, topic: u64 },
    /// A file the teacher attached to a dropbox folder.
    FolderFile { course: u64, folder: u64, file: u64 },
    /// A file of one of the student's own submissions.
    SubmissionFile {
        course: u64,
        folder: u64,
        submission: u64,
        file: u64,
    },
    /// A feedback file (`group`: the folder is a group folder).
    FeedbackFile {
        course: u64,
        folder: u64,
        group: bool,
        entity: u64,
        file: u64,
    },
    /// An announcement's attachment.
    NewsFile { course: u64, news: u64, file: u64 },
}

impl std::fmt::Display for Item {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match *self {
            Item::Topic { course, topic } => write!(f, "topic/{course}/{topic}"),
            Item::FolderFile {
                course,
                folder,
                file,
            } => write!(f, "folder/{course}/{folder}/{file}"),
            Item::SubmissionFile {
                course,
                folder,
                submission,
                file,
            } => write!(f, "submission/{course}/{folder}/{submission}/{file}"),
            Item::FeedbackFile {
                course,
                folder,
                group,
                entity,
                file,
            } => {
                let kind = if group { "group" } else { "user" };
                write!(f, "feedback/{course}/{folder}/{kind}/{entity}/{file}")
            }
            Item::NewsFile { course, news, file } => write!(f, "news/{course}/{news}/{file}"),
        }
    }
}

impl std::str::FromStr for Item {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        let bad = || {
            format!(
                "{s:?} is not a Brightspace download reference (the `download` field of a \
                 Brightspace tool's result, like topic/202642/1698579)"
            )
        };
        let parts: Vec<&str> = s.trim().split('/').collect();
        let n = |i: usize| -> Result<u64, String> {
            parts.get(i).and_then(|p| p.parse().ok()).ok_or_else(bad)
        };
        let item = match (parts.first().copied(), parts.len()) {
            (Some("topic"), 3) => Item::Topic {
                course: n(1)?,
                topic: n(2)?,
            },
            (Some("folder"), 4) => Item::FolderFile {
                course: n(1)?,
                folder: n(2)?,
                file: n(3)?,
            },
            (Some("submission"), 5) => Item::SubmissionFile {
                course: n(1)?,
                folder: n(2)?,
                submission: n(3)?,
                file: n(4)?,
            },
            (Some("feedback"), 6) => Item::FeedbackFile {
                course: n(1)?,
                folder: n(2)?,
                group: match parts[3] {
                    "user" => false,
                    "group" => true,
                    _ => return Err(bad()),
                },
                entity: n(4)?,
                file: n(5)?,
            },
            (Some("news"), 4) => Item::NewsFile {
                course: n(1)?,
                news: n(2)?,
                file: n(3)?,
            },
            _ => return Err(bad()),
        };
        Ok(item)
    }
}

impl Item {
    /// The Valence path that answers with the file (`le` version `le`).
    pub fn path(&self, le: &str) -> String {
        match *self {
            Item::Topic { course, topic } => {
                format!("/d2l/api/le/{le}/{course}/content/topics/{topic}/file?stream=false")
            }
            Item::FolderFile {
                course,
                folder,
                file,
            } => format!("/d2l/api/le/{le}/{course}/dropbox/folders/{folder}/attachments/{file}"),
            Item::SubmissionFile {
                course,
                folder,
                submission,
                file,
            } => format!(
                "/d2l/api/le/{le}/{course}/dropbox/folders/{folder}/submissions/{submission}/files/{file}"
            ),
            Item::FeedbackFile {
                course,
                folder,
                group,
                entity,
                file,
            } => {
                let kind = if group { "group" } else { "user" };
                format!(
                    "/d2l/api/le/{le}/{course}/dropbox/folders/{folder}/feedback/{kind}/{entity}/attachments/{file}"
                )
            }
            Item::NewsFile { course, news, file } => {
                format!("/d2l/api/le/{le}/{course}/news/{news}/attachments/{file}")
            }
        }
    }
}
