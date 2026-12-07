//! The time of day, and dates as text.
//!
//! Everything that asks what time it is asks here, so a test can set the clock and move it
//! together with the timers ([`crate::rt`]): under a paused test runtime [`mock`] ties the
//! wall clock to tokio's clock, which moves only when the test says so. Anywhere else a
//! mocked clock stands still: what a test compares must not depend on how long the machine
//! took to get there. SQLite's own `datetime('now')` is not touched by any of that: it
//! reads the system clock, in tests as in the service.

use std::cell::Cell;
use std::time::{SystemTime, UNIX_EPOCH};

thread_local! {
    /// The time the mocked clock was set to, and tokio's clock at that moment where the
    /// mocked clock moves with it (under a paused runtime)
    static MOCK: Cell<Option<(i64, Option<tokio::time::Instant>)>> = const { Cell::new(None) };
    /// Whether this thread's timers stand still until a test moves them (`rt::run_paused`)
    static TIMERS_PAUSED: Cell<bool> = const { Cell::new(false) };
}

/// Milliseconds since 1970 (`Date.now()`).
pub fn now_ms() -> i64 {
    match MOCK.get() {
        Some((base, Some(since))) => base + i64::try_from(since.elapsed().as_millis()).unwrap_or(i64::MAX),
        Some((base, None)) => base,
        None => system_ms(),
    }
}

/// Whole seconds since 1970.
pub fn now_seconds() -> i64 {
    now_ms().div_euclid(1000)
}

fn system_ms() -> i64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(since) => i64::try_from(since.as_millis()).unwrap_or(i64::MAX),
        Err(before) => -i64::try_from(before.duration().as_millis()).unwrap_or(i64::MAX),
    }
}

/// From now on this thread's clock starts at `ms`. Under a paused test runtime
/// (`rt::run_paused`) it moves with the timers: only when the test advances them. Anywhere
/// else it stands still at `ms` until it is set again. For tests.
pub fn mock(ms: i64) {
    MOCK.set(Some((ms, TIMERS_PAUSED.get().then(tokio::time::Instant::now))));
}

/// For `rt::run_paused`: whether this thread's timers are a test's to move from now on.
#[cfg(test)]
pub(crate) fn timers_paused(paused: bool) {
    TIMERS_PAUSED.set(paused);
}

/// From now on this thread's clock says `ms` and does not move, whatever the timers do
/// (a `Date` mocked by itself, while the timers are real): for a test that compares whole
/// answers, their time stamps included. For tests.
pub fn stand_still(ms: i64) {
    MOCK.set(Some((ms, None)));
}

/// Start the mocked clock at the present moment: time then moves only with the timers.
pub fn mock_now() {
    mock(system_ms());
}

/// Back to the system's clock.
pub fn unmock() {
    MOCK.set(None);
}

const MS_PER_DAY: i64 = 86_400_000;

/// A moment as calendar parts, UTC.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Parts {
    pub year: i64,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    pub millisecond: u32,
}

/// Days since 1970-01-01 as a civil date (Howard Hinnant's algorithm).
const fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + if month <= 2 { 1 } else { 0 }, month, day)
}

/// A civil date as days since 1970-01-01.
const fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = if month > 2 { month - 3 } else { month + 9 } as i64;
    let doy = (153 * mp + 2) / 5 + day as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The calendar parts of a moment, UTC.
pub const fn parts(ms: i64) -> Parts {
    let days = ms.div_euclid(MS_PER_DAY);
    let rest = ms.rem_euclid(MS_PER_DAY);
    let (year, month, day) = civil_from_days(days);
    Parts {
        year,
        month,
        day,
        hour: (rest / 3_600_000) as u32,
        minute: (rest / 60_000 % 60) as u32,
        second: (rest / 1000 % 60) as u32,
        millisecond: (rest % 1000) as u32,
    }
}

/// A formatted ISO-8601 timestamp on the stack for standard 4-digit years (`0..=9999`),
/// falling back to the heap for out-of-range years.
pub enum IsoStr {
    Stack([u8; 24]),
    Heap(String),
}

impl IsoStr {
    pub fn as_str(&self) -> &str {
        match self {
            Self::Stack(buf) => std::str::from_utf8(buf).unwrap_or_default(),
            Self::Heap(s) => s.as_str(),
        }
    }
}

impl std::ops::Deref for IsoStr {
    type Target = str;
    fn deref(&self) -> &str {
        self.as_str()
    }
}

#[inline]
const fn write_2(buf: &mut [u8], at: usize, n: u32) {
    buf[at] = b'0' + (n / 10) as u8;
    buf[at + 1] = b'0' + (n % 10) as u8;
}

#[inline]
const fn write_4(buf: &mut [u8], at: usize, n: u32) {
    buf[at] = b'0' + (n / 1000) as u8;
    buf[at + 1] = b'0' + (n / 100 % 10) as u8;
    buf[at + 2] = b'0' + (n / 10 % 10) as u8;
    buf[at + 3] = b'0' + (n % 10) as u8;
}

/// Format a moment as ISO-8601 without heap allocation for standard 4-digit years.
pub fn iso_buf(ms: i64) -> IsoStr {
    let p = parts(ms);
    if (0..=9999).contains(&p.year) {
        let mut buf = *b"0000-00-00T00:00:00.000Z";
        write_4(&mut buf, 0, p.year as u32);
        write_2(&mut buf, 5, p.month);
        write_2(&mut buf, 8, p.day);
        write_2(&mut buf, 11, p.hour);
        write_2(&mut buf, 14, p.minute);
        write_2(&mut buf, 17, p.second);
        buf[20] = b'0' + (p.millisecond / 100) as u8;
        buf[21] = b'0' + (p.millisecond / 10 % 10) as u8;
        buf[22] = b'0' + (p.millisecond % 10) as u8;
        IsoStr::Stack(buf)
    } else {
        IsoStr::Heap(format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z", p.year, p.month, p.day, p.hour, p.minute, p.second, p.millisecond))
    }
}

/// The present moment as [`iso_buf`] writes it, without heap allocation.
pub fn now_iso_buf() -> IsoStr {
    iso_buf(now_ms())
}

/// `new Date(ms).toISOString()`: "2026-12-05T22:28:14.494Z".
pub fn iso(ms: i64) -> String {
    match iso_buf(ms) {
        IsoStr::Stack(buf) => String::from_utf8(buf.to_vec()).unwrap_or_default(),
        IsoStr::Heap(s) => s,
    }
}

/// The present moment as [`iso`] writes it: the `timestamp` of every answer.
pub fn now_iso() -> String {
    iso(now_ms())
}

/// The day of a moment, UTC: "2026-12-05" (`toISOString().slice(0, 10)`).
pub fn day(ms: i64) -> String {
    let p = parts(ms);
    if (0..=9999).contains(&p.year) {
        let mut buf = *b"0000-00-00";
        write_4(&mut buf, 0, p.year as u32);
        write_2(&mut buf, 5, p.month);
        write_2(&mut buf, 8, p.day);
        String::from_utf8(buf.to_vec()).unwrap_or_default()
    } else {
        format!("{:04}-{:02}-{:02}", p.year, p.month, p.day)
    }
}

/// A moment as SQLite's `datetime()` writes it: "2026-12-05 22:28:14".
pub fn sql_datetime(ms: i64) -> String {
    let p = parts(ms);
    if (0..=9999).contains(&p.year) {
        let mut buf = *b"0000-00-00 00:00:00";
        write_4(&mut buf, 0, p.year as u32);
        write_2(&mut buf, 5, p.month);
        write_2(&mut buf, 8, p.day);
        write_2(&mut buf, 11, p.hour);
        write_2(&mut buf, 14, p.minute);
        write_2(&mut buf, 17, p.second);
        String::from_utf8(buf.to_vec()).unwrap_or_default()
    } else {
        format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", p.year, p.month, p.day, p.hour, p.minute, p.second)
    }
}

/// Milliseconds since 1970 for calendar parts, UTC (`Date.UTC`). `None` for a date that does
/// not exist (month 13, 30 February).
pub fn from_parts(year: i64, month: u32, day: u32, hour: u32, minute: u32, second: u32, millisecond: u32) -> Option<i64> {
    if !(1..=12).contains(&month) || day == 0 || hour > 24 || minute > 59 || second > 59 || millisecond > 999 {
        return None;
    }
    let days = days_from_civil(year, month, day);
    // A day the month does not have comes back as another date
    if civil_from_days(days) != (year, month, day) {
        return None;
    }
    Some(days * MS_PER_DAY + i64::from(hour) * 3_600_000 + i64::from(minute) * 60_000 + i64::from(second) * 1000 + i64::from(millisecond))
}

/// `Date.parse(text)` for the forms the service meets: "2026-12-05", "2026-12-05T22:28:14Z",
/// "2026-12-05T22:28:14.494Z", with "+01:00" in place of "Z", and SQLite's
/// "2026-12-05 22:28:14" (read as UTC). A date and time without a zone is read as UTC, which
/// is this service's local time everywhere it runs. `None` where JavaScript gives NaN.
pub fn parse(text: &str) -> Option<i64> {
    let bytes = text.as_bytes();
    let digits = |from: usize, count: usize| -> Option<u32> {
        let part = bytes.get(from..from + count)?;
        part.iter().all(u8::is_ascii_digit).then(|| part.iter().fold(0u32, |n, b| n * 10 + u32::from(b - b'0')))
    };
    let year = i64::from(digits(0, 4)?);
    if bytes.get(4) != Some(&b'-') || bytes.get(7) != Some(&b'-') {
        return None;
    }
    let (month, day) = (digits(5, 2)?, digits(8, 2)?);
    if bytes.len() == 10 {
        return from_parts(year, month, day, 0, 0, 0, 0);
    }
    if !matches!(bytes.get(10), Some(b'T' | b't' | b' ')) || bytes.get(13) != Some(&b':') {
        return None;
    }
    let (hour, minute) = (digits(11, 2)?, digits(14, 2)?);
    let mut at = 16;
    let mut second = 0;
    let mut millisecond = 0;
    if bytes.get(at) == Some(&b':') {
        second = digits(at + 1, 2)?;
        at += 3;
        if bytes.get(at) == Some(&b'.') {
            let start = at + 1;
            let mut end = start;
            while bytes.get(end).is_some_and(u8::is_ascii_digit) {
                end += 1;
            }
            if end == start {
                return None;
            }
            // Milliseconds are the first three digits; further ones are dropped
            let mut scale = 100;
            for b in &bytes[start..end.min(start + 3)] {
                millisecond += u32::from(b - b'0') * scale;
                scale /= 10;
            }
            at = end;
        }
    }
    let offset_minutes = match bytes.get(at) {
        None => 0,
        Some(b'Z' | b'z') if at + 1 == bytes.len() => 0,
        Some(sign @ (b'+' | b'-')) if bytes.len() == at + 6 && bytes[at + 3] == b':' => {
            let minutes = i64::from(digits(at + 1, 2)?) * 60 + i64::from(digits(at + 4, 2)?);
            if *sign == b'+' { minutes } else { -minutes }
        }
        _ => return None,
    };
    Some(from_parts(year, month, day, hour, minute, second, millisecond)? - offset_minutes * 60_000)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mocked_clock_stands_still_unless_a_test_moves_the_timers() {
        // Outside a runtime, and in one whose time runs: however long the machine takes
        mock(1_796_500_000_000);
        std::thread::sleep(std::time::Duration::from_millis(5));
        assert_eq!(now_ms(), 1_796_500_000_000);
        crate::rt::run(async {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            assert_eq!(now_ms(), 1_796_500_000_000);
            mock(1_796_500_000_500);
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            assert_eq!(now_ms(), 1_796_500_000_500);
        });
        unmock();
        assert!((now_ms() - system_ms()).abs() < 60_000);

        // Under a paused runtime it moves with the timers, by exactly what they are moved
        crate::rt::run_paused(async {
            mock(1_796_500_000_000);
            std::thread::sleep(std::time::Duration::from_millis(5));
            assert_eq!(now_ms(), 1_796_500_000_000);
            crate::rt::advance(1_500).await;
            assert_eq!(now_ms(), 1_796_500_001_500);
        });
        // ...and after it, a clock set by hand stands still again
        mock(7);
        std::thread::sleep(std::time::Duration::from_millis(2));
        assert_eq!(now_ms(), 7);
        unmock();
    }

    #[test]
    fn writes_a_moment_as_javascript_does() {
        assert_eq!(iso(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso(1_796_509_694_494), "2026-12-05T22:28:14.494Z");
        assert_eq!(iso(-1), "1969-12-31T23:59:59.999Z");
        assert_eq!(iso(951_782_400_000), "2000-02-29T00:00:00.000Z");
        assert_eq!(day(1_796_509_694_494), "2026-12-05");
        assert_eq!(sql_datetime(1_796_509_694_494), "2026-12-05 22:28:14");
    }

    #[test]
    fn reads_the_forms_the_service_meets() {
        assert_eq!(parse("2026-12-05T22:28:14.494Z"), Some(1_796_509_694_494));
        assert_eq!(parse("2026-12-05T22:28:14Z"), Some(1_796_509_694_000));
        assert_eq!(parse("2026-12-05 22:28:14"), Some(1_796_509_694_000));
        assert_eq!(parse("2026-12-05"), Some(1_796_428_800_000));
        assert_eq!(parse("2026-12-05T23:28:14+01:00"), Some(1_796_509_694_000));
        assert_eq!(parse("2026-12-05T22:28Z"), Some(1_796_509_680_000));
        assert_eq!(parse("2026-12-05T22:28:14.4Z"), Some(1_796_509_694_400));
        assert_eq!(parse("2026-12-05T22:28:14.494999Z"), Some(1_796_509_694_494));
    }

    #[test]
    fn refuses_what_is_no_date() {
        for text in ["", "yesterday", "2026-13-01", "2026-02-30", "2026-12-05T25:00:00Z", "2026-12-05T22:28:14.Z", "2026-12-05X22:28:14", "26-12-05"] {
            assert_eq!(parse(text), None, "{text}");
        }
    }

    #[test]
    fn every_day_of_four_centuries_reads_back() {
        let mut ms = from_parts(1900, 1, 1, 0, 0, 0, 0).unwrap();
        let end = from_parts(2300, 1, 1, 0, 0, 0, 0).unwrap();
        while ms < end {
            assert_eq!(parse(&iso(ms + 12_345_678)), Some(ms + 12_345_678));
            ms += MS_PER_DAY;
        }
    }

    #[test]
    fn a_mocked_clock_starts_where_it_is_set() {
        mock(1_000_000);
        assert!((1_000_000..1_000_050).contains(&now_ms()));
        assert_eq!(now_seconds(), 1000);
        unmock();
        assert!(now_ms() > 1_700_000_000_000);
    }
}
