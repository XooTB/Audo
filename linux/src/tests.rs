//! Plays generated books without a window and without sound.

use crate::common::{Folder, Make};
use crate::playback::{News, Playback, Sleep, Update};
use audo_core::{Book, Library};
use std::path::Path;
use std::time::{Duration, Instant};

fn library(dir: &Path) -> (Library, Book) {
    let mut lib = Library::in_memory().unwrap();
    lib.add_folder(dir).unwrap();
    lib.rescan().unwrap();
    let book = lib.book(&lib.entries().unwrap()[0].audio_id).unwrap();
    (lib, book)
}

/// Updates until `done` says so, and returns how long that took.
fn until(p: &mut Playback, lib: &Library, mut done: impl FnMut(&Playback, &Update) -> bool) -> Duration {
    let start = Instant::now();
    loop {
        let update = p.update(lib).unwrap();
        if done(p, &update) {
            return start.elapsed();
        }
        assert!(start.elapsed() < Duration::from_secs(20), "still waiting at {} ms", p.position());
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn three_files(dir: &Folder) {
    for n in 1..=3 {
        Make { seconds: 4.0, tone: n, args: &["-c:a", "libmp3lame", "-b:a", "64k"], ..Default::default() }
            .to(&dir.path(&format!("Book/{n}.mp3")));
    }
}

#[test]
fn plays_across_files_and_remembers_the_place() {
    let dir = Folder::new();
    three_files(&dir);
    let (lib, book) = library(&dir.0);
    let second = book.position(1, 0);
    let mut p = Playback::new(Some("null"), &[]).unwrap();
    p.open(&lib, book.clone()).unwrap();
    p.seek(&lib, second - 500).unwrap();
    p.play(&lib).unwrap();
    until(&mut p, &lib, |p, _| p.position() > second + 300);
    p.pause(&lib).unwrap();
    let place = p.position();
    assert!(place < second + 800, "{place}");
    assert_eq!(lib.resume(&book).unwrap().unwrap().position_ms, place);

    // Back into the first file, which is no longer loaded, and forward by chapters.
    p.seek(&lib, 1000).unwrap();
    p.play(&lib).unwrap();
    until(&mut p, &lib, |p, u| u.sound || p.position() > 1100);
    assert!(p.position() < 1500);
    p.skip_chapter(&lib, true).unwrap();
    p.skip_chapter(&lib, true).unwrap();
    assert_eq!(p.position(), book.chapters[2].start_ms);
    p.skip_chapter(&lib, true).unwrap();
    assert_eq!(p.position(), book.chapters[2].start_ms, "the last chapter has no next one");
    p.skip_chapter(&lib, false).unwrap();
    assert_eq!(p.position(), book.chapters[1].start_ms);

    // To the very end, then over again.
    p.seek(&lib, book.duration_ms - 700).unwrap();
    until(&mut p, &lib, |_, u| u.stopped);
    assert_eq!((p.position(), p.playing()), (book.duration_ms, false));
    assert!(lib.is_finished(&book.audio_id).unwrap());
    p.play(&lib).unwrap();
    until(&mut p, &lib, |p, _| p.position() > 200);
    assert!(p.position() < 1000);
}

#[test]
fn starts_in_any_language() {
    unsafe extern "C" {
        fn setlocale(category: i32, locale: *const std::ffi::c_char) -> *const std::ffi::c_char;
    }
    unsafe { setlocale(6, c"".as_ptr()) }; // everything as the system has it, which is what GTK does
    assert!(Playback::new(Some("null"), &[]).is_ok());
}

#[test]
fn speed_and_sleep_timer() {
    let dir = Folder::new();
    three_files(&dir);
    let (lib, book) = library(&dir.0);
    let mut p = Playback::new(Some("null"), &[]).unwrap();
    p.open(&lib, book.clone()).unwrap();
    p.set_speed(&lib, 2.0000001).unwrap();
    p.set_sleep(Some(Sleep::Time(1000.0)));
    p.play(&lib).unwrap();
    let took = until(&mut p, &lib, |_, u| u.stopped);
    assert!(took.as_millis().abs_diff(1000) < 150, "{took:?}");
    assert!(p.position().abs_diff(2000) < 400, "twice the speed: {}", p.position());
    assert_eq!((p.playing(), p.sleep()), (false, None));

    p.sleep_at_chapter_end();
    p.play(&lib).unwrap();
    until(&mut p, &lib, |_, u| u.stopped);
    assert!(p.position().abs_diff(book.chapters[1].start_ms) < 200, "{}", p.position());

    // The speed belongs to the book.
    let mut again = Playback::new(Some("null"), &[]).unwrap();
    again.open(&lib, book).unwrap();
    assert_eq!(again.speed(), 2.0);
}

/// How loud the sound is that comes out, not what the app believes.
#[test]
fn volume_and_mute() {
    let dir = Folder::new();
    three_files(&dir);
    let loudest = |name: &str, set: fn(&mut Playback)| {
        let (lib, book) = library(&dir.0);
        let pcm = dir.path(name);
        let more = [("ao-pcm-file", pcm.to_str().unwrap()), ("ao-pcm-waveheader", "no"), ("audio-format", "s16")];
        let mut p = Playback::new(Some("pcm"), &more).unwrap();
        p.open(&lib, book).unwrap();
        set(&mut p);
        p.play(&lib).unwrap();
        until(&mut p, &lib, |_, u| u.stopped);
        drop(p);
        let sound = std::fs::read(&pcm).unwrap();
        assert!(sound.len() > 100_000);
        sound.as_chunks().0.iter().map(|b| i16::from_le_bytes(*b).unsigned_abs()).max().unwrap() as f64
    };
    let full = loudest("full", |_| {});
    let half = loudest("half", |p| p.set_volume(50.0)) / full;
    assert!(full > 1000.0 && (0.1..0.15).contains(&half), "ears hear an eighth as about half: {full}, {half}");
    assert_eq!(loudest("muted", |p| p.toggle_mute()), 0.0);
    let back = |p: &mut Playback| {
        p.set_volume(50.0);
        p.toggle_mute();
        p.toggle_mute();
    };
    assert!((loudest("back", back) / full - half).abs() < 0.01);

    let mut p = Playback::new(Some("null"), &[]).unwrap();
    p.set_volume(3.0);
    p.set_volume(-5.0);
    assert_eq!(p.volume(), 0.0);
    p.toggle_mute();
    assert_eq!(p.volume(), 20.0, "coming back from silence is heard");
    p.set_volume(900.0);
    assert_eq!(p.volume(), 100.0);
}

#[test]
fn the_last_moment_still_ends() {
    let dir = Folder::new();
    three_files(&dir);
    for before_end in [150, 30, 1, 0] {
        for wait in [false, true] {
            let (lib, book) = library(&dir.0); // a new one, or it would start over from the beginning
            let mut p = Playback::new(Some("null"), &[]).unwrap();
            p.open(&lib, book.clone()).unwrap();
            if wait {
                until(&mut p, &lib, |_, u| u.sound);
            }
            p.seek(&lib, book.duration_ms - before_end).unwrap();
            p.play(&lib).unwrap();
            let took = until(&mut p, &lib, |_, u| u.stopped);
            assert!(took < Duration::from_secs(2), "{before_end} ms before the end, {took:?}");
        }
    }
}

#[test]
fn a_missing_file_is_reported() {
    let dir = Folder::new();
    three_files(&dir);
    let (lib, book) = library(&dir.0);
    for f in &book.files {
        std::fs::remove_file(&f.path).unwrap();
    }
    let mut p = Playback::new(Some("null"), &[]).unwrap();
    p.open(&lib, book).unwrap();
    p.play(&lib).unwrap();
    let mut error = None;
    until(&mut p, &lib, |_, u| {
        error = error.take().or(u.error.clone());
        u.stopped
    });
    assert!(error.is_some());
    assert_eq!(p.position(), 0, "the place is not lost");
}

/// mpv says "the end" in this case, too.
#[test]
fn sound_that_breaks_off_is_not_the_end() {
    let dir = Folder::new();
    let path = dir.path("book.mp3");
    Make { seconds: 60.0, args: &["-c:a", "libmp3lame", "-b:a", "64k"], ..Default::default() }.to(&path);
    let (lib, book) = library(&dir.0);
    let file = std::fs::File::options().write(true).open(&path).unwrap();
    file.set_len(file.metadata().unwrap().len() / 2).unwrap();
    let mut p = Playback::new(Some("null"), &[]).unwrap();
    p.open(&lib, book.clone()).unwrap();
    p.seek(&lib, 28_000).unwrap();
    p.play(&lib).unwrap();
    let mut error = None;
    until(&mut p, &lib, |_, u| {
        error = error.take().or(u.error.clone());
        u.stopped
    });
    assert!(error.is_some() && p.position().abs_diff(30_000) < 1000, "{error:?} at {}", p.position());
    assert!(!lib.is_finished(&book.audio_id).unwrap());
    assert!(lib.resume(&book).unwrap().unwrap().position_ms.abs_diff(30_000) < 1000);
}

#[test]
fn a_disk_that_comes_back_plays_again() {
    let dir = Folder::new();
    three_files(&dir);
    let (lib, book) = library(&dir.0);
    let away = dir.0.with_extension("away");
    std::fs::rename(&dir.0, &away).unwrap();
    let mut p = Playback::new(Some("null"), &[]).unwrap();
    p.open(&lib, book).unwrap();
    until(&mut p, &lib, |_, u| u.error.is_some());
    std::fs::rename(&away, &dir.0).unwrap();
    p.play(&lib).unwrap();
    until(&mut p, &lib, |p, _| p.position() > 200);
}

#[test]
fn next_chapter_while_paused() {
    for (name, codec) in [("a.m4b", "aac"), ("a.mp3", "libmp3lame"), ("a.opus", "libopus"), ("a.flac", "flac")] {
        let dir = Folder::new();
        let chapters = [(0.0, "One"), (10.0, "Two"), (20.0, "Three"), (30.0, "Four")];
        Make { seconds: 40.0, chapters: &chapters, args: &["-c:a", codec], ..Default::default() }.to(&dir.path(name));
        let (lib, book) = library(&dir.0);
        let mut p = Playback::new(Some("null"), &[]).unwrap();
        p.open(&lib, book.clone()).unwrap();
        for chapter in 1..4 {
            p.skip_chapter(&lib, true).unwrap();
            until(&mut p, &lib, |_, u| u.sound);
            // It says where it is a moment later.
            let start = Instant::now();
            until(&mut p, &lib, |_, _| start.elapsed() > Duration::from_millis(150));
            assert_eq!(book.chapter_at(p.position()), chapter, "{name} at {}", p.position());
        }
        drop(p);
        assert_eq!(lib.resume(&book).unwrap().unwrap().position_ms, book.chapters[3].start_ms, "a picked place is kept");
    }
}

/// Dune and Emma, and the player after a place was picked in Dune and Emma was opened.
fn picked_in_another_book(dir: &Folder) -> (Library, Book, Book, Playback) {
    for (tone, name) in [(1, "Dune"), (2, "Emma")] {
        let args = ["-c:a", "libmp3lame", "-b:a", "64k"];
        Make { seconds: 8.0, tone, tags: &[("title", name)], args: &args, ..Default::default() }
            .to(&dir.path(&format!("{name}/a.mp3")));
    }
    let (lib, dune) = library(&dir.0);
    let emma = lib.book(&lib.entries().unwrap()[1].audio_id).unwrap();
    assert_eq!((dune.title.as_str(), emma.title.as_str()), ("Dune", "Emma"));
    let mut p = Playback::new(Some("null"), &[]).unwrap();
    p.open(&lib, dune.clone()).unwrap();
    p.seek(&lib, 1000).unwrap();
    p.open(&lib, emma.clone()).unwrap();
    (lib, dune, emma, p)
}

#[test]
fn a_picked_place_stays_with_its_book() {
    let dir = Folder::new();
    let (lib, dune, emma, mut p) = picked_in_another_book(&dir);
    p.seek(&lib, 5000).unwrap();
    let place = |book: &Book| lib.resume(book).unwrap().map(|r| r.place_ms);
    assert_eq!((place(&dune), place(&emma)), (Some(1000), Some(5000)));
}

#[test]
fn a_place_picked_in_another_book_doesnt_stop_following() {
    let dir = Folder::new();
    let (lib, _, emma, mut p) = picked_in_another_book(&dir);
    let me = lib.device().unwrap();
    lib.set_setting("device", Some("another")).unwrap();
    let there = lib.start_listening(&emma, 0).unwrap();
    lib.stop_listening(there, &emma, 3000).unwrap();
    lib.set_setting("device", Some(&me)).unwrap();
    assert_eq!(p.news(&lib).unwrap(), News::Followed);
    assert_eq!(p.position(), 3000);
}

#[test]
fn a_full_disk_doesnt_stop_the_sound() {
    let dir = Folder::new();
    three_files(&dir);
    let path = dir.path("library.db");
    let mut lib = Library::open(&path).unwrap();
    lib.add_folder(&dir.0).unwrap();
    lib.rescan().unwrap();
    let book = lib.book(&lib.entries().unwrap()[0].audio_id).unwrap();
    let db = rusqlite::Connection::open(&path).unwrap();
    for change in ["INSERT", "UPDATE"] {
        let full = "SELECT RAISE(FAIL, 'database or disk is full')";
        db.execute_batch(&format!("CREATE TRIGGER full_{change} BEFORE {change} ON record BEGIN {full}; END")).unwrap();
    }
    let mut p = Playback::new(Some("null"), &[]).unwrap();
    p.open(&lib, book.clone()).unwrap();
    p.set_sleep(Some(Sleep::Time(2500.0)));
    p.play(&lib).unwrap();
    assert!(p.problem().is_some());
    p.seek(&lib, 5000).unwrap();
    until(&mut p, &lib, |_, u| u.stopped);
    assert!(p.position() > 6000 && p.sleep().is_none(), "{} {:?}", p.position(), p.sleep());
    assert_eq!(p.problem(), None, "it is told only once");
    db.execute_batch("DROP TRIGGER full_INSERT; DROP TRIGGER full_UPDATE").unwrap();
    p.play(&lib).unwrap();
    p.pause(&lib).unwrap();
    assert!(lib.resume(&book).unwrap().unwrap().position_ms > 6000);
}

/// Jumps to known spots in noise and finds out where the sound really came from.
#[test]
fn seeking_is_accurate_in_every_format() {
    const RATE: usize = 8000;
    const SECONDS: usize = 250; // the output buffers 8 s, so stay clear of the end
    let dir = Folder::new();
    let source = dir.path("source.wav");
    let ffmpeg = |args: &[&str], out: &Path| {
        let ok = std::process::Command::new("ffmpeg").args(["-v", "error", "-y"]).args(args).arg(out).status().unwrap();
        assert!(ok.success());
    };
    let noise = format!(
        "anoisesrc=d={SECONDS}:r=44100:seed=7:a=0.5,lowpass=1500,lowpass=1500,volume='0.4+0.6*gt(mod(t,20),10)':eval=frame"
    );
    ffmpeg(&["-f", "lavfi", "-i", &noise], &source);
    let raw = dir.path("source.raw");
    let input = source.to_str().unwrap();
    ffmpeg(&["-i", input, "-ar", "8000", "-ac", "1", "-f", "s16le"], &raw);
    let samples = |path: &Path| -> Vec<f32> {
        std::fs::read(path).unwrap().as_chunks().0.iter().map(|b| i16::from_le_bytes(*b) as f32).collect()
    };
    let original = samples(&raw);

    let formats: &[(&str, &[&str])] = &[
        ("aac.m4b", &["-c:a", "aac", "-b:a", "64k"]),
        ("cbr.mp3", &["-c:a", "libmp3lame", "-b:a", "64k"]),
        ("cbr-bare.mp3", &["-c:a", "libmp3lame", "-b:a", "64k", "-write_xing", "0"]),
        ("vbr.mp3", &["-c:a", "libmp3lame", "-q:a", "6"]),
        ("vbr-bare.mp3", &["-c:a", "libmp3lame", "-q:a", "6", "-write_xing", "0"]),
        ("raw.aac", &["-c:a", "aac", "-b:a", "64k"]),
        ("book.opus", &["-c:a", "libopus", "-b:a", "48k"]),
        ("book.ogg", &["-c:a", "libvorbis"]),
        ("book.flac", &["-c:a", "flac"]),
    ];
    // Finds the captured quarter of a second around the spot it should come from.
    let error_ms = |heard: &[f32], wanted_ms: u64| -> f64 {
        let heard = &heard[RATE / 10..][..RATE / 4];
        let wanted = wanted_ms as usize * RATE / 1000 + RATE / 10;
        let dot = |a: &[f32], b: &[f32]| -> f32 { a.iter().zip(b).map(|(a, b)| a * b).sum() };
        let score = |at: usize| dot(&original[at..], heard);
        let best = (wanted.saturating_sub(RATE / 2)..wanted + RATE / 2).max_by(|a, b| score(*a).total_cmp(&score(*b))).unwrap();
        let there = &original[best..][..heard.len()];
        let fit = score(best) / (dot(heard, heard) * dot(there, there)).sqrt();
        assert!(fit > 0.8, "the sound at {wanted_ms} ms is from somewhere else, fit {fit}");
        (best as f64 - wanted as f64) * 1000.0 / RATE as f64
    };
    let results: Vec<String> = std::thread::scope(|s| {
        let jobs: Vec<_> = formats
            .iter()
            .map(|(name, args)| {
                let (dir, error_ms, samples, ffmpeg) = (&dir, &error_ms, &samples, &ffmpeg);
                s.spawn(move || {
                    let path = dir.path(&format!("{name}-dir/{name}"));
                    ffmpeg(&[&["-i", input], *args].concat(), &path);
                    let (lib, book) = library(path.parent().unwrap());
                    let mut worst = (0.0f64, String::new());
                    for (i, wanted) in [100, 61_234, 150_000, 233_333].into_iter().enumerate() {
                        for by_seek in [false, true] {
                            let pcm = dir.path(&format!("{name}-{i}-{by_seek}.pcm"));
                            let out = pcm.to_str().unwrap();
                            let more = [
                                ("ao-pcm-file", out),
                                ("ao-pcm-waveheader", "no"),
                                ("audio-samplerate", "8000"),
                                ("audio-channels", "mono"),
                                ("audio-format", "s16"),
                            ];
                            let mut p = Playback::new(Some("pcm"), &more).unwrap();
                            p.open(&lib, book.clone()).unwrap();
                            if by_seek {
                                // The file is open and paused, so this is a seek and not a load.
                                until(&mut p, &lib, |_, u| u.sound);
                            }
                            p.seek(&lib, wanted).unwrap();
                            p.play(&lib).unwrap();
                            until(&mut p, &lib, |_, _| std::fs::metadata(&pcm).is_ok_and(|m| m.len() as usize > RATE));
                            drop(p);
                            let error = error_ms(&samples(&pcm), wanted);
                            if error.abs() >= worst.0.abs() {
                                worst = (error, format!("at {wanted}, by seek: {by_seek}"));
                            }
                        }
                    }
                    format!("{name:14} {:6.1} ms  {}", worst.0, worst.1)
                })
            })
            .collect();
        jobs.into_iter().map(|j| j.join().unwrap()).collect()
    });
    println!("{}", results.join("\n"));
    for line in &results {
        let ms: f64 = line[14..21].trim().parse().unwrap();
        assert!(ms.abs() < 100.0, "{line}");
    }
}
