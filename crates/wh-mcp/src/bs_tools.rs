//! The Brightspace tools (spec §5). Reads use `with_session` (one silent re-login and retry); a
//! tool's reads take the session lock once. `bs_download` holds the lock only until Brightspace's
//! answer headers are in.

use std::path::{Path, PathBuf};

use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::model::{CallToolResult, ContentBlock, Resource};
use rmcp::service::{RequestContext, RoleServer};
use rmcp::{schemars, tool, tool_router};
use serde::Deserialize;
use wh_brightspace::{BsClient, Item};

use crate::DynStore;
use crate::ans_output::{WriteState, quoted};
use crate::bs_output::{
    BsAnnouncementsOutput, BsAssignmentsOutput, BsCalendarOutput, BsContentOutput, BsCoursesOutput,
    BsDownloadOutput, BsGradesOutput, BsSubmitOutput, bs_download_message, bs_submit_summary,
};
use crate::server::WhServer;
use crate::writes::{WriteTexts, Written};

const BS_SUBMIT: WriteTexts = WriteTexts {
    tool: "bs_submit",
    site: "Brightspace",
};

#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
pub struct BsCoursesArgs {
    /// Also list courses that are no longer active (default: false).
    #[serde(default)]
    pub all: bool,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct BsContentArgs {
    /// A course id (from `bs_courses`) or part of its name or code.
    pub course: String,
    /// One module: its id, its title (or part of it, when that is unique), or titles from the top
    /// separated by " > ". Default: the whole course.
    pub path: Option<String>,
}

#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
pub struct BsCourseArgs {
    /// A course id (from `bs_courses`) or part of its name or code; default: every active
    /// course.
    pub course: Option<String>,
}

#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
pub struct BsAnnouncementsArgs {
    /// A course id (from `bs_courses`) or part of its name or code; default: every active
    /// course.
    pub course: Option<String>,
    /// Only announcements published since this local date (`2026-11-01`) or time
    /// (`2026-11-01T09:00`).
    pub since: Option<String>,
}

#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
pub struct BsCalendarArgs {
    /// First day (local date, `2026-12-02`); default: today.
    pub from: Option<String>,
    /// Last day, inclusive (local date); default: 28 days after `from`.
    pub to: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct BsDownloadArgs {
    /// The `download` reference from `bs_content`, `bs_assignments` or `bs_announcements`
    /// (like `topic/202642/1698579`).
    pub item: String,
    /// Absolute path of the directory to save into (created when missing); default: the
    /// server's downloads directory.
    pub dir: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct BsSubmitArgs {
    /// A course id (from `bs_courses`) or part of its name or code (one course).
    pub course: String,
    /// The dropbox folder id (`id` from `bs_assignments`).
    pub folder: u64,
    /// Absolute path of the local file to submit.
    pub path: String,
    /// After a `confirmation_required` result: the confirmation code the student read on their
    /// screen and gave you. Only the student has it; never guess one.
    pub confirm_token: Option<String>,
}

impl WhServer {
    pub(crate) fn bs(&self) -> Result<&BsClient<DynStore>, String> {
        self.inner.bs.as_ref().map_err(Clone::clone)
    }

    /// The directory a download goes to: the call's absolute `dir`, else the server's.
    pub(crate) fn download_dir(&self, dir: Option<&str>) -> Result<PathBuf, String> {
        match dir {
            Some(d) if Path::new(d).is_absolute() => Ok(PathBuf::from(d)),
            Some(d) => Err(format!("`dir` must be an absolute path, not {d:?}")),
            None => match &self.inner.opts.downloads_dir {
                Some(d) => Ok(d.clone()),
                None => Ok(wh_brightspace::download::default_dir(
                    self.manager()?.state_dir(),
                )),
            },
        }
    }
}

#[tool_router(router = bs_router, vis = "pub(crate)")]
impl WhServer {
    #[tool(
        description = "The student's Brightspace courses (id, name, code). Other Brightspace \
                       tools take a course id or part of its name.",
        annotations(
            title = "Brightspace courses",
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    async fn bs_courses(
        &self,
        Parameters(args): Parameters<BsCoursesArgs>,
    ) -> Result<Json<BsCoursesOutput>, String> {
        let (courses, notice) = self.answer(self.bs()?.courses(args.all).await).await?;
        Ok(Json(BsCoursesOutput::new(courses, notice)))
    }

    #[tool(
        description = "A Brightspace course's content: modules with their topics (files with a \
                       `download` reference for `bs_download`, links with their address), or \
                       one module of it (`path`).",
        annotations(
            title = "Brightspace content",
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    async fn bs_content(
        &self,
        Parameters(args): Parameters<BsContentArgs>,
    ) -> Result<Json<BsContentOutput>, String> {
        let (content, notice) = self
            .answer(self.bs()?.content(&args.course, args.path.as_deref()).await)
            .await?;
        Ok(Json(BsContentOutput::new(content, notice)))
    }

    #[tool(
        description = "Brightspace dropbox folders (assignments) with instructions, due date \
                       (local time), availability (upcoming, open, closed), the student's \
                       submissions and feedback (score, text, files), for one course or every \
                       active course.",
        annotations(
            title = "Brightspace assignments",
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    async fn bs_assignments(
        &self,
        Parameters(args): Parameters<BsCourseArgs>,
    ) -> Result<Json<BsAssignmentsOutput>, String> {
        let (list, notice) = self
            .answer(self.bs()?.assignments(args.course.as_deref()).await)
            .await?;
        Ok(Json(BsAssignmentsOutput::new(list, notice)))
    }

    #[tool(
        description = "The student's released Brightspace grades per course. A course without \
                       grades for the student is listed with `available: false`.",
        annotations(
            title = "Brightspace grades",
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    async fn bs_grades(
        &self,
        Parameters(args): Parameters<BsCourseArgs>,
    ) -> Result<Json<BsGradesOutput>, String> {
        let (courses, notice) = self
            .answer(self.bs()?.grades(args.course.as_deref()).await)
            .await?;
        Ok(Json(BsGradesOutput::new(courses, notice)))
    }

    #[tool(
        description = "Brightspace announcements (course news) with their text and attachments \
                       (`download` references), newest first.",
        annotations(
            title = "Brightspace announcements",
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    async fn bs_announcements(
        &self,
        Parameters(args): Parameters<BsAnnouncementsArgs>,
    ) -> Result<Json<BsAnnouncementsOutput>, String> {
        let (list, notice) = self
            .answer(
                self.bs()?
                    .announcements(args.course.as_deref(), args.since.as_deref())
                    .await,
            )
            .await?;
        Ok(Json(BsAnnouncementsOutput::new(list, notice)))
    }

    #[tool(
        description = "The student's Brightspace calendar events (deadlines, course events) \
                       between two local dates (default: today and the next 28 days).",
        annotations(
            title = "Brightspace calendar",
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    async fn bs_calendar(
        &self,
        Parameters(args): Parameters<BsCalendarArgs>,
    ) -> Result<Json<BsCalendarOutput>, String> {
        let (events, notice) = self
            .answer(
                self.bs()?
                    .calendar(args.from.as_deref(), args.to.as_deref())
                    .await,
            )
            .await?;
        Ok(Json(BsCalendarOutput::new(events, notice)))
    }

    #[tool(
        description = "Download a Brightspace file (a `download` reference from `bs_content`, \
                       `bs_assignments` or `bs_announcements`) into a local directory. Never \
                       overwrites: an existing name gets ` (1)`. Returns the path and a resource \
                       link.",
        output_schema = rmcp::handler::server::tool::schema_for_output::<BsDownloadOutput>(),
        annotations(
            title = "Download a Brightspace file",
            // reads Brightspace, but writes a new local file
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn bs_download(
        &self,
        Parameters(args): Parameters<BsDownloadArgs>,
    ) -> Result<CallToolResult, String> {
        let item: Item = args.item.parse()?;
        let dir = self.download_dir(args.dir.as_deref())?;
        let (file, notice) = self.answer(self.bs()?.download(item, &dir).await).await?;
        let uri = url::Url::from_file_path(&file.path)
            .map(|u| u.to_string())
            .map_err(|()| format!("not an absolute path: {}", file.path))?;
        let mut link =
            Resource::new(uri.clone(), file.file_name.clone()).with_size(file.size_bytes);
        if let Some(ct) = &file.content_type {
            link = link.with_mime_type(ct.clone());
        }
        let out = BsDownloadOutput {
            message: bs_download_message(&file),
            file,
            uri,
            notice,
        };
        let value = serde_json::to_value(&out).map_err(|e| e.to_string())?;
        let mut result = CallToolResult::structured(value);
        result.content.push(ContentBlock::resource_link(link));
        Ok(result)
    }

    #[tool(
        description = "Hand a local file in to a Brightspace dropbox folder (a submission; the \
                       student cannot withdraw it, and in some folders it replaces the earlier \
                       one). Only when the student asks. The student confirms a summary in a \
                       form; without forms the result is `confirmation_required` and a \
                       confirmation code appears on the student's screen: show the `summary`, \
                       ask the student for the code and call again with it as `confirm_token`.",
        annotations(
            title = "Submit to a Brightspace folder",
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn bs_submit(
        &self,
        Parameters(args): Parameters<BsSubmitArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> Result<Json<BsSubmitOutput>, String> {
        if !Path::new(&args.path).is_absolute() {
            return Err(format!(
                "`path` must be an absolute path, not {:?}",
                args.path
            ));
        }
        self.outside_own_dirs(Path::new(&args.path))?;
        let bs = self.bs()?;
        let (plan, notice) = self
            .answer(
                bs.plan_submit(&args.course, args.folder, Path::new(&args.path))
                    .await,
            )
            .await?;
        // the file the preview resolved (symlinks followed) must not be one of the server's own
        self.outside_own_dirs(Path::new(&plan.path))?;
        let summary = bs_submit_summary(&plan);
        let mut out = BsSubmitOutput {
            state: WriteState::Cancelled,
            summary: summary.clone(),
            plan: plan.clone(),
            expires_in_secs: None,
            submission: None,
            submissions: Vec::new(),
            notice: None,
            message: "The student did not confirm; nothing was submitted.".into(),
        };
        let (written, notice) = self
            .confirmed_write(
                &ctx,
                BS_SUBMIT,
                args.confirm_token.as_deref(),
                &plan.fingerprint(),
                &summary,
                notice,
                || bs.submit(&plan),
            )
            .await?;
        let done = match written {
            Written::Done(done) => done,
            Written::Cancelled => return Ok(Json(BsSubmitOutput { notice, ..out })),
            Written::ConfirmationRequired {
                expires_in_secs,
                message,
            } => {
                out.state = WriteState::ConfirmationRequired;
                out.expires_in_secs = Some(expires_in_secs);
                out.message = message;
                return Ok(Json(BsSubmitOutput { notice, ..out }));
            }
        };
        out.state = WriteState::Done;
        out.message = format!(
            "Submitted {} to {} on Brightspace.",
            quoted(&plan.file_name),
            quoted(&plan.folder)
        );
        out.submission = Some(done.submission);
        out.submissions = done.submissions;
        Ok(Json(BsSubmitOutput { notice, ..out }))
    }
}
