//! Plays one book: turns places in the book into places in files, keeps the listening history
//! up to date, and runs the sleep timer. Knows nothing about windows.

use crate::mpv::{Event, Mpv};
use audo_core::{Book, Library, Listening, Result};
use std::time::{Duration, Instant};

const SAVE_EVERY: Duration = Duration::from_secs(10);
const FADE_MS: f64 = 10_000.0;

const TIME_POS: u64 = 1;
const PLAYLIST_POS: u64 = 2;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sleep {
    /// Milliseconds of listening left.
    Time(f64),
    /// The position where the chapter ends.
    Chapter(u64),
}

pub struct Playback {
    mpv: Mpv,
    book: Option<Book>,
    /// The file of the book that comes first in mpv's playlist, if one is loaded.
    first: Option<usize>,
    file: usize,
    position_ms: u64,
    playing: bool,
    speed: f64,
    volume: f64,
    muted: bool,
    listening: Option<Listening>,
    saved: Instant,
    sleep: Option<Sleep>,
    ticked: Instant,
    /// When the latest listening ended that this place takes into account.
    seen: i64,
    /// The place was picked by hand since the last listening.
    picked: Option<Listening>,
    saving: Saving,
}

/// Saving that fails must never stop the sound. It is told once, until it works again.
#[derive(Default)]
struct Saving {
    failed: bool,
    problem: Option<String>,
}

impl Saving {
    fn check<T>(&mut self, result: Result<T>) -> Option<T> {
        let before = std::mem::replace(&mut self.failed, result.is_err());
        result.map_err(|e| self.problem = (!before).then(|| e.to_string()).or(self.problem.take())).ok()
    }
}

/// What listening on another device means for this one.
#[derive(Debug, PartialEq)]
pub enum News {
    Nothing,
    /// Nothing was playing, so the place here followed.
    Followed,
    /// It plays there now, so it stopped here.
    TakenOver,
    /// It got here, but going there unasked would be wrong.
    Offer(u64),
}

/// What changed since the last `update`.
#[derive(Debug, Default, PartialEq)]
pub struct Update {
    pub stopped: bool,
    pub sound: bool,
    pub error: Option<String>,
}

impl Playback {
    /// `ao` picks the sound output. None is the system's.
    pub fn new(ao: Option<&str>, more: &[(&str, &str)]) -> Result<Self> {
        let mut options = vec![
            ("config", "no"),
            ("terminal", "no"),
            ("load-scripts", "no"),
            ("ytdl", "no"),
            ("input-default-bindings", "no"),
            ("idle", "yes"),
            ("vid", "no"),
            ("sid", "no"),
            ("audio-file-auto", "no"),
            ("cover-art-auto", "no"),
            // A book may not make the player open other files or addresses.
            ("access-references", "no"),
            ("ordered-chapters", "no"),
            ("gapless-audio", "yes"),
            ("prefetch-playlist", "yes"),
            ("audio-client-name", "Audo"),
            ("pause", "yes"),
        ];
        options.extend(ao.map(|ao| ("ao", ao)));
        options.extend(more);
        let mpv = Mpv::new(&options)?;
        mpv.observe(TIME_POS, "time-pos");
        mpv.observe(PLAYLIST_POS, "playlist-pos");
        let now = Instant::now();
        Ok(Playback {
            mpv,
            book: None,
            first: None,
            file: 0,
            position_ms: 0,
            playing: false,
            speed: 1.0,
            volume: 100.0,
            muted: false,
            listening: None,
            saved: now,
            sleep: None,
            ticked: now,
            seen: 0,
            picked: None,
            saving: Saving::default(),
        })
    }

    pub fn on_event(&mut self, wake: impl Fn() + Send + Sync + 'static) {
        self.mpv.on_event(wake);
    }

    pub fn book(&self) -> Option<&Book> {
        self.book.as_ref()
    }

    pub fn position(&self) -> u64 {
        self.position_ms
    }

    pub fn playing(&self) -> bool {
        self.playing
    }

    pub fn speed(&self) -> f64 {
        self.speed
    }

    pub fn sleep(&self) -> Option<Sleep> {
        self.sleep
    }

    /// 0 to 100, which is as loud as the file. 0 while muted.
    pub fn volume(&self) -> f64 {
        if self.muted { 0.0 } else { self.volume }
    }

    /// The volume to start with the next time, which is never silent.
    pub fn volume_to_keep(&self) -> f64 {
        self.volume
    }

    pub fn set_volume(&mut self, to: f64) {
        self.muted = to <= 0.0;
        // Going back from silence has to be heard.
        self.volume = if self.muted { self.volume.max(20.0) } else { to.min(100.0) };
        self.fade(1.0);
    }

    pub fn toggle_mute(&mut self) {
        self.muted = !self.muted;
        self.fade(1.0);
    }

    fn fade(&self, part: f64) {
        self.mpv.set("volume", &format!("{:.1}", self.volume() * part));
    }

    /// Why your place can't be saved, once.
    pub fn problem(&mut self) -> Option<String> {
        self.saving.problem.take()
    }

    /// Takes over a new title, author or cover while the book goes on.
    pub fn show_as(&mut self, new: &Book) {
        if let Some(book) = self.book.as_mut().filter(|b| b.audio_id == new.audio_id) {
            (book.title, book.author, book.images) = (new.title.clone(), new.author.clone(), new.images.clone());
        }
    }

    /// Gets a book ready at your place, without playing.
    pub fn open(&mut self, lib: &Library, book: Book) -> Result<()> {
        self.pause(lib)?;
        self.sleep = None;
        self.picked = None; // that was in the book before
        self.speed = self.saving.check(lib.speed(&book.audio_id)).unwrap_or(1.0);
        self.mpv.set("speed", &self.speed.to_string());
        let resume = self.saving.check(lib.resume(&book)).flatten();
        self.seen = resume.as_ref().map_or(0, |r| r.ended_at);
        let position = resume.map_or(0, |r| r.position_ms);
        self.book = Some(book);
        self.load(position)
    }

    pub fn play(&mut self, lib: &Library) -> Result<()> {
        let Some(book) = &self.book else { return Ok(()) };
        if self.playing {
            return Ok(());
        }
        let mut start = self.position_ms;
        // Still where the last session ended? Then step back a little, or start over at the end.
        if let Some(resume) = self.saving.check(lib.resume(book)).flatten() {
            if resume.place_ms.abs_diff(self.position_ms) < 1000 {
                start = resume.position_ms;
            }
            self.seen = resume.ended_at;
        }
        self.picked = None;
        self.listening = self.saving.check(lib.start_listening(book, start));
        (self.saved, self.ticked) = (Instant::now(), Instant::now());
        // Idle: nothing could be opened before, but maybe now.
        if self.first.is_none() || self.mpv.idle() || start != self.position_ms {
            self.go(start)?;
        }
        self.fade(1.0);
        self.mpv.set("pause", "no");
        self.playing = true;
        Ok(())
    }

    pub fn pause(&mut self, lib: &Library) -> Result<()> {
        self.mpv.set("pause", "yes");
        self.playing = false;
        if let (Some(book), Some(listening)) = (&self.book, self.listening.take()) {
            self.saving.check(lib.stop_listening(listening, book, self.position_ms));
            self.seen = self.saving.check(lib.resume(book)).flatten().map_or(0, |r| r.ended_at);
        }
        Ok(())
    }

    pub fn seek(&mut self, lib: &Library, to: u64) -> Result<()> {
        let Some(book) = &self.book else { return Ok(()) };
        let to = to.min(book.duration_ms);
        if let Some(listening) = &mut self.listening {
            self.saving.check(lib.jump(listening, book, self.position_ms, to));
        } else if !self.playing {
            self.picked = self.saving.check(lib.pick(self.picked.take(), book, to));
        }
        self.fade(1.0); // the sleep timer may have been fading
        if matches!(self.sleep, Some(Sleep::Chapter(_))) {
            self.sleep = Some(Sleep::Chapter(book.chapter_end(book.chapter_at(to))));
        }
        self.go(to)
    }

    pub fn skip(&mut self, lib: &Library, by_ms: i64) -> Result<()> {
        self.seek(lib, self.position_ms.saturating_add_signed(by_ms))
    }

    /// The start of the next chapter, or of this one, or of the one before when just started.
    pub fn skip_chapter(&mut self, lib: &Library, forward: bool) -> Result<()> {
        let Some(book) = &self.book else { return Ok(()) };
        let now = book.chapter_at(self.position_ms);
        let start = |chapter: usize| book.chapters[chapter].start_ms;
        let to = match forward {
            true if now + 1 == book.chapters.len() => return Ok(()), // there is no next one
            true => book.chapter_end(now),
            false if self.position_ms - start(now) > 3000 => start(now),
            false => start(now.saturating_sub(1)),
        };
        self.seek(lib, to)
    }

    pub fn set_speed(&mut self, lib: &Library, speed: f64) -> Result<()> {
        let Some(book) = &self.book else { return Ok(()) };
        // Steps of 0.05, without the noise of adding them up.
        self.speed = ((speed * 20.0).round() / 20.0).clamp(0.5, 3.5);
        self.mpv.set("speed", &self.speed.to_string());
        self.saving.check(lib.set_speed(&book.audio_id, self.speed));
        Ok(())
    }

    pub fn set_sleep(&mut self, sleep: Option<Sleep>) {
        self.sleep = sleep;
        self.fade(1.0);
    }

    pub fn sleep_at_chapter_end(&mut self) {
        let end = self.book.as_ref().map(|b| b.chapter_end(b.chapter_at(self.position_ms)));
        self.set_sleep(end.map(Sleep::Chapter));
    }

    /// Call when something arrived from other devices.
    pub fn news(&mut self, lib: &Library) -> Result<News> {
        const FAR_MS: u64 = 60_000;
        let Some(book) = &self.book else { return Ok(News::Nothing) };
        let Some(there) = lib.newer(book, self.seen)? else { return Ok(News::Nothing) };
        self.seen = there.ended_at;
        if self.listening.as_ref().is_some_and(|l| there.playing && there.started_at > l.started_at()) {
            self.pause(lib)?;
            return Ok(News::TakenOver);
        }
        if !self.playing && self.picked.is_none() {
            self.go(there.position_ms)?;
            return Ok(News::Followed);
        }
        let far = there.place_ms.abs_diff(self.position_ms) > FAR_MS;
        Ok(if far { News::Offer(there.place_ms) } else { News::Nothing })
    }

    /// Call on every wake-up, and a few times a second while playing.
    pub fn update(&mut self, lib: &Library) -> Result<Update> {
        let mut update = Update::default();
        while let Some(event) = self.mpv.event() {
            let Some(book) = &self.book else { continue };
            match event {
                Event::Changed(PLAYLIST_POS, Some(pos)) if pos >= 0.0 => {
                    // The position follows with the first sound of the file, if there is any.
                    self.file = (self.first.unwrap_or(0) + pos as usize).min(book.files.len() - 1);
                }
                Event::Changed(TIME_POS, Some(time)) if self.first.is_some() => {
                    let offset = ((time.max(0.0) * 1000.0).round() as u64).min(book.files[self.file].duration_ms);
                    self.position_ms = book.position(self.file, offset);
                }
                // The last file ended, or a disk went away, which mpv tells in the same way. Unless this is
                // old news from before a file was loaded.
                Event::Changed(PLAYLIST_POS, _) if self.playing && self.first.is_some() && self.mpv.idle() => {
                    self.first = None;
                    let left = book.duration_ms.saturating_sub(self.position_ms);
                    if left <= 10_000.min(book.duration_ms / 4) {
                        self.position_ms = book.duration_ms;
                        self.sleep = None;
                    } else {
                        update.error = update.error.or(Some("the sound broke off".into()));
                    }
                    self.pause(lib)?;
                    update.stopped = true;
                }
                Event::Restarted => update.sound = true,
                Event::Failed(e) => {
                    if !self.playing {
                        self.first = None; // mpv goes on with the next file, but you are still in this one
                    }
                    update.error = Some(e);
                }
                _ => {}
            }
        }
        if self.playing {
            if self.saved.elapsed() >= SAVE_EVERY {
                self.save(lib);
            }
            update.stopped |= self.run_sleep_timer(lib)?;
        }
        self.ticked = Instant::now();
        Ok(update)
    }

    fn run_sleep_timer(&mut self, lib: &Library) -> Result<bool> {
        let left = match &mut self.sleep {
            None => return Ok(false),
            Some(Sleep::Time(left)) => {
                *left -= self.ticked.elapsed().as_secs_f64() * 1000.0;
                *left
            }
            Some(Sleep::Chapter(end)) => (*end as f64 - self.position_ms as f64) / self.speed,
        };
        if left > 0.0 {
            if left < FADE_MS {
                self.fade(left / FADE_MS);
            }
            return Ok(false);
        }
        self.sleep = None;
        self.pause(lib)?;
        Ok(true)
    }

    fn save(&mut self, lib: &Library) {
        let Some(book) = &self.book else { return };
        if let Some(listening) = &mut self.listening {
            self.saving.check(lib.keep_listening(listening, book, self.position_ms));
        } else {
            self.listening = self.saving.check(lib.start_listening(book, self.position_ms));
        }
        self.saved = Instant::now();
    }

    fn go(&mut self, to: u64) -> Result<()> {
        let Some(book) = &self.book else { return Ok(()) };
        let (file, offset) = book.locate(to);
        if self.first.is_some() && file == self.file {
            let offset = format!("{:.3}", offset as f64 / 1000.0);
            if self.mpv.command(&["seek", &offset, "absolute+exact"]).is_ok() {
                self.position_ms = to;
                return Ok(());
            } // it is still opening the file
        }
        self.load(to)
    }

    fn load(&mut self, to: u64) -> Result<()> {
        let Some(book) = &self.book else { return Ok(()) };
        let (file, offset) = book.locate(to);
        for (i, f) in book.files.iter().enumerate().skip(file) {
            let path = f.path.to_str().ok_or("the file name is not valid text")?;
            if i == file {
                let start = format!("start={:.3}", offset as f64 / 1000.0);
                self.mpv.command(&["loadfile", path, "replace", "-1", &start])?;
            } else {
                self.mpv.command(&["loadfile", path, "append"])?;
            }
        }
        (self.first, self.file, self.position_ms) = (Some(file), file, to);
        // Whatever mpv said before this is about the previous file.
        while self.mpv.event().is_some() {}
        Ok(())
    }
}
