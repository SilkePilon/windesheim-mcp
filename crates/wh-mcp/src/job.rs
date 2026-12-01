//! The interactive login as a background job inside the server (one at a time): tools start it,
//! wait for its next step and hand it a verification code.

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{Mutex, mpsc, watch};
use tokio::task::JoinHandle;
use wh_auth::{AdfsOptions, MfaHandler, MfaPrompt};
use wh_session::SourceStatus;

use crate::Manager;

/// Where the login is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Progress {
    /// Signing in; nothing for the student to do.
    Working,
    /// The student must act in Authenticator or on the phone.
    Prompt(MfaPrompt),
    /// A verification code is needed (with the page's instructions or the last error).
    CodeRequired(Option<String>),
    /// Done: per-source result, or the error text.
    Finished(Result<Vec<SourceStatus>, String>),
}

/// The 2FA side of a job: publishes prompts, waits for a code from `login_code`/elicitation.
struct JobMfa {
    progress: watch::Sender<Progress>,
    codes: Mutex<mpsc::Receiver<String>>,
    notify: bool,
}

impl MfaHandler for JobMfa {
    fn on_prompt(&self, prompt: &MfaPrompt) {
        self.progress.send_replace(Progress::Prompt(prompt.clone()));
        if self.notify {
            notify(prompt);
        }
    }

    async fn ask_code(&self, instructions: Option<&str>) -> Option<String> {
        self.progress
            .send_replace(Progress::CodeRequired(instructions.map(str::to_owned)));
        self.codes.lock().await.recv().await
    }
}

/// A desktop notification (never stdout: that is the MCP transport).
fn notify(prompt: &MfaPrompt) {
    let (summary, body) = match prompt {
        MfaPrompt::Number(n) => (
            format!("Windesheim 2FA: {n}"),
            format!("Enter {n} in Microsoft Authenticator and approve."),
        ),
        MfaPrompt::Approve { instructions } => (
            "Windesheim 2FA".to_owned(),
            instructions
                .clone()
                .unwrap_or_else(|| "Approve the sign-in in Microsoft Authenticator.".into()),
        ),
        MfaPrompt::Call { instructions } => (
            "Windesheim 2FA: phone call".to_owned(),
            instructions
                .clone()
                .unwrap_or_else(|| "Answer the call from Microsoft and press #.".into()),
        ),
    };
    // D-Bus / OS calls block: keep them off the async worker threads
    tokio::task::spawn_blocking(move || {
        let _ = notify_rust::Notification::new()
            .summary(&summary)
            .body(&body)
            .show();
    });
}

pub struct LoginJob {
    progress: watch::Sender<Progress>,
    codes: mpsc::Sender<String>,
    task: JoinHandle<()>,
}

impl LoginJob {
    /// Start `manager.login` in the background.
    pub fn start(manager: Arc<Manager>, opts: AdfsOptions, notify: bool) -> Self {
        let (progress, _) = watch::channel(Progress::Working);
        let (codes, code_rx) = mpsc::channel(1);
        let mfa = JobMfa {
            progress: progress.clone(),
            codes: Mutex::new(code_rx),
            notify,
        };
        let task = tokio::spawn(async move {
            let result = manager.login(&mfa, &opts).await.map_err(|e| e.to_string());
            mfa.progress.send_replace(Progress::Finished(result));
        });
        Self {
            progress,
            codes,
            task,
        }
    }

    /// The current step; a job whose task ended without a result counts as failed.
    pub fn snapshot(&self) -> Progress {
        let current = self.progress.borrow().clone();
        if !matches!(current, Progress::Finished(_)) && self.task.is_finished() {
            return Progress::Finished(Err("the login stopped unexpectedly".into()));
        }
        current
    }

    pub fn is_finished(&self) -> bool {
        matches!(self.snapshot(), Progress::Finished(_))
    }

    /// Wait until `ready` holds for the step, the job finishes, or `max` has passed; returns the
    /// step at that moment.
    pub async fn wait_until(&self, max: Duration, ready: impl Fn(&Progress) -> bool) -> Progress {
        let mut rx = self.progress.subscribe();
        let deadline = tokio::time::Instant::now() + max;
        loop {
            rx.borrow_and_update();
            let current = self.snapshot();
            if ready(&current) || matches!(current, Progress::Finished(_)) {
                return current;
            }
            // a finished task drops no sender (we hold one), so also wake up now and then
            let tick = (tokio::time::Instant::now() + Duration::from_millis(250)).min(deadline);
            if tokio::time::timeout_at(tick, rx.changed()).await.is_err()
                && tokio::time::Instant::now() >= deadline
            {
                return self.snapshot();
            }
        }
    }

    /// The next step the student has to act on (or the end): skips `Working`.
    pub async fn next_step(&self, max: Duration) -> Progress {
        self.wait_until(max, |p| !matches!(p, Progress::Working))
            .await
    }

    /// Hand a verification code to the waiting login.
    pub fn send_code(&self, code: &str) -> Result<(), String> {
        let code: String = code.split_whitespace().collect();
        if code.is_empty() {
            return Err("the verification code is empty".into());
        }
        if !matches!(self.snapshot(), Progress::CodeRequired(_)) {
            return Err("the login is not asking for a verification code right now".into());
        }
        // `Working` first, so the next wait does not see the old `CodeRequired`
        self.progress.send_replace(Progress::Working);
        self.codes
            .try_send(code)
            .map_err(|_| "the login is not asking for a verification code right now".to_string())
    }
}

impl Drop for LoginJob {
    fn drop(&mut self) {
        self.task.abort();
    }
}
