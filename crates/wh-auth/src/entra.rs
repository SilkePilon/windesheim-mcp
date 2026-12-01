//! Microsoft Entra auth code + PKCE for mijn.windesheim.nl (spec §3.4). Entra federates to the
//! same ADFS, so an existing ADFS session gives a token without 2FA. If Entra itself asks for
//! 2FA (`ConvergedTFA`), [`entra_mfa`] drives it.

use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use sha2::Digest;
use wh_http::{Http, Page, find_autopost, parse_forms};

use crate::adfs::{self, MfaHandler, Mode};
use crate::endpoints::{Endpoints, EntraClient, is_adfs};
use crate::entra_mfa;
use crate::error::{AuthError, site_changed};

const MAX_STEPS: usize = 15;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenSet {
    pub access_token: String,
    pub refresh_token: Option<String>,
    /// Unix seconds.
    pub expires_at: u64,
    pub scope: String,
}

impl std::fmt::Debug for TokenSet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TokenSet")
            .field("access_token", &"<redacted>")
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| "<redacted>"),
            )
            .field("expires_at", &self.expires_at)
            .field("scope", &self.scope)
            .finish()
    }
}

impl TokenSet {
    /// Still valid for at least `secs` seconds.
    pub fn valid_for(&self, secs: u64) -> bool {
        self.expires_at > now() + secs
    }
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

struct Pkce {
    verifier: String,
    challenge: String,
}

fn pkce() -> Pkce {
    let mut raw = [0u8; 32];
    rand::fill(&mut raw);
    let verifier = URL_SAFE_NO_PAD.encode(raw);
    let challenge = URL_SAFE_NO_PAD.encode(sha2::Sha256::digest(verifier.as_bytes()));
    Pkce {
        verifier,
        challenge,
    }
}

/// The `$Config` object Microsoft's login pages embed (2FA research §5).
#[derive(Deserialize)]
pub(crate) struct EstsConfig {
    pub pgid: Option<String>,
    #[serde(rename = "urlPost")]
    pub url_post: Option<String>,
    #[serde(rename = "sCtx")]
    pub ctx: Option<String>,
    #[serde(rename = "sFT")]
    pub flow_token: Option<String>,
    pub canary: Option<String>,
    #[serde(rename = "strServiceExceptionMessage")]
    pub error: Option<String>,
    #[serde(rename = "apiCanary")]
    pub api_canary: Option<String>,
    #[serde(rename = "correlationId")]
    pub correlation_id: Option<String>,
    #[serde(rename = "sPOST_Username")]
    pub username: Option<String>,
    #[serde(rename = "urlBeginAuth")]
    pub url_begin_auth: Option<String>,
    #[serde(rename = "urlEndAuth")]
    pub url_end_auth: Option<String>,
    #[serde(rename = "arrUserProofs", default)]
    pub proofs: Vec<UserProof>,
    pub hpgid: Option<serde_json::Value>,
    pub hpgact: Option<serde_json::Value>,
}

/// One registered sign-in method on a `ConvergedTFA` page.
#[derive(Deserialize)]
pub(crate) struct UserProof {
    #[serde(rename = "authMethodId")]
    pub auth_method_id: String,
    #[serde(rename = "isDefault", default)]
    pub is_default: bool,
}

fn ests_config(html: &str) -> Option<EstsConfig> {
    let start = html.find("$Config=")? + "$Config=".len();
    serde_json::Deserializer::from_str(&html[start..])
        .into_iter::<EstsConfig>()
        .next()?
        .ok()
}

/// A `form_post` back to our redirect URI: the authorization code (or an OAuth error).
fn code_form(page: &Page, client: &EntraClient) -> Result<Option<String>, AuthError> {
    for form in parse_forms(&page.body) {
        let Ok(target) = form.target(&page.url) else {
            continue;
        };
        if target.origin() != client.redirect_uri.origin()
            || target.path() != client.redirect_uri.path()
        {
            continue;
        }
        if let Some(err) = form.get("error") {
            return Err(AuthError::Entra(format!(
                "{err}: {}",
                form.get("error_description").unwrap_or("")
            )));
        }
        if let Some(code) = form.get("code") {
            return Ok(Some(code.to_owned()));
        }
    }
    Ok(None)
}

pub async fn authorize<H: MfaHandler>(
    http: &Http,
    ep: &Endpoints,
    client: &EntraClient,
    login_hint: &str,
    mode: &Mode<'_, H>,
) -> Result<TokenSet, AuthError> {
    let pk = pkce();
    let mut url = ep.entra_path("authorize");
    url.query_pairs_mut()
        .append_pair("client_id", &client.client_id)
        .append_pair("response_type", "code")
        .append_pair("redirect_uri", client.redirect_uri.as_str())
        .append_pair("scope", &client.scope)
        .append_pair("code_challenge", &pk.challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("response_mode", "form_post")
        .append_pair("login_hint", login_hint);
    let mut page = http.get(&url).await?;
    // One Entra 2FA round per authorize: a second `ConvergedTFA` page means the first did not
    // take; starting another BeginAuth would send the student a second push.
    let mut tfa_done = false;

    for _ in 0..MAX_STEPS {
        if let Some(code) = code_form(&page, client)? {
            return token_request(
                http,
                ep,
                client,
                vec![
                    ("grant_type".into(), "authorization_code".into()),
                    ("code".into(), code),
                    ("redirect_uri".into(), client.redirect_uri.to_string()),
                    ("code_verifier".into(), pk.verifier),
                ],
            )
            .await;
        }
        if is_adfs(&page.url) {
            page = adfs::complete(http, page, mode).await?;
            continue;
        }
        if let Some(cfg) = ests_config(&page.body) {
            if let Some(err) = cfg.error.as_ref().filter(|e| !e.is_empty()) {
                return Err(AuthError::Entra(err.clone()));
            }
            let pgid = cfg.pgid.clone().unwrap_or_default();
            let mut fields: Vec<(String, String)> = match pgid.as_str() {
                "CmsiInterrupt" => vec![
                    ("ContinueAuth".into(), "true".into()),
                    ("iscsrfspeedbump".into(), "false".into()),
                ],
                "KmsiInterrupt" => vec![
                    ("LoginOptions".into(), "1".into()),
                    ("type".into(), "28".into()),
                ],
                // any other page (2FA, registration, sign-in) needs the user
                _ => match mode {
                    Mode::Silent => return Err(AuthError::LoginRequired),
                    Mode::Interactive { handler, opts, .. } => match pgid.as_str() {
                        "ConvergedTFA" if tfa_done => {
                            return Err(site_changed(
                                &page,
                                "Microsoft asked for 2FA again after it was completed",
                            ));
                        }
                        "ConvergedTFA" => {
                            tfa_done = true;
                            page =
                                entra_mfa::converged_tfa(http, &page, &cfg, *handler, opts).await?;
                            continue;
                        }
                        "ConvergedProofUpRedirect" => {
                            return Err(AuthError::MfaNotRegistered(
                                "Microsoft asks to register more sign-in information".into(),
                            ));
                        }
                        _ => {
                            return Err(site_changed(
                                &page,
                                format!("unexpected Microsoft page {pgid}"),
                            ));
                        }
                    },
                },
            };
            fields.push(("ctx".into(), cfg.ctx.clone().unwrap_or_default()));
            fields.push((
                "flowToken".into(),
                cfg.flow_token.clone().unwrap_or_default(),
            ));
            fields.push(("canary".into(), cfg.canary.clone().unwrap_or_default()));
            let target = page.url.join(cfg.url_post.as_deref().unwrap_or_default())?;
            page = http.post_form(&target, &fields).await?;
            continue;
        }
        if find_autopost(&page.body).is_some() {
            page = http.follow_autoposts(page).await?;
            continue;
        }
        return Err(site_changed(&page, "unrecognised Microsoft login page"));
    }
    Err(site_changed(&page, "Microsoft login did not finish"))
}

pub async fn refresh(
    http: &Http,
    ep: &Endpoints,
    client: &EntraClient,
    refresh_token: &str,
) -> Result<TokenSet, AuthError> {
    let mut set = token_request(
        http,
        ep,
        client,
        vec![
            ("grant_type".into(), "refresh_token".into()),
            ("refresh_token".into(), refresh_token.into()),
        ],
    )
    .await?;
    // Entra does not always rotate the refresh token; keep the one we have.
    if set.refresh_token.is_none() {
        set.refresh_token = Some(refresh_token.to_string());
    }
    Ok(set)
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: Option<String>,
    refresh_token: Option<String>,
    expires_in: Option<u64>,
    scope: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
}

async fn token_request(
    http: &Http,
    ep: &Endpoints,
    client: &EntraClient,
    mut fields: Vec<(String, String)>,
) -> Result<TokenSet, AuthError> {
    fields.push(("client_id".into(), client.client_id.clone()));
    fields.push(("scope".into(), client.scope.clone()));
    let mut req = http.client().post(ep.entra_path("token")).form(&fields);
    if let Some(origin) = &client.origin {
        req = req.header(reqwest::header::ORIGIN, origin);
    }
    let resp: TokenResponse = req.send().await?.json().await?;
    match resp.access_token {
        Some(access_token) => Ok(TokenSet {
            access_token,
            refresh_token: resp.refresh_token,
            expires_at: now() + resp.expires_in.unwrap_or(3600),
            scope: resp.scope.unwrap_or_default(),
        }),
        None => Err(AuthError::Token(format!(
            "{}: {}",
            resp.error.unwrap_or_default(),
            resp.error_description.unwrap_or_default()
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_redacts_tokens() {
        let t = TokenSet {
            access_token: "SECRET-ACCESS".into(),
            refresh_token: Some("SECRET-REFRESH".into()),
            expires_at: 42,
            scope: "sc".into(),
        };
        let d = format!("{t:?}");
        assert!(
            !d.contains("SECRET-ACCESS") && !d.contains("SECRET-REFRESH"),
            "{d}"
        );
        assert!(
            d.contains("<redacted>") && d.contains("42") && d.contains("sc"),
            "{d}"
        );
    }
}
