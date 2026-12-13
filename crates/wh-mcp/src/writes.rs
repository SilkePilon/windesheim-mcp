//! Source-neutral parts of every tool: a source client's answer as tool output, the confirmed
//! write (preview → the student's confirmation in a form or by a code on their screen → one
//! write; `ans_submit`, `bs_submit`) and the direct write without confirmation (`ans_upload`:
//! an upload is not a submission).

use std::future::Future;

use rmcp::service::{RequestContext, RoleServer};
use wh_session::{Answer, Outcome, SessionError};

use crate::confirm::{self, ConfirmCode, Decision};
use crate::errors::{SourceError, renewal_notice, session_error_text, with_notice};
use crate::server::WhServer;

/// When the client has no forms and the code cannot be shown to the student either.
pub const NO_WAY_TO_CONFIRM: &str = "no way to show the confirmation code on this system; use \
an MCP client that supports confirmation forms. Nothing was done.";

/// The words of one write tool: its name (`ans_upload`) and the site it changes (`Ans`).
#[derive(Debug, Clone, Copy)]
pub struct WriteTexts {
    pub tool: &'static str,
    pub site: &'static str,
}

/// How a confirmed write ended (an error is the tool's error text).
#[derive(Debug)]
pub enum Written<D> {
    /// The write ran and the site confirmed it.
    Done(D),
    /// The student did not confirm; nothing was done.
    Cancelled,
    /// No form: a code was shown on the student's screen; nothing was done yet.
    ConfirmationRequired {
        expires_in_secs: u64,
        /// What the agent must do now.
        message: String,
    },
}

/// How the student's confirmation came out.
enum Confirmation {
    Given,
    Declined,
    /// No form: a code was shown on the student's screen.
    CodeShown,
}

/// The `message` when the student's confirmation code is needed: what the agent must do.
pub fn confirmation_message(tool: &str, ttl_secs: u64) -> String {
    format!(
        "Nothing was done yet. A confirmation code was shown on the student's screen: show the \
         student `summary` and ask them for the code. Only the student can give it; never guess \
         one. Then call `{tool}` again with the same arguments and the code as `confirm_token` \
         (valid {} minute(s), once).",
        ttl_secs.div_ceil(60)
    )
}

impl WhServer {
    /// A source's answer and the re-login notice, or the tool's error text.
    pub(crate) async fn answer<T, E: SourceError>(
        &self,
        outcome: Outcome<T, E>,
    ) -> Result<(T, Option<String>), String> {
        match outcome {
            Err(e) => Err(session_error_text(&e, self.own_login_running().await)),
            Ok(Answer {
                result: Ok(value),
                renewal,
            }) => Ok((value, renewal_notice(renewal))),
            Ok(Answer {
                result: Err(e),
                renewal,
            }) => Err(e.tool_text(renewal)),
        }
    }

    /// Ask the student to confirm `summary` (the action `fingerprint`), then run `write` once.
    /// `token` is a code the agent passed back; without one the student confirms in a form, or
    /// (no forms) gets a new code on their screen, never in the result. `preview_notice` (a
    /// re-login while reading the preview) is reported in every outcome.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn confirmed_write<D, E, Fut>(
        &self,
        ctx: &RequestContext<RoleServer>,
        texts: WriteTexts,
        token: Option<&str>,
        fingerprint: &str,
        summary: &str,
        preview_notice: Option<String>,
        write: impl FnOnce() -> Fut,
    ) -> Result<(Written<D>, Option<String>), String>
    where
        E: SourceError,
        Fut: Future<Output = Outcome<D, E>>,
    {
        let confirmation = self
            .confirmation(ctx, texts.tool, token, fingerprint, summary)
            .await
            .map_err(|e| with_notice(e, preview_notice.as_deref()))?;
        match confirmation {
            Confirmation::Declined => Ok((Written::Cancelled, preview_notice)),
            Confirmation::CodeShown => {
                let ttl = self.inner.confirms.ttl().as_secs();
                let written = Written::ConfirmationRequired {
                    expires_in_secs: ttl,
                    message: confirmation_message(texts.tool, ttl),
                };
                Ok((written, preview_notice))
            }
            Confirmation::Given => {
                let outcome = write().await;
                // the write may have changed the lists `deadlines` and `whats_new` keep
                if let Ok(core) = &self.inner.core {
                    core.invalidate();
                }
                let (done, notice) = self
                    .write_answer(outcome, texts, true, preview_notice)
                    .await?;
                Ok((Written::Done(done), notice))
            }
        }
    }

    /// Run `write` once without asking the student (they asked for it, and it is not
    /// definitive). `preview_notice` (a re-login while reading the plan) is reported either way.
    pub(crate) async fn direct_write<D, E, Fut>(
        &self,
        texts: WriteTexts,
        preview_notice: Option<String>,
        write: impl FnOnce() -> Fut,
    ) -> Result<(D, Option<String>), String>
    where
        E: SourceError,
        Fut: Future<Output = Outcome<D, E>>,
    {
        let outcome = write().await;
        // the write may have changed the lists `deadlines` and `whats_new` keep
        if let Ok(core) = &self.inner.core {
            core.invalidate();
        }
        self.write_answer(outcome, texts, false, preview_notice)
            .await
    }

    /// The student's confirmation of the action `fingerprint`: the code passed back, else the
    /// form, else a new code shown on the student's screen (never returned to the agent).
    async fn confirmation(
        &self,
        ctx: &RequestContext<RoleServer>,
        tool: &str,
        token: Option<&str>,
        fingerprint: &str,
        summary: &str,
    ) -> Result<Confirmation, String> {
        if let Some(token) = token {
            self.inner
                .confirms
                .redeem(token, fingerprint)
                .map_err(|e| e.text(tool))?;
            return Ok(Confirmation::Given);
        }
        match confirm::ask(ctx, summary, self.inner.opts.elicit_wait).await {
            Decision::Confirmed => Ok(Confirmation::Given),
            Decision::Declined => Ok(Confirmation::Declined),
            Decision::NoForm => {
                let code = self
                    .inner
                    .confirms
                    .issue(fingerprint)
                    .map_err(|e| e.text(tool))?;
                let shown = self
                    .inner
                    .opts
                    .confirm_notifier
                    .show(ConfirmCode {
                        tool: tool.to_owned(),
                        code: code.clone(),
                        summary: summary.to_owned(),
                    })
                    .await;
                match shown {
                    Ok(()) => Ok(Confirmation::CodeShown),
                    Err(_) => {
                        self.inner.confirms.revoke(&code);
                        Err(NO_WAY_TO_CONFIRM.to_owned())
                    }
                }
            }
        }
    }

    /// The site's answer to a write and the re-login notice, or the tool's error text.
    /// `preview_notice` is reported either way. A session renewed before the write sent
    /// nothing; a `confirmed` write's code is used up, so it needs a new preview.
    async fn write_answer<T, E: SourceError>(
        &self,
        outcome: Outcome<T, E>,
        texts: WriteTexts,
        confirmed: bool,
        preview_notice: Option<String>,
    ) -> Result<(T, Option<String>), String> {
        let again = if confirmed {
            format!(
                "Call `{}` without `confirm_token` for a new preview.",
                texts.tool
            )
        } else {
            format!("Call `{}` again.", texts.tool)
        };
        let relogin = match &outcome {
            Err(e) => renewal_notice(e.renewal()),
            Ok(answer) => renewal_notice(answer.renewal),
        };
        let notice = preview_notice.or(relogin);
        match outcome {
            Err(e) if matches!(e.root(), SessionError::SessionRenewed) => Err(with_notice(
                format!(
                    "the {} session had expired and was renewed without 2FA before anything \
                     was sent; nothing was sent. {again}",
                    texts.site
                ),
                notice.as_deref(),
            )),
            outcome => match self.answer(outcome).await {
                Ok((value, _)) => Ok((value, notice)),
                Err(text) => Err(with_notice(text, notice.as_deref())),
            },
        }
    }
}
