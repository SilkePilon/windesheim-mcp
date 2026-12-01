//! Entra-side 2FA (`ConvergedTFA`, 2FA research §5): BeginAuth → EndAuth (poll, or with the
//! code) → ProcessAuth, as Microsoft's login page does with its SAS JSON endpoints.
//!
//! Not observed at Windesheim: today Entra trusts the ADFS 2FA and never shows this page. The
//! flow follows open-source clients (saml2aws, Entrance) and is covered by wiremock tests only.

use std::time::Instant;

use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;
use wh_http::{Http, Page};

use crate::adfs::{AdfsOptions, MfaHandler, MfaPrompt, SECURITY_INFO_URL};
use crate::entra::{EstsConfig, UserProof};
use crate::error::{AuthError, site_changed};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SasKind {
    /// Authenticator notification (with a number when `Entropy` is set).
    Push,
    /// Phone call: answer and press #.
    Call,
    /// A code from the app, a hardware token or an SMS.
    Code,
}

fn sas_kind(method: &str) -> Option<SasKind> {
    match method {
        "PhoneAppNotification" => Some(SasKind::Push),
        "PhoneAppOTP" | "OneWaySMS" => Some(SasKind::Code),
        "TwoWayVoiceMobile" | "TwoWayVoiceOffice" | "TwoWayVoiceAlternateMobile" => {
            Some(SasKind::Call)
        }
        _ => None,
    }
}

/// The default method when we can drive it, else the first one we can.
fn choose(proofs: &[UserProof]) -> Option<(&str, SasKind)> {
    proofs
        .iter()
        .filter(|p| p.is_default)
        .chain(proofs.iter())
        .find_map(|p| sas_kind(&p.auth_method_id).map(|k| (p.auth_method_id.as_str(), k)))
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct SasReply {
    success: bool,
    message: Option<String>,
    ctx: Option<String>,
    flow_token: Option<String>,
    session_id: Option<String>,
    entropy: Option<u32>,
    err_code: Option<i64>,
    retry: Option<bool>,
    result_value: Option<String>,
}

impl SasReply {
    fn reason(&self) -> String {
        let text = self
            .result_value
            .clone()
            .or_else(|| self.message.clone())
            .unwrap_or_else(|| "2FA failed".into());
        match self.err_code.filter(|c| *c != 0) {
            Some(code) => format!("{text} (error {code})"),
            None => text,
        }
    }
}

/// Ctx / FlowToken / SessionId as the latest SAS reply left them.
struct SasState {
    ctx: String,
    flow: String,
    session: String,
}

impl SasState {
    fn update(&mut self, reply: &SasReply) {
        if let Some(c) = &reply.ctx {
            self.ctx = c.clone();
        }
        if let Some(f) = &reply.flow_token {
            self.flow = f.clone();
        }
        if let Some(s) = &reply.session_id {
            self.session = s.clone();
        }
    }
}

fn header_value(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

async fn sas(http: &Http, url: &Url, cfg: &EstsConfig, body: Value) -> Result<SasReply, AuthError> {
    let mut req = http.client().post(url.clone()).json(&body);
    if let Some(c) = &cfg.api_canary {
        req = req.header("canary", c);
    }
    if let Some(id) = &cfg.correlation_id {
        req = req.header("client-request-id", id);
    }
    if let Some(v) = &cfg.hpgid {
        req = req.header("hpgid", header_value(v));
    }
    if let Some(v) = &cfg.hpgact {
        req = req.header("hpgact", header_value(v));
    }
    let resp = req.send().await?;
    let status = resp.status().as_u16();
    resp.json::<SasReply>().await.map_err(|_| {
        AuthError::Entra(format!(
            "unexpected reply from Microsoft's 2FA service (HTTP {status})"
        ))
    })
}

fn end_auth(method: &str, state: &SasState, poll: u32, code: Option<&str>) -> Value {
    let mut body = json!({
        "AuthMethodId": method,
        "Method": "EndAuth",
        "Ctx": state.ctx,
        "FlowToken": state.flow,
        "SessionId": state.session,
        "PollCount": poll,
    });
    if let Some(code) = code {
        body["AdditionalAuthData"] = json!(code);
    }
    body
}

fn code_hint(method: &str) -> &'static str {
    match method {
        "OneWaySMS" => "Enter the code from the text message Microsoft sent you.",
        _ => "Enter the 6-digit code from your authenticator app.",
    }
}

/// Drive a `ConvergedTFA` page; returns the page after ProcessAuth (the login continues there).
pub(crate) async fn converged_tfa<H: MfaHandler>(
    http: &Http,
    page: &Page,
    cfg: &EstsConfig,
    handler: &H,
    opts: &AdfsOptions,
) -> Result<Page, AuthError> {
    let Some((method, kind)) = choose(&cfg.proofs) else {
        let ids: Vec<&str> = cfg
            .proofs
            .iter()
            .map(|p| p.auth_method_id.as_str())
            .collect();
        return Err(AuthError::UnsupportedSecondFactor {
            method: if ids.is_empty() {
                "unknown".into()
            } else {
                ids.join(", ")
            },
            hint: format!(
                "set Microsoft Authenticator or an authenticator-app code as your default \
                 sign-in method at {SECURITY_INFO_URL}, then try again"
            ),
        });
    };
    let (Some(begin), Some(end), Some(post)) = (
        cfg.url_begin_auth.as_deref(),
        cfg.url_end_auth.as_deref(),
        cfg.url_post.as_deref(),
    ) else {
        return Err(site_changed(
            page,
            "Microsoft 2FA page without its endpoints",
        ));
    };
    let (begin, end, post) = (
        page.url.join(begin)?,
        page.url.join(end)?,
        page.url.join(post)?,
    );
    let deadline = Instant::now() + opts.timeout;
    let mut state = SasState {
        ctx: cfg.ctx.clone().unwrap_or_default(),
        flow: cfg.flow_token.clone().unwrap_or_default(),
        session: String::new(),
    };

    let begun = sas(
        http,
        &begin,
        cfg,
        json!({
            "AuthMethodId": method,
            "Method": "BeginAuth",
            "ctx": state.ctx,
            "flowToken": state.flow,
        }),
    )
    .await?;
    state.update(&begun);
    if !begun.success {
        return Err(AuthError::MfaDenied(begun.reason()));
    }

    let mut code: Option<String> = None;
    if kind == SasKind::Code {
        let mut hint = code_hint(method).to_owned();
        let mut attempts = 0;
        loop {
            if attempts >= opts.max_code_attempts {
                return Err(AuthError::MfaDenied(hint));
            }
            attempts += 1;
            let left = deadline.saturating_duration_since(Instant::now());
            let entered = match tokio::time::timeout(left, handler.ask_code(Some(&hint))).await {
                Err(_) => return Err(AuthError::MfaTimeout(opts.timeout.as_secs())),
                Ok(None) => return Err(AuthError::CodeUnavailable),
                Ok(Some(c)) => c.split_whitespace().collect::<String>(),
            };
            if entered.is_empty() {
                return Err(AuthError::CodeUnavailable);
            }
            let reply = sas(http, &end, cfg, end_auth(method, &state, 1, Some(&entered))).await?;
            state.update(&reply);
            if reply.success {
                code = Some(entered);
                break;
            }
            hint = reply.reason();
        }
    } else {
        let prompt = match (kind, begun.entropy.filter(|n| *n > 0)) {
            (SasKind::Push, Some(n)) => MfaPrompt::Number(n.to_string()),
            (SasKind::Push, None) => MfaPrompt::Approve { instructions: None },
            _ => MfaPrompt::Call { instructions: None },
        };
        handler.on_prompt(&prompt);
        let mut poll = 1;
        loop {
            if Instant::now() >= deadline {
                return Err(AuthError::MfaTimeout(opts.timeout.as_secs()));
            }
            tokio::time::sleep(opts.poll_interval).await;
            let reply = sas(http, &end, cfg, end_auth(method, &state, poll, None)).await?;
            state.update(&reply);
            if reply.success {
                break;
            }
            if reply.retry != Some(true) {
                return Err(AuthError::MfaDenied(reply.reason()));
            }
            poll += 1;
        }
    }

    let mut fields: Vec<(String, String)> = vec![
        ("type".into(), "19".into()),
        ("GeneralVerify".into(), "false".into()),
        ("request".into(), state.ctx.clone()),
        ("mfaAuthMethod".into(), method.into()),
        ("canary".into(), cfg.canary.clone().unwrap_or_default()),
        ("login".into(), cfg.username.clone().unwrap_or_default()),
        ("flowToken".into(), state.flow.clone()),
        ("rememberMFA".into(), "false".into()),
    ];
    if let Some(code) = code {
        fields.push(("otc".into(), code));
    }
    Ok(http.post_form(&post, &fields).await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proof(id: &str, is_default: bool) -> UserProof {
        UserProof {
            auth_method_id: id.into(),
            is_default,
        }
    }

    #[test]
    fn chooses_the_default_method_when_supported() {
        let proofs = [
            proof("PhoneAppOTP", false),
            proof("PhoneAppNotification", true),
        ];
        assert_eq!(
            choose(&proofs),
            Some(("PhoneAppNotification", SasKind::Push))
        );
        let proofs = [proof("FidoKey", true), proof("OneWaySMS", false)];
        assert_eq!(choose(&proofs), Some(("OneWaySMS", SasKind::Code)));
        assert_eq!(
            choose(&[proof("TwoWayVoiceMobile", true)]),
            Some(("TwoWayVoiceMobile", SasKind::Call))
        );
        assert_eq!(choose(&[proof("FidoKey", true)]), None);
        assert_eq!(choose(&[]), None);
    }

    #[test]
    fn reply_reason_prefers_result_value() {
        let r: SasReply = serde_json::from_str(
            r#"{"Success":false,"ResultValue":"PhoneAppDenied","Message":"m","ErrCode":500121}"#,
        )
        .unwrap();
        assert_eq!(r.reason(), "PhoneAppDenied (error 500121)");
        let r: SasReply = serde_json::from_str(r#"{"Success":false,"Message":"m"}"#).unwrap();
        assert_eq!(r.reason(), "m");
        assert_eq!(SasReply::default().reason(), "2FA failed");
    }
}
