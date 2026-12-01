//! Recognise which ADFS page we are on (spec §3.1, 2FA research §7). Pure functions, tested on
//! the real fixtures and on synthetic ones for variants not seen live yet. Control flow uses
//! element ids and field names; page text is only reported (and used for the two cases the real
//! pages' own script also decides by text: an unregistered account and a phone call).

use scraper::{Html, Selector};
use wh_http::{Form, find_autopost, parse_forms, text_of};

use crate::adfs::MfaPrompt;

/// `AuthMethod` of the built-in Azure MFA adapter.
pub const AZURE_MFA: &str = "AzureMfaAuthentication";
/// `AuthMethod` of the SURFsecureID adapter (employees).
pub const SURF_SECURE_ID: &str = "ADFS.SCSA";

/// `#errorMessage` texts that mean "no 2FA method registered". The first two are the markers the
/// real ADFS pages' own script looks for (English and Dutch); the third is from Microsoft Learn.
const NOT_REGISTERED: [&str; 3] = [
    "the selected authentication method is not available",
    "de geselecteerde verificatiemethode is niet beschikbaar",
    "select a different sign in option",
];

/// Instruction words that mark a phone call instead of an app notification.
const CALL_WORDS: [&str; 5] = ["call", "bellen", "gebeld", "oproep", "#"];

#[derive(Clone, PartialEq, Eq)]
pub enum AdfsPage {
    /// Username/password form (`form#loginForm` with `Password`).
    Credentials(Form),
    /// Choose the second factor (`form#options`); see [`auth_options`].
    MethodChoice(Form),
    /// Azure MFA waits for the user (number matching, plain push or phone call): poll with
    /// `AuthMethod` + `Context` until `#complete` is `True` (see [`mfa_complete`]), then submit
    /// the first wait page's `form` with the latest Context.
    MfaWait {
        prompt: MfaPrompt,
        form: Form,
    },
    /// Verification code (app, hardware token or SMS); `field` is the input name, `error` the
    /// message after a wrong code, `instructions` the page's own text.
    MfaCode {
        form: Form,
        field: String,
        error: Option<String>,
        instructions: Option<String>,
    },
    /// ADFS error page saying no 2FA method is registered for the account.
    NotRegistered(String),
    /// Any other ADFS error page (`#errorMessage`).
    ServerError(String),
    /// `#errorText` on a form page: wrong password, wrong code or a denied push (or, before any
    /// password was sent, an error of the login form itself; the login decides which).
    Error(String),
    /// The SURFsecureID adapter (`ADFS.SCSA`) took over.
    SurfSecureId,
    /// An SSO auto-post form: ADFS is done.
    Done,
    Unknown,
}

/// Variant name plus the prompt / code field / error text; never form field values.
impl std::fmt::Debug for AdfsPage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AdfsPage::Credentials(_) => f.write_str("Credentials"),
            AdfsPage::MethodChoice(_) => f.write_str("MethodChoice"),
            AdfsPage::MfaWait { prompt, .. } => {
                f.debug_struct("MfaWait").field("prompt", prompt).finish()
            }
            AdfsPage::MfaCode {
                field,
                error,
                instructions,
                ..
            } => f
                .debug_struct("MfaCode")
                .field("field", field)
                .field("error", error)
                .field("instructions", instructions)
                .finish(),
            AdfsPage::NotRegistered(msg) => f.debug_tuple("NotRegistered").field(msg).finish(),
            AdfsPage::ServerError(msg) => f.debug_tuple("ServerError").field(msg).finish(),
            AdfsPage::Error(msg) => f.debug_tuple("Error").field(msg).finish(),
            AdfsPage::SurfSecureId => f.write_str("SurfSecureId"),
            AdfsPage::Done => f.write_str("Done"),
            AdfsPage::Unknown => f.write_str("Unknown"),
        }
    }
}

pub fn classify(html: &str) -> AdfsPage {
    if find_autopost(html).is_some() {
        return AdfsPage::Done;
    }
    // ADFS error pages (`#errorArea`) carry the message in `#errorMessage`; form pages never do
    if let Some(msg) = text_of(html, "#errorMessage") {
        let lower = msg.to_lowercase();
        return if NOT_REGISTERED.iter().any(|m| lower.contains(m)) {
            AdfsPage::NotRegistered(msg)
        } else {
            AdfsPage::ServerError(msg)
        };
    }
    let forms = parse_forms(html);
    let by_id = |id: &str| forms.iter().find(|f| f.id.as_deref() == Some(id)).cloned();
    let error = text_of(html, "#errorText");

    if let Some(form) = by_id("loginForm") {
        if form.get("AuthMethod") == Some(SURF_SECURE_ID) {
            return AdfsPage::SurfSecureId;
        }
        if let Some(field) = code_field(html) {
            let instructions = instructions(html)
                .or_else(|| attr_of(html, "#verificationCodeInput", "placeholder"));
            return AdfsPage::MfaCode {
                form,
                field,
                error,
                instructions,
            };
        }
        // an error message wins over a number still on the page (e.g. a denied push)
        if let Some(msg) = error {
            return AdfsPage::Error(msg);
        }
        if let Some(number) = entropy_number(html) {
            return AdfsPage::MfaWait {
                prompt: MfaPrompt::Number(number),
                form,
            };
        }
        if form.has("Password") {
            return AdfsPage::Credentials(form);
        }
        if form.get("AuthMethod") == Some(AZURE_MFA) && form.has("Context") {
            let instructions = instructions(html);
            let call = instructions.as_deref().is_some_and(|text| {
                let lower = text.to_lowercase();
                CALL_WORDS.iter().any(|w| lower.contains(w))
            });
            let prompt = if call {
                MfaPrompt::Call { instructions }
            } else {
                MfaPrompt::Approve { instructions }
            };
            return AdfsPage::MfaWait { prompt, form };
        }
    } else if let Some(msg) = error {
        return AdfsPage::Error(msg);
    }
    match by_id("options") {
        Some(form) => AdfsPage::MethodChoice(form),
        None => AdfsPage::Unknown,
    }
}

/// Whether the wait page reports the 2FA as approved: the value of input `#complete` is `True`
/// (case-insensitive). The page's own script then submits `loginForm`.
pub fn mfa_complete(html: &str) -> bool {
    let doc = Html::parse_document(html);
    let Ok(sel) = Selector::parse("input#complete") else {
        return false;
    };
    doc.select(&sel)
        .next()
        .and_then(|el| el.value().attr("value"))
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("true"))
}

/// The second factors a method-choice page offers: the ids of its option links (as on the real
/// page) and the values of `AuthMethod` radio buttons.
pub fn auth_options(html: &str) -> Vec<String> {
    let doc = Html::parse_document(html);
    let mut out: Vec<String> = Vec::new();
    for css in [
        "#authOptions a[id]",
        "form#options input[name=AuthMethod][type=radio][value]",
    ] {
        let Ok(sel) = Selector::parse(css) else {
            continue;
        };
        for el in doc.select(&sel) {
            let attr = if el.value().name() == "a" {
                "id"
            } else {
                "value"
            };
            if let Some(v) = el.value().attr(attr).filter(|v| !v.is_empty())
                && !out.iter().any(|o| o == v)
            {
                out.push(v.to_owned());
            }
        }
    }
    out
}

/// The instruction text: `#instructions`, or the text the real pages' script puts there
/// (`delayPopulate('instructions', "...")`).
pub fn instructions(html: &str) -> Option<String> {
    text_of(html, "#instructions").or_else(|| scripted_instructions(html))
}

fn scripted_instructions(html: &str) -> Option<String> {
    const CALL: &str = "populate('instructions',";
    // ASCII lowercasing keeps byte offsets, so `at` is valid in `html`
    let at = html.to_ascii_lowercase().find(&CALL.to_ascii_lowercase())? + CALL.len();
    let rest = html[at..].trim_start();
    let quote = rest.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    let mut text = String::new();
    let mut escaped = false;
    for ch in rest[1..].chars() {
        if escaped {
            text.push(ch);
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == quote {
            let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
            return (!text.is_empty()).then_some(text);
        } else {
            text.push(ch);
        }
    }
    None
}

/// The number-matching number (`#validEntropyNumber`, 1–3 digits).
fn entropy_number(html: &str) -> Option<String> {
    text_of(html, "#validEntropyNumber")
        .or_else(|| text_of(html, "#validationEntropyNumber"))
        .filter(|n| (1..=3).contains(&n.len()) && n.chars().all(|c| c.is_ascii_digit()))
}

/// Name of the code input: `#verificationCodeInput`, else any input whose name contains
/// `verificationcode` or `oathcode` (as saml2aws matches it).
fn code_field(html: &str) -> Option<String> {
    let doc = Html::parse_document(html);
    let by_id = Selector::parse("#verificationCodeInput").ok()?;
    if let Some(el) = doc.select(&by_id).next() {
        return Some(
            el.value()
                .attr("name")
                .unwrap_or("VerificationCode")
                .to_owned(),
        );
    }
    let named = Selector::parse("input[name]").ok()?;
    doc.select(&named)
        .filter_map(|el| el.value().attr("name"))
        .find(|name| {
            let lower = name.to_ascii_lowercase();
            lower.contains("verificationcode") || lower.contains("oathcode")
        })
        .map(str::to_owned)
}

fn attr_of(html: &str, css: &str, attr: &str) -> Option<String> {
    let doc = Html::parse_document(html);
    let sel = Selector::parse(css).ok()?;
    doc.select(&sel)
        .next()
        .and_then(|el| el.value().attr(attr))
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOGIN: &str = include_str!("../tests/fixtures/adfs_login.html");
    const CHOICE: &str = include_str!("../tests/fixtures/adfs_method_choice.html");
    const NUMBER: &str = include_str!("../tests/fixtures/adfs_mfa_number.html");
    const CODE: &str = include_str!("../tests/fixtures/adfs_mfa_code.html");
    const CODE_ERR: &str = include_str!("../tests/fixtures/adfs_mfa_code_error.html");
    const WRONG_PW: &str = include_str!("../tests/fixtures/adfs_wrong_password.html");
    const AUTOPOST: &str = include_str!("../tests/fixtures/autopost_saml.html");
    const PLAIN: &str = include_str!("../tests/fixtures/adfs_mfa_push_plain.html");
    const CALL: &str = include_str!("../tests/fixtures/adfs_mfa_call.html");
    const SMS: &str = include_str!("../tests/fixtures/adfs_mfa_sms.html");
    const NOT_REG: &str = include_str!("../tests/fixtures/adfs_mfa_not_registered.html");
    const SERVER_ERR: &str = include_str!("../tests/fixtures/adfs_error_other.html");
    const SCSA_ONLY: &str = include_str!("../tests/fixtures/adfs_method_choice_scsa_only.html");

    #[test]
    fn debug_shows_no_field_values() {
        let mut form = parse_forms(LOGIN).remove(0);
        form.set("Password", "SECRET-PW");
        let shown = format!("{:?}", AdfsPage::Credentials(form.clone()));
        assert!(!shown.contains("SECRET-PW"), "{shown}");
        assert!(shown.starts_with("Credentials"), "{shown}");

        let number = classify(NUMBER);
        let shown = format!("{number:?}");
        assert!(!shown.contains("CTX-REDACTED"), "{shown}");
        assert!(
            shown.contains("MfaWait") && shown.contains("Number(\"79\")"),
            "{shown}"
        );

        let mut code_form = parse_forms(CODE).remove(0);
        code_form.set("VerificationCode", "SECRET-CODE");
        let code = AdfsPage::MfaCode {
            form: code_form,
            field: "VerificationCode".into(),
            error: Some("wrong code".into()),
            instructions: None,
        };
        let shown = format!("{code:?}");
        assert!(!shown.contains("SECRET-CODE"), "{shown}");
        assert!(
            shown.contains("VerificationCode") && shown.contains("wrong code"),
            "{shown}"
        );

        let choice = format!("{:?}", classify(CHOICE));
        assert!(choice.starts_with("MethodChoice"), "{choice}");
        assert_eq!(
            format!("{:?}", AdfsPage::Error("boom".into())),
            "Error(\"boom\")"
        );
        assert_eq!(format!("{:?}", AdfsPage::Done), "Done");
        assert_eq!(format!("{:?}", AdfsPage::Unknown), "Unknown");
        assert_eq!(format!("{:?}", AdfsPage::SurfSecureId), "SurfSecureId");
        assert_eq!(classify(NUMBER), number.clone());
    }

    #[test]
    fn credentials_page() {
        let AdfsPage::Credentials(form) = classify(LOGIN) else {
            panic!("{:?}", classify(LOGIN))
        };
        assert!(form.has("UserName") && form.has("Password"));
        assert_eq!(form.id.as_deref(), Some("loginForm"));
    }

    #[test]
    fn method_choice_page_and_its_options() {
        let AdfsPage::MethodChoice(form) = classify(CHOICE) else {
            panic!("{:?}", classify(CHOICE))
        };
        assert!(form.has("AuthMethod"));
        assert_eq!(auth_options(CHOICE), vec![AZURE_MFA, SURF_SECURE_ID]);
        assert!(matches!(classify(SCSA_ONLY), AdfsPage::MethodChoice(_)));
        assert_eq!(auth_options(SCSA_ONLY), vec![SURF_SECURE_ID]);
        let radios = r#"<form id="options"><input type="radio" name="AuthMethod" value="AzureMfaAuthentication"></form>"#;
        assert_eq!(auth_options(radios), vec![AZURE_MFA]);
    }

    #[test]
    fn mfa_number_page() {
        let AdfsPage::MfaWait { prompt, form } = classify(NUMBER) else {
            panic!("{:?}", classify(NUMBER))
        };
        assert_eq!(prompt, MfaPrompt::Number("79".into()));
        assert_eq!(form.get("Context"), Some("CTX-REDACTED"));
        assert_eq!(form.get("AuthMethod"), Some(AZURE_MFA));
    }

    #[test]
    fn instructions_come_from_the_element_or_the_page_script() {
        assert_eq!(
            instructions(NUMBER).as_deref(),
            Some(
                "Open uw Microsoft Authenticator-app en tik op het nummer dat u hieronder ziet om u aan te melden."
            )
        );
        assert_eq!(
            instructions(CALL).as_deref(),
            Some("We bellen uw telefoon. Neem op en druk op # om de aanmelding te bevestigen.")
        );
        assert_eq!(
            scripted_instructions(r#"DelayPopulate('instructions', 'It\'s  here');"#).as_deref(),
            Some("It's here")
        );
        assert_eq!(instructions(LOGIN), None);
    }

    #[test]
    fn plain_push_and_call_pages_wait() {
        let AdfsPage::MfaWait { prompt, form } = classify(PLAIN) else {
            panic!("{:?}", classify(PLAIN))
        };
        assert_eq!(
            prompt,
            MfaPrompt::Approve {
                instructions: Some(
                    "Open uw Microsoft Authenticator-app en keur de aanmelding goed.".into()
                )
            }
        );
        assert_eq!(form.get("Context"), Some("CTX-PLAIN"));
        let AdfsPage::MfaWait { prompt, .. } = classify(CALL) else {
            panic!("{:?}", classify(CALL))
        };
        assert!(
            matches!(prompt, MfaPrompt::Call { instructions: Some(ref t) } if t.starts_with("We bellen"))
        );
    }

    #[test]
    fn number_page_with_error_text_is_error() {
        let html = NUMBER.replace(
            r#"<form method="post" id="loginForm" autocomplete="off">"#,
            r#"<form method="post" id="loginForm" autocomplete="off"><span id="errorText">Je hebt de aanmelding geweigerd.</span>"#,
        );
        assert_ne!(html, NUMBER, "injection point not found");
        assert_eq!(
            classify(&html),
            AdfsPage::Error("Je hebt de aanmelding geweigerd.".into())
        );
        // an empty #errorText is no error
        let empty = NUMBER.replace(
            r#"<form method="post" id="loginForm" autocomplete="off">"#,
            r#"<form method="post" id="loginForm" autocomplete="off"><span id="errorText"> </span>"#,
        );
        assert!(matches!(classify(&empty), AdfsPage::MfaWait { .. }));
    }

    #[test]
    fn mfa_code_pages() {
        assert_eq!(
            classify(CODE),
            AdfsPage::MfaCode {
                form: parse_forms(CODE).remove(0),
                field: "VerificationCode".into(),
                error: None,
                instructions: None,
            }
        );
        let AdfsPage::MfaCode { error, .. } = classify(CODE_ERR) else {
            panic!()
        };
        assert_eq!(error.as_deref(), Some("De verificatiecode is onjuist."));
        let AdfsPage::MfaCode {
            form,
            field,
            instructions,
            ..
        } = classify(SMS)
        else {
            panic!("{:?}", classify(SMS))
        };
        assert_eq!(field, "VerificationCode");
        assert!(
            instructions
                .unwrap()
                .starts_with("We hebben een sms-bericht")
        );
        assert!(form.has("complete") && form.has("__EVENTTARGET") && form.has("Context"));
        // no id, but a code-like field name (saml2aws matches the same way)
        let oath = r#"<form id="loginForm"><input name="AuthMethod" value="x"><input name="OathCode"></form>"#;
        assert!(
            matches!(classify(oath), AdfsPage::MfaCode { ref field, .. } if field == "OathCode")
        );
    }

    #[test]
    fn error_pages() {
        let AdfsPage::NotRegistered(msg) = classify(NOT_REG) else {
            panic!("{:?}", classify(NOT_REG))
        };
        assert!(msg.contains("niet beschikbaar"), "{msg}");
        let AdfsPage::ServerError(msg) = classify(SERVER_ERR) else {
            panic!("{:?}", classify(SERVER_ERR))
        };
        assert!(msg.starts_with("Er is een fout opgetreden."), "{msg}");
        // the marker strings in the real pages' script are not an error message
        assert!(matches!(classify(CHOICE), AdfsPage::MethodChoice(_)));
    }

    #[test]
    fn surf_secure_id_adapter() {
        let html = r#"<form id="loginForm"><input name="AuthMethod" value="ADFS.SCSA"><input name="Context" value="c"></form>"#;
        assert_eq!(classify(html), AdfsPage::SurfSecureId);
    }

    #[test]
    fn mfa_complete_flag() {
        assert!(!mfa_complete(NUMBER));
        let done = NUMBER.replace(
            r#"id="complete" value="False""#,
            r#"id="complete" value="True""#,
        );
        assert!(mfa_complete(&done));
        let lower = NUMBER.replace(
            r#"id="complete" value="False""#,
            r#"id="complete" value="true""#,
        );
        assert!(mfa_complete(&lower));
        assert!(!mfa_complete(LOGIN));
        assert!(!mfa_complete(AUTOPOST));
    }

    #[test]
    fn error_done_unknown() {
        let AdfsPage::Error(msg) = classify(WRONG_PW) else {
            panic!("{:?}", classify(WRONG_PW))
        };
        assert!(msg.starts_with("Onjuiste gebruikers-ID"));
        assert_eq!(classify(AUTOPOST), AdfsPage::Done);
        assert_eq!(classify("<html><body>hi</body></html>"), AdfsPage::Unknown);
    }
}
