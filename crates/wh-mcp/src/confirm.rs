//! Confirmation of write actions (spec §2, §5): the student confirms in a form (elicitation)
//! with a summary of what will happen. A client that cannot show forms gets a preview, and the
//! student gets a one-time confirmation code on their own screen (a desktop notification, never
//! the tool result): the agent cannot confirm on the student's behalf, it has to ask the student
//! for the code. The code is short (8 Crockford base32 characters, 40 bits), bound to the exact
//! action, used up by every attempt and valid for a few minutes.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rmcp::model::ProtocolVersion;
use rmcp::service::{ElicitationError, RequestContext, RoleServer, ServiceError};
use rmcp::{elicit_safe, schemars};
use serde::{Deserialize, Serialize};

/// The confirmation form.
#[derive(Debug, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ConfirmInput {
    /// Yes, do this.
    pub confirm: bool,
}
elicit_safe!(ConfirmInput);

/// What came of the confirmation form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Confirmed,
    /// Declined, cancelled, `confirm: false`, or the form failed (timeout, an answer that is not
    /// the form's, no content, a transport error): nothing is done and no code is issued.
    Declined,
    /// The client cannot show forms (no form elicitation, or protocol 2026-07-28, which forbids
    /// server-to-client requests): the code on the student's screen applies.
    NoForm,
}

/// Whether rmcp refused the request because the protocol (2026-07-28 or later) forbids
/// server-to-client requests.
fn outbound_forbidden(e: &ElicitationError) -> bool {
    matches!(e, ElicitationError::Service(ServiceError::McpError(data))
        if data.message.contains("server-to-client requests are not allowed"))
}

/// What an elicitation answer means for a write.
pub fn decide(answer: Result<Option<ConfirmInput>, ElicitationError>) -> Decision {
    match answer {
        Ok(Some(ConfirmInput { confirm: true })) => Decision::Confirmed,
        Err(ElicitationError::CapabilityNotSupported) => Decision::NoForm,
        Err(e) if outbound_forbidden(&e) => Decision::NoForm,
        // a "no", a dismissed form, and every failure: cancelled, never a code
        Ok(_) | Err(_) => Decision::Declined,
    }
}

/// Ask the student to confirm `summary` in a form, waiting at most `wait`.
pub async fn ask(ctx: &RequestContext<RoleServer>, summary: &str, wait: Duration) -> Decision {
    if ctx
        .protocol_version()
        .is_some_and(|v| v >= ProtocolVersion::V_2026_07_28)
    {
        return Decision::NoForm;
    }
    let message = format!("{summary}\n\nConfirm?");
    decide(
        ctx.peer
            .elicit_with_timeout::<ConfirmInput>(message, Some(wait))
            .await,
    )
}

/// A confirmation code for the student's screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfirmCode {
    /// The tool the code confirms (`ans_upload`, `ans_submit`).
    pub tool: String,
    /// 8 characters, Crockford base32.
    pub code: String,
    /// What the student agrees to by giving the code.
    pub summary: String,
}

type ShowFn = dyn Fn(&ConfirmCode) -> Result<(), String> + Send + Sync;

/// Shows a confirmation code to the student only (a desktop notification; tests capture it).
/// `Err` when it cannot be shown: then no code is offered at all.
#[derive(Clone)]
pub struct Notifier {
    show: Arc<ShowFn>,
    /// `desktop`, `unavailable` or `custom` (for `Debug`).
    kind: &'static str,
}

impl Notifier {
    pub fn new(show: impl Fn(&ConfirmCode) -> Result<(), String> + Send + Sync + 'static) -> Self {
        Self {
            show: Arc::new(show),
            kind: "custom",
        }
    }

    /// Shows nothing: every code is refused (the default of [`crate::ServerOptions`], so a test
    /// never pops a real notification; `serve` sets [`Notifier::desktop`]).
    pub fn unavailable() -> Self {
        Self {
            kind: "unavailable",
            ..Self::new(|_: &ConfirmCode| Err("no confirmation notifier is configured".into()))
        }
    }

    /// A desktop notification that stays until the student closes it (never stdout: that is
    /// the MCP transport). No notification service (headless, no D-Bus daemon) is an error.
    pub fn desktop() -> Self {
        let show = Self::new(|c: &ConfirmCode| {
            notify_rust::Notification::new()
                .summary(&format!("Windesheim confirmation code: {}", c.code))
                .body(&format!(
                    "{}\n\nOnly if you agree, give the assistant this code: {}",
                    markup_safe(&c.summary),
                    c.code
                ))
                .timeout(notify_rust::Timeout::Never)
                .show()
                .map(drop)
                .map_err(|e| e.to_string())
        });
        Self {
            kind: "desktop",
            ..show
        }
    }

    /// Show `code` (off the async worker threads: D-Bus and OS calls block).
    pub async fn show(&self, code: ConfirmCode) -> Result<(), String> {
        let show = self.show.clone();
        tokio::task::spawn_blocking(move || show(&code))
            .await
            .map_err(|e| e.to_string())?
    }
}

impl fmt::Debug for Notifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Notifier({})", self.kind)
    }
}

/// `s` without the characters some notification services read as markup.
fn markup_safe(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Why a confirmation code was not accepted. The code is used up in every case.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenError {
    Unknown,
    Expired,
    /// Issued for another action (other assignment, file, or files on Ans).
    Mismatch,
}

impl TokenError {
    /// The tool's error text; `tool` is the tool to call again without a code.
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

/// At most [`MAX_CODES`] codes per action in [`CODE_WINDOW`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TooManyCodes;

impl TooManyCodes {
    /// The tool's error text.
    pub fn text(self, tool: &str) -> String {
        format!(
            "{MAX_CODES} confirmation codes were already shown for this exact action in the last \
             10 minutes; nothing was done. Ask the student for the code on their screen, or call \
             `{tool}` again later."
        )
    }
}

/// How many codes one action may get within [`CODE_WINDOW`]: an agent cannot keep asking for
/// new codes (each one a notification and a guess).
pub const MAX_CODES: usize = 3;
/// See [`MAX_CODES`].
pub const CODE_WINDOW: Duration = Duration::from_secs(600);

/// Crockford's base32 alphabet (no I, L, O, U).
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const CODE_LEN: usize = 8;

/// A code as the student typed it: case, spaces and dashes do not matter, and I/L read as 1, O
/// as 0 (Crockford).
fn normalize(typed: &str) -> String {
    typed
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .map(|c| match c.to_ascii_uppercase() {
            'I' | 'L' => '1',
            'O' => '0',
            c => c,
        })
        .collect()
}

struct Pending {
    fingerprint: String,
    expires: Instant,
}

/// One-time codes, each bound to one action's fingerprint.
pub struct ConfirmTokens {
    ttl: Duration,
    pending: Mutex<HashMap<String, Pending>>,
    /// When codes were issued, per fingerprint (for [`MAX_CODES`]).
    issued: Mutex<HashMap<String, Vec<Instant>>>,
}

impl ConfirmTokens {
    pub fn new(ttl: Duration) -> Self {
        Self {
            ttl,
            pending: Mutex::new(HashMap::new()),
            issued: Mutex::new(HashMap::new()),
        }
    }

    pub fn ttl(&self) -> Duration {
        self.ttl
    }

    /// A new code (8 random Crockford base32 characters) for the action `fingerprint`.
    /// At most [`MAX_CODES`] per fingerprint in [`CODE_WINDOW`], used or not.
    pub fn issue(&self, fingerprint: &str) -> Result<String, TooManyCodes> {
        let now = Instant::now();
        {
            let mut issued = self.issued.lock().unwrap_or_else(|e| e.into_inner());
            issued.retain(|_, times| {
                times.retain(|t| now.duration_since(*t) < CODE_WINDOW);
                !times.is_empty()
            });
            let times = issued.entry(fingerprint.to_owned()).or_default();
            if times.len() >= MAX_CODES {
                return Err(TooManyCodes);
            }
            times.push(now);
        }
        let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        pending.retain(|_, p| p.expires > now);
        let code = loop {
            let mut raw = [0u8; CODE_LEN];
            rand::fill(&mut raw);
            let code: String = raw
                .iter()
                .map(|b| char::from(ALPHABET[usize::from(b & 31)]))
                .collect();
            if !pending.contains_key(&code) {
                break code;
            }
        };
        pending.insert(
            code.clone(),
            Pending {
                fingerprint: fingerprint.to_owned(),
                expires: now + self.ttl,
            },
        );
        Ok(code)
    }

    /// Withdraw `code` (it could not be shown).
    pub fn revoke(&self, code: &str) {
        let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        pending.remove(code);
    }

    /// Use `typed` for the action `fingerprint`. The code is gone afterwards either way, and a
    /// failed attempt also withdraws every code of `fingerprint`: guessing costs the real code.
    pub fn redeem(&self, typed: &str, fingerprint: &str) -> Result<(), TokenError> {
        let code = normalize(typed);
        let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        let found = pending.remove(&code);
        let result = match found {
            None => Err(TokenError::Unknown),
            Some(p) if Instant::now() >= p.expires => Err(TokenError::Expired),
            Some(p) if p.fingerprint != fingerprint => Err(TokenError::Mismatch),
            Some(_) => Ok(()),
        };
        if result.is_err() {
            pending.retain(|_, p| p.fingerprint != fingerprint);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_works_once_and_only_for_its_action() {
        let tokens = ConfirmTokens::new(Duration::from_secs(60));
        let t = tokens.issue("upload a").unwrap();
        assert_eq!(t.len(), 8);
        assert!(t.bytes().all(|b| ALPHABET.contains(&b)), "{t}");
        assert_eq!(tokens.redeem(&t, "upload b"), Err(TokenError::Mismatch));
        // used up by the failed attempt
        assert_eq!(tokens.redeem(&t, "upload a"), Err(TokenError::Unknown));
        let t = tokens.issue("upload a").unwrap();
        assert_ne!(t, tokens.issue("upload b").unwrap());
        assert_eq!(tokens.redeem(&t, "upload a"), Ok(()));
        assert_eq!(tokens.redeem(&t, "upload a"), Err(TokenError::Unknown));
    }

    #[test]
    fn at_most_three_codes_per_action_in_ten_minutes() {
        let tokens = ConfirmTokens::new(Duration::from_secs(600));
        for _ in 0..3 {
            let t = tokens.issue("upload a").unwrap();
            // even used or withdrawn codes count
            tokens.revoke(&t);
        }
        assert_eq!(tokens.issue("upload a"), Err(TooManyCodes));
        assert!(TooManyCodes.text("ans_upload").contains("10 minutes"));
        // another action has its own limit
        assert!(tokens.issue("upload b").is_ok());
    }

    #[test]
    fn codes_are_typed_loosely() {
        let tokens = ConfirmTokens::new(Duration::from_secs(60));
        let t = tokens.issue("submit").unwrap();
        let typed = format!(" {}-{} ", &t[..4], &t[4..]).to_lowercase();
        assert_eq!(tokens.redeem(&typed, "submit"), Ok(()));
        assert_eq!(normalize("oIl0-abcd"), "0110ABCD");
    }

    #[test]
    fn a_wrong_code_withdraws_the_actions_codes() {
        let tokens = ConfirmTokens::new(Duration::from_secs(60));
        let t = tokens.issue("submit").unwrap();
        let other = tokens.issue("upload").unwrap();
        let wrong = if t == "00000000" {
            "11111111"
        } else {
            "00000000"
        };
        assert_eq!(tokens.redeem(wrong, "submit"), Err(TokenError::Unknown));
        assert_eq!(tokens.redeem(&t, "submit"), Err(TokenError::Unknown));
        // another action's code stays
        assert_eq!(tokens.redeem(&other, "upload"), Ok(()));
    }

    #[test]
    fn a_revoked_code_is_unknown() {
        let tokens = ConfirmTokens::new(Duration::from_secs(60));
        let t = tokens.issue("submit").unwrap();
        tokens.revoke(&t);
        assert_eq!(tokens.redeem(&t, "submit"), Err(TokenError::Unknown));
    }

    #[test]
    fn codes_expire() {
        let tokens = ConfirmTokens::new(Duration::ZERO);
        let t = tokens.issue("submit").unwrap();
        assert_eq!(tokens.redeem(&t, "submit"), Err(TokenError::Expired));
        assert!(
            TokenError::Expired
                .text("ans_submit")
                .contains("`ans_submit` without")
        );
    }

    #[test]
    fn only_a_client_without_forms_gets_a_code() {
        use rmcp::ErrorData;
        assert_eq!(
            decide(Ok(Some(ConfirmInput { confirm: true }))),
            Decision::Confirmed
        );
        assert_eq!(
            decide(Err(ElicitationError::CapabilityNotSupported)),
            Decision::NoForm
        );
        let forbidden = ErrorData::invalid_request(
            "server-to-client requests are not allowed on protocol 2026-07-28 or later; return \
             InputRequiredResult instead",
            None,
        );
        assert_eq!(
            decide(Err(ElicitationError::Service(ServiceError::McpError(
                forbidden
            )))),
            Decision::NoForm
        );
        for failed in [
            Ok(None),
            Ok(Some(ConfirmInput { confirm: false })),
            Err(ElicitationError::UserDeclined),
            Err(ElicitationError::UserCancelled),
            Err(ElicitationError::NoContent),
            Err(ElicitationError::Service(ServiceError::Timeout {
                timeout: Duration::from_secs(1),
            })),
            Err(ElicitationError::Service(ServiceError::TransportClosed)),
            Err(ElicitationError::ParseError {
                error: serde_json::from_str::<bool>("x").unwrap_err(),
                data: serde_json::json!({ "confirm": "yes" }),
            }),
        ] {
            assert_eq!(decide(failed), Decision::Declined);
        }
    }

    #[test]
    fn notification_text_is_not_markup() {
        assert_eq!(markup_safe("<b>A & B</b>"), "&lt;b&gt;A &amp; B&lt;/b&gt;");
    }
}
