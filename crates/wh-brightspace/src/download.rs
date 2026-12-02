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

use std::path::Path;
use std::time::Duration;

use wh_http::files::TransferPolicy;
use wh_http::{Page, safe_url};
pub use wh_session::download::default_dir;
use wh_session::download::{
    self as dl, DOWNLOAD_TIMEOUT, DownloadTo, Located, Response, answered_within, header,
};
use wh_session::{SecretStore, SessionError, Site};

use crate::client::{BsClient, LE, Outcome, Step, bs_try, bs_url, forbidden};
use crate::error::BsError;
use crate::model::{Downloaded, Item};

/// Redirects on Brightspace itself that are followed.
const MAX_HOPS: usize = 3;

/// A web page, not a file: HTML without `Content-Disposition: attachment` (an HTML file topic
/// comes with one).
fn is_page(resp: &Response) -> bool {
    let attachment = header(resp, "content-disposition")
        .is_some_and(|d| d.trim_start().to_lowercase().starts_with("attachment"));
    dl::is_html(resp) && !attachment
}

impl<S: SecretStore + 'static> BsClient<S> {
    /// Download `item` into `dir` (created when missing; the returned path is absolute). The file
    /// gets Brightspace's own name, made safe, with ` (1)`… when it exists.
    pub async fn download(&self, item: Item, dir: &Path) -> Outcome<Downloaded> {
        let idle = self.transfer_idle;
        let what = item.to_string();
        let origin = self.manager().endpoints().brightspace.clone();
        let to = DownloadTo {
            origin: &origin,
            idle,
            what: &what,
            dir,
        };
        // under the session lock: the answer's headers, or where the file is; then outside it:
        // the body (or, without cookies, the file on another host)
        let fetched = dl::download(
            self.read(move |site| async move { locate(&site, item, idle).await }),
            to,
            async |resp: Response| {
                if is_page(&resp) {
                    return Err(BsError::SiteChanged {
                        what: "download",
                        detail: "the file host answered with a web page instead of the file".into(),
                        url: safe_url(resp.url()),
                    });
                }
                Ok(resp)
            },
            |name| {
                name.filter(|n| n != "file")
                    .unwrap_or_else(|| what.replace('/', "-"))
            },
        )
        .await?;
        Ok(wh_session::Answer {
            result: fetched.result.map(|f| Downloaded {
                item: item.to_string(),
                path: f.saved.path.to_string_lossy().into_owned(),
                file_name: f.saved.file_name,
                size_bytes: f.saved.size,
                content_type: f.content_type,
            }),
            renewal: fetched.renewal,
        })
    }
}

/// Ask Brightspace for `item` with the session's cookies, without following redirects to other
/// hosts.
async fn locate(site: &Site, item: Item, idle: Duration) -> Step<Located> {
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
                    Ok(()) => Ok(Located::Elsewhere(target)),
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
            200..=299 => return Ok(Ok(Located::Here(resp))),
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
