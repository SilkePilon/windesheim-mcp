//! What the parsers read from Ans pages. Texts are Ans' own (mostly Dutch); dates are kept as
//! shown and, when their format is known, also as local Dutch time (`2026-12-15T17:00`).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// A course (`/universities/178/courses`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Course {
    pub id: u64,
    pub name: String,
}

/// One assignment of a course's assignment list. The list shows no points and no hand-in state:
/// those are on the assignment's own pages (`ans_result`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Assignment {
    pub id: u64,
    pub course_id: u64,
    /// The course name (from the page header).
    pub course: String,
    pub title: String,
    /// Ans' kind label: `Inleveropdracht`, `Digitale toets`, …
    pub kind: Option<String>,
    /// Ans' own status chip (`Bezig` while the assignment runs); `None` when Ans shows none.
    pub ans_status: Option<String>,
    /// The date line as Ans shows it (`30 nov, 2026, 09:00-15 dec, 2026, 17:00`).
    pub dates: Option<String>,
    /// Start, local Dutch time, when `dates` has a known format.
    pub starts_at: Option<String>,
    /// End (the deadline of a hand-in assignment), local Dutch time.
    pub ends_at: Option<String>,
    /// Where a test takes place (`Zwolle TC computers`).
    pub location: Option<String>,
}

/// Where an assignment is in time, compared with the current Dutch time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// Not started yet.
    Upcoming,
    /// Started and not ended: hand-ins are possible.
    Open,
    /// Ended.
    Closed,
    /// Ans showed no date in a known format.
    Unknown,
}

impl Assignment {
    /// The phase at `now` (local Dutch time, as from [`crate::when::amsterdam_now`]).
    pub fn phase(&self, now: &str) -> Phase {
        match (&self.starts_at, &self.ends_at) {
            (Some(start), _) if now < start.as_str() => Phase::Upcoming,
            (_, Some(end)) if now < end.as_str() => Phase::Open,
            (_, Some(_)) => Phase::Closed,
            _ => Phase::Unknown,
        }
    }
}

/// A course's assignment list (one page).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AssignmentsPage {
    pub assignments: Vec<Assignment>,
    /// The path of the next page, when Ans links one.
    pub next_page: Option<String>,
}

/// One entry of the results feed (`/my/results`): a result that was published.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FeedEntry {
    pub result_id: u64,
    /// The date heading as Ans shows it (`1 dec, 2026`).
    pub date: String,
    /// The same date as `2026-12-01`, when its format is known.
    pub day: Option<String>,
    pub course: String,
    pub assignment: String,
}

/// The results feed: the newest results and the path to older ones.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ResultsFeed {
    pub entries: Vec<FeedEntry>,
    /// `/my/results.turbo_stream?month=…` for the previous period.
    pub older: Option<String>,
}

/// One assignment in the student's planning (`/my/schedule`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ScheduleItem {
    pub assignment_id: u64,
    pub course: String,
    pub title: String,
    /// RFC 3339 with offset (`2026-11-23T09:00:00+01:00`).
    pub starts_at: String,
    pub ends_at: String,
    /// Ans' own text (`23 nov, 09:00-do, 3 dec, 17:00`).
    pub when: String,
}

/// One week of the planning.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Schedule {
    /// `Week 49`.
    pub week: String,
    pub items: Vec<ScheduleItem>,
    /// `/my/schedule?date=…` of the previous and next week.
    pub previous: Option<String>,
    pub next: Option<String>,
}

/// Points as Ans shows them: `achieved` / `max`, optionally a percentage (`75%`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Score {
    pub achieved: String,
    pub max: String,
    pub percent: Option<String>,
}

impl Score {
    /// `achieved` as a number (accepts a comma decimal: `6,5`).
    pub fn achieved_f64(&self) -> Option<f64> {
        self.achieved.replace(',', ".").parse().ok()
    }

    /// `max` as a number (accepts a comma decimal).
    pub fn max_f64(&self) -> Option<f64> {
        self.max.replace(',', ".").parse().ok()
    }
}

/// A label and value from a result's summary box (`Ingeleverd op`, `Punten`, `Begonnen op`, …).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Fact {
    pub label: String,
    pub value: String,
}

/// One question (criterion) of a result, with a link to its grading view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Question {
    /// `1a`, `1b`, …
    pub code: String,
    pub title: String,
    /// The heading the question is listed under (usually the assignment title).
    pub section: String,
    pub score: Option<Score>,
    /// `/…/grading/view/{submission}?nav=result`.
    pub grading_path: String,
}

/// A result page (`/results/{id}`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ResultPage {
    pub result_id: u64,
    pub assignment_id: Option<u64>,
    pub title: String,
    /// Every label/value pair of the summary box.
    pub facts: Vec<Fact>,
    /// `Ingeleverd op` as Ans shows it (`1 dec, 09:15`).
    pub submitted_at: Option<String>,
    /// `Punten`.
    pub points: Option<Score>,
    pub questions: Vec<Question>,
    /// `Som van behaalde punten`.
    pub total: Option<Score>,
    /// Notices such as `Geen toetsinzage`.
    pub notices: Vec<String>,
    /// `/…/results/{id}/files`.
    pub files_path: Option<String>,
}

/// A learning objective of a question.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Objective {
    pub name: String,
    pub code: String,
}

/// One level of a question's rubric.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Level {
    /// `Niet beoordeelbaar`, `In ontwikkeling`, `Op niveau`, `Boven niveau`, `Geen van de bovenstaande`.
    pub name: String,
    /// `2 ptn`.
    pub points: String,
    pub description: String,
    /// The level the teacher chose.
    pub selected: bool,
    /// The teacher's comments on this level.
    pub comments: Vec<String>,
}

/// A question's grading view (`/…/grading/view/{submission}`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Grading {
    pub submission_id: u64,
    pub result_id: u64,
    /// The question text.
    pub question: String,
    pub objectives: Vec<Objective>,
    pub score: Option<Score>,
    /// All rubric levels in Ans' order (empty when the question has no rubric).
    pub levels: Vec<Level>,
    /// Teacher comments outside the rubric levels.
    pub comments: Vec<String>,
}

/// A file of a result (`/…/results/{id}/files`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AnsFile {
    /// Download with `ans_download` (`/uploads/{id}/download`).
    pub upload_id: u64,
    pub name: String,
    /// `2026-12-01 09:14:20 +0100`.
    pub uploaded_at: Option<String>,
    pub uploaded_by: Option<String>,
}

/// A file on an assignment's uploads page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Upload {
    pub upload_id: u64,
    pub name: String,
    /// `1 dec, 09:14`.
    pub uploaded_at: Option<String>,
}

/// Whether the student has submitted (Ans: "Inleveren") the assignment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UploadState {
    /// The submit form is there: files can be added and the assignment submitted.
    Open,
    /// Ans shows "Ingeleverd".
    Submitted,
}

/// A value that must never be printed (form tokens, signatures).
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(pub String);

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "<{} chars>", self.0.len())
    }
}

/// The submit form (`…/results/{id}/ready`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadyForm {
    pub action: String,
    pub token: Secret,
    /// Ans renders the button without `disabled`.
    pub enabled: bool,
}

/// The object store upload form Ans' Dropzone posts to, and what it tells Ans afterwards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dropzone {
    /// Absolute object store URL (OpenStack Swift form post).
    pub action: String,
    /// The hidden fields in document order (`redirect`, `max_file_size`, `max_file_count`,
    /// `expires`, `bucket`, `signature`).
    pub fields: Vec<(String, Secret)>,
    /// `data-params`: sent to Ans as `upload[…]` after the upload (`assignment_id`, `result_id`,
    /// `type`).
    pub params: Vec<(String, String)>,
    /// Dropzone prefixes the file name with the upload time (`2026-12-01T08:14:18.123Z/`).
    pub with_timestamp: bool,
    /// The size limit in MiB (`data-js-size-limit`).
    pub size_limit_mb: Option<u64>,
    /// Extensions Ans refuses (`.exe`, …), lowercase.
    pub blocked_extensions: Vec<String>,
    /// Where Ans is told about the upload (`data-url`; default `/uploads`).
    pub upload_url: Option<String>,
    /// `data-js-multiple`: whether the assignment takes more than one file (`None` when Ans
    /// does not say).
    pub multiple: Option<bool>,
}

impl Dropzone {
    /// A hidden field's value.
    pub fn field(&self, name: &str) -> Option<&str> {
        self.fields
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.0.as_str())
    }
}

/// An assignment's uploads page (`/…/assignments/{id}/uploads`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadsPage {
    pub assignment_id: u64,
    pub title: String,
    /// The course in the page's breadcrumb.
    pub course: Option<String>,
    /// The result, when Ans shows a "Resultaat" tab.
    pub result_id: Option<u64>,
    pub uploads: Vec<Upload>,
    pub state: UploadState,
    pub ready: Option<ReadyForm>,
    pub dropzone: Option<Dropzone>,
    /// `<meta name="csrf-token">`, sent as `X-CSRF-Token` with Ans' own XHR requests.
    pub csrf_token: Option<Secret>,
}

/// An assignment's state for the student.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ResultState {
    /// Not submitted: files can still be uploaded and the assignment submitted.
    Open,
    /// Submitted (or a result without points): no points shown yet.
    Submitted,
    /// A result with points.
    Graded,
    /// Ans shows neither an uploads page nor a result (a digital test in Schoolyear, an
    /// assignment that has not started, …); `landing` says where Ans went.
    Unavailable,
}

/// One question of a result, with its grading view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct QuestionResult {
    pub code: String,
    pub title: String,
    pub section: String,
    pub score: Option<Score>,
    /// The name of the level the teacher chose.
    pub chosen_level: Option<String>,
    /// Every level with its description (the rubric).
    pub levels: Vec<Level>,
    /// Every teacher comment on this question.
    pub comments: Vec<String>,
    pub objectives: Vec<Objective>,
    /// Why the question's grading view (levels, comments, objectives) could not be read; the
    /// points from the result page are still given. `None` when it was read.
    #[serde(default)]
    pub detail_unavailable: Option<String>,
}

/// A result with everything Ans shows about it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ResultDetail {
    pub result_id: u64,
    pub submitted_at: Option<String>,
    pub points: Option<Score>,
    pub total: Option<Score>,
    pub facts: Vec<Fact>,
    pub notices: Vec<String>,
    pub questions: Vec<QuestionResult>,
    pub files: Vec<AnsFile>,
}

/// `ans_result`: an assignment's state, its uploads and its result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AssignmentResult {
    pub assignment_id: u64,
    pub title: String,
    pub state: ResultState,
    /// The files on the assignment's uploads page.
    pub uploads: Vec<Upload>,
    pub result: Option<ResultDetail>,
    /// For `unavailable`: the path Ans led to.
    pub landing: Option<String>,
}

/// A downloaded file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Downloaded {
    pub upload_id: u64,
    /// Absolute path of the new file.
    pub path: String,
    pub file_name: String,
    pub size_bytes: u64,
    pub content_type: Option<String>,
}

/// What `ans_upload` will do (shown to the student before anything is sent).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct UploadPlan {
    pub assignment_id: u64,
    pub title: String,
    /// The course the assignment belongs to (Ans' breadcrumb).
    pub course: Option<String>,
    /// Absolute path of the local file.
    pub path: String,
    /// The name Ans will list.
    pub file_name: String,
    pub size_bytes: u64,
    /// Modification time (nanoseconds since the Unix epoch, as text): a file changed after the
    /// preview is not uploaded.
    pub modified: String,
    /// The file's device and inode (`dev:ino`, Unix only): a file replaced by another one with
    /// the same size and time is not uploaded either.
    pub file_id: Option<String>,
    /// Files already on the uploads page.
    pub existing: Vec<Upload>,
    /// Ans marks the assignment as taking one file (`data-js-multiple="false"`): with a file
    /// already there, the new one is meant to replace it.
    #[serde(default)]
    pub single_file: bool,
}

impl UploadPlan {
    /// The exact action, to bind a confirmation to.
    pub fn fingerprint(&self) -> String {
        format!(
            "upload\n{}\n{}\n{}\n{}\n{}",
            self.assignment_id,
            self.path,
            self.size_bytes,
            self.modified,
            self.file_id.as_deref().unwrap_or("-")
        )
    }
}

/// What `ans_submit` will do: submit the assignment with exactly these files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SubmitPlan {
    pub assignment_id: u64,
    pub title: String,
    /// The course the assignment belongs to (Ans' breadcrumb).
    pub course: Option<String>,
    pub uploads: Vec<Upload>,
}

impl SubmitPlan {
    /// The exact action (assignment and the ids of its files), to bind a confirmation to.
    pub fn fingerprint(&self) -> String {
        let mut ids: Vec<u64> = self.uploads.iter().map(|u| u.upload_id).collect();
        ids.sort_unstable();
        format!("submit\n{}\n{ids:?}", self.assignment_id)
    }
}

/// A finished upload: the new file and everything now on the uploads page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct UploadDone {
    pub upload: Upload,
    pub uploads: Vec<Upload>,
}

/// A finished submit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SubmitDone {
    pub assignment_id: u64,
    pub title: String,
    pub uploads: Vec<Upload>,
}
