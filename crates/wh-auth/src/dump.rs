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

static VALUE_ATTR: LazyLock<Regex> = LazyLock::new(|| {
    re(r#"(?is)(<(?:input|button|option)\b[^>]*?\bvalue\s*=\s*)("[^"]*"|'[^']*'|[^\s>"']+)"#)
});
static TEXTAREA: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?is)(<textarea\b[^>]*>).*?(</textarea>)"));
static META: LazyLock<Regex> = LazyLock::new(|| re(r"(?is)<meta\b[^>]*>"));
static META_NAME: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r#"(?is)\b(?:name|property)\s*=\s*(?:"[^"]*(?:token|csrf|nonce)[^"]*"|'[^']*(?:token|csrf|nonce)[^']*'|[^\s>"']*(?:token|csrf|nonce)[^\s>"']*)"#,
    )
});
static META_CONTENT: LazyLock<Regex> =
    LazyLock::new(|| re(r#"(?is)(\bcontent\s*=\s*)("[^"]*"|'[^']*'|[^\s>"']+)"#));
static DATA_ATTR: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r#"(?is)(\bdata-[a-z0-9_.-]*(?:token|csrf|ctx|context|flow|nonce|state|code)[a-z0-9_.-]*\s*=\s*)("[^"]*"|'[^']*'|[^\s>"']+)"#,
    )
});
/// `?query` or `#fragment` after a path-like character, up to a quote, whitespace or `<`.
static URL_TAIL: LazyLock<Regex> =
    LazyLock::new(|| re(r#"([A-Za-z0-9_\-./~%\\])([?#])([^\s"'<>]+)"#));
/// A fragment right after an opening quote that carries parameters (`"#code=X"`).
static BARE_FRAGMENT: LazyLock<Regex> = LazyLock::new(|| re(r##"(["'])#([^\s"'<>]*=[^\s"'<>]*)"##));
static JS_SECRET: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r#"(?i)(["']?)(\b(?:[a-z0-9_]*(?:ctx|ft|token|canary|sessionid|correlationid|username|requestid|nonce|state|hint|assertion|email)|data|display|code))(["']?)(\s*:\s*)(?:"(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.)*')"#,
    )
});
static JWT: LazyLock<Regex> =
    LazyLock::new(|| re(r"eyJ[A-Za-z0-9_-]{5,}\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]*"));
static EMAIL: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)[A-Za-z0-9._%+-]+(?:@|%40|&#0*64;|&#x0*40;)[A-Za-z0-9.-]+\.[A-Za-z]{2,}")
});
static ACCOUNT: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\b[sp]\d{6,7}\b"));

/// Entities that end a URL inside an attribute value.
const URL_END: [&str; 4] = ["&quot;", "&#34;", "&#39;", "&apos;"];

fn redact_attr(c: &Captures<'_>) -> String {
    let value = c[2].trim_matches(|ch| ch == '"' || ch == '\'');
    if KEEP_VALUES.contains(&value) {
        c[0].to_owned()
    } else {
        format!("{}\"[redacted]\"", &c[1])
    }
}

fn redact_url_tail(c: &Captures<'_>) -> String {
    let tail = &c[3];
    let mut cut = URL_END
        .iter()
        .filter_map(|e| tail.find(e))
        .min()
        .unwrap_or(tail.len());
    // a JSON-escaped closing quote (`\"`) keeps its backslash
    if cut == tail.len() && tail.ends_with('\\') {
        cut -= 1;
    }
    if cut == 0 {
        return c[0].to_owned();
    }
    format!("{}{}[redacted]{}", &c[1], &c[2], &tail[cut..])
}

/// Remove secrets and personal identifiers from an HTML page.
pub fn redact(html: &str) -> String {
    let out = VALUE_ATTR.replace_all(html, |c: &Captures<'_>| redact_attr(c));
    let out = TEXTAREA.replace_all(&out, "$1[redacted]$2");
    let out = META.replace_all(&out, |c: &Captures<'_>| {
        if META_NAME.is_match(&c[0]) {
            META_CONTENT
                .replace_all(&c[0], "${1}\"[redacted]\"")
                .into_owned()
        } else {
            c[0].to_owned()
        }
    });
    let out = DATA_ATTR.replace_all(&out, "${1}\"[redacted]\"");
    let out = URL_TAIL.replace_all(&out, |c: &Captures<'_>| redact_url_tail(c));
    let out = BARE_FRAGMENT.replace_all(&out, "$1#[redacted]");
    let out = JS_SECRET.replace_all(&out, "$1$2$3$4\"[redacted]\"");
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
    /// Why saving failed (io error kind), if it did.
    pub save_failed: Option<String>,
}

impl PageDump {
    pub fn capture(page: &Page) -> Self {
        Self {
            url: safe_url(&page.url),
            status: page.status,
            html: redact(&page.body),
            saved_to: None,
            save_failed: None,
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
            .field("save_failed", &self.save_failed)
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

    fn gone(html: &str, secrets: &[&str], kept: &[&str]) {
        let out = redact(html);
        for s in secrets {
            assert!(!out.contains(s), "{s} left in {out}");
        }
        for k in kept {
            assert!(out.contains(k), "{k} missing from {out}");
        }
    }

    #[test]
    fn urls_in_any_shape_lose_query_and_fragment() {
        gone(
            r##"<a href="/cb?code=SECRETA&state=SECRETB#frag-SECRETC">go</a>
            <meta http-equiv="refresh" content="0;url=https://h.example/p?sessionid=SECRETD">
            <script>var u='https:\/\/h.example\/p?sessionid=SECRETE&x=SECRETF'; go("/x?t=SECRETG");
            var f = "https://h.example/a#access_token=SECRETH"; var g="#code=SECRETI";</script>
            <a href="/q?z=SECRETJ&quot;>t</a> <p>Hello?</p> <a href="#top">top</a>"##,
            &["SECRET"],
            &[
                ">go</a>",
                "Hello?",
                r##"href="#top""##,
                "https://h.example/p?[redacted]",
                r#"https:\/\/h.example\/p?[redacted]'"#,
            ],
        );
        gone(
            r#"data-u="/cb?code=SECRETK&quot; x"#,
            &["SECRETK"],
            &["&quot; x"],
        );
    }

    #[test]
    fn token_carriers_outside_inputs() {
        gone(
            r#"<meta name="csrf-token" content="SECRET1"><meta content='SECRET2' property="og:nonce">
            <meta name="viewport" content="width=device-width">
            <div data-flow-token="SECRET3" data-ctx='SECRET4' data-State=SECRET5 data-id="keepme"></div>
            <form><button name="b" value="SECRET6">Go</button><option value="SECRET7">Een</option></form>"#,
            &["SECRET"],
            &[
                "width=device-width",
                r#"data-id="keepme""#,
                ">Go</button>",
                ">Een</option>",
            ],
        );
    }

    #[test]
    fn js_objects_with_unquoted_keys_and_single_quotes() {
        gone(
            r#"<script>var c={sFT:'SECRET1',canary:'SECRET2', nonce: "SECRET3", state:'SECRET4',
            "login_hint":"SECRET5", loginHint:'SECRET6', hint:'SECRET7', assertion:'SECRET8',
            userName:'SECRET9', email:'SECRET0', pgid:'ConvergedTFA'};</script>"#,
            &["SECRET"],
            &["pgid:'ConvergedTFA'"],
        );
    }

    #[test]
    fn encoded_email_addresses() {
        gone(
            "a s1234567%40student.windesheim.nl b p7654321&#64;windesheim.nl c x&#x40;y.example.com d",
            &["1234567", "7654321", "windesheim", "example.com"],
            &["a [email] b", "c [email] d"],
        );
    }
}
