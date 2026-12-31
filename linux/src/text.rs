//! Times and other small texts.

/// 1:02:03, or 4:05.
pub fn clock(ms: u64) -> String {
    let s = ms / 1000;
    match s / 3600 {
        0 => format!("{}:{:02}", s / 60, s % 60),
        h => format!("{h}:{:02}:{:02}", s / 60 % 60, s % 60),
    }
}

/// 3 h 12 min, or 4 min.
pub fn length(ms: u64) -> String {
    let m = (ms + 30_000) / 60_000;
    match (m / 60, m % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

/// 1×, 1.5× or 1.25×.
pub fn speed(speed: f64) -> String {
    format!("{}×", (speed * 100.0).round() / 100.0)
}

/// Today 14:05, Yesterday 14:05, or 3 May 14:05.
pub fn when(ms: i64) -> String {
    let (Ok(then), Ok(now)) = (gtk::glib::DateTime::from_unix_local(ms / 1000), gtk::glib::DateTime::now_local()) else {
        return String::new();
    };
    let day = |d: &gtk::glib::DateTime| (d.year(), d.day_of_year());
    let format = match now.add_days(-1) {
        _ if day(&then) == day(&now) => "Today %H:%M",
        Ok(yesterday) if day(&then) == day(&yesterday) => "Yesterday %H:%M",
        _ if then.year() == now.year() => "%-d %B %H:%M",
        _ => "%-d %B %Y",
    };
    then.format(format).map(Into::into).unwrap_or_default()
}

#[cfg(test)]
#[test]
fn times() {
    assert_eq!([0, 65_000, 3_723_000].map(clock), ["0:00", "1:05", "1:02:03"]);
    assert_eq!([20_000, 240_000, 7_200_000, 11_520_000].map(length), ["0 min", "4 min", "2 h", "3 h 12 min"]);
    assert_eq!([1.0, 1.5, 1.2500001].map(speed), ["1×", "1.5×", "1.25×"]);
}
