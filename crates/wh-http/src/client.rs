//! One reqwest client per session, sharing a cookie jar that can be saved and restored.

use std::sync::Arc;
use std::time::Duration;

use cookie_store::CookieStore;
use reqwest::header::{ACCEPT_LANGUAGE, HeaderMap, HeaderValue};
use reqwest_cookie_store::CookieStoreMutex;
use url::Url;

use crate::forms::{Form, find_autopost};

pub const USER_AGENT: &str =
    "Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0";
const MAX_AUTOPOSTS: usize = 10;

pub type CookieJar = Arc<CookieStoreMutex>;

#[derive(Debug, thiserror::Error)]
pub enum HttpError {
    #[error("HTTP request failed: {0}")]
    Request(reqwest::Error),
    #[error("invalid URL: {0}")]
    Url(#[from] url::ParseError),
    #[error("too many automatic form posts in a row (login loop?)")]
    TooManyAutoposts,
    #[error("cookie store: {0}")]
    Cookies(String),
}

impl From<reqwest::Error> for HttpError {
    /// The URL is stripped: it may carry SAML payloads in its query string.
    fn from(e: reqwest::Error) -> Self {
        Self::Request(e.without_url())
    }
}

/// A fetched page: final URL after redirects, status and body text.
#[derive(Clone, PartialEq, Eq)]
pub struct Page {
    pub url: Url,
    pub status: u16,
    pub body: String,
}

/// Never prints the body or the query string: both can carry tokens or SAML payloads.
impl std::fmt::Debug for Page {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Page")
            .field("url", &safe_url(&self.url))
            .field("status", &self.status)
            .field("body", &format_args!("\"<{} bytes>\"", self.body.len()))
            .finish()
    }
}

/// scheme://host[:port]/path, without user info, query or fragment (those can carry SAML payloads).
pub fn safe_url(url: &Url) -> String {
    let mut u = url.clone();
    u.set_query(None);
    u.set_fragment(None);
    let _ = u.set_username("");
    let _ = u.set_password(None);
    u.to_string()
}

#[derive(Clone)]
pub struct Http {
    client: reqwest::Client,
    cookies: CookieJar,
}

impl Http {
    pub fn new(cookies: CookieJar) -> Result<Self, HttpError> {
        let mut headers = HeaderMap::new();
        headers.insert(
            ACCEPT_LANGUAGE,
            HeaderValue::from_static("nl-NL,nl;q=0.9,en;q=0.8"),
        );
        let client = reqwest::Client::builder()
            .cookie_provider(cookies.clone())
            .user_agent(USER_AGENT)
            .default_headers(headers)
            .timeout(Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::limited(20))
            .build()?;
        Ok(Self { client, cookies })
    }

    pub fn with_empty_jar() -> Result<Self, HttpError> {
        Self::new(Arc::new(CookieStoreMutex::new(CookieStore::default())))
    }

    pub fn cookies(&self) -> &CookieJar {
        &self.cookies
    }

    pub fn client(&self) -> &reqwest::Client {
        &self.client
    }

    /// A client on the same cookie jar that does not follow redirects (to see where a site
    /// sends a request before anything is fetched from there).
    pub fn without_redirects(&self) -> Result<reqwest::Client, HttpError> {
        let mut headers = HeaderMap::new();
        headers.insert(
            ACCEPT_LANGUAGE,
            HeaderValue::from_static("nl-NL,nl;q=0.9,en;q=0.8"),
        );
        Ok(reqwest::Client::builder()
            .cookie_provider(self.cookies.clone())
            .user_agent(USER_AGENT)
            .default_headers(headers)
            .timeout(Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::none())
            .build()?)
    }

    pub async fn get(&self, url: &Url) -> Result<Page, HttpError> {
        Self::page(self.client.get(url.clone()).send().await?).await
    }

    pub async fn post_form(
        &self,
        url: &Url,
        fields: &[(String, String)],
    ) -> Result<Page, HttpError> {
        Self::page(self.client.post(url.clone()).form(fields).send().await?).await
    }

    /// Submit `form` as found on the page at `page_url`.
    pub async fn submit(&self, page_url: &Url, form: &Form) -> Result<Page, HttpError> {
        let mut target = form.target(page_url)?;
        if form.method == "get" {
            target.query_pairs_mut().extend_pairs(form.fields.iter());
            self.get(&target).await
        } else {
            self.post_form(&target, &form.fields).await
        }
    }

    /// Keep submitting SSO auto-post forms (SAML / WS-Fed) until a page without one is reached.
    pub async fn follow_autoposts(&self, mut page: Page) -> Result<Page, HttpError> {
        for _ in 0..MAX_AUTOPOSTS {
            match find_autopost(&page.body) {
                Some(form) => page = self.submit(&page.url, &form).await?,
                None => return Ok(page),
            }
        }
        Err(HttpError::TooManyAutoposts)
    }

    async fn page(resp: reqwest::Response) -> Result<Page, HttpError> {
        let url = resp.url().clone();
        let status = resp.status().as_u16();
        let body = resp.text().await?;
        Ok(Page { url, status, body })
    }
}

/// Serialise all cookies, including session cookies (ADFS only uses those).
pub fn jar_to_json(jar: &CookieJar) -> Result<String, HttpError> {
    let store = jar.lock().map_err(|e| HttpError::Cookies(e.to_string()))?;
    let mut buf = Vec::new();
    cookie_store::serde::json::save_incl_expired_and_nonpersistent(&store, &mut buf)
        .map_err(|e| HttpError::Cookies(e.to_string()))?;
    String::from_utf8(buf).map_err(|e| HttpError::Cookies(e.to_string()))
}

/// Names of the (unexpired) cookies the jar would send to `url`.
pub fn cookie_names(jar: &CookieJar, url: &Url) -> Result<Vec<String>, HttpError> {
    let store = jar.lock().map_err(|e| HttpError::Cookies(e.to_string()))?;
    Ok(store
        .matches(url)
        .into_iter()
        .map(|c| c.name().to_owned())
        .collect())
}

pub fn jar_from_json(json: &str) -> Result<CookieJar, HttpError> {
    let store = if json.trim().is_empty() {
        CookieStore::default()
    } else {
        cookie_store::serde::json::load_all(std::io::BufReader::new(json.as_bytes()))
            .map_err(|e| HttpError::Cookies(e.to_string()))?
    };
    Ok(Arc::new(CookieStoreMutex::new(store)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cookie_names_lists_cookies_sent_to_a_url() {
        let jar = jar_from_json("").unwrap();
        let adfs: Url = "https://sts.example/adfs/ls/".parse().unwrap();
        let other: Url = "https://ans.example/".parse().unwrap();
        jar.lock()
            .unwrap()
            .parse("MSISAuth=a; Path=/adfs", &adfs)
            .unwrap();
        jar.lock().unwrap().parse("ans=b; Path=/", &other).unwrap();
        assert_eq!(cookie_names(&jar, &adfs).unwrap(), vec!["MSISAuth"]);
        assert_eq!(cookie_names(&jar, &other).unwrap(), vec!["ans"]);
    }

    #[test]
    fn page_debug_hides_body_and_query() {
        let page = Page {
            url: "https://sts.example/adfs/ls/?SAMLRequest=SECRETQ#frag"
                .parse()
                .unwrap(),
            status: 200,
            body: "<input name=Context value=SECRET-BODY>".into(),
        };
        let shown = format!("{page:?}");
        assert!(!shown.contains("SECRET"), "{shown}");
        assert!(shown.contains("https://sts.example/adfs/ls/"), "{shown}");
        assert!(shown.contains("200"), "{shown}");
        assert!(shown.contains("<38 bytes>"), "{shown}");
        let copy = page.clone();
        assert_eq!(copy, page);
    }

    #[test]
    fn safe_url_strips_query_fragment_and_userinfo() {
        let u: Url = "https://user:pw@sts.example.nl:444/adfs/ls/?SAMLRequest=X#f"
            .parse()
            .unwrap();
        assert_eq!(safe_url(&u), "https://sts.example.nl:444/adfs/ls/");
    }

    #[tokio::test]
    async fn request_errors_carry_no_url() {
        let http = Http::new(Arc::new(CookieStoreMutex::default())).unwrap();
        let url: Url = "http://127.0.0.1:1/x?SAMLRequest=SECRET".parse().unwrap();
        let err = http.get(&url).await.unwrap_err();
        assert!(matches!(err, HttpError::Request(_)), "{err:?}");
        let text = format!("{err} {err:?}");
        assert!(
            !text.contains("SAMLRequest") && !text.contains("SECRET"),
            "{text}"
        );
    }
}
