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
        Self::Http(HttpError::from(e))
    }
}

/// scheme://host[:port]/path, without query or fragment (those can carry SAML payloads).
pub fn safe_url(url: &url::Url) -> String {
    let mut u = url.clone();
    u.set_query(None);
    u.set_fragment(None);
    let _ = u.set_username("");
    let _ = u.set_password(None);
    u.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_url_strips_query_and_fragment() {
        let u: url::Url = "https://sts.example.nl:444/adfs/ls/?SAMLRequest=X&a=b#frag"
            .parse()
            .unwrap();
        assert_eq!(safe_url(&u), "https://sts.example.nl:444/adfs/ls/");
    }

    #[test]
    fn site_changed_display_has_no_query() {
        let u: url::Url = "https://sts.example.nl/adfs/ls/?SAMLRequest=X"
            .parse()
            .unwrap();
        let e = AuthError::SiteChanged {
            url: safe_url(&u),
            detail: "d".into(),
        };
        assert!(!e.to_string().contains("SAMLRequest"));
    }
}
