//! Ans' Dutch date texts. The time in the Netherlands comes from [`wh_http::clock`] (shared with
//! the other sources).

use std::sync::LazyLock;

use regex::Regex;
pub use wh_http::clock::{amsterdam_local, amsterdam_now, amsterdam_offset, utc_millis};

/// Month abbreviations as Ans writes them (Dutch, `juni`/`juli` in full; English for students with
/// an English UI).
fn month(name: &str) -> Option<u32> {
    let m = match name.to_lowercase().as_str() {
        "jan" => 1,
        "feb" => 2,
        "mrt" | "mar" => 3,
        "apr" => 4,
        "mei" | "may" => 5,
        "jun" | "juni" => 6,
        "jul" | "juli" => 7,
        "aug" => 8,
        "sep" | "sept" => 9,
        "okt" | "oct" => 10,
        "nov" => 11,
        "dec" => 12,
        _ => return None,
    };
    Some(m)
}

static SPAN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(\d{1,2}) (\p{L}{3,4}),? (\d{4}),? (\d{1,2}):(\d{2})\s*-\s*(?:(\d{1,2}) (\p{L}{3,4}),? (\d{4}),? )?(\d{1,2}):(\d{2})",
    )
    .unwrap_or_else(|e| panic!("static regex: {e}"))
});

static DAY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(\d{1,2}) (\p{L}{3,4}),? (\d{4})$")
        .unwrap_or_else(|e| panic!("static regex: {e}"))
});

static TIMER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(\d{4}-\d{2}-\d{2}) (\d{2}:\d{2}:\d{2}) ([+-]\d{2})(\d{2})$")
        .unwrap_or_else(|e| panic!("static regex: {e}"))
});

fn local(day: &str, month_name: &str, year: &str, hour: &str, minute: &str) -> Option<String> {
    let (d, m, y, h, mi): (u32, u32, u32, u32, u32) = (
        day.parse().ok()?,
        month(month_name)?,
        year.parse().ok()?,
        hour.parse().ok()?,
        minute.parse().ok()?,
    );
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let days = match m {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    (1..=days).contains(&d).then_some(())?;
    (h < 24 && mi < 60).then_some(())?;
    Some(format!("{y:04}-{m:02}-{d:02}T{h:02}:{mi:02}"))
}

/// Start and end (local Dutch time, `2026-11-30T09:00`) of an assignment's date line:
/// `13 nov, 2026, 10:30-12:30`, `30 nov, 2026, 09:00-15 dec, 2026, 17:00` or
/// `7 sep, 2026, 11:30-12:35 (60 min)`. `None` for any other text.
pub fn span(text: &str) -> Option<(String, String)> {
    let c = SPAN.captures(text.trim())?;
    let g = |i: usize| c.get(i).map_or("", |m| m.as_str());
    let start = local(g(1), g(2), g(3), g(4), g(5))?;
    let end = if c.get(6).is_some() {
        local(g(6), g(7), g(8), g(9), g(10))?
    } else {
        local(g(1), g(2), g(3), g(9), g(10))?
    };
    // ISO strings of equal shape compare chronologically
    (end >= start).then_some((start, end))
}

/// `1 dec, 2026` → `2026-12-01`.
pub fn day(text: &str) -> Option<String> {
    let c = DAY.captures(text.trim())?;
    let t = local(&c[1], &c[2], &c[3], "0", "0")?;
    Some(t[..10].to_owned())
}

/// Ans' timer attribute `2026-11-23 09:00:00 +0100` → RFC 3339 `2026-11-23T09:00:00+01:00`.
pub fn timer(text: &str) -> Option<String> {
    let c = TIMER.captures(text.trim())?;
    Some(format!("{}T{}{}:{}", &c[1], &c[2], &c[3], &c[4]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spans_in_every_format_ans_uses() {
        assert_eq!(
            span("13 nov, 2026, 10:30-12:30"),
            Some(("2026-11-13T10:30".into(), "2026-11-13T12:30".into()))
        );
        assert_eq!(
            span("30 nov, 2026, 09:00-15 dec, 2026, 17:00"),
            Some(("2026-11-30T09:00".into(), "2026-12-15T17:00".into()))
        );
        assert_eq!(
            span("7 sep, 2026, 11:30-12:35 (60 min)"),
            Some(("2026-09-07T11:30".into(), "2026-09-07T12:35".into()))
        );
        assert_eq!(
            span("1 juli, 2027, 09:00-5 juli, 2027, 17:00"),
            Some(("2027-07-01T09:00".into(), "2027-07-05T17:00".into()))
        );
        assert_eq!(span("morgen"), None);
        assert_eq!(span("31 feb, 2026, 09:00-10:00"), None);
        assert_eq!(span("29 feb, 2027, 09:00-10:00"), None);
        assert!(span("29 feb, 2028, 09:00-10:00").is_some());
        assert_eq!(span("31 apr, 2026, 09:00-10:00"), None);
        assert_eq!(span("13 nov, 2026, 12:30-10:30"), None);
        assert_eq!(span("15 dec, 2026, 09:00-30 nov, 2026, 17:00"), None);
        assert_eq!(span("30 foo, 2026, 09:00-10:00"), None);
    }

    #[test]
    fn days_and_timers() {
        assert_eq!(day("1 dec, 2026").as_deref(), Some("2026-12-01"));
        assert_eq!(day("1 december 2026"), None);
        assert_eq!(
            timer("2026-11-23 09:00:00 +0100").as_deref(),
            Some("2026-11-23T09:00:00+01:00")
        );
        assert_eq!(timer("2026-11-23T09:00:00Z"), None);
    }

    #[test]
    fn days_must_exist() {
        assert_eq!(day("31 feb, 2026"), None);
        assert_eq!(day("29 feb, 2028").as_deref(), Some("2028-02-29"));
    }
}
