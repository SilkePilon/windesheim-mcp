//! Pure parsers for Ans pages: `fn(&str) -> Result<T, ParseError>`. They never guess: a page
//! without the structure they need is a [`ParseError`].

mod assignments;
mod courses;
mod feed;
mod schedule;

pub use assignments::assignments;
pub use courses::courses;
pub use feed::results_feed;
pub use schedule::schedule;

use scraper::{ElementRef, Selector};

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

#[cfg(test)]
mod tests {
    use super::*;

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
