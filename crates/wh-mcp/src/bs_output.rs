//! Structured results of the Brightspace tools. Every output has a `message` (what to tell the
//! student) and a `notice` (set when a silent Ans re-login happened, which a Brightspace call
//! never does; kept so every tool's result has the same shape).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use wh_brightspace::{
    Announcement, Assignment, ContentModule, Course, CourseContent, CourseGrades, Downloaded,
    Event, Phase, SubmissionOut, SubmissionRule, SubmissionState, SubmitPlan,
};

use crate::ans_output::{WriteState, quoted};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BsCoursesOutput {
    pub courses: Vec<Course>,
    pub notice: Option<String>,
    pub message: String,
}

impl BsCoursesOutput {
    pub fn new(courses: Vec<Course>, notice: Option<String>) -> Self {
        let message = match courses.len() {
            0 => "Brightspace lists no active courses (`all: true` also lists ended ones)."
                .to_owned(),
            n => format!("{n} Brightspace course(s)."),
        };
        Self {
            courses,
            notice,
            message,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BsContentOutput {
    #[serde(flatten)]
    pub content: CourseContent,
    pub notice: Option<String>,
    pub message: String,
}

/// Modules, topics and files in `modules` (all levels).
fn count(modules: &[ContentModule]) -> (usize, usize, usize) {
    modules.iter().fold((0, 0, 0), |(m, t, f), module| {
        let (sm, st, sf) = count(&module.modules);
        let files = module
            .topics
            .iter()
            .filter(|t| t.download.is_some())
            .count();
        (m + 1 + sm, t + module.topics.len() + st, f + files + sf)
    })
}

impl BsContentOutput {
    pub fn new(content: CourseContent, notice: Option<String>) -> Self {
        let (modules, topics, files) = count(&content.modules);
        let own_files = content
            .topics
            .iter()
            .filter(|t| t.download.is_some())
            .count();
        let place = match content.path.last() {
            Some(m) => format!("{} in {}", quoted(m), quoted(&content.course)),
            None => quoted(&content.course),
        };
        let message = format!(
            "{place}: {modules} module(s), {} topic(s), {} file(s). Save a file with \
             `bs_download` and its `download` reference.",
            topics + content.topics.len(),
            files + own_files
        );
        Self {
            content,
            notice,
            message,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BsAssignmentsOutput {
    pub assignments: Vec<Assignment>,
    pub notice: Option<String>,
    pub message: String,
}

impl BsAssignmentsOutput {
    pub fn new(assignments: Vec<Assignment>, notice: Option<String>) -> Self {
        let open = assignments
            .iter()
            .filter(|a| a.phase == Phase::Open)
            .count();
        let done = assignments
            .iter()
            .filter(|a| !a.submissions.is_empty())
            .count();
        let feedback = assignments
            .iter()
            .filter(|a| a.state == SubmissionState::Feedback)
            .count();
        let mut message = format!(
            "{} dropbox folder(s): {open} open, {done} with a submission of the student, \
             {feedback} with feedback.",
            assignments.len()
        );
        // a folder whose own entry could not be read has state `unknown`: say why
        for a in assignments.iter().filter(|a| a.note.is_some()) {
            message.push_str(&format!(
                " State unknown for {}: {}.",
                quoted(&a.name),
                a.note.as_deref().unwrap_or_default()
            ));
        }
        Self {
            assignments,
            notice,
            message,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BsGradesOutput {
    pub courses: Vec<CourseGrades>,
    pub notice: Option<String>,
    pub message: String,
}

impl BsGradesOutput {
    pub fn new(courses: Vec<CourseGrades>, notice: Option<String>) -> Self {
        let grades: usize = courses.iter().map(|c| c.grades.len()).sum();
        let none: Vec<String> = courses
            .iter()
            .filter(|c| !c.available)
            .map(|c| quoted(&c.course))
            .collect();
        let mut message = format!("{grades} grade(s) on Brightspace.");
        if !none.is_empty() {
            message.push_str(&format!(
                " No grades in {} (the course shows the student none).",
                none.join(", ")
            ));
        }
        Self {
            courses,
            notice,
            message,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BsAnnouncementsOutput {
    pub announcements: Vec<Announcement>,
    pub notice: Option<String>,
    pub message: String,
}

impl BsAnnouncementsOutput {
    pub fn new(announcements: Vec<Announcement>, notice: Option<String>) -> Self {
        let message = format!("{} announcement(s), newest first.", announcements.len());
        Self {
            announcements,
            notice,
            message,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BsCalendarOutput {
    pub events: Vec<Event>,
    pub notice: Option<String>,
    pub message: String,
}

impl BsCalendarOutput {
    pub fn new(events: Vec<Event>, notice: Option<String>) -> Self {
        let message = format!("{} event(s), by start time.", events.len());
        Self {
            events,
            notice,
            message,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BsDownloadOutput {
    #[serde(flatten)]
    pub file: Downloaded,
    /// `file://` URL of the saved file (also sent as a resource link).
    pub uri: String,
    pub notice: Option<String>,
    pub message: String,
}

/// The `message` of a download (MCP and CLI): Brightspace's file name and the path quoted.
pub fn bs_download_message(file: &Downloaded) -> String {
    format!(
        "Saved {} ({} bytes) to {}.",
        quoted(&file.file_name),
        file.size_bytes,
        quoted(&file.path)
    )
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BsSubmitOutput {
    pub state: WriteState,
    /// What the submission does (shown to the student before it happens).
    pub summary: String,
    pub plan: SubmitPlan,
    /// For `confirmation_required`: how long the code on the student's screen stays valid.
    pub expires_in_secs: Option<u64>,
    /// For `done`: the new submission.
    pub submission: Option<SubmissionOut>,
    /// For `done`: every submission of the student in the folder.
    pub submissions: Vec<SubmissionOut>,
    pub notice: Option<String>,
    pub message: String,
}

/// The summary the student confirms for a submission.
pub fn bs_submit_summary(plan: &SubmitPlan) -> String {
    let mut s = format!(
        "Submit the file {} ({} bytes) from {} to the Brightspace dropbox folder {} (id {}) in \
         the course {}.",
        quoted(&plan.file_name),
        plan.size_bytes,
        quoted(&plan.path),
        quoted(&plan.folder),
        plan.folder_id,
        quoted(&plan.course)
    );
    if plan.past_due {
        s.push_str(&format!(
            " The due date ({}) has passed: Brightspace marks the submission late.",
            plan.due_at.as_deref().unwrap_or("?")
        ));
    }
    if plan.due_soon && !plan.past_due {
        s.push_str(&format!(
            " The due date ({}) is less than 5 minutes away: once it passes before the \
             submission is sent, nothing is submitted and a new preview is needed.",
            plan.due_at.as_deref().unwrap_or("?")
        ));
    }
    if plan.group {
        s.push_str(" This is a group folder: the submission counts for the whole group.");
    }
    // every earlier submission, also one without files (a text-only one)
    let earlier: Vec<String> = plan
        .earlier
        .iter()
        .flat_map(|e| {
            if e.files.is_empty() && e.files_removed > 0 {
                vec!["an earlier submission (files removed)".to_owned()]
            } else if e.files.is_empty() {
                vec!["a text-only submission".to_owned()]
            } else {
                e.files.iter().map(|f| quoted(&f.name)).collect()
            }
        })
        .collect();
    match (plan.rule, earlier.is_empty()) {
        (Some(SubmissionRule::Overwrite), false) => s.push_str(&format!(
            " This replaces the earlier submission ({}).",
            earlier.join(", ")
        )),
        (Some(SubmissionRule::OnlyOne), _) => {
            s.push_str(" The folder takes only one submission: this is the final one.")
        }
        (Some(SubmissionRule::KeepAll), false) => s.push_str(&format!(
            " Earlier submissions stay ({}).",
            earlier.join(", ")
        )),
        (Some(SubmissionRule::Overwrite | SubmissionRule::KeepAll), true) => {}
        (None | Some(SubmissionRule::Unknown), _) => {
            s.push_str(" Brightspace didn't say whether earlier submissions stay or are replaced");
            if earlier.is_empty() {
                s.push('.');
            } else {
                s.push_str(&format!(
                    "; there already are earlier ones ({}).",
                    earlier.join(", ")
                ));
            }
        }
    }
    if let Some(note) = &plan.note {
        s.push(' ');
        s.push_str(note);
    }
    s.push_str(" The student cannot withdraw a submission.");
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(rule: Option<SubmissionRule>, earlier: &[&str]) -> SubmitPlan {
        SubmitPlan {
            course_id: 1,
            course: "BC1".into(),
            folder_id: 2,
            folder: "DP0.1".into(),
            path: "/home/s/verslag.pdf".into(),
            file_name: "verslag.pdf".into(),
            size_bytes: 3,
            modified: "0".into(),
            file_id: None,
            due_at: Some("2026-10-30T17:00".into()),
            past_due: true,
            due_soon: false,
            group: false,
            rule,
            earlier: earlier
                .iter()
                .enumerate()
                .map(|(i, n)| SubmissionOut {
                    id: i as u64,
                    submitted_at: None,
                    late: false,
                    comment: None,
                    files_removed: 0,
                    files: vec![wh_brightspace::FileRef {
                        name: (*n).into(),
                        size_bytes: None,
                        download: "x".into(),
                    }],
                })
                .collect(),
            note: None,
        }
    }

    #[test]
    fn the_summary_says_what_happens_to_earlier_submissions() {
        let s = bs_submit_summary(&plan(Some(SubmissionRule::Overwrite), &["oud.pdf"]));
        assert!(s.starts_with(
            r#"Submit the file "verslag.pdf" (3 bytes) from "/home/s/verslag.pdf" to the Brightspace dropbox folder "DP0.1" (id 2) in the course "BC1"."#
        ), "{s}");
        assert!(s.contains("marks the submission late"), "{s}");
        assert!(
            s.contains(r#"This replaces the earlier submission ("oud.pdf")."#),
            "{s}"
        );
        let s = bs_submit_summary(&plan(Some(SubmissionRule::KeepAll), &["oud.pdf"]));
        assert!(
            s.contains(r#"Earlier submissions stay ("oud.pdf")."#),
            "{s}"
        );
        let s = bs_submit_summary(&plan(None, &["oud.pdf"]));
        assert!(
            s.contains(r#"didn't say whether earlier submissions stay or are replaced; there already are earlier ones ("oud.pdf")."#),
            "{s}"
        );
        let s = bs_submit_summary(&plan(Some(SubmissionRule::Unknown), &[]));
        assert!(s.contains("didn't say whether"), "{s}");
        // a text-only earlier submission counts too
        let mut text_only = plan(Some(SubmissionRule::Overwrite), &["x"]);
        text_only.earlier[0].files.clear();
        let s = bs_submit_summary(&text_only);
        assert!(
            s.contains("This replaces the earlier submission (a text-only submission)."),
            "{s}"
        );
        // one whose files were all deleted is no text-only submission
        let mut removed = plan(Some(SubmissionRule::KeepAll), &["x"]);
        removed.earlier[0].files.clear();
        removed.earlier[0].files_removed = 2;
        let s = bs_submit_summary(&removed);
        assert!(
            s.contains("Earlier submissions stay (an earlier submission (files removed))."),
            "{s}"
        );
        let s = bs_submit_summary(&plan(Some(SubmissionRule::OnlyOne), &[]));
        assert!(s.contains("this is the final one"), "{s}");
        assert!(!s.contains("minutes"), "{s}");
        // a due date close by: confirm quickly, or it is refused
        let mut soon = plan(Some(SubmissionRule::KeepAll), &[]);
        soon.past_due = false;
        soon.due_soon = true;
        let s = bs_submit_summary(&soon);
        assert!(
            s.contains("The due date (2026-10-30T17:00) is less than 5 minutes away"),
            "{s}"
        );
        assert!(
            s.ends_with("The student cannot withdraw a submission."),
            "{s}"
        );
    }
}
