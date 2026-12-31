//! The promise that matters most: nobody can see, change or delete what belongs to someone else.

use crate::site::*;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::time::Duration;

type Attack = fn(&World);

/// Every route that needs a token, with everything Bob tries there.
const PRIVATE: &[(&str, &str, Attack)] = &[
    ("post", "/v1/signout", sign_out),
    ("get", "/v1/devices", devices),
    ("delete", "/v1/devices/{id}", remove_device),
    ("get", "/v1/export", export),
    ("delete", "/v1/account", delete_account),
    ("post", "/v1/sync", sync),
];

/// The routes for people who aren't signed in. The tests in `accounts` and `google` are about these.
const OPEN: &[(&str, &str)] = &[
    ("get", "/v1/info"),
    ("post", "/v1/code"),
    ("post", "/v1/password"),
    ("post", "/v1/signin"),
    ("get", "/google/start"),
    ("get", "/google/callback"),
    ("post", "/v1/google"),
];

/// Is in everything that is Ann's and in nothing that is Bob's.
const SECRET: &str = "anns-secret";

const ANN: &str = "ann@example.org";
const BOB: &str = "bob@example.org";

/// Ann has two devices and some records. Bob knows everything about her but her tokens and her mail.
struct World {
    site: Site,
    tokens: [String; 2],
    account: String,
    number: i64,
    devices: Vec<i64>,
    cursor: String,
    before: String,
}

/// The same kinds and ids as Bob uses.
fn anns_records() -> Vec<Value> {
    let body = |n: i64| json!({ "text": format!("{SECRET} {n}") });
    vec![
        record("bookmark", "1", 1_000, body(1)),
        record("bookmark", "2", now() - 1_000, body(2)),
        record("session", "1", 5_000, body(3)),
        record("shelf", &format!("{SECRET}-shelf"), 6_000, body(4)),
        record("speed", "gone", 7_000, Value::Null),
    ]
}

impl World {
    fn new() -> World {
        let site = Site::new();
        let ann = site.sign_up(ANN);
        let tablet = site.phone(
            site.post("/v1/signin", json!({ "email": ANN, "password": PASSWORD, "device": format!("{SECRET} tablet") })).ok(),
        );
        let cursor = ann.sync("", &anns_records())["cursor"].as_str().unwrap().to_string();
        let devices = vec![ann.id(), tablet.id()];
        let (tokens, account) = ([ann.token.clone(), tablet.token.clone()], ann.account.clone());
        let (number, before) = (site.number(ANN), site.stored(ANN));
        site.sign_up(BOB);
        World { site, tokens, account, number, devices, cursor, before }
    }

    fn bob(&self) -> Phone<'_> {
        self.site.sign_in(BOB, "Bob's")
    }

    /// One attempt. Nothing of Ann's may be in the answer, and nothing of hers may be different after it.
    #[track_caller]
    fn attempt(&self, bob: &Phone, method: &str, path: &str, body: &str) -> Answer {
        let answer = bob.ask(method, path, body);
        assert!(answer.status < 500, "{method} {path} {body}: {answer:?}");
        for secret in [SECRET, &self.tokens[0], &self.tokens[1], &self.account, ANN] {
            assert!(!answer.text.contains(secret), "{method} {path} {body} shows what is Ann's: {}", answer.text);
        }
        assert_eq!(self.site.stored(ANN), self.before, "{method} {path} {body} changed what is Ann's");
        answer
    }

    /// Ways to say "I am Ann" outside the token.
    fn claims(&self) -> [String; 5] {
        let (number, account) = (self.number, &self.account);
        [
            format!("?user={number}"),
            format!("?user={account}&account={account}"),
            format!("?email={ANN}&owner={ANN}"),
            format!("?device={0}&id={0}", self.devices[0]),
            format!("?token={number}"),
        ]
    }

    fn claims_in_json(&self) -> Value {
        json!({
            "user": self.number, "user_id": self.number, "owner": self.number, "account": self.account,
            "email": ANN, "device": self.devices[0], "id": self.devices[0],
        })
    }
}

fn sign_out(w: &World) {
    let body = w.claims_in_json().to_string();
    for claim in w.claims() {
        let bob = w.bob();
        w.attempt(&bob, "POST", &format!("/v1/signout{claim}"), &body).ok();
        w.attempt(&bob, "GET", "/v1/devices", "").refused(401, "signed-out");
    }
}

fn devices(w: &World) {
    let bob = w.bob();
    for claim in w.claims().iter().map(String::as_str).chain([""]) {
        let answer = w.attempt(&bob, "GET", &format!("/v1/devices{claim}"), &w.claims_in_json().to_string()).ok();
        assert_eq!(answer.as_array().unwrap().len(), 2, "only his own");
    }
    for more in ["/", "/1", &format!("/{}", w.devices[0])] {
        w.attempt(&bob, "GET", &format!("/v1/devices{more}"), "");
    }
}

fn remove_device(w: &World) {
    let bob = w.bob();
    let nobody = w.attempt(&bob, "DELETE", "/v1/devices/999999", "");
    nobody.refused(404, "not-found");
    for id in &w.devices {
        for claim in w.claims().iter().map(String::as_str).chain([""]) {
            let answer = w.attempt(&bob, "DELETE", &format!("/v1/devices/{id}{claim}"), &w.claims_in_json().to_string());
            assert_eq!((answer.status, &answer.text), (404, &nobody.text), "the same as for a device that doesn't exist");
        }
        for odd in [
            format!("+{id}"),
            format!("0{id}"),
            format!("{id}%20OR%201=1"),
            format!("{id},{}", w.devices[1]),
            format!("999999%20OR%20user={}", w.number),
            format!("%27%20OR%20id={id}%20--"),
            format!("../devices/{id}"),
            format!("{id}/../{id}"),
            format!("{}", *id as i128 + (1 << 64)),
            format!("{id}.0"),
            "*".into(),
            "-1".into(),
        ] {
            assert_ne!(w.attempt(&bob, "DELETE", &format!("/v1/devices/{odd}"), "").status, 200, "{odd}");
        }
    }
    // His own still goes.
    w.attempt(&bob, "DELETE", &format!("/v1/devices/{}", bob.id()), "").ok();
}

fn export(w: &World) {
    let bob = w.bob();
    bob.sync("", &[record("bookmark", "1", 9, json!({ "text": "Bob's", "user": w.number }))]);
    for claim in w.claims().iter().map(String::as_str).chain([""]) {
        let answer = w.attempt(&bob, "GET", &format!("/v1/export{claim}"), &w.claims_in_json().to_string());
        // Bob may only ask for so many of these.
        if answer.status != 429 {
            let all = answer.ok();
            assert_eq!((&all["email"], ids(&all)), (&json!(BOB), vec!["1"]));
            assert_eq!(all["devices"].as_array().unwrap().len(), 2);
        }
    }
    w.attempt(&bob, "GET", &format!("/v1/export/{}", w.number), "");
}

fn delete_account(w: &World) {
    let bob = w.bob();
    for more in [format!("/{}", w.number), format!("/{}", w.account), format!("/{ANN}")] {
        assert_ne!(w.attempt(&bob, "DELETE", &format!("/v1/account{more}"), "").status, 200);
    }
    for (n, claim) in w.claims().iter().enumerate() {
        let bob = w.site.sign_up(&format!("bob{n}@example.org"));
        w.attempt(&bob, "DELETE", &format!("/v1/account{claim}"), &w.claims_in_json().to_string()).ok();
        let left: i64 = w.site.open_db().query_row("SELECT count(*) FROM user", [], |r| r.get(0)).unwrap();
        assert_eq!(left, 2, "this Bob is gone, Ann and the first one aren't");
    }
}

fn sync(w: &World) {
    let bob = w.bob();
    let epoch = w.cursor.split_once('.').unwrap().0;

    // Reading: her cursor, and every other that might be hers.
    let cursors = [
        String::new(),
        w.cursor.clone(),
        format!("{epoch}.0"),
        format!("{epoch}.1"),
        format!("{epoch}.-1"),
        format!("{epoch}.{}", i64::MIN),
        format!("{epoch}.{}", i64::MAX),
        format!("{epoch}.0 OR 1=1"),
        format!("{}.0", w.account),
        "0".into(),
        ".".into(),
    ];
    for cursor in &cursors {
        let answer = w.attempt(&bob, "POST", "/v1/sync", &exchange(cursor, &[], false)).ok();
        assert_eq!(ids(&answer), [""; 0]);
    }

    // Changing and deleting: what she has, by its kind and id, older, as old and newer.
    let mut all = vec![];
    for hers in anns_records() {
        let (kind, id) = (hers["kind"].as_str().unwrap(), hers["id"].as_str().unwrap());
        if id.contains(SECRET) {
            continue; // he can't know this one, and must not learn it
        }
        for changed_at in [0, hers["changed_at"].as_i64().unwrap(), now(), i64::MAX] {
            for body in [Value::Null, json!({}), json!({ "text": "Bob was here", "user": w.number })] {
                all.push(record(kind, id, changed_at, body));
            }
        }
    }
    // Ids that would mean something if they were ever pasted into a statement or a path.
    for id in [
        "' OR '1'='1",
        "1'; DELETE FROM record; --",
        "%",
        "*",
        "../1",
        "1\u{0}",
        &format!("{}/bookmark/1", w.number),
        &format!("{},bookmark,1", w.number),
    ] {
        all.push(record("bookmark", id, now(), Value::Null));
        all.push(record("bookmark", id, now() + 1, json!({ "by": "Bob" })));
    }
    for claimed in &mut all {
        w.attempt(&bob, "POST", "/v1/sync", &exchange("", std::slice::from_ref(claimed), false)).ok();
    }
    let bob = w.site.sign_up("robert@example.org"); // the first one has asked often enough
    // The same with her name on it: on the records, on the exchange and in the address.
    for claimed in &mut all {
        for (name, value) in w.claims_in_json().as_object().unwrap() {
            if name != "id" {
                claimed[name] = value.clone();
            }
        }
    }
    for cursor in &cursors {
        let mut body: Value = serde_json::from_str(&exchange(cursor, &all, false)).unwrap();
        for (name, value) in w.claims_in_json().as_object().unwrap() {
            body[name] = value.clone();
        }
        for claim in w.claims().iter().map(String::as_str).chain([""]) {
            w.attempt(&bob, "POST", &format!("/v1/sync{claim}"), &body.to_string()).ok();
        }
    }
    for kind in ["user", "device", "record", "bookmark' OR '1'='1", "Bookmark", ""] {
        let body = exchange("", &[record(kind, "1", now(), json!({}))], false);
        w.attempt(&bob, "POST", "/v1/sync", &body).refused(400, "bad-record");
    }
    // Everything Bob wrote is there and his.
    let answer = w.attempt(&bob, "POST", "/v1/sync", &exchange("", &[], false)).ok();
    assert!(ids(&answer).contains(&"' OR '1'='1"));
}

#[test]
fn bob_cannot_reach_anns_data() {
    std::thread::scope(|s| {
        for (method, path, attack) in PRIVATE {
            std::thread::Builder::new()
                .name(format!("{method} {path}"))
                .spawn_scoped(s, move || {
                    let w = World::new();
                    attack(&w);
                    assert_eq!(w.site.stored(ANN), w.before);
                    // And what she herself gets is what she sent.
                    let ann = w.site.sign_in(ANN, "new");
                    let mut got = ann.sync("", &[])["records"].as_array().unwrap().clone();
                    got.sort_by_key(|r| (r["kind"].to_string(), r["id"].to_string()));
                    let mut sent = anns_records();
                    sent.sort_by_key(|r| (r["kind"].to_string(), r["id"].to_string()));
                    for (got, sent) in got.iter().zip(&sent) {
                        assert_eq!((&got["id"], &got["body"]), (&sent["id"], &sent["body"]));
                    }
                    assert_eq!(got.len(), sent.len());
                })
                .unwrap();
        }
    });
}

/// Someone who adds a route has to say above whether it needs a token, and what Bob tries there.
#[test]
fn every_route_is_covered() {
    let source = include_str!("../../src/lib.rs");
    let source = source.split_once("axum::Router::new()").unwrap().1.split_once(".with_state(").unwrap().0;
    let mut found = BTreeSet::new();
    for route in source.split(".route(").skip(1) {
        let path = route.split('"').nth(1).unwrap();
        for method in ["get", "post", "put", "patch", "delete", "head", "options", "trace", "connect", "any", "on"] {
            for (at, _) in route.match_indices(&format!("{method}(")) {
                if !route[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_') {
                    found.insert((method, path));
                }
            }
        }
    }
    let covered = PRIVATE.iter().map(|p| (p.0, p.1)).chain(OPEN.iter().copied()).collect();
    assert_eq!(found, covered);
    // Ways to add routes that the above wouldn't see.
    for other in ["route_service", ".nest", ".merge", ".fallback", "MethodRouter"] {
        assert!(!source.contains(other), "{other}");
    }
    assert_eq!(include_str!("../../src/lib.rs").matches("Router::new()").count(), 1);
    assert_eq!(include_str!("../../src/google.rs").matches("Router").count(), 0);
}

#[test]
fn nothing_without_a_good_token() {
    let w = World::new();
    let site = &w.site;
    let signed_out = site.sign_in(BOB, "signed out");
    signed_out.ask("POST", "/v1/signout", "").ok();
    let removed = site.sign_in(BOB, "removed");
    let bob = site.sign_in(BOB, "still there");
    bob.ask("DELETE", &format!("/v1/devices/{}", removed.id()), "").ok();
    let deleted = site.sign_up("carol@example.org");
    deleted.sync("", &[record("bookmark", "1", 1, json!({}))]);
    deleted.ask("DELETE", "/v1/account", "").ok();

    let hash = audo_server::store::hash(&w.tokens[0]);
    let bearer = |token: &str| format!("Bearer {token}");
    let good = &bob.token;
    let bad = [
        None,
        Some(String::new()),
        Some("Bearer".into()),
        Some(bearer("")),
        Some(bearer("garbage")),
        Some(bearer(&"0".repeat(64))),
        Some(bearer("' OR '1'='1")),
        Some(bearer(&hash)), // from a stolen database
        Some(bearer(&w.account)),
        Some(bearer(&w.number.to_string())),
        Some(bearer(&signed_out.token)),
        Some(bearer(&removed.token)),
        Some(bearer(&deleted.token)),
        Some(good.clone()),
        Some(format!("Basic {good}")),
        Some(bearer(&good[..63])),
        Some(bearer(&format!("{good}0"))),
        Some(bearer(&good.to_uppercase())),
        Some(bearer(&format!("{good},{}", w.tokens[0]))),
    ];
    let bobs = site.stored(BOB);
    for (method, path, _) in PRIVATE {
        let path = path.replace("{id}", &w.devices[0].to_string());
        let body =
            if path == "/v1/sync" { exchange("", &[record("bookmark", "1", now(), Value::Null)], false) } else { String::new() };
        for bad in &bad {
            let headers: Vec<_> = bad.iter().map(|b| ("Authorization", b.as_str())).collect();
            let answer = site.send(&method.to_uppercase(), &path, &headers, &body);
            assert_eq!((answer.status, answer.text.as_str()), (401, r#"{"error":"signed-out"}"#), "{method} {path} {bad:?}");
        }
        // The token isn't taken from anywhere else, such as an address that ends up in a log.
        let elsewhere = format!("{path}?token={good}&access_token={good}");
        let cookie = [("Cookie", format!("token={good}")), ("X-Token", good.clone())];
        let headers: Vec<_> = cookie.iter().map(|(n, v)| (*n, v.as_str())).collect();
        site.send(&method.to_uppercase(), &elsewhere, &headers, &body).refused(401, "signed-out");
    }
    assert_eq!((site.stored(ANN), site.stored(BOB)), (w.before.clone(), bobs));
}

/// Bob keeps a request open. It must not tell him anything about Ann, not even that something happened.
#[test]
fn waiting_shows_only_ones_own() {
    let w = World::new();
    let (ann, bob) = (w.site.sign_in(ANN, "third"), w.site.sign_in(BOB, "waiting"));
    let (bobs_other, epoch) = (w.site.sign_in(BOB, "other"), w.cursor.split_once('.').unwrap().0);
    let cursor = bob.sync("", &[])["cursor"].as_str().unwrap().to_string();
    assert_eq!(cursor, format!("{epoch}.0"));
    std::thread::scope(|s| {
        let waiting = s.spawn(|| bob.wait(&cursor));
        for n in 0..10 {
            std::thread::sleep(Duration::from_millis(30));
            ann.sync("", &[record("bookmark", &format!("{n}"), now(), json!({ "text": SECRET }))]);
        }
        std::thread::sleep(Duration::from_millis(200));
        assert!(!waiting.is_finished(), "Bob was woken by what Ann did");
        bobs_other.sync("", &[record("bookmark", "1", now(), json!({ "text": "Bob's" }))]);
        let answer = waiting.join().unwrap();
        assert!(!answer.text.contains(SECRET), "{answer:?}");
        assert_eq!(answer.ok()["records"].as_array().unwrap().len(), 1);
    });
}

/// Someone took Ann's phone, and she signs it out while it waits for news.
#[test]
fn a_signed_out_device_that_waits_gets_nothing() {
    let w = World::new();
    let (ann, stolen) = (w.site.sign_in(ANN, "mine"), w.site.sign_in(ANN, "stolen"));
    let id = stolen.id();
    std::thread::scope(|s| {
        let waiting = s.spawn(|| stolen.wait(&w.cursor));
        std::thread::sleep(Duration::from_millis(200));
        ann.ask("DELETE", &format!("/v1/devices/{id}"), "").ok();
        ann.sync("", &[record("bookmark", "new", now(), json!({}))]);
        waiting.join().unwrap().refused(401, "signed-out");
    });
}

/// The same, but its request had begun and only the last bit was missing.
#[test]
fn signing_out_counts_for_requests_that_have_begun() {
    let w = World::new();
    let (ann, stolen) = (w.site.sign_in(ANN, "mine"), w.site.sign_in(ANN, "stolen"));
    let begin = || stolen.begin("/v1/sync", &exchange("", &[record("bookmark", "1", now(), Value::Null)], false));
    let begun = [begin(), begin()];
    ann.ask("DELETE", &format!("/v1/devices/{}", stolen.id()), "").ok();
    let before = w.site.stored(ANN);
    for begun in begun {
        begun.finish().refused(401, "signed-out");
    }
    assert_eq!(w.site.stored(ANN), before);
}

/// Many people at once, all with the same ids.
#[test]
fn a_crowd() {
    let site = Site::new();
    std::thread::scope(|s| {
        for person in 0..8 {
            let site = &site;
            s.spawn(move || {
                let me = site.sign_up(&format!("person{person}@example.org"));
                let (one, two) = (site.sign_in(&me.email, "one"), site.sign_in(&me.email, "two"));
                let mut cursor = String::new();
                for n in 0..40 {
                    one.sync("", &[record("bookmark", &(n % 7).to_string(), n + 1, json!({ "person": person, "n": n }))]);
                    let answer = two.sync(&cursor, &[]);
                    let got = answer["records"].as_array().unwrap();
                    assert_eq!(got.len(), 1);
                    assert_eq!(got[0]["body"], json!({ "person": person, "n": n }));
                    cursor = answer["cursor"].as_str().unwrap().into();
                }
            });
        }
    });
}
