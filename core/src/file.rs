//! Reads one audio file: tags, exact length, chapters, and an id for its audio.

use crate::audio_id::{audio_id, flac_audio_range, ogg_audio_range};
use crate::{Chapter, Result, frames, mp4};
use lofty::config::{ParseOptions, ParsingMode};
use lofty::file::{AudioFile, FileType};
use lofty::id3::v2::{Frame, FrameId, Id3v2Tag};
use lofty::ogg::tag::VorbisComments;
use lofty::picture::Picture;
use lofty::tag::Accessor;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{BufReader, Read, Seek, SeekFrom};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FileInfo {
    pub title: Option<String>,
    pub album: Option<String>,
    pub author: Option<String>,
    pub narrator: Option<String>,
    pub asin: Option<String>,
    pub disc: Option<u32>,
    pub track: Option<u32>,
    pub track_total: Option<u32>,
    pub duration_ms: u64,
    pub chapters: Vec<Chapter>,
    pub audio_id: String,
}

/// Some files have padding between the tag and the audio. `frames` looks as far.
pub(crate) const JUNK: usize = 1 << 20;

/// Takes an open file, not a path, because Android doesn't hand out normal paths.
pub fn read_file(file: impl Read + Seek) -> Result<FileInfo> {
    let mut r = BufReader::new(file);
    let raw = parse(&mut r, false)?;
    let audio = match raw.kind {
        FileType::Flac => flac_audio_range(&mut r)?,
        FileType::Opus => ogg_audio_range(&mut r, 2)?,
        FileType::Vorbis => ogg_audio_range(&mut r, 3)?,
        _ => raw.audio,
    };
    let (start, end) = audio.ok_or("no audio found")?;
    let duration_ms = raw.duration_ms;
    if duration_ms == 0 || start >= end {
        return Err("no audio found".into());
    }
    let mut chapters = raw.chapters;
    if chapters.is_empty() {
        chapters = chapter_comments(&raw.tags);
    }
    let get = |names: &[&str]| {
        let named = |name: &&str| raw.tags.iter().find(|(key, _)| key == name).map(|(_, value)| value.clone());
        names.iter().find_map(named)
    };
    let author = get(&["author", "aart", "tpe2", "albumartist", "album artist", "©art", "tpe1", "artist"]);
    // Audiobooks have no composer, so that field commonly names the narrator.
    let narrator = get(&["narrator", "narratedby", "©nrt", "performer", "©wrt", "tcom", "composer"]);
    Ok(FileInfo {
        title: get(&["©nam", "tit2", "title"]),
        album: get(&["©alb", "talb", "album"]),
        narrator: narrator.filter(|n| author.as_ref() != Some(n)),
        author,
        asin: get(&["asin", "audible_asin", "cdek"]),
        disc: raw.disc.filter(|n| *n > 0),
        track: raw.track.filter(|n| *n > 0),
        track_total: raw.track_total.filter(|n| *n > 0),
        chapters: tidy(chapters, duration_ms),
        duration_ms,
        audio_id: audio_id(&mut r, start, end)?,
    })
}

pub(crate) fn embedded_cover(file: impl Read + Seek) -> Option<Vec<u8>> {
    parse(&mut BufReader::new(file), true).ok()?.cover
}

struct Raw {
    kind: FileType,
    /// Lowercase names as each format spells them, with tidied values.
    tags: Vec<(String, String)>,
    disc: Option<u32>,
    track: Option<u32>,
    track_total: Option<u32>,
    chapters: Vec<Chapter>,
    duration_ms: u64,
    audio: Option<(u64, u64)>,
    cover: Option<Vec<u8>>,
}

fn parse(r: &mut (impl Read + Seek), cover: bool) -> Result<Raw> {
    let kind = kind(r)?;
    let mut raw = Raw {
        kind,
        tags: vec![],
        disc: None,
        track: None,
        track_total: None,
        chapters: vec![],
        duration_ms: 0,
        audio: None,
        cover: None,
    };
    r.seek(SeekFrom::Start(0))?;
    // MP3 and raw AAC are measured by `frames`, so a guess would be wasted work.
    let measured = matches!(kind, FileType::Mpeg | FileType::Aac);
    let mut options = ParseOptions::new().read_cover_art(cover).read_properties(!measured && !cover);
    options = options.parsing_mode(ParsingMode::Relaxed).max_junk_bytes(JUNK);
    match kind {
        FileType::Mp4 => {
            let f = mp4::read(r)?;
            if f.complete < 0.99 {
                return Err(format!("the file is incomplete, only {:.0}% of it is there", f.complete * 100.0).into());
            }
            (raw.disc, raw.track, raw.track_total) = (f.disc, f.track, f.track_total);
            (raw.chapters, raw.duration_ms, raw.audio, raw.cover) = (f.chapters, f.duration_ms, f.audio, f.cover);
            for (name, value) in f.tags {
                raw.add(&name, &value);
            }
        }
        FileType::Mpeg => {
            let f = lofty::mpeg::MpegFile::read_from(r, options)?;
            match (f.id3v2(), f.ape(), f.id3v1()) {
                (Some(tag), _, _) => raw.id3v2(tag),
                (_, Some(tag), _) => raw.basics(tag),
                (_, _, Some(tag)) => raw.basics(tag),
                _ => {}
            }
            if !cover {
                raw.measure(frames::mp3(r)?);
            }
        }
        FileType::Aac => {
            let f = lofty::aac::AacFile::read_from(r, options)?;
            if let Some(tag) = f.id3v2() {
                raw.id3v2(tag);
            }
            if !cover {
                raw.measure(frames::aac(r)?);
            }
        }
        FileType::Flac => {
            use lofty::ogg::OggPictureStorage;
            let f = lofty::flac::FlacFile::read_from(r, options)?;
            raw.duration_ms = f.properties().duration().as_millis() as u64;
            raw.cover = f.pictures().first().map(|(p, _)| p.data().to_vec());
            if let Some(tag) = f.vorbis_comments() {
                raw.vorbis(tag);
            }
        }
        FileType::Opus => {
            let f = lofty::ogg::OpusFile::read_from(r, options)?;
            raw.duration_ms = f.properties().duration().as_millis() as u64;
            raw.vorbis(f.vorbis_comments());
        }
        FileType::Vorbis => {
            let f = lofty::ogg::VorbisFile::read_from(r, options)?;
            raw.duration_ms = f.properties().duration().as_millis() as u64;
            raw.vorbis(f.vorbis_comments());
        }
        other => return Err(format!("{other:?} files are not supported").into()),
    }
    Ok(raw)
}

/// By content, because extensions lie.
fn kind(r: &mut (impl Read + Seek)) -> Result<FileType> {
    r.seek(SeekFrom::Start(0))?;
    let probe = lofty::probe::Probe::new(&mut *r).options(ParseOptions::new().max_junk_bytes(JUNK)).guess_file_type()?;
    probe.file_type().ok_or_else(|| "not an audio file".into())
}

impl Raw {
    fn add(&mut self, name: &str, value: &str) {
        let value = tidy_text(value);
        if !value.is_empty() {
            self.tags.push((name.to_lowercase(), value));
        }
    }

    fn numbers(&mut self, tag: &impl Accessor) {
        self.disc = tag.disk();
        self.track = tag.track();
        self.track_total = tag.track_total();
    }

    fn basics(&mut self, tag: &impl Accessor) {
        self.numbers(tag);
        for (name, value) in [("title", tag.title()), ("album", tag.album()), ("artist", tag.artist())] {
            self.add(name, &value.unwrap_or_default());
        }
    }

    fn picture<'a>(&mut self, mut pictures: impl Iterator<Item = &'a Picture>) {
        self.cover = pictures.next().map(|p| p.data().to_vec());
    }

    fn measure(&mut self, stream: Option<frames::Stream>) {
        if let Some(s) = stream {
            (self.audio, self.duration_ms) = (Some((s.start, s.end)), s.duration_ms);
        }
    }

    fn id3v2(&mut self, tag: &Id3v2Tag) {
        self.numbers(tag);
        let title = FrameId::Valid("TIT2".into());
        for frame in tag {
            match frame {
                Frame::Text(f) => self.add(f.id().as_str(), &f.value.replace('\0', ", ")),
                Frame::UserText(f) => self.add(&f.description, &f.content.replace('\0', ", ")),
                Frame::Picture(f) if self.cover.is_none() => self.cover = Some(f.picture.data().to_vec()),
                Frame::Chapter(f) => self.chapters.push(Chapter {
                    title: f.children.get_text(&title).unwrap_or_default().into(),
                    start_ms: f.times.start as u64,
                }),
                _ => {}
            }
        }
    }

    fn vorbis(&mut self, tag: &VorbisComments) {
        use lofty::ogg::OggPictureStorage;
        self.numbers(tag);
        for (name, value) in tag.items() {
            self.add(name, value);
        }
        if self.cover.is_none() {
            self.picture(tag.pictures().iter().map(|(p, _)| p));
        }
    }
}

/// Ogg, Opus and FLAC keep chapters as CHAPTER001=00:01:02.500 with CHAPTER001NAME=Title.
fn chapter_comments(tags: &[(String, String)]) -> Vec<Chapter> {
    let mut out = vec![];
    let names: HashMap<&str, &str> = tags.iter().rev().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    for (key, value) in tags {
        if !key.strip_prefix("chapter").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) {
            continue;
        }
        let time = value.split(':').try_fold(0.0, |total, part| part.trim().parse::<f64>().map(|n| total * 60.0 + n));
        let Ok(seconds) = time else { continue };
        let title = names.get(format!("{key}name").as_str()).map_or(String::new(), |t| t.to_string());
        out.push(Chapter { title, start_ms: (seconds * 1000.0).round() as u64 });
    }
    out
}

/// Every moment of a file must fall in exactly one named chapter.
fn tidy(mut chapters: Vec<Chapter>, duration_ms: u64) -> Vec<Chapter> {
    chapters.retain(|c| c.start_ms < duration_ms);
    chapters.sort_by_key(|c| c.start_ms);
    chapters.dedup_by_key(|c| c.start_ms);
    for (i, c) in chapters.iter_mut().enumerate() {
        c.title = tidy_text(&c.title);
        if c.title.is_empty() {
            c.title = format!("Chapter {}", i + 1);
        }
    }
    if let Some(first) = chapters.first_mut() {
        first.start_ms = 0;
    }
    chapters
}

fn tidy_text(s: &str) -> String {
    s.split(|c: char| c.is_whitespace() || c.is_control()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}
