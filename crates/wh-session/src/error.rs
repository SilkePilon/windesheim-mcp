use wh_auth::AuthError;
use wh_http::HttpError;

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
    #[error("the session file is corrupt or was encrypted with another key")]
    Corrupt,
    #[error("no account configured; run `windesheim-mcp setup`")]
    NoAccount,
    #[error("no password stored; run `windesheim-mcp setup`")]
    NoPassword,
    #[error("login required: run `windesheim-mcp login` (or call the `login` tool)")]
    LoginRequired,
    #[error("timed out waiting for the session lock {0}")]
    LockTimeout(String),
}
