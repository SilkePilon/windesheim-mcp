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
        "the site ended the session and a silent re-login did not help; run `windesheim-mcp login` (or call the `login` tool)"
    )]
    SignedOut,
    #[error(
        "another windesheim-mcp process is busy with the session (a login may be waiting for your 2FA approval); try again shortly (lock file: {0})"
    )]
    LockTimeout(String),
}
