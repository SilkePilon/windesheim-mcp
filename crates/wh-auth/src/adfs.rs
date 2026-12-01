//! Drive the ADFS login (spec §3.1): password → choose Azure MFA → number matching (poll) or
//! verification code → SSO auto-post.

use std::future::Future;
use std::time::{Duration, Instant};

use wh_http::{Http, Page};

use crate::adfs_page::{AdfsPage, classify};
use crate::error::AuthError;

const MAX_STEPS: usize = 200;

#[derive(Clone)]
pub struct Credentials {
    pub username: String,
    pub password: String,
}

impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Credentials")
            .field("username", &self.username)
            .field("password", &"<redacted>")
            .finish()
    }
}

/// How the user takes part in 2FA.
pub trait MfaHandler: Send + Sync {
    /// Called once with the number to enter in Microsoft Authenticator.
    fn on_number(&self, number: &str);
    /// Ask for a 6-digit verification code; `None` when it cannot be obtained.
    fn ask_code(&self) -> impl Future<Output = Option<String>> + Send;
}

/// For silent re-authentication: never interacts.
pub struct NoInteraction;

impl MfaHandler for NoInteraction {
    fn on_number(&self, _number: &str) {}

    async fn ask_code(&self) -> Option<String> {
        None
    }
}

#[derive(Debug, Clone)]
pub struct AdfsOptions {
    pub poll_interval: Duration,
    pub timeout: Duration,
    pub max_code_attempts: u32,
}

impl Default for AdfsOptions {
    fn default() -> Self {
        Self {
            poll_interval: Duration::from_secs(3),
            timeout: Duration::from_secs(150),
            max_code_attempts: 3,
        }
    }
}

pub enum Mode<'a, H: MfaHandler> {
    /// Only accept an existing ADFS SSO session; anything else is `LoginRequired`.
    Silent,
    Interactive {
        creds: &'a Credentials,
        handler: &'a H,
        opts: &'a AdfsOptions,
    },
}

/// Take an ADFS page to the end of the SSO hand-off and return the page after it.
pub async fn complete<H: MfaHandler>(
    http: &Http,
    page: Page,
    mode: &Mode<'_, H>,
) -> Result<Page, AuthError> {
    let Mode::Interactive {
        creds,
        handler,
        opts,
    } = mode
    else {
        return match classify(&page.body) {
            AdfsPage::Done => Ok(http.follow_autoposts(page).await?),
            _ => Err(AuthError::LoginRequired),
        };
    };
    let deadline = Instant::now() + opts.timeout;
    let mut page = page;
    let mut sent_password = false;
    let mut last_was_credentials = false;
    let mut announced = false;
    let mut code_attempts = 0;

    for _ in 0..MAX_STEPS {
        if Instant::now() >= deadline {
            return Err(AuthError::MfaTimeout(opts.timeout.as_secs()));
        }
        match classify(&page.body) {
            AdfsPage::Done => return Ok(http.follow_autoposts(page).await?),
            AdfsPage::Credentials(mut form) => {
                if sent_password {
                    return Err(AuthError::WrongPassword(
                        "the login form was shown again".into(),
                    ));
                }
                form.set("UserName", &creds.username);
                form.set("Password", &creds.password);
                form.set("AuthMethod", "FormsAuthentication");
                form.set("Kmsi", "true");
                sent_password = true;
                last_was_credentials = true;
                page = http.submit(&page.url, &form).await?;
            }
            AdfsPage::MethodChoice(mut form) => {
                last_was_credentials = false;
                form.set("AuthMethod", "AzureMfaAuthentication");
                page = http.submit(&page.url, &form).await?;
            }
            AdfsPage::MfaNumber { number, form } => {
                last_was_credentials = false;
                if !announced {
                    handler.on_number(&number);
                    announced = true;
                }
                tokio::time::sleep(opts.poll_interval).await;
                page = http.submit(&page.url, &form).await?;
            }
            AdfsPage::MfaCode {
                mut form,
                field,
                error,
            } => {
                if code_attempts >= opts.max_code_attempts {
                    return Err(AuthError::MfaDenied(
                        error.unwrap_or_else(|| "verification code rejected".into()),
                    ));
                }
                code_attempts += 1;
                last_was_credentials = false;
                let left = deadline.saturating_duration_since(Instant::now());
                let code = match tokio::time::timeout(left, handler.ask_code()).await {
                    Err(_) => return Err(AuthError::MfaTimeout(opts.timeout.as_secs())),
                    Ok(None) => return Err(AuthError::CodeUnavailable),
                    Ok(Some(code)) => code,
                };
                form.set(&field, code.split_whitespace().collect::<String>());
                page = http.submit(&page.url, &form).await?;
            }
            AdfsPage::Error(msg) => {
                return Err(if last_was_credentials {
                    AuthError::WrongPassword(msg)
                } else {
                    AuthError::MfaDenied(msg)
                });
            }
            AdfsPage::Unknown => {
                return Err(AuthError::SiteChanged {
                    url: crate::error::safe_url(&page.url),
                    detail: "unrecognised ADFS page".into(),
                });
            }
        }
    }
    Err(AuthError::SiteChanged {
        url: crate::error::safe_url(&page.url),
        detail: format!("ADFS did not finish after {MAX_STEPS} steps"),
    })
}
