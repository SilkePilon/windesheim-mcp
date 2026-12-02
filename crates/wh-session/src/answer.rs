//! What a source client (Ans now; Brightspace and mijn later) returns, and the origin helpers
//! every client needs on a [`Site`]: a site's answer apart from session problems, `?` for that
//! answer inside a `with_session` closure, and "is this page or link on the site itself".

use url::Url;
use wh_auth::sites::same_site;
use wh_http::{Page, safe_url};

use crate::error::SessionError;
use crate::manager::{Renewal, Site, Source};

/// A site's answer once the session worked, and how the session was obtained: after a
/// [`Renewal::SilentAnsRelogin`] the student's Ans session in the browser has ended (tools say
/// so), also when the site's answer is an error.
#[derive(Debug)]
pub struct Answer<T, E> {
    pub result: Result<T, E>,
    pub renewal: Renewal,
}

/// Session problems (outer: login required, lock busy, …) apart from the site's own answer
/// (inner).
pub type Outcome<T, E> = Result<Answer<T, E>, SessionError>;

/// What a closure passed to `with_session` returns: the session error that makes
/// `with_session` re-login (`SignedOut`) or fail, or the site's answer.
pub type Step<T, E> = Result<Result<T, E>, SessionError>;

/// `?` for the inner `Result` of a [`Step`]: return the site's error as the closure's answer.
#[macro_export]
macro_rules! step_try {
    ($e:expr) => {
        match $e {
            Ok(v) => v,
            Err(e) => return Ok(Err(e)),
        }
    };
}

/// What a page check found wrong on the site's side (never a session problem). Each source
/// converts it into its own error type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageProblem {
    /// A link or a page address that is not on the site: not followed.
    ForeignLink(String),
    /// 404: the path.
    NotFound(String),
    /// Any other non-2xx status.
    Upstream { status: u16, url: String },
}

/// Same scheme, host and port.
pub fn same_origin(a: &Url, b: &Url) -> bool {
    a.scheme() == b.scheme() && same_site(a, b)
}

/// The renewal to report for several calls: a silent Ans re-login wins.
pub fn most(a: Renewal, b: Renewal) -> Renewal {
    match (a, b) {
        (Renewal::SilentAnsRelogin, _) | (_, Renewal::SilentAnsRelogin) => {
            Renewal::SilentAnsRelogin
        }
        (Renewal::Silent, _) | (_, Renewal::Silent) => Renewal::Silent,
        _ => Renewal::None,
    }
}

/// `e`, reporting `earlier` too (the renewal of a previous call of the same tool): a silent Ans
/// re-login is never lost because a later step failed.
pub fn after_renewal(e: SessionError, earlier: Renewal) -> SessionError {
    let renewal = most(e.renewal(), earlier);
    if renewal == e.renewal() {
        return e;
    }
    let source = match e {
        SessionError::AfterRenewal { source, .. } => source,
        other => Box::new(other),
    };
    SessionError::AfterRenewal { renewal, source }
}

impl Site {
    /// The site's own origin (`https://ans.app/`, `https://leren.windesheim.nl/`,
    /// `https://mijn.windesheim.nl/`).
    pub fn origin(&self) -> Url {
        let ep = self.endpoints();
        match self.source {
            Source::Ans => ep.ans.clone(),
            Source::Brightspace => ep.brightspace.clone(),
            Source::Mijn => ep
                .mijn
                .redirect_uri
                .join("/")
                .unwrap_or_else(|_| ep.mijn.redirect_uri.clone()),
        }
    }

    /// Whether `url` is on the site (same scheme, host and port).
    pub fn on_origin(&self, url: &Url) -> bool {
        same_origin(url, &self.origin())
    }

    /// `path` (relative, or a link the site gave) on the site. A link to another origin is not
    /// followed.
    pub fn url(&self, path: &str) -> Result<Url, PageProblem> {
        let origin = self.origin();
        match origin.join(path) {
            Ok(url) if same_origin(&url, &origin) => Ok(url),
            _ => Err(PageProblem::ForeignLink(path.to_owned())),
        }
    }

    /// Signed out → `SignedOut` (so `with_session` re-logs in silently); a page that is not on
    /// the site → `ForeignLink`; 2xx → the page; 404 → `NotFound`; else `Upstream`.
    pub fn checked(&self, page: Page) -> Step<Page, PageProblem> {
        if self.signed_out(&page) {
            return Err(SessionError::SignedOut);
        }
        if !self.on_origin(&page.url) {
            return Ok(Err(PageProblem::ForeignLink(safe_url(&page.url))));
        }
        Ok(match page.status {
            200..=299 => Ok(page),
            404 => Err(PageProblem::NotFound(page.url.path().to_owned())),
            status => Err(PageProblem::Upstream {
                status,
                url: safe_url(&page.url),
            }),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_origin_must_match_scheme_host_and_port() {
        let ans: Url = "https://ans.app/".parse().unwrap();
        assert!(same_origin(&"https://ans.app/x".parse().unwrap(), &ans));
        assert!(!same_origin(&"http://ans.app/x".parse().unwrap(), &ans));
        assert!(!same_origin(
            &"https://ans.app.evil.example/".parse().unwrap(),
            &ans
        ));
        assert!(!same_origin(
            &"https://ans.app:8443/".parse().unwrap(),
            &ans
        ));
    }

    #[test]
    fn a_silent_ans_relogin_wins() {
        use Renewal::*;
        assert_eq!(most(None, SilentAnsRelogin), SilentAnsRelogin);
        assert_eq!(most(Silent, None), Silent);
        assert_eq!(most(None, None), None);
        let e = after_renewal(SessionError::LoginRequired, SilentAnsRelogin);
        assert_eq!(e.renewal(), SilentAnsRelogin);
        assert!(matches!(e.root(), SessionError::LoginRequired));
    }
}
