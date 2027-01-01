//! Several devices of one person, and a real server on this computer.

#[path = "common/cloud.rs"]
mod cloud;
mod common;
use audo_core::{Account, Accuracy, Book, Library, Problem, SignedIn};
use cloud::{Cloud, cloud};
use common::{Folder, Make};
use std::time::Duration;

const DAY: i64 = 86_400_000;

impl Cloud {
    fn sign_up(&self, email: &str) -> SignedIn {
        let before = self.mails.lock().unwrap().len();
        self.server.send_code(email).unwrap();
        let code = loop {
            if let Some(mail) = self.mails.lock().unwrap().get(before) {
                break mail.lines().next().unwrap().trim_start_matches("Your code is ").to_string();
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        self.server.set_password(email, &code, "correct horse", "a device").unwrap()
    }

    fn join(&self, lib: &Library, who: &SignedIn) -> Account {
        lib.signed_in(who).unwrap();
        lib.account(self.server.clone(), who.token.clone()).unwrap()
    }

    fn sign_in(&self, lib: &Library, email: &str) -> Account {
        self.join(lib, &self.server.sign_in(email, "correct horse", "another device").unwrap())
    }
}

fn library(dir: &Folder, books: &str) -> Library {
    let mut lib = Library::open(&dir.path(&format!("{books}.db"))).unwrap();
    lib.add_folder(&dir.0.join(books)).unwrap();
    lib.rescan().unwrap();
    lib
}

fn only_book(lib: &Library) -> Book {
    let entries = lib.entries().unwrap();
    assert_eq!(entries.len(), 1, "{entries:#?}");
    lib.book(&entries[0].audio_id).unwrap()
}

/// The same book on two devices, as M4B and as MP3.
fn two_devices() -> (Folder, Library, Library) {
    let dir = Folder::new();
    let tags = [("title", "Dune"), ("artist", "Frank Herbert"), ("composer", "Simon Vance")];
    let chapters = [(0.0, "One"), (60.0, "Two"), (150.0, "Three")];
    for (name, seconds, codec) in [("phone/a.m4b", 240.0, "aac"), ("desk/b/b.mp3", 240.5, "libmp3lame")] {
        Make { seconds, tags: &tags, chapters: &chapters, args: &["-c:a", codec, "-b:a", "32k"], ..Default::default() }
            .to(&dir.path(name));
    }
    let (phone, desk) = (library(&dir, "phone"), library(&dir, "desk"));
    (dir, phone, desk)
}

/// These tests ask far more often than an app does.
fn patiently<T>(ask: impl Fn() -> Result<T, Problem>) -> T {
    loop {
        match ask() {
            Err(Problem::TooOften) => std::thread::sleep(Duration::from_millis(500)),
            other => return other.unwrap(),
        }
    }
}

fn listen(lib: &Library, book: &Book, from: u64, to: u64) {
    let l = lib.start_listening(book, from).unwrap();
    lib.stop_listening(l, book, to).unwrap();
}

/// All records of a device, as text.
fn records(dir: &Folder, name: &str) -> Vec<String> {
    let db = rusqlite::Connection::open(dir.0.join(format!("{name}.db"))).unwrap();
    let mut q = db
        .prepare("SELECT kind || ' ' || id || ' ' || changed_at || ' ' || ifnull(body, 'deleted') FROM record ORDER BY 1")
        .unwrap();
    q.query_map([], |r| r.get(0)).unwrap().map(|r| r.unwrap()).collect()
}

fn same(a: &[String], b: &[String]) {
    let only = |a: &[String], b: &[String]| a.iter().filter(|r| !b.contains(r)).cloned().collect::<Vec<_>>();
    assert_eq!((only(a, b), only(b, a)), (vec![], vec![]));
}

#[test]
fn everything_arrives_on_the_other_device() {
    let (dir, phone, desk) = two_devices();
    let cloud = cloud(&dir.path("server.db"), "127.0.0.1:0", false);
    let (m4b, mp3) = (only_book(&phone), only_book(&desk));

    // Listened to before there was an account.
    listen(&phone, &m4b, 0, 80_000);
    phone.add_bookmark(&m4b, 70_000, "good bit").unwrap();
    phone.set_speed(&m4b.audio_id, 1.3).unwrap();
    let shelf = phone.add_shelf("Desert").unwrap();
    phone.put_on_shelf(&m4b.audio_id, &shelf, true).unwrap();
    phone.set_details(&m4b.audio_id, "Dune, Book One", "").unwrap();
    let phone_account = cloud.join(&phone, &cloud.sign_up("ann@example.org"));
    phone.sync(&phone_account).unwrap();

    // The other device has another copy. It recognises the book without asking.
    let desk_account = cloud.sign_in(&desk, " Ann@example.org");
    assert!(desk.sync(&desk_account).unwrap());
    let place = desk.resume(&mp3).unwrap().unwrap();
    assert_eq!((place.accuracy, place.playing), (Accuracy::Chapter, false));
    assert!(place.place_ms.abs_diff(80_000) < 500, "{place:?}");
    assert_eq!(only_book(&desk).audio_id, mp3.audio_id);
    assert_eq!(desk.speed(&mp3.audio_id).unwrap(), 1.3);
    let shown = desk.entries().unwrap().remove(0);
    assert_eq!((shown.title.as_str(), shown.author.as_deref()), ("Dune, Book One", Some("Frank Herbert")));
    assert_eq!(desk.book(&mp3.audio_id).unwrap().title, "Dune, Book One");
    assert_eq!(desk.shelves_of(&mp3.audio_id).unwrap(), [shelf]);
    let bookmark = desk.bookmarks(&mp3).unwrap().remove(0);
    assert_eq!(bookmark.note, "good bit");
    assert!(!desk.sync(&desk_account).unwrap(), "nothing is new any more");

    // Both change the same note while apart: the later one wins. A deleted bookmark stays deleted.
    phone.set_note(&bookmark, "first").unwrap();
    std::thread::sleep(Duration::from_millis(5));
    desk.set_note(&bookmark, "second").unwrap();
    desk.sync(&desk_account).unwrap();
    phone.sync(&phone_account).unwrap();
    assert_eq!(phone.bookmarks(&m4b).unwrap()[0].note, "second");
    phone.delete_bookmark(&bookmark.id).unwrap();
    phone.sync(&phone_account).unwrap();
    desk.sync(&desk_account).unwrap();
    assert!(desk.bookmarks(&mp3).unwrap().is_empty());

    // Undoing the join counts everywhere, and isn't undone by the app's own opinion.
    desk.separate(&mp3.audio_id).unwrap();
    desk.sync(&desk_account).unwrap();
    phone.sync(&phone_account).unwrap();
    assert_eq!(phone.copies_of(&m4b.audio_id).unwrap(), std::slice::from_ref(&m4b.audio_id));
    assert_eq!(desk.resume(&mp3).unwrap(), None);
    drop(library(&dir, "desk"));
    desk.sync(&desk_account).unwrap();
    assert_eq!(records(&dir, "phone").len(), records(&dir, "desk").len());

    // Signed out from the other device.
    let other = desk_account.devices().unwrap().into_iter().find(|d| !d.this).unwrap();
    desk_account.remove_device(other.id).unwrap();
    assert_eq!(phone.sync(&phone_account), Err(Problem::SignedOut));
    assert!(phone.resume(&m4b).unwrap().is_some(), "the history stays");
}

#[test]
fn carrying_on_where_the_other_one_is_playing() {
    let (dir, phone, desk) = two_devices();
    let cloud = cloud(&dir.path("server.db"), "127.0.0.1:0", false);
    let (m4b, mp3) = (only_book(&phone), only_book(&desk));
    let phone_account = cloud.join(&phone, &cloud.sign_up("ann@example.org"));
    let desk_account = cloud.sign_in(&desk, "ann@example.org");
    phone.set_speed(&m4b.audio_id, 2.0).unwrap();
    let mut on_phone = phone.start_listening(&m4b, 100_000).unwrap();
    phone.keep_listening(&mut on_phone, &m4b, 100_000).unwrap();
    phone.sync(&phone_account).unwrap();

    // It plays on, but hasn't said so yet.
    std::thread::sleep(Duration::from_millis(1500));
    desk.sync(&desk_account).unwrap();
    let place = desk.resume(&mp3).unwrap().unwrap();
    assert!(place.playing);
    assert!((102_500..105_000).contains(&place.position_ms), "{place:?}");

    // The phone hears of it while its request is open, not at its next turn.
    std::thread::scope(|s| {
        let waiting = s.spawn(|| {
            let phone = Library::open(&dir.0.join("phone.db")).unwrap();
            let start = std::time::Instant::now();
            while phone.newer(&m4b, 0).unwrap().is_none() {
                phone.listen(&phone_account).unwrap();
            }
            start.elapsed()
        });
        std::thread::sleep(Duration::from_millis(300));
        desk.start_listening(&mp3, place.position_ms).unwrap();
        desk.sync(&desk_account).unwrap();
        let took = waiting.join().unwrap();
        assert!(took < Duration::from_secs(2), "{took:?}");
    });
    let there = phone.newer(&m4b, 0).unwrap().unwrap();
    assert!(there.playing && there.started_at > phone.sessions(&m4b.audio_id).unwrap().last().unwrap().started_at);

    // Once it stops, the place is where it stopped.
    phone.stop_listening(on_phone, &m4b, 104_000).unwrap();
    phone.sync(&phone_account).unwrap();
    assert!(phone.sessions(&m4b.audio_id).unwrap().iter().any(|s| s.speed == 0.0));
}

#[test]
fn wrong_clocks_are_put_right() {
    let (dir, phone, desk) = two_devices();
    let cloud = cloud(&dir.path("server.db"), "127.0.0.1:0", false);
    let (m4b, mp3) = (only_book(&phone), only_book(&desk));
    // As if the clock of the desk was two days slow, and that of the phone a day fast.
    desk.set_setting("clock_offset", Some(&(-2 * DAY).to_string())).unwrap();
    phone.set_setting("clock_offset", Some(&DAY.to_string())).unwrap();
    listen(&phone, &m4b, 0, 30_000);
    std::thread::sleep(Duration::from_millis(1500));
    let mut later = desk.start_listening(&mp3, 90_000).unwrap();
    desk.keep_listening(&mut later, &mp3, 100_000).unwrap();
    let phone_account = cloud.join(&phone, &cloud.sign_up("ann@example.org"));
    let desk_account = cloud.sign_in(&desk, "ann@example.org");
    phone.sync(&phone_account).unwrap();
    desk.sync(&desk_account).unwrap();
    desk.keep_listening(&mut later, &mp3, 110_000).unwrap(); // still going while the clock was corrected
    desk.sync(&desk_account).unwrap();
    phone.sync(&phone_account).unwrap();
    let place = phone.resume(&m4b).unwrap().unwrap();
    assert!(place.place_ms.abs_diff(110_000) < 3_000, "{place:?}");
    let latest = &phone.sessions(&m4b.audio_id).unwrap()[0];
    let lasted = latest.ended_at - latest.started_at;
    assert!((0..10_000).contains(&lasted) && latest.listened_ms < 10_000, "{latest:?}");
    let today = phone.stats(0).unwrap();
    assert!(today.days.len() <= 2, "{today:?}"); // 2 around midnight
}

#[test]
fn another_person_on_the_same_device() {
    let (dir, phone, desk) = two_devices();
    let cloud = cloud(&dir.path("server.db"), "127.0.0.1:0", false);
    let book = only_book(&phone);
    listen(&phone, &book, 0, 80_000);
    phone.add_bookmark(&book, 5_000, "Ann's secret").unwrap();
    let ann = cloud.sign_up("ann@example.org");
    let account = cloud.join(&phone, &ann);
    phone.sync(&account).unwrap();
    listen(&phone, &book, 80_000, 90_000); // not sent yet

    // Ann's phone waits for news while Bob signs in on it. Then Ann's desk sends some.
    let (path, waiting) = (dir.path("phone.db"), account.clone());
    let late = std::thread::spawn(move || Library::open(&path).unwrap().listen(&waiting));
    std::thread::sleep(Duration::from_millis(500));
    let bob = cloud.join(&phone, &cloud.sign_up("bob@example.org"));
    let of_ann = cloud.sign_in(&desk, "ann@example.org");
    listen(&desk, &only_book(&desk), 0, 20_000);
    desk.sync(&of_ann).unwrap();
    assert_eq!(late.join().unwrap(), Err(Problem::Cancelled));
    assert_eq!(phone.sync(&account), Err(Problem::Cancelled), "Bob's phone sends nothing to Ann's account");
    account.sign_out().unwrap();
    phone.sync(&bob).unwrap();
    assert_eq!(phone.resume(&book).unwrap(), None);
    assert!(phone.bookmarks(&book).unwrap().is_empty());
    assert_eq!(phone.entries().unwrap().len(), 1, "the files are still here");
    let all = bob.export().unwrap();
    assert!(!all.contains("secret") && !all.contains("session"), "{all}");
    listen(&phone, &book, 0, 10_000);
    phone.sync(&bob).unwrap();
    bob.sign_out().unwrap();

    // Ann comes back, and has everything, also what wasn't sent.
    let account = cloud.sign_in(&phone, "ann@example.org");
    assert_eq!(phone.resume(&book).unwrap().unwrap().place_ms, 90_000);
    phone.sync(&account).unwrap();
    assert_eq!(phone.bookmarks(&book).unwrap().len(), 1);
    let all = account.export().unwrap();
    assert_eq!(all.matches("\"listened_ms\"").count(), 3, "{all}");

    // An account that is deleted leaves the history on the device, ready for a new one.
    phone.delete_account(&account).unwrap();
    assert_eq!(phone.sync(&account), Err(Problem::Cancelled));
    assert_eq!(desk.sync(&of_ann), Err(Problem::SignedOut));
    let account = cloud.join(&phone, &cloud.sign_up("ann@example.org"));
    phone.sync(&account).unwrap();
    assert_eq!(account.export().unwrap().matches("\"listened_ms\"").count(), 3);
}

#[test]
fn a_restored_backup_is_completed_by_the_devices() {
    let (dir, phone, desk) = two_devices();
    let db = dir.path("server.db");
    let first = cloud(&db, "127.0.0.1:0", false);
    let at = first.server.address().trim_start_matches("http://").to_string();
    let (m4b, mp3) = (only_book(&phone), only_book(&desk));
    let phone_account = first.join(&phone, &first.sign_up("ann@example.org"));
    let desk_account = first.sign_in(&desk, "ann@example.org");
    listen(&phone, &m4b, 0, 20_000);
    phone.sync(&phone_account).unwrap();
    let backup = dir.path("backup.db");
    cloud::db::copy(&cloud::database(&db), &cloud::database(&backup));
    // What happens now is not in the backup.
    listen(&phone, &m4b, 20_000, 40_000);
    phone.sync(&phone_account).unwrap();
    first.runtime.shutdown_timeout(Duration::from_secs(1));
    assert_eq!(phone.sync(&phone_account), Err(Problem::Offline));

    let _second = cloud(&backup, &at, true);
    listen(&desk, &mp3, 50_000, 60_000);
    desk.sync(&desk_account).unwrap();
    phone.sync(&phone_account).unwrap();
    desk.sync(&desk_account).unwrap();
    assert_eq!(desk.sessions(&mp3.audio_id).unwrap().len(), 3);
    same(&records(&dir, "phone"), &records(&dir, "desk"));
}

/// Devices that go offline, come back in any order and have wrong clocks all end up the same,
/// and no session is lost.
#[test]
fn many_devices_in_any_order() {
    std::thread::scope(|s| {
        for seed in [4711, 1, 22, 333] {
            s.spawn(move || in_any_order(seed));
        }
    });
}

fn in_any_order(seed: u64) {
    let dir = Folder::new();
    let tags = [("title", "Dune"), ("artist", "Frank Herbert")];
    Make { seconds: 240.0, tags: &tags, args: &["-c:a", "aac", "-b:a", "32k"], ..Default::default() }
        .to(&dir.path("books/a.m4b"));
    let cloud = cloud(&dir.path("server.db"), "127.0.0.1:0", false);
    let names: Vec<String> = (0..4).map(|i| format!("device-{i}")).collect();
    let mut who = Some(cloud.sign_up("ann@example.org"));
    let devices: Vec<(Library, Account)> = names
        .iter()
        .map(|name| {
            let mut lib = Library::open(&dir.path(&format!("{name}.db"))).unwrap();
            lib.add_folder(&dir.0.join("books")).unwrap();
            lib.rescan().unwrap();
            let account = match who.take() {
                Some(who) => cloud.join(&lib, &who),
                None => cloud.sign_in(&lib, "ann@example.org"),
            };
            (lib, account)
        })
        .collect();
    let book = only_book(&devices[0].0);

    // The same steps in every run, so a failure can be repeated.
    let mut state = seed;
    let mut random = move |below: u64| {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (state >> 33) % below
    };
    let mut sessions = 0;
    for step in 0..300 {
        let (lib, account) = &devices[random(4) as usize];
        match random(12) {
            0..3 => {
                sessions += 1;
                listen(lib, &book, random(200_000), random(200_000));
            }
            3 => lib.set_speed(&book.audio_id, 1.0 + random(20) as f64 / 20.0).unwrap(),
            4 => lib.set_finished(&book.audio_id, random(2) == 0).unwrap(),
            5 => drop(lib.add_bookmark(&book, random(200_000), &format!("note {step}")).unwrap()),
            6 => {
                if let Some(b) = lib.bookmarks(&book).unwrap().first() {
                    lib.set_note(b, &format!("changed {step}")).unwrap();
                }
            }
            7 => {
                if let Some(b) = lib.bookmarks(&book).unwrap().last() {
                    lib.delete_bookmark(&b.id).unwrap();
                }
            }
            8 => {
                let days = random(7) as i64 - 3;
                lib.set_setting("clock_offset", Some(&(days * DAY + random(100_000) as i64).to_string())).unwrap();
            }
            _ => {
                patiently(|| lib.sync(account));
            }
        }
    }
    for _ in 0..2 {
        for (lib, account) in &devices {
            patiently(|| lib.sync(account));
        }
    }
    let first = records(&dir, &names[0]);
    assert_eq!(first.iter().filter(|r| r.starts_with("session ")).count(), sessions);
    for name in &names[1..] {
        same(&first, &records(&dir, name));
    }
}

/// The app sends, waits for news and writes at the same time, each with its own connection.
#[test]
fn all_at_once() {
    let (dir, phone, desk) = two_devices();
    let cloud = cloud(&dir.path("server.db"), "127.0.0.1:0", false);
    let (m4b, mp3) = (only_book(&phone), only_book(&desk));
    let accounts = [cloud.join(&phone, &cloud.sign_up("ann@example.org")), cloud.sign_in(&desk, "ann@example.org")];
    let done = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|s| {
        for (name, account) in ["phone", "desk"].iter().zip(&accounts) {
            let path = dir.0.join(format!("{name}.db"));
            let open = move || Library::open(&path).unwrap();
            let done = &done;
            let also = open.clone();
            s.spawn(move || {
                let lib = also();
                while !done.load(std::sync::atomic::Ordering::Relaxed) {
                    patiently(|| lib.listen(account));
                }
            });
            s.spawn(move || {
                let lib = open();
                while !done.load(std::sync::atomic::Ordering::Relaxed) {
                    patiently(|| lib.sync(account));
                    std::thread::sleep(Duration::from_millis(100));
                }
            });
        }
        for i in 0..100 {
            listen(&phone, &m4b, i, i * 1000);
            desk.add_bookmark(&mp3, i * 1000, "").unwrap();
            std::thread::sleep(Duration::from_millis(10));
        }
        done.store(true, std::sync::atomic::Ordering::Relaxed);
        // Wakes up those who wait.
        for (lib, account) in [&phone, &desk].iter().zip(&accounts) {
            std::thread::sleep(Duration::from_millis(100));
            lib.add_shelf("the end").unwrap();
            patiently(|| lib.sync(account));
        }
    });
    for (lib, account) in [&phone, &desk, &phone].iter().zip([&accounts[0], &accounts[1], &accounts[0]]) {
        patiently(|| lib.sync(account));
    }
    same(&records(&dir, "phone"), &records(&dir, "desk"));
    assert_eq!(desk.sessions(&mp3.audio_id).unwrap().len(), 100);
    assert_eq!(phone.bookmarks(&m4b).unwrap().len(), 100);
}

/// The way apps on phones take. The server's own tests cover what happens in the browser.
#[test]
fn back_from_google_through_a_link() {
    use audo_server::store::{Store, hash};
    let (dir, phone, _) = two_devices();
    let at = dir.path("server.db");
    let cloud = cloud(&at, "127.0.0.1:0", false);
    let (url, secret) = cloud.server.google_link().unwrap();
    let query = url.strip_prefix(&format!("{}/google/start?challenge=", cloud.server.address())).unwrap();
    let challenge = query.strip_suffix("&back=audo%3Asignin").unwrap();
    assert!(!url.contains(&secret));
    let store = Store::open(&cloud::db::address(&cloud::database(&at)), 1 << 20).unwrap();
    store.google("1", "ann@example.org").ok().unwrap();
    let link = |code: &str| {
        store.give_ticket("google-code", &hash(code), &format!("[\"{challenge}\",\"ann@example.org\"]"), 5).ok().unwrap();
        format!("audo:signin?code={code}")
    };
    let good = link(&"a".repeat(64));
    assert_eq!(cloud.server.google_back(&good, "another secret", "phone").unwrap_err(), Problem::WrongCode);
    for no in ["audo:signin?error=cancelled", "audo:signin?code=1", "audo:signin", "audo:else?code=", "https://example.org"] {
        assert_eq!(cloud.server.google_back(no, &secret, "phone").unwrap_err(), Problem::Cancelled, "{no}");
    }
    let who = cloud.server.google_back(&link(&"b".repeat(64)), &secret, "phone").unwrap();
    assert_eq!(who.email, "ann@example.org");
    phone.sync(&cloud.join(&phone, &who)).unwrap();
}
