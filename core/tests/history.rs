//! Places, sessions, bookmarks, shelves and stats, over two copies of one book.

mod common;
use audo_core::{Accuracy, Book, Library, rewind_after};
use common::{Folder, Make};

/// The same two-minute book as M4B and as MP3, which join by their tags.
fn two_copies() -> (Folder, Library, Book, Book) {
    let dir = Folder::new();
    let tags = [("title", "Dune"), ("artist", "Frank Herbert"), ("composer", "Simon Vance")];
    let chapters = [(0.0, "One"), (30.0, "Two"), (75.0, "Three")];
    for (name, seconds, codec) in [("a.m4b", 120.0, "aac"), ("b/b.mp3", 120.5, "libmp3lame")] {
        Make { seconds, tags: &tags, chapters: &chapters, args: &["-c:a", codec, "-b:a", "64k"], ..Default::default() }
            .to(&dir.path(name));
    }
    let mut lib = Library::in_memory().unwrap();
    lib.add_folder(&dir.0).unwrap();
    lib.rescan().unwrap();
    let first = lib.book(&lib.entries().unwrap()[0].audio_id).unwrap();
    let copies = lib.copies_of(&first.audio_id).unwrap();
    assert_eq!(copies.len(), 2);
    let mut books: Vec<Book> = copies.iter().map(|c| lib.book(c).unwrap()).collect();
    books.sort_by_key(|b| b.duration_ms);
    let mp3 = books.pop().unwrap();
    (dir, lib, books.pop().unwrap(), mp3)
}

#[test]
fn your_place_follows_the_latest_listening_in_any_copy() {
    let (_dir, lib, m4b, mp3) = two_copies();
    assert_eq!(lib.resume(&m4b).unwrap(), None);

    let mut l = lib.start_listening(&m4b, 0).unwrap();
    lib.keep_listening(&mut l, &m4b, 80_000).unwrap();
    let there = lib.resume(&mp3).unwrap().unwrap();
    assert_eq!(there.accuracy, Accuracy::Chapter);
    assert!(there.position_ms.abs_diff(80_000) < 300, "{there:?}");

    // Going back to an earlier chapter is respected, and the later place stays in the list.
    std::thread::sleep(std::time::Duration::from_millis(5));
    let mut l = lib.start_listening(&mp3, 31_000).unwrap();
    lib.keep_listening(&mut l, &mp3, 35_000).unwrap();
    let back = lib.resume(&mp3).unwrap().unwrap();
    assert_eq!((back.position_ms, back.accuracy), (35_000, Accuracy::Exact));
    let places: Vec<_> = lib.sessions(&m4b.audio_id).unwrap().iter().map(|s| s.place.position_ms).collect();
    assert_eq!(places, [35_000, 80_000]);

    let entry = &lib.entries().unwrap()[0];
    assert_eq!(entry.audio_id, mp3.audio_id, "the copy that was playing");
    assert!((entry.progress.unwrap() - 35.0 / 120.5).abs() < 0.001);
    assert!(!entry.finished);
}

#[test]
fn finishing_and_starting_over() {
    let (_dir, lib, m4b, mp3) = two_copies();
    let mut l = lib.start_listening(&m4b, 90_000).unwrap();
    lib.keep_listening(&mut l, &m4b, 100_000).unwrap();
    lib.jump(&mut l, &m4b, 100_000, 119_000).unwrap();
    assert_eq!(lib.resume(&m4b).unwrap().unwrap().place_ms, 119_000, "a jump counts at once");
    assert!(!lib.is_finished(&m4b.audio_id).unwrap());
    lib.keep_listening(&mut l, &m4b, m4b.duration_ms).unwrap();
    assert!(lib.is_finished(&mp3.audio_id).unwrap(), "true for every copy");
    assert_eq!(lib.resume(&m4b).unwrap().unwrap().position_ms, 0);
    assert_eq!(lib.stats(0).unwrap().finished, 1);
    std::thread::sleep(std::time::Duration::from_millis(3)); // or the two changes tie
    lib.set_finished(&mp3.audio_id, false).unwrap();
    assert!(!lib.is_finished(&m4b.audio_id).unwrap());
}

#[test]
fn bookmarks_speed_and_shelves_belong_to_the_book() {
    let (_dir, lib, m4b, mp3) = two_copies();
    lib.add_bookmark(&m4b, 80_000, "later").unwrap();
    lib.add_bookmark(&mp3, 10_000, "").unwrap();
    let marks = lib.bookmarks(&m4b).unwrap();
    assert_eq!(marks.iter().map(|b| b.note.as_str()).collect::<Vec<_>>(), ["", "later"]);
    lib.set_note(&marks[0], "first").unwrap();
    lib.delete_bookmark(&marks[1].id).unwrap();
    let marks = lib.bookmarks(&mp3).unwrap();
    assert_eq!((marks.len(), marks[0].note.as_str()), (1, "first"));

    assert_eq!(lib.speed(&m4b.audio_id).unwrap(), 1.0);
    lib.set_speed(&m4b.audio_id, 1.4).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(3));
    assert_eq!(lib.speed(&mp3.audio_id).unwrap(), 1.4);
    lib.set_speed(&mp3.audio_id, 1.75).unwrap();
    assert_eq!(lib.speed(&m4b.audio_id).unwrap(), 1.75);

    let shelf = lib.add_shelf("Sci-fi").unwrap();
    lib.put_on_shelf(&m4b.audio_id, &shelf, true).unwrap();
    assert_eq!(lib.shelves_of(&mp3.audio_id).unwrap(), std::slice::from_ref(&shelf));
    lib.put_on_shelf(&mp3.audio_id, &shelf, false).unwrap();
    assert!(lib.shelves_of(&m4b.audio_id).unwrap().is_empty());
    lib.put_on_shelf(&m4b.audio_id, &shelf, true).unwrap();
    lib.delete_shelf(&shelf).unwrap();
    assert!(lib.shelves().unwrap().is_empty() && lib.shelves_of(&m4b.audio_id).unwrap().is_empty());
}

#[test]
fn separating_copies_takes_their_history_along() {
    let (_dir, mut lib, m4b, mp3) = two_copies();
    let mut l = lib.start_listening(&m4b, 0).unwrap();
    lib.keep_listening(&mut l, &m4b, 50_000).unwrap();
    lib.separate(&mp3.audio_id).unwrap();
    assert_eq!(lib.resume(&mp3).unwrap(), None);
    assert_eq!(lib.resume(&m4b).unwrap().unwrap().place_ms, 50_000);
    lib.rescan().unwrap();
    assert_eq!(lib.entries().unwrap().len(), 2, "a rescan doesn't join them again");
    lib.answer(&m4b.audio_id, &mp3.audio_id, true).unwrap();
    assert_eq!(lib.entries().unwrap().len(), 1);
}

#[test]
fn stepping_back() {
    let (second, minute, hour) = (1000, 60_000, 3_600_000);
    let steps = [30 * second, 2 * minute, 59 * minute, 2 * hour, 30 * hour].map(rewind_after);
    assert_eq!(steps, [0, 5000, 5000, 15_000, 30_000]);
}

#[test]
fn a_clock_that_was_ahead() {
    let (_dir, lib, m4b, _) = two_copies();
    let listen = |to: u64| lib.stop_listening(lib.start_listening(&m4b, 0).unwrap(), &m4b, to).unwrap();
    let resume = || lib.resume(&m4b).unwrap().unwrap();
    lib.set_setting("clock_offset", Some("7200000")).unwrap();
    listen(10_000);
    lib.set_setting("clock_offset", None).unwrap();
    listen(40_000);
    assert_eq!(resume().place_ms, 40_000, "the last listening counts, whatever the clock said before");
    let before = resume().ended_at;
    listen(50_000);
    assert!(resume().place_ms == 50_000 && resume().ended_at > before);
}

#[test]
fn a_place_picked_while_nothing_plays() {
    let (_dir, lib, m4b, _) = two_copies();
    let mut picked = None;
    for to in [30_000, 90_000, 60_000] {
        picked = Some(lib.pick(picked.take(), &m4b, to).unwrap());
        std::thread::sleep(std::time::Duration::from_millis(5)); // looking for a place isn't listening
    }
    assert_eq!(lib.sessions(&m4b.audio_id).unwrap().len(), 1, "only the last one is kept");
    let resume = lib.resume(&m4b).unwrap().unwrap();
    assert_eq!((resume.position_ms, resume.playing), (60_000, false));
    assert_eq!(lib.stats(0).unwrap().total_ms, 0);
}
