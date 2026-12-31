//! What is measured here would be off with other tests running at the same time.

#[allow(dead_code)]
#[path = "all/db.rs"]
mod db;
#[allow(dead_code)]
#[path = "all/site.rs"]
mod site;

use serde_json::json;
use site::*;
use std::io::Write;
use std::net::{Shutdown, TcpStream};
use std::sync::Mutex;
use std::time::{Duration, Instant};

static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// The most memory this program ever took, in megabytes.
fn most() -> usize {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = status.lines().find(|l| l.starts_with("VmHWM")).unwrap();
    line.split_whitespace().nth(1).unwrap().parse::<usize>().unwrap() / 1024
}

/// Checking a password takes 19 MB. Hanging up mustn't let the next one start while it goes on.
#[test]
fn hanging_up_doesnt_get_round_the_queue() {
    let _turn = ONE_AT_A_TIME.lock();
    let site = Site::new();
    site.sign_up("ann@example.org");
    let before = most();
    let hung_up: Vec<_> = (0..200)
        .map(|n| {
            let body = json!({ "email": format!("{n}@example.org"), "password": "x", "device": "" }).to_string();
            let mut stream = TcpStream::connect(site.url.strip_prefix("http://").unwrap()).unwrap();
            let head = format!("POST /v1/signin HTTP/1.1\r\nHost: test\r\n{IP}: 192.0.{}.{n}\r\n", 2 + n % 200);
            let rest = format!("Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len());
            stream.write_all((head + &rest).as_bytes()).unwrap();
            std::thread::sleep(Duration::from_millis(1));
            stream.shutdown(Shutdown::Both).unwrap();
            stream
        })
        .collect();
    drop(hung_up);
    std::thread::sleep(Duration::from_millis(300));
    site.sign_in("ann@example.org", "after all that");
    let more = most() - before;
    assert!(more < 100, "{more} MB more");
}

/// How long an answer takes doesn't show who has an account either.
#[test]
fn every_address_takes_as_long() {
    let _turn = ONE_AT_A_TIME.lock();
    let site = Site::new();
    site.sign_up("ann@example.org");
    // One without a password, as after signing in with Google.
    site.sign_up("greta@example.org");
    site.open_db().execute("UPDATE person SET password = NULL WHERE email LIKE 'greta%'", &[]).unwrap();
    let sign_in = |email: &str| site.post("/v1/signin", json!({ "email": email, "password": "wrong password", "device": "" }));
    let code = |email: &str| site.post("/v1/code", json!({ "email": email }));
    let password = |email: &str| site.password(email, "12345678", PASSWORD);

    // The fastest of some tries shows the work that is done and not what else the computer does.
    let fastest = |request: &dyn Fn(&str) -> Answer, tries: usize| {
        let mut best = [Duration::MAX; 3];
        for n in 0..tries {
            for (best, name) in best.iter_mut().zip(["ann", "greta", &format!("nobody{n}")]) {
                let start = Instant::now();
                request(&format!("{name}@example.org"));
                *best = start.elapsed().min(*best);
            }
        }
        best.map(|b| b.as_secs_f64() * 1000.0)
    };
    // Without a password to check it would be some fifty times faster.
    let times = fastest(&sign_in, 9);
    assert!(times.iter().all(|a| times.iter().all(|b| a / b < 2.0)), "{times:?}");
    for request in [&password as &dyn Fn(&str) -> Answer, &code] {
        let times = fastest(request, 3);
        assert!(times.iter().all(|a| times.iter().all(|b| a - b < 8.0)), "{times:?}");
    }
}
