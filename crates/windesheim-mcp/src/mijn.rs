//! `windesheim-mcp mijn …`: the mijn.windesheim read tools for scripts (spec §6.4). `--json`
//! prints exactly the tool's structured result; without it a short text.

use std::sync::Arc;

use wh_mcp::errors::{mijn_error_text, renewal_notice, session_error_text};
use wh_mcp::mijn_output::{
    MijnNewsOutput, OfficialResultsOutput, ScheduleOutput, StudyProgressOutput,
};
use wh_mijn::{Activity, MijnClient, NewsItem, NewsKind, OfficialResults, Outcome};
use wh_session::{KeyringStore, Paths};

use crate::ans::{plain, print_json, print_notice};
use crate::bs::local_time;
use crate::commands::{CliResult, manager};

fn client(paths: &Paths) -> Result<MijnClient<KeyringStore>, wh_session::SessionError> {
    Ok(MijnClient::new(Arc::new(manager(paths)?)))
}

/// mijn.windesheim's answer and the re-login notice. Errors become the same text the MCP tools
/// return, without control characters.
fn answered<T>(outcome: Outcome<T>) -> Result<(T, Option<String>), String> {
    match outcome {
        Err(e) => Err(plain(&session_error_text(&e, false))),
        Ok(answer) => {
            let notice = renewal_notice(answer.renewal);
            match answer.result {
                Ok(value) => Ok((value, notice)),
                Err(e) => Err(plain(&mijn_error_text(&e, answer.renewal))),
            }
        }
    }
}

/// `news`, `announcement` or `message` (clap value parser).
pub fn parse_kind(s: &str) -> Result<NewsKind, String> {
    s.parse()
}

pub fn render_activities(activities: &[Activity]) -> String {
    activities
        .iter()
        .map(|a| {
            let end = a.ends_at.as_deref().and_then(|e| e.get(11..)).unwrap_or("");
            let mut line = format!(
                "  {:<16}-{:<5}  {}",
                local_time(a.starts_at.as_deref()),
                plain(end),
                plain(&a.title)
            );
            if let Some(l) = &a.location {
                line.push_str(&format!("  [{}]", plain(l)));
            }
            if !a.teachers.is_empty() {
                line.push_str(&format!("  {}", plain(&a.teachers.join(", "))));
            }
            line.push('\n');
            line
        })
        .collect()
}

pub fn render_results(r: &OfficialResults) -> String {
    let mut s = String::new();
    for c in &r.courses {
        s.push_str(&format!(
            "  {}  {} ({} ECTS): {}\n",
            plain(&c.id),
            plain(&c.name),
            c.ects,
            plain(c.grade.as_deref().unwrap_or("-"))
        ));
    }
    for t in &r.tests {
        s.push_str(&format!(
            "    {}  {}: {} ({})\n",
            plain(t.tested_on.as_deref().unwrap_or("-")),
            plain(&t.test),
            plain(&t.grade),
            plain(&t.status)
        ));
    }
    s
}

pub fn render_news(items: &[NewsItem]) -> String {
    items
        .iter()
        .map(|i| {
            let kind = match i.kind {
                NewsKind::News => "news",
                NewsKind::Announcement => "announcement",
                NewsKind::Message => "message",
            };
            format!(
                "  {:<16}  {:<12}  {}\n",
                local_time(i.published_at.as_deref()),
                kind,
                plain(&i.title)
            )
        })
        .collect()
}

pub async fn schedule(from: Option<String>, to: Option<String>, json: bool) -> CliResult {
    let c = client(&Paths::detect())?;
    let (schedule, notice) = answered(c.schedule(from.as_deref(), to.as_deref()).await)?;
    let out = ScheduleOutput::new(schedule, notice);
    if json {
        return print_json(&out);
    }
    println!("{}", plain(&out.message));
    print!("{}", render_activities(&out.schedule.activities));
    print_notice(out.notice.as_deref());
    Ok(())
}

pub async fn progress(json: bool) -> CliResult {
    let c = client(&Paths::detect())?;
    let (studies, notice) = answered(c.study_progress().await)?;
    let out = StudyProgressOutput::new(studies, notice);
    if json {
        return print_json(&out);
    }
    println!("{}", plain(&out.message));
    print_notice(out.notice.as_deref());
    Ok(())
}

pub async fn results(course: Option<String>, json: bool) -> CliResult {
    let c = client(&Paths::detect())?;
    let (results, notice) = answered(c.official_results(course.as_deref()).await)?;
    let out = OfficialResultsOutput::new(results, notice);
    if json {
        return print_json(&out);
    }
    println!("{}", plain(&out.message));
    print!("{}", render_results(&out.results));
    print_notice(out.notice.as_deref());
    Ok(())
}

pub async fn news(kind: Option<NewsKind>, since: Option<String>, json: bool) -> CliResult {
    let c = client(&Paths::detect())?;
    let (items, notice) = answered(c.news(kind, since.as_deref()).await)?;
    let out = MijnNewsOutput::new(items, notice);
    if json {
        return print_json(&out);
    }
    println!("{}", plain(&out.message));
    print!("{}", render_news(&out.items));
    print_notice(out.notice.as_deref());
    Ok(())
}
