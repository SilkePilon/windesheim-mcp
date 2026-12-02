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
use wh_ans::{AnsClient, Phase};

use crate::DynStore;
use crate::ans_output::{
    AssignmentOut, AssignmentsOutput, CoursesOutput, DownloadOutput, ResultOutput, SubmitOutput,
    UploadOutput, WriteState, quoted, submit_summary, upload_summary,
};
use crate::server::WhServer;
use crate::writes::{WriteTexts, Written};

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

/// When the client has no forms and the code cannot be shown to the student either.
pub use crate::writes::NO_WAY_TO_CONFIRM;

/// The write tools' words.
const ANS_UPLOAD: WriteTexts = WriteTexts {
    tool: "ans_upload",
    site: "Ans",
};
const ANS_SUBMIT: WriteTexts = WriteTexts {
    tool: "ans_submit",
    site: "Ans",
};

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

    /// `Err` when `path` (symlinks resolved) lies in the server's state dir (session, keys,
    /// downloads, page outlines) or config dir: those are never uploaded.
    fn outside_own_dirs(&self, path: &Path) -> Result<(), String> {
        // a path that does not resolve is reported by the preview
        let Ok(file) = std::fs::canonicalize(path) else {
            return Ok(());
        };
        let own = [
            Some(self.manager()?.state_dir().to_owned()),
            self.inner.opts.config_dir.clone(),
        ];
        for dir in own.into_iter().flatten() {
            let dir = std::fs::canonicalize(&dir).unwrap_or(dir);
            if file.starts_with(&dir) {
                return Err(format!(
                    "{} is in windesheim-mcp's own directory {}; files from there are never \
                     uploaded (copy the file elsewhere first). Nothing was done.",
                    quoted(&path.to_string_lossy()),
                    quoted(&dir.to_string_lossy())
                ));
            }
        }
        Ok(())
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
        self.outside_own_dirs(Path::new(&args.path))?;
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
        let (written, notice) = self
            .confirmed_write(
                &ctx,
                ANS_UPLOAD,
                args.confirm_token.as_deref(),
                &plan.fingerprint(),
                &summary,
                notice,
                || ans.upload(&plan),
            )
            .await?;
        let done = match written {
            Written::Done(done) => done,
            Written::Cancelled => return Ok(Json(UploadOutput { notice, ..out })),
            Written::ConfirmationRequired {
                expires_in_secs,
                message,
            } => {
                out.state = WriteState::ConfirmationRequired;
                out.expires_in_secs = Some(expires_in_secs);
                out.message = message;
                return Ok(Json(UploadOutput { notice, ..out }));
            }
        };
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
        let (written, notice) = self
            .confirmed_write(
                &ctx,
                ANS_SUBMIT,
                args.confirm_token.as_deref(),
                &plan.fingerprint(),
                &summary,
                notice,
                || ans.submit(&plan),
            )
            .await?;
        let done = match written {
            Written::Done(done) => done,
            Written::Cancelled => return Ok(Json(SubmitOutput { notice, ..out })),
            Written::ConfirmationRequired {
                expires_in_secs,
                message,
            } => {
                out.state = WriteState::ConfirmationRequired;
                out.expires_in_secs = Some(expires_in_secs);
                out.message = message;
                return Ok(Json(SubmitOutput { notice, ..out }));
            }
        };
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
