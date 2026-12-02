//! Structured results of the Ans tools. Every output has a `message` (what to tell the student)
//! and a `notice` when a silent Ans re-login ended the student's Ans session in the browser.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use wh_ans::{
    Assignment, AssignmentResult, Course, Downloaded, Phase, ResultState, SubmitPlan, Upload,
    UploadPlan,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CoursesOutput {
    pub courses: Vec<Course>,
    /// Set when Ans was logged in again without 2FA, which ended the student's Ans session in
    /// the browser: tell the student.
    pub notice: Option<String>,
    pub message: String,
}

impl CoursesOutput {
    pub fn new(courses: Vec<Course>, notice: Option<String>) -> Self {
        let message = match courses.len() {
            0 => "Ans lists no courses for this school year.".to_owned(),
            n => format!("{n} course(s) on Ans."),
        };
        Self {
            courses,
            notice,
            message,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AssignmentOut {
    #[serde(flatten)]
    pub assignment: Assignment,
    /// Upcoming, open (hand-ins possible), closed, or unknown (no readable date).
    pub phase: Phase,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AssignmentsOutput {
    /// The local Dutch time the phases were computed for.
    pub now: String,
    pub assignments: Vec<AssignmentOut>,
    pub notice: Option<String>,
    pub message: String,
}

impl AssignmentsOutput {
    pub fn new(now: String, assignments: Vec<AssignmentOut>, notice: Option<String>) -> Self {
        let open = assignments
            .iter()
            .filter(|a| a.phase == Phase::Open)
            .count();
        let message = format!(
            "{} assignment(s), {open} open. Points and hand-in state per assignment: `ans_result`.",
            assignments.len()
        );
        Self {
            now,
            assignments,
            notice,
            message,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ResultOutput {
    #[serde(flatten)]
    pub result: AssignmentResult,
    pub notice: Option<String>,
    pub message: String,
}

impl ResultOutput {
    pub fn new(result: AssignmentResult, notice: Option<String>) -> Self {
        let points = result
            .result
            .as_ref()
            .and_then(|r| r.points.as_ref().or(r.total.as_ref()))
            .map(|p| match &p.percent {
                Some(pct) => format!("{} / {} ({pct})", p.achieved, p.max),
                None => format!("{} / {}", p.achieved, p.max),
            });
        let message = match result.state {
            ResultState::Graded => format!(
                "\"{}\" is graded: {}.",
                result.title,
                points.unwrap_or_else(|| "points per question below".into())
            ),
            ResultState::Submitted => format!(
                "\"{}\" is submitted; Ans shows no points (yet).",
                result.title
            ),
            ResultState::Open => format!(
                "\"{}\" is not submitted yet; {} file(s) uploaded.",
                result.title,
                result.uploads.len()
            ),
            ResultState::Unavailable => format!(
                "Ans shows no uploads page or result for this assignment (it opens {}).",
                result.landing.as_deref().unwrap_or("another page")
            ),
        };
        Self {
            result,
            notice,
            message,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DownloadOutput {
    #[serde(flatten)]
    pub file: Downloaded,
    /// `file://` URL of the saved file (also sent as a resource link).
    pub uri: String,
    pub notice: Option<String>,
    pub message: String,
}

/// How a write tool call ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WriteState {
    /// Done on Ans.
    Done,
    /// Nothing was done: show `summary` to the student and, only when they agree, call the tool
    /// again with the same arguments and `confirm_token`.
    ConfirmationRequired,
    /// The student did not confirm; nothing was done.
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct UploadOutput {
    pub state: WriteState,
    /// What the upload does (shown to the student before it happens).
    pub summary: String,
    pub plan: UploadPlan,
    /// For `confirmation_required`: pass back to confirm (once, see `expires_in_secs`).
    pub confirm_token: Option<String>,
    pub expires_in_secs: Option<u64>,
    /// For `done`: the new file on Ans.
    pub upload: Option<Upload>,
    /// For `done`: every file now on the assignment's uploads page.
    pub uploads: Vec<Upload>,
    pub notice: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SubmitOutput {
    pub state: WriteState,
    /// What the submit does (shown to the student before it happens).
    pub summary: String,
    pub plan: SubmitPlan,
    pub confirm_token: Option<String>,
    pub expires_in_secs: Option<u64>,
    /// For `done`: the files submitted.
    pub uploads: Vec<Upload>,
    pub notice: Option<String>,
    pub message: String,
}

/// The summary the student confirms for an upload.
pub fn upload_summary(plan: &UploadPlan) -> String {
    let mut s = format!(
        "Upload {} ({} bytes) from {} to the Ans assignment \"{}\" ({}). It is not submitted yet; \
         submitting is a separate step.",
        plan.file_name, plan.size_bytes, plan.path, plan.title, plan.assignment_id
    );
    if !plan.existing.is_empty() {
        let names: Vec<&str> = plan.existing.iter().map(|u| u.name.as_str()).collect();
        s.push_str(&format!(" Already on Ans: {}.", names.join(", ")));
    }
    s
}

/// The summary the student confirms for a submit.
pub fn submit_summary(plan: &SubmitPlan) -> String {
    let names: Vec<&str> = plan.uploads.iter().map(|u| u.name.as_str()).collect();
    format!(
        "Submit the Ans assignment \"{}\" ({}) definitively with: {}. This cannot be undone.",
        plan.title,
        plan.assignment_id,
        names.join(", ")
    )
}

/// The `message` when confirmation is needed: what the agent must do.
pub fn confirmation_message(tool: &str, ttl_secs: u64) -> String {
    format!(
        "Nothing was done yet. Show the student `summary` and ask for explicit approval. Only when \
         they agree, call `{tool}` again with the same arguments and `confirm_token` (valid {} \
         minute(s), once).",
        ttl_secs.div_ceil(60)
    )
}
