//! The rmcp server and its session tools.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use rmcp::handler::server::router::prompt::PromptRouter;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::model::{Implementation, ServerCapabilities, ServerConfig};
use rmcp::service::{RequestContext, RoleServer};
use rmcp::{
    ServerHandler, ServiceExt, elicit_safe, prompt_handler, schemars, tool, tool_handler,
    tool_router,
};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;
use wh_ans::AnsClient;
use wh_auth::AdfsOptions;
use wh_brightspace::BsClient;
use wh_core::Core;
use wh_mijn::MijnClient;
use wh_session::{SessionError, SourceState};

use crate::confirm::{ConfirmTokens, Notifier};
use crate::errors::session_error_text;
use crate::job::{LoginJob, Progress};
use crate::output::{LoginOutput, LogoutOutput, StatusOutput};
use crate::{DynStore, Manager};

pub const INSTRUCTIONS: &str = "Windesheim (Ans, Brightspace, mijn.windesheim.nl) for the student \
who set up this server. Sessions renew without 2FA whenever possible. When a tool says a login is \
required, call `login`. Its result says what the student must do: enter `number` in Microsoft \
Authenticator (tell them the number right away), approve the sign-in, answer a phone call, or \
give a verification code. Then call `login_wait` until `state` is `done` or `failed` (each call \
waits up to 45 seconds). When `state` is `code_required`, ask the student for the code and call \
`login_code`; a client that supports forms shows the student a code form right away. The number \
also appears as a desktop notification. Never ask for the Windesheim password: `windesheim-mcp \
setup` stores it.

Ans (ans.app, assignments and results): `ans_courses` lists the student's courses, \
`ans_assignments` their assignments with dates and phase (upcoming/open/closed), `ans_result` one \
assignment's state, uploaded files, points per criterion, chosen rubric level, all level \
descriptions and teacher comments, and `ans_download` saves a file (by `upload_id`). Ans allows one \
session per student: when a result has a `notice`, tell the student that their Ans session in the \
browser ended. `ans_upload` and `ans_submit` change Ans: call them only when the student asks. \
`ans_upload` runs right away (an upload is not a submission). For `ans_submit` the student \
confirms in a form, or the result is `confirmation_required` with a `summary`: a 4-digit \
confirmation code then appears on the student's screen. Show the summary, ask the student for the \
code, and call the tool again with the same arguments and the code as `confirm_token`. Never guess \
or invent a code. Submitting is definitive.

Brightspace (leren.windesheim.nl, course content and dropbox folders): `bs_courses` lists the \
student's courses, `bs_content` a course's modules and topics (files and links), \
`bs_assignments` the dropbox folders with due dates, the student's submissions and feedback, \
`bs_grades` released grades, `bs_announcements` the course news, `bs_calendar` the student's \
events in a date range, and `bs_download` saves a file by the `download` reference those tools \
give. Times are local Dutch time. `bs_submit` hands a local file in to a dropbox folder: call it \
only when the student asks; it is confirmed like `ans_submit` (a form, or a code on the student's \
screen) and the student cannot withdraw a submission.

mijn.windesheim.nl (timetable and official results): `schedule` gives the timetable between two \
dates, `study_progress` the ECTS per study, `official_results` the official (Osiris) course and \
test results, and `mijn_news` Windesheim news, announcements and personal messages.

Across sources: `deadlines` lists every deadline (Ans, Brightspace folders and calendar) in a date \
range, `whats_new` what changed since the last call, and `search` finds course files, folders, \
assignments and announcements by title (a file's `reference` goes to `bs_download`). These tools \
answer even when one source fails: `sources` then says which read failed and why (a \
`login_required` read needs `login`). The prompts `weekplanning` and `feedback_samenvatting` \
plan a week and summarise feedback.";

pub const NO_ACCOUNT: &str =
    "no Windesheim account is configured; the student runs `windesheim-mcp setup` in a terminal";

#[derive(Debug, Clone)]
pub struct ServerOptions {
    pub adfs: AdfsOptions,
    /// Show a desktop notification with the 2FA number.
    pub notify: bool,
    /// How long `login` and `login_code` wait for the next step.
    pub step_wait: Duration,
    /// How long one `login_wait` call waits.
    pub wait: Duration,
    /// How long `login` keeps a code form (elicitation) open before it returns `code_required`
    /// (then `login_code` takes the code). Clients time out tool calls, so this stays short.
    pub elicit_wait: Duration,
    /// Where `ans_download` and `bs_download` save files when the call names no directory (default:
    /// `<state_dir>/downloads`).
    pub downloads_dir: Option<PathBuf>,
    /// The current time in Unix seconds, for every source (Ans assignment phases take the local
    /// Dutch time derived from it; Brightspace folder phases, late flags and the default calendar
    /// range take it as it is); tests fix it.
    pub now: fn() -> i64,
    /// How long a write tool's confirmation code stays valid.
    pub confirm_ttl: Duration,
    /// Shows a write tool's confirmation code to the student only, when the client has no forms.
    /// The default shows nothing (no code can be confirmed, so no test pops a real
    /// notification); `serve` sets [`Notifier::desktop`].
    pub confirm_notifier: Notifier,
    /// The server's config directory: `ans_upload` and `bs_submit` refuse files in it, as in the
    /// state dir.
    pub config_dir: Option<PathBuf>,
}

impl Default for ServerOptions {
    fn default() -> Self {
        Self {
            adfs: AdfsOptions::default(),
            notify: true,
            step_wait: Duration::from_secs(25),
            wait: Duration::from_secs(45),
            elicit_wait: Duration::from_secs(50),
            downloads_dir: None,
            now: wh_http::clock::unix_now,
            confirm_ttl: Duration::from_secs(600),
            confirm_notifier: Notifier::unavailable(),
            config_dir: None,
        }
    }
}

pub(crate) struct Inner {
    /// `Err`: why there is no manager (no account, broken config); every tool says so.
    manager: Result<Arc<Manager>, String>,
    /// The Ans client on the same manager.
    pub(crate) ans: Result<AnsClient<DynStore>, String>,
    /// The Brightspace client on the same manager.
    pub(crate) bs: Result<BsClient<DynStore>, String>,
    /// The mijn.windesheim client on the same manager.
    pub(crate) mijn: Result<MijnClient<DynStore>, String>,
    /// The cross-source reads on the clients above.
    pub(crate) core: Result<Core<DynStore>, String>,
    pub(crate) opts: ServerOptions,
    /// One-time confirmation codes of write previews (`ans_submit`, `bs_submit`).
    pub(crate) confirms: ConfirmTokens,
    /// The current or last login job of this server.
    job: Mutex<Option<Arc<LoginJob>>>,
}

#[derive(Clone)]
pub struct WhServer {
    tool_router: ToolRouter<WhServer>,
    prompt_router: PromptRouter<WhServer>,
    pub(crate) inner: Arc<Inner>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct CodeArgs {
    /// The verification code from the authenticator app, hardware token or text message.
    pub code: String,
}

impl std::fmt::Debug for CodeArgs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CodeArgs")
            .field("code", &"<redacted>")
            .finish()
    }
}

#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
pub struct LoginArgs {
    /// Log in again with 2FA even when every source works (default: false). A new login ends
    /// the student's Ans session in the browser.
    #[serde(default)]
    pub force: bool,
}

#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
pub struct LogoutArgs {
    /// Also remove the stored password (default: keep it).
    #[serde(default)]
    pub forget_password: bool,
}

/// The form asked through elicitation when the login needs a code.
#[derive(Serialize, Deserialize, schemars::JsonSchema)]
pub struct CodeInput {
    /// Verification code (6 digits)
    pub code: String,
}
elicit_safe!(CodeInput);

impl std::fmt::Debug for CodeInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CodeInput")
            .field("code", &"<redacted>")
            .finish()
    }
}

#[tool_router(router = session_router)]
impl WhServer {
    /// `manager` is `Err(reason)` when there is no usable account (no account, or a config file
    /// that cannot be read): every tool then returns the reason.
    pub fn new(manager: Result<Manager, String>, opts: ServerOptions) -> Self {
        let manager = manager.map(Arc::new);
        let ans = manager.clone().map(AnsClient::new);
        let bs = manager
            .clone()
            .map(|m| BsClient::new(m).with_clock(opts.now));
        let mijn = manager
            .clone()
            .map(|m| MijnClient::new(m).with_clock(opts.now));
        let core = match (&manager, &ans, &bs, &mijn) {
            (Ok(m), Ok(a), Ok(b), Ok(j)) => {
                Ok(Core::new(a.clone(), b.clone(), j.clone(), m.state_dir()).with_clock(opts.now))
            }
            _ => Err(manager.clone().err().unwrap_or_default()),
        };
        Self {
            // one router per source, combined
            tool_router: Self::session_router()
                + Self::ans_router()
                + Self::bs_router()
                + Self::mijn_router()
                + Self::core_router(),
            prompt_router: Self::prompt_router(),
            inner: Arc::new(Inner {
                ans,
                bs,
                mijn,
                core,
                manager,
                confirms: ConfirmTokens::new(opts.confirm_ttl),
                opts,
                job: Mutex::new(None),
            }),
        }
    }

    pub(crate) fn manager(&self) -> Result<&Arc<Manager>, String> {
        self.inner.manager.as_ref().map_err(Clone::clone)
    }

    /// Whether this server's own login job is running.
    pub(crate) async fn own_login_running(&self) -> bool {
        self.current_job().await.is_some_and(|j| !j.is_finished())
    }

    async fn current_job(&self) -> Option<Arc<LoginJob>> {
        self.inner.job.lock().await.clone()
    }

    #[tool(
        description = "Log in to Windesheim with 2FA. Starts the login (or reports the one \
                       already running) and returns as soon as the student has to act: a number \
                       to enter in Microsoft Authenticator, a sign-in to approve, a phone call to \
                       answer, or a verification code. Then call `login_wait`. When every source \
                       already works it returns `already_logged_in` without a new login, unless \
                       `force` is true.",
        annotations(
            title = "Log in to Windesheim",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn login(
        &self,
        Parameters(args): Parameters<LoginArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> Result<Json<LoginOutput>, String> {
        let manager = self.manager()?.clone();
        // a new login would end the student's Ans session in the browser: not without need
        if !args.force
            && !self.own_login_running().await
            && let Ok(status) = manager.status().await
            && status
                .sources
                .iter()
                .all(|s| matches!(s.state, SourceState::Active | SourceState::Renewable))
        {
            return Ok(Json(LoginOutput::already_logged_in(&status)));
        }
        let job = {
            let mut slot = self.inner.job.lock().await;
            match slot.as_ref() {
                Some(job) if !job.is_finished() => job.clone(),
                _ => {
                    let job = Arc::new(LoginJob::start(
                        manager,
                        self.inner.opts.adfs.clone(),
                        self.inner.opts.notify,
                    ));
                    *slot = Some(job.clone());
                    job
                }
            }
        };
        let mut step = job.next_step(self.inner.opts.step_wait).await;
        // a client with form elicitation asks the student for the code right here, but never
        // longer than the login itself waits for it, nor than `elicit_wait` (clients time out
        // tool calls); after that the result says to use `login_code`
        let elicit_wait = self
            .inner
            .opts
            .elicit_wait
            .min(self.inner.opts.adfs.timeout);
        if let Progress::CodeRequired(instructions) = &step
            && let Some(code) = elicit_code(&ctx, &job, instructions.as_deref(), elicit_wait).await
        {
            // a failed hand-over (the job moved on meanwhile): report the job's real state
            if job.send_code(&code).is_ok() {
                step = job.next_step(self.inner.opts.step_wait).await;
            } else {
                step = job.view();
            }
        } else if matches!(step, Progress::CodeRequired(_)) {
            step = job.view();
        }
        Ok(Json(LoginOutput::from_progress(&step)))
    }

    #[tool(
        description = "Wait (up to 45 seconds) for the running login's next step: done, failed, a \
                       new number, or a verification code to ask for.",
        annotations(
            title = "Wait for the login",
            read_only_hint = true,
            open_world_hint = true
        )
    )]
    async fn login_wait(&self) -> Result<Json<LoginOutput>, String> {
        let Some(job) = self.current_job().await else {
            return Ok(Json(LoginOutput::idle()));
        };
        // a step nobody has seen, a pending code request or the end comes back at once
        let step = job.wait_next(self.inner.opts.wait).await;
        Ok(Json(LoginOutput::from_progress(&step)))
    }

    #[tool(
        description = "Give the running login the verification code the student entered (from \
                       the authenticator app, a hardware token or a text message).",
        annotations(
            title = "Enter the 2FA code",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn login_code(
        &self,
        Parameters(args): Parameters<CodeArgs>,
    ) -> Result<Json<LoginOutput>, String> {
        let job = self
            .current_job()
            .await
            .ok_or("no login is running; call `login` first")?;
        job.send_code(&args.code)?;
        let step = job.next_step(self.inner.opts.step_wait).await;
        Ok(Json(LoginOutput::from_progress(&step)))
    }

    #[tool(
        description = "The configured account and, per source (ans, brightspace, mijn), whether \
                       the session works, renews without 2FA, or needs `login`.",
        annotations(
            title = "Session status",
            read_only_hint = true,
            open_world_hint = true
        )
    )]
    async fn status(&self) -> Result<Json<StatusOutput>, String> {
        let manager = self.manager()?;
        match manager.status().await {
            Ok(status) => Ok(Json(StatusOutput::from_status(&status))),
            // `root()` sees through an `AfterRenewal` wrapper
            Err(e) if matches!(e.root(), SessionError::LoginInProgress) => Ok(Json(
                StatusOutput::login_in_progress(manager.account(), self.own_login_running().await),
            )),
            Err(e) => Err(session_error_text(&e, self.own_login_running().await)),
        }
    }

    #[tool(
        description = "Remove the stored Windesheim session. The password stays stored unless \
                       `forget_password` is true.",
        annotations(
            title = "Log out",
            read_only_hint = false,
            // `forget_password` removes the stored password
            destructive_hint = true,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn logout(
        &self,
        Parameters(args): Parameters<LogoutArgs>,
    ) -> Result<Json<LogoutOutput>, String> {
        let manager = self.manager()?;
        let removed = match manager.logout_reporting(args.forget_password).await {
            Ok(removed) => removed,
            Err(e) => {
                let text = session_error_text(&e, self.own_login_running().await);
                return Err(format!("not logged out: {text}"));
            }
        };
        Ok(Json(LogoutOutput {
            session_removed: removed,
            password_forgotten: args.forget_password,
            message: match (removed, args.forget_password) {
                (true, true) => "Session and stored password removed.".into(),
                (true, false) => "Session removed; the next tool call needs `login`.".into(),
                (false, true) => {
                    "There was no stored session; the stored password is removed.".into()
                }
                (false, false) => "There was no stored session.".into(),
            },
        }))
    }
}

/// Ask the student for the code through the client (form elicitation). `None` when the client
/// cannot, the student declined, the request timed out, or the job left the code request
/// meanwhile (e.g. its own timeout): `login_code` remains.
async fn elicit_code(
    ctx: &RequestContext<RoleServer>,
    job: &LoginJob,
    instructions: Option<&str>,
    max: Duration,
) -> Option<String> {
    let message = format!(
        "Windesheim asks for a verification code. {}",
        instructions.unwrap_or(
            "Enter the code from your authenticator app, hardware token or text message."
        )
    );
    let ask = ctx
        .peer
        .elicit_with_timeout::<CodeInput>(message, Some(max));
    let left = job.wait_until(max, |p| !matches!(p, Progress::CodeRequired(_)));
    tokio::select! {
        answer = ask => match answer {
            Ok(Some(input)) if !input.code.trim().is_empty() => Some(input.code),
            _ => None,
        },
        _ = left => None,
    }
}

#[tool_handler(router = self.tool_router)]
#[prompt_handler(router = self.prompt_router)]
impl ServerHandler for WhServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_prompts()
                .build(),
        )
        .with_server_info(Implementation::new(
            "windesheim-mcp",
            env!("CARGO_PKG_VERSION"),
        ))
        .with_instructions(INSTRUCTIONS.to_owned())
    }
}

/// Serve on stdin/stdout until the client disconnects. Nothing else may write to stdout.
pub async fn serve_stdio(
    manager: Result<Manager, String>,
    opts: ServerOptions,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let running = WhServer::new(manager, opts)
        .serve(rmcp::transport::stdio())
        .await?;
    running.waiting().await?;
    Ok(())
}
