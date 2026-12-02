//! The Ans client. Every request runs under the session lock through
//! [`SessionManager::with_session`] (reads; one silent re-login and retry when Ans ended the
//! session) or [`SessionManager::with_session_once`] (writes; never repeated), so Ans' rotating
//! session cookie is saved after each call.

use std::sync::Arc;
use std::time::Duration;

use url::Url;
use wh_auth::PageDump;
use wh_http::{Page, safe_url};
use wh_session::{
    PageProblem, Renewal, SecretStore, SessionManager, Site, Source, after_renewal, most,
};

use crate::error::{AnsError, ParseError};
use crate::model::{
    Assignment, AssignmentResult, Course, QuestionResult, ResultDetail, ResultPage, ResultState,
    ResultsFeed, Schedule, UploadState,
};
use crate::parse;
use wh_session::download::TRANSFER_IDLE;

/// Ans' id for Windesheim.
pub const UNIVERSITY: u64 = 178;
/// At most this many pages of one assignment list are read.
const MAX_PAGES: usize = 20;

/// Ans' answer once the session worked, and how the session was obtained (see
/// [`wh_session::Answer`]).
pub type Answer<T> = wh_session::Answer<T, AnsError>;

/// Session problems (outer: login required, lock busy, …) apart from Ans' own answer (inner).
pub type Outcome<T> = wh_session::Outcome<T, AnsError>;

/// What a closure passed to `with_session` returns.
pub(crate) type Step<T> = wh_session::Step<T, AnsError>;

/// `?` for the inner `Result` of a [`Step`]: return Ans' error as the closure's answer.
pub(crate) use wh_session::step_try as ans_try;

impl From<PageProblem> for AnsError {
    fn from(p: PageProblem) -> Self {
        match p {
            PageProblem::ForeignLink(link) => AnsError::ForeignLink(link),
            PageProblem::NotFound(path) => AnsError::NotFound(path),
            PageProblem::Upstream { status, url } => AnsError::Upstream { status, url },
        }
    }
}

pub struct AnsClient<S: SecretStore + 'static> {
    manager: Arc<SessionManager<S>>,
    /// The longest wait for the next chunk of a download or upload ([`TRANSFER_IDLE`] unless a
    /// test shortens it).
    pub(crate) transfer_idle: Duration,
}

impl<S: SecretStore + 'static> Clone for AnsClient<S> {
    fn clone(&self) -> Self {
        Self {
            manager: self.manager.clone(),
            transfer_idle: self.transfer_idle,
        }
    }
}

/// GET `url` on the session. A signed-out answer is [`SessionError::SignedOut`] (so
/// `with_session` re-logs in silently); 404 and other non-2xx statuses are Ans' answer.
pub(crate) async fn get_url(site: &Site, url: &Url) -> Step<Page> {
    let page = site.http.get(url).await?;
    checked(site, page)
}

/// [`get_url`] for a path (with query) on Ans.
pub(crate) async fn get(site: &Site, path: &str) -> Step<Page> {
    let url = ans_try!(ans_url(site, path));
    get_url(site, &url).await
}

/// `path` (relative, or a link Ans gave) on Ans. A link to another origin is not followed.
pub(crate) fn ans_url(site: &Site, path: &str) -> Result<Url, AnsError> {
    site.url(path).map_err(AnsError::from)
}

/// Signed out → `SignedOut`; a page that is not on Ans → `ForeignLink`; 2xx → the page; 404 →
/// `NotFound`; else `Upstream`.
pub(crate) fn checked(site: &Site, page: Page) -> Step<Page> {
    Ok(site.checked(page)?.map_err(AnsError::from))
}

impl<S: SecretStore + 'static> AnsClient<S> {
    pub fn new(manager: Arc<SessionManager<S>>) -> Self {
        Self {
            manager,
            transfer_idle: TRANSFER_IDLE,
        }
    }

    pub fn manager(&self) -> &SessionManager<S> {
        &self.manager
    }

    /// The longest wait for the next chunk of a download or upload before it is stopped
    /// (default 60 s).
    pub fn with_transfer_idle(mut self, idle: Duration) -> Self {
        self.transfer_idle = idle;
        self
    }

    /// Run `f` with [`SessionManager::with_session`] (reads).
    pub(crate) async fn read<T, F, Fut>(&self, f: F) -> Outcome<T>
    where
        F: FnMut(Site) -> Fut,
        Fut: Future<Output = Step<T>>,
    {
        let (result, renewal) = self.manager.with_session(Source::Ans, f).await?;
        Ok(Answer { result, renewal })
    }

    /// Run `f` with [`SessionManager::with_session_once`] (writes: never repeated).
    pub(crate) async fn write<T, F, Fut>(&self, f: F) -> Outcome<T>
    where
        F: FnMut(Site) -> Fut,
        Fut: Future<Output = Step<T>>,
    {
        let (result, renewal) = self.manager.with_session_once(Source::Ans, f).await?;
        Ok(Answer { result, renewal })
    }

    /// A parser's result; a [`ParseError`] becomes [`AnsError::SiteChanged`] with the page's
    /// outline saved in the debug dir (spec §7).
    pub(crate) fn parsed<T>(
        &self,
        page: &Page,
        result: Result<T, ParseError>,
    ) -> Result<T, AnsError> {
        result.map_err(|e| self.site_changed(page, e))
    }

    /// [`AnsError::SiteChanged`] for `page`, with its outline saved in the debug dir.
    pub(crate) fn site_changed(&self, page: &Page, e: ParseError) -> AnsError {
        let dump = wh_session::debug::save_dump(
            self.manager.state_dir(),
            &PageDump::capture(page),
            &e.to_string(),
        )
        .ok();
        AnsError::SiteChanged {
            page: e.page,
            detail: e.missing,
            url: safe_url(&page.url),
            dump,
        }
    }

    /// The student's courses of one school year (`year` = the year it starts; default: Ans'
    /// current year).
    pub async fn courses(&self, year: Option<i32>) -> Outcome<Vec<Course>> {
        let path = match year {
            Some(y) => format!("/universities/{UNIVERSITY}/courses?q%5Byear%5D={y}"),
            None => format!("/universities/{UNIVERSITY}/courses"),
        };
        let path = &path;
        self.read(move |site| async move {
            let page = ans_try!(get(&site, path).await?);
            Ok(self.parsed(&page, parse::courses(&page.body)))
        })
        .await
    }

    /// Every assignment of a course (all pages).
    pub async fn assignments(&self, course_id: u64) -> Outcome<Vec<Assignment>> {
        self.read(move |site| async move {
            let mut path = format!("/universities/{UNIVERSITY}/courses/{course_id}/assignments");
            let mut all = Vec::new();
            for _ in 0..MAX_PAGES {
                let page = ans_try!(get(&site, &path).await?);
                let list = ans_try!(self.parsed(&page, parse::assignments(&page.body)));
                all.extend(list.assignments);
                match list.next_page {
                    Some(next) => path = next,
                    None => return Ok(Ok(all)),
                }
            }
            Ok(Err(AnsError::SiteChanged {
                page: "assignments",
                detail: format!("more than {MAX_PAGES} pages, a next-page loop?"),
                url: format!("/universities/{UNIVERSITY}/courses/{course_id}/assignments"),
                dump: None,
            }))
        })
        .await
    }

    /// The assignments of every course of Ans' current school year, or of the course whose id is
    /// `course`, or of the courses whose name contains it (case-insensitive). No matching course
    /// is [`AnsError::NotFound`] with the course names.
    pub async fn find_assignments(&self, course: Option<&str>) -> Outcome<Vec<Assignment>> {
        let mut renewal = Renewal::None;
        let ids: Vec<u64> = match course.map(str::trim) {
            Some(c) if c.parse::<u64>().is_ok() => vec![c.parse().unwrap_or_default()],
            filter => {
                let answer = self.courses(None).await?;
                renewal = most(renewal, answer.renewal);
                let courses = match answer.result {
                    Ok(courses) => courses,
                    Err(e) => {
                        return Ok(Answer {
                            result: Err(e),
                            renewal,
                        });
                    }
                };
                let filter = filter.map(str::to_lowercase);
                let ids: Vec<u64> = courses
                    .iter()
                    .filter(|c| {
                        filter
                            .as_ref()
                            .is_none_or(|f| c.name.to_lowercase().contains(f.as_str()))
                    })
                    .map(|c| c.id)
                    .collect();
                if let Some(f) = filter.filter(|_| ids.is_empty()) {
                    let names: Vec<&str> = courses.iter().map(|c| c.name.as_str()).collect();
                    let e = AnsError::NotFound(format!(
                        "no Ans course matches {f:?}; the courses are: {}",
                        names.join("; ")
                    ));
                    return Ok(Answer {
                        result: Err(e),
                        renewal,
                    });
                }
                ids
            }
        };
        let mut all = Vec::new();
        for id in ids {
            // a failing later course must still report the re-login of an earlier call
            let answer = self
                .assignments(id)
                .await
                .map_err(|e| after_renewal(e, renewal))?;
            renewal = most(renewal, answer.renewal);
            match answer.result {
                Ok(list) => all.extend(list),
                Err(e) => {
                    return Ok(Answer {
                        result: Err(e),
                        renewal,
                    });
                }
            }
        }
        Ok(Answer {
            result: Ok(all),
            renewal,
        })
    }

    /// The results feed: the newest results (`month: None`) or those of an older period
    /// (`month` from [`ResultsFeed::older`], e.g. `2026-11-26`).
    pub async fn results_feed(&self, month: Option<&str>) -> Outcome<ResultsFeed> {
        self.read(move |site| async move {
            let mut url = ans_try!(ans_url(&site, "/my/results"));
            if let Some(month) = month {
                url = ans_try!(ans_url(&site, "/my/results.turbo_stream"));
                url.query_pairs_mut().append_pair("month", month);
            }
            let page = ans_try!(get_url(&site, &url).await?);
            Ok(self.parsed(&page, parse::results_feed(&page.body)))
        })
        .await
    }

    /// The planning of the week around `date` (`2026-12-08`; default: this week).
    pub async fn schedule(&self, date: Option<&str>) -> Outcome<Schedule> {
        self.read(move |site| async move {
            let mut url = ans_try!(ans_url(&site, "/my/schedule"));
            if let Some(date) = date {
                url.query_pairs_mut().append_pair("date", date);
            }
            let page = ans_try!(get_url(&site, &url).await?);
            Ok(self.parsed(&page, parse::schedule(&page.body)))
        })
        .await
    }

    /// An assignment's state, uploads and result. Ans' own routing link decides where to look
    /// (never the tab it opens: a graded assignment opens on its uploads page, spec §3.2): a
    /// result page, or the uploads page and the result its `Resultaat` tab links.
    pub async fn result(&self, assignment_id: u64) -> Outcome<AssignmentResult> {
        self.read(move |site| async move {
            let landing =
                ans_try!(get(&site, &format!("/routing/assignments/{assignment_id}")).await?);
            let path = landing.url.path().to_owned();
            let mut out = AssignmentResult {
                assignment_id,
                title: parse::title(&landing.body).unwrap_or_default(),
                state: ResultState::Unavailable,
                uploads: Vec::new(),
                result: None,
                landing: None,
            };
            let result_page = if path.starts_with("/results/") {
                Some(landing)
            } else if path.ends_with("/uploads") {
                let uploads = ans_try!(self.parsed(&landing, parse::uploads(&landing.body)));
                out.title = uploads.title.clone();
                out.uploads = uploads.uploads;
                out.state = match uploads.state {
                    UploadState::Open => ResultState::Open,
                    UploadState::Submitted => ResultState::Submitted,
                };
                match uploads.result_id {
                    Some(id) => Some(ans_try!(get(&site, &format!("/results/{id}")).await?)),
                    None => None,
                }
            } else {
                out.landing = Some(path);
                None
            };
            if let Some(page) = result_page {
                let result = ans_try!(self.parsed(&page, parse::result(&page.body)));
                if out.title.is_empty() {
                    out.title = result.title.clone();
                }
                let detail = ans_try!(self.detail(&site, result).await?);
                let graded =
                    detail.points.is_some() || detail.questions.iter().any(|q| q.score.is_some());
                out.state = if graded {
                    ResultState::Graded
                } else {
                    ResultState::Submitted
                };
                out.result = Some(detail);
            }
            Ok(Ok(out))
        })
        .await
    }

    /// A result page plus every question's grading view and the result's files. A grading
    /// view that cannot be read (a changed layout, a missing page) leaves that question with the
    /// result page's points and the reason in `detail_unavailable`; session problems still end
    /// the call (a sign-out re-logs in and reads again).
    async fn detail(&self, site: &Site, r: ResultPage) -> Step<ResultDetail> {
        let mut questions = Vec::new();
        for q in r.questions {
            let grading = match get(site, &q.grading_path).await? {
                Ok(page) => self.parsed(&page, parse::grading(&page.body)),
                Err(e) => Err(e),
            };
            let question = match grading {
                Ok(g) => QuestionResult {
                    chosen_level: g.levels.iter().find(|l| l.selected).map(|l| l.name.clone()),
                    comments: g
                        .levels
                        .iter()
                        .flat_map(|l| l.comments.iter().cloned())
                        .chain(g.comments.iter().cloned())
                        .collect(),
                    objectives: g.objectives,
                    levels: g.levels,
                    score: q.score.or(g.score),
                    code: q.code,
                    title: q.title,
                    section: q.section,
                    detail_unavailable: None,
                },
                Err(e) => QuestionResult {
                    chosen_level: None,
                    comments: Vec::new(),
                    objectives: Vec::new(),
                    levels: Vec::new(),
                    score: q.score,
                    code: q.code,
                    title: q.title,
                    section: q.section,
                    detail_unavailable: Some(e.to_string()),
                },
            };
            questions.push(question);
        }
        let files = match &r.files_path {
            Some(path) => {
                let page = ans_try!(get(site, path).await?);
                ans_try!(self.parsed(&page, parse::result_files(&page.body)))
            }
            None => Vec::new(),
        };
        Ok(Ok(ResultDetail {
            result_id: r.result_id,
            submitted_at: r.submitted_at,
            points: r.points,
            total: r.total,
            facts: r.facts,
            notices: r.notices,
            questions,
            files,
        }))
    }
}
