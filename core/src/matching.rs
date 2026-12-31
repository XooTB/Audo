//! Is this the same recording as that one? The rules are the table in DESIGN.md, section 4.

use serde::{Deserialize, Serialize};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

/// One recording as one set of files. The same files give the same `audio_id` on every device.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Copy {
    pub audio_id: String,
    pub title: String,
    pub author: Option<String>,
    pub narrator: Option<String>,
    pub asin: Option<String>,
    pub duration_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Join the histories without asking.
    Same,
    /// Ask the user "Same book?".
    Ask,
    /// Keep them apart without asking.
    Different,
}

pub fn compare(a: &Copy, b: &Copy) -> Verdict {
    if a.audio_id == b.audio_id {
        return Verdict::Same;
    }
    let apart = a.duration_ms.abs_diff(b.duration_ms) as f64 / a.duration_ms.max(b.duration_ms).max(1) as f64;
    let same_asin = a.asin.is_some() && a.asin == b.asin;
    if same_asin && apart <= 0.01 {
        return Verdict::Same;
    }
    if apart > 0.03 {
        return Verdict::Different;
    }
    if same_asin {
        return Verdict::Ask;
    }
    let title = alike(Some(&a.title), Some(&b.title));
    let author = alike(a.author.as_deref(), b.author.as_deref());
    let narrator = alike(a.narrator.as_deref(), b.narrator.as_deref());
    match [title, author, narrator] {
        [Alike::Equal, Alike::Equal, Alike::Equal] if apart <= 0.01 => Verdict::Same,
        all if all.contains(&Alike::No) => Verdict::Different,
        _ => Verdict::Ask,
    }
}

/// Whether `new` can be the same book as `old`, whose files were at the same place. A new
/// recording or a missing part may change the length.
pub(crate) fn replaces(new: &Copy, old: &Copy) -> Verdict {
    match (alike(Some(&new.title), Some(&old.title)), alike(new.author.as_deref(), old.author.as_deref())) {
        (Alike::No, _) | (_, Alike::No) => Verdict::Different,
        (Alike::Equal, _) => Verdict::Same,
        _ => Verdict::Ask,
    }
}

#[derive(PartialEq)]
pub(crate) enum Alike {
    Equal,
    /// One says more than the other, or says nothing.
    Partly,
    No,
}

pub(crate) fn alike(a: Option<&str>, b: Option<&str>) -> Alike {
    let (a, b) = (words(a.unwrap_or_default()), words(b.unwrap_or_default()));
    if a.is_empty() || b.is_empty() {
        return Alike::Partly;
    }
    if a == b {
        return Alike::Equal;
    }
    // "Primal Hunter 4" and "Primal Hunter 5" are not alike, however much else agrees.
    let numbers = |words: &[String]| words.iter().filter_map(|w| w.parse().ok()).collect::<Vec<u32>>();
    let (na, nb) = (numbers(&a), numbers(&b));
    if !na.is_empty() && !nb.is_empty() && !na.iter().any(|n| nb.contains(n)) {
        return Alike::No;
    }
    let initial = |w: &&String| w.chars().count() == 1 && w.parse::<u32>().is_err();
    let within = |a: &[String], b: &[String]| a.iter().filter(|w| !initial(w)).all(|w| b.contains(w));
    if within(&a, &b) || within(&b, &a) { Alike::Partly } else { Alike::No }
}

/// Lowercase words without accents, punctuation or filler, in a fixed order,
/// so "Tolkien, J.R.R." equals "J. R. R. Tolkien".
fn words(s: &str) -> Vec<String> {
    const FILLER: [&str; 9] = ["the", "a", "an", "and", "by", "with", "read", "narrated", "unabridged"];
    let mut words = plain_words(s);
    let telling = |w: &String| !FILLER.contains(&w.as_str());
    if words.iter().any(telling) {
        words.retain(telling);
    }
    for w in &mut words {
        if let Ok(number) = w.parse::<u32>() {
            *w = number.to_string(); // "Book 04" is "Book 4"
        }
    }
    words.sort();
    words
}

fn plain_words(s: &str) -> Vec<String> {
    let plain: String =
        s.nfd().filter(|c| !is_combining_mark(*c) && !matches!(c, '\'' | '’')).flat_map(char::to_lowercase).collect();
    plain.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(String::from).collect()
}

/// Every typed word must start a word of the title, author or narrator.
pub fn search<'a>(entries: &'a [crate::Entry], query: &str) -> Vec<&'a crate::Entry> {
    let wanted = plain_words(query);
    let hit = |e: &&crate::Entry| {
        let have = plain_words(&[&e.title, e.author.as_deref().unwrap_or(""), e.narrator.as_deref().unwrap_or("")].join(" "));
        wanted.iter().all(|w| have.iter().any(|h| h.starts_with(w)))
    };
    entries.iter().filter(hit).collect()
}

#[cfg(test)]
mod tests {
    use super::Verdict::*;
    use super::*;

    fn copy(title: &str, author: &str, narrator: &str, minutes: f64) -> Copy {
        let some = |s: &str| (!s.is_empty()).then(|| s.to_string());
        let audio_id = format!("{title}{author}{narrator}{minutes}");
        Copy {
            audio_id,
            title: title.into(),
            author: some(author),
            narrator: some(narrator),
            asin: None,
            duration_ms: (minutes * 60_000.0) as u64,
        }
    }

    #[test]
    fn the_table() {
        let dune = copy("Dune", "Frank Herbert", "Simon Vance", 1260.0);
        let cases = [
            // The same details, tagged differently, within 1%.
            (Same, copy("Dune (Unabridged)", "Herbert, Frank", "Simon  Vance", 1270.0)),
            (Same, copy("DUNE", "Frank Herbert", "Read by Simon Vance", 1260.0)),
            // Longer apart, or something unclear.
            (Ask, copy("Dune", "Frank Herbert", "Simon Vance", 1290.0)),
            (Ask, copy("Dune", "Frank Herbert", "", 1260.0)),
            (Ask, copy("Dune", "", "Simon Vance", 1260.0)),
            (Ask, copy("Dune: Dune Chronicles, Book 1", "Frank Herbert", "Simon Vance", 1260.0)),
            (Ask, copy("Dune", "Frank Herbert", "Simon Vance, Scott Brick", 1260.0)),
            // Another recording, another book, an abridged version.
            (Different, copy("Dune", "Frank Herbert", "George Guidall", 1260.0)),
            (Different, copy("Emma", "Frank Herbert", "Simon Vance", 1260.0)),
            (Different, copy("Dune", "Brian Herbert", "Simon Vance", 1260.0)),
            (Different, copy("Dune", "Frank Herbert", "Simon Vance", 500.0)),
        ];
        for (want, other) in cases {
            assert_eq!(compare(&dune, &other), want, "{other:?}");
            assert_eq!(compare(&other, &dune), want, "the other way round: {other:?}");
        }
    }

    #[test]
    fn asin_needs_a_similar_length() {
        let with = |minutes, title| Copy { asin: Some("B00X".into()), ..copy(title, "", "", minutes) };
        let a = with(600.0, "A");
        assert_eq!(compare(&a, &with(603.0, "Something else")), Same);
        assert_eq!(compare(&a, &with(615.0, "Something else")), Ask);
        assert_eq!(compare(&a, &with(700.0, "A")), Different);
    }

    #[test]
    fn books_of_a_series_stay_apart() {
        let book = |title| copy(title, "Zogarth", "Travis Baldree", 1200.0);
        assert_eq!(compare(&book("Primal Hunter 4"), &book("Primal Hunter 5")), Different);
        assert_eq!(compare(&book("Primal Hunter 04"), &book("Primal Hunter 4")), Same);
        assert_eq!(compare(&book("Primal Hunter 1"), &book("Primal Hunter 11")), Different);
    }

    #[test]
    fn initials_and_accents() {
        let by = |author| copy("Silmarillion", author, "Martin Shaw", 890.0);
        assert_eq!(compare(&by("J.R.R. Tolkien"), &by("Tolkien, J. R. R.")), Same);
        assert_eq!(compare(&by("JRR Tolkien"), &by("J.R.R. Tolkien")), Ask);
        assert_eq!(compare(&by("Émile Zola"), &by("Emile Zola")), Same);
    }
}
