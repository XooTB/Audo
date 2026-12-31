//! Reads one generated file of every kind and checks it against what was put in.

mod common;
use audo_core::{FileInfo, read_file};
use common::{Folder, Make};
use lofty::file::{AudioFile, TaggedFileExt};
use lofty::tag::{Accessor, TagExt};
use std::fs::File;
use std::path::Path;

fn read(path: &Path) -> FileInfo {
    read_file(File::open(path).unwrap()).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

const TAGS: &[(&str, &str)] = &[
    ("title", "Emma"),
    ("album", "Emma  (Unabridged)"),
    ("artist", "Jane Austen"),
    ("composer", "Juliet Stevenson"),
    ("track", "3/12"),
    ("disc", "2"),
];
const CHAPTERS: &[(f64, &str)] = &[(0.0, "Opening"), (2.5, "Ünïcode – chapter 2"), (6.25, "End")];

const FORMATS: &[(&str, &[&str])] = &[
    ("book.m4b", &["-c:a", "aac"]),
    ("book.m4a", &["-c:a", "aac", "-movflags", "+faststart"]),
    ("cbr.mp3", &["-c:a", "libmp3lame", "-b:a", "64k"]),
    ("vbr.mp3", &["-c:a", "libmp3lame", "-q:a", "4"]),
    ("low.mp3", &["-c:a", "libmp3lame", "-b:a", "32k", "-ar", "22050", "-ac", "1"]),
    ("book.opus", &["-c:a", "libopus", "-b:a", "48k"]),
    ("book.ogg", &["-c:a", "libvorbis"]),
    ("book.flac", &["-c:a", "flac"]),
];

#[test]
fn every_format_gives_tags_chapters_and_length() {
    let dir = Folder::new();
    for (name, args) in FORMATS {
        let path = dir.path(name);
        Make { seconds: 10.0, tags: TAGS, chapters: CHAPTERS, args, ..Default::default() }.to(&path);
        let i = read(&path);
        assert_eq!(i.title.as_deref(), Some("Emma"), "{name}");
        assert_eq!(i.album.as_deref(), Some("Emma (Unabridged)"), "{name}");
        assert_eq!(i.author.as_deref(), Some("Jane Austen"), "{name}");
        assert_eq!(i.narrator.as_deref(), Some("Juliet Stevenson"), "{name}");
        assert_eq!((i.track, i.track_total, i.disc), (Some(3), Some(12), Some(2)), "{name}");
        assert!(i.duration_ms.abs_diff(10_000) < 120, "{name}: {}", i.duration_ms);
        let chapters: Vec<_> = i.chapters.iter().map(|c| (c.start_ms as f64 / 1000.0, c.title.as_str())).collect();
        assert_eq!(chapters, CHAPTERS, "{name}");
    }
}

/// No tags, no chapters, no length: raw AAC has to be measured.
#[test]
fn raw_aac() {
    let dir = Folder::new();
    let path = dir.path("raw.aac");
    Make { seconds: 7.0, args: &["-c:a", "aac", "-map_metadata", "-1"], ..Default::default() }.to(&path);
    let i = read(&path);
    assert!(i.duration_ms.abs_diff(7_000) < 120, "{}", i.duration_ms);
    assert!(i.title.is_none() && i.chapters.is_empty());
}

#[test]
fn mp3_length_without_a_usable_header() {
    let dir = Folder::new();
    let make = |name: &str, seconds: f64, args: &[&str]| {
        let path = dir.path(name);
        Make { seconds, args, ..Default::default() }.to(&path);
        path
    };
    let variable = make("vbr.mp3", 61.0, &["-c:a", "libmp3lame", "-q:a", "5", "-write_xing", "0"]);
    assert!(read(&variable).duration_ms.abs_diff(61_000) < 120, "{}", read(&variable).duration_ms);
    let constant = make("cbr.mp3", 90.0, &["-c:a", "libmp3lame", "-b:a", "128k", "-write_xing", "0"]);
    assert!(read(&constant).duration_ms.abs_diff(90_000) < 120, "{}", read(&constant).duration_ms);

    // Glued together, the header of the first still claims 20 seconds.
    let first = make("first.mp3", 20.0, &["-c:a", "libmp3lame", "-q:a", "5"]);
    let glued = [std::fs::read(first).unwrap(), std::fs::read(variable).unwrap()].concat();
    let glued = dir.write("glued.mp3", &glued);
    assert!(read(&glued).duration_ms.abs_diff(81_000) < 250, "{}", read(&glued).duration_ms);
}

/// M4B holds chapters twice; each form must work without the other.
#[test]
fn both_kinds_of_mp4_chapters() {
    let dir = Folder::new();
    let path = dir.path("book.m4b");
    Make { seconds: 10.0, chapters: CHAPTERS, args: &["-c:a", "aac"], ..Default::default() }.to(&path);
    let whole = std::fs::read(&path).unwrap();
    for (hide, left) in [(b"chpl", "track"), (b"chap", "list")] {
        let mut bytes = whole.clone();
        let at = bytes.windows(4).rposition(|w| w == hide).expect("ffmpeg writes both kinds");
        bytes[at..at + 4].copy_from_slice(b"free");
        let titles: Vec<_> = read(&dir.write("one.m4b", &bytes)).chapters.into_iter().map(|c| c.title).collect();
        assert_eq!(titles, ["Opening", "Ünïcode – chapter 2", "End"], "only the {left}");
    }
}

#[test]
fn the_audio_id_ignores_tags_but_not_audio() {
    let dir = Folder::new();
    for (name, args) in FORMATS {
        let path = dir.path(name);
        Make { seconds: 30.0, tags: TAGS, args, ..Default::default() }.to(&path);
        let before = read(&path);
        let mut file = lofty::read_from_path(&path).unwrap();
        let tag = file.primary_tag_mut().unwrap();
        tag.set_title("Something else entirely".into());
        tag.set_comment("x".repeat(100_000));
        tag.save_to_path(&path, lofty::config::WriteOptions::default()).unwrap();
        let after = read(&path);
        assert_eq!(after.title.as_deref(), Some("Something else entirely"), "{name}");
        assert_eq!(after.audio_id, before.audio_id, "{name}: re-tagging changed the audio id");
        assert_eq!(after.duration_ms, before.duration_ms, "{name}");

        Make { seconds: 30.0, tags: TAGS, args, tone: 1, ..Default::default() }.to(&path);
        assert_ne!(read(&path).audio_id, before.audio_id, "{name}: other audio has the same id");
        assert!(file.properties().duration().as_secs() > 0);
    }
}

/// Some tools give the audio track a title tag for every chapter.
#[test]
fn track_tags_are_not_book_tags() {
    let dir = Folder::new();
    let path = dir.path("book.m4b");
    Make { tags: TAGS, args: &["-c:a", "aac"], ..Default::default() }.to(&path);
    let mut bytes = std::fs::read(&path).unwrap();
    let atom = |kind: &[u8], body: &[u8]| [&(body.len() as u32 + 8).to_be_bytes()[..], kind, body].concat();
    let name = atom(b"\xa9nam", &atom(b"data", &[&[0, 0, 0, 1, 0, 0, 0, 0], &b"Opening Credits"[..]].concat()));
    let hdlr = atom(b"hdlr", b"\0\0\0\0\0\0\0\0mdirappl\0\0\0\0\0\0\0\0\0");
    let udta = atom(b"udta", &atom(b"meta", &[&[0; 4][..], &hdlr, &atom(b"ilst", &name)].concat()));
    // moov is last in this file, so growing it moves nothing else.
    let find = |bytes: &[u8], kind: &[u8]| bytes.windows(4).rposition(|w| w == kind).unwrap() - 4;
    let (moov, trak) = (find(&bytes, b"moov"), find(&bytes, b"trak"));
    let size = |bytes: &[u8], at: usize| u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap());
    let trak_end = trak + size(&bytes, trak) as usize;
    for at in [moov, trak] {
        let grown = size(&bytes, at) + udta.len() as u32;
        bytes[at..at + 4].copy_from_slice(&grown.to_be_bytes());
    }
    bytes.splice(trak_end..trak_end, udta);
    assert_eq!(read(&dir.write("tagged.m4b", &bytes)).title.as_deref(), Some("Emma"));
}

#[test]
fn incomplete_and_wrong_files_are_refused() {
    let dir = Folder::new();
    let path = dir.path("book.m4b");
    Make { seconds: 20.0, args: &["-c:a", "aac", "-movflags", "+faststart"], ..Default::default() }.to(&path);
    let bytes = std::fs::read(&path).unwrap();
    let cut = dir.write("cut.m4b", &bytes[..bytes.len() / 2]);
    let error = read_file(File::open(cut).unwrap()).unwrap_err().to_string();
    assert!(error.contains("incomplete"), "{error}");
    for (name, content) in
        [("empty.mp3", &b""[..]), ("text.mp3", b"just some text, nothing to hear here"), ("zeros.m4b", &[0; 5000])]
    {
        assert!(read_file(File::open(dir.write(name, content)).unwrap()).is_err(), "{name}");
    }
}

/// Damaged files may be refused or half read, but must never crash or hang.
#[test]
fn damage_never_crashes() {
    std::thread::scope(|s| {
        for (name, args) in FORMATS {
            s.spawn(|| damage(name, args));
        }
    });
}

fn damage(name: &str, args: &[&str]) {
    let dir = Folder::new();
    let mut seed = 12345u64;
    let mut random = move |below: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed as usize % below
    };
    let path = dir.path(name);
    let cover = name.ends_with("m4b") || name.ends_with("mp3");
    Make { seconds: 10.0, tags: TAGS, chapters: CHAPTERS, cover, args, ..Default::default() }.to(&path);
    let whole = std::fs::read(&path).unwrap();
    for round in 0..400 {
        let mut bytes = whole.clone();
        if round % 4 == 0 {
            bytes.truncate(random(whole.len()));
        } else {
            // Half of the damage goes where the structure is: near the ends.
            for _ in 0..1 + random(8) {
                let at = match random(4) {
                    0 => random(bytes.len().min(2000)),
                    1 => bytes.len() - 1 - random(bytes.len().min(4000)),
                    _ => random(bytes.len()),
                };
                bytes[at] = random(256) as u8;
            }
        }
        if let Ok(info) = read_file(std::io::Cursor::new(bytes)) {
            assert!(info.chapters.iter().all(|c| c.start_ms < info.duration_ms));
        }
    }
}

#[test]
fn odd_but_playable_files() {
    let dir = Folder::new();
    let tags = [("title", "Dune")];
    // Padding between the tag and the audio.
    let path = dir.path("a.mp3");
    Make { seconds: 20.0, tags: &tags, args: &["-c:a", "libmp3lame"], ..Default::default() }.to(&path);
    let mut bytes = std::fs::read(&path).unwrap();
    let size = bytes[6..10].iter().fold(0, |n, b| n << 7 | *b as usize) + 10;
    for padding in [1500, 100_000] {
        bytes.splice(size..size, vec![0; padding]);
        let info = read(&dir.write("padded.mp3", &bytes));
        assert_eq!(info.title.as_deref(), Some("Dune"));
        assert!(info.duration_ms.abs_diff(20_000) < 100, "{info:?}");
    }

    // Made for streaming: no length, and the audio in many pieces.
    let path = dir.path("b.m4a");
    let args = ["-c:a", "aac", "-movflags", "+frag_keyframe+empty_moov+default_base_moof", "-frag_duration", "2000000"];
    Make { seconds: 20.0, tags: &tags, args: &args, ..Default::default() }.to(&path);
    let info = read(&path);
    assert!(info.duration_ms.abs_diff(20_000) < 100, "{info:?}");

    // One chapter of the track points nowhere. The list is fine.
    let path = dir.path("c.m4b");
    let chapters = [(0.0, "One"), (5.0, "Two"), (12.0, "Three")];
    Make { seconds: 20.0, tags: &tags, chapters: &chapters, args: &["-c:a", "aac"], ..Default::default() }.to(&path);
    let mut bytes = std::fs::read(&path).unwrap();
    let find = |what: &[u8], from: usize| from + bytes[from..].windows(4).position(|w| w == what).unwrap();
    let last = find(b"stco", find(b"text", find(b"moov", 0)));
    bytes[last + 12..last + 16].copy_from_slice(&[0x7F, 0xFF, 0xFF, 0xFF]);
    let info = read(&dir.write("damaged.m4b", &bytes));
    assert_eq!(info.chapters.iter().map(|c| c.title.as_str()).collect::<Vec<_>>(), ["One", "Two", "Three"]);
}

#[test]
fn nonsense_doesnt_take_long() {
    let start = std::time::Instant::now();
    let mut bytes = b"\0\0\0\x10ftypM4B \0\0\0\0".to_vec();
    bytes.extend(b"\0\0\0\x08free".repeat(5 << 20));
    let _ = audo_core::read_file(std::io::Cursor::new(bytes));
    assert!(start.elapsed().as_secs() < 3, "{:?}", start.elapsed());
}
