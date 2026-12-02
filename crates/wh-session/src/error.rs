use wh_auth::AuthError;
use wh_http::HttpError;

use crate::manager::Renewal;

#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error(transparent)]
    Auth(#[from] AuthError),
    #[error(transparent)]
    Http(#[from] HttpError),
    #[error("keychain: {0}")]
    Keychain(String),
    #[error("session file: {0}")]
    Io(#[from] std::io::Error),
    #[error(
        "the session file is corrupt or was encrypted with another key; run `windesheim-mcp logout` (or log in again) to reset it"
    )]
    Corrupt,
    #[error("{0}")]
    Config(String),
    #[error("no account configured; run `windesheim-mcp setup`")]
    NoAccount,
    #[error("no password stored; run `windesheim-mcp setup`")]
    NoPassword,
    #[error("login required: run `windesheim-mcp login` (or call the `login` tool)")]
    LoginRequired,
    #[error(
        "a login is in progress and waits for 2FA (approve it in Microsoft Authenticator, or call `login_wait`); try again when it is done"
    )]
    LoginInProgress,
    #[error(
        "the site ended the session and a silent re-login did not help; run `windesheim-mcp login` (or call the `login` tool)"
    )]
    SignedOut,
    /// `with_session_once`: the site had ended the session and it was renewed silently, but the
    /// action itself was not repeated.
    #[error("the session had expired and was renewed; the action was not completed — run it again")]
    SessionRenewed,
    /// The call failed although a silent renewal happened first; tools must still report the
    /// renewal (a silent Ans re-login ended the student's Ans session in the browser).
    #[error("{}{}", .source, renewal_note(*.renewal))]
    AfterRenewal {
        renewal: Renewal,
        source: Box<SessionError>,
    },
    /// The session lock stayed taken (the field: the lock file): by another windesheim-mcp
    /// process, or in this one by a call that holds it long (a large upload).
    #[error(
        "the session is busy (another request or a file transfer may be running); try again shortly"
    )]
    LockTimeout(String),
}

fn renewal_note(renewal: Renewal) -> &'static str {
    match renewal {
        Renewal::SilentAnsRelogin => {
            " (note: a silent Ans re-login ended your Ans session in the browser)"
        }
        Renewal::None | Renewal::Silent => "",
    }
}

impl SessionError {
    /// The renewal that happened before this error ([`Renewal::None`] for every error except
    /// [`SessionError::AfterRenewal`]).
    pub fn renewal(&self) -> Renewal {
        match self {
            SessionError::AfterRenewal { renewal, .. } => *renewal,
            _ => Renewal::None,
        }
    }

    /// The error itself, without the [`SessionError::AfterRenewal`] wrapper.
    pub fn root(&self) -> &SessionError {
        match self {
            SessionError::AfterRenewal { source, .. } => source.root(),
            other => other,
        }
    }

    /// `self`, wrapped in [`SessionError::AfterRenewal`] when `renewal` is not `None`.
    pub(crate) fn after(self, renewal: Renewal) -> SessionError {
        match renewal {
            Renewal::None => self,
            renewal => SessionError::AfterRenewal {
                renewal,
                source: Box::new(self),
            },
        }
    }
}
