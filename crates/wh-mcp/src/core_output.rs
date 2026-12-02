//! Structured results of the cross-source tools: the merged items and, per source read, whether
//! it worked (`ok`), failed (`error`) or needs `login` (`login_required`).

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use wh_core::{Failure, Hit, Item, Origin, SourceRun};
use wh_session::Renewal;

use crate::errors::{
    ANS_RELOGIN_NOTICE, ans_error_text, bs_error_text, mijn_error_text, session_error_text,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReadState {
    Ok,
    Error,
    /// Only a new login with 2FA helps: call `login`.
    LoginRequired,
}

/// One read of an aggregated tool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SourceReport {
    pub source: Origin,
    /// What was read (`assignments`, `calendar`, `results`, `news`, …).
    pub part: String,
    pub state: ReadState,
    /// Why it failed (the same text the source's own tool would give).
    pub message: Option<String>,
    /// Not read now: a list kept from a read at this local time (in this server process, at most
    /// two minutes old; forgotten after an upload or submission).
    pub cached_at: Option<String>,
    /// The age of that kept list in seconds.
    pub age_s: Option<i64>,
}

/// The reports of `runs`, and the re-login notice when a silent Ans re-login happened.
pub fn reports(runs: &[SourceRun], own_login_running: bool) -> (Vec<SourceReport>, Option<String>) {
    let out = runs
        .iter()
        .map(|r| {
            let (state, message) = match &r.failure {
                None => (ReadState::Ok, None),
                Some(f) => {
                    let text = match f {
                        Failure::Session(e) => session_error_text(e, own_login_running),
                        Failure::Ans(e) => ans_error_text(e, r.renewal),
                        Failure::Brightspace(e) => bs_error_text(e, r.renewal),
                        Failure::Mijn(e) => mijn_error_text(e, r.renewal),
                    };
                    let state = if f.login_required() {
                        ReadState::LoginRequired
                    } else {
                        ReadState::Error
                    };
                    (state, Some(text))
                }
            };
            SourceReport {
                source: r.source,
                part: r.part.to_owned(),
                state,
                message,
                cached_at: r.cached_at.map(wh_http::clock::amsterdam_local),
                age_s: r.age_s,
            }
        })
        .collect();
    let notice = runs
        .iter()
        .any(|r| r.renewal == Renewal::SilentAnsRelogin)
        .then(|| ANS_RELOGIN_NOTICE.to_owned());
    (out, notice)
}

/// " Note: …." for every note.
fn noted(notes: &[String]) -> String {
    notes.iter().map(|n| format!(" Note: {n}.")).collect()
}

/// " Not complete: …" for the reads that failed, or nothing.
fn incomplete(reports: &[SourceReport]) -> String {
    let failed: Vec<String> = reports
        .iter()
        .filter(|r| r.state != ReadState::Ok)
        .map(|r| {
            format!(
                "{} {} ({})",
                r.source.as_str(),
                r.part,
                r.message.as_deref().unwrap_or("failed")
            )
        })
        .collect();
    if failed.is_empty() {
        String::new()
    } else {
        format!(" Not complete, these reads failed: {}.", failed.join("; "))
    }
}

fn names(map: BTreeMap<Origin, String>) -> BTreeMap<String, String> {
    map.into_iter()
        .map(|(o, v)| (o.as_str().to_owned(), v))
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DeadlinesOutput {
    /// First and last day (local dates, inclusive).
    pub from: String,
    pub to: String,
    /// By deadline (local time in `at`); an item two sources list once, with `also`.
    pub items: Vec<Item>,
    pub sources: Vec<SourceReport>,
    /// Remarks about the answer.
    pub notes: Vec<String>,
    pub notice: Option<String>,
    pub message: String,
}

impl DeadlinesOutput {
    pub fn new(d: wh_core::Deadlines, own_login_running: bool) -> Self {
        let (sources, notice) = reports(&d.gathered.runs, own_login_running);
        let message = format!(
            "{} deadline(s) from {} to {} (Ans assignments, Brightspace folders and calendar).{}{}",
            d.gathered.items.len(),
            d.from,
            d.to,
            incomplete(&sources),
            noted(&d.gathered.notes)
        );
        Self {
            from: d.from,
            to: d.to,
            items: d.gathered.items,
            sources,
            notes: d.gathered.notes,
            notice,
            message,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WhatsNewOutput {
    /// Per source (`ans`, `brightspace`, `mijn`): since when it was looked at (local time).
    pub since: BTreeMap<String, String>,
    /// Per source: its "last seen" marker moved to now and was saved (no `since` was given and
    /// every read of the source worked), so the next call shows only what comes after this one.
    pub marked: BTreeMap<String, bool>,
    /// Sources looked at for the first time (one week back; their assignments are only
    /// remembered, so new ones show from the next call on).
    pub first_look: Vec<String>,
    /// Newest first; newly listed assignments (no time of their own) last.
    pub items: Vec<Item>,
    pub sources: Vec<SourceReport>,
    /// Remarks about the answer (a list that was cut, markers that were reset).
    pub notes: Vec<String>,
    pub notice: Option<String>,
    pub message: String,
}

impl WhatsNewOutput {
    pub fn new(w: wh_core::WhatsNew, own_login_running: bool) -> Self {
        let (sources, notice) = reports(&w.gathered.runs, own_login_running);
        let message = match w.gathered.items.len() {
            0 => "Nothing new.".to_owned(),
            n => format!("{n} new item(s), newest first."),
        } + &incomplete(&sources)
            + &noted(&w.gathered.notes);
        Self {
            since: names(w.since),
            marked: w
                .marked
                .into_iter()
                .map(|(o, m)| (o.as_str().to_owned(), m))
                .collect(),
            first_look: w
                .first_look
                .into_iter()
                .map(|o| o.as_str().to_owned())
                .collect(),
            items: w.gathered.items,
            sources,
            notes: w.gathered.notes,
            notice,
            message,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SearchOutput {
    pub query: String,
    /// Best first (at most 25). A file's `reference` is its `bs_download` reference.
    pub hits: Vec<Hit>,
    /// How many entries matched.
    pub total: usize,
    /// Per searched source, when its part of the index was built (local time).
    pub built: BTreeMap<String, String>,
    /// The reads made to rebuild the index (empty when it was fresh).
    pub sources: Vec<SourceReport>,
    /// Remarks: courses left out of the index, sources whose rebuild waits after a failure.
    pub notes: Vec<String>,
    pub notice: Option<String>,
    pub message: String,
}

impl SearchOutput {
    pub fn new(query: &str, s: wh_core::Search, own_login_running: bool) -> Self {
        let (sources, notice) = reports(&s.runs, own_login_running);
        let message = format!(
            "{} match(es) for {:?}{}.{}{}",
            s.total,
            query,
            if s.total > s.hits.len() {
                format!(", the best {} shown", s.hits.len())
            } else {
                String::new()
            },
            incomplete(&sources),
            noted(&s.notes)
        );
        Self {
            query: query.to_owned(),
            hits: s.hits,
            total: s.total,
            built: names(s.built),
            sources,
            notes: s.notes,
            notice,
            message,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kept_list_is_reported_with_its_time_and_age() {
        let mut runs = Vec::new();
        wh_core::run::cached(
            &mut runs,
            Origin::Ans,
            "assignments",
            1_796_200_200,
            1_796_200_260,
        );
        let (out, notice) = reports(&runs, false);
        assert_eq!(notice, None);
        assert_eq!(out[0].state, ReadState::Ok);
        assert_eq!(out[0].cached_at.as_deref(), Some("2026-12-02T09:30"));
        assert_eq!(out[0].age_s, Some(60));
    }
}
