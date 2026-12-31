//! Getting in: codes, passwords and devices. And that nobody learns who has an account.

use crate::site::*;
use serde_json::json;
use std::time::Duration;

const ANN: &str = "ann@example.org";

#[test]
fn an_account_from_start_to_end() {
    let site = Site::new();
    let info = site.send("GET", "/v1/info", &[], "").ok();
    assert_eq!((&info["audo"], &info["google"]), (&json!(1), &json!(true)));
    assert!((info["time"].as_i64().unwrap() - now()).abs() < 5_000);

    let first = site.sign_up(ANN);
    let second = json!({ "email": " Ann@Example.ORG ", "password": PASSWORD, "device": "tab\nlet" });
    let second = site.phone(site.post("/v1/signin", second).ok());
    assert_eq!((&first.account, first.email.as_str(), second.email.as_str()), (&second.account, ANN, ANN));
    assert_ne!(first.token, second.token);

    let all = first.ask("GET", "/v1/devices", "").ok();
    let names: Vec<_> = all.as_array().unwrap().iter().map(|d| (d["name"].as_str().unwrap(), d["this"] == true)).collect();
    assert!(names.contains(&("first", true)) && names.contains(&("tablet", false)), "{names:?}");

    // A token is only ever stored as a hash.
    assert!(!site.stored(ANN).contains(&first.token) && !site.stored(ANN).contains(PASSWORD));

    second.ask("POST", "/v1/signout", "").ok();
    second.ask("GET", "/v1/devices", "").refused(401, "signed-out");
    let third = site.sign_in(ANN, "third");
    first.ask("DELETE", &format!("/v1/devices/{}", third.id()), "").ok();
    third.ask("GET", "/v1/devices", "").refused(401, "signed-out");

    first.sync("", &[record("bookmark", "1", 1, json!({ "text": "hello" }))]);
    let export = first.ask("GET", "/v1/export", "").ok();
    assert_eq!((&export["email"], &export["records"][0]["body"]), (&json!(ANN), &json!({ "text": "hello" })));

    // Deleted means deleted: nothing about her is left, not even the address of an unused code.
    let number = site.number(ANN);
    site.code(ANN);
    first.ask("DELETE", "/v1/account", "").ok();
    first.ask("GET", "/v1/export", "").refused(401, "signed-out");
    site.post("/v1/signin", json!({ "email": ANN, "password": PASSWORD, "device": "" })).refused(403, "wrong-password");
    let db = site.open_db();
    for table in ["user WHERE id", "device WHERE user", "record WHERE user"] {
        let left: i64 = db.query_row(&format!("SELECT count(*) FROM {table} = ?"), [number], |r| r.get(0)).unwrap();
        assert_eq!(left, 0, "{table}");
    }
    let codes: i64 = db.query_row("SELECT count(*) FROM ticket WHERE key = ?", [ANN], |r| r.get(0)).unwrap();
    assert_eq!(codes, 0);

    // Whoever has the address next starts with nothing, under a new number and a new name.
    let next = site.sign_up(ANN);
    assert_eq!(ids(&next.sync("", &[])), [""; 0]);
    assert!(site.number(ANN) > number && next.account != first.account);
}

#[test]
fn codes() {
    let site = Site::new();
    let wrong = |email: &str, code: &str| site.password(email, code, PASSWORD).refused(403, "wrong-code");
    let differs = |code: &str| {
        let last = if code.ends_with('0') { "1" } else { "0" };
        format!("{}{last}", &code[..code.len() - 1])
    };
    let accounts = || site.open_db().query_row("SELECT count(*) FROM user", [], |r| r.get::<_, i64>(0)).unwrap();

    // Without a code, with an empty one, a wrong one and someone else's.
    wrong(ANN, "");
    wrong(ANN, "00000000");
    let (anns, bobs) = (site.code(ANN), site.code("bob@example.org"));
    assert_eq!(anns.chars().filter(char::is_ascii_digit).count(), 8);
    wrong(ANN, &bobs);
    wrong("bob@example.org", &anns);
    wrong(ANN, "");
    assert_eq!(accounts(), 0, "nobody has an account before showing that the address is theirs");

    // It works with other spacing, and once.
    site.password(ANN, &anns.replace(' ', "-"), PASSWORD).ok();
    wrong(ANN, &anns);

    // Only the newest works.
    let old = site.code(ANN);
    let new = site.code(ANN);
    if old != new {
        wrong(ANN, &old);
    }
    // Four mistakes are fine, five aren't.
    for _ in 0..3 {
        wrong(ANN, &differs(&new));
    }
    site.password(ANN, &new, PASSWORD).ok();
    let carol = "carol@example.org";
    let code = site.code(carol);
    for _ in 0..5 {
        wrong(carol, &differs(&code));
    }
    wrong(carol, &code);

    // Fifteen minutes later.
    let code = site.code(carol);
    site.open_db().execute("UPDATE ticket SET expires_at = expires_at - 15 * 60000 - 1 WHERE key = ?", [carol]).unwrap();
    wrong(carol, &code);

    // A code isn't lost to a password that is too short.
    let code = site.code("dave@example.org");
    for bad in ["", "1234567", &"x".repeat(201)] {
        site.password("dave@example.org", &code, bad).refused(400, "bad-password");
    }
    site.password("dave@example.org", &code, "12345678").ok();
    for bad in ["", "dave", "dave@example", "a@example.org\nBcc: b@example.org"] {
        site.post("/v1/code", json!({ "email": bad })).refused(400, "bad-email");
        site.password(bad, &code, PASSWORD).refused(400, "bad-email");
    }
}

#[test]
fn a_new_password_signs_everything_out() {
    let site = Site::new();
    let (first, second, bob) = (site.sign_up(ANN), site.sign_in(ANN, "second"), site.sign_up("bob@example.org"));
    first.sync("", &[record("bookmark", "1", 1, json!({}))]);
    let new = site.phone(site.password(ANN, &site.code(ANN), "another password").ok());
    for old in [&first, &second] {
        old.ask("GET", "/v1/devices", "").refused(401, "signed-out");
    }
    assert_eq!((ids(&new.sync("", &[])), &new.account), (vec!["1"], &first.account));
    assert_eq!(new.ask("GET", "/v1/devices", "").ok().as_array().unwrap().len(), 1);
    site.post("/v1/signin", json!({ "email": ANN, "password": PASSWORD, "device": "" })).refused(403, "wrong-password");
    site.post("/v1/signin", json!({ "email": ANN, "password": "another password", "device": "" })).ok();
    bob.ask("GET", "/v1/devices", "").ok();
}

/// Someone who knows the old password signs in at the very moment it is changed.
#[test]
fn an_old_password_doesnt_slip_through() {
    let site = Site::new();
    for round in 0..12 {
        let email = format!("person{round}@example.org");
        site.sign_up(&email);
        let code = site.code(&email);
        let old = json!({ "email": email, "password": PASSWORD, "device": "thief" });
        std::thread::scope(|s| {
            let change = s.spawn(|| site.password(&email, &code, "another password").ok());
            let thief = s.spawn(|| {
                std::thread::sleep(Duration::from_millis(round));
                site.post("/v1/signin", old.clone())
            });
            change.join().unwrap();
            let thief = thief.join().unwrap();
            if thief.status == 200 {
                // Then it was before the change, which signed it out.
                site.phone(thief.json()).ask("GET", "/v1/devices", "").refused(401, "signed-out");
            }
        });
    }
}

/// Whoever asks about an address gets the same answer whether it has an account or not.
#[test]
fn nobody_learns_who_has_an_account() {
    let site = Site::new();
    site.sign_up(ANN);
    // One with Google only, so without a password.
    site.claims.lock().unwrap().insert("g".into(), crate::google::claims("1", "greta@example.org"));
    crate::google::sign_in(&site, "g").ok();

    let shown = |answer: Answer| (answer.status, answer.text, answer.location);
    let sign_in = |email: &str| site.post("/v1/signin", json!({ "email": email, "password": "wrong password", "device": "" }));
    let code = |email: &str| site.post("/v1/code", json!({ "email": email }));
    let password = |email: &str| site.password(email, "12345678", PASSWORD);
    for request in [&sign_in as &dyn Fn(&str) -> Answer, &code, &password] {
        let nobodys = shown(request("nobody@example.org"));
        assert_eq!(shown(request(ANN)), nobodys);
        assert_eq!(shown(request("greta@example.org")), nobodys);
    }
    // The mail is the same as well.
    until("the mails", || site.mails.lock().unwrap().len() >= 4);
    let mails = site.mails.lock().unwrap().clone();
    let plain = |text: &str| text.chars().filter(|c| !c.is_ascii_digit()).collect::<String>();
    assert!(mails.iter().all(|m| plain(&m.1) == plain(&mails[0].1)));
}

#[test]
fn only_so_many_devices() {
    let site = Site::new();
    let first = site.sign_up(ANN);
    // Signing in 50 times over HTTP would take a while and run into the limits.
    let number = site.number(ANN);
    let db = site.open_db();
    for n in 0..50 {
        let sql = "INSERT INTO device (user, token, name, created_at, seen_at) VALUES (?, ?, 'x', 1, ?)";
        db.execute(sql, rusqlite::params![number, format!("t{n}"), now() - 1000 + n]).unwrap();
    }
    db.execute("UPDATE device SET seen_at = 1 WHERE name = 'first'", []).unwrap();
    let last = site.sign_in(ANN, "last");
    assert_eq!(last.ask("GET", "/v1/devices", "").ok().as_array().unwrap().len(), 50);
    first.ask("GET", "/v1/devices", "").refused(401, "signed-out");
}

#[test]
fn odd_requests() {
    let site = Site::new();
    for path in ["/v1/code", "/v1/password", "/v1/signin", "/v1/google"] {
        for body in ["", "{", "[]", "null", r#"{"email":1}"#, &"[".repeat(10_000)] {
            site.send("POST", path, &[], body).refused(400, "bad-request");
        }
        assert_eq!(site.send("GET", path, &[], "").status, 405);
        // Those who aren't signed in have nothing big to say, and may not fill the memory with it.
        let body = json!({ "email": ANN, "password": PASSWORD, "code": "1", "secret": "", "device": "x".repeat(100_000) });
        // It may hang up before all of it was sent.
        assert!(site.try_send("POST", path, &[], &body.to_string()).is_none_or(|a| a.status == 400));
    }
    assert_eq!(site.send("GET", "/", &[], "").status, 404);
}
