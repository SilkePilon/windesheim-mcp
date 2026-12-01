use wh_http::{HttpError, Page};

use crate::dump::PageDump;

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
    #[error(
        "no 2FA method is registered for this account; register one at https://aka.ms/mfasetup and try again (Windesheim said: {0})"
    )]
    MfaNotRegistered(String),
    #[error("the 2FA method {method} cannot be used without a browser: {hint}")]
    UnsupportedSecondFactor { method: String, hint: String },
    #[error("Windesheim's login server reported an error: {0}")]
    AdfsError(String),
    #[error("Microsoft login error: {0}")]
    Entra(String),
    #[error("token request failed: {0}")]
    Token(String),
    #[error("the login page changed unexpectedly at {url}: {detail}{}", saved_note(.dump))]
    SiteChanged {
        url: String,
        detail: String,
        /// The redacted page, written to the debug dir by the session layer.
        dump: Option<Box<PageDump>>,
    },
}

fn saved_note(dump: &Option<Box<PageDump>>) -> String {
    let Some(dump) = dump else {
        return String::new();
    };
    match (&dump.saved_to, &dump.save_failed) {
        (Some(path), _) => format!(" (redacted page saved to {})", path.display()),
        (None, Some(kind)) => format!(" (could not save debug page: {kind})"),
        (None, None) => String::new(),
    }
}

/// `SiteChanged` for `page`, carrying a redacted copy of it.
pub fn site_changed(page: &Page, detail: impl Into<String>) -> AuthError {
    AuthError::SiteChanged {
        url: safe_url(&page.url),
        detail: detail.into(),
        dump: Some(Box::new(PageDump::capture(page))),
    }
}

impl From<reqwest::Error> for AuthError {
    fn from(e: reqwest::Error) -> Self {
        Self::Http(HttpError::from(e))
    }
}

/// scheme://host[:port]/path, without query or fragment (those can carry SAML payloads).
pub fn safe_url(url: &url::Url) -> String {
    wh_http::safe_url(url)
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

    fn page() -> Page {
        Page {
            url: "https://sts.example.nl/adfs/ls/?SAMLRequest=X"
                .parse()
                .unwrap(),
            status: 200,
            body: r#"<input name="Context" value="SECRET-CTX">"#.into(),
        }
    }

    #[test]
    fn site_changed_display_has_no_query_and_no_page() {
        let e = site_changed(&page(), "d");
        let text = format!("{e} {e:?}");
        assert!(!text.contains("SAMLRequest"), "{text}");
        assert!(!text.contains("SECRET"), "{text}");
        assert_eq!(
            e.to_string(),
            "the login page changed unexpectedly at https://sts.example.nl/adfs/ls/: d"
        );
    }

    #[test]
    fn site_changed_display_names_the_saved_dump() {
        let AuthError::SiteChanged { url, detail, dump } = site_changed(&page(), "d") else {
            unreachable!()
        };
        let mut dump = dump.unwrap();
        dump.saved_to = Some("/state/debug/login-1.txt".into());
        let e = AuthError::SiteChanged {
            url,
            detail,
            dump: Some(dump),
        };
        assert!(
            e.to_string()
                .ends_with(": d (redacted page saved to /state/debug/login-1.txt)"),
            "{e}"
        );
    }
}
