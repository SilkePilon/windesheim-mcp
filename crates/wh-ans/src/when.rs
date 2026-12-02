//! Ans' Dutch date texts and the current time in the Netherlands, without a time zone database.

use std::sync::LazyLock;

use regex::Regex;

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

/// Days since 1970-01-01 → (year, month, day) (H. Hinnant's civil-from-days).
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// (year, month, day) → days since 1970-01-01.
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = i64::from((m + 9) % 12);
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Unix seconds of 01:00 UTC on the last Sunday of `month` (EU summer time switches).
fn last_sunday_0100_utc(year: i64, month: u32) -> i64 {
    let last = days_from_civil(year, month, 31);
    // 1970-01-01 was a Thursday: weekday 0 = Sunday
    let weekday = (last + 4).rem_euclid(7);
    (last - weekday) * 86_400 + 3600
}

/// UTC offset of the Netherlands at `unix` seconds: +2 h in summer time, else +1 h.
pub fn amsterdam_offset(unix: i64) -> i64 {
    let (year, _, _) = civil(unix.div_euclid(86_400));
    let summer = last_sunday_0100_utc(year, 3) <= unix && unix < last_sunday_0100_utc(year, 10);
    if summer { 7200 } else { 3600 }
}

/// Local Dutch time at `unix` seconds, in the format of [`span`] (`2026-12-02T09:30`).
pub fn amsterdam_local(unix: i64) -> String {
    let t = unix + amsterdam_offset(unix);
    let (y, m, d) = civil(t.div_euclid(86_400));
    let secs = t.rem_euclid(86_400);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}",
        secs / 3600,
        secs % 3600 / 60
    )
}

/// UTC with milliseconds, as JavaScript's `Date.toJSON()` (`2026-12-01T08:14:18.123Z`).
pub fn utc_millis(unix_millis: u64) -> String {
    let secs = (unix_millis / 1000) as i64;
    let (y, m, d) = civil(secs.div_euclid(86_400));
    let s = secs.rem_euclid(86_400);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:03}Z",
        s / 3600,
        s % 3600 / 60,
        s % 60,
        unix_millis % 1000
    )
}

/// The current local Dutch time, in the format of [`span`].
pub fn amsterdam_now() -> String {
    let unix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    amsterdam_local(unix)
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

    #[test]
    fn local_time_rolls_over_the_year() {
        let unix = days_from_civil(2026, 12, 31) * 86_400 + 23 * 3600 + 30 * 60;
        assert_eq!(amsterdam_local(unix), "2027-01-01T00:30");
    }

    #[test]
    fn utc_like_javascript() {
        assert_eq!(utc_millis(1_796_112_858_123), "2026-12-01T08:14:18.123Z");
        assert_eq!(utc_millis(0), "1970-01-01T00:00:00.000Z");
    }

    #[test]
    fn dutch_local_time_follows_summer_time() {
        // 2026-12-02 08:30 UTC = 09:30 CET
        assert_eq!(amsterdam_local(1_796_200_200), "2026-12-02T09:30");
        // 2026-07-01 10:00 UTC = 12:00 CEST
        assert_eq!(amsterdam_local(1_782_900_000), "2026-07-01T12:00");
        // summer time 2026: 29 March 01:00 UTC to 25 October 01:00 UTC
        assert_eq!(amsterdam_offset(1_774_746_000 - 1), 3600);
        assert_eq!(amsterdam_offset(1_774_746_000), 7200);
        assert_eq!(amsterdam_offset(1_792_890_000 - 1), 7200);
        assert_eq!(amsterdam_offset(1_792_890_000), 3600);
    }
}
