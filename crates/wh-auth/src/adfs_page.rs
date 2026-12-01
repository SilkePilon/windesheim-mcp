//! Recognise which ADFS page we are on (spec §3.1). Pure function, tested on real fixtures.

use wh_http::{Form, find_autopost, parse_forms, text_of};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdfsPage {
    /// Username/password form (`form#loginForm` with `Password`).
    Credentials(Form),
    /// Choose the second factor (`form#options`).
    MethodChoice(Form),
    /// Number matching: show `number`, then re-submit `form` until approved.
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
        if let Some(number) = number {
            return AdfsPage::MfaNumber { number, form };
        }
        if let Some(msg) = error {
            return AdfsPage::Error(msg);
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
    fn error_done_unknown() {
        let AdfsPage::Error(msg) = classify(WRONG_PW) else {
            panic!("{:?}", classify(WRONG_PW))
        };
        assert!(msg.starts_with("Onjuiste gebruikers-ID"));
        assert_eq!(classify(AUTOPOST), AdfsPage::Done);
        assert_eq!(classify("<html><body>hi</body></html>"), AdfsPage::Unknown);
    }
}
