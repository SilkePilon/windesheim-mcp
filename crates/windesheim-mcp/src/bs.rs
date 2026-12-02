//! `windesheim-mcp bs …`: the Brightspace read tools for scripts (spec §6.4). `--json` prints
//! exactly the tool's structured result; without it a short text. Submitting stays MCP-only: it
//! needs the student's confirmation of a summary, which the MCP tool asks for.

use std::path::PathBuf;
use std::sync::Arc;

use wh_brightspace::{
    Announcement, Assignment, BsClient, ContentModule, Course, CourseGrades, Event, Item, Outcome,
};
use wh_mcp::bs_output::{
    BsAnnouncementsOutput, BsAssignmentsOutput, BsCalendarOutput, BsContentOutput, BsCoursesOutput,
    BsDownloadOutput, BsGradesOutput, bs_download_message,
};
use wh_mcp::errors::{bs_error_text, renewal_notice, session_error_text};
use wh_session::{KeyringStore, Paths};

use crate::ans::{plain, print_json, print_notice};
use crate::commands::{CliResult, manager};

fn client(paths: &Paths) -> Result<BsClient<KeyringStore>, wh_session::SessionError> {
    Ok(BsClient::new(Arc::new(manager(paths)?)))
}

/// Brightspace's answer and the re-login notice. Errors become the same text the MCP tools
/// return, without control characters.
fn answered<T>(outcome: Outcome<T>) -> Result<(T, Option<String>), String> {
    match outcome {
        Err(e) => Err(plain(&session_error_text(&e, false))),
        Ok(answer) => {
            let notice = renewal_notice(answer.renewal);
            match answer.result {
                Ok(value) => Ok((value, notice)),
                Err(e) => Err(plain(&bs_error_text(&e, answer.renewal))),
            }
        }
    }
}

/// Text from Brightspace, or `-`.
fn or_dash(s: Option<&str>) -> String {
    plain(s.unwrap_or("-"))
}

/// A local time (`2026-11-06T17:00`) as `2026-11-06 17:00`, or `-`: only the `T` after the
/// date is replaced, so other text (a grade like `NVT`) is never changed.
pub fn local_time(s: Option<&str>) -> String {
    let mut text = or_dash(s);
    if text.get(10..11) == Some("T") {
        text.replace_range(10..11, " ");
    }
    text
}

pub fn render_courses(courses: &[Course]) -> String {
    courses
        .iter()
        .map(|c| match &c.code {
            Some(code) => format!("  {:>8}  {} ({})\n", c.id, plain(&c.name), plain(code)),
            None => format!("  {:>8}  {}\n", c.id, plain(&c.name)),
        })
        .collect()
}

fn render_module(m: &ContentModule, depth: usize, out: &mut String) {
    let pad = "  ".repeat(depth + 1);
    out.push_str(&format!("{pad}{}\n", plain(&m.title)));
    for t in &m.topics {
        let target = t.download.as_deref().or(t.url.as_deref()).unwrap_or("-");
        out.push_str(&format!(
            "{pad}  - [{}] {}  {}\n",
            plain(&t.kind),
            plain(&t.title),
            plain(target)
        ));
    }
    for sub in &m.modules {
        render_module(sub, depth + 1, out);
    }
}

pub fn render_content(out: &BsContentOutput) -> String {
    let mut s = format!("{}\n", plain(&out.message));
    for t in &out.content.topics {
        let target = t.download.as_deref().or(t.url.as_deref()).unwrap_or("-");
        s.push_str(&format!(
            "  - [{}] {}  {}\n",
            plain(&t.kind),
            plain(&t.title),
            plain(target)
        ));
    }
    for m in &out.content.modules {
        render_module(m, 0, &mut s);
    }
    s
}

pub fn render_assignments(assignments: &[Assignment]) -> String {
    assignments
        .iter()
        .map(|a| {
            let phase = serde_json::to_value(a.phase)
                .ok()
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_default();
            let state = serde_json::to_value(a.state)
                .ok()
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_default();
            let mut flags = String::new();
            if a.past_due {
                flags.push_str(" past due");
            }
            if a.submitted_late {
                flags.push_str(" submitted late");
            }
            let mut line = format!(
                "  {phase:<8} {:<16} {:>8}  {}  [{state}]{flags}\n",
                local_time(a.due_at.as_deref()),
                a.id,
                plain(&a.name)
            );
            if let Some(note) = &a.note {
                line.push_str(&format!("             note: {}\n", plain(note)));
            }
            line
        })
        .collect()
}

pub fn render_grades(courses: &[CourseGrades]) -> String {
    let mut s = String::new();
    for c in courses {
        s.push_str(&format!("  {}\n", plain(&c.course)));
        if !c.available {
            s.push_str("    (no grades in this course)\n");
        }
        for g in &c.grades {
            s.push_str(&format!(
                "    {}: {}\n",
                plain(&g.name),
                or_dash(g.displayed.as_deref())
            ));
        }
    }
    s
}

pub fn render_announcements(list: &[Announcement]) -> String {
    list.iter()
        .map(|a| {
            format!(
                "  {:<16}  {} ({})\n",
                local_time(a.published_at.as_deref()),
                plain(&a.title),
                plain(&a.course)
            )
        })
        .collect()
}

pub fn render_events(events: &[Event]) -> String {
    events
        .iter()
        .map(|e| match &e.course {
            Some(c) => format!(
                "  {:<16}  {} ({})\n",
                local_time(e.starts_at.as_deref()),
                plain(&e.title),
                plain(c)
            ),
            None => format!(
                "  {:<16}  {}\n",
                local_time(e.starts_at.as_deref()),
                plain(&e.title)
            ),
        })
        .collect()
}

pub async fn courses(all: bool, json: bool) -> CliResult {
    let (courses, notice) = answered(client(&Paths::detect())?.courses(all).await)?;
    let out = BsCoursesOutput::new(courses, notice);
    if json {
        return print_json(&out);
    }
    print!("{}", render_courses(&out.courses));
    print_notice(out.notice.as_deref());
    Ok(())
}

pub async fn content(course: String, path: Option<String>, json: bool) -> CliResult {
    let c = client(&Paths::detect())?;
    let (content, notice) = answered(c.content(&course, path.as_deref()).await)?;
    let out = BsContentOutput::new(content, notice);
    if json {
        return print_json(&out);
    }
    print!("{}", render_content(&out));
    print_notice(out.notice.as_deref());
    Ok(())
}

pub async fn assignments(course: Option<String>, json: bool) -> CliResult {
    let c = client(&Paths::detect())?;
    let (list, notice) = answered(c.assignments(course.as_deref()).await)?;
    let out = BsAssignmentsOutput::new(list, notice);
    if json {
        return print_json(&out);
    }
    print!("{}", render_assignments(&out.assignments));
    print_notice(out.notice.as_deref());
    Ok(())
}

pub async fn grades(course: Option<String>, json: bool) -> CliResult {
    let c = client(&Paths::detect())?;
    let (list, notice) = answered(c.grades(course.as_deref()).await)?;
    let out = BsGradesOutput::new(list, notice);
    if json {
        return print_json(&out);
    }
    print!("{}", render_grades(&out.courses));
    print_notice(out.notice.as_deref());
    Ok(())
}

pub async fn announcements(course: Option<String>, since: Option<String>, json: bool) -> CliResult {
    let c = client(&Paths::detect())?;
    let (list, notice) = answered(c.announcements(course.as_deref(), since.as_deref()).await)?;
    let out = BsAnnouncementsOutput::new(list, notice);
    if json {
        return print_json(&out);
    }
    print!("{}", render_announcements(&out.announcements));
    print_notice(out.notice.as_deref());
    Ok(())
}

pub async fn calendar(from: Option<String>, to: Option<String>, json: bool) -> CliResult {
    let c = client(&Paths::detect())?;
    let (events, notice) = answered(c.calendar(from.as_deref(), to.as_deref()).await)?;
    let out = BsCalendarOutput::new(events, notice);
    if json {
        return print_json(&out);
    }
    print!("{}", render_events(&out.events));
    print_notice(out.notice.as_deref());
    Ok(())
}

pub async fn download(item: String, dir: Option<PathBuf>, json: bool) -> CliResult {
    let paths = Paths::detect();
    let item: Item = item.parse()?;
    let dir = match dir {
        Some(d) => std::path::absolute(d)?,
        None => wh_brightspace::download::default_dir(&paths.state_dir),
    };
    let (file, notice) = answered(client(&paths)?.download(item, &dir).await)?;
    let uri = url::Url::from_file_path(&file.path)
        .map(|u| u.to_string())
        .map_err(|()| format!("not an absolute path: {}", file.path))?;
    let out = BsDownloadOutput {
        message: bs_download_message(&file),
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
