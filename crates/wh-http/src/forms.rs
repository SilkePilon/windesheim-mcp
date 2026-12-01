//! HTML forms: parsing with a real HTML parser (SSO values contain unescaped `>`), detecting SSO
//! auto-submit forms, and reading element text.

use scraper::{ElementRef, Html, Selector};
use url::Url;

/// Field names that mark a form as an automatic SSO hand-off (SAML POST binding or WS-Federation).
/// OAuth `code` forms are deliberately not included: the Entra flow reads them itself.
pub const AUTOPOST_FIELDS: [&str; 3] = ["SAMLResponse", "SAMLRequest", "wresult"];

#[derive(Clone, PartialEq, Eq)]
pub struct Form {
    pub id: Option<String>,
    pub action: Option<String>,
    /// Lowercase HTTP method (`get` when the form has none).
    pub method: String,
    /// Successful controls in document order (submit buttons and unchecked boxes excluded).
    pub fields: Vec<(String, String)>,
}

/// Field values (passwords, Context, SAML) and the action's query string are never printed.
impl std::fmt::Debug for Form {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let action = self
            .action
            .as_deref()
            .map(|a| a.split(['?', '#']).next().unwrap_or_default());
        let names: Vec<&str> = self.fields.iter().map(|(k, _)| k.as_str()).collect();
        f.debug_struct("Form")
            .field("id", &self.id)
            .field("action", &action)
            .field("method", &self.method)
            .field("fields", &names)
            .finish()
    }
}

impl Form {
    pub fn get(&self, name: &str) -> Option<&str> {
        self.fields
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    pub fn has(&self, name: &str) -> bool {
        self.get(name).is_some()
    }

    pub fn set(&mut self, name: &str, value: impl Into<String>) {
        let value = value.into();
        match self.fields.iter_mut().find(|(k, _)| k == name) {
            Some(field) => field.1 = value,
            None => self.fields.push((name.to_owned(), value)),
        }
    }

    /// Where the form submits to; a missing or empty action means the page itself.
    pub fn target(&self, page_url: &Url) -> Result<Url, url::ParseError> {
        match self.action.as_deref() {
            None | Some("") => Ok(page_url.clone()),
            Some(action) => page_url.join(action),
        }
    }
}

fn selector(css: &str) -> Selector {
    Selector::parse(css).unwrap_or_else(|e| panic!("invalid static selector {css}: {e}"))
}

pub fn parse_forms(html: &str) -> Vec<Form> {
    let doc = Html::parse_document(html);
    let inputs = selector("input[name], textarea[name]");
    doc.select(&selector("form"))
        .map(|form| read_form(form, &inputs))
        .collect()
}

fn read_form(form: ElementRef<'_>, inputs: &Selector) -> Form {
    let el = form.value();
    let fields = form
        .select(inputs)
        .filter_map(|input| {
            let i = input.value();
            let kind = i.attr("type").unwrap_or("text").to_ascii_lowercase();
            if matches!(kind.as_str(), "submit" | "button" | "image" | "reset") {
                return None;
            }
            if matches!(kind.as_str(), "checkbox" | "radio") && i.attr("checked").is_none() {
                return None;
            }
            let name = i.attr("name")?.to_owned();
            let value = if i.name() == "textarea" {
                input.text().collect()
            } else {
                i.attr("value").unwrap_or("").to_owned()
            };
            Some((name, value))
        })
        .collect();
    Form {
        id: el.attr("id").map(str::to_owned),
        action: el.attr("action").map(str::to_owned),
        method: el.attr("method").unwrap_or("get").to_ascii_lowercase(),
        fields,
    }
}

/// The first form that hands an SSO assertion to the next party (see [`AUTOPOST_FIELDS`]).
pub fn find_autopost(html: &str) -> Option<Form> {
    parse_forms(html)
        .into_iter()
        .find(|f| AUTOPOST_FIELDS.iter().any(|k| f.has(k)))
}

/// Text of the first element matching `css`, whitespace collapsed; `None` when missing or empty.
pub fn text_of(html: &str, css: &str) -> Option<String> {
    let doc = Html::parse_document(html);
    let sel = Selector::parse(css).ok()?;
    let el = doc.select(&sel).next()?;
    let text = el
        .text()
        .flat_map(str::split_whitespace)
        .collect::<Vec<_>>()
        .join(" ");
    (!text.is_empty()).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn form_debug_shows_field_names_only() {
        let f = parse_forms(
            r#"<form id="loginForm" action="/adfs/ls/?client-request-id=SECRET-Q" method="post">
            <input name="UserName" value="s1234567"><input name="Password" value="SECRET-PW">
            <input name="Context" value="SECRET-CTX"></form>"#,
        )
        .remove(0);
        let shown = format!("{f:?}");
        assert!(!shown.contains("SECRET"), "{shown}");
        assert!(!shown.contains("s1234567"), "{shown}");
        for part in [
            "loginForm",
            "/adfs/ls/",
            "post",
            "UserName",
            "Password",
            "Context",
        ] {
            assert!(shown.contains(part), "{part} missing: {shown}");
        }
        assert_eq!(f.clone(), f);
    }

    #[test]
    fn parses_fields_with_gt_and_entities() {
        let html = r#"<form id="f" action="/x" method="POST">
            <input type="hidden" name="wresult" value="<a>b>c</a>">
            <input type="hidden" name="wctx" value="a=1&amp;b=2">
            <input type="submit" value="Go">
            <input type="checkbox" name="Kmsi" value="true">
            <input type="checkbox" name="Remember" value="yes" checked>
        </form>"#;
        let forms = parse_forms(html);
        assert_eq!(forms.len(), 1);
        let f = &forms[0];
        assert_eq!(f.id.as_deref(), Some("f"));
        assert_eq!(f.method, "post");
        assert_eq!(
            f.fields,
            vec![
                ("wresult".to_string(), "<a>b>c</a>".to_string()),
                ("wctx".to_string(), "a=1&b=2".to_string()),
                ("Remember".to_string(), "yes".to_string()),
            ]
        );
    }

    #[test]
    fn set_replaces_or_appends() {
        let mut f = parse_forms(r#"<form><input name="a" value="1"></form>"#).remove(0);
        f.set("a", "2");
        f.set("b", "3");
        assert_eq!(f.get("a"), Some("2"));
        assert_eq!(f.get("b"), Some("3"));
        assert!(f.has("b"));
        assert_eq!(f.method, "get");
    }

    #[test]
    fn target_resolves_relative_and_missing_action() {
        let page = Url::parse("https://sts.example/adfs/ls/?x=1").unwrap();
        let rel = parse_forms(r#"<form action="/adfs/ls/?y=2"></form>"#).remove(0);
        assert_eq!(
            rel.target(&page).unwrap().as_str(),
            "https://sts.example/adfs/ls/?y=2"
        );
        let none = parse_forms(r#"<form></form>"#).remove(0);
        assert_eq!(none.target(&page).unwrap(), page);
    }

    #[test]
    fn finds_autopost_form_only_for_sso_fields() {
        let saml = r#"<form id="login"><input name="UserName"></form>
                      <form action="https://sp/acs"><input type="hidden" name="SAMLResponse" value="x"></form>"#;
        assert_eq!(
            find_autopost(saml).unwrap().action.as_deref(),
            Some("https://sp/acs")
        );
        let code = r#"<form action="https://app/auth"><input name="code" value="c"></form>"#;
        assert!(find_autopost(code).is_none());
    }

    #[test]
    fn text_of_collapses_whitespace_and_skips_empty() {
        let html = r#"<p id="n">  7
            9 </p><span id="e"> </span>"#;
        assert_eq!(text_of(html, "#n").as_deref(), Some("7 9"));
        assert_eq!(text_of(html, "#e"), None);
        assert_eq!(text_of(html, "#missing"), None);
    }
}
