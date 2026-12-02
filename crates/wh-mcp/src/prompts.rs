//! The prompts (spec §5): `weekplanning` and `feedback_samenvatting`. They read nothing
//! themselves: they tell the agent which tools to call for which dates.

use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{PromptMessage, Role};
use rmcp::{ErrorData, prompt, prompt_router, schemars};
use serde::Deserialize;
use wh_http::clock;

use crate::server::WhServer;

#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
pub struct WeekArgs {
    /// `this` (default), `next`, or any local date in the week (`2026-12-07`).
    pub week: Option<String>,
}

#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
pub struct FeedbackArgs {
    /// A course (part of its name or code); default: every course.
    pub course: Option<String>,
    /// One assignment (part of its title, or its Ans id); default: every assignment with feedback.
    pub assignment: Option<String>,
}

fn date(d: i64) -> String {
    let (y, m, dd) = clock::civil(d);
    format!("{y:04}-{m:02}-{dd:02}")
}

/// The local date after `date` (`2026-12-13` → `2026-12-14`).
fn next_day(date_text: &str) -> String {
    clock::day_number(date_text).map_or_else(|| date_text.to_owned(), |d| date(d + 1))
}

/// Monday and Sunday (local dates) of the week `week` names, seen from `now`.
pub fn week_range(week: Option<&str>, now: i64) -> Result<(String, String), String> {
    let today = clock::day_number(&clock::amsterdam_local(now)[..10]).unwrap_or_default();
    let day = match week.map(str::trim).filter(|w| !w.is_empty()) {
        None | Some("this") => today,
        Some("next") => today + 7,
        Some(d) => clock::day_number(d).ok_or_else(|| {
            format!("`week` {d:?} is not `this`, `next` or a date like 2026-12-07")
        })?,
    };
    // day 0 (1970-01-01) was a Thursday: Monday is 3 days before
    let monday = day - (day + 3).rem_euclid(7);
    Ok((date(monday), date(monday + 6)))
}

#[prompt_router(vis = "pub(crate)")]
impl WhServer {
    #[prompt(
        name = "weekplanning",
        description = "Plan the student's study week: timetable, deadlines and what is new, as \
                       a day-by-day plan."
    )]
    async fn weekplanning(
        &self,
        Parameters(args): Parameters<WeekArgs>,
    ) -> Result<Vec<PromptMessage>, ErrorData> {
        let (monday, sunday) = week_range(args.week.as_deref(), (self.inner.opts.now)())
            .map_err(|e| ErrorData::invalid_params(e, None))?;
        let (_, next_sunday) = week_range(Some(&next_day(&sunday)), 0)
            .map_err(|e| ErrorData::internal_error(e, None))?;
        let text = format!(
            "Make a study plan for my Windesheim week from {monday} to {sunday}.\n\
             1. Call `schedule` with from={monday} and to={sunday} for my lessons, tests and \
             holidays.\n\
             2. Call `deadlines` with from={monday} and to={next_sunday}: this week and the \
             next, so work for early next-week deadlines can start this week.\n\
             3. Call `whats_new` with since={monday} for results, announcements and assignments \
             since Monday (with `since` it does not move my \"last seen\" markers).\n\
             Then give a day-by-day plan (Monday to Sunday): fixed lessons and tests first, then \
             blocks of work for each deadline (most urgent first, with the time it is due), and \
             a short list of new things to read. Mention any read in `sources` that is not `ok`. \
             Answer in Dutch unless I write in another language."
        );
        Ok(vec![PromptMessage::new_text(Role::User, text)])
    }

    #[prompt(
        name = "feedback_samenvatting",
        description = "Summarise the feedback the student got (rubric levels, teacher comments, \
                       grades) per assignment, with concrete points to improve."
    )]
    async fn feedback_samenvatting(
        &self,
        Parameters(args): Parameters<FeedbackArgs>,
    ) -> Result<Vec<PromptMessage>, ErrorData> {
        let scope = match (args.course.as_deref(), args.assignment.as_deref()) {
            (Some(c), Some(a)) => format!("the assignment {a:?} of the course {c:?}"),
            (None, Some(a)) => format!("the assignment {a:?}"),
            (Some(c), None) => format!("the course {c:?}"),
            (None, None) => "all my courses".to_owned(),
        };
        let text = format!(
            "Summarise the feedback I received for {scope} at Windesheim.\n\
             1. Call `ans_assignments` and, for each assignment that has a result, `ans_result` \
             (points per criterion, the chosen rubric level, all level descriptions, teacher \
             comments).\n\
             2. Call `bs_assignments` for Brightspace feedback (score, text, files).\n\
             3. Call `official_results` for the official grades.\n\
             Per assignment give: the result or level, what went well, what to improve (quote \
             the teacher's words), and one or two concrete next steps, using the description of \
             the level above the one I got. End with recurring points across assignments. \
             Answer in Dutch unless I write in another language."
        );
        Ok(vec![PromptMessage::new_text(Role::User, text)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weeks_run_from_monday_to_sunday() {
        // Wednesday 2026-12-02, 09:30 local
        let now = 1_796_200_200;
        assert_eq!(
            week_range(None, now).unwrap(),
            ("2026-11-30".into(), "2026-12-06".into())
        );
        assert_eq!(
            week_range(Some("next"), now).unwrap(),
            ("2026-12-07".into(), "2026-12-13".into())
        );
        assert_eq!(
            week_range(Some("2026-12-13"), now).unwrap(),
            ("2026-12-07".into(), "2026-12-13".into())
        );
        assert!(week_range(Some("volgende"), now).is_err());
    }
}
