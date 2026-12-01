//! Redacted copies of login pages that were not recognised (spec §7), so a changed site can be
//! diagnosed without the page's secrets: form values, SSO payloads, tokens, query strings,
//! e-mail addresses and student/staff numbers are replaced before anything leaves memory.

use std::path::PathBuf;
use std::sync::LazyLock;

use regex::{Captures, Regex};
use wh_http::{Page, safe_url};

/// Input values that are safe and useful to keep (which ADFS form or state it was).
const KEEP_VALUES: [&str; 8] = [
    "",
    "True",
    "False",
    "true",
    "false",
    "AzureMfaAuthentication",
    "FormsAuthentication",
    "ADFS.SCSA",
];

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).unwrap_or_else(|e| panic!("invalid static regex {pattern}: {e}"))
}

static INPUT_VALUE: LazyLock<Regex> =
    LazyLock::new(|| re(r#"(?is)(<input\b[^>]*?\bvalue\s*=\s*)("[^"]*"|'[^']*'|[^\s>"']+)"#));
static TEXTAREA: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?is)(<textarea\b[^>]*>).*?(</textarea>)"));
static ATTR_QUERY: LazyLock<Regex> =
    LazyLock::new(|| re(r#"(?i)(\b(?:href|action|src)\s*=\s*["'][^"'?]*)\?[^"']*"#));
static URL_QUERY: LazyLock<Regex> =
    LazyLock::new(|| re(r#"(?i)(https?://[^\s"'<>?#]*)\?[^\s"'<>]*"#));
static JSON_SECRET: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r#"(?i)"([a-z_]*(?:ctx|ft|token|canary|sessionid|correlationid|username|requestid)|data|display|code)"\s*:\s*"(?:[^"\\]|\\.)*""#,
    )
});
static JWT: LazyLock<Regex> =
    LazyLock::new(|| re(r"eyJ[A-Za-z0-9_-]{5,}\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]*"));
static EMAIL: LazyLock<Regex> =
    LazyLock::new(|| re(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}"));
static ACCOUNT: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\b[sp]\d{6,7}\b"));

/// Remove secrets and personal identifiers from an HTML page.
pub fn redact(html: &str) -> String {
    let out = INPUT_VALUE.replace_all(html, |c: &Captures<'_>| {
        let value = c[2].trim_matches(|ch| ch == '"' || ch == '\'');
        if KEEP_VALUES.contains(&value) {
            c[0].to_owned()
        } else {
            format!("{}\"[redacted]\"", &c[1])
        }
    });
    let out = TEXTAREA.replace_all(&out, "$1[redacted]$2");
    let out = ATTR_QUERY.replace_all(&out, "$1?[redacted]");
    let out = URL_QUERY.replace_all(&out, "$1?[redacted]");
    let out = JSON_SECRET.replace_all(&out, "\"$1\":\"[redacted]\"");
    let out = JWT.replace_all(&out, "[jwt]");
    let out = EMAIL.replace_all(&out, "[email]");
    ACCOUNT.replace_all(&out, "[account]").into_owned()
}

/// A redacted copy of a page, carried by `AuthError::SiteChanged` until the session layer
/// writes it to the debug dir (`saved_to`).
#[derive(Clone, PartialEq, Eq)]
pub struct PageDump {
    /// scheme://host/path only.
    pub url: String,
    pub status: u16,
    /// Already redacted.
    pub html: String,
    pub saved_to: Option<PathBuf>,
}

impl PageDump {
    pub fn capture(page: &Page) -> Self {
        Self {
            url: safe_url(&page.url),
            status: page.status,
            html: redact(&page.body),
            saved_to: None,
        }
    }
}

/// Never prints the page itself.
impl std::fmt::Debug for PageDump {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PageDump")
            .field("url", &self.url)
            .field("status", &self.status)
            .field("html", &format_args!("\"<{} bytes>\"", self.html.len()))
            .field("saved_to", &self.saved_to)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NUMBER: &str = include_str!("../tests/fixtures/adfs_mfa_number.html");

    #[test]
    fn removes_form_values_but_keeps_structure() {
        let html = r#"<form id="loginForm" action="/adfs/ls/?SAMLRequest=SECRETQ&client-request-id=1">
            <input id="context" type="hidden" name="Context" value="SECRET-CTX>1" />
            <input type="hidden" name="AuthMethod" value="AzureMfaAuthentication" />
            <input type="hidden" name="complete" id="complete" value="False" />
            <input name='wresult' value='<t:RSTR>SECRET</t:RSTR>'>
            <input name=SAMLResponse value=SECRETB64>
            <textarea name="x">SECRET-TEXT</textarea></form>"#;
        let out = redact(html);
        assert!(!out.contains("SECRET"), "{out}");
        assert!(out.contains(r#"value="AzureMfaAuthentication""#), "{out}");
        assert!(out.contains(r#"id="complete" value="False""#), "{out}");
        assert!(out.contains(r#"action="/adfs/ls/?[redacted]""#), "{out}");
        assert!(
            out.contains(r#"name="Context" value="[redacted]""#),
            "{out}"
        );
    }

    #[test]
    fn removes_tokens_urls_and_identifiers() {
        let html = r#"<script>$Config={"pgid":"ConvergedTFA","sCtx":"SECRET1","sFT":"SECRET2","canary":"SECRET3","apiCanary":"SECRET4","sPOST_Username":"s1234567@student.windesheim.nl","arrUserProofs":[{"authMethodId":"PhoneAppOTP","data":"SECRET5","display":"+XX SECRET6"}]};</script>
            <a href="https://login.example/x?code=SECRET7">x</a> eyJhbGciOiJSUzI1NiJ9.eyJzdWIiOiJ4In0.SECRETSIG
            Welkom S1234567 en p7654321@windesheim.nl"#;
        let out = redact(html);
        for secret in [
            "SECRET",
            "s1234567",
            "S1234567",
            "p7654321",
            "windesheim.nl",
        ] {
            assert!(!out.contains(secret), "{secret} left in {out}");
        }
        assert!(out.contains(r#""pgid":"ConvergedTFA""#), "{out}");
        assert!(out.contains(r#""authMethodId":"PhoneAppOTP""#), "{out}");
        assert!(out.contains("https://login.example/x?[redacted]"), "{out}");
        assert!(out.contains("[jwt]") && out.contains("[account]"), "{out}");
    }

    #[test]
    fn real_number_page_keeps_its_ids() {
        let out = redact(NUMBER);
        assert!(!out.contains("CTX-REDACTED"));
        assert!(!out.contains("s1234567"));
        assert!(!out.contains("SAMLRequest=REQ"));
        assert!(out.contains(r#"id="validEntropyNumber""#));
        assert!(out.contains("AzureMfaAuthentication"));
    }

    #[test]
    fn capture_and_debug() {
        let page = Page {
            url: "https://sts.example/adfs/ls/?SAMLRequest=SECRETQ"
                .parse()
                .unwrap(),
            status: 200,
            body: r#"<input name="Context" value="SECRET">"#.into(),
        };
        let dump = PageDump::capture(&page);
        assert_eq!(dump.url, "https://sts.example/adfs/ls/");
        assert!(!dump.html.contains("SECRET"));
        let shown = format!("{dump:?}");
        assert!(
            !shown.contains("Context") && !shown.contains("SECRET"),
            "{shown}"
        );
        assert!(shown.contains("bytes"), "{shown}");
    }
}
