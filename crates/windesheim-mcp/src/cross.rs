//! `windesheim-mcp deadlines|whats-new|search`: the cross-source tools for scripts (spec §6.4).
//! `--json` prints exactly the tool's structured result; without it a short text. A source that
//! fails is reported, the others still print.

use std::sync::Arc;

use wh_ans::AnsClient;
use wh_brightspace::BsClient;
use wh_core::{Core, Hit, Item, Origin};
use wh_mcp::core_output::{DeadlinesOutput, ReadState, SearchOutput, SourceReport, WhatsNewOutput};
use wh_mijn::MijnClient;
use wh_session::{KeyringStore, Paths};

use crate::ans::{plain, print_json, print_notice};
use crate::bs::local_time;
use crate::commands::{CliResult, manager};

fn core(paths: &Paths) -> Result<Core<KeyringStore>, wh_session::SessionError> {
    let m = Arc::new(manager(paths)?);
    Ok(Core::new(
        AnsClient::new(m.clone()),
        BsClient::new(m.clone()),
        MijnClient::new(m),
        &paths.state_dir,
    ))
}

/// `ans`, `brightspace` or `mijn` (clap value parser).
pub fn parse_source(s: &str) -> Result<Origin, String> {
    s.parse()
}

pub fn render_items(items: &[Item]) -> String {
    items
        .iter()
        .map(|i| {
            let mut line = format!(
                "  {:<16}  {:<11}  {}",
                local_time(i.at.as_deref()),
                i.source.as_str(),
                plain(&i.title)
            );
            if let Some(c) = &i.course {
                line.push_str(&format!(" ({})", plain(c)));
            }
            line.push_str(&format!("  {}\n", plain(&i.reference)));
            line
        })
        .collect()
}

pub fn render_hits(hits: &[Hit]) -> String {
    hits.iter()
        .map(|h| {
            let place = if h.doc.path.is_empty() {
                String::new()
            } else {
                format!("  [{}]", plain(&h.doc.path.join(" > ")))
            };
            format!(
                "  {:<11}  {}{place}  {}\n",
                h.doc.source.as_str(),
                plain(&h.doc.title),
                plain(&h.doc.reference)
            )
        })
        .collect()
}

/// The failed reads, on stderr.
fn print_failures(sources: &[SourceReport]) {
    for s in sources.iter().filter(|s| s.state != ReadState::Ok) {
        eprintln!(
            "{} {}: {}",
            s.source.as_str(),
            s.part,
            plain(s.message.as_deref().unwrap_or("failed"))
        );
    }
}

pub async fn deadlines(from: Option<String>, to: Option<String>, json: bool) -> CliResult {
    let c = core(&Paths::detect())?;
    let d = c.deadlines(from.as_deref(), to.as_deref()).await?;
    let out = DeadlinesOutput::new(d, false);
    if json {
        return print_json(&out);
    }
    println!("{}", plain(&out.message));
    print!("{}", render_items(&out.items));
    print_failures(&out.sources);
    print_notice(out.notice.as_deref());
    Ok(())
}

pub async fn whats_new(since: Option<String>, json: bool) -> CliResult {
    let c = core(&Paths::detect())?;
    let w = c.whats_new(since.as_deref()).await?;
    let out = WhatsNewOutput::new(w, false);
    if json {
        return print_json(&out);
    }
    println!("{}", plain(&out.message));
    print!("{}", render_items(&out.items));
    print_failures(&out.sources);
    print_notice(out.notice.as_deref());
    Ok(())
}

pub async fn search(query: String, sources: Vec<Origin>, json: bool) -> CliResult {
    let c = core(&Paths::detect())?;
    let s = c
        .search(&query, (!sources.is_empty()).then_some(sources.as_slice()))
        .await?;
    let out = SearchOutput::new(&query, s, false);
    if json {
        return print_json(&out);
    }
    println!("{}", plain(&out.message));
    print!("{}", render_hits(&out.hits));
    print_failures(&out.sources);
    print_notice(out.notice.as_deref());
    Ok(())
}
