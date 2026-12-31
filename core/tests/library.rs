//! Scans folders of generated books and checks grouping, order, covers, and what survives a rescan.

mod common;
use audo_core::{Accuracy, Book, Disk, Item, Library, cover, reach, search};
use common::{Folder, Make};
use std::path::Path;

const MP3: &[&str] = &["-c:a", "libmp3lame", "-b:a", "64k"];
const AAC: &[&str] = &["-c:a", "aac"];

fn mp3(dir: &Folder, name: &str, tone: u32, tags: &[(&str, &str)]) {
    Make { seconds: 2.0 + tone as f64 / 4.0, tone, tags, args: MP3, ..Default::default() }.to(&dir.path(name));
}

fn library(dir: &Path) -> Library {
    let mut lib = Library::in_memory().unwrap();
    lib.add_folder(dir).unwrap();
    lib.rescan().unwrap();
    lib
}

fn books(lib: &Library) -> Vec<Book> {
    lib.entries().unwrap().iter().map(|e| lib.book(&e.audio_id).unwrap()).collect()
}

fn names(book: &Book) -> Vec<String> {
    book.files.iter().map(|f| f.path.file_name().unwrap().to_string_lossy().into()).collect()
}

fn chapter_titles(book: &Book) -> Vec<&str> {
    book.chapters.iter().map(|c| c.title.as_str()).collect()
}

#[test]
fn file_order() {
    let dir = Folder::new();
    // Untagged: 2 before 10.
    for (i, n) in [10, 1, 2].into_iter().enumerate() {
        mp3(&dir, &format!("Untagged/Chapter {n}.mp3"), i as u32, &[]);
    }
    // Track numbers win over names.
    for (i, (name, track)) in [("a", "3"), ("b", "1"), ("c", "2")].into_iter().enumerate() {
        mp3(
            &dir,
            &format!("Numbered/{name}.mp3"),
            3 + i as u32,
            &[("album", "Numbered"), ("track", track), ("title", &format!("Part {track}"))],
        );
    }
    // Every track says 1, so they mean nothing.
    for (i, name) in ["b", "a"].into_iter().enumerate() {
        mp3(&dir, &format!("Useless/{name}.mp3"), 6 + i as u32, &[("album", "Useless"), ("track", "1"), ("title", "Useless")]);
    }
    // Track numbers start again on each disc.
    for (i, (disc, track)) in [(2, 1), (1, 2), (1, 1), (10, 1)].into_iter().enumerate() {
        mp3(&dir, &format!("Discs/CD {disc}/{track}.mp3"), 8 + i as u32, &[("album", "Discs"), ("track", &track.to_string())]);
    }
    let lib = library(&dir.0);
    let books = books(&lib);
    let titles: Vec<_> = books.iter().map(|b| b.title.as_str()).collect();
    assert_eq!(titles, ["Discs", "Numbered", "Untagged", "Useless"]);

    let discs: Vec<_> = books[0]
        .files
        .iter()
        .map(|f| f.path.strip_prefix(dir.0.join("Discs")).unwrap().to_str().unwrap().replace('\\', "/"))
        .collect();
    assert_eq!(discs, ["CD 1/1.mp3", "CD 1/2.mp3", "CD 2/1.mp3", "CD 10/1.mp3"]);
    assert_eq!(names(&books[1]), ["b.mp3", "c.mp3", "a.mp3"]);
    assert_eq!(chapter_titles(&books[1]), ["Part 1", "Part 2", "Part 3"]);
    assert_eq!(names(&books[2]), ["Chapter 1.mp3", "Chapter 2.mp3", "Chapter 10.mp3"]);
    assert_eq!(chapter_titles(&books[2]), ["Part 1", "Part 2", "Part 3"]);
    assert_eq!(names(&books[3]), ["a.mp3", "b.mp3"]);

    // Chapters start where files start, and every moment maps to a file and back.
    for b in &books {
        assert_eq!(b.duration_ms, b.files.iter().map(|f| f.duration_ms).sum::<u64>());
        for ms in (0..b.duration_ms).step_by(333) {
            let (file, offset) = b.locate(ms);
            assert!(offset < b.files[file].duration_ms);
            assert_eq!(b.position(file, offset), ms);
        }
        assert_eq!(b.locate(b.duration_ms + 5).0, b.files.len() - 1);
    }
}

#[test]
fn one_m4b_per_book_unless_they_are_parts() {
    let dir = Folder::new();
    let m4b = |name: &str, tone: u32, tags: &[(&str, &str)], chapters: &[(f64, &str)]| {
        Make { seconds: 6.0 + tone as f64 / 2.0, tone, tags, chapters, args: AAC, ..Default::default() }.to(&dir.path(name));
    };
    let two = [(0.0, "One"), (3.0, "Two")];
    // A series tagged like parts: same album, and the book number as track.
    m4b("Series/a.m4b", 0, &[("title", "First Book"), ("album", "Series"), ("track", "1")], &two);
    m4b("Series/b.m4b", 1, &[("title", "Second Book"), ("album", "Series"), ("track", "2")], &two);
    // Real parts, in the watched folder itself.
    m4b("p1.m4b", 2, &[("title", "Split"), ("album", "Split Book"), ("track", "1/2")], &two);
    m4b("p2.m4b", 3, &[("title", "Split"), ("album", "Split Book"), ("track", "2/2")], &two);
    // Untagged files side by side.
    m4b("x.m4b", 4, &[], &[]);
    m4b("y.m4b", 5, &[], &[]);
    let books = books(&library(&dir.0));
    let found: Vec<_> = books.iter().map(|b| (b.title.as_str(), b.files.len(), b.chapters.len())).collect();
    assert_eq!(found, [("First Book", 1, 2), ("Second Book", 1, 2), ("Split Book", 2, 4), ("x", 1, 1), ("y", 1, 1)]);
}

#[test]
fn covers() {
    let dir = Folder::new();
    Make { cover: true, args: AAC, ..Default::default() }.to(&dir.path("Inside/book.m4b"));
    dir.write("Inside/cover.jpg", b"not this one");
    mp3(&dir, "Beside/book.mp3", 1, &[]);
    dir.write("Beside/back.png", b"back");
    dir.write("Beside/Folder.jpg", b"front");
    mp3(&dir, "Discs/CD 1/1.mp3", 2, &[]);
    dir.write("Discs/art.jpg", b"above");
    mp3(&dir, "loose.mp3", 3, &[]);
    dir.write("loose.jpg", b"same name");
    mp3(&dir, "other.mp3", 4, &[]);
    dir.write("holiday.jpg", b"nothing to do with it");
    let lib = library(&dir.0);
    let cover_of = |title: &str| cover(books(&lib).iter().find(|b| b.title == title).unwrap());
    assert!(cover_of("book").is_some());
    let inside = books(&lib).into_iter().find(|b| b.files[0].path.ends_with("Inside/book.m4b")).unwrap();
    assert!(cover(&inside).unwrap().starts_with(&[0xFF, 0xD8]), "the picture inside the file wins");
    let beside = books(&lib).into_iter().find(|b| b.files[0].path.ends_with("Beside/book.mp3")).unwrap();
    assert_eq!(cover(&beside).unwrap(), b"front");
    assert_eq!(cover_of("1").unwrap(), b"above");
    assert_eq!(cover_of("loose").unwrap(), b"same name");
    assert_eq!(cover_of("other"), None);

    // The small ones: made once, dropped when the file changes, none for a broken picture.
    let id = |lib: &Library, title: &str| lib.entries().unwrap().into_iter().find(|e| e.title == title).unwrap().audio_id;
    for _ in 0..2 {
        let thumb = lib.thumb(&inside.audio_id).unwrap().unwrap();
        assert_eq!((thumb.picture.width, thumb.picture.height), (360, 360));
        let [r, g, b] = thumb.color.unwrap();
        assert!(r > 100 && g < 80 && b < 80, "{r} {g} {b} is not a calm red");
    }
    assert!(lib.thumb(&id(&lib, "loose")).unwrap().is_none());
    assert!(lib.thumb(&id(&lib, "other")).unwrap().is_none());
}

#[test]
fn rescans_keep_what_they_know() {
    let dir = Folder::new();
    mp3(&dir, "Dune/1.mp3", 1, &[("album", "Dune"), ("artist", "Frank Herbert")]);
    mp3(&dir, "Emma/1.mp3", 2, &[("album", "Emma"), ("title", "Emma"), ("artist", "Jane Austen")]);
    dir.write("Broken/1.mp3", b"not audio");
    let mut lib = library(&dir.0);
    let id = |lib: &Library, title: &str| {
        lib.entries().unwrap().into_iter().find(|e| e.title == title).map(|e| (e.book_id, e.missing))
    };
    let (dune, emma) = (id(&lib, "Dune").unwrap().0, id(&lib, "Emma").unwrap().0);

    let again = lib.rescan().unwrap();
    assert_eq!((again.changed, again.files_read, again.books, again.unreadable.len()), (false, 0, 2, 1));

    // Moved: still the same book, and nothing else is read again.
    std::fs::rename(dir.0.join("Dune"), dir.0.join("Dune (moved)")).unwrap();
    assert_eq!(lib.rescan().unwrap().files_read, 1);
    assert_eq!(id(&lib, "Dune"), Some((dune.clone(), false)));

    // Replaced by a better recording in the same place, and a second file added.
    mp3(&dir, "Emma/1.mp3", 9, &[("album", "Emma"), ("title", "Emma"), ("artist", "Jane Austen")]);
    lib.rescan().unwrap();
    assert_eq!(
        id(&lib, "Emma"),
        Some((lib.copies_of(&emma).unwrap().into_iter().min().unwrap(), false)),
        "the old copy and the new are one book"
    );
    mp3(&dir, "Emma/2.mp3", 10, &[("album", "Emma"), ("title", "Emma"), ("artist", "Jane Austen")]);
    lib.rescan().unwrap();
    assert_eq!(id(&lib, "Emma"), Some((lib.copies_of(&emma).unwrap().into_iter().min().unwrap(), false)));
    assert_eq!(books(&lib).iter().find(|b| b.title == "Emma").unwrap().files.len(), 2);

    // Gone, as when a drive is unplugged: missing, not forgotten. And back again.
    let away = dir.0.with_extension("away");
    std::fs::rename(dir.0.join("Dune (moved)"), &away).unwrap();
    assert_eq!(lib.rescan().unwrap().books, 1);
    assert_eq!(id(&lib, "Dune"), Some((dune.clone(), true)));
    std::fs::rename(&away, dir.0.join("Dune (moved)")).unwrap();
    assert_eq!(lib.rescan().unwrap().files_read, 0);
    assert_eq!(id(&lib, "Dune"), Some((dune, false)));
}

#[test]
fn copies_of_one_book() {
    let dir = Folder::new();
    let tags = [("title", "Dune"), ("album", "Dune"), ("artist", "Frank Herbert"), ("composer", "Simon Vance")];
    let chapters = [(0.0, "One"), (30.0, "Two"), (75.0, "Three")];
    let make = |name: &str, seconds: f64, tone: u32, tags: &[(&str, &str)], args: &[&str]| {
        Make { seconds, tone, tags, chapters: &chapters, args, ..Default::default() }.to(&dir.path(name));
    };
    make("a.m4b", 120.0, 0, &tags, AAC);
    let mut lib = library(&dir.0);
    let first = lib.entries().unwrap().remove(0);

    // Another rip with the same details, half a second longer: joined without asking.
    make("b/b.mp3", 120.5, 0, &tags, MP3);
    // The very same file again.
    std::fs::copy(dir.0.join("a.m4b"), dir.path("again/a.m4b")).unwrap();
    // Another narrator: kept apart without asking.
    make("c/c.mp3", 120.0, 1, &[tags[0], tags[1], tags[2], ("composer", "George Guidall")], MP3);
    // No narrator: ask.
    make("d/d.mp3", 121.0, 2, &tags[..3], MP3);
    lib.rescan().unwrap();
    let entries = lib.entries().unwrap();
    assert_eq!(entries.len(), 3, "{entries:#?}");
    assert!(entries.iter().any(|e| e.book_id == first.book_id));

    // It asks about each candidate; a yes joins, a no is never asked again.
    let questions = lib.questions().unwrap();
    assert!(!questions.is_empty());
    let unnamed = if questions[0].0.narrator.is_none() { &questions[0].0 } else { &questions[0].1 };
    lib.answer(&unnamed.audio_id, &first.audio_id, true).unwrap();
    assert_eq!(lib.entries().unwrap().len(), 2);
    lib.separate(&unnamed.audio_id).unwrap();
    assert_eq!(lib.entries().unwrap().len(), 3);
    lib.rescan().unwrap();
    assert!(lib.questions().unwrap().iter().all(|(a, b)| ![&a.audio_id, &b.audio_id].contains(&&first.audio_id)));

    // A place carries over to the other rip.
    let copy = |ext: &str| {
        let all = [dir.0.join("a.m4b"), dir.0.join("b/b.mp3")];
        let path = all.iter().find(|p| p.extension().unwrap() == ext).unwrap();
        let mut only = Library::in_memory().unwrap();
        let folder = dir.path(&format!("only-{ext}/x")).parent().unwrap().to_path_buf();
        std::fs::copy(path, folder.join(path.file_name().unwrap())).unwrap();
        only.add_folder(&folder).unwrap();
        only.rescan().unwrap();
        books(&only).remove(0)
    };
    let (m4b, mp3) = (copy("m4b"), copy("mp3"));
    let place = m4b.place(80_000);
    assert_eq!((place.chapter, m4b.find(&place)), (2, (80_000, Accuracy::Exact)));
    let (there, accuracy) = mp3.find(&place);
    assert_eq!(accuracy, Accuracy::Chapter);
    assert!(there.abs_diff(80_000) < 200, "{there}");
}

#[test]
fn searching() {
    let dir = Folder::new();
    mp3(&dir, "1.mp3", 1, &[("title", "Wuthering Heights"), ("artist", "Emily Brontë")]);
    mp3(&dir, "2.mp3", 2, &[("title", "The Hitchhiker’s Guide"), ("artist", "Douglas Adams"), ("composer", "Stephen Fry")]);
    let entries = library(&dir.0).entries().unwrap();
    let find = |q: &str| search(&entries, q).iter().map(|e| e.title.as_str()).collect::<Vec<_>>();
    assert_eq!(find("bronte"), ["Wuthering Heights"]);
    assert_eq!(find("hitchhikers fry"), ["The Hitchhiker’s Guide"]);
    assert_eq!(find("GUIDE dou"), ["The Hitchhiker’s Guide"]);
    assert_eq!(find("heights fry"), Vec::<&str>::new());
    assert_eq!(find("").len(), 2);
}

fn shown(lib: &Library) -> Vec<(String, bool, bool)> {
    lib.entries().unwrap().into_iter().map(|e| (e.title, e.missing, e.progress.is_some())).collect()
}

fn listen(lib: &Library, book: &Book, to: u64) {
    let l = lib.start_listening(book, 0).unwrap();
    lib.stop_listening(l, book, to).unwrap();
}

#[test]
fn a_disk_that_was_away_is_read_again() {
    use std::os::unix::fs::PermissionsExt;
    let dir = Folder::new();
    let tags = [("title", "Dune"), ("artist", "Frank Herbert")];
    let file = dir.path("a/dune.mp3");
    Make { seconds: 4.0, tags: &tags, args: MP3, cover: true, ..Default::default() }.to(&file);
    mp3(&dir, "b/emma.mp3", 2, &[("title", "Emma")]);
    let readable = |yes: bool| std::fs::set_permissions(&file, PermissionsExt::from_mode(if yes { 0o644 } else { 0 })).unwrap();
    readable(false);
    if std::fs::File::open(&file).is_ok() {
        return; // root may read everything
    }
    let mut lib = library(&dir.0);
    assert_eq!(shown(&lib), [("Emma".into(), false, false)]);
    assert_eq!(lib.rescan().unwrap().unreadable.len(), 1);
    readable(true);
    lib.rescan().unwrap();
    assert_eq!(shown(&lib).len(), 2);
    assert!(!lib.rescan().unwrap().changed);

    // The same for its cover.
    let id = lib.entries().unwrap()[0].audio_id.clone();
    readable(false);
    assert!(lib.thumb(&id).unwrap().is_none());
    readable(true);
    assert!(lib.thumb(&id).unwrap().is_some());
}

#[test]
fn moving_between_two_folders() {
    let dir = Folder::new();
    mp3(&dir, "new/other.mp3", 1, &[("title", "Other")]);
    mp3(&dir, "old/dune.mp3", 2, &[("title", "Dune")]);
    let mut lib = library(&dir.0.join("old"));
    lib.add_folder(&dir.0.join("new")).unwrap();
    lib.rescan().unwrap();
    std::fs::rename(dir.0.join("old/dune.mp3"), dir.0.join("new/dune.mp3")).unwrap();
    lib.rescan().unwrap();
    assert_eq!(shown(&lib), [("Dune".into(), false, false), ("Other".into(), false, false)]);
    // In both, and then only in the second one.
    std::fs::copy(dir.0.join("new/dune.mp3"), dir.0.join("old/dune.mp3")).unwrap();
    lib.rescan().unwrap();
    std::fs::remove_file(dir.0.join("new/dune.mp3")).unwrap();
    lib.rescan().unwrap();
    assert_eq!(shown(&lib), [("Dune".into(), false, false), ("Other".into(), false, false)]);
}

#[test]
fn another_book_at_the_same_place() {
    let dir = Folder::new();
    let dune = [("album", "Dune"), ("artist", "Frank Herbert")];
    mp3(&dir, "Current/01.mp3", 1, &dune);
    mp3(&dir, "Parts/2.mp3", 5, &[("album", "Holes"), ("track", "2")]);
    mp3(&dir, "Parts/3.mp3", 6, &[("album", "Holes"), ("track", "3")]);
    let mut lib = library(&dir.0);
    let find = |lib: &Library, title: &str| books(lib).into_iter().find(|b| b.title == title).unwrap();
    listen(&lib, &find(&lib, "Dune"), 1000);
    listen(&lib, &find(&lib, "Holes"), 1000);

    // Another book takes the place of one that is gone, and one that only moved up.
    mp3(&dir, "Current/01.mp3", 2, &[("album", "Emma"), ("artist", "Jane Austen")]);
    // The first part arrives last.
    mp3(&dir, "Parts/1.mp3", 4, &[("album", "Holes"), ("track", "1")]);
    lib.rescan().unwrap();
    let now = [("Dune".into(), true, true), ("Emma".into(), false, false), ("Holes".into(), false, true)];
    assert_eq!(shown(&lib), now);
    assert_eq!(find(&lib, "Holes").files.len(), 3);

    std::fs::rename(dir.0.join("Current/01.mp3"), dir.0.join("Current/02.mp3")).unwrap();
    mp3(&dir, "Current/01.mp3", 3, &[("title", "Emma"), ("artist", "Jane Austen"), ("album", "Emma"), ("composer", "Someone")]);
    std::fs::rename(dir.0.join("Current/02.mp3"), dir.path("Before/02.mp3")).unwrap();
    lib.rescan().unwrap();
    assert_eq!(lib.entries().unwrap().iter().filter(|e| e.title == "Emma" && !e.missing).count(), 2, "both are here");

    // The next one of a series may be meant, so it asks.
    mp3(&dir, "Current/01.mp3", 9, &[("album", "Emma and Other Stories"), ("artist", "Jane Austen")]);
    lib.rescan().unwrap();
    assert!(lib.questions().unwrap().iter().any(|(a, b)| a.title != b.title));
}

#[test]
fn taking_a_folder_out_while_it_is_read() {
    let dir = Folder::new();
    mp3(&dir, "books/1.mp3", 1, &[]);
    let db = dir.path("library.db");
    let mut lib = Library::open(&db).unwrap();
    lib.add_folder(&dir.0.join("books")).unwrap();
    let other = Library::open(&db).unwrap();
    lib.rescan_with(|_, _| other.remove_folder(&dir.0.join("books")).unwrap()).unwrap();
    assert!(lib.entries().unwrap().is_empty());
    lib.add_folder(&dir.0.join("books")).unwrap();
    assert_eq!(lib.rescan().unwrap().books, 1);
}

#[test]
fn a_library_from_an_older_version() {
    let dir = Folder::new();
    mp3(&dir, "Books/1.mp3", 9, &[("album", "Dune"), ("artist", "Frank Herbert")]);
    let file = dir.path("library.db");
    let mut lib = Library::open(&file).unwrap();
    lib.add_folder(&dir.path("Books")).unwrap();
    lib.rescan().unwrap();
    let book = books(&lib).remove(0);
    listen(&lib, &book, 1500);
    drop(lib);
    let old = rusqlite::Connection::open(&file).unwrap();
    old.execute_batch("DROP TABLE cover; CREATE TABLE cover (old TEXT); PRAGMA user_version = 2;").unwrap();
    drop(old);

    let mut lib = Library::open(&file).unwrap();
    lib.rescan().unwrap();
    assert_eq!(books(&lib), std::slice::from_ref(&book));
    assert_eq!(lib.resume(&book).unwrap().unwrap().position_ms, 1500);
    lib.thumb(&book.audio_id).unwrap();
}

/// Android's way to files. Here the address simply holds the real path.
struct Addresses;

impl Disk for Addresses {
    fn list(&self, folder: &str) -> std::io::Result<Vec<Item>> {
        let item = |e: std::fs::DirEntry| {
            let m = e.metadata().unwrap();
            Item { name: e.file_name(), folder: m.is_dir(), stat: Some((m.len() as i64, 1)) }
        };
        Ok(std::fs::read_dir(real(folder))?.flatten().map(item).collect())
    }

    fn open(&self, path: &str) -> std::io::Result<std::fs::File> {
        std::fs::File::open(real(path))
    }
}

fn real(address: &str) -> &str {
    address.strip_prefix("content://test").unwrap()
}

#[test]
fn addresses_instead_of_paths() {
    let dir = Folder::new();
    for (name, tone) in [("Dune/CD 1/01.mp3", 1), ("Dune/CD 1/02.mp3", 2), ("Dune/CD 2/01.mp3", 3), ("Emma.mp3", 4)] {
        mp3(&dir, name, tone, &[]);
    }
    let picture = image::RgbImage::from_pixel(40, 40, image::Rgb([200, 30, 30]));
    picture.save(dir.path("Dune/cover.png")).unwrap();
    let normal = library(&dir.0);

    reach(Box::new(Addresses));
    let root = format!("content://test{}", dir.0.display());
    let mut lib = Library::in_memory().unwrap();
    lib.add_folder(Path::new(&root)).unwrap();
    let scan = lib.rescan().unwrap();
    assert_eq!((scan.files_read, scan.books, scan.unreadable.len()), (4, 2, 0));
    assert_eq!(lib.entries().unwrap(), normal.entries().unwrap());
    for (book, same) in books(&lib).iter().zip(books(&normal)) {
        assert_eq!((&book.title, &book.chapters), (&same.title, &same.chapters));
        assert!(book.files.iter().all(|f| f.path.to_str().unwrap().starts_with(&root)));
        assert_eq!(lib.thumb(&book.audio_id).unwrap().is_some(), book.title == "Dune");
    }
    assert!(!lib.rescan().unwrap().changed);
}
