//! The local date and time, for daily notes, templates and pasted images' names (GTK nevis
//! takes them from GLib's `DateTime::now_local`).

/// Now, `days` from today, in the local time zone: (year, month, day, hour, minute, second).
pub fn local(days: i64) -> (i32, u32, u32, u32, u32, u32) {
    use chrono::{Datelike, Local, TimeDelta, Timelike};
    let Some(t) = TimeDelta::try_days(days).and_then(|d| Local::now().checked_add_signed(d)) else {
        return (1970, 1, 1, 0, 0, 0);
    };
    (t.year(), t.month(), t.day(), t.hour(), t.minute(), t.second())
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
