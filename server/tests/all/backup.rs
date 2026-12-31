//! The database was lost, and an older copy of it takes its place.

use crate::site::*;
use crate::sync::Device;
use audo_server::store::Store;
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

const ANN: &str = "ann@example.org";

#[test]
fn a_copy_made_while_writing_is_completed_by_the_devices() {
    let site = Site::new();
    let (first, second) = (site.sign_up(ANN), site.sign_in(ANN, "tablet"));
    let bob = site.sign_up("bob@example.org");
    bob.sync("", &[record("bookmark", "1", 1, json!({ "by": "Bob" }))]);
    let mut phone = Device::new(first);
    let mut tablet = Device::new(second);
    let backup = Folder::new();
    let copied = AtomicBool::new(false);
    let mut written = 0;
    std::thread::scope(|s| {
        s.spawn(|| {
            until("some records", || site.stored(ANN).lines().count() > 20);
            copy(&site.folder.db(), &backup.db());
            copied.store(true, Relaxed);
        });
        // Goes on for a while after the copy was made.
        let mut after = 0;
        while after < 20 {
            phone.change("session", &written.to_string(), now(), json!({ "n": written }));
            phone.change("speed", "x", now(), json!({ "n": written }));
            phone.sync();
            if written == 5 {
                tablet.sync();
            }
            written += 1;
            after += copied.load(Relaxed) as i32;
            assert!(written < 110, "the copy took too long");
        }
    });
    let account = phone.phone.account.clone();
    let tokens = [&phone, &tablet, &Device::new(site.phone(json!({ "token": bob.token, "account": "", "email": "" })))]
        .map(|d| d.phone.token.clone());
    let everything = phone.records.clone();
    assert_eq!(everything.len(), written + 1);

    // The copy is whole, and older.
    let db = rusqlite::Connection::open(backup.db()).unwrap();
    assert_eq!(db.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0)).unwrap(), "ok");
    let count: i64 = db.query_row("SELECT count(*) FROM record", [], |r| r.get(0)).unwrap();
    assert!(count > 10 && (count as usize) < written + 1, "{count} of {written}");
    drop(db);
    drop(phone.phone);
    drop(tablet.phone);
    let (records, tablets, at) = (phone.records, tablet.records, [phone.cursor, tablet.cursor]);
    drop(site);

    let store = Store::open(&backup.db(), CAP).unwrap();
    store.restored().unwrap();
    let site = Site::start(backup, store, Some(IP), false);
    let again = |token: &str| site.phone(json!({ "token": token, "account": account, "email": ANN }));
    // The devices are still signed in. One of them has everything, and gives it back.
    let mut phone = Device { phone: again(&tokens[0]), cursor: at[0].clone(), records };
    phone.sync();
    assert_eq!(phone.records, everything);
    // The other one had only seen the beginning, and has old versions of some.
    assert!(tablets.len() < everything.len());
    let mut tablet = Device { phone: again(&tokens[1]), cursor: at[1].clone(), records: tablets };
    tablet.sync();
    assert_eq!(tablet.records, everything);
    let mut new = Device::new(site.sign_in(ANN, "new"));
    new.sync();
    assert_eq!(new.records, everything);
    let bobs = again(&tokens[2]).sync("", &[]);
    assert_eq!((ids(&bobs), &bobs["records"][0]["body"]), (vec!["1"], &json!({ "by": "Bob" })));
}
