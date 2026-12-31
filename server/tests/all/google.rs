//! Signing in with Google, with something on this computer that answers like Google.

use crate::site::*;
use audo_server::store::hash;
use serde_json::{Value, json};

const BACK: &str = "http%3A%2F%2F127.0.0.1%3A4711%2F";
const SECRET: &str = "the secret of the app";

pub fn claims(sub: &str, email: &str) -> Value {
    json!({ "aud": "our-id", "exp": now() / 1000 + 3600, "sub": sub, "email": email, "email_verified": true })
}

/// The state that Google is sent.
fn start(site: &Site) -> String {
    let answer = site.send("GET", &format!("/google/start?challenge={}&back={BACK}", hash(SECRET)), &[], "");
    assert_eq!(answer.status, 303, "{answer:?}");
    let (url, query) = answer.location.split_once('?').unwrap();
    assert_eq!(url, "http://127.0.0.1:1/auth");
    let back = format!("redirect_uri={}%2Fgoogle%2Fcallback", site.url.replace(':', "%3A").replace('/', "%2F"));
    for part in ["client_id=our-id", "response_type=code", "scope=openid%20email", &back] {
        assert!(query.split('&').any(|q| q == part), "{part} in {query}");
    }
    query.split('&').find_map(|q| q.strip_prefix("state=")).unwrap().into()
}

fn callback(site: &Site, state: &str, code: &str) -> Answer {
    site.send("GET", &format!("/google/callback?state={state}&code={code}"), &[], "")
}

fn finish(site: &Site, code: &str, secret: &str) -> Answer {
    site.post("/v1/google", json!({ "code": code, "secret": secret, "device": "browser" }))
}

/// The code that the browser brings the app.
fn code(site: &Site, google_code: &str) -> String {
    let answer = callback(site, &start(site), google_code);
    assert_eq!(answer.status, 303, "{answer:?}");
    answer.location.strip_prefix("http://127.0.0.1:4711/?code=").unwrap().into()
}

pub fn sign_in(site: &Site, google_code: &str) -> Answer {
    finish(site, &code(site, google_code), SECRET)
}

fn knows(site: &Site, code: &str, claims: Value) {
    site.claims.lock().unwrap().insert(code.into(), claims);
}

#[test]
fn the_same_address_is_the_same_account() {
    let site = Site::new();
    let ann = site.sign_up("ann@example.org");
    ann.sync("", &[record("bookmark", "1", 1, json!({}))]);
    knows(&site, "a", claims("1", "Ann@Example.org"));
    let google = site.phone(sign_in(&site, "a").ok());
    assert_eq!((&google.account, google.email.as_str()), (&ann.account, "ann@example.org"));
    assert_eq!(ids(&google.sync("", &[])), ["1"]);
    let form = site.forms.lock().unwrap()[0].clone();
    for part in ["code=a", "client_id=our-id", "client_secret=our+secret%26", "grant_type=authorization_code"] {
        assert!(form.replace("%20", "+").split('&').any(|f| f == part), "{part} in {form}");
    }

    // Google knows her by a number, so a new address there changes nothing here.
    knows(&site, "b", claims("1", "ann@new.example"));
    assert_eq!(site.phone(sign_in(&site, "b").ok()).account, ann.account);
    // Someone else's address is someone else.
    knows(&site, "c", claims("2", "bob@example.org"));
    let bob = site.phone(sign_in(&site, "c").ok());
    assert_ne!(bob.account, ann.account);
    assert_eq!(ids(&bob.sync("", &[])), [""; 0]);
    // He has no password, and none is right.
    for password in ["", "nobody", PASSWORD] {
        let body = json!({ "email": "bob@example.org", "password": password, "device": "" });
        site.post("/v1/signin", body).refused(403, "wrong-password");
    }
    // Choosing one later joins them the other way round, and signs out what was signed in.
    let again = site.sign_up("bob@example.org");
    assert_eq!(again.account, bob.account);
    bob.ask("GET", "/v1/devices", "").refused(401, "signed-out");
}

#[test]
fn what_google_doesnt_vouch_for_is_refused() {
    let site = Site::new();
    let ann = site.sign_up("ann@example.org");
    let before = site.stored("ann@example.org");
    let with = |name: &str, value: Value| {
        let mut claims = claims("666", "ann@example.org");
        claims[name] = value;
        claims
    };
    let bad = [
        with("email_verified", json!(false)),
        with("email_verified", Value::Null),
        with("email_verified", json!("false")),
        with("aud", json!("someone-else")),
        with("aud", Value::Null),
        with("exp", json!(now() / 1000 - 10)),
        with("exp", Value::Null),
        with("sub", json!("")),
        with("sub", Value::Null),
        with("email", json!("ann")),
        with("email", Value::Null),
        json!("not claims"),
    ];
    for (n, bad) in bad.into_iter().enumerate() {
        knows(&site, &n.to_string(), bad.clone());
        let answer = callback(&site, &start(&site), &n.to_string());
        assert_eq!((answer.status, answer.location.as_str()), (502, ""), "{bad}");
        answer.refused(502, "google");
    }
    callback(&site, &start(&site), "unknown-to-google").refused(502, "google");
    assert_eq!(site.stored("ann@example.org"), before);
    let users: i64 = site.open_db().query_row("SELECT count(*) FROM user", [], |r| r.get(0)).unwrap();
    assert_eq!(users, 1);
    ann.ask("GET", "/v1/devices", "").ok();
}

#[test]
fn every_step_works_once_and_only_for_who_began() {
    let site = Site::new();
    knows(&site, "a", claims("1", "ann@example.org"));

    // A state that was never given out, was used, or is old.
    callback(&site, "made-up", "a").refused(400, "bad-request");
    let state = start(&site);
    assert_eq!(callback(&site, &state, "a").status, 303);
    callback(&site, &state, "a").refused(400, "bad-request");
    let state = start(&site);
    let old = |purpose: &str, minutes: i64| {
        let sql = "UPDATE ticket SET expires_at = expires_at - ? WHERE purpose = ?";
        site.open_db().execute(sql, rusqlite::params![minutes * 60_000 + 1, purpose]).unwrap();
    };
    old("google-state", 10);
    callback(&site, &state, "a").refused(400, "bad-request");
    // They said no.
    let answer = site.send("GET", &format!("/google/callback?error=access_denied&state={}", start(&site)), &[], "");
    assert_eq!((answer.status, answer.location.as_str()), (303, "http://127.0.0.1:4711/?error=cancelled"));

    // Whoever sees the code has no use for it, and uses it up.
    for secret in ["", "another", &hash(SECRET)] {
        let code = code(&site, "a");
        finish(&site, &code, secret).refused(403, "wrong-code");
        finish(&site, &code, SECRET).refused(403, "wrong-code");
    }
    let brought = code(&site, "a");
    finish(&site, &brought, SECRET).ok();
    finish(&site, &brought, SECRET).refused(403, "wrong-code");
    let brought = code(&site, "a");
    old("google-code", 5);
    finish(&site, &brought, SECRET).refused(403, "wrong-code");
    // One kind of ticket isn't good for another.
    finish(&site, &start(&site), SECRET).refused(403, "wrong-code");
    callback(&site, &code(&site, "a"), "a").refused(400, "bad-request");

    // The account was deleted between the browser and the app.
    let brought = code(&site, "a");
    site.phone(sign_in(&site, "a").ok()).ask("DELETE", "/v1/account", "").ok();
    finish(&site, &brought, SECRET).refused(403, "wrong-code");
}

#[test]
fn only_back_to_the_app() {
    let site = Site::new();
    let challenge = hash(SECRET);
    for back in [
        "https%3A%2F%2Fevil.example%2F",
        "http%3A%2F%2F127.0.0.1%3A80%40evil.example%2F",
        "http%3A%2F%2F127.0.0.1.evil.example%3A1%2F",
        "http%3A%2F%2F127.0.0.1%3A1%2F%3Fa",
        "http%3A%2F%2F127.0.0.1%3A1%2F%0D%0AX-Evil%3A1%2F",
        "%2F%2Fevil.example%2F",
        "javascript%3Aalert(1)",
        "audo%3Asignin%2F%2Fevil",
        "",
    ] {
        let answer = site.send("GET", &format!("/google/start?challenge={challenge}&back={back}"), &[], "");
        answer.refused(400, "bad-request");
        assert_eq!(answer.location, "");
    }
    site.send("GET", &format!("/google/start?challenge=short&back={BACK}"), &[], "").refused(400, "bad-request");
    let answer = site.send("GET", &format!("/google/start?challenge={challenge}&back=audo%3Asignin"), &[], "");
    assert_eq!(answer.status, 303);
}
