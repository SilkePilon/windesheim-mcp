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
