//! Looks up missing details at a stand-in for Open Library, and corrects them by hand.

mod common;
use audo_core::{Library, picture};
use common::{Folder, Make};
use std::io::{BufRead, BufReader, Cursor, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

/// Answers every search with these works, and has one cover, number 7. Notes what it is asked.
fn catalogue(works: &'static str) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let log = asked.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut lines = BufReader::new(&stream).lines().map_while(Result::ok).take_while(|l| !l.is_empty());
            let first = lines.next().unwrap_or_default();
            lines.for_each(drop);
            let mut jpeg = Cursor::new(vec![]);
            image::RgbImage::from_pixel(80, 80, image::Rgb([200, 30, 30])).write_to(&mut jpeg, image::ImageFormat::Jpeg).unwrap();
            let (status, body) = match first.split(' ').nth(1).unwrap_or_default() {
                path if path.starts_with("/search.json?") => (200, format!(r#"{{"docs":[{works}]}}"#).into_bytes()),
                "/b/id/7-L.jpg?default=false" => (200, jpeg.into_inner()),
                "/b/id/9-L.jpg?default=false" => (503, vec![]),
                _ => (404, vec![]),
            };
            log.lock().unwrap().push(first);
            let head = format!("HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", body.len());
            let _ = stream.write_all(&[head.as_bytes(), &body].concat());
        }
    });
    (address, asked)
}

fn library(dir: &Folder, tags: &[(&str, &str)], cover: bool) -> (Library, String) {
    let args = &["-c:a", "libmp3lame", "-b:a", "64k"];
    Make { seconds: 2.0, tags, cover, args, ..Default::default() }.to(&dir.path("books/Some Folder/a.mp3"));
    let mut lib = Library::open(&dir.path("data/library.db")).unwrap();
    lib.add_folder(&dir.0.join("books")).unwrap();
    lib.rescan().unwrap();
    let id = lib.entries().unwrap()[0].audio_id.clone();
    (lib, id)
}

const EMMA: &str =
    r#"{"title":"Emma","author_name":["Jane Austen"],"cover_i":-1},{"title":"Emma","author_name":["Jane Austen"],"cover_i":7}"#;

#[test]
fn gaps_are_filled_once() {
    let dir = Folder::new();
    let (mut lib, id) = library(&dir, &[("title", "Emma (Unabridged)")], false);
    let (at, asked) = catalogue(EMMA);
    assert!(lib.thumb(&id).unwrap().is_none());
    assert!(lib.look_up(&id, [&at, &at]).unwrap());

    let book = lib.book(&id).unwrap();
    assert_eq!((book.title.as_str(), book.author.as_deref()), ("Emma (Unabridged)", Some("Jane Austen")));
    assert_eq!(lib.entries().unwrap()[0].author.as_deref(), Some("Jane Austen"));
    assert!(lib.thumb(&id).unwrap().is_some() && picture(&book, 100).is_some());
    assert!(asked.lock().unwrap()[0].contains("title=Emma&"), "{asked:?}");
    assert_eq!(asked.lock().unwrap().len(), 2);

    assert!(!lib.look_up(&id, [&at, &at]).unwrap());
    lib.rescan().unwrap();
    assert_eq!(lib.book(&id).unwrap(), book);
    assert_eq!(asked.lock().unwrap().len(), 2, "it isn't asked again");
}

#[test]
fn what_the_files_say_stays() {
    let dir = Folder::new();
    let (at, asked) = catalogue(EMMA);
    let (lib, id) = library(&dir, &[("title", "Emma"), ("artist", "J. Austen")], false);
    assert!(lib.look_up(&id, [&at, &at]).unwrap());
    assert_eq!(lib.book(&id).unwrap().author.as_deref(), Some("J. Austen"), "only the cover was missing");

    let dir = Folder::new();
    let (lib, id) = library(&dir, &[("title", "Emma"), ("artist", "Jane Austen")], true);
    asked.lock().unwrap().clear();
    assert!(!lib.look_up(&id, [&at, &at]).unwrap());
    assert_eq!(asked.lock().unwrap().len(), 0, "nothing is missing, so nobody is asked");
}

#[test]
fn trouble_is_not_an_answer() {
    let dir = Folder::new();
    let (lib, id) = library(&dir, &[("title", "Emma")], false);
    let (broken, _) = catalogue(r#"{"title":"Emma","author_name":["Jane Austen"],"cover_i":9}"#);
    assert!(lib.look_up(&id, ["http://127.0.0.1:1", "http://127.0.0.1:1"]).is_err());
    assert!(lib.look_up(&id, [&broken, &broken]).is_err());
    assert_eq!(lib.book(&id).unwrap().author, None);
    let (at, _) = catalogue(EMMA);
    assert!(lib.look_up(&id, [&at, &at]).unwrap());
}

#[test]
fn the_author_settles_which_one_it_is() {
    let dir = Folder::new();
    let (lib, id) = library(&dir, &[("title", "Emma")], false);
    let (at, _) = catalogue(
        r#"{"title":"Emma","author_name":["Somebody Else"],"cover_i":8},{"title":"Emma","author_name":["Jane Austen"],"cover_i":7}"#,
    );
    assert!(!lib.look_up(&id, [&at, &at]).unwrap());
    assert_eq!(lib.book(&id).unwrap().author, None);
    lib.set_details(&id, "Emma", "Jane Austen").unwrap();
    assert!(lib.look_up(&id, [&at, &at]).unwrap());
    assert!(lib.thumb(&id).unwrap().is_some());
    lib.set_details(&id, "Emma", "Jane Austen").unwrap();
    assert!(lib.thumb(&id).unwrap().is_some(), "nothing changed");
}

#[test]
fn details_by_hand() {
    let dir = Folder::new();
    let (mut lib, id) = library(&dir, &[("title", "Track 1")], false);
    let (at, asked) = catalogue(EMMA);
    assert!(!lib.look_up(&id, [&at, &at]).unwrap(), "that is another title");

    lib.set_details(&id, " Emma ", "").unwrap();
    assert_eq!(lib.entries().unwrap()[0].title, "Emma");
    assert!(lib.look_up(&id, [&at, &at]).unwrap(), "a new title is a new question");
    assert_eq!(lib.book(&id).unwrap().author.as_deref(), Some("Jane Austen"));
    assert_eq!(asked.lock().unwrap().len(), 3);

    lib.set_details(&id, "Something Else", "Somebody").unwrap();
    lib.rescan().unwrap();
    let entry = lib.entries().unwrap().remove(0);
    assert_eq!((entry.title.as_str(), entry.author.as_deref()), ("Something Else", Some("Somebody")));
    let book = lib.book(&id).unwrap();
    assert_eq!((&book.title, &book.author), (&entry.title, &entry.author));
    assert!(lib.thumb(&id).unwrap().is_none(), "Emma's cover went with the title");

    lib.set_details(&id, "", " ").unwrap();
    assert_eq!(lib.book(&id).unwrap().title, "Track 1");
    assert_eq!(lib.entries().unwrap()[0].author, None);
}
