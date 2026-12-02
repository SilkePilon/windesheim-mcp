//! The Ans tools (spec §5). Reads use `with_session` (one silent re-login and retry); their
//! results carry a `notice` when that re-login ended the student's Ans session in the browser.

use std::path::{Path, PathBuf};

use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::model::{CallToolResult, ContentBlock, Resource};
use rmcp::{schemars, tool, tool_router};
use serde::Deserialize;
use wh_ans::{AnsClient, Answer, Outcome, Phase};

use crate::DynStore;
use crate::ans_output::{
    AssignmentOut, AssignmentsOutput, CoursesOutput, DownloadOutput, ResultOutput,
};
use crate::errors::{ans_error_text, renewal_notice, session_error_text};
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
    /// The file: its `upload_id` (from `ans_result`), or an Ans link `/uploads/{id}/download`.
    pub file: String,
    /// Absolute path of the directory to save into (created when missing); default: the
    /// server's downloads directory.
    pub dir: Option<String>,
}

/// The upload id in `file`: digits, or a link containing `/uploads/{id}`.
fn upload_id(file: &str) -> Option<u64> {
    let file = file.trim();
    if let Ok(id) = file.parse() {
        return Some(id);
    }
    let rest = &file[file.find("/uploads/")? + "/uploads/".len()..];
    rest.split(['/', '?']).next()?.parse().ok()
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
        let id = upload_id(&args.file).ok_or_else(|| {
            format!(
                "{:?} is not an upload id or an Ans /uploads/{{id}} link",
                args.file
            )
        })?;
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upload_ids_from_ids_and_links() {
        assert_eq!(upload_id("30000001"), Some(30000001));
        assert_eq!(upload_id(" 30000001 "), Some(30000001));
        assert_eq!(upload_id("/uploads/30000001/download"), Some(30000001));
        assert_eq!(
            upload_id("https://ans.app/uploads/30000001/download?x=1"),
            Some(30000001)
        );
        assert_eq!(upload_id("werkstuk.pdf"), None);
    }
}
