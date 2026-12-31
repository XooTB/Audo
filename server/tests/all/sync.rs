//! Records going back and forth between one person's devices.

use crate::site::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

const ANN: &str = "ann@example.org";

fn cursor(answer: &Value) -> &str {
    answer["cursor"].as_str().unwrap()
}

/// Id, time and body of what came back.
fn got(answer: &Value) -> Vec<(&str, i64, &Value)> {
    let records = answer["records"].as_array().unwrap();
    records.iter().map(|r| (r["id"].as_str().unwrap(), r["changed_at"].as_i64().unwrap(), &r["body"])).collect()
}

#[test]
fn the_newest_wins() {
    let site = Site::new();
    let (one, two) = (site.sign_up(ANN), site.sign_in(ANN, "two"));
    let (a, b, none) = (json!({ "by": "a" }), json!({ "by": "b" }), Value::Null);
    let send = |phone: &Phone, at: &str, time: i64, body: &Value| phone.sync(at, &[record("speed", "x", time, body.clone())]);

    // What was taken isn't sent back.
    let answer = send(&one, "", 100, &a);
    assert_eq!((got(&answer), answer["more"] == true, answer["resend"] == true), (vec![], false, false));
    let seen = cursor(&answer).to_string();

    // Older, or as old: the server's stays, and comes back although the device has seen it before.
    for (time, body) in [(99, &b), (100, &b), (1, &none), (100, &none), (-5, &b), (i64::MIN, &b)] {
        let answer = send(&two, &seen, time, body);
        assert_eq!((got(&answer), cursor(&answer)), (vec![("x", 100, &a)], &*seen));
    }
    // Newer, also when that is a deletion, which stays until something newer comes.
    let answer = send(&two, &seen, 101, &none);
    assert_eq!(got(&answer), []);
    assert_eq!(got(&one.sync(&seen, &[])), [("x", 101, &none)]);
    assert_eq!(got(&send(&one, cursor(&answer), 100, &a)), [("x", 101, &none)]);
    assert_eq!(got(&send(&one, cursor(&answer), 102, &b)), []);
    assert_eq!(got(&two.sync("", &[])), [("x", 102, &b)]);

    // The same id under another kind is something else.
    one.sync("", &[record("finished", "x", 1, a.clone())]);
    assert_eq!(got(&two.sync("", &[])).len(), 2);

    // Several times in one request: in order, and still the newest.
    let all = [(200, &a), (202, &b), (201, &a)].map(|(time, body)| record("shelf", "y", time, body.clone()));
    assert_eq!(got(&one.sync(cursor(&two.sync("", &[])), &all)), [("y", 202, &b)]);
}

/// Or a wrong clock would win for ever. The device is told what time it became.
#[test]
fn nothing_was_changed_in_the_future() {
    let site = Site::new();
    let (one, two) = (site.sign_up(ANN), site.sign_in(ANN, "two"));
    let before = now();
    for (n, ahead) in [now() + 5_000, now() + 1_000_000_000, i64::MAX].into_iter().enumerate() {
        let (id, body) = (n.to_string(), json!({ "n": n }));
        let answer = one.sync("", &[record("speed", &id, ahead, body.clone()), record("speed", "fine", now() - 1000, json!({}))]);
        let back = got(&answer);
        let (_, time, its) = *back.iter().find(|r| r.0 == id).unwrap();
        assert!(time >= before && time <= now() && *its == body, "{answer}");
        // So the next change wins, wherever it is made.
        std::thread::sleep(Duration::from_millis(5));
        let answer = two.sync("", &[record("speed", &id, now(), json!({ "later": true }))]);
        let all = two.sync("", &[]);
        assert_eq!(all["records"].as_array().unwrap().iter().find(|r| r["id"] == id).unwrap()["body"], json!({ "later": true }));
        // It was taken, so the only thing that came back about it is what was there before.
        assert!(got(&answer).iter().all(|r| r.0 != id || *r.2 == body));
    }
}

#[test]
fn more_than_a_page() {
    let site = Site::new();
    let (one, two) = (site.sign_up(ANN), site.sign_in(ANN, "two"));
    let all: Vec<_> = (0..2500).map(|n| record("session", &format!("{n:04}"), 1000 + n, json!({ "n": n }))).collect();
    let mut at = String::new();
    for part in all.chunks(500) {
        at = cursor(&one.sync(&at, part)).into();
    }

    // The second device is far behind and sends too: two that lose, one from the future, two that are fine.
    let sent = [
        record("session", "0007", 5, json!({ "mine": 1 })),
        record("session", "2400", 5, Value::Null),
        record("speed", "ahead", now() + 5_000, json!({ "mine": 2 })),
        record("speed", "fine", 77, json!({ "mine": 3 })),
        record("session", "0009", 9_999, json!({ "mine": 4 })),
    ];
    let first = two.sync("", &sent);
    assert_eq!(first["more"], true);
    let records = got(&first);
    // 0009 now comes after everything else, and is this device's own.
    let (page, kept) = records.split_at(1000);
    let expected: Vec<String> = (0..=1000).filter(|n| *n != 9).map(|n| format!("{n:04}")).collect();
    assert_eq!(page.iter().map(|r| r.0).collect::<Vec<_>>(), expected);
    assert_eq!(kept.iter().map(|r| r.0).collect::<Vec<_>>(), ["0007", "2400", "ahead"]);
    assert_eq!((kept[0].2, kept[1].2), (&json!({ "n": 7 }), &json!({ "n": 2400 })));
    assert!(kept[2].1 <= now());

    // While it reads on, something changes that it has had already.
    one.sync("", &[record("session", "0001", 50_000, Value::Null)]);
    let second = two.sync(cursor(&first), &[]);
    let third = two.sync(cursor(&second), &[]);
    assert_eq!((got(&second).len(), &second["more"], &third["more"]), (1000, &json!(true), &json!(false)));
    let mut have = BTreeMap::new();
    for answer in [&first, &second, &third] {
        for (id, _, body) in got(answer) {
            have.insert(id.to_string(), body.clone());
        }
    }
    assert_eq!(have.len(), 2502);
    assert_eq!((&have["0001"], &have["0009"], &have["2499"]), (&Value::Null, &json!({ "mine": 4 }), &json!({ "n": 2499 })));
    assert_eq!(got(&two.sync(cursor(&third), &[])), []);
}

/// Big records make smaller pages, or a few slow readers would fill the server's memory.
#[test]
fn big_pages_are_split() {
    let site = Site::new();
    let (one, two) = (site.sign_up(ANN), site.sign_in(ANN, "two"));
    let big = json!({ "text": "x".repeat(16_000) });
    for part in 0..3 {
        one.sync("", &(0..200).map(|n| record("bookmark", &format!("{part}-{n}"), 1, big.clone())).collect::<Vec<_>>());
    }
    let (mut at, mut count, mut more) = (String::new(), 0, true);
    while more {
        let answer = two.ask("POST", "/v1/sync", &exchange(&at, &[], false));
        assert!(answer.text.len() < 3 << 20, "{}", answer.text.len());
        let answer = answer.ok();
        assert!(!got(&answer).is_empty());
        count += got(&answer).len();
        (at, more) = (cursor(&answer).into(), answer["more"] == true);
    }
    assert_eq!(count, 600);
}

#[test]
fn a_wrong_clock() {
    let site = Site::new();
    let one = site.sign_up(ANN);
    let before = site.stored(ANN);
    let ask = |clock: i64| {
        let body = json!({ "clock": clock, "cursor": "", "records": [record("speed", "x", 1, json!({}))] });
        one.ask("POST", "/v1/sync", &body.to_string())
    };
    for clock in [now() - 11_000, now() + 11_000, 0, i64::MIN, i64::MAX] {
        let answer = ask(clock);
        answer.refused(409, "clock");
        assert!((answer.json()["time"].as_i64().unwrap() - now()).abs() < 5_000);
        assert_eq!(site.stored(ANN), before);
    }
    ask(now() - 8_000).ok();
    ask(now() + 8_000).ok();
}

/// A slow line doesn't make a clock wrong. The device can only say what time it was when it began.
#[test]
fn a_slow_upload_isnt_a_wrong_clock() {
    let site = Site::new();
    let one = site.sign_up(ANN);
    let body = json!({ "clock": now() - 9_000, "cursor": "", "records": [record("speed", "x", 1, json!({}))] });
    let begun = one.begin("/v1/sync", &body.to_string());
    std::thread::sleep(Duration::from_millis(1_500));
    begun.finish().ok();
}

/// It has a lot to send, and hears that it was signed out and not that the server is gone.
#[test]
fn a_refusal_in_the_middle_of_sending() {
    let site = Site::new();
    let one = site.sign_up(ANN);
    one.ask("POST", "/v1/signout", "").ok();
    let all: Vec<_> = (0..200).map(|n| record("copy", &n.to_string(), 1, json!({ "t": "x".repeat(16_000) }))).collect();
    let body = exchange("", &all, false);
    for _ in 0..5 {
        one.ask("POST", "/v1/sync", &body).refused(401, "signed-out");
    }
}

#[test]
fn a_full_account() {
    let site = Site::with(10_000, Some(IP));
    let one = site.sign_up(ANN);
    let used = || site.ask_db("SELECT used FROM person");
    let text = |n: usize| json!({ "t": "x".repeat(n) });
    let first = one.sync("", &[record("bookmark", "a", 1, text(4_000))]);
    let before = (site.stored(ANN), used());

    // One too many, and none of them is taken, nor is the change to what was there.
    let all = [
        record("bookmark", "a", 2, Value::Null),
        record("bookmark", "b", 1, text(3_000)),
        record("bookmark", "c", 1, text(3_000)),
        record("bookmark", "d", 1, text(3_600)),
    ];
    one.ask("POST", "/v1/sync", &exchange("", &all, false)).refused(507, "full");
    assert_eq!((site.stored(ANN), used()), before);
    // Reading and what still fits go on, and nothing was skipped.
    assert_eq!(cursor(&one.sync(cursor(&first), &[])), cursor(&first));
    one.sync("", &all[1..2]);
    one.ask("POST", "/v1/sync", &exchange("", &all[2..3], false)).refused(507, "full");
    // Deleting makes room.
    one.sync("", &[record("bookmark", "a", 3, Value::Null), all[2].clone()]);
    assert_eq!(used(), (8 + 3_000 + 200) * 2 + 200);

    // Records without any text count too, or there could be any number of them.
    let empty: Vec<_> = (0..20).map(|n| record("speed", &n.to_string(), 1, Value::Null)).collect();
    one.ask("POST", "/v1/sync", &exchange("", &empty, false)).refused(507, "full");
}

#[test]
fn the_space_used_is_counted_right() {
    let site = Site::new();
    let one = site.sign_up(ANN);
    let mut random = Random(7);
    for _ in 0..15 {
        let some: Vec<_> = (0..20)
            .map(|_| {
                let body = json!({ "t": "é".repeat(random.below(50)) });
                let body = if random.below(4) == 0 { Value::Null } else { body };
                record("speed", &random.below(12).to_string(), random.below(1000) as i64, body)
            })
            .collect();
        one.sync("", &some);
        counted_right(&site);
    }
}

fn counted_right(site: &Site) {
    let there = "SELECT sum(200 + coalesce(octet_length(body), 0))::bigint FROM record";
    assert_eq!(site.ask_db("SELECT used FROM person"), site.ask_db(there));
    assert_eq!(site.ask_db("SELECT seq FROM person"), site.ask_db("SELECT max(seq) FROM record"));
}

#[test]
fn what_isnt_a_record_is_refused() {
    let site = Site::new();
    let one = site.sign_up(ANN);
    let before = site.stored(ANN);
    let good = record("speed", "good", 1, json!({}));
    let fits = |n: usize| json!({ "t": "x".repeat(n - 8) });
    for bad in [
        record("secret", "x", 1, json!({})),
        record("", "x", 1, json!({})),
        record("speed", "", 1, json!({})),
        record("speed", &"x".repeat(201), 1, json!({})),
        record("speed", "1\u{0}", 1, json!({})),
        record("speed", "x", 1, fits(16 * 1024 + 1)),
        record("speed", "x", 1, json!([1])),
        record("speed", "x", 1, json!("text")),
        record("speed", "x", 1, json!(1)),
        record("speed", "x", 1, json!(true)),
    ] {
        // Neither is what came with it.
        one.ask("POST", "/v1/sync", &exchange("", &[good.clone(), bad], false)).refused(400, "bad-record");
    }
    // More than any device sends at once would keep everybody else waiting.
    let many: Vec<_> = (0..1001).map(|n| record("speed", &n.to_string(), 1, Value::Null)).collect();
    one.ask("POST", "/v1/sync", &exchange("", &many, false)).refused(400, "bad-record");

    let with = |records: &str| format!(r#"{{"clock":{},"cursor":"","records":{records}}}"#, now());
    let huge = with(&format!("[{}]", " ".repeat(4 << 20)));
    for bad in [
        "",
        "{}",
        "[]",
        &with("{}"),
        &with("[1]"),
        &with(r#"[{"kind":"speed","id":"x","changed_at":1.5,"body":{}}]"#),
        &with(r#"[{"kind":"speed","id":"x","changed_at":"1","body":{}}]"#),
        &with(r#"[{"kind":"speed","id":1,"changed_at":1,"body":{}}]"#),
        &with(r#"[{"kind":"speed","id":"x","changed_at":1,"body":{]}]"#),
        &huge,
    ] {
        one.ask("POST", "/v1/sync", bad).refused(400, "bad-request");
    }
    assert_eq!(site.stored(ANN), before);
    one.sync("", &[record("speed", &"x".repeat(200), 1, fits(16 * 1024))]);
    one.sync("", &many[..1000]);
}

/// The server hands on what it was given and never looks inside, also when saving everything.
#[test]
fn bodies_stay_as_they_came() {
    let site = Site::new();
    let (one, two) = (site.sign_up(ANN), site.sign_in(ANN, "two"));
    let deep = format!(r#"{{"a":{}{}}}"#, "[".repeat(5_000), "]".repeat(5_000));
    let bodies = [
        r#"{"b":1.0,"a":123456789012345678901234567890,"a":0.1000}"#,
        r#"{ "spaces" : [ 1 , 2 ] , "é" : "\u00e9\u0000" }"#,
        r#"{"big":1e999}"#,
        &deep,
    ];
    for (n, body) in bodies.iter().enumerate() {
        let sent =
            format!(r#"{{"clock":{},"cursor":"","records":[{{"kind":"copy","id":"{n}","changed_at":1,"body":{body}}}]}}"#, now());
        assert_eq!(one.ask("POST", "/v1/sync", &sent).status, 200);
    }
    let synced = two.ask("POST", "/v1/sync", &exchange("", &[], false));
    let export = two.ask("GET", "/v1/export", "");
    for body in bodies {
        assert!(synced.text.contains(body), "sync changed {:.60}", body);
        assert_eq!(export.status, 200);
        assert!(export.text.contains(body), "export changed {:.60}", body);
    }
}

#[test]
fn news_arrives_at_once() {
    let site = Site::new();
    let (one, two) = (site.sign_up(ANN), site.sign_in(ANN, "two"));
    let at = cursor(&one.sync("", &[record("speed", "x", 1, json!({}))])).to_string();
    // What is there already isn't waited for, and neither is being told to start over.
    let start = Instant::now();
    assert_eq!(ids(&two.wait("").ok()), ["x"]);
    assert_eq!(two.wait("unknown.5").ok()["resend"], true);
    assert!(start.elapsed() < Duration::from_secs(2));

    std::thread::scope(|s| {
        let waiting = s.spawn(|| (two.wait(&at).ok(), Instant::now()));
        std::thread::sleep(Duration::from_millis(300));
        assert!(!waiting.is_finished());
        let sent = Instant::now();
        let answer = one.sync(&at, &[record("speed", "y", 2, json!({ "n": 1 }))]);
        let (news, arrived) = waiting.join().unwrap();
        assert_eq!((got(&news), cursor(&news)), (vec![("y", 2, &json!({ "n": 1 }))], cursor(&answer)));
        assert!(arrived - sent < Duration::from_millis(500), "{:?}", arrived - sent);
    });
}

#[test]
fn waiting_comes_to_an_end() {
    let database = Database::new();
    let store = database.store(CAP);
    // Here the 50 seconds pass at once.
    let site = Site::start(database, store, Some(IP), true);
    let one = site.sign_up(ANN);
    let at = cursor(&one.sync("", &[record("speed", "x", 1, json!({}))])).to_string();
    let answer = one.wait(&at).ok();
    assert_eq!((got(&answer), cursor(&answer)), (vec![], &*at));
}

#[test]
fn a_new_epoch_makes_devices_start_over() {
    let site = Site::new();
    let one = site.sign_up(ANN);
    let at = cursor(&one.sync("", &[record("speed", "x", 1, json!({}))])).to_string();
    assert_eq!(one.sync(&at, &[])["resend"], false);
    // As `audo-server restored` does it.
    site.database.store(CAP).restored().unwrap();
    let answer = one.sync(&at, &[]);
    // Nothing else yet, as it may be older than what the device has.
    assert_eq!((&answer["resend"], &answer["more"], got(&answer)), (&json!(true), &json!(false), vec![]));
    let answer = one.sync(cursor(&answer), &[record("speed", "y", 1, json!({}))]);
    assert_eq!((&answer["resend"], ids(&answer)), (&json!(false), vec!["x"]));
    // Without it: a cursor from later than anything the server has.
    let epoch = cursor(&answer).split_once('.').unwrap().0;
    assert_eq!(one.sync(&format!("{epoch}.99"), &[])["resend"], true);
}

/// Every device of a person sends at the same moment, and some of it is about the same things.
#[test]
fn all_devices_at_once() {
    let site = Site::new();
    let first = site.sign_up(ANN);
    let phones: Vec<_> = (0..8).map(|n| site.sign_in(ANN, &n.to_string())).collect();
    std::thread::scope(|s| {
        for (n, phone) in phones.iter().enumerate() {
            s.spawn(move || {
                let mut at = String::new();
                for turn in 0..10 {
                    let own = record("session", &format!("{n} {turn}"), 1, json!({ "n": n }));
                    let shared = record("speed", &(turn % 3).to_string(), (turn * 10 + n) as i64, json!({ "n": n }));
                    at = cursor(&phone.sync(&at, &[own, shared])).to_string();
                }
            });
        }
    });
    counted_right(&site);
    let all = first.sync("", &[]);
    assert_eq!(ids(&all).len(), 8 * 10 + 3);
    // The newest one won, wherever it came in.
    let speeds = all["records"].as_array().unwrap().iter().filter(|r| r["kind"] == "speed");
    let mut newest: Vec<_> = speeds.map(|r| r["changed_at"].as_i64().unwrap()).collect();
    newest.sort();
    assert_eq!(newest, [77, 87, 97]);
}

/// As when the database is started again, or goes to sleep because nobody needed it.
#[test]
fn the_database_hangs_up() {
    let site = Site::new();
    let one = site.sign_up(ANN);
    for n in 0..5 {
        let sql = "SELECT count(pg_terminate_backend(pid, 5000)) FROM pg_stat_activity WHERE datname = current_database() AND pid <> pg_backend_pid()";
        assert!(site.ask_db(sql) > 0);
        one.sync("", &[record("speed", "x", n, json!({ "n": n }))]);
    }
}

pub struct Random(pub u64);

impl Random {
    pub fn below(&mut self, limit: usize) -> usize {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 33) as usize % limit
    }
}

/// Does what a device does: keeps records, sends what is new and takes what the server sends.
pub struct Device<'a> {
    pub phone: Phone<'a>,
    pub cursor: String,
    /// By kind and id: when it changed, what it is, and whether the server has yet to see it.
    pub records: BTreeMap<(String, String), (i64, Value, bool)>,
}

impl<'a> Device<'a> {
    pub fn new(phone: Phone<'a>) -> Device<'a> {
        Device { phone, cursor: String::new(), records: BTreeMap::new() }
    }

    pub fn change(&mut self, kind: &str, id: &str, at: i64, body: Value) {
        let entry = self.records.entry((kind.into(), id.into())).or_insert((i64::MIN, Value::Null, true));
        if at > entry.0 {
            *entry = (at, body, true);
        }
    }

    pub fn sync(&mut self) {
        loop {
            let unsent: Vec<_> = self.records.iter().filter(|r| r.1.2).take(500).collect();
            let unsent: Vec<_> = unsent.iter().map(|((kind, id), (at, body, _))| record(kind, id, *at, body.clone())).collect();
            let answer = self.phone.sync(&self.cursor, &unsent);
            self.records.values_mut().filter(|r| r.2).take(500).for_each(|r| r.2 = false);
            for r in answer["records"].as_array().unwrap() {
                let key = (r["kind"].as_str().unwrap().to_string(), r["id"].as_str().unwrap().to_string());
                let at = r["changed_at"].as_i64().unwrap();
                if self.records.get(&key).is_none_or(|mine| !mine.2 || at >= mine.0) {
                    self.records.insert(key, (at, r["body"].clone(), false));
                }
            }
            self.cursor = cursor(&answer).into();
            if answer["resend"] == true {
                self.records.values_mut().for_each(|r| r.2 = true);
                continue;
            }
            if answer["more"] != true && self.records.values().all(|r| !r.2) {
                return;
            }
        }
    }
}

/// Offline for as long as they like, back in any order, with clocks some seconds off.
#[test]
fn devices_end_up_the_same() {
    std::thread::scope(|s| {
        for seed in 0..8 {
            s.spawn(move || {
                let site = Site::new();
                let mut random = Random(seed);
                let first = site.sign_up(ANN);
                let others = [site.sign_in(ANN, "b"), site.sign_in(ANN, "c")];
                let mut devices: Vec<_> = [first].into_iter().chain(others).map(Device::new).collect();
                let off = [0, 6_000, -6_000];
                for step in 0..150 {
                    let which = random.below(3);
                    if random.below(5) == 0 {
                        devices[which].sync();
                    } else {
                        let body = if random.below(4) == 0 { Value::Null } else { json!({ "step": step }) };
                        // Some at the very same time.
                        let at = now() / 20 * 20 + off[which];
                        devices[which].change("speed", &random.below(10).to_string(), at, body);
                    }
                }
                for _ in 0..2 {
                    devices.iter_mut().for_each(Device::sync);
                }
                assert_eq!(devices[0].records, devices[1].records, "seed {seed}");
                assert_eq!(devices[0].records, devices[2].records, "seed {seed}");
            });
        }
    });
}
