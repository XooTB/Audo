//! What the Android app sees of the core. The Kotlin side of all this is generated.
//! Lengths and positions are in milliseconds.

use audo_core as core;
use audo_core::{Library, Listening};
use std::os::fd::FromRawFd;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

uniffi::setup_scaffolding!();

#[derive(Debug, uniffi::Error)]
pub enum Trouble {
    Because { why: String },
}

type Done<T> = Result<T, Trouble>;

impl std::fmt::Display for Trouble {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let Trouble::Because { why } = self;
        f.write_str(why)
    }
}

impl From<core::Error> for Trouble {
    fn from(e: core::Error) -> Self {
        Trouble::Because { why: e.to_string() }
    }
}

impl From<uniffi::UnexpectedUniFFICallbackError> for Trouble {
    fn from(e: uniffi::UnexpectedUniFFICallbackError) -> Self {
        Trouble::Because { why: e.reason }
    }
}

/// How the app reaches the files of a folder that was chosen.
#[uniffi::export(with_foreign)]
pub trait Files: Send + Sync {
    fn list(&self, folder: String) -> Done<Vec<Item>>;
    /// An open file descriptor, which the core closes.
    fn open(&self, path: String) -> Done<i32>;
}

#[derive(uniffi::Record)]
pub struct Item {
    pub name: String,
    pub folder: bool,
    pub size: i64,
    pub modified: i64,
}

struct Reach(Arc<dyn Files>);

fn io(e: Trouble) -> std::io::Error {
    std::io::Error::other(e.to_string())
}

impl core::Disk for Reach {
    fn list(&self, folder: &str) -> std::io::Result<Vec<core::Item>> {
        let items = self.0.list(folder.into()).map_err(io)?;
        let item = |i: Item| core::Item { name: i.name.into(), folder: i.folder, stat: Some((i.size, i.modified)) };
        Ok(items.into_iter().map(item).collect())
    }

    fn open(&self, path: &str) -> std::io::Result<std::fs::File> {
        let fd = self.0.open(path.into()).map_err(io)?;
        // SAFETY: the app detached it, so it belongs to nobody else.
        Ok(unsafe { std::fs::File::from_raw_fd(fd) })
    }
}

/// Hears how far reading the files is.
#[uniffi::export(with_foreign)]
pub trait Progress: Send + Sync {
    fn read(&self, files: i64, of: i64);
}

#[derive(Clone, uniffi::Record)]
pub struct Entry {
    pub audio_id: String,
    pub title: String,
    pub author: Option<String>,
    pub narrator: Option<String>,
    pub duration: i64,
    pub missing: bool,
    /// From 0 to 1, once it was played.
    pub progress: Option<f64>,
    pub last_played: Option<i64>,
    pub finished: bool,
}

impl From<&core::Entry> for Entry {
    fn from(e: &core::Entry) -> Self {
        Entry {
            audio_id: e.audio_id.clone(),
            title: e.title.clone(),
            author: e.author.clone(),
            narrator: e.narrator.clone(),
            duration: e.duration_ms as i64,
            missing: e.missing,
            progress: e.progress,
            last_played: e.last_played,
            finished: e.finished,
        }
    }
}

#[derive(uniffi::Record)]
pub struct Scan {
    pub changed: bool,
    pub books: i64,
    /// Files that can't be used, and why.
    pub unreadable: Vec<String>,
}

#[derive(uniffi::Record)]
pub struct Book {
    pub audio_id: String,
    pub title: String,
    pub author: Option<String>,
    pub narrator: Option<String>,
    pub duration: i64,
    pub files: Vec<BookFile>,
    pub chapters: Vec<Chapter>,
}

#[derive(uniffi::Record)]
pub struct BookFile {
    pub path: String,
    pub duration: i64,
}

#[derive(uniffi::Record)]
pub struct Chapter {
    pub title: String,
    pub start: i64,
}

impl From<&core::Book> for Book {
    fn from(b: &core::Book) -> Self {
        let file = |f: &core::BookFile| BookFile { path: f.path.to_string_lossy().into(), duration: f.duration_ms as i64 };
        Book {
            audio_id: b.audio_id.clone(),
            title: b.title.clone(),
            author: b.author.clone(),
            narrator: b.narrator.clone(),
            duration: b.duration_ms as i64,
            files: b.files.iter().map(file).collect(),
            chapters: b.chapters.iter().map(|c| Chapter { title: c.title.clone(), start: c.start_ms as i64 }).collect(),
        }
    }
}

#[derive(uniffi::Record)]
pub struct Opened {
    pub book: Book,
    pub position: i64,
    pub speed: f64,
}

#[derive(uniffi::Record)]
pub struct Picture {
    pub width: i32,
    pub height: i32,
    /// Four bytes per pixel, row by row.
    pub rgba: Vec<u8>,
    /// Of the field behind the cover, and of the words on it, as 0xAARRGGBB. Only small covers know it.
    pub field: Option<i32>,
    pub words: Option<i32>,
}

fn picture(p: core::Picture, color: Option<core::Rgb>) -> Picture {
    let number = |[r, g, b]: core::Rgb| i32::from_be_bytes([255, r, g, b]);
    Picture {
        width: p.width as i32,
        height: p.height as i32,
        rgba: p.rgb.as_chunks::<3>().0.iter().flat_map(|[r, g, b]| [*r, *g, *b, 255]).collect(),
        field: color.map(number),
        words: color.map(|c| number(core::words_on(c))),
    }
}

#[derive(uniffi::Record)]
pub struct Bookmark {
    pub id: String,
    pub position: i64,
    pub note: String,
}

/// A place where listening stopped.
#[derive(uniffi::Record)]
pub struct Stop {
    pub position: i64,
    pub at: i64,
    pub listened: i64,
}

/// Two copies that may be the same book.
#[derive(uniffi::Record)]
pub struct Question {
    pub a: Copy,
    pub b: Copy,
}

#[derive(uniffi::Record)]
pub struct Copy {
    pub audio_id: String,
    pub title: String,
    pub about: Vec<String>,
    pub duration: i64,
}

impl From<core::Copy> for Copy {
    fn from(c: core::Copy) -> Self {
        let narrator = c.narrator.map(|n| format!("read by {n}"));
        Copy {
            audio_id: c.audio_id,
            title: c.title,
            about: c.author.into_iter().chain(narrator).collect(),
            duration: c.duration_ms as i64,
        }
    }
}

/// The open book, and the session being recorded.
struct Open {
    book: core::Book,
    listening: Option<Listening>,
    /// The place was picked by hand since the last listening.
    picked: Option<Listening>,
}

#[derive(uniffi::Object)]
pub struct Core {
    path: PathBuf,
    lib: Mutex<Library>,
    /// Making covers takes long, so they have a connection of their own.
    aside: Mutex<Library>,
    open: Mutex<Option<Open>>,
    /// What `search` looks through: the entries last given out.
    entries: Mutex<Vec<core::Entry>>,
}

fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Core {
    fn with_open<T>(&self, run: impl FnOnce(&Library, &mut Open) -> core::Result<T>) -> Done<T> {
        let (lib, mut open) = (lock(&self.lib), lock(&self.open));
        Ok(run(&lib, open.as_mut().ok_or(Trouble::Because { why: "no book is open".into() })?)?)
    }
}

#[uniffi::export]
impl Core {
    #[uniffi::constructor]
    pub fn new(path: String, files: Arc<dyn Files>) -> Done<Self> {
        core::reach(Box::new(Reach(files)));
        let path = PathBuf::from(path);
        let (lib, aside) = (Mutex::new(Library::open(&path)?), Mutex::new(Library::open(&path)?));
        Ok(Core { path, lib, aside, open: Mutex::default(), entries: Mutex::default() })
    }

    pub fn folders(&self) -> Done<Vec<String>> {
        Ok(lock(&self.lib).folders()?.into_iter().map(|p| p.to_string_lossy().into()).collect())
    }

    pub fn add_folder(&self, path: &str) -> Done<()> {
        Ok(lock(&self.lib).add_folder(Path::new(path))?)
    }

    pub fn remove_folder(&self, path: &str) -> Done<()> {
        Ok(lock(&self.lib).remove_folder(Path::new(path))?)
    }

    /// Takes long, so call it aside.
    pub fn rescan(&self, progress: Arc<dyn Progress>) -> Done<Scan> {
        let scan = Library::open(&self.path)?.rescan_with(|done, all| progress.read(done as i64, all as i64))?;
        let unreadable = scan.unreadable.iter().map(|(path, why)| format!("{}: {why}", path.display())).collect();
        Ok(Scan { changed: scan.changed, books: scan.books as i64, unreadable })
    }

    pub fn entries(&self) -> Done<Vec<Entry>> {
        let entries = lock(&self.lib).entries()?;
        let out = entries.iter().map(Entry::from).collect();
        *lock(&self.entries) = entries;
        Ok(out)
    }

    pub fn search(&self, query: &str) -> Vec<Entry> {
        core::search(&lock(&self.entries), query).into_iter().map(Entry::from).collect()
    }

    pub fn thumb(&self, audio_id: &str) -> Done<Option<Picture>> {
        Ok(lock(&self.aside).thumb(audio_id)?.map(|t| picture(t.picture, t.color)))
    }

    /// The whole cover, at most `max` pixels on a side.
    pub fn cover(&self, audio_id: &str, max: i32) -> Done<Option<Picture>> {
        let book = lock(&self.aside).book(audio_id)?;
        Ok(core::picture(&book, max.max(1) as u32).map(|p| picture(p, None)))
    }

    /// With the title, author and chapters it has now.
    pub fn book(&self, audio_id: &str) -> Done<Book> {
        Ok(Book::from(&lock(&self.aside).book(audio_id)?))
    }

    /// Asks Open Library for what the files don't say. True if that brought something.
    pub fn look_up(&self, audio_id: &str) -> Done<bool> {
        let lib = Library::open(&self.path)?; // it may wait for the network
        Ok(lib.look_up(audio_id, core::OPEN_LIBRARY)?)
    }

    pub fn setting(&self, key: &str) -> Option<String> {
        lock(&self.lib).setting(key)
    }

    pub fn set_setting(&self, key: &str, value: Option<String>) -> Done<()> {
        Ok(lock(&self.lib).set_setting(key, value.as_deref())?)
    }

    pub fn set_finished(&self, audio_id: &str, finished: bool) -> Done<()> {
        Ok(lock(&self.lib).set_finished(audio_id, finished)?)
    }

    pub fn questions(&self) -> Done<Vec<Question>> {
        let questions = lock(&self.lib).questions()?;
        Ok(questions.into_iter().map(|(a, b)| Question { a: a.into(), b: b.into() }).collect())
    }

    pub fn answer(&self, a: &str, b: &str, same: bool) -> Done<()> {
        Ok(lock(&self.lib).answer(a, b, same)?)
    }

    /// Gets a book ready. Everything below is about this one.
    pub fn open(&self, audio_id: &str) -> Done<Opened> {
        let lib = lock(&self.lib);
        let book = lib.book(audio_id)?;
        let position = lib.resume(&book)?.map_or(0, |r| r.position_ms);
        let opened = Opened { book: Book::from(&book), position: position as i64, speed: lib.speed(audio_id)? };
        *lock(&self.open) = Some(Open { book, listening: None, picked: None });
        Ok(opened)
    }

    /// Call when playback starts. Gives the place to start at, which may be a little earlier.
    pub fn start(&self, position: i64) -> Done<i64> {
        self.with_open(|lib, open| {
            let mut from = position as u64;
            // Still where the last session ended? Then step back a little, or start over at the end.
            if let Some(resume) = lib.resume(&open.book)?.filter(|r| r.place_ms.abs_diff(from) < 1000) {
                from = resume.position_ms;
            }
            open.picked = None;
            open.listening = Some(lib.start_listening(&open.book, from)?);
            Ok(from as i64)
        })
    }

    /// Call every few seconds while playing.
    pub fn keep(&self, position: i64) -> Done<()> {
        self.with_open(|lib, open| {
            match &mut open.listening {
                Some(listening) => lib.keep_listening(listening, &open.book, position as u64)?,
                none => *none = Some(lib.start_listening(&open.book, position as u64)?), // starting had failed
            }
            Ok(())
        })
    }

    /// Call when playback stops.
    pub fn stop(&self, position: i64) -> Done<()> {
        self.with_open(|lib, open| match open.listening.take() {
            Some(listening) => lib.stop_listening(listening, &open.book, position as u64),
            None => Ok(()),
        })
    }

    /// Call before going to another place.
    pub fn go(&self, from: i64, to: i64) -> Done<()> {
        self.with_open(|lib, open| {
            match &mut open.listening {
                Some(listening) => lib.jump(listening, &open.book, from as u64, to as u64)?,
                None => open.picked = Some(lib.pick(open.picked.take(), &open.book, to as u64)?),
            }
            Ok(())
        })
    }

    pub fn set_speed(&self, speed: f64) -> Done<()> {
        self.with_open(|lib, open| lib.set_speed(&open.book.audio_id, speed))
    }

    pub fn bookmarks(&self) -> Done<Vec<Bookmark>> {
        self.with_open(|lib, open| {
            let book = &open.book;
            let mark = |b: core::Bookmark| Bookmark { position: book.find(&b.place).0 as i64, id: b.id, note: b.note };
            Ok(lib.bookmarks(book)?.into_iter().map(mark).collect())
        })
    }

    /// Gives its id.
    pub fn add_bookmark(&self, position: i64, note: &str) -> Done<String> {
        self.with_open(|lib, open| Ok(lib.add_bookmark(&open.book, position as u64, note)?.id))
    }

    pub fn set_note(&self, id: &str, note: &str) -> Done<()> {
        self.with_open(|lib, open| match lib.bookmarks(&open.book)?.iter().find(|b| b.id == id) {
            Some(mark) => lib.set_note(mark, note),
            None => Err("this bookmark is gone".into()),
        })
    }

    pub fn delete_bookmark(&self, id: &str) -> Done<()> {
        Ok(lock(&self.lib).delete_bookmark(id)?)
    }

    /// The places where listening stopped, latest first.
    pub fn history(&self) -> Done<Vec<Stop>> {
        self.with_open(|lib, open| {
            let sessions = lib.sessions(&open.book.audio_id)?;
            let stop = |s: &core::Session| Stop {
                position: open.book.find(&s.place).0 as i64,
                at: s.ended_at,
                listened: s.listened_ms as i64,
            };
            Ok(sessions.iter().filter(|s| s.listened_ms > 0).take(100).map(stop).collect())
        })
    }
}
