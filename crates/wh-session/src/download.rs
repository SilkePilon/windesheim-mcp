//! A download for every source: find the file under the session lock, stream it outside it.

use wh_http::SiteError;
use wh_http::download::fetch_located;
pub use wh_http::download::{
    DOWNLOAD_TIMEOUT, DownloadTo, Fetched, Located, Response, TRANSFER_IDLE, answered_within,
    default_dir, header, is_html,
};

use crate::answer::{Answer, Outcome};
use crate::error::SessionError;

/// `locate` is the source's read that finds the file: it holds the session lock only until the
/// site's answer headers are in (or the redirect is checked). The body is then fetched and saved
/// outside the lock ([`fetch_located`]: `check` and `name` as there). The renewal of `locate`
/// is reported in every outcome.
pub async fn download<E: SiteError>(
    locate: impl Future<Output = Outcome<Located, E>>,
    to: DownloadTo<'_>,
    check: impl AsyncFnOnce(Response) -> Result<Response, E>,
    name: impl FnOnce(Option<String>) -> String,
) -> Outcome<Fetched, E> {
    let located = locate.await?;
    let renewal = located.renewal;
    let result = match located.result {
        Ok(located) => fetch_located(located, to, check, name)
            .await
            .map_err(SessionError::Http)?,
        Err(e) => Err(e),
    };
    Ok(Answer { result, renewal })
}
