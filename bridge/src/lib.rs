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

/// Why something with the server didn't work. Its message is for people.
#[derive(Debug, uniffi::Error)]
#[uniffi(flat_error)]
pub enum Refusal {
    Offline,
    /// This device was signed out, here or from another one.
    SignedOut,
    Other(core::Problem),
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Refusal::Offline => core::Problem::Offline.fmt(f),
            Refusal::SignedOut => core::Problem::SignedOut.fmt(f),
            Refusal::Other(problem) => problem.fmt(f),
        }
    }
}

impl From<core::Problem> for Refusal {
    fn from(problem: core::Problem) -> Self {
        match problem {
            core::Problem::Offline => Refusal::Offline,
            core::Problem::SignedOut => Refusal::SignedOut,
            other => Refusal::Other(other),
        }
    }
}

impl From<core::Error> for Refusal {
    fn from(e: core::Error) -> Self {
        core::Problem::from(e).into()
    }
}

type Answer<T> = Result<T, Refusal>;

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

/// What listening on another device means for this one.
#[derive(uniffi::Enum)]
pub enum News {
    Nothing,
    /// Nothing is playing, so go there.
    Follow {
        position: i64,
    },
    /// It plays there now, so stop here.
    TakenOver,
    /// It got here, but going there unasked would be wrong.
    Offer {
        position: i64,
    },
}

/// Where people get an account, unless they name a server of their own.
// shortcut: set when building, until the public server has an address.
const SERVER: Option<&str> = option_env!("AUDO_SERVER");

/// Someone who just proved who they are.
#[derive(uniffi::Record)]
pub struct SignedIn {
    pub server: String,
    /// Belongs in the system's keychain.
    pub token: String,
    /// The same person always has the same one.
    pub person: String,
    pub email: String,
}

fn signed_in(server: &core::Server, who: core::SignedIn) -> SignedIn {
    SignedIn { server: server.address().into(), token: who.token, person: who.account, email: who.email }
}

/// Mails a code, for a new account or a new password. This and all below waits for the network, so call it aside.
#[uniffi::export]
pub fn send_code(server: &str, email: &str) -> Answer<()> {
    Ok(core::Server::new(server)?.send_code(email)?)
}

#[uniffi::export]
pub fn set_password(server: &str, email: &str, code: &str, password: &str, device: &str) -> Answer<SignedIn> {
    let server = core::Server::new(server)?;
    Ok(signed_in(&server, server.set_password(email, code, password, device)?))
}

#[uniffi::export]
pub fn sign_in(server: &str, email: &str, password: &str, device: &str) -> Answer<SignedIn> {
    let server = core::Server::new(server)?;
    Ok(signed_in(&server, server.sign_in(email, password, device)?))
}

#[derive(uniffi::Record)]
pub struct Device {
    pub id: i64,
    pub name: String,
    pub seen_at: i64,
    /// The one asking.
    pub this: bool,
}

/// An account on a server. Everything here waits for the network, so call it aside.
#[derive(uniffi::Object)]
pub struct Account {
    path: PathBuf,
    account: core::Account,
}

#[uniffi::export]
impl Account {
    /// Sends what changed here and takes in what changed elsewhere. True if there was any of that.
    pub fn sync(&self) -> Answer<bool> {
        Ok(Library::open(&self.path)?.sync(&self.account)?)
    }

    /// Waits up to a minute for something to change elsewhere, and takes it in.
    pub fn listen(&self) -> Answer<bool> {
        Ok(Library::open(&self.path)?.listen(&self.account)?)
    }

    pub fn devices(&self) -> Answer<Vec<Device>> {
        let device = |d: core::Device| Device { id: d.id, name: d.name, seen_at: d.seen_at, this: d.this };
        Ok(self.account.devices()?.into_iter().map(device).collect())
    }

    pub fn remove_device(&self, id: i64) -> Answer<()> {
        Ok(self.account.remove_device(id)?)
    }

    pub fn sign_out(&self) -> Answer<()> {
        Ok(self.account.sign_out()?)
    }

    /// Everything the server knows about the person, as text to save.
    pub fn export(&self) -> Answer<String> {
        Ok(self.account.export()?)
    }

    /// Deletes everything on the server. This device keeps its history.
    pub fn delete_everything(&self) -> Answer<()> {
        Ok(Library::open(&self.path)?.delete_account(&self.account)?)
    }
}

/// The open book, and the session being recorded.
struct Open {
    book: core::Book,
    listening: Option<Listening>,
    /// The place was picked by hand since the last listening.
    picked: Option<Listening>,
    /// When the latest listening ended that the place here takes into account.
    seen: i64,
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
        let (position, seen) = lib.resume(&book)?.map_or((0, 0), |r| (r.position_ms, r.ended_at));
        let opened = Opened { book: Book::from(&book), position: position as i64, speed: lib.speed(audio_id)? };
        *lock(&self.open) = Some(Open { book, listening: None, picked: None, seen });
        Ok(opened)
    }

    /// Call when playback starts. Gives the place to start at, which may be a little earlier.
    pub fn start(&self, position: i64) -> Done<i64> {
        self.with_open(|lib, open| {
            let mut from = position as u64;
            // Still where the last session ended? Then step back a little, or start over at the end.
            if let Some(resume) = lib.resume(&open.book)? {
                if resume.place_ms.abs_diff(from) < 1000 {
                    from = resume.position_ms;
                }
                open.seen = resume.ended_at;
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
        self.with_open(|lib, open| {
            if let Some(listening) = open.listening.take() {
                lib.stop_listening(listening, &open.book, position as u64)?;
                open.seen = lib.resume(&open.book)?.map_or(0, |r| r.ended_at);
            }
            Ok(())
        })
    }

    /// Call when something arrived from other devices, with the place here.
    pub fn news(&self, position: i64, playing: bool) -> Done<News> {
        const FAR_MS: u64 = 60_000;
        self.with_open(|lib, open| {
            let Some(there) = lib.newer(&open.book, open.seen)? else { return Ok(News::Nothing) };
            open.seen = there.ended_at;
            if open.listening.as_ref().is_some_and(|l| there.playing && there.started_at > l.started_at()) {
                return Ok(News::TakenOver);
            }
            if !playing && open.picked.is_none() {
                return Ok(News::Follow { position: there.position_ms as i64 });
            }
            let far = there.place_ms.abs_diff(position as u64) > FAR_MS;
            Ok(if far { News::Offer { position: there.place_ms as i64 } } else { News::Nothing })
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

    /// The address of whoever's history this is, also after signing out.
    pub fn owner(&self) -> Option<String> {
        lock(&self.lib).owner()
    }

    /// The address to suggest for signing in, if there is one.
    pub fn suggested_server(&self) -> Option<String> {
        lock(&self.lib).setting("last_server").or(SERVER.map(Into::into))
    }

    /// Whether a server of one's own is the exception.
    pub fn has_public_server(&self) -> bool {
        SERVER.is_some()
    }

    /// Whether someone is signed in, as far as this device knows.
    pub fn expects_account(&self) -> bool {
        lock(&self.lib).setting("server").is_some()
    }

    /// The account of last time, with the token the app kept.
    pub fn account(&self, token: String) -> Option<Arc<Account>> {
        let lib = lock(&self.lib);
        let server = core::Server::new(&lib.setting("server")?).ok()?;
        Some(Arc::new(Account { path: self.path.clone(), account: lib.account(server, token)? }))
    }

    /// Call after signing in, and while nothing plays. Then open the book again: the history may be someone else's now.
    pub fn signed_in(&self, who: SignedIn) -> Answer<Arc<Account>> {
        let lib = lock(&self.lib);
        let server = core::Server::new(&who.server)?;
        lib.signed_in(&core::SignedIn { token: who.token.clone(), account: who.person.clone(), email: who.email })?;
        for key in ["server", "last_server"] {
            lib.set_setting(key, Some(server.address()))?;
        }
        let account = core::Account { server, token: who.token, person: who.person };
        Ok(Arc::new(Account { path: self.path.clone(), account }))
    }

    /// What was listened to stays on this device.
    pub fn forget_account(&self) -> Done<()> {
        Ok(lock(&self.lib).set_setting("server", None)?)
    }

    /// Whether something changed here that the server doesn't know yet.
    pub fn has_unsent(&self) -> Done<bool> {
        Ok(lock(&self.lib).has_unsent()?)
    }

    /// Starts signing in with Google: gives the address to open in the browser. Waits for the network.
    pub fn google(&self, server: &str) -> Answer<String> {
        let server = core::Server::new(server)?;
        if !server.has_google()? {
            return Err(core::Problem::Other("This server doesn't offer Google".into()).into());
        }
        let (url, secret) = server.google_link()?;
        // Kept in the library, as the system may close the app while the browser is open.
        lock(&self.lib).set_setting("google", Some(&format!("{secret} {}", server.address())))?;
        Ok(url)
    }

    /// The browser opened the app with this link. Waits for the network.
    pub fn google_back(&self, link: &str, device: &str) -> Answer<SignedIn> {
        let started = {
            let lib = lock(&self.lib);
            let started = lib.setting("google");
            lib.set_setting("google", None)?; // it works only once
            started
        };
        let started = started.ok_or(core::Problem::Cancelled)?;
        let (secret, address) = started.split_once(' ').ok_or(core::Problem::Cancelled)?;
        let server = core::Server::new(address)?;
        Ok(signed_in(&server, server.google_back(link, secret, device)?))
    }
}
