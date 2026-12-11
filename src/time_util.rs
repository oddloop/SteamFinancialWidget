use std::time::{SystemTime, UNIX_EPOCH};

use crate::win32::{FILETIME, FileTimeToLocalFileTime, FileTimeToSystemTime, SYSTEMTIME};

const UNIX_EPOCH_IN_FILETIME_TICKS: i64 = 116_444_736_000_000_000;
const TICKS_PER_SECOND: i64 = 10_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct CivilDate {
    pub year: i32,
    pub month: u32,
    pub day: u32,
}

impl CivilDate {
    pub fn new(year: i32, month: u32, day: u32) -> Option<Self> {
        if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
            return None;
        }
        let d = Self { year, month, day };
        // Round-trip check validates exact month length and leap years.
        if Self::from_unix_days(d.to_unix_days()) == d {
            Some(d)
        } else {
            None
        }
    }

    /// Returns today's date in US Pacific Time (America/Los_Angeles, PST UTC-8 / PDT UTC-7),
    /// matching Steam `IPartnerFinancialsService` daily sales date boundaries.
    pub fn today_pacific() -> Self {
        Self::pacific_from_unix_secs(now_unix_secs())
    }

    /// Converts a Unix UTC timestamp to its civil date in US Pacific Time (PST/PDT with US DST rules).
    pub fn pacific_from_unix_secs(unix_secs: i64) -> Self {
        let offset_secs = us_pacific_offset_secs(unix_secs);
        Self::from_unix_secs(unix_secs + offset_secs)
    }

    pub fn from_unix_secs(unix_secs: i64) -> Self {
        let days = unix_secs.div_euclid(86_400);
        Self::from_unix_days(days)
    }

    /// Day of week where `0 = Sunday, 1 = Monday, ..., 6 = Saturday` (1970-01-01 was Thursday = 4).
    pub fn weekday(self) -> u32 {
        (self.to_unix_days() + 4).rem_euclid(7) as u32
    }

    /// Howard Hinnant's exact civil_from_days algorithm (days since 1970-01-01).
    pub fn from_unix_days(days: i64) -> Self {
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = (z - era * 146_097) as u64;
        let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
        let y = (yoe as i64) + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        let year = (y + if m <= 2 { 1 } else { 0 }) as i32;
        Self {
            year,
            month: m as u32,
            day: d as u32,
        }
    }

    /// Howard Hinnant's exact days_from_civil algorithm (days since 1970-01-01).
    pub fn to_unix_days(self) -> i64 {
        let y = (self.year as i64) - if self.month <= 2 { 1 } else { 0 };
        let era = y.div_euclid(400);
        let yoe = (y - era * 400) as u64;
        let m = self.month as u64;
        let d = self.day as u64;
        let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + (doe as i64) - 719_468
    }

    pub fn add_days(self, delta: i64) -> Self {
        Self::from_unix_days(self.to_unix_days() + delta)
    }

    pub fn format_iso(self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }

    pub fn format_mm_dd(self) -> String {
        format!("{:02}-{:02}", self.month, self.day)
    }

    pub fn parse_flexible(raw: &str) -> Option<Self> {
        let s = raw.trim();
        let b = s.as_bytes();
        if b.len() == 10 && (b[4] == b'-' || b[4] == b'/') && b[7] == b[4] {
            let y = s[0..4].parse::<i32>().ok()?;
            let m = s[5..7].parse::<u32>().ok()?;
            let d = s[8..10].parse::<u32>().ok()?;
            return Self::new(y, m, d);
        }
        if b.len() == 8 && b.iter().all(|c| c.is_ascii_digit()) {
            let y = s[0..4].parse::<i32>().ok()?;
            let m = s[4..6].parse::<u32>().ok()?;
            let d = s[6..8].parse::<u32>().ok()?;
            return Self::new(y, m, d);
        }
        None
    }
}

pub fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Computes the exact US Pacific Time UTC offset (`-8h` PST or `-7h` PDT) for a Unix UTC timestamp
/// under US Energy Policy Act of 2005 DST rules (2nd Sunday of March 02:00 PST = 10:00 UTC to
/// 1st Sunday of November 02:00 PDT = 09:00 UTC).
pub fn us_pacific_offset_secs(unix_secs: i64) -> i64 {
    let year = CivilDate::from_unix_secs(unix_secs).year;
    let mar1 = CivilDate::new(year, 3, 1).unwrap();
    let mar_first_sun = 1 + (7 - mar1.weekday()) % 7;
    let mar_second_sun = mar_first_sun + 7;
    let dst_start_utc =
        CivilDate::new(year, 3, mar_second_sun).unwrap().to_unix_days() * 86_400 + 10 * 3600;

    let nov1 = CivilDate::new(year, 11, 1).unwrap();
    let nov_first_sun = 1 + (7 - nov1.weekday()) % 7;
    let dst_end_utc =
        CivilDate::new(year, 11, nov_first_sun).unwrap().to_unix_days() * 86_400 + 9 * 3600;

    if unix_secs >= dst_start_utc && unix_secs < dst_end_utc {
        -7 * 3600
    } else {
        -8 * 3600
    }
}

pub fn format_utc_iso(unix_secs: i64) -> String {
    let date = CivilDate::from_unix_secs(unix_secs);
    let rem = unix_secs.rem_euclid(86_400);
    let h = rem / 3600;
    let m = (rem % 3600) / 60;
    let s = rem % 60;
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        date.year, date.month, date.day, h, m, s
    )
}

/// Parses ISO-8601 UTC/offset timestamps like `2026-12-10T19:51:58.4281611+00:00` or `...Z`.
pub fn parse_iso_utc(raw: &str) -> Option<i64> {
    let s = raw.trim();
    if s.len() < 19 {
        return None;
    }
    let date = CivilDate::parse_flexible(&s[0..10])?;
    let sep = s.as_bytes()[10];
    if sep != b'T' && sep != b't' && sep != b' ' {
        return None;
    }
    let h = s[11..13].parse::<i64>().ok()?;
    let m = s[14..16].parse::<i64>().ok()?;
    let sec = s[17..19].parse::<i64>().ok()?;
    if h > 23 || m > 59 || sec > 60 {
        return None;
    }

    let mut rest = &s[19..];
    if let Some(dot_rest) = rest.strip_prefix('.') {
        let frac_len = dot_rest.bytes().take_while(|b| b.is_ascii_digit()).count();
        rest = &dot_rest[frac_len..];
    }

    let offset_secs: i64 = if rest.is_empty() || rest == "Z" || rest == "z" {
        0
    } else if rest.len() >= 6 && (rest.starts_with('+') || rest.starts_with('-')) {
        let sign = if rest.starts_with('-') { -1 } else { 1 };
        let oh = rest[1..3].parse::<i64>().ok()?;
        let om = rest[4..6].parse::<i64>().ok()?;
        sign * (oh * 3600 + om * 60)
    } else {
        0
    };

    Some(date.to_unix_days() * 86_400 + h * 3600 + m * 60 + sec - offset_secs)
}

pub fn unix_to_local_systemtime(unix_secs: i64) -> Option<SYSTEMTIME> {
    let ticks = unix_secs.checked_mul(TICKS_PER_SECOND)?.checked_add(UNIX_EPOCH_IN_FILETIME_TICKS)?;
    if ticks < 0 {
        return None;
    }
    let ft_utc = FILETIME {
        dwLowDateTime: (ticks as u64 & 0xFFFF_FFFF) as u32,
        dwHighDateTime: ((ticks as u64) >> 32) as u32,
    };
    let mut ft_local = FILETIME::default();
    let mut st = SYSTEMTIME::default();
    unsafe {
        if FileTimeToLocalFileTime(&ft_utc, &mut ft_local) == 0 {
            return None;
        }
        if FileTimeToSystemTime(&ft_local, &mut st) == 0 {
            return None;
        }
    }
    Some(st)
}

pub fn format_local_hhmm(unix_secs: i64) -> String {
    if let Some(st) = unix_to_local_systemtime(unix_secs) {
        format!("{:02}:{:02}", st.wHour, st.wMinute)
    } else {
        let rem = unix_secs.rem_euclid(86_400);
        format!("{:02}:{:02}", rem / 3600, (rem % 3600) / 60)
    }
}

pub fn format_local_full(unix_secs: i64) -> String {
    if let Some(st) = unix_to_local_systemtime(unix_secs) {
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}",
            st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute
        )
    } else {
        format_utc_iso(unix_secs)
    }
}
