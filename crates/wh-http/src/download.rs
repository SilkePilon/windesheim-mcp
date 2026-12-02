//! The shared skeleton of a download, for every source. A source finds the file under its
//! session lock (its own requests, with the session's cookies, without following redirects to
//! other hosts) and hands over a [`Located`]; [`fetch_located`] then runs outside the lock: it
//! fetches a file on another host with a client without cookies ([`TransferPolicy`]), checks
//! the answer and streams the body into a part file that gets its safe name only when complete.

use std::path::{Path, PathBuf};
use std::time::Duration;

pub use reqwest::Response;
use url::Url;

use crate::client::{HttpError, safe_url};
use crate::files::{
    SaveError, Saved, TransferPolicy, response_name, safe_file_name, save_body, transfer_client,
};
use crate::site_error::SiteError;

/// A large file over a slow connection: the client's 30 s default is far too short.
pub const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(3600);
/// The longest wait for an answer or the next chunk of a transfer: a stalled stream ends.
pub const TRANSFER_IDLE: Duration = Duration::from_secs(60);

/// `<state_dir>/downloads`, used when the caller names no directory.
pub fn default_dir(state_dir: &Path) -> PathBuf {
    state_dir.join("downloads")
}

/// Where a file is, as found under the session lock.
pub enum Located {
    /// The site answered with the file itself (its headers are read; the body is streamed
    /// later, outside the lock).
    Here(reqwest::Response),
    /// The site redirected to this (checked) address on another host.
    Elsewhere(Url),
}

/// What a download is for: the site's origin (whose [`TransferPolicy`] a file host must pass),
/// the idle limit, the words naming the file in messages (`upload 12`, `topic/1/2`) and the
/// directory to save into.
#[derive(Debug, Clone, Copy)]
pub struct DownloadTo<'a> {
    pub origin: &'a Url,
    pub idle: Duration,
    pub what: &'a str,
    pub dir: &'a Path,
}

/// A saved download and the answer's content type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fetched {
    pub saved: Saved,
    pub content_type: Option<String>,
}

/// The header `name` of `resp` as text.
pub fn header(resp: &reqwest::Response, name: &str) -> Option<String> {
    resp.headers()
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned)
}

/// An HTML answer.
pub fn is_html(resp: &reqwest::Response) -> bool {
    header(resp, "content-type").is_some_and(|t| t.trim_start().starts_with("text/html"))
}

/// `fut`, or [`SiteError::io`] after `idle` without an answer.
pub async fn answered_within<E: SiteError>(
    idle: Duration,
    what: &str,
    fut: impl Future<Output = Result<reqwest::Response, reqwest::Error>>,
) -> Result<Result<reqwest::Response, E>, HttpError> {
    match tokio::time::timeout(idle, fut).await {
        Ok(resp) => Ok(Ok(resp?)),
        Err(_) => Ok(Err(E::io(format!(
            "{what}: no answer for {idle:?}; the download was stopped"
        )))),
    }
}

/// The file `located` saved into `to.dir`, outside the session lock. A non-2xx answer is
/// [`SiteError::upstream`]; `check` sees every 2xx answer before it is saved (a web page instead
/// of the file); `name` gets the answer's own file name (`Content-Disposition` or the URL) and
/// returns the name to use (made safe here). `Err`: the cookie-less client could not be built.
pub async fn fetch_located<E: SiteError>(
    located: Located,
    to: DownloadTo<'_>,
    check: impl AsyncFnOnce(reqwest::Response) -> Result<reqwest::Response, E>,
    name: impl FnOnce(Option<String>) -> String,
) -> Result<Result<Fetched, E>, HttpError> {
    let what = to.what;
    let resp = match located {
        Located::Here(resp) => resp,
        Located::Elsewhere(url) => {
            let client = transfer_client(TransferPolicy::for_origin(to.origin))?;
            let request = client.get(url).timeout(DOWNLOAD_TIMEOUT).send();
            match answered_within(to.idle, what, request).await {
                Ok(Ok(resp)) => resp,
                Ok(Err(e)) => return Ok(Err(e)),
                Err(e) => return Ok(Err(E::io(format!("{what}: the file host failed: {e}")))),
            }
        }
    };
    let status = resp.status().as_u16();
    if !(200..=299).contains(&status) {
        return Ok(Err(E::upstream(status, safe_url(resp.url()))));
    }
    let resp = match check(resp).await {
        Ok(resp) => resp,
        Err(e) => return Ok(Err(e)),
    };
    let content_type = header(&resp, "content-type");
    let file_name = safe_file_name(&name(response_name(&resp)));
    Ok(match save_body(resp, to.dir, &file_name, to.idle).await {
        Ok(saved) => Ok(Fetched {
            saved,
            content_type,
        }),
        Err(SaveError::Http(e)) => Err(E::io(format!("{what}: the download broke off: {e}"))),
        Err(e) => Err(E::io(e.to_string())),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downloads_go_to_the_state_dir_by_default() {
        assert_eq!(
            default_dir(Path::new("/state")),
            PathBuf::from("/state/downloads")
        );
    }
}
