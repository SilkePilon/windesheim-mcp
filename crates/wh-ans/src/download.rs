//! Downloading a file (`/uploads/{id}/download`, which redirects to a signed object store URL) to a
//! directory the caller chooses. Only the question "where is the file" runs under the session
//! lock: Ans' answer to `/uploads/{id}/download` is read without following its redirect, the
//! target is checked ([`TransferPolicy`]: https, no user info, no internal address), and the file
//! itself is fetched afterwards, outside the lock, by a client without cookies, so other tool
//! calls go on meanwhile and the file host never sees Ans' session. The body is streamed into a
//! temporary file that is renamed to a safe name only when it is complete, so a failed or
//! cancelled download leaves nothing behind and nothing is ever overwritten.

use std::path::{Path, PathBuf};
use std::time::Duration;

use url::Url;
use wh_http::files::{SaveError, TransferPolicy, response_name, save_body, transfer_client};
pub use wh_http::files::{disposition_name, safe_file_name};
use wh_http::{HttpError, Page, safe_url};
use wh_session::{SecretStore, SessionError, Site};

use crate::client::{AnsClient, Answer, Outcome, Step, ans_try, ans_url};
use crate::error::{AnsError, ParseError};
use crate::model::Downloaded;

/// A large file over a slow connection: the client's 30 s default is far too short.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(3600);
/// The longest wait for an answer or the next chunk of a transfer: a stalled stream ends.
pub(crate) const TRANSFER_IDLE: Duration = Duration::from_secs(60);

/// `<state_dir>/downloads`, used when the caller names no directory.
pub fn default_dir(state_dir: &Path) -> PathBuf {
    state_dir.join("downloads")
}

/// Where Ans keeps the file.
enum Source {
    /// Ans redirected to this (checked) address.
    Elsewhere(Url),
    /// Ans answered with the file itself (its headers are read; the body is streamed later).
    Here(reqwest::Response),
}

fn header(resp: &reqwest::Response, name: &str) -> Option<String> {
    resp.headers()
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned)
}

fn is_html(resp: &reqwest::Response) -> bool {
    header(resp, "content-type").is_some_and(|t| t.trim_start().starts_with("text/html"))
}

/// `fut`, or an [`AnsError::Io`] after `idle` without an answer.
async fn answered_within(
    idle: Duration,
    what: &str,
    fut: impl Future<Output = Result<reqwest::Response, reqwest::Error>>,
) -> Result<Result<reqwest::Response, AnsError>, HttpError> {
    match tokio::time::timeout(idle, fut).await {
        Ok(resp) => Ok(Ok(resp?)),
        Err(_) => Ok(Err(AnsError::Io(format!(
            "{what}: no answer for {idle:?}; the download was stopped"
        )))),
    }
}

impl<S: SecretStore + 'static> AnsClient<S> {
    /// Download upload `upload_id` (from `ans_result`'s uploads or files) into `dir` (created
    /// when missing; the returned path is absolute). The file gets Ans' own name, made safe, with
    /// ` (1)`… when it exists.
    pub async fn download(&self, upload_id: u64, dir: &Path) -> Outcome<Downloaded> {
        let idle = self.transfer_idle;
        // 1. under the session lock: where the file is
        let located = self
            .read(move |site| async move { self.locate(&site, upload_id, idle).await })
            .await?;
        let renewal = located.renewal;
        let answer = |result| Ok(Answer { result, renewal });
        let source = match located.result {
            Ok(source) => source,
            Err(e) => return answer(Err(e)),
        };
        // 2. outside the lock, without cookies: the file
        let ans = self.manager().endpoints().ans.clone();
        let resp = match source {
            Source::Here(resp) => resp,
            Source::Elsewhere(url) => {
                let client = transfer_client(TransferPolicy::for_origin(&ans))
                    .map_err(SessionError::Http)?;
                let request = client.get(url).timeout(DOWNLOAD_TIMEOUT).send();
                match answered_within(idle, &format!("upload {upload_id}"), request).await {
                    Ok(Ok(resp)) => resp,
                    Ok(Err(e)) => return answer(Err(e)),
                    Err(e) => {
                        return answer(Err(AnsError::Io(format!(
                            "upload {upload_id}: the file host failed: {e}"
                        ))));
                    }
                }
            }
        };
        let status = resp.status().as_u16();
        if !(200..=299).contains(&status) {
            return answer(Err(AnsError::Upstream {
                status,
                url: safe_url(resp.url()),
            }));
        }
        if wh_session::same_origin(resp.url(), &ans) && is_html(&resp) {
            return answer(Err(self.html_instead_of_file(resp, idle).await));
        }
        let content_type = header(&resp, "content-type");
        let name = response_name(&resp).unwrap_or_else(|| format!("upload-{upload_id}"));
        let saved = match save_body(resp, dir, &safe_file_name(&name), idle).await {
            Ok(saved) => saved,
            Err(SaveError::Http(e)) => {
                return answer(Err(AnsError::Io(format!(
                    "upload {upload_id}: the download broke off: {e}"
                ))));
            }
            Err(e) => return answer(Err(AnsError::Io(e.to_string()))),
        };
        answer(Ok(Downloaded {
            upload_id,
            path: saved.path.to_string_lossy().into_owned(),
            file_name: saved.file_name,
            size_bytes: saved.size,
            content_type,
        }))
    }

    /// Ask Ans where upload `upload_id` is, without following the redirect.
    async fn locate(&self, site: &Site, upload_id: u64, idle: Duration) -> Step<Source> {
        let url = ans_try!(ans_url(site, &format!("/uploads/{upload_id}/download")));
        let client = site.http.without_redirects()?;
        let request = client.get(url.clone()).timeout(DOWNLOAD_TIMEOUT).send();
        let resp = ans_try!(answered_within(idle, &format!("upload {upload_id}"), request).await?);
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
                let Some(location) = header(&resp, "location") else {
                    return Ok(Err(AnsError::SiteChanged {
                        page: "download",
                        detail: format!("HTTP {status} without a Location"),
                        url: safe_url(&url),
                        dump: None,
                    }));
                };
                let Ok(target) = url.join(&location) else {
                    return Ok(Err(AnsError::Refused(format!(
                        "Ans sent upload {upload_id} to an address that is not a URL; nothing \
                         was downloaded"
                    ))));
                };
                let landing = Page {
                    url: target.clone(),
                    status: 200,
                    body: String::new(),
                };
                if site.signed_out(&landing) {
                    return Err(SessionError::SignedOut);
                }
                let policy = TransferPolicy::for_origin(&site.origin());
                if let Err(why) = policy.check(&target) {
                    return Ok(Err(AnsError::Refused(format!(
                        "Ans sent upload {upload_id} to {why}; nothing was downloaded"
                    ))));
                }
                Ok(Ok(Source::Elsewhere(target)))
            }
            200..=299 => Ok(Ok(Source::Here(resp))),
            404 => Ok(Err(AnsError::NotFound(format!("upload {upload_id}")))),
            status => Ok(Err(AnsError::Upstream {
                status,
                url: safe_url(&url),
            })),
        }
    }

    /// The error for an HTML page where a file was expected (its outline saved, spec §7).
    async fn html_instead_of_file(&self, resp: reqwest::Response, idle: Duration) -> AnsError {
        let url = resp.url().clone();
        let status = resp.status().as_u16();
        let body = tokio::time::timeout(idle, resp.text())
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default();
        let page = Page { url, status, body };
        let missing = ParseError::new(
            "download",
            "Ans answered with a web page instead of the file",
        );
        self.site_changed(&page, missing)
    }
}
