//! Structural outlines of login pages that were not recognised (spec §7), so a changed site can
//! be diagnosed without the page's secrets. This is an allowlist: the outline lists elements with
//! a few structural attributes, URLs without query or fragment, the length (never the content) of
//! form values (except a few allowlisted control inputs and submit labels, see `field_value`),
//! `[hidden]` for elements hidden by attribute or inline style, and short visible text with e-mail addresses and account numbers removed. Scripts
//! and styles appear only as their size (plus `$Config` key names); comments are dropped.

use std::path::PathBuf;
use std::sync::LazyLock;

use regex::Regex;
use scraper::{ElementRef, Html, Node};
use url::Url;
use wh_http::{Page, safe_url};

/// Attributes printed as-is (when they are a plain token).
const PLAIN_ATTRS: [&str; 5] = ["type", "name", "for", "role", "method"];
/// Attributes printed as scheme://host/path (or a relative path).
const URL_ATTRS: [&str; 3] = ["action", "href", "src"];
/// Elements whose value and content are never shown, only their length.
const FORM_FIELDS: [&str; 5] = ["input", "textarea", "select", "option", "button"];
/// Elements whose content is raw text (not parsed into elements): shown only as their size.
const OPAQUE: [&str; 7] = [
    "script", "style", "noscript", "iframe", "noembed", "noframes", "xmp",
];
const MAX_TEXT: usize = 200;
/// Inputs whose value is shown (see [`field_value`]): they steer the ADFS page, carry no secret.
const CONTROL_INPUTS: [&str; 2] = ["AuthMethod", "complete"];
/// Longer control values and submit labels are shown only as their length.
const MAX_CONTROL_VALUE: usize = 40;
/// URL path segments this long are shown only as their length.
const MAX_SEGMENT: usize = 24;
const MAX_OUTLINE: usize = 512 * 1024;

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).unwrap_or_else(|e| panic!("invalid static regex {pattern}: {e}"))
}

/// Also non-ASCII local parts and domains, and `%40` / `&#64;` / `&#x40;` for `@`.
static EMAIL: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r#"(?i)[^\s@<>"'(),;:/\[\]]+(?:@|%40|&#0*64;|&#x0*40;)[^\s@<>"'(),;:/\[\]]+\.[^\s@<>"'(),;:/\[\].]{2,}"#,
    )
});
/// `s`/`p` plus digits; only 6-7 digits not preceded by a digit count (checked in [`scrub`]),
/// so `user_s1234567.jpg` is caught although `_` is a word character.
static ACCOUNT: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)[sp][0-9]+"));
static JWT: LazyLock<Regex> =
    LazyLock::new(|| re(r"eyJ[A-Za-z0-9_-]{5,}\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]*"));
/// `?query` / `#fragment` of a URL or path in visible text.
static TEXT_URL_TAIL: LazyLock<Regex> =
    LazyLock::new(|| re(r#"(?i)((?:\b[a-z][a-z0-9+.-]*:)?/[^\s?#"'<>]*)[?#][^\s"'<>]*"#));
/// Long opaque runs (tokens, base64) in visible text.
static OPAQUE_RUN: LazyLock<Regex> = LazyLock::new(|| re(r"[A-Za-z0-9+/=_-]{32,}"));
/// Visible text that looks like JSON or escaped code is shown only as its length.
static CODE_LIKE: LazyLock<Regex> = LazyLock::new(|| re(r#""\s*:|\\"|\{\s*""#));
static FUNCTION: LazyLock<Regex> = LazyLock::new(|| re(r"function\s+([A-Za-z_]\w*)"));

/// E-mail addresses (also percent/entity encoded) and student/staff numbers.
fn scrub(text: &str) -> String {
    let out = EMAIL.replace_all(text, "[redacted]");
    ACCOUNT
        .replace_all(&out, |c: &regex::Captures<'_>| {
            let m = c.get(0).map_or(0..0, |m| m.range());
            let digits = m.len() - 1;
            let after_digit = out[..m.start].ends_with(|ch: char| ch.is_ascii_digit());
            if (6..=7).contains(&digits) && !after_digit {
                "[redacted]".to_owned()
            } else {
                c[0].to_owned()
            }
        })
        .into_owned()
}

fn chars(text: &str) -> String {
    format!("<{} chars>", text.chars().count())
}

/// A plain identifier-like value (id, name, type, class token, ...), or its length.
fn token(value: &str) -> String {
    let plain = (1..=100).contains(&value.len())
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-.:[]$/+".contains(c));
    if plain { scrub(value) } else { chars(value) }
}

/// scheme://host/path for absolute http(s) URLs, the path for relative ones, `scheme:` otherwise.
fn url_path(raw: &str) -> String {
    let raw = raw.trim();
    let reduced = match Url::parse(raw) {
        Ok(u) if matches!(u.scheme(), "http" | "https") => safe_url(&u),
        Ok(u) => return format!("{}:", u.scheme()),
        Err(_) => match raw.split(['?', '#']).next().unwrap_or_default() {
            // `#...` / `?...` alone: show only which one
            "" => return raw.chars().take(1).collect(),
            path => path.to_owned(),
        },
    };
    let path = reduced.split(';').next().unwrap_or_default();
    let plain = path
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "_-.~/%:+@!$&'()*,=".contains(c));
    if !plain {
        return chars(path);
    }
    // keep scheme://host as is, shorten opaque path segments (tokens, ids) to their length
    let host_end = match path.find("://") {
        Some(i) => path[i + 3..].find('/').map_or(path.len(), |j| i + 3 + j),
        None => 0,
    };
    let (origin, rest) = path.split_at(host_end);
    let rest: Vec<String> = rest
        .split('/')
        .map(|seg| {
            if seg.chars().count() >= MAX_SEGMENT || OPAQUE_RUN.is_match(seg) {
                chars(seg)
            } else {
                seg.to_owned()
            }
        })
        .collect();
    scrub(&format!("{origin}{}", rest.join("/")))
}

/// Visible text: whitespace collapsed, identifiers and URL tails removed, at most [`MAX_TEXT`].
fn visible_text(raw: &str) -> Option<String> {
    let text = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        return None;
    }
    if CODE_LIKE.is_match(&text) {
        return Some(format!("[text {}]", chars(&text)));
    }
    let text = scrub(&text);
    let text = JWT.replace_all(&text, "[redacted]");
    let text = TEXT_URL_TAIL.replace_all(&text, "$1?[redacted]");
    let text = OPAQUE_RUN.replace_all(&text, "[redacted]");
    Some(if text.chars().count() > MAX_TEXT {
        let cut: String = text.chars().take(MAX_TEXT).collect();
        format!("{cut}…")
    } else {
        text.into_owned()
    })
}

fn element_line(el: &ElementRef<'_>) -> String {
    let e = el.value();
    let mut line = e.name().to_owned();
    if let Some(id) = e.attr("id") {
        let id = token(id);
        if id.starts_with('<') {
            line.push_str(&format!(" id={id}"));
        } else {
            line.push_str(&format!("#{id}"));
        }
    }
    for class in e.classes() {
        let class = token(class);
        if !class.starts_with('<') {
            line.push_str(&format!(".{class}"));
        }
    }
    for name in PLAIN_ATTRS {
        if let Some(v) = e.attr(name) {
            line.push_str(&format!(" {name}={}", token(v)));
        }
    }
    for name in URL_ATTRS {
        if let Some(v) = e.attr(name) {
            line.push_str(&format!(" {name}={}", url_path(v)));
        }
    }
    if FORM_FIELDS.contains(&e.name()) {
        if let Some(v) = e.attr("value") {
            line.push_str(&format!(" value={}", field_value(el, v)));
        }
        let text: String = el.text().collect();
        if !text.trim().is_empty() && e.name() != "select" {
            line.push_str(&format!(" text={}", chars(&text)));
        }
    }
    if hidden(el) {
        line.push_str(" [hidden]");
    }
    line
}

/// A form field's value: only the length, except for the allowlisted control inputs (ADFS's
/// `AuthMethod`, `complete` and a short `__EVENTTARGET`, which say which step the page is at) and
/// the label of a submit input. Those are shown when they are plain and short; never a
/// `Context`, token or user name.
fn field_value(el: &ElementRef<'_>, value: &str) -> String {
    let e = el.value();
    let short = value.chars().count() <= MAX_CONTROL_VALUE;
    let control = e
        .attr("name")
        .is_some_and(|n| CONTROL_INPUTS.contains(&n) || n == "__EVENTTARGET");
    if control && short {
        if value.is_empty() {
            return "\"\"".to_owned();
        }
        return token(value);
    }
    let submit = e.name() == "input"
        && e.attr("type")
            .is_some_and(|t| t.trim().eq_ignore_ascii_case("submit"));
    if submit
        && short
        && let Some(label) = visible_text(value)
        && !label.starts_with("[text")
    {
        return format!("\"{label}\"");
    }
    chars(value)
}

/// Hidden by the `hidden` attribute or an inline `display: none`.
fn hidden(el: &ElementRef<'_>) -> bool {
    let e = el.value();
    e.attr("hidden").is_some()
        || e.attr("style").is_some_and(|style| {
            let style: String = style
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect::<String>()
                .to_ascii_lowercase();
            style.contains("display:none")
        })
}

/// Size, and for scripts the `$Config` page id and key names and the defined function names.
fn opaque_lines(el: &ElementRef<'_>) -> Vec<String> {
    let name = el.value().name();
    let content: String = el.text().collect();
    let mut lines = vec![format!("[{name} {} bytes]", content.len())];
    if name != "script" {
        return lines;
    }
    if let Some(start) = content.find("$Config=") {
        let config = serde_json::Deserializer::from_str(&content[start + "$Config=".len()..])
            .into_iter::<serde_json::Value>()
            .next()
            .and_then(Result::ok);
        if let Some(serde_json::Value::Object(map)) = config {
            let pgid = match map.get("pgid") {
                Some(serde_json::Value::String(p)) => token(p),
                Some(_) => "<not a string>".to_owned(),
                None => "<none>".to_owned(),
            };
            let mut keys: Vec<String> = map
                .keys()
                .map(|k| token(k))
                .filter(|k| !k.starts_with('<'))
                .collect();
            keys.sort();
            lines.push(format!("$Config pgid={pgid} keys=[{}]", keys.join(", ")));
        }
    }
    let mut functions: Vec<&str> = Vec::new();
    for c in FUNCTION.captures_iter(&content) {
        let f = c.get(1).map_or("", |m| m.as_str());
        if !functions.contains(&f) && functions.len() < 50 {
            functions.push(f);
        }
    }
    if !functions.is_empty() {
        lines.push(format!("functions=[{}]", functions.join(", ")));
    }
    lines
}

/// A plain-text outline of an HTML page that carries no secrets (see the module docs).
pub fn redact(html: &str) -> String {
    let doc = Html::parse_document(html);
    let mut out = format!("[page {} bytes]\n", html.len());
    // (node, depth, show text); an explicit stack, so deeply nested pages cannot overflow
    let mut stack = vec![(doc.tree.root(), 0usize, true)];
    while let Some((node, depth, show_text)) = stack.pop() {
        if out.len() > MAX_OUTLINE {
            out.push_str("[outline truncated]\n");
            break;
        }
        let indent = "  ".repeat(depth);
        let mut children = true;
        let mut child_text = show_text;
        match node.value() {
            Node::Element(_) => {
                let Some(el) = ElementRef::wrap(node) else {
                    continue;
                };
                out.push_str(&format!("{indent}{}\n", element_line(&el)));
                let name = el.value().name();
                if OPAQUE.contains(&name) {
                    for line in opaque_lines(&el) {
                        out.push_str(&format!("{indent}  {line}\n"));
                    }
                    children = false;
                } else if FORM_FIELDS.contains(&name) {
                    child_text = false;
                }
            }
            Node::Text(t) if show_text => {
                if let Some(text) = visible_text(t) {
                    out.push_str(&format!("{indent}| {text}\n"));
                }
                continue;
            }
            Node::Document | Node::Fragment => {}
            // comments, doctype, processing instructions, hidden text
            _ => continue,
        }
        if children {
            let depth = if matches!(node.value(), Node::Element(_)) {
                depth + 1
            } else {
                depth
            };
            for child in node.children().rev() {
                stack.push((child, depth, child_text));
            }
        }
    }
    out
}

/// A structural outline of a page (see [`redact`]), carried by `AuthError::SiteChanged` until
/// the session layer writes it to the debug dir (`saved_to`).
#[derive(Clone, PartialEq, Eq)]
pub struct PageDump {
    /// scheme://host/path only.
    pub url: String,
    pub status: u16,
    /// The outline from [`redact`], not the page itself.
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

/// Never prints the outline itself.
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
    const CODE_ERROR: &str = include_str!("../tests/fixtures/adfs_mfa_code_error.html");

    fn no_secrets(out: &str) {
        for s in [
            "SECRET",
            "s1234567",
            "S1234567",
            "p7654321",
            "student.windesheim.nl",
            "@windesheim",
        ] {
            assert!(!out.contains(s), "{s} left in:\n{out}");
        }
    }

    /// The line of the outline that contains all of `parts`.
    fn line_with<'a>(out: &'a str, parts: &[&str]) -> &'a str {
        out.lines()
            .find(|l| parts.iter().all(|p| l.contains(p)))
            .unwrap_or_else(|| panic!("no line with {parts:?} in:\n{out}"))
    }

    #[test]
    fn form_values_and_sso_payloads_never_survive() {
        let out = redact(
            r#"<form id="loginForm" action="/adfs/ls/?SAMLRequest=SECRETQ&client-request-id=1" method="post">
            <input id="context" type="hidden" name="Context" value="SECRET-CTX>1" />
            <input type="hidden" name="AuthMethod" value="AzureMfaAuthentication" />
            <input name='wresult' value='<t:RSTR>SECRET</t:RSTR>'>
            <input name=SAMLResponse value=SECRETB64>
            <textarea name="x">SECRET-TEXT</textarea>
            <select name="s"><option value="SECRET7">SECRET-OPT</option></select>
            <button name="b" value="SECRET6">SECRET-BTN</button></form>"#,
        );
        no_secrets(&out);
        line_with(&out, &["form#loginForm", "method=post", "action=/adfs/ls/"]);
        line_with(&out, &["input#context", "name=Context", "value=<12 chars>"]);
        // a known control value, not a secret (see `control_inputs_show_their_values_...`)
        line_with(&out, &["name=AuthMethod", "value=AzureMfaAuthentication"]);
        line_with(&out, &["name=SAMLResponse", "value=<9 chars>"]);
    }

    #[test]
    fn control_inputs_show_their_values_on_the_real_page() {
        let out = redact(NUMBER);
        no_secrets(&out);
        line_with(
            &out,
            &[
                "input#authMethod",
                "name=AuthMethod",
                "value=AzureMfaAuthentication",
            ],
        );
        line_with(&out, &["input#context", "name=Context", "value=<12 chars>"]);
        line_with(&out, &["input#complete", "name=complete", "value=False"]);
        line_with(&out, &["name=__EVENTTARGET", r#"value="""#]);
        // the user name stays a length
        line_with(&out, &["name=UserName", "value=<30 chars>"]);
        // `style="display: none;"`
        line_with(&out, &["div#waitingWheelDiv", "[hidden]"]);
    }

    #[test]
    fn submit_labels_and_hidden_elements_are_marked() {
        let out = redact(
            r#"<form id="f"><input id="signInButton" type="submit" value="Aanmelden" />
            <input type="Submit" value="Mail s1234567@student.windesheim.nl" />
            <input type="submit" value="SECRETSECRETSECRETSECRETSECRETSECRETSECRET" />
            <input name="__EVENTTARGET" value="SECRET-TARGET-THAT-IS-FAR-TOO-LONG-TO-SHOW-HERE" />
            <input name="complete" value="SECRET with spaces" />
            <div id="a" hidden>x</div><div id="b" style="DISPLAY : none">y</div>
            <div id="c" style="display:block">z</div></form>"#,
        );
        no_secrets(&out);
        line_with(
            &out,
            &["input#signInButton", "type=submit", r#"value="Aanmelden""#],
        );
        line_with(&out, &["type=Submit", r#"value="Mail [redacted]""#]);
        line_with(&out, &["type=submit", "value=<42 chars>"]);
        line_with(&out, &["name=__EVENTTARGET", "value=<47 chars>"]);
        line_with(&out, &["name=complete", "value=<18 chars>"]);
        line_with(&out, &["div#a", "[hidden]"]);
        line_with(&out, &["div#b", "[hidden]"]);
        assert!(!line_with(&out, &["div#c"]).contains("[hidden]"), "{out}");
    }

    #[test]
    fn reviewer_leaks_never_survive() {
        let out = redact(
            r##"<html><head>
            <meta name="csrf-token" content="SECRET-META"><meta content='SECRET-NONCE' property="og:nonce">
            <meta http-equiv="refresh" content="0;url=https://h.example/p?sessionid=SECRETR">
            </head><body>
            <div data-config="{&quot;sFT&quot;:&quot;SECRETA&quot;,&quot;canary&quot;:&quot;SECRETB&quot;}"
                 class="{&quot;sCtx&quot;:&quot;SECRETZ&quot;} ok" id="{&quot;x&quot;:&quot;SECRETY&quot;}"></div>
            <div data-username="SECRETD" data-login-hint="SECRETE" data-sessionid="SECRETF"
                 data-correlation-id="SECRETG" data-user="SECRETH" data-id="SECRETI"></div>
            <a href="/cb?code=SECRETJ&state=SECRETK#frag-SECRETL">go</a>
            <a href="cb/next?code=SECRETM">rel</a>
            <a href="https://login.example/x/;jsessionid=SECRETN?code=SECRETO">abs</a>
            <a href="https:\/\/h.example\/p?code=SECRETP">esc</a>
            <a href="/q?z=SECRETQ&quot;">t</a>
            <a href="#code=SECRETS">frag</a>
            <a href="javascript:go('SECRETT')">js</a>
            <a href="mailto:p7654321@windesheim.nl">mail</a>
            <img src="/img.png?sig=SECRETU">
            <script>var c = "{\"sFT\":\"SECRETC\"}"; var u='https:\/\/h.example\/p?x=SECRETV';
                window.location = "/x#access_token=SECRETW";</script>
            <script>$Config={"pgid":"ConvergedTFA","sCtx":"SECRET1","sFT":"SECRET2","canary":"SECRET3","apiCanary":"SECRET4","sPOST_Username":"s1234567@student.windesheim.nl","arrUserProofs":[{"authMethodId":"PhoneAppOTP","data":"SECRET5","display":"+XX SECRET6"}]};</script>
            <style>.x{background:url(/a?SECRETX)}</style>
            <noscript><img src="/n?SECRETNS"></noscript>
            <!-- SECRET-COMMENT s1234567 -->
            <p>Welkom S1234567 en p7654321@windesheim.nl of p7654321%40windesheim.nl of p7654321&#64;windesheim.nl</p>
            <p>Ga naar https://h.example/r?ticket=SECRETTXT of /local?code=SECRETLOC</p>
            <p>{"sFT":"SECRETJSON"}</p>
            <p>token eyJhbGciOiJSUzI1NiJ9.eyJzdWIiOiJ4In0.SECRETSIG</p>
            </body></html>"##,
        );
        no_secrets(&out);
        assert!(!out.contains("windesheim.nl"), "{out}");
        let lines: Vec<&str> = out.lines().collect();
        let at = lines
            .iter()
            .position(|l| l.ends_with("a href=/cb"))
            .unwrap();
        assert_eq!(lines[at + 1].trim(), "| go");
        line_with(&out, &["a href=#"]);
        line_with(&out, &["href=cb/next"]);
        line_with(&out, &["href=https://login.example/x/"]);
        line_with(&out, &["href=javascript:"]);
        line_with(&out, &["href=mailto:"]);
        line_with(&out, &["meta", "name=csrf-token"]);
        line_with(&out, &["[script ", " bytes]"]);
        line_with(&out, &["$Config", "pgid=ConvergedTFA"]);
        line_with(&out, &["[style ", " bytes]"]);
        line_with(&out, &["| Welkom [redacted] en [redacted]"]);
        line_with(
            &out,
            &["| Ga naar https://h.example/r?[redacted] of /local?[redacted]"],
        );
        assert!(!out.contains("<!--"), "{out}");
    }

    #[test]
    fn real_number_page_keeps_its_structure() {
        let out = redact(NUMBER);
        no_secrets(&out);
        assert!(
            !out.contains("CTX-REDACTED") && !out.contains("REQ"),
            "{out}"
        );
        line_with(&out, &["form#loginForm", "method=post"]);
        line_with(&out, &["script type=text/javascript"]);
        line_with(
            &out,
            &[
                "input#context",
                "type=hidden",
                "name=Context",
                "value=<12 chars>",
            ],
        );
        line_with(&out, &["name=UserName", "value=<30 chars>"]);
        line_with(&out, &["form#options", "action=https://sts.windesheim.nl"]);
        let lines: Vec<&str> = out.lines().collect();
        let at = lines
            .iter()
            .position(|l| l.contains("p#validEntropyNumber"))
            .unwrap_or_else(|| panic!("{out}"));
        assert!(lines[at + 1].trim() == "| 79", "{}", lines[at + 1]);
        line_with(&out, &["functions=", "DelayPopulate"]);
    }

    #[test]
    fn visible_error_text_survives() {
        let out = redact(CODE_ERROR);
        let lines: Vec<&str> = out.lines().collect();
        let at = lines
            .iter()
            .position(|l| l.contains("span#errorText"))
            .unwrap_or_else(|| panic!("{out}"));
        assert_eq!(lines[at + 1].trim(), "| De verificatiecode is onjuist.");
    }

    #[test]
    fn entra_config_shows_pgid_and_key_names_only() {
        let out = redact(
            r#"<script>//<![CDATA[
            $Config={"pgid":"ConvergedSignIn","urlPost":"/common/login?ctx=SECRETU","sCtx":"SECRETC","sFT":"SECRETF","canary":"SECRETK","apiCanary":"SECRETA","oAppCobranding":{"x":"SECRETN"}};
            //]]></script>"#,
        );
        no_secrets(&out);
        line_with(
            &out,
            &[
                "$Config pgid=ConvergedSignIn keys=[apiCanary, canary, oAppCobranding, pgid, sCtx, sFT, urlPost]",
            ],
        );
    }

    #[test]
    fn numbers_next_to_underscores_and_letters_are_scrubbed() {
        let out = redact(
            r#"<div id="usr_s1234567" class="x_P7654321 keep"><img src="/img/user_s1234567.jpg">
            <a href="https://h.example/u/s1234567_foto/x">a</a>
            <p>foto_p7654321.png en ids1234567x, s1234567 s7654321 maar niet 9s1234567 of s12345670</p></div>"#,
        );
        for s in ["1234567", "7654321"] {
            let leftover = out.replace("9s1234567", "").replace("s12345670", "");
            assert!(!leftover.contains(s), "{s} left in:\n{out}");
        }
        line_with(&out, &["div#usr_[redacted].keep"]);
        line_with(&out, &["img src=/img/user_[redacted].jpg"]);
        line_with(&out, &["href=https://h.example/u/[redacted]_foto/x"]);
        line_with(
            &out,
            &[
                "| foto_[redacted].png en id[redacted]x, [redacted] [redacted] maar niet 9s1234567 of s12345670",
            ],
        );
    }

    #[test]
    fn opaque_url_path_segments_are_reduced_to_their_length() {
        let out = redact(
            r#"<a href="/reset/AbCdEfGhIjKlMnOpQrStUvWxYz012345/confirm">r</a>
            <form action="https://login.microsoftonline.com/common/SECRETSECRETSECRETSECRET1/x"></form>
            <img src="short/segments/only.png">"#,
        );
        assert!(!out.contains("SECRET") && !out.contains("AbCdEf"), "{out}");
        line_with(&out, &["href=/reset/<32 chars>/confirm"]);
        line_with(
            &out,
            &["action=https://login.microsoftonline.com/common/<25 chars>/x"],
        );
        line_with(&out, &["src=short/segments/only.png"]);
    }

    #[test]
    fn non_ascii_email_addresses_are_scrubbed() {
        let out = redact("<p>mail jörg.müller@bücher-straße.de of p.s@exämple.nl.</p>");
        for s in ["jörg", "müller", "bücher", "exämple", "@"] {
            assert!(!out.contains(s), "{s} left in:\n{out}");
        }
        line_with(&out, &["| mail [redacted] of [redacted]."]);
    }

    #[test]
    fn long_text_is_cut() {
        let out = redact(&format!("<p>{}</p>", "woord ".repeat(100)));
        let line = line_with(&out, &["| woord"]);
        assert!(line.trim().chars().count() <= 2 + 201, "{line}");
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
        assert!(
            dump.html.contains("name=Context value=<6 chars>"),
            "{}",
            dump.html
        );
        let shown = format!("{dump:?}");
        assert!(
            !shown.contains("Context") && !shown.contains("SECRET"),
            "{shown}"
        );
        assert!(shown.contains("bytes"), "{shown}");
    }
}
