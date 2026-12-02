//! Calendar arithmetic and the time in the Netherlands, without a time zone database (EU summer
//! time rule). Shared by every source: Ans writes local Dutch times, Brightspace UTC.

/// Days since 1970-01-01 → (year, month, day) (H. Hinnant's civil-from-days).
pub fn civil(days: i64) -> (i64, u32, u32) {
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
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = i64::from((m + 9) % 12);
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Whether `d` is a day of month `m` in year `y`.
fn valid_day(y: i64, m: u32, d: u32) -> bool {
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let days = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    (1..=days).contains(&d)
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

/// Local Dutch time at `unix` seconds, to the minute (`2026-12-02T09:30`).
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

/// Seconds since the Unix epoch now.
pub fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// The current local Dutch time, to the minute.
pub fn amsterdam_now() -> String {
    amsterdam_local(unix_now())
}

/// `YYYY-MM-DD` and the rest after it, as numbers; `None` when the date does not exist.
fn date_part(text: &str) -> Option<(i64, u32, u32, &str)> {
    let b = text.as_bytes();
    if b.len() < 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let num = |r: std::ops::Range<usize>| -> Option<u32> {
        let s = text.get(r)?;
        s.bytes()
            .all(|c| c.is_ascii_digit())
            .then(|| s.parse().ok())?
    };
    let (y, m, d) = (i64::from(num(0..4)?), num(5..7)?, num(8..10)?);
    valid_day(y, m, d).then_some((y, m, d, &text[10..]))
}

/// `HH:MM` (and optionally `:SS`) at the start of `text` → seconds of the day and the rest.
fn time_part(text: &str) -> Option<(i64, &str)> {
    let two = |s: &str| -> Option<i64> {
        (s.len() == 2 && s.bytes().all(|c| c.is_ascii_digit())).then(|| s.parse().ok())?
    };
    let h = two(text.get(0..2)?)?;
    (text.get(2..3)? == ":").then_some(())?;
    let mi = two(text.get(3..5)?)?;
    let (s, rest) = match text.get(5..6) {
        Some(":") => (two(text.get(6..8)?)?, &text[8..]),
        _ => (0, &text[5..]),
    };
    (h < 24 && mi < 60 && s < 60).then_some((h * 3600 + mi * 60 + s, rest))
}

/// A UTC time as Brightspace writes it (`2026-10-30T16:00:00.000Z`, also without milliseconds)
/// → Unix seconds.
pub fn unix_from_utc(text: &str) -> Option<i64> {
    let (y, m, d, rest) = date_part(text.trim())?;
    let rest = rest.strip_prefix('T')?;
    let (secs, rest) = time_part(rest)?;
    let rest = match rest.strip_prefix('.') {
        Some(frac) => {
            let digits = frac.bytes().take_while(u8::is_ascii_digit).count();
            (digits > 0).then_some(())?;
            &frac[digits..]
        }
        None => rest,
    };
    (rest == "Z").then_some(days_from_civil(y, m, d) * 86_400 + secs)
}

/// Unix seconds → UTC as Brightspace takes it (`2026-10-30T16:00:00.000Z`).
pub fn utc_text(unix: i64) -> String {
    let (y, m, d) = civil(unix.div_euclid(86_400));
    let s = unix.rem_euclid(86_400);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.000Z",
        s / 3600,
        s % 3600 / 60,
        s % 60
    )
}

/// A local Dutch date (`2026-12-02`, midnight) or time (`2026-12-02T09:30`) → Unix seconds.
pub fn unix_from_local(text: &str) -> Option<i64> {
    let (y, m, d, rest) = date_part(text.trim())?;
    let secs = match rest {
        "" => 0,
        t => {
            let (secs, rest) = time_part(t.strip_prefix('T')?)?;
            rest.is_empty().then_some(secs)?
        }
    };
    let naive = days_from_civil(y, m, d) * 86_400 + secs;
    // the offset at that local time (within the hour of a switch either answer is fine)
    let offset = amsterdam_offset(naive - 3600);
    Some(naive - offset)
}

/// The day number (days since 1970-01-01) of a local date `YYYY-MM-DD`; `None` for anything else.
pub fn day_number(s: &str) -> Option<i64> {
    if s.len() != 10 {
        return None;
    }
    unix_from_local(s)?;
    let (y, m, d) = (s.get(..4)?, s.get(5..7)?, s.get(8..)?);
    Some(days_from_civil(
        y.parse().ok()?,
        m.parse().ok()?,
        d.parse().ok()?,
    ))
}

/// Unix time of local (Dutch) midnight at the start of day number `days`.
pub fn local_midnight(days: i64) -> Option<i64> {
    let (y, m, d) = civil(days);
    unix_from_local(&format!("{y:04}-{m:02}-{d:02}"))
}

/// A UTC time from Brightspace as local Dutch time (`2026-10-30T17:00`).
pub fn local_from_utc(text: &str) -> Option<String> {
    unix_from_utc(text).map(amsterdam_local)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn day_numbers_and_local_midnights() {
        assert_eq!(day_number("1970-01-02"), Some(1));
        assert_eq!(day_number("2026-12-02"), Some(days_from_civil(2026, 12, 2)));
        assert_eq!(day_number("2026-12-2"), None);
        assert_eq!(day_number("2026-13-01"), None);
        // winter: midnight in Amsterdam is 23:00 UTC the day before
        let d = day_number("2026-12-02").unwrap();
        assert_eq!(
            local_midnight(d).map(utc_text).as_deref(),
            Some("2026-12-01T23:00:00.000Z")
        );
        // summer: 22:00 UTC
        let d = day_number("2026-07-01").unwrap();
        assert_eq!(
            local_midnight(d).map(utc_text).as_deref(),
            Some("2026-06-30T22:00:00.000Z")
        );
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

    #[test]
    fn brightspace_utc_times() {
        assert_eq!(
            unix_from_utc("2026-12-02T08:30:00.000Z"),
            Some(1_796_200_200)
        );
        assert_eq!(unix_from_utc("2026-12-02T08:30:00Z"), Some(1_796_200_200));
        assert_eq!(utc_text(1_796_200_200), "2026-12-02T08:30:00.000Z");
        assert_eq!(
            local_from_utc("2026-10-30T16:00:00.000Z").as_deref(),
            Some("2026-10-30T17:00")
        );
        for bad in [
            "2026-12-02",
            "2026-12-02T08:30:00",
            "2026-12-02T08:30:00+01:00",
            "2026-02-30T08:30:00Z",
            "2026-12-02T24:00:00Z",
            "2026-12-02T08:30:00.Z",
            "x",
        ] {
            assert_eq!(unix_from_utc(bad), None, "{bad}");
        }
    }

    #[test]
    fn local_dates_and_times() {
        assert_eq!(unix_from_local("2026-12-02T09:30"), Some(1_796_200_200));
        assert_eq!(
            unix_from_local("2026-12-02")
                .map(amsterdam_local)
                .as_deref(),
            Some("2026-12-02T00:00")
        );
        assert_eq!(unix_from_local("2026-07-01T12:00"), Some(1_782_900_000));
        for bad in [
            "2026-13-01",
            "2026-12-02 09:30",
            "2026-12-02T9:30",
            "02-12-2026",
        ] {
            assert_eq!(unix_from_local(bad), None, "{bad}");
        }
    }
}
