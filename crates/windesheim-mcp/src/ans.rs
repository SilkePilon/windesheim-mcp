//! `windesheim-mcp ans …`: the Ans read tools for scripts (spec §6.4). `--json` prints exactly the
//! tool's structured result; without it a short text. Upload and submit stay MCP-only: they need
//! the student's confirmation of a summary, which the MCP tools ask for.

use std::path::PathBuf;
use std::sync::Arc;

use wh_ans::{AnsClient, Assignment, AssignmentResult, Course, Outcome, Phase};
use wh_mcp::ans_output::{
    AssignmentOut, AssignmentsOutput, CoursesOutput, DownloadOutput, ResultOutput, download_message,
};
use wh_mcp::errors::{ans_error_text, renewal_notice, session_error_text};
use wh_session::{KeyringStore, Paths};

use crate::commands::{CliResult, manager};

/// `--status`: a phase name.
pub fn parse_phase(s: &str) -> Result<Phase, String> {
    serde_json::from_value(serde_json::Value::String(s.to_lowercase()))
        .map_err(|_| format!("{s:?} is not one of: upcoming, open, closed, unknown"))
}

fn client(paths: &Paths) -> Result<AnsClient<KeyringStore>, wh_session::SessionError> {
    Ok(AnsClient::new(Arc::new(manager(paths)?)))
}

/// Ans' answer and the re-login notice. Errors become the same text the MCP tools return (a
/// re-login notice is part of it), without control characters (they quote Ans' text).
fn answered<T>(outcome: Outcome<T>) -> Result<(T, Option<String>), String> {
    match outcome {
        Err(e) => Err(plain(&session_error_text(&e, false))),
        Ok(answer) => {
            let notice = renewal_notice(answer.renewal);
            match answer.result {
                Ok(value) => Ok((value, notice)),
                Err(e) => Err(plain(&ans_error_text(&e, answer.renewal))),
            }
        }
    }
}

pub(crate) fn print_json(value: &impl serde::Serialize) -> CliResult {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}

pub(crate) fn print_notice(notice: Option<&str>) {
    if let Some(n) = notice {
        eprintln!("{n}");
    }
}

/// Text from Ans for the terminal: control characters (escape sequences, line breaks) and
/// bidirectional overrides become spaces, so Ans' text cannot steer the terminal or fake lines.
pub fn plain(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_control() || matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') {
                ' '
            } else {
                c
            }
        })
        .collect()
}

pub fn render_courses(courses: &[Course]) -> String {
    courses
        .iter()
        .map(|c| format!("  {:>8}  {}\n", c.id, plain(&c.name)))
        .collect()
}

pub fn render_assignments(assignments: &[AssignmentOut]) -> String {
    assignments
        .iter()
        .map(|a| {
            let phase = serde_json::to_value(a.phase)
                .ok()
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_default();
            let Assignment {
                id, title, ends_at, ..
            } = &a.assignment;
            let end = plain(ends_at.as_deref().unwrap_or("-")).replace('T', " ");
            format!("  {phase:<8} {end:<16} {id:>8}  {}\n", plain(title))
        })
        .collect()
}

pub fn render_result(r: &AssignmentResult, message: &str) -> String {
    let mut out = format!("{}\n", plain(message));
    for u in &r.uploads {
        out.push_str(&format!(
            "  uploaded  {:>8}  {}\n",
            u.upload_id,
            plain(&u.name)
        ));
    }
    if let Some(detail) = &r.result {
        for q in &detail.questions {
            let score = q.score.as_ref().map_or_else(
                || "-".to_owned(),
                |s| format!("{} / {}", plain(&s.achieved), plain(&s.max)),
            );
            out.push_str(&format!(
                "  {:<4} {score:<8} {:<20} {}\n",
                plain(&q.code),
                plain(q.chosen_level.as_deref().unwrap_or("-")),
                plain(&q.title)
            ));
            for c in &q.comments {
                out.push_str(&format!("       comment: {}\n", plain(c)));
            }
            if let Some(why) = &q.detail_unavailable {
                out.push_str(&format!("       (details unavailable: {})\n", plain(why)));
            }
        }
        for n in &detail.notices {
            out.push_str(&format!("  {}\n", plain(n)));
        }
        for f in &detail.files {
            out.push_str(&format!(
                "  file      {:>8}  {}\n",
                f.upload_id,
                plain(&f.name)
            ));
        }
    }
    out
}

pub async fn courses(year: Option<i32>, json: bool) -> CliResult {
    let (courses, notice) = answered(client(&Paths::detect())?.courses(year).await)?;
    let out = CoursesOutput::new(courses, notice);
    if json {
        return print_json(&out);
    }
    print!("{}", render_courses(&out.courses));
    print_notice(out.notice.as_deref());
    Ok(())
}

pub async fn assignments(course: Option<String>, status: Option<Phase>, json: bool) -> CliResult {
    let c = client(&Paths::detect())?;
    let (list, notice) = answered(c.find_assignments(course.as_deref()).await)?;
    let now = wh_ans::when::amsterdam_now();
    let mut all: Vec<AssignmentOut> = list
        .into_iter()
        .map(|a| AssignmentOut {
            phase: a.phase(&now),
            assignment: a,
        })
        .collect();
    if let Some(status) = status {
        all.retain(|a| a.phase == status);
    }
    let out = AssignmentsOutput::new(now, all, notice);
    if json {
        return print_json(&out);
    }
    print!("{}", render_assignments(&out.assignments));
    print_notice(out.notice.as_deref());
    Ok(())
}

pub async fn result(assignment: u64, json: bool) -> CliResult {
    let (r, notice) = answered(client(&Paths::detect())?.result(assignment).await)?;
    let out = ResultOutput::new(r, notice);
    if json {
        return print_json(&out);
    }
    print!("{}", render_result(&out.result, &out.message));
    print_notice(out.notice.as_deref());
    Ok(())
}

pub async fn download(file: String, dir: Option<PathBuf>, json: bool) -> CliResult {
    let paths = Paths::detect();
    let id: u64 = file
        .trim()
        .parse()
        .map_err(|_| format!("{file:?} is not an upload id (see `windesheim-mcp ans result`)"))?;
    let dir = match dir {
        Some(d) => std::path::absolute(d)?,
        None => wh_ans::download::default_dir(&paths.state_dir),
    };
    let (file, notice) = answered(client(&paths)?.download(id, &dir).await)?;
    let uri = url::Url::from_file_path(&file.path)
        .map(|u| u.to_string())
        .map_err(|()| format!("not an absolute path: {}", file.path))?;
    let out = DownloadOutput {
        message: download_message(&file),
        file,
        uri,
        notice,
    };
    if json {
        return print_json(&out);
    }
    println!("{}", plain(&out.message));
    print_notice(out.notice.as_deref());
    Ok(())
}
