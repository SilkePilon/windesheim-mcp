//! Downloading a file ([`Item`]) to a directory the caller chooses. Brightspace serves its files
//! itself and only with the session's cookies (live, 2026-12-02: a file topic answers 200 with
//! `Content-Disposition`, no redirect). So the request is sent under the session lock without
//! following redirects; as soon as its headers are in, the lock is released and the body is
//! streamed outside it, so other tool calls go on meanwhile. A redirect on Brightspace itself is
//! followed (with the cookies, under the lock, at most [`MAX_HOPS`] times); a redirect to another
//! host is checked ([`TransferPolicy`]: https, no user info, no internal address) and fetched
//! outside the lock by a client without cookies, so that host never gets Brightspace's session.
//! The body goes to a temporary file that gets its (safe) name only when complete, so a failed
//! or cancelled download leaves nothing behind and nothing is ever overwritten.

use std::path::{Path, PathBuf};
use std::time::Duration;

use url::Url;
use wh_http::files::{
    SaveError, TransferPolicy, response_name, safe_file_name, save_body, transfer_client,
};
use wh_http::{HttpError, Page, safe_url};
use wh_session::{SecretStore, SessionError, Site};

use crate::client::{BsClient, LE, Outcome, Step, bs_try, bs_url, forbidden};
use crate::error::BsError;
use crate::model::{Downloaded, Item};

/// A large file over a slow connection: the client's 30 s default is far too short.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(3600);
/// Redirects on Brightspace itself that are followed.
const MAX_HOPS: usize = 3;

/// `<state_dir>/downloads`, used when the caller names no directory.
pub fn default_dir(state_dir: &Path) -> PathBuf {
    state_dir.join("downloads")
}

/// Where the file is.
enum Source {
    /// Brightspace answered with the file (its headers are read; the body is streamed later).
    Here(reqwest::Response),
    /// Brightspace redirected to this (checked) address on another host.
    Elsewhere(Url),
}

fn header(resp: &reqwest::Response, name: &str) -> Option<String> {
    resp.headers()
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned)
}

/// A web page, not a file: HTML without `Content-Disposition: attachment` (an HTML file topic
/// comes with one).
fn is_page(resp: &reqwest::Response) -> bool {
    let html =
        header(resp, "content-type").is_some_and(|t| t.trim_start().starts_with("text/html"));
    let attachment = header(resp, "content-disposition")
        .is_some_and(|d| d.trim_start().to_lowercase().starts_with("attachment"));
    html && !attachment
}

/// `fut`, or [`BsError::Io`] after `idle` without an answer.
async fn answered_within(
    idle: Duration,
    what: &str,
    fut: impl Future<Output = Result<reqwest::Response, reqwest::Error>>,
) -> Result<Result<reqwest::Response, BsError>, HttpError> {
    match tokio::time::timeout(idle, fut).await {
        Ok(resp) => Ok(Ok(resp?)),
        Err(_) => Ok(Err(BsError::Io(format!(
            "{what}: no answer for {idle:?}; the download was stopped"
        )))),
    }
}

impl<S: SecretStore + 'static> BsClient<S> {
    /// Download `item` into `dir` (created when missing; the returned path is absolute). The file
    /// gets Brightspace's own name, made safe, with ` (1)`… when it exists.
    pub async fn download(&self, item: Item, dir: &Path) -> Outcome<Downloaded> {
        let idle = self.transfer_idle;
        // 1. under the session lock: the answer's headers, or where the file is
        let located = self
            .read(move |site| async move { locate(&site, item, idle).await })
            .await?;
        let renewal = located.renewal;
        let answer = |result| Ok(wh_session::Answer { result, renewal });
        let source = match located.result {
            Ok(source) => source,
            Err(e) => return answer(Err(e)),
        };
        // 2. outside the lock: the body (or, without cookies, the file on another host)
        let brightspace = self.manager().endpoints().brightspace.clone();
        let resp = match source {
            Source::Here(resp) => resp,
            Source::Elsewhere(url) => {
                let client = transfer_client(TransferPolicy::for_origin(&brightspace))
                    .map_err(SessionError::Http)?;
                let request = client.get(url).timeout(DOWNLOAD_TIMEOUT).send();
                match answered_within(idle, &item.to_string(), request).await {
                    Ok(Ok(resp)) => resp,
                    Ok(Err(e)) => return answer(Err(e)),
                    Err(e) => {
                        return answer(Err(BsError::Io(format!(
                            "{item}: the file host failed: {e}"
                        ))));
                    }
                }
            }
        };
        let status = resp.status().as_u16();
        if !(200..=299).contains(&status) {
            return answer(Err(BsError::Upstream {
                status,
                url: safe_url(resp.url()),
            }));
        }
        if is_page(&resp) {
            return answer(Err(BsError::SiteChanged {
                what: "download",
                detail: "the file host answered with a web page instead of the file".into(),
                url: safe_url(resp.url()),
            }));
        }
        let content_type = header(&resp, "content-type");
        let name = response_name(&resp)
            .filter(|n| n != "file")
            .unwrap_or_else(|| item.to_string().replace('/', "-"));
        let saved = match save_body(resp, dir, &safe_file_name(&name), idle).await {
            Ok(saved) => saved,
            Err(SaveError::Http(e)) => {
                return answer(Err(BsError::Io(format!(
                    "{item}: the download broke off: {e}"
                ))));
            }
            Err(e) => return answer(Err(BsError::Io(e.to_string()))),
        };
        answer(Ok(Downloaded {
            item: item.to_string(),
            path: saved.path.to_string_lossy().into_owned(),
            file_name: saved.file_name,
            size_bytes: saved.size,
            content_type,
        }))
    }
}

/// Ask Brightspace for `item` with the session's cookies, without following redirects to other
/// hosts.
async fn locate(site: &Site, item: Item, idle: Duration) -> Step<Source> {
    let mut url = bs_try!(bs_url(site, &item.path(LE)));
    let client = site.http.without_redirects()?;
    for _ in 0..=MAX_HOPS {
        let request = client.get(url.clone()).timeout(DOWNLOAD_TIMEOUT).send();
        let resp = bs_try!(answered_within(idle, &item.to_string(), request).await?);
        let status = resp.status().as_u16();
        let here = Page {
            url: url.clone(),
            status,
            body: String::new(),
        };
        if site.signed_out(&here) {
            return Err(SessionError::SignedOut);
        }
        match status {
            300..=399 => {
                let Some(target) = header(&resp, "location").and_then(|l| url.join(&l).ok()) else {
                    return Ok(Err(BsError::SiteChanged {
                        what: "download",
                        detail: format!("HTTP {status} without a usable Location"),
                        url: safe_url(&url),
                    }));
                };
                let landing = Page {
                    url: target.clone(),
                    status: 200,
                    body: String::new(),
                };
                if site.signed_out(&landing) {
                    return Err(SessionError::SignedOut);
                }
                if !target.username().is_empty() || target.password().is_some() {
                    return Ok(Err(BsError::Refused(format!(
                        "Brightspace sent {item} to an address with user info; nothing was \
                         downloaded"
                    ))));
                }
                if site.on_origin(&target) {
                    url = target;
                    continue;
                }
                let policy = TransferPolicy::for_origin(&site.origin());
                return Ok(match policy.check(&target) {
                    Ok(()) => Ok(Source::Elsewhere(target)),
                    Err(why) => Err(BsError::Refused(format!(
                        "Brightspace sent {item} to {why}; nothing was downloaded"
                    ))),
                });
            }
            200..=299 if is_page(&resp) => {
                return Ok(Err(BsError::SiteChanged {
                    what: "download",
                    detail: "Brightspace answered with a web page instead of the file".into(),
                    url: safe_url(&url),
                }));
            }
            200..=299 => return Ok(Ok(Source::Here(resp))),
            403 => {
                let body = tokio::time::timeout(idle, resp.text())
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .unwrap_or_default();
                let page = Page { url, status, body };
                return forbidden(site, page).await;
            }
            404 => return Ok(Err(BsError::NotFound(item.to_string()))),
            status => {
                return Ok(Err(BsError::Upstream {
                    status,
                    url: safe_url(&url),
                }));
            }
        }
    }
    Ok(Err(BsError::SiteChanged {
        what: "download",
        detail: format!("more than {MAX_HOPS} redirects on Brightspace"),
        url: safe_url(&url),
    }))
}
