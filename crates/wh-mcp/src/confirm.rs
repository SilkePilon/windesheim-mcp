//! Confirmation of write actions (spec §2, §5): the student confirms in a form (elicitation)
//! with a summary of what will happen; a client without forms gets a preview with a one-time
//! `confirm_token` (random, short-lived, bound to the exact action) to pass back after the
//! student agreed in the chat.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use rmcp::service::{ElicitationError, RequestContext, RoleServer};
use rmcp::{elicit_safe, schemars};
use serde::{Deserialize, Serialize};

/// The confirmation form.
#[derive(Debug, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ConfirmInput {
    /// Yes, do this.
    pub confirm: bool,
}
elicit_safe!(ConfirmInput);

/// What the student answered in the form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Confirmed,
    /// Declined, cancelled, or `confirm: false`.
    Declined,
    /// No form: the client has no elicitation, cannot send requests to the client (protocol
    /// 2026-07-28), or did not answer in time. The `confirm_token` fallback applies.
    NoForm,
}

/// Ask the student to confirm `summary` in a form, waiting at most `wait`.
pub async fn ask(ctx: &RequestContext<RoleServer>, summary: &str, wait: Duration) -> Decision {
    let message = format!("{summary}\n\nConfirm?");
    match ctx
        .peer
        .elicit_with_timeout::<ConfirmInput>(message, Some(wait))
        .await
    {
        Ok(Some(ConfirmInput { confirm: true })) => Decision::Confirmed,
        Ok(Some(ConfirmInput { confirm: false }))
        | Err(ElicitationError::UserDeclined | ElicitationError::UserCancelled) => {
            Decision::Declined
        }
        Ok(None) | Err(_) => Decision::NoForm,
    }
}

/// Why a `confirm_token` was not accepted. The token is used up in every case.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenError {
    Unknown,
    Expired,
    /// Issued for another action (other assignment, file, or files on Ans).
    Mismatch,
}

impl TokenError {
    /// The tool's error text; `tool` is the tool to call again without a token.
    pub fn text(self, tool: &str) -> String {
        let why = match self {
            TokenError::Unknown => "this confirm_token is unknown or was already used",
            TokenError::Expired => "this confirm_token has expired",
            TokenError::Mismatch => {
                "this confirm_token was issued for a different action (or the file or the files \
                 on Ans changed since the preview)"
            }
        };
        format!("{why}; nothing was done. Call `{tool}` without `confirm_token` for a new preview.")
    }
}

struct Pending {
    fingerprint: String,
    expires: Instant,
}

/// One-time tokens, each bound to one action's fingerprint.
pub struct ConfirmTokens {
    ttl: Duration,
    pending: Mutex<HashMap<String, Pending>>,
}

impl ConfirmTokens {
    pub fn new(ttl: Duration) -> Self {
        Self {
            ttl,
            pending: Mutex::new(HashMap::new()),
        }
    }

    pub fn ttl(&self) -> Duration {
        self.ttl
    }

    /// A new token (128 random bits, hex) for the action `fingerprint`.
    pub fn issue(&self, fingerprint: &str) -> String {
        let mut raw = [0u8; 16];
        rand::fill(&mut raw);
        let token: String = raw.iter().map(|b| format!("{b:02x}")).collect();
        let now = Instant::now();
        let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        pending.retain(|_, p| p.expires > now);
        pending.insert(
            token.clone(),
            Pending {
                fingerprint: fingerprint.to_owned(),
                expires: now + self.ttl,
            },
        );
        token
    }

    /// Use `token` for the action `fingerprint`; the token is gone afterwards either way.
    pub fn redeem(&self, token: &str, fingerprint: &str) -> Result<(), TokenError> {
        let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        let p = pending.remove(token).ok_or(TokenError::Unknown)?;
        if Instant::now() >= p.expires {
            return Err(TokenError::Expired);
        }
        if p.fingerprint != fingerprint {
            return Err(TokenError::Mismatch);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_works_once_and_only_for_its_action() {
        let tokens = ConfirmTokens::new(Duration::from_secs(60));
        let t = tokens.issue("upload a");
        assert_eq!(t.len(), 32);
        assert_eq!(tokens.redeem(&t, "upload b"), Err(TokenError::Mismatch));
        // used up by the failed attempt
        assert_eq!(tokens.redeem(&t, "upload a"), Err(TokenError::Unknown));
        let t = tokens.issue("upload a");
        assert_ne!(t, tokens.issue("upload a"));
        assert_eq!(tokens.redeem(&t, "upload a"), Ok(()));
        assert_eq!(tokens.redeem(&t, "upload a"), Err(TokenError::Unknown));
    }

    #[test]
    fn tokens_expire() {
        let tokens = ConfirmTokens::new(Duration::ZERO);
        let t = tokens.issue("submit");
        assert_eq!(tokens.redeem(&t, "submit"), Err(TokenError::Expired));
        assert!(
            TokenError::Expired
                .text("ans_submit")
                .contains("`ans_submit` without")
        );
    }
}
