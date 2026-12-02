//! Structured results of the mijn.windesheim tools. Every output has a `message` (what to tell
//! the student) and a `notice` (set when a silent Ans re-login happened, which a mijn call never
//! does; kept so every tool's result has the same shape).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use wh_mijn::{ActivityKind, NewsItem, NewsKind, OfficialResults, Schedule, Study};

use crate::output::quoted;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ScheduleOutput {
    #[serde(flatten)]
    pub schedule: Schedule,
    pub notice: Option<String>,
    pub message: String,
}

impl ScheduleOutput {
    pub fn new(schedule: Schedule, notice: Option<String>) -> Self {
        let count = |k: ActivityKind| schedule.activities.iter().filter(|a| a.kind == k).count();
        let mut message = format!(
            "{} timetable entr{} from {} to {} (local time): {} lesson(s), {} test(s), {} \
             holiday day(s).",
            schedule.activities.len(),
            if schedule.activities.len() == 1 {
                "y"
            } else {
                "ies"
            },
            schedule.from,
            schedule.to,
            count(ActivityKind::Lesson),
            count(ActivityKind::Test),
            count(ActivityKind::Holiday),
        );
        if !schedule.unknown_kinds.is_empty() {
            let kinds: Vec<String> = schedule.unknown_kinds.iter().map(|k| quoted(k)).collect();
            message.push_str(&format!(
                " Left out entries of a kind this version cannot read yet: {}.",
                kinds.join(", ")
            ));
        }
        Self {
            schedule,
            notice,
            message,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StudyProgressOutput {
    pub studies: Vec<Study>,
    pub notice: Option<String>,
    pub message: String,
}

impl StudyProgressOutput {
    pub fn new(studies: Vec<Study>, notice: Option<String>) -> Self {
        let lines: Vec<String> = studies
            .iter()
            .map(|s| {
                format!(
                    "{}: {} of {} ECTS (propaedeutic phase {} of {})",
                    quoted(&s.name),
                    s.ects_achieved,
                    s.ects_total,
                    s.propaedeutic_ects_achieved,
                    s.propaedeutic_ects_total
                )
            })
            .collect();
        let message = if lines.is_empty() {
            "mijn.windesheim shows no study progress.".to_owned()
        } else {
            format!("{}.", lines.join("; "))
        };
        Self {
            studies,
            notice,
            message,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OfficialResultsOutput {
    #[serde(flatten)]
    pub results: OfficialResults,
    pub notice: Option<String>,
    pub message: String,
}

impl OfficialResultsOutput {
    pub fn new(results: OfficialResults, notice: Option<String>) -> Self {
        let graded = results.courses.iter().filter(|c| c.grade.is_some()).count();
        let message = format!(
            "{} course(s) on mijn.windesheim ({graded} with a final grade), {} test result(s), \
             {} among the latest. These are the official (Osiris) results.",
            results.courses.len(),
            results.tests.len(),
            results.latest.len()
        );
        Self {
            results,
            notice,
            message,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MijnNewsOutput {
    pub items: Vec<NewsItem>,
    pub notice: Option<String>,
    pub message: String,
}

impl MijnNewsOutput {
    pub fn new(items: Vec<NewsItem>, notice: Option<String>) -> Self {
        let count = |k: NewsKind| items.iter().filter(|i| i.kind == k).count();
        let unread = items.iter().filter(|i| i.read == Some(false)).count();
        let message = format!(
            "{} news item(s), {} announcement(s), {} personal message(s) ({unread} unread), newest \
             first.",
            count(NewsKind::News),
            count(NewsKind::Announcement),
            count(NewsKind::Message)
        );
        Self {
            items,
            notice,
            message,
        }
    }
}
