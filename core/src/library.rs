//! The library on this device. Files are only ever read; nothing here is lost when they vanish.

use crate::books::natural;
use crate::books::{Book, extension, group};
use crate::history::{Finished, newest};
use crate::matching::replaces;
use crate::{Copy, FileInfo, Result, Session, Verdict, art, compare, lookup, read_file, records, sync};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{ErrorKind, Read, Seek, SeekFrom};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::UNIX_EPOCH;

/// Raise when `read_file` or `group` starts giving different answers, so everything is read again.
const READER: i64 = 3;

const AUDIO: [&str; 8] = ["m4b", "m4a", "mp3", "aac", "opus", "ogg", "flac", "mp4"];
const IMAGES: [&str; 4] = ["jpg", "jpeg", "png", "webp"];

pub struct Library {
    pub(crate) db: Connection,
}

/// A line in the library list.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub book_id: String,
    /// The copy to play.
    pub audio_id: String,
    pub title: String,
    pub author: Option<String>,
    pub narrator: Option<String>,
    pub duration_ms: u64,
    /// Not on this device, or not any more.
    pub missing: bool,
    /// From 0 to 1, once it was played.
    pub progress: Option<f64>,
    pub last_played: Option<i64>,
    pub last_device: Option<String>,
    pub finished: bool,
}

/// What a rescan did.
#[derive(Debug, Default)]
pub struct Scan {
    pub files_read: usize,
    pub books: usize,
    /// Files that could not be used, and why.
    pub unreadable: Vec<(PathBuf, String)>,
    pub changed: bool,
}

/// What a person wrote where the files say nothing, or something wrong.
#[derive(Serialize, Deserialize)]
struct Details {
    audio_id: String,
    title: Option<String>,
    author: Option<String>,
}

struct OnDisk {
    path: PathBuf,
    size: i64,
    modified: i64,
}

/// A folder of the library as it is on the disk now.
struct Watched {
    root: PathBuf,
    audio: Vec<OnDisk>,
    images: Vec<PathBuf>,
    /// Stands for all of the above.
    seen: String,
    changed: bool,
}

impl Library {
    pub fn open(path: &Path) -> Result<Self> {
        Self::prepare(Connection::open(path)?)
    }

    pub fn in_memory() -> Result<Self> {
        Self::prepare(Connection::open_in_memory()?)
    }

    fn prepare(db: Connection) -> Result<Self> {
        db.busy_timeout(std::time::Duration::from_secs(10))?; // a scan may be running beside us
        db.pragma_update(None, "journal_mode", "wal")?;
        db.pragma_update(None, "synchronous", "normal")?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS folder (path TEXT PRIMARY KEY, seen TEXT) STRICT;
             CREATE TABLE IF NOT EXISTS file (
                path TEXT PRIMARY KEY, size INTEGER NOT NULL, modified INTEGER NOT NULL,
                info TEXT, error TEXT) STRICT;
             CREATE TABLE IF NOT EXISTS here (
                audio_id TEXT PRIMARY KEY, folder TEXT NOT NULL, first_file TEXT NOT NULL,
                missing INTEGER NOT NULL DEFAULT 0, book TEXT NOT NULL) STRICT;",
        )?;
        let reader: i64 = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if reader != READER {
            db.execute_batch("DELETE FROM file; UPDATE folder SET seen = NULL; DROP TABLE IF EXISTS cover;")?;
            db.pragma_update(None, "user_version", READER)?;
        }
        db.execute_batch(records::TABLES)?;
        db.execute_batch(art::TABLES)?;
        db.execute_batch(lookup::TABLES)?;
        db.execute_batch(sync::TABLES)?;
        Ok(Self { db })
    }

    pub fn folders(&self) -> Result<Vec<PathBuf>> {
        let mut q = self.db.prepare("SELECT path FROM folder ORDER BY path")?;
        let rows = q.query_map([], |r| r.get::<_, String>(0))?;
        Ok(rows.map(|r| r.map(PathBuf::from)).collect::<rusqlite::Result<_>>()?)
    }

    pub fn add_folder(&self, path: &Path) -> Result<()> {
        let path = path.canonicalize()?;
        self.db.execute("INSERT OR IGNORE INTO folder (path) VALUES (?)", [text(&path)?])?;
        Ok(())
    }

    /// Its books turn missing; their history stays. The next scan finds those that another folder has as well.
    pub fn remove_folder(&self, path: &Path) -> Result<()> {
        self.db.execute("UPDATE folder SET seen = NULL", [])?;
        self.db.execute("DELETE FROM folder WHERE path = ?", [text(path)?])?;
        self.db.execute("UPDATE here SET missing = 1 WHERE folder = ?", [text(path)?])?;
        Ok(())
    }

    /// One entry per book, however many copies of it there are, sorted by title.
    pub fn entries(&self) -> Result<Vec<Entry>> {
        let groups = self.groups()?;
        let mut here = HashMap::new();
        let mut q = self.db.prepare("SELECT audio_id, missing FROM here")?;
        for row in q.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, bool>(1)?)))? {
            let (audio_id, missing) = row?;
            here.insert(audio_id, missing);
        }
        // SQLite takes `body` from the row with the latest `ended_at`.
        let mut q = self.db.prepare(
            "SELECT body, max(body ->> 'ended_at') FROM record WHERE kind = 'session' AND body IS NOT NULL GROUP BY body ->> 'audio_id'",
        )?;
        let mut last: HashMap<String, Session> = HashMap::new();
        for body in q.query_map([], |r| r.get::<_, String>(0))? {
            if let Ok(s) = serde_json::from_str::<Session>(&body?) {
                last.insert(s.audio_id.clone(), s);
            }
        }
        let finished: HashMap<_, _> =
            records::all::<Finished>(&self.db, "finished")?.into_iter().map(|f| (f.id.clone(), f)).collect();

        let mut details = records::all::<Details>(&self.db, "details")?;
        details.sort_by_key(|d| d.changed_at); // so that the newest one stays
        let mut details: HashMap<_, _> =
            details.into_iter().map(|d| (group_of(&groups, &d.body.audio_id).to_string(), d.body)).collect();
        let mut found = HashMap::new();
        let mut q = self.db.prepare("SELECT audio_id, title, author FROM found WHERE author IS NOT NULL")?;
        for row in q.query_map([], |r| Ok(((r.get(0)?, r.get(1)?), r.get(2)?)))? {
            let (book, author): ((String, String), String) = row?;
            found.insert(book, author);
        }

        let mut books: HashMap<String, Vec<Copy>> = HashMap::new();
        for copy in records::all::<Copy>(&self.db, "copy")? {
            books.entry(group_of(&groups, &copy.body.audio_id).into()).or_default().push(copy.body);
        }
        let mut entries = vec![];
        for (book_id, mut copies) in books {
            let session = copies.iter().filter_map(|c| last.get(&c.audio_id)).max_by_key(|s| s.ended_at);
            let is_here = |c: &Copy| here.get(&c.audio_id) == Some(&false);
            // Play the copy that was playing, if it is here.
            copies.sort_by_key(|c| (!is_here(c), session.is_none_or(|s| s.audio_id != c.audio_id), c.audio_id.clone()));
            if session.is_none() && !copies.iter().any(|c| here.contains_key(&c.audio_id)) {
                continue; // never here and never played: only known through sync
            }
            let done = copies.iter().filter_map(|c| finished.get(&c.audio_id)).max_by_key(|f| f.changed_at);
            let c = copies.swap_remove(0);
            let missing = !is_here(&c);
            let own = details.remove(&book_id);
            let (title, author) = own.map_or((None, None), |d| (d.title, d.author));
            let asked = (c.audio_id, title.unwrap_or(c.title));
            let author = author.or(c.author).or_else(|| found.remove(&asked));
            let (audio_id, title) = asked;
            entries.push(Entry {
                missing,
                progress: session.map(|s| s.place.position_ms as f64 / s.place.duration_ms.max(1) as f64),
                last_played: session.map(|s| s.ended_at),
                last_device: session.map(|s| s.device.clone()),
                finished: done.is_some_and(|f| f.body.finished),
                book_id,
                audio_id,
                title,
                author,
                narrator: c.narrator,
                duration_ms: c.duration_ms,
            });
        }
        entries.sort_by_cached_key(|e| (sort_title(&e.title), e.audio_id.clone()));
        Ok(entries)
    }

    pub fn book(&self, audio_id: &str) -> Result<Book> {
        let json: String = self.db.query_row("SELECT book FROM here WHERE audio_id = ?", [audio_id], |r| r.get(0))?;
        let mut book: Book = serde_json::from_str(&json)?;
        if let Some(own) = newest(records::about::<Details>(&self.db, "details", &self.copies_of(audio_id)?)?) {
            book.title = own.title.unwrap_or(book.title);
            book.author = own.author.or(book.author);
        }
        self.fill_gaps(&mut book)?;
        Ok(book)
    }

    /// Overrules what the files say, on every device. The files stay as they are. Empty means:
    /// as in the files.
    pub fn set_details(&self, audio_id: &str, title: &str, author: &str) -> Result<()> {
        let json: String = self.db.query_row("SELECT book FROM here WHERE audio_id = ?", [audio_id], |r| r.get(0))?;
        let files: Book = serde_json::from_str(&json)?;
        let own =
            |text: &str, files: Option<&str>| Some(text.trim().to_string()).filter(|t| !t.is_empty() && Some(&**t) != files);
        let (title, author) = (own(title, Some(&files.title)), own(author, files.author.as_deref()));
        let shown = || self.book(audio_id).map(|b| (b.title, b.author));
        let before = shown()?;
        records::put(&self.db, "details", audio_id, &Details { audio_id: audio_id.into(), title, author })?;
        if shown()? != before {
            // What was looked up belongs to the old details, and the new ones may bring more.
            self.db.execute("DELETE FROM found WHERE audio_id = ?", [audio_id])?;
            self.db.execute("DELETE FROM cover WHERE audio_id = ?", [audio_id])?;
        }
        Ok(())
    }

    /// Pairs of copies the user should be asked about: "Same book?"
    pub fn questions(&self) -> Result<Vec<(Copy, Copy)>> {
        let groups = self.groups()?;
        let copies: HashMap<String, Copy> = records::all::<Copy>(&self.db, "copy")?.into_iter().map(|c| (c.id, c.body)).collect();
        let mut out = vec![];
        for link in records::all::<Link>(&self.db, "link")? {
            let Link { a, b, same } = link.body;
            if same.is_none()
                && group_of(&groups, &a) != group_of(&groups, &b)
                && let (Some(a), Some(b)) = (copies.get(&a), copies.get(&b))
            {
                out.push((a.clone(), b.clone()));
            }
        }
        Ok(out)
    }

    pub fn answer(&self, a: &str, b: &str, same: bool) -> Result<()> {
        link(&self.db, a, b, Some(same))
    }

    /// Undoes joining: this copy becomes a book of its own again, and stays one.
    pub fn separate(&self, audio_id: &str) -> Result<()> {
        for other in self.copies_of(audio_id)?.iter().filter(|c| *c != audio_id) {
            link(&self.db, audio_id, other, Some(false))?;
        }
        Ok(())
    }

    /// All copies of the book this copy belongs to, itself included.
    pub fn copies_of(&self, audio_id: &str) -> Result<Vec<String>> {
        let groups = self.groups()?;
        let book = group_of(&groups, audio_id);
        let mut copies: Vec<String> = groups.iter().filter(|(_, g)| *g == book).map(|(c, _)| c.clone()).collect();
        if copies.is_empty() {
            copies.push(audio_id.into());
        }
        Ok(copies)
    }

    /// Copies that are joined to others, each with the id of their book.
    fn groups(&self) -> Result<HashMap<String, String>> {
        let mut groups: HashMap<String, String> = HashMap::new();
        for link in records::all::<Link>(&self.db, "link")? {
            let Link { a, b, same } = link.body;
            if same != Some(true) {
                continue;
            }
            let (ga, gb) = (group_of(&groups, &a).to_string(), group_of(&groups, &b).to_string());
            let (keep, drop) = if ga < gb { (ga, gb) } else { (gb, ga) };
            groups.entry(a).or_insert_with(|| drop.clone());
            groups.entry(b).or_insert_with(|| drop.clone());
            for g in groups.values_mut().filter(|g| **g == drop) {
                g.clone_from(&keep);
            }
        }
        Ok(groups)
    }

    pub fn rescan(&mut self) -> Result<Scan> {
        self.rescan_with(|_, _| {})
    }

    /// Calls `progress` with the number of files read, and how many there are to read.
    pub fn rescan_with(&mut self, mut progress: impl FnMut(usize, usize)) -> Result<Scan> {
        let mut scan = Scan::default();
        let mut taken = HashSet::new();
        let mut folders = vec![];
        for root in self.folders()? {
            folders.push(self.look(root, &mut taken, &mut scan)?);
        }
        // Then all of them, since a book may have moved from one to another.
        scan.changed = folders.iter().any(|f| f.changed);
        if scan.changed {
            self.update(folders, &mut scan, &mut progress)?;
        } else {
            let mut q = self.db.prepare("SELECT path, error FROM file WHERE error IS NOT NULL")?;
            for row in q.query_map([], |r| Ok((r.get::<_, String>(0)?.into(), r.get(1)?)))? {
                let (path, why): (PathBuf, String) = row?;
                if taken.contains(&path) {
                    scan.unreadable.push((path, why));
                }
            }
        }
        scan.books = self.entries()?.iter().filter(|e| !e.missing).count();
        Ok(scan)
    }

    /// Lists what is in a watched folder, without opening any file.
    fn look(&self, root: PathBuf, taken: &mut HashSet<PathBuf>, scan: &mut Scan) -> Result<Watched> {
        let (mut audio, mut images) = (vec![], vec![]);
        walk(&root, &mut audio, &mut images, &mut scan.unreadable);
        audio.retain(|f| taken.insert(f.path.clone())); // one watched folder can lie inside another
        audio.sort_by(|a, b| a.path.cmp(&b.path));
        images.sort();
        let mut seen = blake3::Hasher::new();
        for f in &audio {
            seen.update(format!("{}\0{}\0{}\n", f.path.display(), f.size, f.modified).as_bytes());
        }
        for i in &images {
            seen.update(i.as_os_str().as_encoded_bytes());
        }
        let seen = seen.finalize().to_hex().to_string();
        let before: Option<String> =
            self.db.query_row("SELECT seen FROM folder WHERE path = ?", [text(&root)?], |r| r.get(0)).optional()?.flatten();
        Ok(Watched { changed: before.as_ref() != Some(&seen), root, audio, images, seen })
    }

    fn update(&mut self, folders: Vec<Watched>, scan: &mut Scan, progress: &mut dyn FnMut(usize, usize)) -> Result<()> {
        let mut known: HashMap<PathBuf, std::result::Result<FileInfo, String>> = HashMap::new();
        let mut fresh: Vec<&OnDisk> = vec![];
        {
            let mut q = self.db.prepare("SELECT info, error FROM file WHERE path = ? AND size = ? AND modified = ?")?;
            for f in folders.iter().flat_map(|f| &f.audio) {
                let row = q.query_row(params![text(&f.path)?, f.size, f.modified], |r| {
                    Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<String>>(1)?))
                });
                match row.optional()? {
                    Some((Some(info), _)) => drop(known.insert(f.path.clone(), Ok(serde_json::from_str(&info)?))),
                    Some((None, error)) => drop(known.insert(f.path.clone(), Err(error.unwrap_or_default()))),
                    None => fresh.push(f),
                }
            }
        }
        scan.files_read += fresh.len();
        let mut again = HashSet::new();
        for (i, f) in fresh.iter().enumerate() {
            progress(i, fresh.len());
            let (result, lasting) = read(&f.path);
            if lasting {
                // Kept one by one, so a first scan that is interrupted goes on where it was.
                let (info, error) = (result.as_ref().ok().map(serde_json::to_string).transpose()?, result.as_ref().err());
                self.db.execute(
                    "INSERT OR REPLACE INTO file VALUES (?, ?, ?, ?, ?)",
                    params![text(&f.path)?, f.size, f.modified, info, error],
                )?;
            } else {
                again.insert(f.path.as_path());
            }
            known.insert(f.path.clone(), result);
        }

        let read: HashSet<&Path> = fresh.iter().map(|f| f.path.as_path()).collect();
        let tx = self.db.transaction()?;
        let mut found = vec![];
        for f in &folders {
            let seen = (!f.audio.iter().any(|a| again.contains(a.path.as_path()))).then_some(&f.seen);
            if tx.execute("UPDATE folder SET seen = ? WHERE path = ?", params![seen, text(&f.root)?])? == 0 {
                continue; // taken out of the library while this was reading
            }
            let mut files = vec![];
            for f in &f.audio {
                match known.remove(&f.path) {
                    Some(Ok(info)) => files.push((f.path.clone(), info)),
                    Some(Err(why)) => scan.unreadable.push((f.path.clone(), why)),
                    None => {}
                }
            }
            let books = group(&f.root, files, &f.images);
            // shortcut: a new picture beside unchanged files shows up only when one of the files changes
            for book in books.iter().filter(|b| b.files.iter().any(|f| read.contains(f.path.as_path()))) {
                tx.execute("DELETE FROM cover WHERE audio_id = ?", [&book.audio_id])?;
            }
            found.push((text(&f.root)?, books));
        }
        store(&tx, found)?;
        Ok(tx.commit()?)
    }
}

/// Notes which books are here now, and recognises the new ones.
fn store(db: &Connection, found: Vec<(&str, Vec<Book>)>) -> Result<()> {
    let mut copies: Vec<Copy> = records::all::<Copy>(db, "copy")?.into_iter().map(|f| f.body).collect();
    let mut known: HashSet<String> = copies.iter().map(|c| c.audio_id.clone()).collect();
    let mut new = vec![];
    db.execute("UPDATE here SET missing = 1", [])?;
    for (root, books) in found {
        for book in books {
            db.execute(
                "INSERT INTO here VALUES (?1, ?2, ?3, 0, ?4)
                 ON CONFLICT DO UPDATE SET folder = ?2, first_file = ?3, missing = 0, book = ?4
                 WHERE missing", // the same audio twice is one copy, the first one found
                params![book.audio_id, root, text(&book.files[0].path)?, serde_json::to_string(&book)?],
            )?;
            records::put(db, "copy", &book.audio_id, &book.copy())?;
            if known.insert(book.audio_id.clone()) {
                new.push(book);
            }
        }
    }
    if new.is_empty() {
        return Ok(());
    }
    // A book whose files were replaced or added to stays the same book. But another book may
    // also have taken the place of one that is gone.
    let mut gone: HashMap<PathBuf, Copy> = HashMap::new();
    let mut q = db.prepare("SELECT book FROM here WHERE missing")?;
    for book in q.query_map([], |r| r.get::<_, String>(0))? {
        let book: Book = serde_json::from_str(&book?)?;
        let copy = book.copy();
        gone.extend(book.files.into_iter().map(|f| (f.path, copy.clone())));
    }
    for book in new {
        let copy = book.copy();
        let before = book.files.iter().filter_map(|f| gone.get(&f.path)).find(|old| replaces(&copy, old) != Verdict::Different);
        match before {
            Some(old) => guess(db, &old.audio_id, &copy.audio_id, (replaces(&copy, old) == Verdict::Same).then_some(true))?,
            None => recognise(db, &copy, &copies)?,
        }
        copies.push(copy);
    }
    Ok(())
}

/// Joins a new copy to a known book, or notes what to ask.
pub(crate) fn recognise(db: &Connection, new: &Copy, known: &[Copy]) -> Result<()> {
    let verdicts: Vec<(&Copy, Verdict)> = known.iter().map(|c| (c, compare(new, c))).collect();
    if let Some((same, _)) = verdicts.iter().find(|(_, v)| *v == Verdict::Same) {
        return guess(db, &same.audio_id, &new.audio_id, Some(true));
    }
    for (other, _) in verdicts.iter().filter(|(_, v)| *v == Verdict::Ask) {
        guess(db, &new.audio_id, &other.audio_id, None)?;
    }
    Ok(())
}

/// Whether two copies are the same book: yes, no, or a question still open. A book is every
/// copy reachable through yes. As one record per pair, answers from two devices never clash.
#[derive(Serialize, Deserialize)]
struct Link {
    a: String,
    b: String,
    same: Option<bool>,
}

impl Link {
    fn new(a: &str, b: &str, same: Option<bool>) -> (String, Link) {
        let (a, b) = if a < b { (a, b) } else { (b, a) };
        (format!("{a}/{b}"), Link { a: a.into(), b: b.into(), same })
    }
}

/// What the user decided.
fn link(db: &Connection, a: &str, b: &str, same: Option<bool>) -> Result<()> {
    let (id, link) = Link::new(a, b, same);
    records::put(db, "link", &id, &link)
}

/// What the app thinks.
fn guess(db: &Connection, a: &str, b: &str, same: Option<bool>) -> Result<()> {
    let (id, link) = Link::new(a, b, same);
    records::guess(db, "link", &id, &link)
}

/// The books of this device, as the records say it or, where they don't yet, as the files do.
pub(crate) fn copies_here(db: &Connection) -> Result<Vec<Copy>> {
    let mut q = db.prepare("SELECT book FROM here")?;
    let books = q.query_map([], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
    books.iter().map(|b| Ok(serde_json::from_str::<Book>(b)?.copy())).collect()
}

fn group_of<'a>(groups: &'a HashMap<String, String>, audio_id: &'a str) -> &'a str {
    groups.get(audio_id).map_or(audio_id, String::as_str)
}

/// "The Hobbit" goes under H, book 2 before book 10, and "Dune: Book One" before "Dune 2".
fn sort_title(title: &str) -> impl Ord + use<> {
    let lower = title.to_lowercase();
    let main = ["the ", "a ", "an "].iter().find_map(|article| lower.strip_prefix(article)).unwrap_or(&lower);
    let (name, rest) = main.split_once([':', '(']).unwrap_or((main, ""));
    (natural(name.trim()), natural(rest))
}

#[cfg(test)]
#[test]
fn title_order() {
    let mut titles = ["Dune 10", "The Hobbit", "Dune 2", "Emma", "Dune: Book One", "Dune (Unabridged)", "A Memory Called Empire"];
    titles.sort_by_cached_key(|t| sort_title(t));
    assert_eq!(
        titles,
        ["Dune: Book One", "Dune (Unabridged)", "Dune 2", "Dune 10", "Emma", "The Hobbit", "A Memory Called Empire"]
    );
}

/// Reads a file, and says whether the answer will be the same next time.
/// One at a time: reading several at once makes a hard disk more than twice as slow,
/// and saves an SSD a few seconds on the first scan only.
fn read(path: &Path) -> (std::result::Result<FileInfo, String>, bool) {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(e) => return (Err(e.to_string()), false),
    };
    let failed = AtomicBool::new(false);
    // One broken file must never stop the scan, not even through a bug in a parser.
    let result = catch_unwind(AssertUnwindSafe(|| read_file(Honest { file, failed: &failed })));
    let result = result.unwrap_or_else(|_| Err("the file is damaged".into())).map_err(|e| e.to_string());
    match failed.into_inner() {
        true => (Err(result.err().unwrap_or("the disk could not be read".into())), false),
        false => (result, true),
    }
}

/// Remembers if the disk failed, which parsers may hide or take for a damaged file.
struct Honest<'a> {
    file: fs::File,
    failed: &'a AtomicBool,
}

impl Read for Honest<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.file.read(buf).inspect_err(|e| self.failed.store(e.kind() != ErrorKind::Interrupted, Relaxed))
    }
}

impl Seek for Honest<'_> {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        self.file.seek(to)
    }
}

fn walk(dir: &Path, audio: &mut Vec<OnDisk>, images: &mut Vec<PathBuf>, unreadable: &mut Vec<(PathBuf, String)>) {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => return unreadable.push((dir.into(), e.to_string())),
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            unreadable.push((path, "the file name is not valid text".into()));
            continue;
        };
        if name.starts_with(['.', '$']) {
            continue; // hidden, or a Windows system folder
        }
        let ext = extension(&path);
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_dir() {
            walk(&path, audio, images, unreadable);
        } else if IMAGES.contains(&ext.as_str()) {
            images.push(path);
        } else if AUDIO.contains(&ext.as_str()) {
            match fs::metadata(&path) {
                Ok(m) => {
                    let modified =
                        m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos() as i64);
                    audio.push(OnDisk { path, size: m.len() as i64, modified });
                }
                Err(e) => unreadable.push((path, e.to_string())),
            }
        }
    }
}

fn text(path: &Path) -> Result<&str> {
    path.to_str().ok_or_else(|| "the path is not valid text".into())
}
