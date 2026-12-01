//! Pure parsers for Ans pages: `fn(&str) -> Result<T, ParseError>`. They never guess: a page
//! without the structure they need is a [`ParseError`].

mod assignments;
mod courses;
mod feed;
mod files;
mod grading;
mod result;
mod schedule;
mod uploads;

pub use assignments::assignments;
pub use courses::courses;
pub use feed::results_feed;
pub use files::result_files;
pub use grading::grading;
pub use result::result;
pub use schedule::schedule;
pub use uploads::uploads;

use std::sync::LazyLock;

use regex::Regex;
use scraper::{ElementRef, Selector};

use crate::model::Score;

/// A selector from a static string (a typo is a bug, found by the tests).
pub(crate) fn sel(css: &str) -> Selector {
    Selector::parse(css).unwrap_or_else(|e| panic!("invalid static selector {css}: {e}"))
}

/// The element's text with whitespace collapsed.
pub(crate) fn text(el: ElementRef<'_>) -> String {
    el.text()
        .collect::<Vec<_>>()
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// The number after `/{segment}/` in `href` (`/results/123` → 123 for `results`).
pub(crate) fn id_after(href: &str, segment: &str) -> Option<u64> {
    let marker = format!("/{segment}/");
    let rest = &href[href.find(&marker)? + marker.len()..];
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

/// The first element matching `css` below `root`.
pub(crate) fn first<'a>(root: ElementRef<'a>, css: &str) -> Option<ElementRef<'a>> {
    root.select(&sel(css)).next()
}

/// Its text, `None` when empty.
pub(crate) fn non_empty(s: String) -> Option<String> {
    (!s.is_empty()).then_some(s)
}

static SCORE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^([0-9]+(?:[.,][0-9]+)?)\s*/\s*([0-9]+(?:[.,][0-9]+)?)(?:\s*\(([^)]*)\))?$")
        .unwrap_or_else(|e| panic!("static regex: {e}"))
});

/// `6.0 / 8.0 (75%)` or `2 / 4`; `None` for anything else (no points yet: `-`, empty).
pub(crate) fn score(text: &str) -> Option<Score> {
    let c = SCORE.captures(text.trim())?;
    Some(Score {
        achieved: c[1].to_owned(),
        max: c[2].to_owned(),
        percent: c.get(3).map(|m| m.as_str().trim().to_owned()),
    })
}

/// The page's `<title>`, without Ans' `Section · ` prefix.
pub fn title(html: &str) -> Option<String> {
    let doc = scraper::Html::parse_document(html);
    let t = text(doc.select(&sel("title")).next()?);
    let t = t
        .split_once('·')
        .map_or(t.as_str(), |(_, rest)| rest)
        .trim();
    non_empty(t.to_owned())
}

/// Whether the element has `class` among its classes.
pub(crate) fn has_class(el: ElementRef<'_>, class: &str) -> bool {
    el.value().classes().any(|c| c == class)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scores() {
        let s = score("6.0 / 8.0 (75%)").unwrap();
        assert_eq!((s.achieved.as_str(), s.max.as_str()), ("6.0", "8.0"));
        assert_eq!(s.percent.as_deref(), Some("75%"));
        assert_eq!(score("2 / 4").unwrap().percent, None);
        assert_eq!(score("- / 4"), None);
        assert_eq!(score(""), None);
    }

    #[test]
    fn comma_decimals() {
        let s = score("6,5 / 10 (65%)").unwrap();
        assert_eq!((s.achieved.as_str(), s.max.as_str()), ("6,5", "10"));
        assert_eq!(s.percent.as_deref(), Some("65%"));
        assert_eq!(s.achieved_f64(), Some(6.5));
        assert_eq!(s.max_f64(), Some(10.0));
    }

    #[test]
    fn ids_after_a_segment() {
        assert_eq!(id_after("/results/123", "results"), Some(123));
        assert_eq!(
            id_after(
                "/universities/178/courses/716245/assignments/9/go_to",
                "assignments"
            ),
            Some(9)
        );
        assert_eq!(id_after("/results/x", "results"), None);
        assert_eq!(id_after("/uploads", "results"), None);
    }
}
