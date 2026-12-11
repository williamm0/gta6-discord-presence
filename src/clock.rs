//! Dates without a library. Times are Unix seconds or milliseconds.
use crate::win;
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now_ms() -> i64 {
    unix_ms(SystemTime::now())
}

pub fn unix_ms(t: SystemTime) -> i64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_millis()).unwrap_or(i64::MAX),
        Err(_) => 0,
    }
}

/// "2026-01-31 18:05:09" in UTC.
pub fn utc_text(seconds: i64) -> String {
    let (y, mo, d) = date(seconds.div_euclid(86400));
    let t = seconds.rem_euclid(86400);
    format!("{y:04}-{mo:02}-{d:02} {:02}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60)
}

/// The same on this PC's clock.
pub fn local_text(seconds: i64) -> String {
    utc_text(win::local_seconds(seconds))
}

/// Seconds at the start of `text` written as `pattern` says, where "YYYYMMDDhhmmss" are digits
/// and anything else must match. No time zone is applied.
pub fn parse(text: &[u8], pattern: &str) -> Option<i64> {
    let mut field = [0i64; 6]; // Y M D h m s
    if text.len() < pattern.len() {
        return None;
    }
    for (&c, &p) in text.iter().zip(pattern.as_bytes()) {
        match b"YMDhms".iter().position(|&k| k == p).and_then(|i| field.get_mut(i)) {
            Some(f) if c.is_ascii_digit() => *f = *f * 10 + i64::from(c - b'0'),
            None if c == p => {}
            _ => return None,
        }
    }
    let [y, mo, d, h, mi, s] = field;
    if y < 1970 || !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || s > 60 {
        return None;
    }
    Some(days(y, mo, d) * 86400 + h * 3600 + mi * 60 + s)
}

/// Days since 1970 of a date in the Gregorian calendar, counted in years that begin in March.
fn days(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let day_of_year = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    y * 365 + y.div_euclid(4) - y.div_euclid(100) + y.div_euclid(400) + day_of_year - 719_468
}

/// The other way round: year, month, day.
fn date(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let e = z.rem_euclid(146_097);
    let year = (e - e / 1460 + e / 36_524 - e / 146_096) / 365;
    let day_of_year = e - (365 * year + year / 4 - year / 100);
    let m = (5 * day_of_year + 2) / 153;
    let month = if m < 10 { m + 3 } else { m - 9 };
    let y = year + era * 400 + i64::from(month <= 2);
    (y, month, day_of_year - (153 * m + 2) / 5 + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_dates() {
        assert_eq!(utc_text(0), "1970-01-01 00:00:00");
        assert_eq!(utc_text(1_709_210_096), "2024-02-29 12:34:56");
        assert_eq!(utc_text(4_102_444_799), "2099-12-31 23:59:59");
    }

    #[test]
    fn parses_what_it_writes() {
        for day in 0..60_000 {
            let s = day * 86400 + 12_345;
            assert_eq!(parse(utc_text(s).as_bytes(), "YYYY-MM-DD hh:mm:ss"), Some(s));
        }
    }

    #[test]
    fn refuses_other_text() {
        for bad in ["", "2026-01-0", "2026-13-01", "2026-00-01", "2026-01-32", "abcd-01-01", "2026/01/01", "1969-01-01"]
        {
            assert_eq!(parse(bad.as_bytes(), "YYYY-MM-DD"), None, "{bad}");
        }
    }
}
