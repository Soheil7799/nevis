//! The local date and time, for daily notes, templates and pasted images' names (GTK nevis
//! takes them from GLib's `DateTime::now_local`).

/// Now, `days` from today, in the local time zone: (year, month, day, hour, minute, second).
pub fn local(days: i64) -> (i32, u32, u32, u32, u32, u32) {
    // SAFETY: `time(NULL)` only reads the clock.
    let now = unsafe { libc::time(std::ptr::null_mut()) } + days as libc::time_t * 86_400;
    // SAFETY: a zeroed `tm` is a valid value (plain integers and a null zone name pointer).
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: both pointers are to live locals; `localtime_r` is the thread-safe form.
    if unsafe { libc::localtime_r(&now, &mut tm) }.is_null() {
        return (1970, 1, 1, 0, 0, 0);
    }
    let part = |n: libc::c_int| u32::try_from(n).unwrap_or(0);
    (tm.tm_year + 1900, part(tm.tm_mon + 1), part(tm.tm_mday), part(tm.tm_hour), part(tm.tm_min), part(tm.tm_sec))
}

/// The date `days` from today (0: today).
pub fn today(days: i64) -> (i32, u32, u32) {
    let (year, month, day, ..) = local(days);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    #[test]
    fn tomorrow_is_one_day_on() {
        let (today, tomorrow) = (super::today(0), super::today(1));
        let days = |(y, m, d): (i32, u32, u32)| nevis_core::gantt::days_from_civil(i64::from(y), m, d);
        // One day on, give or take a clock change at midnight.
        assert!((days(tomorrow) - days(today) - 1).abs() <= 1);
        assert!(today.0 >= 2026 && (1..=12).contains(&today.1));
    }
}
