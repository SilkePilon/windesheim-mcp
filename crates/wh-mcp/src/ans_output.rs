//! Structured results of the Ans tools. Every output has a `message` (what to tell the student)
//! and a `notice` when a silent Ans re-login ended the student's Ans session in the browser.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use wh_ans::{Assignment, AssignmentResult, Course, Downloaded, Phase, ResultState};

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
