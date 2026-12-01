//! Recognise which ADFS page we are on (spec §3.1). Pure function, tested on real fixtures.

use wh_http::{Form, find_autopost, parse_forms, text_of};

#[derive(Clone, PartialEq, Eq)]
pub enum AdfsPage {
    /// Username/password form (`form#loginForm` with `Password`).
    Credentials(Form),
    /// Choose the second factor (`form#options`).
    MethodChoice(Form),
    /// Number matching: show `number`, poll with `AuthMethod` + `Context` until `#complete` is
    /// `True` (see [`mfa_complete`]), then submit the first number page's `form` with the latest
    /// Context.
    MfaNumber {
        number: String,
        form: Form,
    },
    /// Verification code; `field` is the input name, `error` the message after a wrong code.
    MfaCode {
        form: Form,
        field: String,
        error: Option<String>,
    },
    /// ADFS shows an error (`#errorText`).
    Error(String),
    /// An SSO auto-post form: ADFS is done.
    Done,
    Unknown,
}

/// Variant name plus the shown number / code field / error text; never form field values.
impl std::fmt::Debug for AdfsPage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AdfsPage::Credentials(_) => f.write_str("Credentials"),
            AdfsPage::MethodChoice(_) => f.write_str("MethodChoice"),
            AdfsPage::MfaNumber { number, .. } => {
                f.debug_struct("MfaNumber").field("number", number).finish()
            }
            AdfsPage::MfaCode { field, error, .. } => f
                .debug_struct("MfaCode")
                .field("field", field)
                .field("error", error)
                .finish(),
            AdfsPage::Error(msg) => f.debug_tuple("Error").field(msg).finish(),
            AdfsPage::Done => f.write_str("Done"),
            AdfsPage::Unknown => f.write_str("Unknown"),
        }
    }
}

pub fn classify(html: &str) -> AdfsPage {
    if find_autopost(html).is_some() {
        return AdfsPage::Done;
    }
    let forms = parse_forms(html);
    let by_id = |id: &str| forms.iter().find(|f| f.id.as_deref() == Some(id)).cloned();
    let error = text_of(html, "#errorText");

    if let Some(form) = by_id("loginForm") {
        if let Some(field) = code_field(html) {
            return AdfsPage::MfaCode { form, field, error };
        }
        let number = text_of(html, "#validEntropyNumber")
            .or_else(|| text_of(html, "#validationEntropyNumber"))
            .filter(|n| (1..=3).contains(&n.len()) && n.chars().all(|c| c.is_ascii_digit()));
        // an error message wins over a number still on the page (e.g. a denied push)
        if let Some(msg) = error {
            return AdfsPage::Error(msg);
        }
        if let Some(number) = number {
            return AdfsPage::MfaNumber { number, form };
        }
        if form.has("Password") {
            return AdfsPage::Credentials(form);
        }
    } else if let Some(msg) = error {
        return AdfsPage::Error(msg);
    }
    match by_id("options") {
        Some(form) => AdfsPage::MethodChoice(form),
        None => AdfsPage::Unknown,
    }
}

/// Whether the number-matching page reports the push as approved: the value of input `#complete`
/// is `True` (case-insensitive). The page's own script then submits `loginForm`.
pub fn mfa_complete(html: &str) -> bool {
    let doc = scraper::Html::parse_document(html);
    let Ok(sel) = scraper::Selector::parse("input#complete") else {
        return false;
    };
    doc.select(&sel)
        .next()
        .and_then(|el| el.value().attr("value"))
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("true"))
}

fn code_field(html: &str) -> Option<String> {
    let doc = scraper::Html::parse_document(html);
    let sel = scraper::Selector::parse("#verificationCodeInput").ok()?;
    doc.select(&sel).next().map(|el| {
        el.value()
            .attr("name")
            .unwrap_or("VerificationCode")
            .to_owned()
    })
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
            shown.contains("MfaNumber") && shown.contains("79"),
            "{shown}"
        );

        let mut code_form = parse_forms(CODE).remove(0);
        code_form.set("VerificationCode", "SECRET-CODE");
        let code = AdfsPage::MfaCode {
            form: code_form,
            field: "VerificationCode".into(),
            error: Some("wrong code".into()),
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
    fn method_choice_page() {
        let AdfsPage::MethodChoice(form) = classify(CHOICE) else {
            panic!("{:?}", classify(CHOICE))
        };
        assert!(form.has("AuthMethod"));
    }

    #[test]
    fn mfa_number_page() {
        let AdfsPage::MfaNumber { number, form } = classify(NUMBER) else {
            panic!("{:?}", classify(NUMBER))
        };
        assert_eq!(number, "79");
        assert_eq!(form.get("Context"), Some("CTX-REDACTED"));
        assert_eq!(form.get("AuthMethod"), Some("AzureMfaAuthentication"));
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
        assert!(matches!(classify(&empty), AdfsPage::MfaNumber { .. }));
    }

    #[test]
    fn mfa_code_pages() {
        assert_eq!(
            classify(CODE),
            AdfsPage::MfaCode {
                form: parse_forms(CODE).remove(0),
                field: "VerificationCode".into(),
                error: None
            }
        );
        let AdfsPage::MfaCode { error, .. } = classify(CODE_ERR) else {
            panic!()
        };
        assert_eq!(error.as_deref(), Some("De verificatiecode is onjuist."));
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
