//! Drive the ADFS login (spec §3.1, 2FA research §3): password → choose Azure MFA → wait for
//! Authenticator / a phone call (poll) or enter a verification code → SSO auto-post.

use std::future::Future;
use std::time::{Duration, Instant};

use url::Url;
use wh_http::{Form, Http, Page};

use crate::adfs_page::{AZURE_MFA, AdfsPage, SURF_SECURE_ID, auth_options, classify, mfa_complete};
use crate::error::{AuthError, site_changed};

const MAX_STEPS: usize = 200;

/// Where users fix a missing or unusable 2FA method.
pub const SECURITY_INFO_URL: &str = "https://mysignins.microsoft.com/security-info";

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

/// What the user has to do while the login waits for a second factor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MfaPrompt {
    /// Enter this number in Microsoft Authenticator and approve.
    Number(String),
    /// Approve the sign-in in Microsoft Authenticator (no number to enter).
    Approve { instructions: Option<String> },
    /// Answer the phone call and confirm (press #).
    Call { instructions: Option<String> },
}

/// How the user takes part in 2FA.
pub trait MfaHandler: Send + Sync {
    /// The user must act in Microsoft Authenticator or on the phone. Called again whenever the
    /// prompt changes (e.g. a new number).
    fn on_prompt(&self, prompt: &MfaPrompt);
    /// Ask for a verification code (authenticator app, hardware token or SMS). `instructions` is
    /// the page's own text, or the error after a wrong code. `None` when no code can be obtained.
    fn ask_code(&self, instructions: Option<&str>) -> impl Future<Output = Option<String>> + Send;
}

/// For silent re-authentication: never interacts.
pub struct NoInteraction;

impl MfaHandler for NoInteraction {
    fn on_prompt(&self, _prompt: &MfaPrompt) {}

    async fn ask_code(&self, _instructions: Option<&str>) -> Option<String> {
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

/// The SURFsecureID gateway (employees' second factor), reached through an ADFS auto-post.
pub fn is_surf_secure_id(url: &Url) -> bool {
    url.host_str() == Some("sa-gw.surfconext.nl") || url.path().starts_with("/second-factor-only/")
}

pub fn unsupported_surf_secure_id() -> AuthError {
    AuthError::UnsupportedSecondFactor {
        method: "SURFsecureID".into(),
        hint: "the SURFsecureID second factor for employee accounts needs a browser; log in with \
               a student account that uses Microsoft Authenticator"
            .into(),
    }
}

/// Follow the SSO hand-off; refuse the SURFsecureID gateway.
async fn finish(http: &Http, page: Page) -> Result<Page, AuthError> {
    let page = http.follow_autoposts(page).await?;
    if is_surf_secure_id(&page.url) {
        return Err(unsupported_surf_secure_id());
    }
    Ok(page)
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
            AdfsPage::Done => finish(http, page).await,
            _ => Err(AuthError::LoginRequired),
        };
    };
    let debug = std::env::var_os(DEBUG_ENV).is_some();
    let deadline = Instant::now() + opts.timeout;
    let mut page = page;
    let mut sent_password = false;
    let mut last_was_credentials = false;
    let mut method_chosen = false;
    // set once the user was asked to act (prompt shown or code asked)
    let mut mfa_started = false;
    let mut announced: Option<MfaPrompt> = None;
    let mut code_attempts = 0;
    let mut polled = false;
    // Set right after the approved sign-in was submitted; ADFS must not show the wait page again.
    let mut completion_sent = false;
    // The wait page's form as the browser keeps it while polling: only its Context follows the
    // poll responses (the page's script copies `#context`, nothing else).
    let mut mfa_form: Option<Form> = None;

    for _ in 0..MAX_STEPS {
        if Instant::now() >= deadline {
            return Err(AuthError::MfaTimeout(opts.timeout.as_secs()));
        }
        if is_surf_secure_id(&page.url) {
            return Err(unsupported_surf_secure_id());
        }
        let kind = classify(&page.body);
        let from_poll = std::mem::take(&mut polled);
        let after_completion = std::mem::take(&mut completion_sent);
        if debug {
            debug_line(&kind, &page, from_poll);
        }
        match kind {
            AdfsPage::Done => return finish(http, page).await,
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
                if mfa_started {
                    // ADFS drops back to the method choice when the push was denied or expired
                    return Err(AuthError::MfaDenied(
                        "the 2FA request was denied or expired (ADFS returned to the method choice)"
                            .into(),
                    ));
                }
                if method_chosen {
                    return Err(site_changed(
                        &page,
                        "ADFS showed the 2FA method choice again before any 2FA step",
                    ));
                }
                let options = auth_options(&page.body);
                if !options.is_empty() && !options.iter().any(|o| o == AZURE_MFA) {
                    return Err(if options.iter().any(|o| o == SURF_SECURE_ID) {
                        unsupported_surf_secure_id()
                    } else {
                        AuthError::UnsupportedSecondFactor {
                            method: options.join(", "),
                            hint: format!(
                                "only Microsoft Authenticator (Azure MFA) is supported; check \
                                 your sign-in methods at {SECURITY_INFO_URL}"
                            ),
                        }
                    });
                }
                form.set("AuthMethod", AZURE_MFA);
                method_chosen = true;
                page = http.submit(&page.url, &form).await?;
            }
            AdfsPage::MfaWait { prompt, form } => {
                last_was_credentials = false;
                mfa_started = true;
                if after_completion {
                    // one completion submit per MFA round; resubmitting would loop without pause
                    return Err(site_changed(
                        &page,
                        "ADFS showed the 2FA wait page again after the approved sign-in was \
                         submitted",
                    ));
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
                if announced.as_ref() != Some(&prompt) {
                    handler.on_prompt(&prompt);
                    announced = Some(prompt);
                }
                tokio::time::sleep(opts.poll_interval).await;
                // Poll like the page's script: only AuthMethod and Context, to the page URL.
                // Re-submitting the full form would start a new MFA attempt (a new push).
                let poll = [
                    (
                        "AuthMethod".to_owned(),
                        base.get("AuthMethod").unwrap_or(AZURE_MFA).to_owned(),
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
                instructions,
            } => {
                if code_attempts >= opts.max_code_attempts {
                    return Err(AuthError::MfaDenied(
                        error.unwrap_or_else(|| "verification code rejected".into()),
                    ));
                }
                code_attempts += 1;
                last_was_credentials = false;
                mfa_started = true;
                let left = deadline.saturating_duration_since(Instant::now());
                let hint = error.as_deref().or(instructions.as_deref());
                let code = match tokio::time::timeout(left, handler.ask_code(hint)).await {
                    Err(_) => return Err(AuthError::MfaTimeout(opts.timeout.as_secs())),
                    Ok(None) => return Err(AuthError::CodeUnavailable),
                    Ok(Some(code)) => code.split_whitespace().collect::<String>(),
                };
                // never submit an empty code
                if code.is_empty() {
                    return Err(AuthError::CodeUnavailable);
                }
                // every field of the form (hidden inputs included) plus the code
                form.set(&field, code);
                page = http.submit(&page.url, &form).await?;
            }
            AdfsPage::NotRegistered(msg) => return Err(AuthError::MfaNotRegistered(msg)),
            AdfsPage::ServerError(msg) => return Err(AuthError::AdfsError(msg)),
            AdfsPage::SurfSecureId => return Err(unsupported_surf_secure_id()),
            // also a poll response that carries `#errorText` (the classifier puts the error before
            // the number), so a denied push ends the login instead of polling on
            AdfsPage::Error(msg) => {
                return Err(if !sent_password {
                    // nothing of ours was rejected yet (e.g. a locked account or a server-side
                    // problem shown on the login form): neither a wrong password nor a 2FA denial
                    AuthError::AdfsError(format!(
                        "the login form showed an error before the password was sent: {msg}"
                    ))
                } else if last_was_credentials && !from_poll {
                    AuthError::WrongPassword(msg)
                } else {
                    AuthError::MfaDenied(msg)
                });
            }
            AdfsPage::Unknown => return Err(site_changed(&page, "unrecognised ADFS page")),
        }
    }
    Err(site_changed(
        &page,
        format!("ADFS did not finish after {MAX_STEPS} steps"),
    ))
}

/// Set this environment variable to print one line per login step to stderr.
pub const DEBUG_ENV: &str = "WINDESHEIM_DEBUG_LOGIN";

/// One diagnostic line: step, HTTP status, body length, `#complete`, shown number.
/// Never field values, URLs, cookies or the Context.
fn debug_line(kind: &AdfsPage, page: &Page, polled: bool) {
    let (step, number) = match kind {
        AdfsPage::Credentials(_) => ("Credentials", None),
        AdfsPage::MethodChoice(_) => ("MethodChoice", None),
        AdfsPage::MfaWait { prompt, .. } => {
            let step = if polled { "Poll" } else { "MfaWait" };
            match prompt {
                MfaPrompt::Number(n) => (step, Some(n.as_str())),
                MfaPrompt::Approve { .. } => (step, Some("approve")),
                MfaPrompt::Call { .. } => (step, Some("call")),
            }
        }
        AdfsPage::MfaCode { .. } => ("MfaCode", None),
        AdfsPage::NotRegistered(_) => ("NotRegistered", None),
        AdfsPage::ServerError(_) => ("ServerError", None),
        AdfsPage::SurfSecureId => ("SurfSecureId", None),
        AdfsPage::Done => ("Done", None),
        AdfsPage::Error(_) => ("Error", None),
        AdfsPage::Unknown => ("Unknown", None),
    };
    eprintln!(
        "[{DEBUG_ENV}] step={step} status={} len={} complete={} number={}",
        page.status,
        page.body.len(),
        mfa_complete(&page.body),
        number.unwrap_or("-"),
    );
}
