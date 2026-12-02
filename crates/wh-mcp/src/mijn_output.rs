//! Structured results of the mijn.windesheim tools. Every output has a `message` (what to tell
//! the student) and a `notice` (set when a silent Ans re-login happened, which a mijn call never
//! does; kept so every tool's result has the same shape).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use wh_mijn::{ActivityKind, News, NewsItem, NewsKind, OfficialResults, Schedule, Study};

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
             counselling appointment(s), {} event(s), {} holiday day(s).",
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
            count(ActivityKind::Counselling),
            count(ActivityKind::Event),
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
    /// Newest first. An announcement's `published_at` is its last change (the API gives no
    /// publication date for announcements).
    pub items: Vec<NewsItem>,
    /// Remarks about the list: items left out, a cap that was reached.
    pub notes: Vec<String>,
    pub notice: Option<String>,
    pub message: String,
}

impl MijnNewsOutput {
    pub fn new(news: News, notice: Option<String>) -> Self {
        let News { items, notes } = news;
        let count = |k: NewsKind| items.iter().filter(|i| i.kind == k).count();
        let unread = items.iter().filter(|i| i.read == Some(false)).count();
        let mut message = format!(
            "{} news item(s), {} announcement(s), {} personal message(s) ({unread} unread), newest \
             first.",
            count(NewsKind::News),
            count(NewsKind::Announcement),
            count(NewsKind::Message)
        );
        for n in &notes {
            message.push_str(&format!(" Note: {n}."));
        }
        Self {
            items,
            notes,
            notice,
            message,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wh_mijn::{Activity, News};

    fn activity(kind: ActivityKind) -> Activity {
        Activity {
            id: "a".into(),
            kind,
            title: "T".into(),
            course_code: None,
            course: None,
            starts_at: None,
            ends_at: None,
            location: None,
            teachers: Vec::new(),
            groups: Vec::new(),
            note: None,
        }
    }

    #[test]
    fn the_schedule_summary_counts_every_kind() {
        let schedule = Schedule {
            from: "2026-12-01".into(),
            to: "2026-12-07".into(),
            activities: vec![
                activity(ActivityKind::Lesson),
                activity(ActivityKind::Counselling),
                activity(ActivityKind::Event),
                activity(ActivityKind::Event),
            ],
            unknown_kinds: Vec::new(),
        };
        let m = ScheduleOutput::new(schedule, None).message;
        assert!(m.contains("1 lesson(s)"), "{m}");
        assert!(m.contains("1 counselling appointment(s)"), "{m}");
        assert!(m.contains("2 event(s)"), "{m}");
    }

    #[test]
    fn notes_about_the_news_list_reach_the_message() {
        let news = News {
            items: Vec::new(),
            notes: vec!["1 personal message(s) without an id were left out".into()],
        };
        let out = MijnNewsOutput::new(news, None);
        assert_eq!(out.notes.len(), 1);
        assert!(out.message.contains("without an id"), "{}", out.message);
    }
}
