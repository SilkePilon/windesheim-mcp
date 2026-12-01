//! The rmcp server and its session tools.

use std::sync::Arc;
use std::time::Duration;

use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::model::{Implementation, ServerCapabilities, ServerConfig};
use rmcp::service::{RequestContext, RoleServer};
use rmcp::{ServerHandler, ServiceExt, elicit_safe, schemars, tool, tool_handler, tool_router};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;
use wh_auth::AdfsOptions;
use wh_session::SessionError;

use crate::Manager;
use crate::job::{LoginJob, Progress};
use crate::output::{LoginOutput, LogoutOutput, StatusOutput};

pub const INSTRUCTIONS: &str = "Windesheim (Ans, Brightspace, mijn.windesheim.nl) for the student \
who set up this server. Sessions renew without 2FA whenever possible. When a tool says a login is \
required, call `login`. Its result says what the student must do: enter `number` in Microsoft \
Authenticator (tell them the number right away), approve the sign-in, answer a phone call, or \
give a verification code. Then call `login_wait` until `state` is `done` or `failed` (each call \
waits up to a minute). When `state` is `code_required`, ask the student for the code and call \
`login_code`. Never ask for the Windesheim password: `windesheim-mcp setup` stores it.";

const NO_ACCOUNT: &str =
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
}

impl Default for ServerOptions {
    fn default() -> Self {
        Self {
            adfs: AdfsOptions::default(),
            notify: true,
            step_wait: Duration::from_secs(25),
            wait: Duration::from_secs(60),
        }
    }
}

struct Inner {
    manager: Option<Arc<Manager>>,
    opts: ServerOptions,
    /// The current or last login job of this server.
    job: Mutex<Option<Arc<LoginJob>>>,
}

#[derive(Clone)]
pub struct WhServer {
    tool_router: ToolRouter<WhServer>,
    inner: Arc<Inner>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct CodeArgs {
    /// The verification code from the authenticator app, hardware token or text message.
    pub code: String,
}

#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
pub struct LogoutArgs {
    /// Also remove the stored password (default: keep it).
    #[serde(default)]
    pub forget_password: bool,
}

/// The form asked through elicitation when the login needs a code.
#[derive(Debug, Serialize, Deserialize, schemars::JsonSchema)]
pub struct CodeInput {
    /// Verification code (6 digits)
    pub code: String,
}
elicit_safe!(CodeInput);

#[tool_router]
impl WhServer {
    /// `manager` is `None` when no account is configured (every tool then says to run setup).
    pub fn new(manager: Option<Manager>, opts: ServerOptions) -> Self {
        Self {
            tool_router: Self::tool_router(),
            inner: Arc::new(Inner {
                manager: manager.map(Arc::new),
                opts,
                job: Mutex::new(None),
            }),
        }
    }

    fn manager(&self) -> Result<&Arc<Manager>, String> {
        self.inner
            .manager
            .as_ref()
            .ok_or_else(|| NO_ACCOUNT.to_owned())
    }

    async fn current_job(&self) -> Option<Arc<LoginJob>> {
        self.inner.job.lock().await.clone()
    }

    #[tool(
        description = "Log in to Windesheim with 2FA. Starts the login (or reports the one \
                       already running) and returns as soon as the student has to act: a number \
                       to enter in Microsoft Authenticator, a sign-in to approve, a phone call to \
                       answer, or a verification code. Then call `login_wait`.",
        annotations(
            title = "Log in to Windesheim",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn login(&self, ctx: RequestContext<RoleServer>) -> Result<Json<LoginOutput>, String> {
        let manager = self.manager()?.clone();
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
        // a client with form elicitation asks the student for the code right here
        if let Progress::CodeRequired(instructions) = &step
            && let Some(code) = elicit_code(&ctx, instructions.as_deref()).await
        {
            job.send_code(&code)?;
            step = job.next_step(self.inner.opts.step_wait).await;
        }
        Ok(Json(LoginOutput::from_progress(&step)))
    }

    #[tool(
        description = "Wait (up to a minute) for the running login's next step: done, failed, a \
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
        let start = job.snapshot();
        let step = match start {
            // the student has to act first; waiting would not change anything
            Progress::CodeRequired(_) | Progress::Finished(_) => start,
            _ => {
                job.wait_until(self.inner.opts.wait, |p| {
                    *p != start && !matches!(p, Progress::Working)
                })
                .await
            }
        };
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
            // `root()` sees through an `AfterRenewal` wrapper; its Display keeps the renewal note
            Err(e) if matches!(e.root(), SessionError::LoginInProgress) => {
                Ok(Json(StatusOutput::login_in_progress(manager.account())))
            }
            Err(e) => Err(e.to_string()),
        }
    }

    #[tool(
        description = "Remove the stored Windesheim session. The password stays stored unless \
                       `forget_password` is true.",
        annotations(
            title = "Log out",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn logout(
        &self,
        Parameters(args): Parameters<LogoutArgs>,
    ) -> Result<Json<LogoutOutput>, String> {
        let manager = self.manager()?;
        manager
            .logout(args.forget_password)
            .await
            .map_err(|e| e.to_string())?;
        Ok(Json(LogoutOutput {
            session_removed: true,
            password_forgotten: args.forget_password,
            message: if args.forget_password {
                "Session and stored password removed.".into()
            } else {
                "Session removed; the next tool call needs `login`.".into()
            },
        }))
    }
}

/// Ask the student for the code through the client (form elicitation). `None` when the client
/// cannot, or the student declined: `login_code` remains.
async fn elicit_code(
    ctx: &RequestContext<RoleServer>,
    instructions: Option<&str>,
) -> Option<String> {
    let message = format!(
        "Windesheim asks for a verification code. {}",
        instructions.unwrap_or(
            "Enter the code from your authenticator app, hardware token or text message."
        )
    );
    match ctx.peer.elicit::<CodeInput>(message).await {
        Ok(Some(input)) if !input.code.trim().is_empty() => Some(input.code),
        _ => None,
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for WhServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(
                "windesheim-mcp",
                env!("CARGO_PKG_VERSION"),
            ))
            .with_instructions(INSTRUCTIONS.to_owned())
    }
}

/// Serve on stdin/stdout until the client disconnects. Nothing else may write to stdout.
pub async fn serve_stdio(
    manager: Option<Manager>,
    opts: ServerOptions,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let running = WhServer::new(manager, opts)
        .serve(rmcp::transport::stdio())
        .await?;
    running.waiting().await?;
    Ok(())
}
