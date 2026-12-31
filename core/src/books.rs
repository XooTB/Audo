//! Turns a pile of files into books, each with its files in order and one list of chapters.
//! The rules are in DESIGN.md, section 3.

use crate::disk;
use crate::file::embedded_cover;
use crate::{Chapter, Copy, FileInfo};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Book {
    pub title: String,
    pub author: Option<String>,
    pub narrator: Option<String>,
    pub asin: Option<String>,
    pub duration_ms: u64,
    /// In playing order; never empty.
    pub files: Vec<BookFile>,
    /// Starting from the beginning of the book, the first always at 0; never empty.
    pub chapters: Vec<Chapter>,
    pub audio_id: String,
    /// Pictures lying next to the files, best first, for books with no cover inside.
    pub images: Vec<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BookFile {
    pub path: PathBuf,
    pub duration_ms: u64,
}

impl Book {
    pub fn copy(&self) -> Copy {
        Copy {
            audio_id: self.audio_id.clone(),
            title: self.title.clone(),
            author: self.author.clone(),
            narrator: self.narrator.clone(),
            asin: self.asin.clone(),
            duration_ms: self.duration_ms,
        }
    }
}

pub fn cover(book: &Book) -> Option<Vec<u8>> {
    let inside = disk::open(&book.files[0].path).ok().and_then(embedded_cover);
    inside.or_else(|| book.images.iter().find_map(|path| disk::read(path).ok()))
}

type File = (PathBuf, FileInfo);

pub(crate) fn group(root: &Path, files: Vec<File>, images: &[PathBuf]) -> Vec<Book> {
    // One group per folder, with "CD 1" and "CD 2" counted as the same folder. Files of
    // different types are different copies, so they are never joined.
    let mut folders: BTreeMap<(PathBuf, String), Vec<File>> = BTreeMap::new();
    for file in files {
        let ext = extension(&file.0);
        folders.entry((book_folder(&file.0, root), ext)).or_default().push(file);
    }
    let mut groups = vec![];
    for ((folder, ext), files) in folders {
        if ext != "m4b" && folder != root {
            groups.push((folder, files));
            continue;
        }
        // Whole books often share a folder here, so only join files whose tags call for it.
        let mut albums: BTreeMap<Option<String>, Vec<File>> = BTreeMap::new();
        for file in files {
            albums.entry(file.1.album.clone()).or_default().push(file);
        }
        for (album, files) in albums {
            if album.is_some() && (if ext == "m4b" { are_parts(&files) } else { true }) {
                groups.push((folder.clone(), files));
            } else {
                groups.extend(files.into_iter().map(|f| (folder.clone(), vec![f])));
            }
        }
    }
    let mut books_in: HashMap<PathBuf, usize> = HashMap::new();
    for (_, files) in &groups {
        let dirs: HashSet<&Path> = files.iter().filter_map(|f| f.0.parent()).collect();
        for dir in dirs {
            *books_in.entry(dir.into()).or_default() += 1;
        }
    }
    groups.into_iter().map(|(folder, files)| assemble(&folder, root, files, images, &books_in)).collect()
}

/// A series is often tagged like a split book, with the book number as track. Parts either
/// count themselves ("3/58") or hold a chapter each, which has the title of the book or is short.
fn are_parts(files: &[File]) -> bool {
    const LONG_MS: u64 = 90 * 60_000;
    let counted = files.iter().all(|f| f.1.track_total == Some(files.len() as u32));
    let single = files.iter().all(|f| f.1.chapters.len() <= 1);
    let one_title = files.iter().all(|f| f.1.title == files[0].1.title);
    let short = files.iter().all(|f| f.1.duration_ms < LONG_MS);
    files.len() > 1 && (counted || single && (one_title || short)) && tag_order(files).is_some()
}

fn tag_order(files: &[File]) -> Option<Vec<(u32, u32)>> {
    let number = |f: &File| {
        let folder = f.0.parent()?.file_name()?.to_str().and_then(disc_folder).map(|(_, n)| n);
        Some((f.1.disc.or(folder).unwrap_or(0), f.1.track?))
    };
    let order: Vec<_> = files.iter().map(number).collect::<Option<_>>()?;
    let unique: HashSet<_> = order.iter().collect();
    (unique.len() == order.len()).then_some(order)
}

fn assemble(folder: &Path, root: &Path, files: Vec<File>, images: &[PathBuf], books_in: &HashMap<PathBuf, usize>) -> Book {
    let mut files = files;
    files.sort_by_cached_key(|f| natural(&f.0.to_string_lossy()));
    if let Some(order) = tag_order(&files) {
        let mut numbered: Vec<_> = order.into_iter().zip(files).collect();
        numbered.sort_by_key(|(n, _)| *n);
        files = numbered.into_iter().map(|(_, f)| f).collect();
    }

    let stem = |f: &File| f.0.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let common = |field: fn(&FileInfo) -> &Option<String>| most_common(files.iter().filter_map(|f| field(&f.1).clone()));
    let title = if let [only] = &files[..] {
        only.1.title.clone().or(only.1.album.clone()).unwrap_or_else(|| stem(only))
    } else {
        let folder_name = || folder.file_name().unwrap_or_default().to_string_lossy().into_owned();
        common(|i| &i.album).unwrap_or_else(folder_name)
    };

    let mut hash = blake3::Hasher::new();
    let mut chapters = vec![];
    let mut duration_ms = 0;
    let names = file_names(&files);
    for (file, name) in files.iter().zip(names) {
        hash.update(file.1.audio_id.as_bytes());
        if file.1.chapters.is_empty() {
            let title = if files.len() == 1 { title.clone() } else { name };
            chapters.push(Chapter { title, start_ms: duration_ms });
        }
        let shifted = file.1.chapters.iter().map(|c| Chapter { title: c.title.clone(), start_ms: c.start_ms + duration_ms });
        chapters.extend(shifted);
        duration_ms += file.1.duration_ms;
    }
    let audio_id = match &files[..] {
        [only] => only.1.audio_id.clone(),
        _ => hash.finalize().to_hex()[..32].to_string(),
    };

    let dir = files[0].0.parent().unwrap_or(root);
    let alone = dir != root && books_in.get(dir) == Some(&1);
    let rank = |image: &PathBuf| {
        let name = image.file_stem()?.to_str()?.to_lowercase();
        let beside = image.parent() == Some(dir) || (dir != folder && image.parent() == Some(folder) && folder != root);
        match () {
            _ if !beside => None,
            _ if name == stem(&files[0]).to_lowercase() => Some(0),
            _ if !alone => None,
            _ if ["cover", "folder", "front"].iter().any(|n| name.contains(n)) => Some(1),
            _ => Some(2),
        }
    };
    let mut ranked: Vec<_> = images.iter().filter_map(|i| Some((rank(i)?, i.clone()))).collect();
    ranked.sort();

    Book {
        title,
        author: common(|i| &i.author),
        narrator: common(|i| &i.narrator),
        asin: common(|i| &i.asin),
        duration_ms,
        chapters,
        audio_id,
        images: ranked.into_iter().map(|(_, image)| image).collect(),
        files: files.into_iter().map(|(path, i)| BookFile { path, duration_ms: i.duration_ms }).collect(),
    }
}

/// A chapter name for each file that has none inside: its title if titles tell files apart,
/// else what tells the file names apart.
fn file_names(files: &[File]) -> Vec<String> {
    let titles: HashSet<_> = files.iter().filter_map(|f| f.1.title.as_ref()).collect();
    if titles.len() == files.len() {
        return files.iter().map(|f| f.1.title.clone().unwrap()).collect();
    }
    let stems: Vec<Vec<char>> =
        files.iter().map(|f| f.0.file_stem().unwrap_or_default().to_string_lossy().chars().collect()).collect();
    let shared = (0..stems[0].len()).take_while(|&i| stems.iter().all(|s| s.get(i) == stems[0].get(i))).count();
    let own = stems.iter().enumerate().map(|(i, stem)| {
        let name: String = stem[shared..].iter().collect();
        let name = name.trim_matches(|c: char| !c.is_alphanumeric());
        if name.chars().all(|c| c.is_ascii_digit()) { format!("Part {}", i + 1) } else { stem.iter().collect() }
    });
    own.collect()
}

fn most_common(values: impl Iterator<Item = String>) -> Option<String> {
    let mut counts: Vec<(String, usize)> = vec![];
    for value in values {
        match counts.iter_mut().find(|(v, _)| *v == value) {
            Some((_, n)) => *n += 1,
            None => counts.push((value, 1)),
        }
    }
    // The first of equals wins, so the result doesn't change between scans.
    counts.into_iter().rev().max_by_key(|(_, n)| *n).map(|(v, _)| v)
}

/// The folder a file's book belongs to, looking past "CD 1" and "Dune - Disc 2".
fn book_folder(path: &Path, root: &Path) -> PathBuf {
    let dir = path.parent().unwrap_or(root);
    if dir == root {
        return root.into();
    }
    match dir.file_name().and_then(|n| n.to_str()).and_then(disc_folder) {
        Some((name, _)) if name.is_empty() => dir.parent().unwrap_or(root).into(),
        Some((name, _)) => dir.with_file_name(name),
        None => dir.into(),
    }
}

/// Splits "Dune - Disc 2 of 9" into "Dune" and 2.
fn disc_folder(name: &str) -> Option<(String, u32)> {
    let separator = |c: char| !c.is_alphanumeric();
    let mut s = name.trim_end_matches(separator);
    if let Some((before, after)) = s.to_ascii_lowercase().rsplit_once(" of ")
        && after.bytes().all(|b| b.is_ascii_digit())
    {
        s = &s[..before.len()];
    }
    let word = s.trim_end_matches(|c: char| c.is_ascii_digit());
    let number = s[word.len()..].parse().ok()?;
    let word = word.trim_end_matches(separator);
    let lower = word.to_ascii_lowercase();
    let kind = ["cd", "disc", "disk", "part"].into_iter().find(|k| lower.ends_with(k))?;
    let before = &word[..word.len() - kind.len()];
    if before.ends_with(char::is_alphanumeric) {
        return None;
    }
    Some((before.trim_end_matches(separator).into(), number))
}

/// Sorts "Chapter 2" before "Chapter 10".
pub(crate) fn natural(s: &str) -> Vec<(u64, String)> {
    let mut out: Vec<(u64, String)> = vec![];
    let mut chars = s.chars().flat_map(char::to_lowercase).peekable();
    while let Some(&c) = chars.peek() {
        let digit = c.is_ascii_digit();
        let mut run = String::new();
        while let Some(c) = chars.next_if(|c| c.is_ascii_digit() == digit) {
            run.push(c);
        }
        // Numbers sort before text, by value, so 02 equals 2.
        out.push(if digit { (run.parse().unwrap_or(u64::MAX - 1), String::new()) } else { (u64::MAX, run) });
    }
    out
}

pub(crate) fn extension(path: &Path) -> String {
    path.extension().unwrap_or_default().to_string_lossy().to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disc_folders() {
        assert_eq!(disc_folder("CD 1"), Some(("".into(), 1)));
        assert_eq!(disc_folder("cd01"), Some(("".into(), 1)));
        assert_eq!(disc_folder("Disc 2 of 9"), Some(("".into(), 2)));
        assert_eq!(disc_folder("Dune - Disc 12"), Some(("Dune".into(), 12)));
        assert_eq!(disc_folder("Dune (Part 3)"), Some(("Dune".into(), 3)));
        assert_eq!(disc_folder("Dune"), None);
        assert_eq!(disc_folder("1984"), None);
        assert_eq!(disc_folder("ABCD 1"), None);
        assert_eq!(disc_folder("Dragonball Volume 3"), None);
    }

    #[test]
    fn natural_order() {
        let mut names = ["b", "Chapter 10", "chapter 2", "Chapter 02b", "1", "Chapter 1"];
        names.sort_by_key(|n| natural(n));
        assert_eq!(names, ["1", "b", "Chapter 1", "chapter 2", "Chapter 02b", "Chapter 10"]);
    }
}

#[cfg(test)]
#[test]
fn a_series_is_not_a_split_book() {
    let books = |titles: [&str; 3], hours: u64| {
        let file = |(i, title): (usize, &str)| {
            let info = FileInfo {
                title: Some(title.into()),
                album: Some("Mistborn".into()),
                track: Some(i as u32 + 1),
                duration_ms: hours * 3_600_000,
                audio_id: title.into(),
                ..Default::default()
            };
            (PathBuf::from(format!("/b/{i}.m4b")), info)
        };
        group(Path::new("/b"), titles.into_iter().enumerate().map(file).collect(), &[]).len()
    };
    assert_eq!(books(["The Final Empire", "The Well of Ascension", "The Hero of Ages"], 25), 3);
    assert_eq!(books(["Prologue", "Ash", "Mist"], 1), 1);
    assert_eq!(books(["Mistborn", "Mistborn", "Mistborn"], 8), 1);
}
