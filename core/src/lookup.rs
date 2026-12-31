//! Fills in a missing author or cover from Open Library. Only gaps are filled, and only if the
//! answer is clear. It stays a guess, so it is never synced and never used to join books.
//!
//! Open Library wants to be asked for a person, not for whole libraries at once. So this is for
//! the one book somebody opens, and each book is asked about once.

use crate::matching::{Alike, alike};
use crate::{Book, Library, Result, art};
use rusqlite::{OptionalExtension, params};
use serde::Deserialize;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub(crate) const TABLES: &str = "
    CREATE TABLE IF NOT EXISTS found (
        audio_id TEXT PRIMARY KEY,
        title TEXT NOT NULL,                   -- asked about; another title is another question
        author TEXT, cover INTEGER NOT NULL) STRICT;";

/// Where to search, and where the covers are.
pub const OPEN_LIBRARY: [&str; 2] = ["https://openlibrary.org", "https://covers.openlibrary.org"];

/// Those who don't leave an address to write to may ask once a second.
const PAUSE: Duration = Duration::from_secs(1);

#[derive(Deserialize)]
struct Answer {
    docs: Vec<Work>,
}

#[derive(Deserialize)]
struct Work {
    title: String,
    #[serde(default)]
    author_name: Vec<String>,
    /// Can be -1.
    cover_i: Option<i64>,
}

impl Library {
    /// Looks for what this book lacks, and says whether that changed anything. Call this away
    /// from the UI. Fails when offline, and then the next call asks again.
    pub fn look_up(&self, audio_id: &str, [search, covers]: [&str; 2]) -> Result<bool> {
        let book = self.book(audio_id)?;
        let asked = "SELECT 1 FROM found WHERE audio_id = ? AND title = ?";
        if self.db.query_row(asked, [audio_id, &book.title], |_| Ok(())).optional()?.is_some() {
            return Ok(false);
        }
        // A cover found under another title may be the wrong one.
        let old = "DELETE FROM cover WHERE audio_id = ?1 AND EXISTS (SELECT 1 FROM found WHERE audio_id = ?1 AND cover)";
        self.db.execute(old, [audio_id])?;
        self.thumb(audio_id)?;
        let bare = "SELECT 1 FROM cover WHERE audio_id = ? AND jpeg IS NULL";
        let bare = self.db.query_row(bare, [audio_id], |_| Ok(())).optional()?.is_some();
        if book.author.is_some() && !bare {
            return Ok(false);
        }

        let title = without_brackets(&book.title);
        let mut query = vec![("title", title.as_str()), ("fields", "title,author_name,cover_i"), ("limit", "20")];
        query.extend(book.author.as_deref().map(|a| ("author", a)));
        let answer = get(&format!("{search}/search.json"), &query)?.ok_or("Open Library has no search")?;
        let works = clear(serde_json::from_slice::<Answer>(&answer)?.docs, &title, book.author.as_deref());

        let author = works.first().filter(|_| book.author.is_none()).map(|w| w.author_name.join(", "));
        let mut cover = false;
        if let (true, Some(id), Some(path)) =
            (bare, works.iter().find_map(|w| w.cover_i.filter(|i| *i > 0)), self.found_cover(audio_id))
            && let Some(image) = get(&format!("{covers}/b/id/{id}-L.jpg"), &[("default", "false")])?
            && art::decode(&image).is_some()
        {
            std::fs::create_dir_all(path.parent().unwrap())?;
            std::fs::write(path, image)?;
            cover = true;
        }
        let tx = self.db.unchecked_transaction()?;
        tx.execute("INSERT OR REPLACE INTO found VALUES (?, ?, ?, ?)", params![audio_id, book.title, author, cover])?;
        if cover {
            tx.execute("DELETE FROM cover WHERE audio_id = ?", [audio_id])?;
        }
        tx.commit()?;
        Ok(cover || author.is_some())
    }

    /// Adds what was found to what the files say.
    pub(crate) fn fill_gaps(&self, book: &mut Book) -> Result<()> {
        let found = "SELECT author, cover FROM found WHERE audio_id = ? AND title = ?";
        let found = self.db.query_row(found, [&book.audio_id, &book.title], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
        if let Some((author, cover)) = found {
            book.author = book.author.take().or(author);
            book.images.extend(self.found_cover(&book.audio_id).filter(|_| cover));
        }
        Ok(())
    }

    /// Beside the database. None if that is only in memory.
    fn found_cover(&self, audio_id: &str) -> Option<PathBuf> {
        let db = self.db.path().filter(|p| !p.is_empty())?;
        Some(PathBuf::from(db).with_file_name("covers").join(format!("{audio_id}.jpg")))
    }
}

/// "Emma (Unabridged) [2015]" is known as "Emma".
fn without_brackets(title: &str) -> String {
    let mut depth = 0;
    let mut out = String::new();
    for c in title.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = (depth - 1).max(0),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    if out.trim().is_empty() { title.into() } else { out.trim().into() }
}

/// Those that are this book, or none if that isn't certain.
fn clear(mut works: Vec<Work>, title: &str, author: Option<&str>) -> Vec<Work> {
    works.retain(|w| !w.author_name.is_empty() && alike(Some(&w.title), Some(title)) == Alike::Equal);
    match author {
        Some(author) => works.retain(|w| w.author_name.iter().any(|a| alike(Some(a), Some(author)) != Alike::No)),
        // Different books often share a title.
        None => {
            let same = |a: &Work, b: &Work| a.author_name.iter().any(|a| b.author_name.contains(a));
            if works.iter().any(|w| !same(&works[0], w)) {
                works.clear();
            }
        }
    }
    works
}

/// None if there is no such thing.
fn get(url: &str, query: &[(&str, &str)]) -> Result<Option<Vec<u8>>> {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(last) = *last {
            std::thread::sleep((last + PAUSE).saturating_duration_since(Instant::now()));
        }
        *last = Some(Instant::now());
    }
    // An address to write to belongs into the name, once there is a public one.
    let config = ureq::Agent::config_builder().user_agent("audiobook-player").http_status_as_error(false);
    let config = config.https_only(url.starts_with("https:")).timeout_global(Some(Duration::from_secs(20)));
    let request = config.build().new_agent().get(url).query_pairs(query.iter().copied());
    let mut response = request.call()?;
    match response.status().as_u16() {
        200 => Ok(Some(response.body_mut().with_config().limit(10 << 20).read_to_vec()?)),
        404 => Ok(None),
        status => Err(format!("Open Library answered {status}").into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn work(title: &str, authors: &[&str]) -> Work {
        Work { title: title.into(), author_name: authors.iter().map(|a| a.to_string()).collect(), cover_i: None }
    }

    #[test]
    fn only_clear_answers_count() {
        let count = |works: Vec<Work>, title: &str, author| clear(works, title, author).len();
        let emma = || vec![work("Emma", &["Jane Austen"]), work("Emma", &["Jane Austen", "A. Helper"])];
        assert_eq!(count(emma(), "Emma", None), 2);
        assert_eq!(count(emma(), "Emma", Some("Austen, Jane")), 2);
        assert_eq!(count(emma(), "Emma", Some("Alexander McCall Smith")), 0);
        assert_eq!(count(emma(), "Emma 2", None), 0);
        let mut two = emma();
        two.push(work("Emma", &["Alexander McCall Smith"]));
        assert_eq!(count(two, "Emma", None), 0, "nobody knows which one it is");
        assert_eq!(count(vec![work("Emma", &[]), work("Emma's Diary", &["B"])], "Emma", None), 0);
    }

    #[test]
    fn brackets_are_not_part_of_the_title() {
        assert_eq!(without_brackets("Emma (Unabridged) [2015]"), "Emma");
        assert_eq!(without_brackets("(Untitled)"), "(Untitled)");
        assert_eq!(without_brackets("Emma) and (more"), "Emma and");
    }
}
