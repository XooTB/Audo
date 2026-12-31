//! How often someone may ask for something: a bucket that starts full and refills steadily.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::Instant;

#[derive(Default)]
pub struct Limits(Mutex<HashMap<String, (f64, Instant)>>);

impl Limits {
    /// `burst` at once, then one every `seconds`.
    pub fn allow(&self, key: String, burst: f64, seconds: f64) -> bool {
        let mut all = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        if all.len() > 100_000 {
            all.retain(|_, (_, last)| now.duration_since(*last).as_secs() < 3600);
        }
        let (left, last) = all.entry(key).or_insert((burst, now));
        *left = (*left + now.duration_since(*last).as_secs_f64() / seconds).min(burst);
        *last = now;
        let ok = *left >= 1.0;
        if ok {
            *left -= 1.0;
        }
        ok
    }
}

/// One home gets a whole range of IPv6 addresses, so those count as one.
pub fn neighbourhood(ip: IpAddr) -> String {
    match ip.to_canonical() {
        IpAddr::V4(ip) => ip.to_string(),
        IpAddr::V6(ip) => ip.segments()[..4].iter().map(|s| format!("{s:x}:")).collect(),
    }
}

#[test]
fn buckets() {
    let limits = Limits::default();
    let tries = |key: &str| (0..5).filter(|_| limits.allow(key.into(), 3.0, 0.05)).count();
    assert_eq!((tries("a"), tries("a"), tries("b")), (3, 0, 3));
    std::thread::sleep(std::time::Duration::from_millis(60));
    assert_eq!(tries("a"), 1);
    assert_eq!(neighbourhood("2001:db8:1:2:3::4".parse().unwrap()), neighbourhood("2001:db8:1:2::".parse().unwrap()));
    assert_eq!(neighbourhood("::ffff:10.0.0.1".parse().unwrap()), "10.0.0.1");
}
