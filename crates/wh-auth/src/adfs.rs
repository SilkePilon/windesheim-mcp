//! Drive the ADFS login (spec §3.1): password → choose Azure MFA → number matching (poll) or
//! verification code → SSO auto-post.

use std::future::Future;
use std::time::{Duration, Instant};

use wh_http::{Form, Http, Page};

use crate::adfs_page::{AdfsPage, classify, mfa_complete};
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
    /// Called with the number to enter in Microsoft Authenticator, again whenever ADFS shows a
    /// different one.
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
            // the ADFS page's own script polls every 2500 ms
            poll_interval: Duration::from_millis(2500),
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
    let debug = std::env::var_os(DEBUG_ENV).is_some();
    let deadline = Instant::now() + opts.timeout;
    let mut page = page;
    let mut sent_password = false;
    let mut last_was_credentials = false;
    let mut announced: Option<String> = None;
    let mut code_attempts = 0;
    let mut polled = false;
    // Set right after the approved sign-in was submitted; ADFS must not show the number page again.
    let mut completion_sent = false;
    // The number page's form as the browser keeps it while polling: only its Context follows the
    // poll responses (the page's script copies `#context`, nothing else).
    let mut mfa_form: Option<Form> = None;

    for _ in 0..MAX_STEPS {
        if Instant::now() >= deadline {
            return Err(AuthError::MfaTimeout(opts.timeout.as_secs()));
        }
        let kind = classify(&page.body);
        let from_poll = std::mem::take(&mut polled);
        let after_completion = std::mem::take(&mut completion_sent);
        if debug {
            debug_line(&kind, &page, from_poll);
        }
        match kind {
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
                if after_completion {
                    // one completion submit per MFA round; resubmitting would loop without pause
                    return Err(AuthError::SiteChanged {
                        url: crate::error::safe_url(&page.url),
                        detail: "ADFS showed the 2FA number page again after the approved \
                                 sign-in was submitted"
                            .into(),
                    });
                }
                let mut base = from_poll
                    .then(|| mfa_form.take())
                    .flatten()
                    .unwrap_or_else(|| form.clone());
                if let Some(ctx) = form.get("Context") {
                    base.set("Context", ctx);
                }
                if mfa_complete(&page.body) {
                    // Approved: the script calls `loginForm.submit()` on the original form, so
                    // complete=False and __EVENTTARGET as before, with only the new Context.
                    page = http.submit(&page.url, &base).await?;
                    completion_sent = true;
                    continue;
                }
                if announced.as_deref() != Some(number.as_str()) {
                    handler.on_number(&number);
                    announced = Some(number);
                }
                tokio::time::sleep(opts.poll_interval).await;
                // Poll like the page's script: only AuthMethod and Context, to the page URL.
                // Re-submitting the full form would start a new MFA attempt (a new push).
                let poll = [
                    (
                        "AuthMethod".to_owned(),
                        base.get("AuthMethod")
                            .unwrap_or("AzureMfaAuthentication")
                            .to_owned(),
                    ),
                    (
                        "Context".to_owned(),
                        base.get("Context").unwrap_or_default().to_owned(),
                    ),
                ];
                page = http.post_form(&page.url, &poll).await?;
                polled = true;
                mfa_form = Some(base);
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
            // also a poll response that carries `#errorText` (the classifier puts the error before
            // the number), so a denied push ends the login instead of polling on
            AdfsPage::Error(msg) => {
                return Err(if last_was_credentials && !from_poll {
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

/// Set this environment variable to print one line per login step to stderr.
pub const DEBUG_ENV: &str = "WINDESHEIM_DEBUG_LOGIN";

/// One diagnostic line: step, HTTP status, body length, `#complete`, shown number.
/// Never field values, URLs, cookies or the Context.
fn debug_line(kind: &AdfsPage, page: &Page, polled: bool) {
    let (step, number) = match kind {
        AdfsPage::Credentials(_) => ("Credentials", None),
        AdfsPage::MethodChoice(_) => ("MethodChoice", None),
        AdfsPage::MfaNumber { number, .. } => {
            (if polled { "Poll" } else { "MfaNumber" }, Some(number))
        }
        AdfsPage::MfaCode { .. } => ("MfaCode", None),
        AdfsPage::Done => ("Done", None),
        AdfsPage::Error(_) => ("Error", None),
        AdfsPage::Unknown => ("Unknown", None),
    };
    eprintln!(
        "[{DEBUG_ENV}] step={step} status={} len={} complete={} number={}",
        page.status,
        page.body.len(),
        mfa_complete(&page.body),
        number.map_or("-", String::as_str),
    );
}
