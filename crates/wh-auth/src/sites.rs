//! Ans and Brightspace sign-in via SURFconext and ADFS (spec §3.1–3.3).

use url::Url;
use wh_http::{Http, Page};

use crate::adfs::{self, MfaHandler, Mode};
use crate::adfs_page::{AdfsPage, classify};
use crate::endpoints::{Endpoints, is_adfs};
use crate::error::{AuthError, site_changed};

pub fn same_site(a: &Url, b: &Url) -> bool {
    a.host_str() == b.host_str() && a.port_or_known_default() == b.port_or_known_default()
}

/// Follow SSO hand-offs; when ADFS shows a page, let [`adfs::complete`] handle it.
pub async fn through_idp<H: MfaHandler>(
    http: &Http,
    page: Page,
    mode: &Mode<'_, H>,
) -> Result<Page, AuthError> {
    let mut page = page;
    for _ in 0..3 {
        page = http.follow_autoposts(page).await?;
        if adfs::is_surf_secure_id(&page.url) {
            return Err(adfs::unsupported_surf_secure_id());
        }
        if !is_adfs(&page.url) {
            return Ok(page);
        }
        page = adfs::complete(http, page, mode).await?;
    }
    Err(site_changed(&page, "login kept returning to ADFS"))
}

pub async fn login_ans<H: MfaHandler>(
    http: &Http,
    ep: &Endpoints,
    mode: &Mode<'_, H>,
) -> Result<(), AuthError> {
    let page = http.get(&ep.ans_login_url()).await?;
    let page = through_idp(http, page, mode).await?;
    if same_site(&page.url, &ep.ans) && !page.url.path().starts_with("/users/sign_in") {
        Ok(())
    } else {
        Err(site_changed(
            &page,
            "Ans login did not end on a signed-in Ans page",
        ))
    }
}

pub async fn login_brightspace<H: MfaHandler>(
    http: &Http,
    ep: &Endpoints,
    mode: &Mode<'_, H>,
) -> Result<(), AuthError> {
    let page = http.get(&ep.brightspace.join("/d2l/login")?).await?;
    let mut page = through_idp(http, page, mode).await?;
    // lelogin.d2l only redirects with JavaScript
    if page.body.contains("ProcessLoginActions.d2l") {
        page = http
            .get(
                &ep.brightspace
                    .join("/d2l/lp/auth/login/ProcessLoginActions.d2l")?,
            )
            .await?;
    }
    if same_site(&page.url, &ep.brightspace) && page.url.path().starts_with("/d2l/home") {
        Ok(())
    } else {
        Err(site_changed(
            &page,
            "Brightspace login did not reach /d2l/home",
        ))
    }
}

/// Hand-offs between identity providers followed by [`silent_sign_in_possible`].
const MAX_HOPS: usize = 6;

/// Whether signing in to `site` from `start` would succeed without asking the student anything,
/// found without finishing that sign-in. The SSO hand-offs are followed only through the identity
/// providers (SURFconext, ADFS); nothing is posted back to `site`, so no new site session starts
/// (Ans allows one session per user: a status check must not end the student's browser session).
///
/// `true` when ADFS answers with its sign-in hand-off, or when an identity provider hands the
/// sign-in straight back to `site`. `false` when ADFS asks for the password or 2FA, or a page
/// needs the student (SURFconext's account picker, SURFsecureID, …).
pub async fn silent_sign_in_possible(
    http: &Http,
    start: &Url,
    site: &Url,
) -> Result<bool, AuthError> {
    let mut page = http.get(start).await?;
    for _ in 0..MAX_HOPS {
        if adfs::is_surf_secure_id(&page.url) {
            return Ok(false);
        }
        if is_adfs(&page.url) {
            return Ok(matches!(classify(&page.body), AdfsPage::Done));
        }
        let Some(form) = wh_http::find_autopost(&page.body) else {
            return Ok(false);
        };
        let action = page.url.join(form.action.as_deref().unwrap_or(""))?;
        if same_site(&action, site) {
            return Ok(true);
        }
        page = http.submit(&page.url, &form).await?;
    }
    Err(site_changed(
        &page,
        "sign-in kept handing off between identity providers",
    ))
}
