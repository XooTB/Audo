//! How often is too often, and who counts as the same visitor.

use crate::site::*;
use serde_json::json;

const ANN: &str = "ann@example.org";

fn from(site: &Site, ip: &str, path: &str, body: serde_json::Value) -> u16 {
    site.send("POST", path, &[(IP, ip)], &body.to_string()).status
}

/// How many of `tries` got something else than "too often".
fn allowed(tries: usize, ask: impl Fn(usize) -> u16) -> usize {
    (0..tries).filter(|n| ask(*n) != 429).count()
}

#[test]
fn codes() {
    let site = Site::new();
    // To one address, wherever the visitors come from.
    assert_eq!(allowed(8, |_| site.post("/v1/code", json!({ "email": ANN })).status), 4);
    site.post("/v1/code", json!({ "email": " ANN@example.org" })).refused(429, "too-often");
    site.post("/v1/code", json!({ "email": "bob@example.org" })).ok();
    // From one visitor, to whatever address.
    let send = |ip: &str, n: usize| from(&site, ip, "/v1/code", json!({ "email": format!("{n}@example.org") }));
    assert_eq!(allowed(15, |n| send("192.0.2.1", n)), 10);
    assert_eq!(send("192.0.2.2", 100), 200);
    // What is refused isn't mailed.
    until("the mails", || site.mails.lock().unwrap().len() == 4 + 1 + 10 + 1);
}

#[test]
fn passwords() {
    let site = Site::new();
    site.sign_up(ANN);
    let sign_in = |email: &str| json!({ "email": email, "password": "wrong password", "device": "" });
    // For one person, from anywhere. After that not even the right one helps.
    assert_eq!(allowed(14, |_| site.post("/v1/signin", sign_in(ANN)).status), 10);
    site.post("/v1/signin", json!({ "email": ANN, "password": PASSWORD, "device": "" })).refused(429, "too-often");
    // From one visitor, for anyone, with codes and passwords counted together.
    let code = json!({ "email": ANN, "code": "1", "password": PASSWORD, "device": "" });
    assert_eq!(allowed(12, |_| from(&site, "192.0.2.1", "/v1/password", code.clone())), 12);
    let count = allowed(14, |n| from(&site, "192.0.2.1", "/v1/signin", sign_in(&format!("{n}@example.org"))));
    assert!((8..=9).contains(&count), "{count}"); // it refills by one in ten seconds
    assert_eq!(from(&site, "192.0.2.2", "/v1/password", code), 403);
}

#[test]
fn requests() {
    let site = Site::new();
    let (one, two, bob) = (site.sign_up(ANN), site.sign_in(ANN, "two"), site.sign_up("bob@example.org"));
    let devices = |phone: &Phone| phone.ask("GET", "/v1/devices", "").status;
    let count = allowed(160, |_| devices(&one));
    assert!((120..130).contains(&count), "{count}");
    // One device that asks all the time doesn't stop the others, and nobody stops another person.
    let count = allowed(160, |_| devices(&two));
    assert!((100..130).contains(&count), "{count}");
    // All of a person's devices together have a limit too.
    let three = site.sign_in(ANN, "three");
    let count = allowed(60, |_| devices(&three));
    assert!(count < 30, "{count}");
    assert_eq!(devices(&bob), 200);
}

/// An export is as big as the account, so a few at once would fill the server's memory.
#[test]
fn exports() {
    let site = Site::new();
    let (one, bob) = (site.sign_up(ANN), site.sign_up("bob@example.org"));
    assert_eq!(allowed(6, |_| one.ask("GET", "/v1/export", "").status), 3);
    one.sync("", &[]);
    bob.ask("GET", "/v1/export", "").ok();
}

/// Each one leaves something in the database, and nobody needs an account for it.
#[test]
fn starting_with_google() {
    let site = Site::new();
    let start = format!("/google/start?challenge={}&back=audo%3Asignin", "0".repeat(64));
    assert_eq!(allowed(25, |_| site.send("GET", &start, &[(IP, "192.0.2.1")], "").status), 20);
    assert_eq!(site.send("GET", &start, &[(IP, "192.0.2.2")], "").status, 303);
    let left: i64 = site.open_db().query_row("SELECT count(*) FROM ticket", [], |r| r.get(0)).unwrap();
    assert_eq!(left, 21);
}

/// Without a proxy in front, whatever a visitor says about where they come from is ignored.
#[test]
fn a_header_nobody_vouches_for() {
    let site = Site::with(CAP, None);
    let count = allowed(15, |n| {
        let (ip, body) = (format!("192.0.2.{n}"), json!({ "email": format!("{n}@example.org") }));
        let headers = [(IP, &*ip), ("X-Forwarded-For", &*ip), ("Forwarded", &*ip), ("Fly-Client-IP", &*ip)];
        site.send("POST", "/v1/code", &headers, &body.to_string()).status
    });
    assert_eq!(count, 10);
}

#[test]
fn the_header_of_the_proxy() {
    let site = Site::new();
    let send = |n: usize, ips: &[&str]| {
        let headers: Vec<_> = ips.iter().map(|ip| (IP, *ip)).collect();
        site.send("POST", "/v1/code", &headers, &json!({ "email": format!("{n}@example.org") }).to_string()).status
    };
    // A home gets a whole range of these.
    assert_eq!(allowed(15, |n| send(n, &[&format!("2001:db8:1:2:{n:x}::1")])), 10);
    assert_eq!(send(100, &["2001:db8:1:3::1"]), 200);
    // The old form and the new one are one address.
    assert_eq!(allowed(15, |n| send(200 + n, &[["192.0.2.7", "::ffff:192.0.2.7"][n % 2]])), 10);
    // Some proxies add a line and leave the visitor's own in front of it.
    assert_eq!(allowed(15, |n| send(300 + n, &[&format!("198.51.100.{n}"), "192.0.2.8"])), 10);
    // Nonsense doesn't help either.
    assert_eq!(allowed(15, |n| send(400 + n, &[&format!("nonsense {n}")])), 10);
}
