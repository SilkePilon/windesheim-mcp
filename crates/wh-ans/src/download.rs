//! Downloading a file (`/uploads/{id}/download`, which redirects to a signed object store URL) to a
//! directory the caller chooses. Only the question "where is the file" runs under the session
//! lock: Ans' answer to `/uploads/{id}/download` is read without following its redirect, the
//! target is checked ([`TransferPolicy`]: https, no user info, no internal address), and the file
//! itself is fetched afterwards, outside the lock, by a client without cookies, so other tool
//! calls go on meanwhile and the file host never sees Ans' session. The body is streamed into a
//! temporary file that is renamed to a safe name only when it is complete, so a failed or
//! cancelled download leaves nothing behind and nothing is ever overwritten.

use std::path::Path;
use std::time::Duration;

use wh_http::files::TransferPolicy;
pub use wh_http::files::{disposition_name, safe_file_name};
use wh_http::{Page, safe_url};
pub use wh_session::download::default_dir;
use wh_session::download::{
    self as dl, DOWNLOAD_TIMEOUT, DownloadTo, Located, Response, answered_within, header, is_html,
};
use wh_session::{SecretStore, SessionError, Site};

use crate::client::{AnsClient, Answer, Outcome, Step, ans_try, ans_url};
use crate::error::{AnsError, ParseError};
use crate::model::Downloaded;

impl<S: SecretStore + 'static> AnsClient<S> {
    /// Download upload `upload_id` (from `ans_result`'s uploads or files) into `dir` (created
    /// when missing; the returned path is absolute). The file gets Ans' own name, made safe, with
    /// ` (1)`… when it exists.
    pub async fn download(&self, upload_id: u64, dir: &Path) -> Outcome<Downloaded> {
        let idle = self.transfer_idle;
        let what = format!("upload {upload_id}");
        let ans = self.manager().endpoints().ans.clone();
        let to = DownloadTo {
            origin: &ans,
            idle,
            what: &what,
            dir,
        };
        // under the session lock: where the file is; then outside it, without cookies: the file
        let fetched = dl::download(
            self.read(move |site| async move { self.locate(&site, upload_id, idle).await }),
            to,
            async |resp: Response| {
                if wh_session::same_origin(resp.url(), &ans) && is_html(&resp) {
                    return Err(self.html_instead_of_file(resp, idle).await);
                }
                Ok(resp)
            },
            |name| name.unwrap_or_else(|| format!("upload-{upload_id}")),
        )
        .await?;
        Ok(Answer {
            result: fetched.result.map(|f| Downloaded {
                upload_id,
                path: f.saved.path.to_string_lossy().into_owned(),
                file_name: f.saved.file_name,
                size_bytes: f.saved.size,
                content_type: f.content_type,
            }),
            renewal: fetched.renewal,
        })
    }

    /// Ask Ans where upload `upload_id` is, without following the redirect.
    async fn locate(&self, site: &Site, upload_id: u64, idle: Duration) -> Step<Located> {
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
                Ok(Ok(Located::Elsewhere(target)))
            }
            200..=299 => Ok(Ok(Located::Here(resp))),
            404 => Ok(Err(AnsError::NotFound(format!("upload {upload_id}")))),
            status => Ok(Err(AnsError::Upstream {
                status,
                url: safe_url(&url),
            })),
        }
    }

    /// The error for an HTML page where a file was expected (its outline saved, spec §7).
    async fn html_instead_of_file(&self, resp: Response, idle: Duration) -> AnsError {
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
