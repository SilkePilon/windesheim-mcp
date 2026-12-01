//! The interactive login as a background job inside the server (one at a time): tools start it,
//! wait for its next step and hand it a verification code.

use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use tokio::sync::{Mutex, mpsc, watch};
use tokio::task::JoinHandle;
use wh_auth::{AdfsOptions, MfaHandler, MfaPrompt};
use wh_session::{SessionError, SourceStatus};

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

/// A step with a counter that grows on every change (so equal steps in a row stay distinct).
#[derive(Debug, Clone)]
struct Step {
    seq: u64,
    progress: Progress,
}

fn publish(tx: &watch::Sender<Step>, progress: Progress) {
    tx.send_modify(|step| {
        step.seq += 1;
        step.progress = progress;
    });
}

/// The error text of a failed login. `LoginInProgress` here means another process holds the
/// login lock (this server runs one job at a time).
pub fn login_error_text(e: &SessionError) -> String {
    match e.root() {
        SessionError::LoginInProgress => OTHER_PROCESS_LOGIN.to_owned(),
        _ => e.to_string(),
    }
}

/// Advice when the login lock is held by another windesheim-mcp process.
pub const OTHER_PROCESS_LOGIN: &str = "another windesheim-mcp process is logging in right now; \
finish the 2FA there (terminal or another app), then call `status`";

/// The 2FA side of a job: publishes prompts, waits for a code from `login_code`/elicitation.
pub struct JobMfa {
    progress: watch::Sender<Step>,
    codes: Mutex<mpsc::Receiver<String>>,
    notify: bool,
}

impl MfaHandler for JobMfa {
    fn on_prompt(&self, prompt: &MfaPrompt) {
        publish(&self.progress, Progress::Prompt(prompt.clone()));
        if self.notify {
            notify(prompt);
        }
    }

    async fn ask_code(&self, instructions: Option<&str>) -> Option<String> {
        publish(
            &self.progress,
            Progress::CodeRequired(instructions.map(str::to_owned)),
        );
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
    progress: watch::Sender<Step>,
    codes: mpsc::Sender<String>,
    task: JoinHandle<()>,
    /// The `seq` of the last step handed to a client.
    reported: AtomicU64,
}

impl LoginJob {
    /// Start `manager.login` in the background.
    pub fn start(manager: Arc<Manager>, opts: AdfsOptions, notify: bool) -> Self {
        Self::start_with(notify, move |mfa| async move {
            manager
                .login(&*mfa, &opts)
                .await
                .map_err(|e| login_error_text(&e))
        })
    }

    /// Start a job around any login routine (tests use a scripted one).
    pub fn start_with<F, Fut>(notify: bool, run: F) -> Self
    where
        F: FnOnce(Arc<JobMfa>) -> Fut,
        Fut: Future<Output = Result<Vec<SourceStatus>, String>> + Send + 'static,
    {
        let (progress, _) = watch::channel(Step {
            seq: 1,
            progress: Progress::Working,
        });
        let (codes, code_rx) = mpsc::channel(1);
        let mfa = Arc::new(JobMfa {
            progress: progress.clone(),
            codes: Mutex::new(code_rx),
            notify,
        });
        let fut = run(mfa.clone());
        let task = tokio::spawn(async move {
            let result = fut.await;
            publish(&mfa.progress, Progress::Finished(result));
        });
        Self {
            progress,
            codes,
            task,
            reported: AtomicU64::new(0),
        }
    }

    /// The current step with its counter; a job whose task ended without a result counts as
    /// failed.
    fn current(&self) -> Step {
        let current = self.progress.borrow().clone();
        if !matches!(current.progress, Progress::Finished(_)) && self.task.is_finished() {
            return Step {
                seq: current.seq,
                progress: Progress::Finished(Err("the login stopped unexpectedly".into())),
            };
        }
        current
    }

    /// The current step (does not count as reported).
    pub fn snapshot(&self) -> Progress {
        self.current().progress
    }

    /// The current step, for a result that is handed to a client (counts as reported).
    pub fn view(&self) -> Progress {
        self.report(self.current())
    }

    fn report(&self, step: Step) -> Progress {
        self.reported.fetch_max(step.seq, Ordering::SeqCst);
        step.progress
    }

    pub fn is_finished(&self) -> bool {
        matches!(self.snapshot(), Progress::Finished(_))
    }

    /// Wait until `ready` holds for the step, the job finishes, or `max` has passed; returns the
    /// step at that moment (without marking it as reported: see [`Self::view`]).
    pub async fn wait_until(&self, max: Duration, ready: impl Fn(&Progress) -> bool) -> Progress {
        self.wait_step(max, |step| ready(&step.progress))
            .await
            .progress
    }

    async fn wait_step(&self, max: Duration, ready: impl Fn(&Step) -> bool) -> Step {
        let mut rx = self.progress.subscribe();
        let deadline = tokio::time::Instant::now() + max;
        loop {
            rx.borrow_and_update();
            let current = self.current();
            if ready(&current) || matches!(current.progress, Progress::Finished(_)) {
                return current;
            }
            // a finished task drops no sender (we hold one), so also wake up now and then
            let tick = (tokio::time::Instant::now() + Duration::from_millis(250)).min(deadline);
            if tokio::time::timeout_at(tick, rx.changed()).await.is_err()
                && tokio::time::Instant::now() >= deadline
            {
                return self.current();
            }
        }
    }

    /// The next step the student has to act on (or the end): skips `Working`. Counts as reported.
    pub async fn next_step(&self, max: Duration) -> Progress {
        let step = self
            .wait_step(max, |s| !matches!(s.progress, Progress::Working))
            .await;
        self.report(step)
    }

    /// For `login_wait`: a step nobody has seen yet, a pending code request or the end is
    /// returned at once; otherwise wait (at most `max`) for a step newer than the reported one.
    /// Counts as reported.
    pub async fn wait_next(&self, max: Duration) -> Progress {
        let seen = self.reported.load(Ordering::SeqCst);
        let step = self
            .wait_step(max, |s| {
                !matches!(s.progress, Progress::Working)
                    && (s.seq > seen || matches!(s.progress, Progress::CodeRequired(_)))
            })
            .await;
        self.report(step)
    }

    /// Hand a verification code to the waiting login. Only one caller wins: the step moves on
    /// to `Working` in the same atomic update.
    pub fn send_code(&self, code: &str) -> Result<(), String> {
        let code: String = code.split_whitespace().collect();
        if code.is_empty() {
            return Err("the verification code is empty".into());
        }
        let mut asked = None;
        // `Working` first, so the next wait does not see the old `CodeRequired`
        self.progress.send_if_modified(|step| {
            if let Progress::CodeRequired(instructions) = &step.progress {
                asked = Some(instructions.clone());
                step.seq += 1;
                step.progress = Progress::Working;
                true
            } else {
                false
            }
        });
        let Some(instructions) = asked else {
            return Err("the login is not asking for a verification code right now".into());
        };
        if self.codes.try_send(code).is_err() {
            publish(&self.progress, Progress::CodeRequired(instructions));
            return Err("the login is not asking for a verification code right now".into());
        }
        Ok(())
    }
}

impl Drop for LoginJob {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHORT: Duration = Duration::from_millis(80);

    /// A job whose login is a script: prompt a number, ask a code, then finish with `end`.
    fn scripted(end: Result<Vec<SourceStatus>, String>) -> LoginJob {
        LoginJob::start_with(false, move |mfa| async move {
            tokio::time::sleep(Duration::from_millis(20)).await;
            mfa.on_prompt(&MfaPrompt::Number("42".into()));
            tokio::time::sleep(Duration::from_millis(150)).await;
            let _ = mfa.ask_code(Some("sms")).await;
            end
        })
    }

    #[tokio::test]
    async fn steps_are_reported_once_and_wait_returns_unreported_steps_at_once() {
        let job = scripted(Ok(vec![]));
        let first = job.next_step(Duration::from_secs(5)).await;
        assert_eq!(first, Progress::Prompt(MfaPrompt::Number("42".into())));
        // reported: waiting now blocks until the step changes (it does: a code request)
        let next = job.wait_next(Duration::from_secs(5)).await;
        assert_eq!(next, Progress::CodeRequired(Some("sms".into())));
        // a pending code request returns at once, also when reported
        let t = tokio::time::Instant::now();
        assert_eq!(job.wait_next(Duration::from_secs(5)).await, next);
        assert!(t.elapsed() < Duration::from_secs(1));
    }

    #[tokio::test]
    async fn a_step_nobody_has_seen_is_returned_without_waiting() {
        let job = LoginJob::start_with(false, |mfa| async move {
            mfa.on_prompt(&MfaPrompt::Number("7".into()));
            tokio::time::sleep(Duration::from_secs(30)).await;
            Ok(vec![])
        });
        // nobody called next_step: the number was never reported
        tokio::time::sleep(Duration::from_millis(50)).await;
        let t = tokio::time::Instant::now();
        let step = job.wait_next(Duration::from_secs(10)).await;
        assert_eq!(step, Progress::Prompt(MfaPrompt::Number("7".into())));
        assert!(t.elapsed() < Duration::from_secs(1), "{:?}", t.elapsed());
        // now it is reported: the next wait really waits
        let t = tokio::time::Instant::now();
        job.wait_next(SHORT).await;
        assert!(t.elapsed() >= SHORT);
    }

    #[tokio::test]
    async fn a_second_code_is_rejected() {
        let job = scripted(Ok(vec![]));
        job.next_step(Duration::from_secs(5)).await;
        job.wait_next(Duration::from_secs(5)).await; // CodeRequired
        assert!(job.send_code("123 456").is_ok());
        let second = job.send_code("654321");
        assert!(second.is_err(), "{second:?}");
        let done = job.next_step(Duration::from_secs(5)).await;
        assert_eq!(done, Progress::Finished(Ok(vec![])));
    }

    #[tokio::test]
    async fn a_code_without_a_request_is_rejected() {
        let job = LoginJob::start_with(false, |_| async {
            tokio::time::sleep(Duration::from_secs(30)).await;
            Ok(vec![])
        });
        assert!(job.send_code("123456").is_err());
        assert!(job.send_code("  ").is_err());
    }

    #[tokio::test]
    async fn a_stalled_code_request_can_be_left_by_the_job() {
        // the job gives up waiting for a code (e.g. its timeout) while a form is still open
        let job = LoginJob::start_with(false, |mfa| async move {
            let _ = tokio::time::timeout(Duration::from_millis(50), mfa.ask_code(None)).await;
            Err("timed out".into())
        });
        job.wait_until(Duration::from_secs(5), |p| {
            matches!(p, Progress::CodeRequired(_))
        })
        .await;
        let left = job
            .wait_until(Duration::from_secs(5), |p| {
                !matches!(p, Progress::CodeRequired(_))
            })
            .await;
        assert_eq!(left, Progress::Finished(Err("timed out".into())));
    }
}
