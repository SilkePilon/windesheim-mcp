//! `deadlines` and `whats_new`: every source read on its own (a failing source is a failed run,
//! never a failed call), merged into one list.
//!
//! Lock budget: every source read takes the global session lock once per `with_session`, one read
//! after the other (the lock serialises them anyway; there is no fan-out). `deadlines` takes it
//! 1 + (Ans courses) times for Ans (the course list, then one per course) and twice for
//! Brightspace (the folders with the student's submissions, the calendar); `whats_new` takes it
//! once each for the Ans results feed, Brightspace announcements and folders, mijn results and
//! mijn news, and 1 + (Ans courses) times for the Ans assignments. The assignment and folder
//! lists (the costly reads) are kept for [`MEMO_SECS`] in this process, so `deadlines`,
//! `whats_new` and a prompt that calls both read them once; a kept list is still a run, with its
//! `cached_at`. [`Core::invalidate`] forgets them (after a write). After a lock timeout no further
//! read is tried, and after a read that needs a login no further read of that source
//! ([`crate::run::read`]).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use wh_ans::AnsClient;
use wh_brightspace::BsClient;
use wh_http::clock;
use wh_mijn::MijnClient;
use wh_session::SecretStore;

use crate::item::{self, Item, Origin};
use crate::merge;
use crate::run::{Failure, Gathered, SourceRun, cached, read};
use crate::seen::Seen;

/// How long the assignment and folder lists are reused.
pub const MEMO_SECS: i64 = 120;
/// The default `deadlines` range: this many days from today.
const DEADLINE_DAYS: i64 = 14;
const DEADLINE_MAX_DAYS: i64 = 366;
/// `whats_new` looks this far back the first time.
const FIRST_LOOK_SECS: i64 = 7 * 86_400;

/// A list read at a Unix time.
type Memo<T> = Mutex<Option<(i64, Vec<T>)>>;

#[derive(Default)]
struct Memos {
    ans_assignments: Memo<wh_ans::Assignment>,
    bs_assignments: Memo<wh_brightspace::Assignment>,
}

/// The kept list and when it was read, while it is fresh.
fn fresh<T: Clone>(memo: &Memo<T>, now: i64) -> Option<(i64, Vec<T>)> {
    let guard = memo.lock().ok()?;
    guard
        .as_ref()
        .filter(|(at, _)| now - at < MEMO_SECS && now >= *at)
        .cloned()
}

fn forget<T>(memo: &Memo<T>) {
    if let Ok(mut guard) = memo.lock() {
        *guard = None;
    }
}

fn keep<T>(memo: &Memo<T>, now: i64, value: Vec<T>) {
    if let Ok(mut guard) = memo.lock() {
        *guard = Some((now, value));
    }
}

/// The deadlines of a date range.
#[derive(Debug)]
pub struct Deadlines {
    /// First and last day (local dates, inclusive).
    pub from: String,
    pub to: String,
    pub gathered: Gathered,
}

/// What is new per source.
#[derive(Debug)]
pub struct WhatsNew {
    /// Per source, since when (local time) it was looked at.
    pub since: BTreeMap<Origin, String>,
    /// The markers were moved to now (no `since` argument).
    pub marked: bool,
    pub gathered: Gathered,
}

pub struct Core<S: SecretStore + 'static> {
    pub(crate) ans: AnsClient<S>,
    pub(crate) bs: BsClient<S>,
    pub(crate) mijn: MijnClient<S>,
    pub(crate) state_dir: PathBuf,
    pub(crate) now: fn() -> i64,
    memos: Arc<Memos>,
}

impl<S: SecretStore + 'static> Clone for Core<S> {
    fn clone(&self) -> Self {
        Self {
            ans: self.ans.clone(),
            bs: self.bs.clone(),
            mijn: self.mijn.clone(),
            state_dir: self.state_dir.clone(),
            now: self.now,
            memos: self.memos.clone(),
        }
    }
}

/// A local date argument as a day number.
pub(crate) fn day(s: Option<&str>, name: &str) -> Result<Option<i64>, String> {
    match s.map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok(None),
        Some(s) => clock::day_number(s)
            .map(Some)
            .ok_or_else(|| format!("`{name}` {s:?} is not a date like 2026-12-02")),
    }
}

fn date(d: i64) -> String {
    let (y, m, dd) = clock::civil(d);
    format!("{y:04}-{m:02}-{dd:02}")
}

impl<S: SecretStore + 'static> Core<S> {
    /// The cross-source reads on the source clients (which share one session manager), with the
    /// `whats_new` markers in `state_dir`.
    pub fn new(ans: AnsClient<S>, bs: BsClient<S>, mijn: MijnClient<S>, state_dir: &Path) -> Self {
        Self {
            ans,
            bs,
            mijn,
            state_dir: state_dir.to_owned(),
            now: clock::unix_now,
            memos: Arc::default(),
        }
    }

    /// The clock (Unix seconds); tests fix it. The source clients keep their own.
    pub fn with_clock(mut self, now: fn() -> i64) -> Self {
        self.now = now;
        self
    }

    pub(crate) fn now(&self) -> i64 {
        (self.now)()
    }

    /// Forget the kept assignment and folder lists (in every clone of this `Core`): a write
    /// (upload, submission) may have changed them.
    pub fn invalidate(&self) {
        forget(&self.memos.ans_assignments);
        forget(&self.memos.bs_assignments);
    }

    /// Every Ans assignment of the current school year (kept for [`MEMO_SECS`]).
    pub(crate) async fn ans_assignments(
        &self,
        runs: &mut Vec<SourceRun>,
    ) -> Option<Vec<wh_ans::Assignment>> {
        let now = self.now();
        if let Some((at, list)) = fresh(&self.memos.ans_assignments, now) {
            cached(runs, Origin::Ans, "assignments", at, now);
            return Some(list);
        }
        let list = read(
            runs,
            Origin::Ans,
            "assignments",
            self.ans.find_assignments(None),
            Failure::Ans,
        )
        .await?;
        keep(&self.memos.ans_assignments, now, list.clone());
        Some(list)
    }

    /// Every dropbox folder of the active Brightspace courses (kept for [`MEMO_SECS`]).
    pub(crate) async fn bs_assignments(
        &self,
        runs: &mut Vec<SourceRun>,
    ) -> Option<Vec<wh_brightspace::Assignment>> {
        let now = self.now();
        if let Some((at, list)) = fresh(&self.memos.bs_assignments, now) {
            cached(runs, Origin::Brightspace, "assignments", at, now);
            return Some(list);
        }
        let list = read(
            runs,
            Origin::Brightspace,
            "assignments",
            self.bs.assignments(None),
            Failure::Brightspace,
        )
        .await?;
        keep(&self.memos.bs_assignments, now, list.clone());
        Some(list)
    }

    /// Ans assignments, Brightspace folders and Brightspace calendar events due between two
    /// local dates (default: today and the next 13 days), merged and sorted; a calendar event of
    /// a listed folder, or the same deadline in two sources, is one item.
    pub async fn deadlines(
        &self,
        from: Option<&str>,
        to: Option<&str>,
    ) -> Result<Deadlines, String> {
        let today = clock::amsterdam_local(self.now());
        let first = day(from, "from")?
            .unwrap_or_else(|| clock::day_number(&today[..10]).unwrap_or_default());
        let last = day(to, "to")?.unwrap_or(first + DEADLINE_DAYS - 1);
        if last < first {
            return Err("`to` is before `from`".into());
        }
        if last - first + 1 > DEADLINE_MAX_DAYS {
            return Err(format!("at most {DEADLINE_MAX_DAYS} days per call"));
        }
        let (Some(start), Some(end)) = (
            clock::local_midnight(first),
            clock::local_midnight(last + 1),
        ) else {
            return Err("the date range is out of range".into());
        };
        let within = |i: &Item| i.at_unix.is_some_and(|t| t >= start && t < end);
        let (from_day, to_day) = (date(first), date(last));
        let mut runs = Vec::new();
        let mut items = Vec::new();
        if let Some(list) = self.ans_assignments(&mut runs).await {
            items.extend(list.iter().map(item::ans_assignment).filter(within));
        }
        let folders = self.bs_assignments(&mut runs).await;
        if let Some(list) = &folders {
            items.extend(list.iter().map(item::bs_folder).filter(within));
        }
        if let Some(events) = read(
            &mut runs,
            Origin::Brightspace,
            "calendar",
            self.bs.calendar(Some(&from_day), Some(&to_day)),
            Failure::Brightspace,
        )
        .await
        {
            let events =
                merge::without_folder_events(events, folders.as_deref().unwrap_or_default());
            items.extend(events.iter().map(item::bs_event).filter(within));
        }
        Ok(Deadlines {
            from: from_day,
            to: to_day,
            gathered: Gathered {
                items: merge::merged(items),
                runs,
                notes: Vec::new(),
            },
        })
    }

    /// What is new since the last look per source (or since `since`, a local date or time, which
    /// leaves the markers and the stored id lists alone): Ans results, new Ans assignments, Brightspace announcements and
    /// new folders, official results, mijn news, announcements and messages. Newest first; new
    /// assignments (no time of their own) last.
    pub async fn whats_new(&self, since: Option<&str>) -> Result<WhatsNew, String> {
        let now = self.now();
        let given = match since.map(str::trim).filter(|s| !s.is_empty()) {
            None => None,
            Some(s) => Some(
                clock::unix_from_local(s)
                    .ok_or_else(|| format!("`since` {s:?} is not a date like 2026-11-01"))?,
            ),
        };
        let mut seen = Seen::load(&self.state_dir);
        let cutoff = |o: Origin| {
            given
                .or_else(|| seen.last(o))
                .unwrap_or(now - FIRST_LOOK_SECS)
        };
        let cut: BTreeMap<Origin, i64> = [Origin::Ans, Origin::Brightspace, Origin::Mijn]
            .into_iter()
            .map(|o| (o, cutoff(o)))
            .collect();
        let local = |o: Origin| clock::amsterdam_local(cut[&o]);
        let mut runs = Vec::new();
        let mut items: Vec<Item> = Vec::new();
        let mut fresh_list: Vec<Item> = Vec::new();
        let mut notes: Vec<String> = Vec::new();

        // Ans: the results feed (dates only) and new assignments
        let ans_day = local(Origin::Ans)[..10].to_owned();
        if let Some(feed) = read(
            &mut runs,
            Origin::Ans,
            "results",
            self.ans.results_feed(None),
            Failure::Ans,
        )
        .await
        {
            items.extend(
                feed.entries
                    .iter()
                    .filter(|f| f.day.as_deref().is_some_and(|d| d >= ans_day.as_str()))
                    .map(item::ans_feed),
            );
        }
        if let Some(list) = self.ans_assignments(&mut runs).await {
            let ids: BTreeSet<u64> = list.iter().map(|a| a.id).collect();
            let new = Seen::new_ids(seen.ans_assignments.as_ref(), &ids);
            fresh_list.extend(
                list.iter()
                    .filter(|a| new.contains(&a.id))
                    .map(|a| item::as_new(item::ans_assignment(a))),
            );
            if given.is_none() {
                seen.ans_assignments = Some(ids);
            }
        }

        // Brightspace: announcements since, new folders
        let bs_since = local(Origin::Brightspace);
        if let Some(list) = read(
            &mut runs,
            Origin::Brightspace,
            "announcements",
            self.bs.announcements(None, Some(&bs_since)),
            Failure::Brightspace,
        )
        .await
        {
            // Brightspace filters by `since` itself; an item it still sends is checked again
            let bs_cut = cut[&Origin::Brightspace];
            items.extend(
                list.iter()
                    .map(item::bs_announcement)
                    .filter(|i| i.at_unix.is_some_and(|t| t >= bs_cut)),
            );
        }
        if let Some(list) = self.bs_assignments(&mut runs).await {
            let ids: BTreeSet<u64> = list.iter().map(|a| a.id).collect();
            let new = Seen::new_ids(seen.bs_folders.as_ref(), &ids);
            fresh_list.extend(
                list.iter()
                    .filter(|a| new.contains(&a.id))
                    .map(|a| item::as_new(item::bs_folder(a))),
            );
            if given.is_none() {
                seen.bs_folders = Some(ids);
            }
        }

        // mijn: official results changed since, news, announcements and messages since
        let mijn_cut = cut[&Origin::Mijn];
        if let Some(results) = read(
            &mut runs,
            Origin::Mijn,
            "official results",
            self.mijn.official_results(None),
            Failure::Mijn,
        )
        .await
        {
            let mut ids = BTreeSet::new();
            for t in results.tests.iter().chain(&results.latest) {
                let it = item::mijn_test(t);
                if it.at_unix.is_some_and(|at| at >= mijn_cut) && ids.insert(t.id.clone()) {
                    items.push(it);
                }
            }
        }
        let mijn_since = local(Origin::Mijn);
        if let Some(news) = read(
            &mut runs,
            Origin::Mijn,
            "news",
            self.mijn.news(None, Some(&mijn_since)),
            Failure::Mijn,
        )
        .await
        {
            items.extend(news.items.iter().map(item::mijn_news));
            notes.extend(news.notes.iter().map(|n| format!("mijn.windesheim: {n}")));
        }

        items.sort_by(|a, b| b.at_unix.cmp(&a.at_unix).then(a.source.cmp(&b.source)));
        items.extend(fresh_list);
        let marked = given.is_none();
        if marked {
            for o in [Origin::Ans, Origin::Brightspace, Origin::Mijn] {
                if runs
                    .iter()
                    .filter(|r| r.source == o)
                    .all(|r| r.failure.is_none())
                {
                    seen.mark(o, now);
                }
            }
        }
        // the markers are a convenience: a failed save only means the next look repeats items
        if marked {
            let _ = seen.save(&self.state_dir);
        }
        Ok(WhatsNew {
            since: cut
                .keys()
                .map(|o| (*o, clock::amsterdam_local(cut[o])))
                .collect(),
            marked,
            gathered: Gathered { items, runs, notes },
        })
    }
}
