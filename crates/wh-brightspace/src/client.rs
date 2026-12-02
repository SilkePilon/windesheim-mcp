//! The Brightspace client. Every request runs under the session lock through
//! [`SessionManager::with_session`] (reads: one silent re-login and retry when Brightspace ended
//! the session) or [`SessionManager::with_session_once`] (writes: never repeated). A tool's reads
//! run in one closure, so one tool call takes the lock once.
//!
//! Brightspace rarely answers a lost session with 401: an API call then answers 403 with a short
//! text body, the same answer a course without a grades tool gives. A 403 is therefore always
//! checked against `whoami` (also one that says "Not Authorized"): when that works, the 403 is Brightspace's answer ([`BsError::Forbidden`]),
//! else the session is gone ([`SessionError::SignedOut`], so `with_session` re-logs in).

use std::sync::Arc;
use std::time::Duration;

use url::Url;
use wh_http::{Page, clock, safe_url};
use wh_session::{SecretStore, SessionError, SessionManager, Site, Source};

use crate::error::{BsError, ParseError};
use crate::model::{
    Announcement, Assignment, Course, CourseContent, CourseGrades, Event, SubmissionState,
};
use crate::parse::{self, COURSE_OFFERING};
use crate::valence::{
    CalendarEvent, DropboxFolder, EntityDropbox, GradeValue, MyOrgUnitInfo, NewsItem,
    ObjectListPage, PagedResultSet, Toc, WhoAmI,
};

/// Valence product versions this crate was checked against (2026-12-02: the server supports `lp`
/// up to 1.64 and `le` up to 1.100; `le` 1.98 is the first with a folder's submission rule).
pub const LP: &str = "1.57";
pub const LE: &str = "1.98";
/// At most this many pages of one list are read.
const MAX_PAGES: usize = 50;
/// `myEvents` gets the course ids in batches of this size.
const CALENDAR_BATCH: usize = 20;
/// The default calendar range: this many days from today.
const CALENDAR_DAYS: i64 = 28;
/// The longest calendar range one call reads.
const CALENDAR_MAX_DAYS: i64 = 366;
/// The longest wait for an answer or the next chunk of a transfer.
pub(crate) const TRANSFER_IDLE: Duration = Duration::from_secs(60);

/// Brightspace's answer once the session worked, and how the session was obtained.
pub type Answer<T> = wh_session::Answer<T, BsError>;
/// Session problems (outer) apart from Brightspace's own answer (inner).
pub type Outcome<T> = wh_session::Outcome<T, BsError>;
/// What a closure passed to `with_session` returns.
pub(crate) type Step<T> = wh_session::Step<T, BsError>;
/// `?` for the inner `Result` of a [`Step`].
pub(crate) use wh_session::step_try as bs_try;

pub struct BsClient<S: SecretStore + 'static> {
    manager: Arc<SessionManager<S>>,
    pub(crate) transfer_idle: Duration,
    now: fn() -> i64,
}

impl<S: SecretStore + 'static> Clone for BsClient<S> {
    fn clone(&self) -> Self {
        Self {
            manager: self.manager.clone(),
            transfer_idle: self.transfer_idle,
            now: self.now,
        }
    }
}

/// `path` on Brightspace (a link Brightspace gave may be absolute; another origin is refused).
pub(crate) fn bs_url(site: &Site, path: &str) -> Result<Url, BsError> {
    site.url(path).map_err(BsError::from)
}

/// A [`ParseError`] for the answer `page`.
pub(crate) fn changed(page: &Page, e: ParseError) -> BsError {
    BsError::SiteChanged {
        what: e.what,
        detail: e.detail,
        url: safe_url(&page.url),
    }
}

/// GET `path` on the session: signed out → `SignedOut`; 403 → [`forbidden`]; 2xx → the answer;
/// 404 → `NotFound`; else `Upstream`.
pub(crate) async fn get_page(site: &Site, path: &str) -> Step<Page> {
    let url = bs_try!(bs_url(site, path));
    let page = site.http.get(&url).await?;
    if page.status == 403 && site.on_origin(&page.url) {
        return forbidden(site, page).await;
    }
    Ok(site.checked(page)?.map_err(BsError::from))
}

/// A 403 is Brightspace's answer when `whoami` still works (one request; the body alone proves
/// nothing: "Not Authorized" may also come with a lost session); else the session is gone.
pub(crate) async fn forbidden<T>(site: &Site, page: Page) -> Step<T> {
    let what = || BsError::Forbidden(format!("{} (HTTP 403)", page.url.path()));
    let url = bs_try!(bs_url(site, &format!("/d2l/api/lp/{LP}/users/whoami")));
    let me = site.http.get(&url).await?;
    let works = me.status == 200
        && site.on_origin(&me.url)
        && parse::json::<WhoAmI>("whoami", &me.body).is_ok();
    if works {
        Ok(Err(what()))
    } else if matches!(me.status, 401 | 403) || site.signed_out(&me) || me.status < 300 {
        // the session is gone (or `whoami` answered something else than the user)
        Err(SessionError::SignedOut)
    } else {
        // 5xx, 429, 404…: Brightspace is in trouble, which says nothing about the session
        Ok(Err(BsError::Upstream {
            status: me.status,
            url: safe_url(&me.url),
        }))
    }
}

/// GET `path` and read it as `T`.
pub(crate) async fn get_json<T: serde::de::DeserializeOwned>(
    site: &Site,
    path: &str,
    what: &'static str,
) -> Step<T> {
    let page = bs_try!(get_page(site, path).await?);
    Ok(parse::json(what, &page.body).map_err(|e| changed(&page, e)))
}

/// Every page of a `PagedResultSet` (`bookmark=` from the previous page).
async fn paged<T: serde::de::DeserializeOwned>(
    site: &Site,
    path: &str,
    what: &'static str,
) -> Step<Vec<T>> {
    let base = bs_try!(bs_url(site, path));
    let mut all = Vec::new();
    let mut bookmark: Option<String> = None;
    for _ in 0..MAX_PAGES {
        let mut url = base.clone();
        if let Some(b) = &bookmark {
            url.query_pairs_mut().append_pair("bookmark", b);
        }
        let page: PagedResultSet<T> =
            bs_try!(get_json(site, &url[url::Position::BeforePath..], what).await?);
        all.extend(page.items);
        if !page.paging_info.has_more_items {
            return Ok(Ok(all));
        }
        match page.paging_info.bookmark.filter(|b| !b.is_empty()) {
            Some(b) if Some(&b) != bookmark.as_ref() => bookmark = Some(b),
            _ => {
                return Ok(Err(BsError::SiteChanged {
                    what,
                    detail: "more items without a new bookmark".into(),
                    url: safe_url(&base),
                }));
            }
        }
    }
    Ok(Err(BsError::SiteChanged {
        what,
        detail: format!("more than {MAX_PAGES} pages"),
        url: safe_url(&base),
    }))
}

/// Every page of an `ObjectListPage` (`Next` must be on Brightspace).
async fn object_pages<T: serde::de::DeserializeOwned>(
    site: &Site,
    path: &str,
    what: &'static str,
) -> Step<Vec<T>> {
    let mut all = Vec::new();
    let mut next = path.to_owned();
    for _ in 0..MAX_PAGES {
        let page: ObjectListPage<T> = bs_try!(get_json(site, &next, what).await?);
        all.extend(page.objects);
        match page.next.filter(|n| !n.is_empty()) {
            None => return Ok(Ok(all)),
            Some(n) => next = n,
        }
    }
    Ok(Err(BsError::SiteChanged {
        what,
        detail: format!("more than {MAX_PAGES} pages"),
        url: path.split('?').next().unwrap_or_default().to_owned(),
    }))
}

/// The student's course offerings (all of them, active or not).
pub(crate) async fn enrolled(site: &Site) -> Step<Vec<Course>> {
    let path =
        format!("/d2l/api/lp/{LP}/enrollments/myenrollments/?orgUnitTypeId={COURSE_OFFERING}");
    let items: Vec<MyOrgUnitInfo> = bs_try!(paged(site, &path, "enrollments").await?);
    Ok(Ok(parse::courses(items)))
}

/// The courses `course` names: its id, or the courses whose name or code contains it (ignoring
/// case); `None`: every active course the student can open.
pub fn pick(courses: Vec<Course>, course: Option<&str>) -> Result<Vec<Course>, BsError> {
    let names = |cs: &[Course]| {
        cs.iter()
            .map(|c| format!("{:?} (id {})", c.name, c.id))
            .collect::<Vec<_>>()
            .join("; ")
    };
    let Some(wanted) = course.map(str::trim).filter(|c| !c.is_empty()) else {
        return Ok(courses
            .into_iter()
            .filter(|c| c.active && c.can_access)
            .collect());
    };
    // an all-digit argument is an id when one matches, else part of a name or code ("2026")
    let by_id: Vec<Course> = match wanted.parse::<u64>() {
        Ok(id) => courses.iter().filter(|c| c.id == id).cloned().collect(),
        Err(_) => Vec::new(),
    };
    let found: Vec<Course> = if by_id.is_empty() {
        let w = wanted.to_lowercase();
        courses
            .iter()
            .filter(|c| {
                c.name.to_lowercase().contains(&w)
                    || c.code
                        .as_deref()
                        .is_some_and(|k| k.to_lowercase().contains(&w))
            })
            .cloned()
            .collect()
    } else {
        by_id
    };
    if found.is_empty() {
        return Err(BsError::NotFound(format!(
            "no Brightspace course matches {wanted:?}; the courses are: {}",
            names(&courses)
        )));
    }
    Ok(found)
}

/// Exactly one course.
pub(crate) fn one(courses: Vec<Course>, course: &str) -> Result<Course, BsError> {
    let mut found = pick(courses, Some(course))?;
    if found.len() > 1 {
        let names: Vec<String> = found
            .iter()
            .map(|c| format!("{:?} (id {})", c.name, c.id))
            .collect();
        return Err(BsError::NotFound(format!(
            "{course:?} matches several Brightspace courses: {}; name one by its id",
            names.join("; ")
        )));
    }
    Ok(found.remove(0))
}

/// The folder list of a course; hidden folders are left out.
pub(crate) async fn folders(site: &Site, course: u64) -> Step<Vec<DropboxFolder>> {
    let path = format!("/d2l/api/le/{LE}/{course}/dropbox/folders/");
    let all: Vec<DropboxFolder> = bs_try!(get_json(site, &path, "dropbox folders").await?);
    Ok(Ok(all.into_iter().filter(|f| !f.is_hidden).collect()))
}

/// The student's own entry in a folder.
pub(crate) async fn mine(site: &Site, course: u64, folder: u64) -> Step<Vec<EntityDropbox>> {
    let path =
        format!("/d2l/api/le/{LE}/{course}/dropbox/folders/{folder}/submissions/mysubmissions/");
    get_json(site, &path, "submissions").await
}

impl<S: SecretStore + 'static> BsClient<S> {
    pub fn new(manager: Arc<SessionManager<S>>) -> Self {
        Self {
            manager,
            transfer_idle: TRANSFER_IDLE,
            now: clock::unix_now,
        }
    }

    pub fn manager(&self) -> &SessionManager<S> {
        &self.manager
    }

    /// The longest wait for an answer or the next chunk of a download or submission (default
    /// 60 s).
    pub fn with_transfer_idle(mut self, idle: Duration) -> Self {
        self.transfer_idle = idle;
        self
    }

    /// The clock (Unix seconds) for phases, late flags and the default calendar range; tests
    /// fix it.
    pub fn with_clock(mut self, now: fn() -> i64) -> Self {
        self.now = now;
        self
    }

    pub(crate) fn now(&self) -> i64 {
        (self.now)()
    }

    /// Run `f` with [`SessionManager::with_session`] (reads).
    pub(crate) async fn read<T, F, Fut>(&self, f: F) -> Outcome<T>
    where
        F: FnMut(Site) -> Fut,
        Fut: Future<Output = Step<T>>,
    {
        let (result, renewal) = self.manager.with_session(Source::Brightspace, f).await?;
        Ok(wh_session::Answer { result, renewal })
    }

    /// Run `f` with [`SessionManager::with_session_once`] (writes: never repeated).
    pub(crate) async fn write<T, F, Fut>(&self, f: F) -> Outcome<T>
    where
        F: FnMut(Site) -> Fut,
        Fut: Future<Output = Step<T>>,
    {
        let (result, renewal) = self
            .manager
            .with_session_once(Source::Brightspace, f)
            .await?;
        Ok(wh_session::Answer { result, renewal })
    }

    /// The student's course offerings: the active ones they can open, or (`all`) every one.
    pub async fn courses(&self, all: bool) -> Outcome<Vec<Course>> {
        self.read(move |site| async move {
            let courses = bs_try!(enrolled(&site).await?);
            Ok(Ok(if all {
                courses
            } else {
                bs_try!(pick(courses, None))
            }))
        })
        .await
    }

    /// The content tree of one course, or (`path`: a module id, a title, or titles separated by
    /// ` > `) of one module in it.
    pub async fn content(&self, course: &str, path: Option<&str>) -> Outcome<CourseContent> {
        self.read(move |site| async move {
            let c = bs_try!(one(bs_try!(enrolled(&site).await?), course));
            let toc: Toc = bs_try!(
                get_json(
                    &site,
                    &format!("/d2l/api/le/{LE}/{}/content/toc", c.id),
                    "content"
                )
                .await?
            );
            let modules = parse::content(c.id, toc, &site.origin());
            let out = match path.map(str::trim).filter(|p| !p.is_empty()) {
                None => CourseContent {
                    course_id: c.id,
                    course: c.name,
                    path: Vec::new(),
                    modules,
                    topics: Vec::new(),
                },
                Some(p) => {
                    let (path, m) = bs_try!(parse::select(&modules, p).map_err(BsError::NotFound));
                    CourseContent {
                        course_id: c.id,
                        course: c.name,
                        path,
                        modules: m.modules,
                        topics: m.topics,
                    }
                }
            };
            Ok(Ok(out))
        })
        .await
    }

    /// The dropbox folders of one course (or of every active course), each with the student's
    /// submissions and feedback.
    pub async fn assignments(&self, course: Option<&str>) -> Outcome<Vec<Assignment>> {
        let now = self.now();
        self.read(move |site| async move {
            let courses = bs_try!(pick(bs_try!(enrolled(&site).await?), course));
            let mut out = Vec::new();
            for c in courses {
                for folder in bs_try!(folders(&site, c.id).await?) {
                    let (entry, note) = match mine(&site, c.id, folder.id).await? {
                        Ok(entry) => (entry, None),
                        Err(e @ (BsError::Forbidden(_) | BsError::NotFound(_))) => (
                            Vec::new(),
                            Some(format!("own submissions not readable: {e}")),
                        ),
                        Err(e) => return Ok(Err(e)),
                    };
                    let mut a =
                        parse::assignment(c.id, &c.name, folder, entry, now, &site.origin());
                    if note.is_some() {
                        a.state = SubmissionState::Unknown;
                        a.note = note;
                    }
                    out.push(a);
                }
            }
            Ok(Ok(out))
        })
        .await
    }

    /// The student's grades per course. A course that shows no grades (HTTP 403 or 404 while
    /// the session works) is `available: false`, not an error.
    pub async fn grades(&self, course: Option<&str>) -> Outcome<Vec<CourseGrades>> {
        self.read(move |site| async move {
            let courses = bs_try!(pick(bs_try!(enrolled(&site).await?), course));
            let mut out = Vec::new();
            for c in courses {
                let path = format!("/d2l/api/le/{LE}/{}/grades/values/myGradeValues/", c.id);
                let values: Result<Vec<GradeValue>, BsError> =
                    get_json(&site, &path, "grades").await?;
                let (available, grades) = match values {
                    Ok(v) => (true, parse::grades(v)),
                    Err(BsError::Forbidden(_) | BsError::NotFound(_)) => (false, Vec::new()),
                    Err(e) => return Ok(Err(e)),
                };
                out.push(CourseGrades {
                    course_id: c.id,
                    course: c.name,
                    available,
                    grades,
                });
            }
            Ok(Ok(out))
        })
        .await
    }

    /// Announcements of one course (or every active course), newest first; `since`: a local
    /// date (`2026-11-01`) or time.
    pub async fn announcements(
        &self,
        course: Option<&str>,
        since: Option<&str>,
    ) -> Outcome<Vec<Announcement>> {
        let since = match since.map(str::trim).filter(|s| !s.is_empty()) {
            None => None,
            Some(s) => match clock::unix_from_local(s) {
                Some(t) => Some(clock::utc_text(t)),
                None => {
                    return Ok(invalid(format!(
                        "`since` {s:?} is not a date like 2026-11-01"
                    )));
                }
            },
        };
        let since = &since;
        self.read(move |site| async move {
            let courses = bs_try!(pick(bs_try!(enrolled(&site).await?), course));
            let mut out = Vec::new();
            for c in courses {
                let mut url = bs_try!(bs_url(&site, &format!("/d2l/api/le/{LE}/{}/news/", c.id)));
                if let Some(s) = since {
                    url.query_pairs_mut().append_pair("since", s);
                }
                let items: Vec<NewsItem> =
                    bs_try!(get_json(&site, &url[url::Position::BeforePath..], "news").await?);
                out.extend(
                    items
                        .into_iter()
                        .filter(|n| !n.is_hidden)
                        .map(|n| parse::announcement(c.id, &c.name, n)),
                );
            }
            out.sort_by(|a, b| b.published_at.cmp(&a.published_at));
            Ok(Ok(out))
        })
        .await
    }

    /// Calendar events of the student's active courses between two local dates (default: today
    /// and the next 28 days; `to` is inclusive), sorted by start.
    pub async fn calendar(&self, from: Option<&str>, to: Option<&str>) -> Outcome<Vec<Event>> {
        let today = clock::amsterdam_local(self.now());
        let day = |s: Option<&str>, name: &str| -> Result<Option<i64>, BsError> {
            match s.map(str::trim).filter(|s| !s.is_empty()) {
                None => Ok(None),
                Some(s) => day_number(s).map(Some).ok_or_else(|| {
                    BsError::Invalid(format!("`{name}` {s:?} is not a date like 2026-12-02"))
                }),
            }
        };
        // whole local days; the range ends at the local midnight after the last day, so a day
        // of 23 or 25 hours (DST) is still read completely
        let first = match day(from, "from") {
            Ok(d) => d.unwrap_or_else(|| day_number(&today[..10]).unwrap_or_default()),
            Err(e) => return Ok(failed(e)),
        };
        let last = match day(to, "to") {
            Ok(Some(d)) => d,
            Ok(None) => first + CALENDAR_DAYS - 1,
            Err(e) => return Ok(failed(e)),
        };
        if last < first {
            return Ok(invalid("`to` is before `from`".into()));
        }
        if last - first + 1 > CALENDAR_MAX_DAYS {
            return Ok(invalid(format!(
                "at most {CALENDAR_MAX_DAYS} days per call"
            )));
        }
        let (Some(start), Some(end)) = (local_midnight(first), local_midnight(last + 1)) else {
            return Ok(invalid("the date range is out of range".into()));
        };
        let (start, end) = (clock::utc_text(start), clock::utc_text(end));
        let (start, end) = (&start, &end);
        self.read(move |site| async move {
            let courses = bs_try!(pick(bs_try!(enrolled(&site).await?), None));
            let mut out = Vec::new();
            for batch in courses.chunks(CALENDAR_BATCH) {
                let ids: Vec<String> = batch.iter().map(|c| c.id.to_string()).collect();
                let mut url = bs_try!(bs_url(
                    &site,
                    &format!("/d2l/api/le/{LE}/calendar/events/myEvents/")
                ));
                url.query_pairs_mut()
                    .append_pair("startDateTime", start)
                    .append_pair("endDateTime", end)
                    .append_pair("orgUnitIdsCSV", &ids.join(","));
                let events: Vec<CalendarEvent> = bs_try!(
                    object_pages(&site, &url[url::Position::BeforePath..], "calendar").await?
                );
                out.extend(events.into_iter().map(parse::event));
            }
            out.sort_by(|a, b| a.starts_at.cmp(&b.starts_at).then(a.id.cmp(&b.id)));
            out.dedup_by_key(|e| e.id);
            Ok(Ok(out))
        })
        .await
    }
}

/// The day number (days since 1970-01-01) of `YYYY-MM-DD`.
fn day_number(s: &str) -> Option<i64> {
    if s.len() != 10 {
        return None;
    }
    clock::unix_from_local(s)?;
    let (y, m, d) = (s.get(..4)?, s.get(5..7)?, s.get(8..)?);
    Some(clock::days_from_civil(
        y.parse().ok()?,
        m.parse().ok()?,
        d.parse().ok()?,
    ))
}

/// Unix time of local midnight at the start of day number `days`.
fn local_midnight(days: i64) -> Option<i64> {
    let (y, m, d) = clock::civil(days);
    clock::unix_from_local(&format!("{y:04}-{m:02}-{d:02}"))
}

/// An answer that is an invalid argument (nothing was asked of Brightspace).
fn invalid<T>(why: String) -> Answer<T> {
    failed(BsError::Invalid(why))
}

/// Brightspace's answer `e` without a session step.
pub(crate) fn failed<T>(e: BsError) -> Answer<T> {
    wh_session::Answer {
        result: Err(e),
        renewal: wh_session::Renewal::None,
    }
}
