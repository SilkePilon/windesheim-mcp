//! What Brightspace answered when the session itself worked (session problems are
//! [`wh_session::SessionError`]).

use wh_session::PageProblem;

/// A Valence answer did not have the shape this crate relies on (spec §7: `SiteChanged`).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("Brightspace's {what} answer has changed: {detail}")]
pub struct ParseError {
    /// Which answer: `enrollments`, `content`, `dropbox folders`, `submissions`, `grades`,
    /// `news`, `calendar`, `whoami`, `xsrf token`.
    pub what: &'static str,
    /// What was missing or unreadable.
    pub detail: String,
}

impl ParseError {
    pub fn new(what: &'static str, detail: impl Into<String>) -> Self {
        Self {
            what,
            detail: detail.into(),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum BsError {
    /// An answer lacked what this crate needs.
    #[error("Brightspace's {what} answer has changed ({detail}; {url})")]
    SiteChanged {
        what: &'static str,
        detail: String,
        /// Without query or fragment.
        url: String,
    },
    #[error("not found on Brightspace: {0}")]
    NotFound(String),
    /// HTTP 403 while the session works (Brightspace checked `whoami`): the student may not see
    /// this, or the course has no such tool.
    #[error("Brightspace does not show the student {0}")]
    Forbidden(String),
    #[error("Brightspace answered HTTP {status} for {url}")]
    Upstream { status: u16, url: String },
    /// The action is not possible (folder closed, file type not accepted, …); nothing was sent.
    #[error("{0}")]
    Refused(String),
    /// A write request was sent, but its effect could not be confirmed.
    #[error("{0}")]
    Unconfirmed(String),
    /// A link (or an answer's address) that is not on Brightspace: it is not followed.
    #[error("Brightspace linked to {0}, which is not an address on Brightspace; not followed")]
    ForeignLink(String),
    #[error("{0}")]
    Io(String),
    /// An argument of the call is not valid; nothing was asked of Brightspace.
    #[error("{0}")]
    Invalid(String),
}

impl wh_http::SiteError for BsError {
    const SITE: &'static str = "Brightspace";
    fn refused(message: String) -> Self {
        Self::Refused(message)
    }
    fn io(message: String) -> Self {
        Self::Io(message)
    }
    fn upstream(status: u16, url: String) -> Self {
        Self::Upstream { status, url }
    }
    fn unconfirmed(message: String) -> Self {
        Self::Unconfirmed(message)
    }
    /// An unconfirmed write, or Brightspace's explicit refusal of the POST (it created nothing).
    fn stands_after_write(&self) -> bool {
        matches!(self, Self::Unconfirmed(_) | Self::Refused(_))
    }
}

impl From<PageProblem> for BsError {
    fn from(p: PageProblem) -> Self {
        match p {
            PageProblem::ForeignLink(link) => BsError::ForeignLink(link),
            PageProblem::NotFound(path) => BsError::NotFound(path),
            PageProblem::Upstream { status, url } => BsError::Upstream { status, url },
        }
    }
}
