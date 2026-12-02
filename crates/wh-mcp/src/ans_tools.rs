//! The Ans tools (spec §5). Reads use `with_session` (one silent re-login and retry); their
//! results carry a `notice` when that re-login ended the student's Ans session in the browser.
//! The writes (`ans_upload`, `ans_submit`) first read a preview, then need the student's
//! confirmation (form or `confirm_token`), then run once (`with_session_once`).

use std::path::{Path, PathBuf};

use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::model::{CallToolResult, ContentBlock, Resource};
use rmcp::service::{RequestContext, RoleServer};
use rmcp::{schemars, tool, tool_router};
use serde::Deserialize;
use wh_ans::{AnsClient, Answer, Outcome, Phase};
use wh_session::SessionError;

use crate::DynStore;
use crate::ans_output::{
    AssignmentOut, AssignmentsOutput, CoursesOutput, DownloadOutput, ResultOutput, SubmitOutput,
    UploadOutput, WriteState, confirmation_message, quoted, submit_summary, upload_summary,
};
use crate::confirm::{self, ConfirmCode, Decision};
use crate::errors::{ans_error_text, renewal_notice, session_error_text, with_notice};
use crate::server::WhServer;

#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
pub struct CoursesArgs {
    /// The school year by its first calendar year (2026 for 2026/27); default: Ans' current one.
    pub year: Option<i32>,
}

#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
pub struct AssignmentsArgs {
    /// A course id (from `ans_courses`) or part of its name; default: every course of this
    /// school year.
    pub course: Option<String>,
    /// Only assignments in this phase.
    pub status: Option<Phase>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ResultArgs {
    /// The assignment id (from `ans_assignments`).
    pub assignment: u64,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct DownloadArgs {
    /// The file: its `upload_id` (from `ans_result`), or an Ans link `/uploads/{id}/download`
    /// (links to other hosts are refused).
    pub file: String,
    /// Absolute path of the directory to save into (created when missing); default: the
    /// server's downloads directory.
    pub dir: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct UploadArgs {
    /// The assignment id (from `ans_assignments`).
    pub assignment: u64,
    /// Absolute path of the local file to upload.
    pub path: String,
    /// After a `confirmation_required` result: the confirmation code the student read on their
    /// screen and gave you. Only the student has it; never guess one.
    pub confirm_token: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct SubmitArgs {
    /// The assignment id (from `ans_assignments`).
    pub assignment: u64,
    /// After a `confirmation_required` result: the confirmation code the student read on their
    /// screen and gave you. Only the student has it; never guess one.
    pub confirm_token: Option<String>,
}

/// How the student's confirmation came out.
enum Confirmation {
    Given,
    Declined,
    /// No form: a code was shown on the student's screen.
    CodeShown,
}

/// When the client has no forms and the code cannot be shown to the student either.
pub const NO_WAY_TO_CONFIRM: &str = "no way to show the confirmation code on this system; use \
an MCP client that supports confirmation forms. Nothing was done.";

/// The upload id in `file`: digits, an Ans path `/uploads/{id}…`, or a link to `/uploads/{id}…`
/// on Ans itself (`ans`: scheme, host and port must match).
fn upload_id(file: &str, ans: &url::Url) -> Result<u64, String> {
    let file = file.trim();
    if let Ok(id) = file.parse() {
        return Ok(id);
    }
    let bad = || {
        format!(
            "{} is not an upload id or an Ans /uploads/{{id}} link",
            quoted(file)
        )
    };
    let url = match url::Url::parse(file) {
        Ok(url) => url,
        Err(url::ParseError::RelativeUrlWithoutBase) => ans.join(file).map_err(|_| bad())?,
        Err(_) => return Err(bad()),
    };
    if url.scheme() != ans.scheme()
        || url.host_str() != ans.host_str()
        || url.port_or_known_default() != ans.port_or_known_default()
    {
        return Err(format!(
            "{} is not an Ans link; only files on Ans can be downloaded",
            quoted(file)
        ));
    }
    let rest = url.path().strip_prefix("/uploads/").ok_or_else(bad)?;
    rest.split('/')
        .next()
        .and_then(|id| id.parse().ok())
        .ok_or_else(bad)
}

impl WhServer {
    pub(crate) fn ans(&self) -> Result<&AnsClient<DynStore>, String> {
        self.inner.ans.as_ref().map_err(Clone::clone)
    }

    /// Ans' answer and the re-login notice, or the tool's error text.
    pub(crate) async fn answer<T>(
        &self,
        outcome: Outcome<T>,
    ) -> Result<(T, Option<String>), String> {
        match outcome {
            Err(e) => Err(session_error_text(&e, self.own_login_running().await)),
            Ok(Answer {
                result: Ok(value),
                renewal,
            }) => Ok((value, renewal_notice(renewal))),
            Ok(Answer {
                result: Err(e),
                renewal,
            }) => Err(ans_error_text(&e, renewal)),
        }
    }
}

impl WhServer {
    /// The student's confirmation of the action `fingerprint`: the code passed back, else the
    /// form, else a new code shown on the student's screen (never returned to the agent).
    async fn confirmation(
        &self,
        ctx: &RequestContext<RoleServer>,
        tool: &str,
        token: Option<&str>,
        fingerprint: &str,
        summary: &str,
    ) -> Result<Confirmation, String> {
        if let Some(token) = token {
            self.inner
                .confirms
                .redeem(token, fingerprint)
                .map_err(|e| e.text(tool))?;
            return Ok(Confirmation::Given);
        }
        match confirm::ask(ctx, summary, self.inner.opts.elicit_wait).await {
            Decision::Confirmed => Ok(Confirmation::Given),
            Decision::Declined => Ok(Confirmation::Declined),
            Decision::NoForm => {
                let code = self.inner.confirms.issue(fingerprint);
                let shown = self
                    .inner
                    .opts
                    .confirm_notifier
                    .show(ConfirmCode {
                        tool: tool.to_owned(),
                        code: code.clone(),
                        summary: summary.to_owned(),
                    })
                    .await;
                match shown {
                    Ok(()) => Ok(Confirmation::CodeShown),
                    Err(_) => {
                        self.inner.confirms.revoke(&code);
                        Err(NO_WAY_TO_CONFIRM.to_owned())
                    }
                }
            }
        }
    }

    /// Ans' answer to a confirmed write and the re-login notice, or the tool's error text.
    /// `preview_notice` (a re-login while reading the preview) is reported either way. A session
    /// renewed before the write sent nothing, and the code is used up: a new preview is needed.
    async fn write_answer<T>(
        &self,
        outcome: Outcome<T>,
        tool: &str,
        preview_notice: Option<String>,
    ) -> Result<(T, Option<String>), String> {
        let relogin = match &outcome {
            Err(e) => renewal_notice(e.renewal()),
            Ok(answer) => renewal_notice(answer.renewal),
        };
        let notice = preview_notice.or(relogin);
        match outcome {
            Err(e) if matches!(e.root(), SessionError::SessionRenewed) => Err(with_notice(
                format!(
                    "the Ans session had expired and was renewed without 2FA before anything \
                     was sent; nothing was sent. Call `{tool}` without `confirm_token` for a new \
                     preview."
                ),
                notice.as_deref(),
            )),
            outcome => match self.answer(outcome).await {
                Ok((value, _)) => Ok((value, notice)),
                Err(text) => Err(with_notice(text, notice.as_deref())),
            },
        }
    }
}

#[tool_router(router = ans_router, vis = "pub(crate)")]
impl WhServer {
    #[tool(
        description = "The student's Ans courses (id and name) of one school year.",
        annotations(
            title = "Ans courses",
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    async fn ans_courses(
        &self,
        Parameters(args): Parameters<CoursesArgs>,
    ) -> Result<Json<CoursesOutput>, String> {
        let (courses, notice) = self.answer(self.ans()?.courses(args.year).await).await?;
        Ok(Json(CoursesOutput::new(courses, notice)))
    }

    #[tool(
        description = "Ans assignments with kind, dates (deadline = `ends_at`, local Dutch time) \
                       and phase (upcoming, open, closed), for one course or every course of \
                       this school year. Points and hand-in state: `ans_result`.",
        annotations(
            title = "Ans assignments",
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    async fn ans_assignments(
        &self,
        Parameters(args): Parameters<AssignmentsArgs>,
    ) -> Result<Json<AssignmentsOutput>, String> {
        let (list, notice) = self
            .answer(self.ans()?.find_assignments(args.course.as_deref()).await)
            .await?;
        let now = (self.inner.opts.now)();
        let mut assignments: Vec<AssignmentOut> = list
            .into_iter()
            .map(|a| AssignmentOut {
                phase: a.phase(&now),
                assignment: a,
            })
            .collect();
        if let Some(status) = args.status {
            assignments.retain(|a| a.phase == status);
        }
        Ok(Json(AssignmentsOutput::new(now, assignments, notice)))
    }

    #[tool(
        description = "One Ans assignment for the student: state (open, submitted, graded, \
                       unavailable), uploaded files, and for a result the points per question, \
                       the chosen rubric level, every level's description, teacher comments and \
                       the result's files (`upload_id` for `ans_download`).",
        annotations(
            title = "Ans result",
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    async fn ans_result(
        &self,
        Parameters(args): Parameters<ResultArgs>,
    ) -> Result<Json<ResultOutput>, String> {
        let (result, notice) = self
            .answer(self.ans()?.result(args.assignment).await)
            .await?;
        Ok(Json(ResultOutput::new(result, notice)))
    }

    #[tool(
        description = "Download a file from Ans (an `upload_id` from `ans_result`) into a local \
                       directory. Never overwrites: an existing name gets ` (1)`. Returns the \
                       path and a resource link.",
        output_schema = rmcp::handler::server::tool::schema_for_output::<DownloadOutput>(),
        annotations(
            title = "Download an Ans file",
            // reads Ans, but writes a new local file
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn ans_download(
        &self,
        Parameters(args): Parameters<DownloadArgs>,
    ) -> Result<CallToolResult, String> {
        let id = upload_id(&args.file, &self.manager()?.endpoints().ans)?;
        let dir = match args.dir.as_deref() {
            Some(d) if Path::new(d).is_absolute() => PathBuf::from(d),
            Some(d) => return Err(format!("`dir` must be an absolute path, not {d:?}")),
            None => match &self.inner.opts.downloads_dir {
                Some(d) => d.clone(),
                None => wh_ans::download::default_dir(self.manager()?.state_dir()),
            },
        };
        let (file, notice) = self.answer(self.ans()?.download(id, &dir).await).await?;
        let uri = url::Url::from_file_path(&file.path)
            .map(|u| u.to_string())
            .map_err(|()| format!("not an absolute path: {}", file.path))?;
        let mut link =
            Resource::new(uri.clone(), file.file_name.clone()).with_size(file.size_bytes);
        if let Some(ct) = &file.content_type {
            link = link.with_mime_type(ct.clone());
        }
        let out = DownloadOutput {
            message: format!(
                "Saved {} ({} bytes) to {}.",
                file.file_name, file.size_bytes, file.path
            ),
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
        description = "Upload a local file to an open Ans assignment (it is NOT submitted; that \
                       is `ans_submit`). Only when the student asks. The student confirms a \
                       summary in a form; without forms the result is `confirmation_required` \
                       and a confirmation code appears on the student's screen: show the \
                       `summary`, ask the student for the code and call again with it as \
                       `confirm_token`.",
        annotations(
            title = "Upload a file to Ans",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn ans_upload(
        &self,
        Parameters(args): Parameters<UploadArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> Result<Json<UploadOutput>, String> {
        if !Path::new(&args.path).is_absolute() {
            return Err(format!(
                "`path` must be an absolute path, not {:?}",
                args.path
            ));
        }
        let ans = self.ans()?;
        let (plan, notice) = self
            .answer(
                ans.plan_upload(args.assignment, Path::new(&args.path))
                    .await,
            )
            .await?;
        let summary = upload_summary(&plan);
        let mut out = UploadOutput {
            state: WriteState::Cancelled,
            summary: summary.clone(),
            plan: plan.clone(),
            expires_in_secs: None,
            upload: None,
            uploads: Vec::new(),
            notice: None,
            message: "The student did not confirm; nothing was uploaded.".into(),
        };
        let fingerprint = plan.fingerprint();
        match self
            .confirmation(
                &ctx,
                "ans_upload",
                args.confirm_token.as_deref(),
                &fingerprint,
                &summary,
            )
            .await
            .map_err(|e| with_notice(e, notice.as_deref()))?
        {
            Confirmation::Given => {}
            Confirmation::Declined => return Ok(Json(UploadOutput { notice, ..out })),
            Confirmation::CodeShown => {
                let ttl = self.inner.confirms.ttl().as_secs();
                out.state = WriteState::ConfirmationRequired;
                out.expires_in_secs = Some(ttl);
                out.message = confirmation_message("ans_upload", ttl);
                return Ok(Json(UploadOutput { notice, ..out }));
            }
        }
        let (done, notice) = self
            .write_answer(ans.upload(&plan).await, "ans_upload", notice)
            .await?;
        out.state = WriteState::Done;
        out.message = format!(
            "Uploaded {} to {}. It is not submitted yet: call `ans_submit` when the student \
             wants to submit.",
            quoted(&done.upload.name),
            quoted(&plan.title)
        );
        out.upload = Some(done.upload);
        out.uploads = done.uploads;
        Ok(Json(UploadOutput { notice, ..out }))
    }

    #[tool(
        description = "Submit an Ans assignment definitively with the files on its uploads page \
                       (Ans' \"Inleveren\"; cannot be undone). Only when the student asks. The \
                       student confirms a summary in a form; without forms the result is \
                       `confirmation_required` and a confirmation code appears on the student's \
                       screen: show the `summary`, ask the student for the code and call again \
                       with it as `confirm_token`.",
        annotations(
            title = "Submit an Ans assignment",
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn ans_submit(
        &self,
        Parameters(args): Parameters<SubmitArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> Result<Json<SubmitOutput>, String> {
        let ans = self.ans()?;
        let (plan, notice) = self.answer(ans.plan_submit(args.assignment).await).await?;
        let summary = submit_summary(&plan);
        let mut out = SubmitOutput {
            state: WriteState::Cancelled,
            summary: summary.clone(),
            plan: plan.clone(),
            expires_in_secs: None,
            uploads: Vec::new(),
            notice: None,
            message: "The student did not confirm; nothing was submitted.".into(),
        };
        let fingerprint = plan.fingerprint();
        match self
            .confirmation(
                &ctx,
                "ans_submit",
                args.confirm_token.as_deref(),
                &fingerprint,
                &summary,
            )
            .await
            .map_err(|e| with_notice(e, notice.as_deref()))?
        {
            Confirmation::Given => {}
            Confirmation::Declined => return Ok(Json(SubmitOutput { notice, ..out })),
            Confirmation::CodeShown => {
                let ttl = self.inner.confirms.ttl().as_secs();
                out.state = WriteState::ConfirmationRequired;
                out.expires_in_secs = Some(ttl);
                out.message = confirmation_message("ans_submit", ttl);
                return Ok(Json(SubmitOutput { notice, ..out }));
            }
        }
        let (done, notice) = self
            .write_answer(ans.submit(&plan).await, "ans_submit", notice)
            .await?;
        out.state = WriteState::Done;
        out.message = format!("{} is submitted.", quoted(&done.title));
        out.uploads = done.uploads;
        Ok(Json(SubmitOutput { notice, ..out }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upload_ids_from_ids_and_ans_links_only() {
        let ans: url::Url = "https://ans.app/".parse().unwrap();
        assert_eq!(upload_id("30000001", &ans), Ok(30000001));
        assert_eq!(upload_id(" 30000001 ", &ans), Ok(30000001));
        assert_eq!(upload_id("/uploads/30000001/download", &ans), Ok(30000001));
        assert_eq!(
            upload_id("https://ans.app/uploads/30000001/download?x=1", &ans),
            Ok(30000001)
        );
        assert_eq!(
            upload_id("https://ans.app:443/uploads/30000001", &ans),
            Ok(30000001)
        );
        for foreign in [
            "https://evil.example/uploads/30000001/download",
            "https://ans.app.evil.example/uploads/30000001/download",
            "http://ans.app/uploads/30000001/download",
            "https://ans.app:8443/uploads/30000001/download",
        ] {
            let e = upload_id(foreign, &ans).unwrap_err();
            assert!(e.contains("not an Ans link"), "{foreign}: {e}");
        }
        for bad in ["werkstuk.pdf", "/results/1/uploads/30000001", "/uploads/x"] {
            let e = upload_id(bad, &ans).unwrap_err();
            assert!(e.contains("not an upload id"), "{bad}: {e}");
        }
    }
}
