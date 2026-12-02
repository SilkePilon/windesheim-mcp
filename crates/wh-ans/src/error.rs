//! Parser errors: a page that lacks what a parser needs is reported, never guessed around.

/// A page did not have the structure a parser needs (spec §7: `SiteChanged`).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("the Ans {page} page has changed: {missing}")]
pub struct ParseError {
    /// Which page: `courses`, `assignments`, `results feed`, `schedule`, `result`, `grading`,
    /// `files`, `uploads`.
    pub page: &'static str,
    /// What was missing or unreadable.
    pub missing: String,
}

impl ParseError {
    pub fn new(page: &'static str, missing: impl Into<String>) -> Self {
        Self {
            page,
            missing: missing.into(),
        }
    }
}

/// What Ans answered when the session itself worked (session problems are
/// [`wh_session::SessionError`]).
#[derive(Debug, thiserror::Error)]
pub enum AnsError {
    /// A page lacked what the parser needs; its outline was saved to `dump` when possible.
    #[error("the Ans {page} page has changed ({detail}; {url}){}", dump_note(.dump.as_deref()))]
    SiteChanged {
        page: &'static str,
        detail: String,
        /// Without query or fragment.
        url: String,
        dump: Option<std::path::PathBuf>,
    },
    #[error("not found on Ans: {0}")]
    NotFound(String),
    #[error("Ans answered HTTP {status} for {url}")]
    Upstream { status: u16, url: String },
    /// The action is not possible (already submitted, file too large, …); nothing was changed.
    #[error("{0}")]
    Refused(String),
    /// A write request went through, but the page afterwards does not show its effect.
    #[error("{0}")]
    Unconfirmed(String),
    /// A link (or a page's address) that is not on Ans: it is not followed.
    #[error("Ans linked to {0}, which is not an address on Ans; not followed")]
    ForeignLink(String),
    #[error("{0}")]
    Io(String),
}

impl wh_http::SiteError for AnsError {
    const SITE: &'static str = "Ans";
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
    /// Only an unconfirmed write: a refusal after the object store got the file still leaves
    /// it unclear what Ans registered.
    fn stands_after_write(&self) -> bool {
        matches!(self, Self::Unconfirmed(_))
    }
}

fn dump_note(dump: Option<&std::path::Path>) -> String {
    dump.map(|p| format!(" (page outline saved to {})", p.display()))
        .unwrap_or_default()
}
