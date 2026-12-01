//! Structured tool results (`outputSchema` + `structuredContent`).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use wh_auth::MfaPrompt;
use wh_session::{SourceState, SourceStatus, Status};

use crate::job::Progress;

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
                ..Self::new(LoginState::Done, "Logged in to Windesheim.")
            },
            Progress::Finished(Err(error)) => Self {
                error: Some(error.clone()),
                ..Self::new(LoginState::Failed, format!("Login failed: {error}"))
            },
        }
    }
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
        let needs_login = status
            .sources
            .iter()
            .any(|s| s.state == SourceState::LoginRequired);
        Self {
            account: status.account.clone(),
            logged_in_at: status.logged_in_at,
            login_in_progress: false,
            sources: status.sources.iter().map(SourceOut::from).collect(),
            message: if needs_login {
                "Some sources need a login with 2FA: call `login`.".into()
            } else {
                "Every source works or renews without 2FA.".into()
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
                    crate::job::OTHER_PROCESS_LOGIN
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
}
