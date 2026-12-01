use wh_http::HttpError;

#[derive(Debug, thiserror::Error)]
pub enum AuthError {
    #[error(transparent)]
    Http(#[from] HttpError),
    #[error("invalid URL: {0}")]
    Url(#[from] url::ParseError),
    #[error("a new login with 2FA is required")]
    LoginRequired,
    #[error("Windesheim rejected the username or password: {0}")]
    WrongPassword(String),
    #[error("the 2FA step was denied or failed: {0}")]
    MfaDenied(String),
    #[error("2FA was not completed within {0} seconds")]
    MfaTimeout(u64),
    #[error("Windesheim asked for a verification code, but none was entered")]
    CodeUnavailable,
    #[error("Microsoft login error: {0}")]
    Entra(String),
    #[error("token request failed: {0}")]
    Token(String),
    #[error("the login page changed unexpectedly at {url}: {detail}")]
    SiteChanged { url: String, detail: String },
}

impl From<reqwest::Error> for AuthError {
    fn from(e: reqwest::Error) -> Self {
        Self::Http(HttpError::Request(e))
    }
}
