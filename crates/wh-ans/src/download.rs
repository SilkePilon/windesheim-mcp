//! Downloading a file (`/uploads/{id}/download`, which redirects to a signed object store URL) to a
//! directory the caller chooses. The body is streamed into a temporary file that is renamed to a
//! safe name only when it is complete, so a failed or cancelled download leaves nothing behind and
//! nothing is ever overwritten.

use std::path::{Path, PathBuf};
use std::time::Duration;

use wh_http::files::{SaveError, response_name, save_body};
pub use wh_http::files::{disposition_name, safe_file_name};
use wh_http::{HttpError, Page, safe_url};
use wh_session::{SecretStore, SessionError};

use crate::client::{AnsClient, Outcome, ans_url};
use crate::error::AnsError;
use crate::model::Downloaded;

/// A large file over a slow connection: the client's 30 s default is far too short.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(3600);
/// The longest wait for the next chunk: a stalled stream ends, which releases the session lock.
pub(crate) const TRANSFER_IDLE: Duration = Duration::from_secs(60);
/// `<state_dir>/downloads`, used when the caller names no directory.
pub fn default_dir(state_dir: &Path) -> PathBuf {
    state_dir.join("downloads")
}

impl<S: SecretStore + 'static> AnsClient<S> {
    /// Download upload `upload_id` (from `ans_result`'s uploads or files) into `dir` (created
    /// when missing; the returned path is absolute). The file gets Ans' own name, made safe, with
    /// ` (1)`… when it exists.
    pub async fn download(&self, upload_id: u64, dir: &Path) -> Outcome<Downloaded> {
        let idle = self.transfer_idle;
        self.read(move |site| async move {
            let url = match ans_url(&site, &format!("/uploads/{upload_id}/download")) {
                Ok(url) => url,
                Err(e) => return Ok(Err(e)),
            };
            let request = site.http.client().get(url).timeout(DOWNLOAD_TIMEOUT);
            let resp = match tokio::time::timeout(idle, request.send()).await {
                Ok(resp) => resp.map_err(HttpError::from)?,
                Err(_) => {
                    return Ok(Err(AnsError::Io(format!(
                        "upload {upload_id}: no answer for {idle:?}; the download was stopped"
                    ))));
                }
            };
            let landed = Page {
                url: resp.url().clone(),
                status: resp.status().as_u16(),
                body: String::new(),
            };
            if site.signed_out(&landed) {
                return Err(SessionError::SignedOut);
            }
            match landed.status {
                200..=299 => {}
                404 => return Ok(Err(AnsError::NotFound(format!("upload {upload_id}")))),
                status => {
                    return Ok(Err(AnsError::Upstream {
                        status,
                        url: safe_url(&landed.url),
                    }));
                }
            }
            let content_type = resp
                .headers()
                .get("content-type")
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned);
            let name = response_name(&resp).unwrap_or_else(|| format!("upload-{upload_id}"));
            let saved = match save_body(resp, dir, &safe_file_name(&name), idle).await {
                Ok(saved) => saved,
                Err(SaveError::Http(e)) => return Err(SessionError::Http(e)),
                Err(e) => return Ok(Err(AnsError::Io(e.to_string()))),
            };
            Ok(Ok(Downloaded {
                upload_id,
                path: saved.path.to_string_lossy().into_owned(),
                file_name: saved.file_name,
                size_bytes: saved.size,
                content_type,
            }))
        })
        .await
    }
}
