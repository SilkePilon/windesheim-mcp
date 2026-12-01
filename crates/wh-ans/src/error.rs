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
