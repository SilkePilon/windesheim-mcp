//! Structured tool results (`outputSchema` + `structuredContent`).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use wh_auth::MfaPrompt;
use wh_session::{SourceState, SourceStatus, Status};

use crate::job::Progress;

/// Text from a site (Ans, Brightspace) or the file system in a message: quoted, with quotes and
/// control characters escaped, so it cannot pass for the message's own words.
pub fn quoted(text: &str) -> String {
    format!("{text:?}")
}

/// How a write tool call ended (every source's write tools).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WriteState {
    /// Done on the site (Ans or Brightspace).
    Done,
    /// Nothing was done: a confirmation code is on the student's screen. Show `summary`, ask the
    /// student for the code, and call the tool again with the same arguments and the code as
    /// `confirm_token`.
    ConfirmationRequired,
    /// The student did not confirm; nothing was done.
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LoginState {
    /// No login is running in this server.
    Idle,
    /// Signing in; nothing to do yet.
    Working,
    /// The student enters `number` in Microsoft Authenticator and approves.
    ApproveNumber,
    /// The student approves the sign-in in Microsoft Authenticator.
    Approve,
    /// The student answers the phone call and presses #.
    AnswerCall,
    /// A verification code is needed: call `login_code`.
    CodeRequired,
    /// Every source already works or renews without 2FA; no login was started.
    AlreadyLoggedIn,
    Done,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SourceStateOut {
    Active,
    /// The session renews without 2FA.
    Renewable,
    LoginRequired,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SourceOut {
    /// `ans`, `brightspace` or `mijn`.
    pub source: String,
    pub state: SourceStateOut,
    /// The error, for state `error`.
    pub message: Option<String>,
}

impl From<&SourceStatus> for SourceOut {
    fn from(s: &SourceStatus) -> Self {
        let (state, message) = match &s.state {
            SourceState::Active => (SourceStateOut::Active, None),
            SourceState::Renewable => (SourceStateOut::Renewable, None),
            SourceState::LoginRequired => (SourceStateOut::LoginRequired, None),
            SourceState::Error { message } => (SourceStateOut::Error, Some(message.clone())),
        };
        Self {
            source: s.source.as_str().to_owned(),
            state,
            message,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LoginOutput {
    pub state: LoginState,
    /// The number to enter in Microsoft Authenticator (state `approve_number`).
    pub number: Option<String>,
    /// Windesheim's or Microsoft's own instruction text, when there is one.
    pub instructions: Option<String>,
    /// Per source, once the login is done.
    pub sources: Vec<SourceOut>,
    /// What went wrong (state `failed`).
    pub error: Option<String>,
    /// What to tell the student and what to call next.
    pub message: String,
}

impl LoginOutput {
    fn new(state: LoginState, message: impl Into<String>) -> Self {
        Self {
            state,
            number: None,
            instructions: None,
            sources: Vec::new(),
            error: None,
            message: message.into(),
        }
    }

    pub fn idle() -> Self {
        Self::new(
            LoginState::Idle,
            "No login is running in this server. Call `login` to start one.",
        )
    }

    /// `login` without `force` while every source works: nothing was started.
    pub fn already_logged_in(status: &Status) -> Self {
        Self {
            sources: status.sources.iter().map(SourceOut::from).collect(),
            ..Self::new(
                LoginState::AlreadyLoggedIn,
                "Already logged in: every source works or renews without 2FA, so no login was \
                 started. Call `login` with `force: true` only to log in again with 2FA (that \
                 ends the student's Ans session in the browser).",
            )
        }
    }

    pub fn from_progress(progress: &Progress) -> Self {
        match progress {
            Progress::Working => Self::new(
                LoginState::Working,
                "Signing in to Windesheim. Call `login_wait` for the next step.",
            ),
            Progress::Prompt(MfaPrompt::Number(n)) => Self {
                number: Some(n.clone()),
                ..Self::new(
                    LoginState::ApproveNumber,
                    format!(
                        "Tell the student to open Microsoft Authenticator, enter {n} and approve \
                         (within about a minute). Then call `login_wait`."
                    ),
                )
            },
            Progress::Prompt(MfaPrompt::Approve { instructions }) => Self {
                instructions: instructions.clone(),
                ..Self::new(
                    LoginState::Approve,
                    "Tell the student to approve the sign-in in Microsoft Authenticator. Then \
                     call `login_wait`.",
                )
            },
            Progress::Prompt(MfaPrompt::Call { instructions }) => Self {
                instructions: instructions.clone(),
                ..Self::new(
                    LoginState::AnswerCall,
                    "Tell the student to answer the phone call from Microsoft and press #. Then \
                     call `login_wait`.",
                )
            },
            Progress::CodeRequired(instructions) => Self {
                instructions: instructions.clone(),
                ..Self::new(
                    LoginState::CodeRequired,
                    "Ask the student for the verification code (from the authenticator app, a \
                     hardware token or a text message) and call `login_code` with it.",
                )
            },
            Progress::Finished(Ok(sources)) => Self {
                sources: sources.iter().map(SourceOut::from).collect(),
                ..Self::new(
                    LoginState::Done,
                    match problems(sources) {
                        None => "Logged in to Windesheim; every source works.".to_owned(),
                        Some(p) => {
                            format!("Logged in to Windesheim, but not every source works: {p}")
                        }
                    },
                )
            },
            Progress::Finished(Err(error)) => Self {
                error: Some(error.clone()),
                ..Self::new(LoginState::Failed, format!("Login failed: {error}"))
            },
        }
    }
}

/// The sources that need a login or failed, for a summary message; `None` when every source
/// works or renews without 2FA.
fn problems(sources: &[SourceStatus]) -> Option<String> {
    let names = |want: fn(&SourceState) -> bool| {
        sources
            .iter()
            .filter(|s| want(&s.state))
            .map(|s| s.source.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    let login = names(|s| *s == SourceState::LoginRequired);
    let error = names(|s| matches!(s, SourceState::Error { .. }));
    let mut parts = Vec::new();
    if !login.is_empty() {
        parts.push(format!("needs a login with 2FA: {login} (call `login`)"));
    }
    if !error.is_empty() {
        parts.push(format!("error: {error} (see the source's `message`)"));
    }
    (!parts.is_empty()).then(|| format!("{}.", parts.join("; ")))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StatusOutput {
    pub account: String,
    /// Unix seconds of the last full login with 2FA.
    pub logged_in_at: Option<u64>,
    /// A login is waiting for 2FA; sources are not checked meanwhile.
    pub login_in_progress: bool,
    pub sources: Vec<SourceOut>,
    pub message: String,
}

impl StatusOutput {
    pub fn from_status(status: &Status) -> Self {
        Self {
            account: status.account.clone(),
            logged_in_at: status.logged_in_at,
            login_in_progress: false,
            sources: status.sources.iter().map(SourceOut::from).collect(),
            message: match problems(&status.sources) {
                None => "Every source works or renews without 2FA.".into(),
                Some(p) => format!("Not every source works: {p}"),
            },
        }
    }

    /// `own`: this server's own login job is running; otherwise another process holds the login.
    pub fn login_in_progress(account: &str, own: bool) -> Self {
        Self {
            account: account.to_owned(),
            logged_in_at: None,
            login_in_progress: true,
            sources: Vec::new(),
            message: if own {
                "A login is waiting for 2FA; call `login_wait`.".into()
            } else {
                format!(
                    "Sources are not checked: {}.",
                    crate::errors::OTHER_PROCESS_LOGIN
                )
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LogoutOutput {
    /// A stored session existed and was removed (`false`: there was none).
    pub session_removed: bool,
    pub password_forgotten: bool,
    pub message: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use wh_session::Source;

    #[test]
    fn progress_maps_to_login_output() {
        let out = LoginOutput::from_progress(&Progress::Prompt(MfaPrompt::Number("79".into())));
        assert_eq!(out.state, LoginState::ApproveNumber);
        assert_eq!(out.number.as_deref(), Some("79"));
        assert!(out.message.contains("enter 79"), "{}", out.message);

        let out = LoginOutput::from_progress(&Progress::CodeRequired(Some("sms".into())));
        assert_eq!(out.state, LoginState::CodeRequired);
        assert_eq!(out.instructions.as_deref(), Some("sms"));
        assert!(out.message.contains("login_code"));

        let out = LoginOutput::from_progress(&Progress::Finished(Ok(vec![SourceStatus {
            source: Source::Mijn,
            state: SourceState::Error {
                message: "boom".into(),
            },
        }])));
        assert_eq!(out.state, LoginState::Done);
        assert_eq!(
            out.sources,
            vec![SourceOut {
                source: "mijn".into(),
                state: SourceStateOut::Error,
                message: Some("boom".into())
            }]
        );

        let out = LoginOutput::from_progress(&Progress::Finished(Err("denied".into())));
        assert_eq!(out.state, LoginState::Failed);
        assert_eq!(out.error.as_deref(), Some("denied"));

        let json = serde_json::to_value(LoginOutput::idle()).unwrap();
        assert_eq!(json["state"], "idle");
    }

    fn src(source: Source, state: SourceState) -> SourceStatus {
        SourceStatus { source, state }
    }

    fn err(message: &str) -> SourceState {
        SourceState::Error {
            message: message.into(),
        }
    }

    fn status(sources: Vec<SourceStatus>) -> Status {
        Status {
            account: "a".into(),
            logged_in_at: None,
            sources,
        }
    }

    #[test]
    fn summaries_name_the_sources_that_do_not_work() {
        let fine = vec![
            src(Source::Ans, SourceState::Active),
            src(Source::Brightspace, SourceState::Renewable),
            src(Source::Mijn, SourceState::Active),
        ];
        let msg = StatusOutput::from_status(&status(fine.clone())).message;
        assert_eq!(msg, "Every source works or renews without 2FA.");
        let msg = LoginOutput::from_progress(&Progress::Finished(Ok(fine))).message;
        assert_eq!(msg, "Logged in to Windesheim; every source works.");

        let mixed = vec![
            src(Source::Ans, SourceState::Active),
            src(Source::Brightspace, err("boom")),
            src(Source::Mijn, SourceState::LoginRequired),
        ];
        let msg = StatusOutput::from_status(&status(mixed.clone())).message;
        assert!(!msg.contains("Every source works"), "{msg}");
        assert!(msg.contains("login with 2FA: mijn"), "{msg}");
        assert!(msg.contains("error: brightspace"), "{msg}");
        assert!(msg.contains("`login`"), "{msg}");

        let msg = LoginOutput::from_progress(&Progress::Finished(Ok(mixed))).message;
        assert!(msg.contains("not every source works"), "{msg}");
        assert!(msg.contains("error: brightspace"), "{msg}");
        assert!(msg.contains("login with 2FA: mijn"), "{msg}");

        // only errors: no advice to log in again
        let errors = vec![
            src(Source::Ans, SourceState::Active),
            src(Source::Brightspace, err("x")),
            src(Source::Mijn, err("y")),
        ];
        let msg = StatusOutput::from_status(&status(errors)).message;
        assert!(msg.contains("error: brightspace, mijn"), "{msg}");
        assert!(!msg.contains("login with 2FA"), "{msg}");
    }
}
