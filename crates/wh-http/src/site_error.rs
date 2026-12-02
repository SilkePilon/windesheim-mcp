//! What every source's error type (Ans, Brightspace, later mijn) offers the shared transfer and
//! write steps, so that a download or a write is built the same way for each source.

/// A source's own error, as the shared steps need it.
pub trait SiteError: std::fmt::Display + Sized {
    /// The site's name in messages (`Ans`, `Brightspace`).
    const SITE: &'static str;
    /// The action is not possible; nothing was sent (or the site refused it explicitly).
    fn refused(message: String) -> Self;
    /// A local file or transfer problem.
    fn io(message: String) -> Self;
    /// The site answered `status` for `url` (without query or fragment).
    fn upstream(status: u16, url: String) -> Self;
    /// A write request was sent, but its effect could not be confirmed.
    fn unconfirmed(message: String) -> Self;
    /// Whether this error is reported as it is after a write request was sent, because it
    /// already says what happened (an unconfirmed write; for some sites an explicit refusal).
    /// Every other error then becomes [`SiteError::unconfirmed`].
    fn stands_after_write(&self) -> bool;
}

/// One line of at most 200 characters from an error body (control characters and runs of
/// white space become one space).
pub fn short_body(body: &str) -> String {
    let one: String = body
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut out: String = one.chars().take(200).collect();
    if one.chars().count() > 200 {
        out.push('…');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_body_is_one_line_of_at_most_200_characters() {
        assert_eq!(short_body("  a\r\n\tb\u{1b}[2J  c "), "a b [2J c");
        let long = "é".repeat(250);
        let s = short_body(&long);
        assert_eq!(s.chars().count(), 201);
        assert!(s.ends_with('…'));
        assert_eq!(short_body(""), "");
    }
}
