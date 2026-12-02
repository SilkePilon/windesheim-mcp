//! The mijn.windesheim tools (spec §5). Each tool's reads run in one `with_session` closure (one
//! session lock); the token renews silently (refresh token or SSO) when it expired.

use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{schemars, tool, tool_router};
use serde::Deserialize;
use wh_mijn::{MijnClient, NewsKind};

use crate::DynStore;
use crate::mijn_output::{
    MijnNewsOutput, OfficialResultsOutput, ScheduleOutput, StudyProgressOutput,
};
use crate::server::WhServer;

#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
pub struct ScheduleArgs {
    /// First day (local date, `2026-12-02`); default: today.
    pub from: Option<String>,
    /// Last day, inclusive (local date); default: 6 days after `from`. At most 92 days.
    pub to: Option<String>,
}

#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
pub struct OfficialResultsArgs {
    /// Only courses whose code (`V.ICTBC1`) or name contains this; default: every course.
    pub course: Option<String>,
}

#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
pub struct MijnNewsArgs {
    /// `news`, `announcement` or `message`; default: all three.
    pub kind: Option<NewsKind>,
    /// Only items published since this local date (`2026-11-01`) or time (`2026-11-01T09:00`).
    pub since: Option<String>,
}

impl WhServer {
    pub(crate) fn mijn(&self) -> Result<&MijnClient<DynStore>, String> {
        self.inner.mijn.as_ref().map_err(Clone::clone)
    }
}

#[tool_router(router = mijn_router, vis = "pub(crate)")]
impl WhServer {
    #[tool(
        description = "The student's timetable from mijn.windesheim.nl between two local dates \
                       (default: today and the next 6 days): lessons, tests, counselling, \
                       holidays and events with times (local Dutch time), location, teachers \
                       and class groups.",
        annotations(
            title = "Timetable",
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    async fn schedule(
        &self,
        Parameters(args): Parameters<ScheduleArgs>,
    ) -> Result<Json<ScheduleOutput>, String> {
        let (schedule, notice) = self
            .answer(
                self.mijn()?
                    .schedule(args.from.as_deref(), args.to.as_deref())
                    .await,
            )
            .await?;
        Ok(Json(ScheduleOutput::new(schedule, notice)))
    }

    #[tool(
        description = "The student's study progress from mijn.windesheim.nl: ECTS achieved and \
                       to achieve per study, also for the propaedeutic phase.",
        annotations(
            title = "Study progress",
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    async fn study_progress(&self) -> Result<Json<StudyProgressOutput>, String> {
        let (studies, notice) = self.answer(self.mijn()?.study_progress().await).await?;
        Ok(Json(StudyProgressOutput::new(studies, notice)))
    }

    #[tool(
        description = "The student's official results (Osiris, via mijn.windesheim.nl): final \
                       course results with ECTS, the test results per course, and the latest \
                       test results. Grades are Windesheim's text (`7,5`, `V`).",
        annotations(
            title = "Official results",
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    async fn official_results(
        &self,
        Parameters(args): Parameters<OfficialResultsArgs>,
    ) -> Result<Json<OfficialResultsOutput>, String> {
        let (results, notice) = self
            .answer(self.mijn()?.official_results(args.course.as_deref()).await)
            .await?;
        Ok(Json(OfficialResultsOutput::new(results, notice)))
    }

    #[tool(
        description = "Windesheim news, announcements and the student's personal messages \
                       (e.g. a new test result) from mijn.windesheim.nl, newest first.",
        annotations(
            title = "mijn.windesheim news",
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    async fn mijn_news(
        &self,
        Parameters(args): Parameters<MijnNewsArgs>,
    ) -> Result<Json<MijnNewsOutput>, String> {
        let (items, notice) = self
            .answer(self.mijn()?.news(args.kind, args.since.as_deref()).await)
            .await?;
        Ok(Json(MijnNewsOutput::new(items, notice)))
    }
}
