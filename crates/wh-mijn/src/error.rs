//! What mijn.windesheim answered when the session itself worked (session problems are
//! [`wh_session::SessionError`]).

/// Why a GraphQL answer could not be used.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MijnError {
    /// The answer lacked what this crate needs (spec §7: `SiteChanged`).
    #[error("mijn.windesheim's {what} answer has changed: {detail}")]
    SiteChanged { what: &'static str, detail: String },
    /// `AUTHORIZATION`: the student's role may not read this (e.g. `testResultsOrw` for
    /// `Student_WOS`).
    #[error("mijn.windesheim does not give this student {what} (AUTHORIZATION)")]
    NotAuthorized { what: &'static str },
    /// The API refused this client version (`whError` "Je applicatie is verouderd": the
    /// `X-App-Version` header is no longer accepted).
    #[error(
        "mijn.windesheim refuses this windesheim-mcp version as outdated ({0}); an update of \
         windesheim-mcp is needed"
    )]
    Outdated(String),
    /// Any other GraphQL error: the code (`ARGUMENT_NULL`, …) and Windesheim's message.
    #[error("mijn.windesheim could not answer {what}: {message} ({code})")]
    Graphql {
        what: &'static str,
        code: String,
        message: String,
    },
    #[error("mijn.windesheim answered HTTP {status} for {what}")]
    Upstream { status: u16, what: &'static str },
    /// Nothing matches the call's argument (e.g. no such course).
    #[error("{0}")]
    NotFound(String),
    /// An argument of the call is not valid; nothing was asked of mijn.windesheim.
    #[error("{0}")]
    Invalid(String),
}
