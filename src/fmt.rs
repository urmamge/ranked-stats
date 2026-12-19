//! Number and date formatting.

/// 83456 -> "1:23.4"; over an hour -> "1:02:03".
pub fn time(ms: u64) -> String {
    let s = ms / 1000;
    if s >= 3600 {
        return format!("{}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60);
    }
    format!("{}:{:02}.{}", s / 60, s % 60, (ms % 1000) / 100)
}

pub fn time_f(ms: f64) -> String {
    time(ms.max(0.0).round() as u64)
}

/// 83456 -> "1:23".
pub fn time_short(ms: u64) -> String {
    let s = ms / 1000;
    format!("{}:{:02}", s / 60, s % 60)
}

/// Signed seconds: -4200 -> "-4.2s".
pub fn delta(ms: f64) -> String {
    let s = ms / 1000.0;
    if s.abs() >= 60.0 {
        let sign = if s < 0.0 { "-" } else { "+" };
        let a = s.abs();
        return format!("{sign}{}:{:04.1}", (a / 60.0) as u64, a % 60.0);
    }
    format!("{s:+.1}s")
}

/// 0.123 -> "+12%".
pub fn pct_signed(f: f64) -> String {
    match (f * 100.0).round() {
        0.0 => "0%".into(), // not "-0%"
        p => format!("{p:+.0}%"),
    }
}

/// With a capital letter at the start.
pub fn sentence(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

pub fn pct(f: f64) -> String {
    format!("{:.0}%", f * 100.0)
}

pub fn pct1(f: f64) -> String {
    format!("{:.1}%", f * 100.0)
}

pub const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// (year, month 1-12, day, hour, minute) in local time.
pub fn local(unix: i64) -> (i64, u32, u32, u32, u32) {
    let unix = unix + offset_secs(unix);
    let days = unix.div_euclid(86400);
    let secs = unix.rem_euclid(86400);
    // Howard Hinnant's civil_from_days
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = if m <= 2 { y + 1 } else { y };
    (y, m, d, (secs / 3600) as u32, ((secs / 60) % 60) as u32)
}

/// Unix time of local midnight on 1 January.
pub fn year_start(year: i64) -> i64 {
    // Howard Hinnant's days_from_civil, for 1 January
    let y = year - 1;
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + 306;
    let utc = (era * 146097 + doe - 719468) * 86400;
    utc - offset_secs(utc)
}

/// 0 = Monday, in local time.
pub fn weekday(unix: i64) -> usize {
    // 1 January 1970 was a Thursday
    ((unix + offset_secs(unix)).div_euclid(86400) + 3).rem_euclid(7) as usize
}

#[cfg(windows)]
fn offset_secs(unix: i64) -> i64 {
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime, SystemTimeToFileTime};
    let ticks = (unix + 11_644_473_600) as u64 * 10_000_000;
    let ft = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    unsafe {
        let mut utc: SYSTEMTIME = std::mem::zeroed();
        let mut loc: SYSTEMTIME = std::mem::zeroed();
        if FileTimeToSystemTime(&ft, &mut utc) == 0 || SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut loc) == 0 {
            return 0;
        }
        let mut lft: FILETIME = std::mem::zeroed();
        if SystemTimeToFileTime(&loc, &mut lft) == 0 {
            return 0;
        }
        let lt = ((lft.dwHighDateTime as u64) << 32) | lft.dwLowDateTime as u64;
        (lt as i64 - ticks as i64) / 10_000_000
    }
}

/// Linux: the C library's local time zone (from /etc/localtime or TZ).
#[cfg(unix)]
fn offset_secs(unix: i64) -> i64 {
    let t = unix as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::localtime_r(&t, &mut tm) }.is_null() {
        return 0;
    }
    tm.tm_gmtoff as i64
}

#[cfg(not(any(windows, unix)))]
fn offset_secs(_: i64) -> i64 {
    0
}

pub fn date(unix: i64) -> String {
    let (y, m, d, _, _) = local(unix);
    let (ny, ..) = local(now());
    if y == ny {
        format!("{d} {}", MONTHS[m as usize - 1])
    } else {
        format!("{d} {} {y}", MONTHS[m as usize - 1])
    }
}

/// Always with the year.
pub fn full_date(unix: i64) -> String {
    let (y, m, d, _, _) = local(unix);
    format!("{d} {} {y}", MONTHS[m as usize - 1])
}

pub fn date_time(unix: i64) -> String {
    let (_, _, _, h, mi) = local(unix);
    format!("{} {h:02}:{mi:02}", date(unix))
}

/// Unix time of the most recent local midnight.
pub fn local_midnight(unix: i64) -> i64 {
    let (_, _, _, h, mi) = local(unix);
    unix - (h as i64 * 3600 + mi as i64 * 60) - unix.rem_euclid(60)
}

/// Signed minutes and seconds: -17000 -> "-0:17", 11000 -> "+0:11".
pub fn delta_ms(ms: i64) -> String {
    let s = ms.abs() / 1000;
    format!("{}{}:{:02}", if ms < 0 { "−" } else { "+" }, s / 60, s % 60)
}

/// "2026-11-16 1432" (local), for file names.
pub fn stamp(unix: i64) -> String {
    let (y, m, d, h, mi) = local(unix);
    format!("{y}-{m:02}-{d:02} {h:02}{mi:02}")
}

pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn ago(unix: i64) -> String {
    let s = (now() - unix).max(0);
    match s {
        s if s < 3600 => format!("{}m ago", s / 60),
        s if s < 86400 => format!("{}h ago", s / 3600),
        s if s < 86400 * 14 => format!("{}d ago", s / 86400),
        _ => date(unix),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn times() {
        assert_eq!(time(83456), "1:23.4");
        assert_eq!(time(3_723_000), "1:02:03");
        assert_eq!(delta(-4200.0), "-4.2s");
        assert_eq!(delta(75_000.0), "+1:15.0");
        assert_eq!(pct_signed(0.123), "+12%");
        assert_eq!(pct_signed(-0.002), "0%");
        assert_eq!(sentence("couldn't"), "Couldn't");
    }
    #[test]
    fn year_starts() {
        for y in [1999, 2024, 2026, 2027] {
            let t = year_start(y);
            assert_eq!(local(t), (y, 1, 1, 0, 0));
            assert_eq!(local(t - 1).0, y - 1);
        }
        // 1 January 2026 was a Thursday
        assert_eq!(weekday(year_start(2026) + 3600), 3);
    }
    #[test]
    fn dates() {
        // 2026-11-09 12:00 UTC (GMT, no offset in November in the UK)
        let (y, m, d, ..) = local(1794225600 - offset_secs(1794225600));
        assert_eq!((y, m, d), (2026, 11, 9));
    }
}
