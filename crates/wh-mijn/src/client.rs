//! The mijn.windesheim client. Every public read runs in one
//! [`SessionManager::with_session`] closure (one session lock per tool call): the session
//! manager hands over a valid Entra token (refreshing it silently when needed), and an HTTP 401
//! from the API is [`SessionError::SignedOut`], so `with_session` renews the token once and
//! retries.

use std::sync::{Arc, Mutex};

use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use wh_http::{HttpError, clock};
use wh_session::{SecretStore, SessionError, SessionManager, Site, Source};

use crate::error::MijnError;
use crate::graphql::{
    self, APP_VERSION, AnnouncementsData, CourseResultsData, LatestTestResultsData, MeData,
    MessagesData, NewsData, ProgressData, ScheduleData, TestResultsData,
};
use crate::model::{Me, News, NewsItem, NewsKind, OfficialResults, Schedule, Study};
use crate::parse;

/// The default timetable range: this many days from `from`.
const SCHEDULE_DAYS: i64 = 7;
/// The longest timetable range one call reads.
const SCHEDULE_MAX_DAYS: i64 = 92;
/// News items asked for (the API returns the newest).
const NEWS_ITEMS: i64 = 20;
/// Announcements per page, and at most this many pages.
const ANNOUNCEMENT_PAGE: i64 = 20;
const ANNOUNCEMENT_PAGES: usize = 5;

/// mijn.windesheim's answer once the session worked, and how the session was obtained.
pub type Answer<T> = wh_session::Answer<T, MijnError>;
/// Session problems (outer) apart from mijn.windesheim's own answer (inner).
pub type Outcome<T> = wh_session::Outcome<T, MijnError>;
/// What a closure passed to `with_session` returns.
pub(crate) type Step<T> = wh_session::Step<T, MijnError>;
/// `?` for the inner `Result` of a [`Step`].
pub(crate) use wh_session::step_try as mijn_try;

pub struct MijnClient<S: SecretStore + 'static> {
    manager: Arc<SessionManager<S>>,
    now: fn() -> i64,
    /// The student's `windesheimId` once `me` named it (it does not change).
    id: Arc<Mutex<Option<String>>>,
}

impl<S: SecretStore + 'static> Clone for MijnClient<S> {
    fn clone(&self) -> Self {
        Self {
            manager: self.manager.clone(),
            now: self.now,
            id: self.id.clone(),
        }
    }
}

/// POST one GraphQL query with the session's token: 401 → `SignedOut`; the answer's `data` as
/// `T`, or mijn.windesheim's error.
pub(crate) async fn query<T: DeserializeOwned>(
    site: &Site,
    what: &'static str,
    document: &str,
    variables: Value,
) -> Step<T> {
    let token = site
        .mijn_token
        .as_ref()
        .map(|t| t.access_token.clone())
        .ok_or(SessionError::SignedOut)?;
    let ep = site.endpoints();
    let origin = ep
        .mijn
        .origin
        .clone()
        .unwrap_or_else(|| "https://mijn.windesheim.nl".into());
    let response = site
        .http
        .client()
        .post(ep.mijn_api.clone())
        .bearer_auth(token)
        .header("X-App-Version", APP_VERSION)
        .header("Origin", origin)
        .json(&json!({ "query": document, "variables": variables }))
        .send()
        .await
        .map_err(HttpError::from)?;
    let status = response.status().as_u16();
    if status == 401 {
        return Err(SessionError::SignedOut);
    }
    let body = response.text().await.map_err(HttpError::from)?;
    if !(200..300).contains(&status) {
        // a GraphQL error may come with another status; anything else is the API's trouble
        return Ok(Err(match graphql::decode::<Value>(what, &body) {
            Err(e @ (MijnError::NotAuthorized { .. } | MijnError::Graphql { .. })) => e,
            Err(e @ MijnError::Outdated(_)) => e,
            // a refused query (e.g. a validation error, often HTTP 400)
            Err(e @ MijnError::SiteChanged { .. }) if graphql::has_errors(&body) => e,
            _ => MijnError::Upstream { status, what },
        }));
    }
    Ok(graphql::decode(what, &body))
}

/// A local date argument (`2026-12-02`) as a day number.
fn day(s: Option<&str>, name: &str) -> Result<Option<i64>, MijnError> {
    match s.map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok(None),
        Some(s) => clock::day_number(s).map(Some).ok_or_else(|| {
            MijnError::Invalid(format!("`{name}` {s:?} is not a date like 2026-12-02"))
        }),
    }
}

/// `since` (a local date or time) as local text to compare with `published_at`.
fn since_text(since: Option<&str>) -> Result<Option<String>, MijnError> {
    match since.map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok(None),
        Some(s) => clock::unix_from_local(s)
            .map(|t| Some(clock::amsterdam_local(t)))
            .ok_or_else(|| {
                MijnError::Invalid(format!("`since` {s:?} is not a date like 2026-11-01"))
            }),
    }
}

/// mijn.windesheim's answer `e` without a session step.
fn failed<T>(e: MijnError) -> Answer<T> {
    wh_session::Answer {
        result: Err(e),
        renewal: wh_session::Renewal::None,
    }
}

impl<S: SecretStore + 'static> MijnClient<S> {
    pub fn new(manager: Arc<SessionManager<S>>) -> Self {
        Self {
            manager,
            now: clock::unix_now,
            id: Arc::default(),
        }
    }

    pub fn manager(&self) -> &SessionManager<S> {
        &self.manager
    }

    /// The clock (Unix seconds) for the default timetable range; tests fix it.
    pub fn with_clock(mut self, now: fn() -> i64) -> Self {
        self.now = now;
        self
    }

    async fn read<T, F, Fut>(&self, f: F) -> Outcome<T>
    where
        F: FnMut(Site) -> Fut,
        Fut: Future<Output = Step<T>>,
    {
        let (result, renewal) = self.manager.with_session(Source::Mijn, f).await?;
        Ok(wh_session::Answer { result, renewal })
    }

    /// The student's `windesheimId`: remembered, else from `me`.
    async fn windesheim_id(&self, site: &Site) -> Step<String> {
        if let Some(id) = self.id.lock().ok().and_then(|g| g.clone()) {
            return Ok(Ok(id));
        }
        let me: MeData = mijn_try!(query(site, "me", graphql::ME, json!({})).await?);
        let id = me.me.profile.windesheim_id;
        if let Ok(mut g) = self.id.lock() {
            *g = Some(id.clone());
        }
        Ok(Ok(id))
    }

    /// The student as `me` names them.
    pub async fn me(&self) -> Outcome<Me> {
        self.read(move |site| async move {
            let me: MeData = mijn_try!(query(&site, "me", graphql::ME, json!({})).await?);
            Ok(Ok(Me {
                windesheim_id: me.me.profile.windesheim_id,
                display_name: me.me.profile.display_name,
            }))
        })
        .await
    }

    /// The timetable from `from` to `to` (local dates, inclusive; default: today and the next 6
    /// days; at most 92 days), every kind of entry (`sources: All`), by start time.
    pub async fn schedule(&self, from: Option<&str>, to: Option<&str>) -> Outcome<Schedule> {
        let today = clock::amsterdam_local((self.now)());
        let first = match day(from, "from") {
            Ok(d) => d.unwrap_or_else(|| clock::day_number(&today[..10]).unwrap_or_default()),
            Err(e) => return Ok(failed(e)),
        };
        let last = match day(to, "to") {
            Ok(Some(d)) => d,
            Ok(None) => first + SCHEDULE_DAYS - 1,
            Err(e) => return Ok(failed(e)),
        };
        if last < first {
            return Ok(failed(MijnError::Invalid("`to` is before `from`".into())));
        }
        if last - first + 1 > SCHEDULE_MAX_DAYS {
            return Ok(failed(MijnError::Invalid(format!(
                "at most {SCHEDULE_MAX_DAYS} days per call"
            ))));
        }
        let (Some(start), Some(end)) = (
            clock::local_midnight(first),
            clock::local_midnight(last + 1),
        ) else {
            return Ok(failed(MijnError::Invalid(
                "the date range is out of range".into(),
            )));
        };
        let date = |d: i64| {
            let (y, m, dd) = clock::civil(d);
            format!("{y:04}-{m:02}-{dd:02}")
        };
        let (from_day, to_day) = (date(first), date(last));
        let variables = json!({
            "from": clock::utc_text(start),
            "to": clock::utc_text(end),
            "sources": "All",
        });
        let variables = &variables;
        let (from_day, to_day) = (&from_day, &to_day);
        self.read(move |site| async move {
            let data: ScheduleData =
                mijn_try!(query(&site, "schedule", graphql::SCHEDULE, variables.clone()).await?);
            let mut activities = Vec::new();
            let mut unknown_kinds = Vec::new();
            for a in data.schedule {
                let kind = a.typename.clone();
                match mijn_try!(parse::activity(a)) {
                    Some(a) => activities.push(a),
                    None if !unknown_kinds.contains(&kind) => unknown_kinds.push(kind),
                    None => {}
                }
            }
            activities.sort_by(|a, b| a.starts_at.cmp(&b.starts_at).then(a.id.cmp(&b.id)));
            Ok(Ok(Schedule {
                from: from_day.clone(),
                to: to_day.clone(),
                activities,
                unknown_kinds,
            }))
        })
        .await
    }

    /// Progress (ECTS) per study.
    pub async fn study_progress(&self) -> Outcome<Vec<Study>> {
        self.read(move |site| async move {
            let id = mijn_try!(self.windesheim_id(&site).await?);
            Ok(studies(&site, &id)
                .await?
                .map(|s| s.into_iter().map(parse::study).collect()))
        })
        .await
    }

    /// Official results (Osiris): course results per study, the test results of each course, and
    /// the latest test results; `course`: only the courses whose code or name contains it.
    pub async fn official_results(&self, course: Option<&str>) -> Outcome<OfficialResults> {
        let wanted = course
            .map(str::trim)
            .filter(|c| !c.is_empty())
            .map(str::to_lowercase);
        let wanted = &wanted;
        self.read(move |site| async move {
            let id = mijn_try!(self.windesheim_id(&site).await?);
            let mut out = OfficialResults {
                courses: Vec::new(),
                tests: Vec::new(),
                latest: Vec::new(),
            };
            let matches = |code: &str, name: &str| {
                wanted.as_ref().is_none_or(|w| {
                    code.to_lowercase().contains(w.as_str())
                        || name.to_lowercase().contains(w.as_str())
                })
            };
            let mut seen = Vec::new();
            for study in mijn_try!(studies(&site, &id).await?) {
                let vars = json!({ "id": id, "isat": study.isat_code });
                let data: CourseResultsData =
                    mijn_try!(query(&site, "course results", graphql::COURSE_RESULTS, vars).await?);
                for c in data.course_results {
                    seen.push(format!("{} ({})", c.course_name, c.id));
                    if !matches(&c.id, &c.course_name) {
                        continue;
                    }
                    let vars = json!({ "id": id, "isat": study.isat_code, "course": c.id });
                    let tests: TestResultsData =
                        mijn_try!(query(&site, "test results", graphql::TEST_RESULTS, vars).await?);
                    for t in tests.test_results {
                        out.tests.push(mijn_try!(parse::test_result(t)));
                    }
                    out.courses.push(parse::course_result(c, &study.isat_code));
                }
            }
            if let (Some(w), true) = (wanted, out.courses.is_empty()) {
                return Ok(Err(MijnError::NotFound(format!(
                    "no course on mijn.windesheim matches {w:?}; the courses are: {}",
                    seen.join("; ")
                ))));
            }
            let latest: LatestTestResultsData = mijn_try!(
                query(
                    &site,
                    "latest test results",
                    graphql::LATEST_TEST_RESULTS,
                    json!({})
                )
                .await?
            );
            let latest: Vec<_> = mijn_try!(
                latest
                    .latest_test_results
                    .into_iter()
                    .map(parse::test_result)
                    .collect::<Result<Vec<_>, _>>()
            );
            out.latest = latest
                .into_iter()
                .filter(|t| {
                    matches(
                        t.course_code.as_deref().unwrap_or_default(),
                        t.course.as_deref().unwrap_or_default(),
                    )
                })
                .collect();
            Ok(Ok(out))
        })
        .await
    }

    /// News, announcements and personal messages (or one `kind`), newest first; `since`: only
    /// those published since this local date or time.
    pub async fn news(&self, kind: Option<NewsKind>, since: Option<&str>) -> Outcome<News> {
        match kind {
            Some(k) => self.news_of(&[k], since).await,
            None => {
                self.news_of(
                    &[NewsKind::News, NewsKind::Announcement, NewsKind::Message],
                    since,
                )
                .await
            }
        }
    }

    /// The items of the `kinds` asked for (only their queries are sent), newest first; `since`:
    /// only those published since this local date or time. The API gives the newest
    /// [`NEWS_ITEMS`] news items and this client reads at most [`ANNOUNCEMENT_PAGES`] pages of
    /// announcements: `notes` says when that may have cut the list; a message without an id is
    /// left out with a note.
    pub async fn news_of(&self, kinds: &[NewsKind], since: Option<&str>) -> Outcome<News> {
        let since = match since_text(since) {
            Ok(s) => s,
            Err(e) => return Ok(failed(e)),
        };
        let since = &since;
        let want = move |k: NewsKind| kinds.contains(&k);
        self.read(move |site| async move {
            let mut out: Vec<NewsItem> = Vec::new();
            let mut notes: Vec<String> = Vec::new();
            // every item of `items` is at or after `since`: older ones may have been cut
            let all_after = |items: &[NewsItem]| {
                since.as_ref().is_some_and(|s| {
                    items
                        .iter()
                        .all(|i| i.published_at.as_ref().is_some_and(|p| p >= s))
                })
            };
            if want(NewsKind::News) {
                let data: NewsData = mijn_try!(
                    query(&site, "news", graphql::NEWS, json!({ "n": NEWS_ITEMS })).await?
                );
                let items: Vec<NewsItem> = mijn_try!(
                    data.news
                        .into_iter()
                        .map(parse::news)
                        .collect::<Result<Vec<_>, _>>()
                );
                if items.len() as i64 >= NEWS_ITEMS && all_after(&items) {
                    notes.push(format!(
                        "only the newest {NEWS_ITEMS} news items were read; there may be more \
                         since the date asked for"
                    ));
                }
                out.extend(items);
            }
            if want(NewsKind::Announcement) {
                let mut after: Option<String> = None;
                let mut more = false;
                for _ in 0..ANNOUNCEMENT_PAGES {
                    let vars = json!({ "first": ANNOUNCEMENT_PAGE, "after": after });
                    let data: AnnouncementsData = mijn_try!(
                        query(&site, "announcements", graphql::ANNOUNCEMENTS, vars).await?
                    );
                    let Some(page) = data.announcements else {
                        break;
                    };
                    let items: Vec<NewsItem> = mijn_try!(
                        page.items
                            .unwrap_or_default()
                            .into_iter()
                            .flatten()
                            .map(parse::announcement)
                            .collect::<Result<Vec<_>, _>>()
                    );
                    // newest first: a page older than `since` ends the reading
                    let older = since.as_ref().is_some_and(|s| {
                        items
                            .iter()
                            .filter_map(|i| i.published_at.as_ref())
                            .all(|p| p < s)
                    });
                    out.extend(items);
                    more = false;
                    match page
                        .page_info
                        .end_cursor
                        .filter(|_| page.page_info.has_next_page)
                    {
                        Some(c) if !older && Some(&c) != after.as_ref() => {
                            after = Some(c);
                            more = true;
                        }
                        _ => break,
                    }
                }
                if more {
                    notes.push(format!(
                        "only the first {} announcements were read; older ones were left out",
                        ANNOUNCEMENT_PAGE * ANNOUNCEMENT_PAGES as i64
                    ));
                }
            }
            if want(NewsKind::Message) {
                let id = mijn_try!(self.windesheim_id(&site).await?);
                let data: MessagesData = mijn_try!(
                    query(
                        &site,
                        "messages",
                        graphql::USER_MESSAGES,
                        json!({ "id": id })
                    )
                    .await?
                );
                let mut without_id = 0;
                for m in data.user_messages {
                    match mijn_try!(parse::message(m)) {
                        Some(m) => out.push(m),
                        None => without_id += 1,
                    }
                }
                if without_id > 0 {
                    notes.push(format!(
                        "{without_id} personal message(s) without an id were left out"
                    ));
                }
            }
            if let Some(s) = since {
                out.retain(|i| i.published_at.as_ref().is_some_and(|p| p >= s));
            }
            parse::newest_first(&mut out);
            Ok(Ok(News { items: out, notes }))
        })
        .await
    }
}

/// The student's studies (`studyProgressWOS`).
async fn studies(site: &Site, id: &str) -> Step<Vec<graphql::WireStudy>> {
    let data: ProgressData = mijn_try!(
        query(
            site,
            "study progress",
            graphql::STUDY_PROGRESS,
            json!({ "id": id })
        )
        .await?
    );
    Ok(Ok(data.study_progress_wos))
}
