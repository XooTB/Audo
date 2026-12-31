//! Listening sessions, and what is built on them: your place, the undo list and the stats.
//! Also bookmarks, speed, finished books and shelves.

use crate::records::{Found, about, all, clock_offset, delete, get, now, put, random_id};
use crate::{Accuracy, Book, Library, Place, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::Instant;

/// A book with less than this left counts as finished.
const ALMOST_DONE_MS: u64 = 60_000;

/// One stretch of listening. The place where the latest one ended is your place in the book.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Session {
    pub audio_id: String,
    pub device: String,
    pub from_ms: u64,
    pub place: Place,
    pub started_at: i64,
    pub ended_at: i64,
    /// Time spent listening, whatever the speed.
    pub listened_ms: u64,
    /// How fast it is playing right now, 0 once it stopped.
    #[serde(default)]
    pub speed: f64,
}

/// The session being recorded.
pub struct Listening {
    id: String,
    session: Session,
    /// The correction of the clock that its times were made with.
    clock_offset: i64,
    /// Up to when `listened_ms` counts. The clock on the wall may be put right meanwhile.
    heard: Instant,
}

impl Listening {
    pub fn started_at(&self) -> i64 {
        self.session.started_at
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Resume {
    pub position_ms: u64,
    /// Before stepping back to pick up the thread.
    pub place_ms: u64,
    pub accuracy: Accuracy,
    pub started_at: i64,
    pub ended_at: i64,
    pub device: String,
    /// On another device, at this moment. The place is where it should be by now.
    pub playing: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bookmark {
    #[serde(skip)]
    pub id: String,
    pub audio_id: String,
    pub place: Place,
    pub note: String,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shelf {
    #[serde(skip)]
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stats {
    /// Days since 1970 in local time, with milliseconds listened.
    pub days: BTreeMap<i64, u64>,
    pub total_ms: u64,
    pub finished: usize,
}

#[derive(Serialize, Deserialize)]
struct Speed {
    audio_id: String,
    speed: f64,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Finished {
    audio_id: String,
    pub finished: bool,
}

#[derive(Serialize, Deserialize)]
struct OnShelf {
    audio_id: String,
    shelf: String,
}

/// How far to step back after a pause, so you catch the thread again.
pub fn rewind_after(paused_ms: i64) -> u64 {
    const MINUTE: i64 = 60_000;
    match paused_ms {
        ..MINUTE => 0,
        MINUTE..3_600_000 => 5_000,
        3_600_000..86_400_000 => 15_000,
        _ => 30_000,
    }
}

impl Library {
    pub fn device(&self) -> Result<String> {
        if let Some(id) = self.setting("device") {
            return Ok(id);
        }
        let id = random_id(&self.db)?;
        self.set_setting("device", Some(&id))?;
        Ok(id)
    }

    /// Call when playback starts.
    pub fn start_listening(&self, book: &Book, position_ms: u64) -> Result<Listening> {
        // The latest listening is the one that counts, even if the clock was ahead the last time.
        let latest = self.sessions(&book.audio_id)?.first().map_or(0, |s| s.ended_at + 1);
        let now = now(&self.db).max(latest);
        let session = Session {
            audio_id: book.audio_id.clone(),
            device: self.device()?,
            from_ms: position_ms,
            place: book.place(position_ms),
            started_at: now,
            ended_at: now,
            listened_ms: 0,
            speed: self.speed(&book.audio_id)?,
        };
        let listening =
            Listening { id: random_id(&self.db)?, session, clock_offset: clock_offset(&self.db), heard: Instant::now() };
        put(&self.db, "session", &listening.id, &listening.session)?;
        Ok(listening)
    }

    /// Call when playback stops.
    pub fn stop_listening(&self, mut listening: Listening, book: &Book, position_ms: u64) -> Result<()> {
        self.extend(&mut listening, book, position_ms, 0.0)?;
        self.finish_near_the_end(&listening, book)
    }

    /// Call every few seconds while playing.
    pub fn keep_listening(&self, listening: &mut Listening, book: &Book, position_ms: u64) -> Result<()> {
        self.extend(listening, book, position_ms, self.speed(&book.audio_id)?)?;
        self.finish_near_the_end(listening, book)
    }

    /// Call before a jump while playing. A far one ends the session, so its place stays in the list.
    pub fn jump(&self, listening: &mut Listening, book: &Book, from_ms: u64, to_ms: u64) -> Result<()> {
        const FAR_MS: u64 = 120_000;
        if from_ms.abs_diff(to_ms) > FAR_MS {
            let next = self.start_listening(book, to_ms)?;
            return self.stop_listening(std::mem::replace(listening, next), book, from_ms);
        }
        // Other devices should know at once. But touching the end of the slider doesn't finish a book.
        self.extend(listening, book, to_ms, self.speed(&book.audio_id)?)
    }

    /// Call when a place is picked while nothing plays. It counts like a place that was listened to.
    /// Give back what this returns for the next one, so trying out places leaves only the last.
    pub fn pick(&self, before: Option<Listening>, book: &Book, position_ms: u64) -> Result<Listening> {
        let mut listening = before.map_or_else(|| self.start_listening(book, position_ms), Ok)?;
        listening.session.from_ms = position_ms;
        self.move_to(&mut listening, book, position_ms, 0.0)?; // without any time: nothing was heard
        Ok(listening)
    }

    fn extend(&self, listening: &mut Listening, book: &Book, position_ms: u64, speed: f64) -> Result<()> {
        // A computer that slept in between was not playing.
        let heard = std::mem::replace(&mut listening.heard, Instant::now()).elapsed().as_millis().min(60_000);
        listening.session.listened_ms += heard as u64;
        self.move_to(listening, book, position_ms, speed)
    }

    fn move_to(&self, listening: &mut Listening, book: &Book, position_ms: u64, speed: f64) -> Result<()> {
        let now = now(&self.db);
        let corrected = clock_offset(&self.db) - std::mem::replace(&mut listening.clock_offset, clock_offset(&self.db));
        let s = &mut listening.session;
        s.started_at += corrected;
        s.ended_at += corrected;
        s.speed = speed;
        s.ended_at = now.max(s.ended_at + 1); // always later, or other devices wouldn't notice
        s.place = book.place(position_ms);
        put(&self.db, "session", &listening.id, s)
    }

    fn finish_near_the_end(&self, listening: &Listening, book: &Book) -> Result<()> {
        let done = |ms: u64| book.duration_ms.saturating_sub(ms) < ALMOST_DONE_MS.min(book.duration_ms / 10);
        let s = &listening.session;
        if done(s.place.position_ms) && !done(s.from_ms) && !self.is_finished(&book.audio_id)? {
            self.set_finished(&book.audio_id, true)?;
        }
        Ok(())
    }

    /// Where to go on, in the terms of this copy.
    pub fn resume(&self, book: &Book) -> Result<Option<Resume>> {
        let me = self.device()?;
        Ok(self.sessions(&book.audio_id)?.into_iter().next().map(|s| self.resume_from(s, book, &me)))
    }

    /// Where another device got to after `since`, if that is the latest place.
    pub fn newer(&self, book: &Book, since: i64) -> Result<Option<Resume>> {
        let me = self.device()?;
        let theirs = self.sessions(&book.audio_id)?.into_iter().find(|s| s.device != me);
        Ok(theirs.filter(|s| s.ended_at > since).map(|s| self.resume_from(s, book, &me)))
    }

    fn resume_from(&self, s: Session, book: &Book, me: &str) -> Resume {
        /// A device tells the others every 30 s. One that is silent for longer has lost its connection or crashed.
        const SILENT_MS: i64 = 90_000;
        let (mut place_ms, accuracy) = book.find(&s.place);
        let since = now(&self.db) - s.ended_at;
        let playing = s.speed > 0.0 && s.device != me && since < SILENT_MS;
        if playing {
            place_ms = (place_ms + (since.max(0) as f64 * s.speed.min(3.5)) as u64).min(book.duration_ms);
        }
        let picked = s.listened_ms == 0 && s.from_ms == s.place.position_ms;
        let at_end = book.duration_ms.saturating_sub(place_ms) < 1000;
        Resume {
            position_ms: match at_end {
                _ if picked => place_ms, // no thread to pick up, and the end is meant
                true => 0,
                false => place_ms.saturating_sub(rewind_after(since)),
            },
            place_ms,
            accuracy,
            started_at: s.started_at,
            ended_at: s.ended_at,
            device: s.device,
            playing,
        }
    }

    /// Of any copy of the book, latest first.
    pub fn sessions(&self, audio_id: &str) -> Result<Vec<Session>> {
        let mut out: Vec<Session> = values(about(&self.db, "session", &self.copies_of(audio_id)?)?);
        out.sort_by_key(|s| std::cmp::Reverse((s.ended_at, s.started_at)));
        Ok(out)
    }

    pub fn speed(&self, audio_id: &str) -> Result<f64> {
        Ok(newest(about::<Speed>(&self.db, "speed", &self.copies_of(audio_id)?)?).map_or(1.0, |s| s.speed.clamp(0.5, 3.5)))
    }

    pub fn set_speed(&self, audio_id: &str, speed: f64) -> Result<()> {
        put(&self.db, "speed", audio_id, &Speed { audio_id: audio_id.into(), speed })
    }

    pub fn is_finished(&self, audio_id: &str) -> Result<bool> {
        Ok(newest(about::<Finished>(&self.db, "finished", &self.copies_of(audio_id)?)?).is_some_and(|f| f.finished))
    }

    pub fn set_finished(&self, audio_id: &str, finished: bool) -> Result<()> {
        put(&self.db, "finished", audio_id, &Finished { audio_id: audio_id.into(), finished })
    }

    pub fn add_bookmark(&self, book: &Book, position_ms: u64, note: &str) -> Result<Bookmark> {
        let place = book.place(position_ms);
        let bookmark = Bookmark {
            id: random_id(&self.db)?,
            audio_id: book.audio_id.clone(),
            place,
            note: note.into(),
            created_at: now(&self.db),
        };
        put(&self.db, "bookmark", &bookmark.id, &bookmark)?;
        Ok(bookmark)
    }

    /// In book order.
    pub fn bookmarks(&self, book: &Book) -> Result<Vec<Bookmark>> {
        let found = about::<Bookmark>(&self.db, "bookmark", &self.copies_of(&book.audio_id)?)?;
        let mut out: Vec<Bookmark> = found.into_iter().map(|f| Bookmark { id: f.id, ..f.body }).collect();
        out.sort_by_key(|b| book.find(&b.place).0);
        Ok(out)
    }

    pub fn set_note(&self, bookmark: &Bookmark, note: &str) -> Result<()> {
        put(&self.db, "bookmark", &bookmark.id, &Bookmark { note: note.into(), ..bookmark.clone() })
    }

    pub fn delete_bookmark(&self, id: &str) -> Result<()> {
        delete(&self.db, "bookmark", id)
    }

    pub fn shelves(&self) -> Result<Vec<Shelf>> {
        let mut out: Vec<Shelf> = all::<Shelf>(&self.db, "shelf")?.into_iter().map(|f| Shelf { id: f.id, ..f.body }).collect();
        out.sort_by_key(|s| s.name.to_lowercase());
        Ok(out)
    }

    pub fn add_shelf(&self, name: &str) -> Result<String> {
        let id = random_id(&self.db)?;
        self.rename_shelf(&id, name)?;
        Ok(id)
    }

    pub fn rename_shelf(&self, id: &str, name: &str) -> Result<()> {
        put(&self.db, "shelf", id, &Shelf { id: String::new(), name: name.into() })
    }

    pub fn delete_shelf(&self, id: &str) -> Result<()> {
        for f in all::<OnShelf>(&self.db, "on_shelf")?.iter().filter(|f| f.body.shelf == id) {
            delete(&self.db, "on_shelf", &f.id)?;
        }
        delete(&self.db, "shelf", id)
    }

    /// The shelves a book is on.
    pub fn shelves_of(&self, audio_id: &str) -> Result<Vec<String>> {
        let found = about::<OnShelf>(&self.db, "on_shelf", &self.copies_of(audio_id)?)?;
        Ok(found.into_iter().map(|f| f.body.shelf).collect())
    }

    pub fn put_on_shelf(&self, audio_id: &str, shelf: &str, on: bool) -> Result<()> {
        if on {
            return put(
                &self.db,
                "on_shelf",
                &format!("{shelf}/{audio_id}"),
                &OnShelf { audio_id: audio_id.into(), shelf: shelf.into() },
            );
        }
        for copy in self.copies_of(audio_id)? {
            let id = format!("{shelf}/{copy}");
            if get::<OnShelf>(&self.db, "on_shelf", &id)?.is_some() {
                delete(&self.db, "on_shelf", &id)?;
            }
        }
        Ok(())
    }

    pub fn stats(&self, utc_offset_ms: i64) -> Result<Stats> {
        let mut stats = Stats::default();
        for s in all::<Session>(&self.db, "session")? {
            let day = (s.body.started_at + utc_offset_ms).div_euclid(86_400_000);
            *stats.days.entry(day).or_default() += s.body.listened_ms;
            stats.total_ms += s.body.listened_ms;
        }
        stats.finished = self.entries()?.iter().filter(|e| e.finished).count();
        Ok(stats)
    }
}

fn values<T>(found: Vec<Found<T>>) -> Vec<T> {
    found.into_iter().map(|f| f.body).collect()
}

pub(crate) fn newest<T>(found: Vec<Found<T>>) -> Option<T> {
    found.into_iter().max_by_key(|f| f.changed_at).map(|f| f.body)
}
