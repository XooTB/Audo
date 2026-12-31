//! Reads M4B, M4A and MP4 files: tags, length, chapters and where the audio is.
//!
//! Done here because lofty has no MP4 chapters, and mixes up tags of the book with tags of a
//! track, where some tools put a title for every chapter.
//!
//! Chapters come in two forms: a text track that the audio track points to (QuickTime), and a
//! `chpl` list (Nero), which can hold 255 at most. Many files carry both.

use crate::Chapter;
use std::io::{Read, Result, Seek, SeekFrom};

/// More than any real tag or chapter list needs; stops a damaged file from exhausting memory.
const MAX_ATOM: u64 = 16 << 20;
const MAX_CHAPTERS: usize = 10_000;
/// A day of audio made for streaming has some 100,000.
const MAX_ATOMS: usize = 200_000;

#[derive(Clone, Copy)]
struct Atom {
    kind: [u8; 4],
    start: u64,
    end: u64,
    /// Bytes the atom claims beyond the end of the file.
    lacking: u64,
}

#[derive(Default)]
pub(crate) struct Mp4 {
    pub tags: Vec<(String, String)>,
    pub disc: Option<u32>,
    pub track: Option<u32>,
    pub track_total: Option<u32>,
    pub cover: Option<Vec<u8>>,
    pub chapters: Vec<Chapter>,
    pub duration_ms: u64,
    pub audio: Option<(u64, u64)>,
    /// How much of the audio is really there, from 0 to 1.
    pub complete: f64,
}

pub(crate) fn read(r: &mut (impl Read + Seek)) -> Result<Mp4> {
    let mut out = Mp4::default();
    let len = r.seek(SeekFrom::End(0))?;
    let top = atoms(r, 0, len)?;
    if let Some(data) = top.iter().filter(|a| &a.kind == b"mdat").max_by_key(|a| a.end - a.start) {
        out.audio = Some((data.start, data.end));
        out.complete = (data.end - data.start) as f64 / (data.end - data.start + data.lacking).max(1) as f64;
    }
    let Some(moov) = top.iter().copied().find(|a| &a.kind == b"moov") else {
        return Ok(out);
    };
    let traks: Vec<Atom> = atoms(r, moov.start, moov.end)?.into_iter().filter(|a| &a.kind == b"trak").collect();
    for t in &traks {
        if handler(r, *t)? == *b"soun" {
            if let Some(mdhd) = find(r, t.start, t.end, &[b"mdia", b"mdhd"])? {
                let mdhd = content(r, mdhd)?;
                out.duration_ms = duration(&mdhd).unwrap_or(0);
                if out.duration_ms == 0 {
                    let scale = u32_at(&mdhd, if mdhd.first() == Some(&1) { 20 } else { 12 }).unwrap_or(0) as u64;
                    let units = in_fragments(r, &top, moov, *t)?;
                    out.duration_ms = units.saturating_mul(1000).checked_div(scale).unwrap_or(0);
                }
            }
            break;
        }
    }
    if let Some(meta) = find(r, moov.start, moov.end, &[b"udta", b"meta"])? {
        // QuickTime leaves out the version field that MP4 has here.
        let plain = content(r, Atom { end: meta.end.min(meta.start + 8), ..meta })?.get(4..8) == Some(b"hdlr");
        let start = if plain { meta.start } else { meta.start + 4 };
        if let Some(list) = find(r, start, meta.end, &[b"ilst"])? {
            for item in atoms(r, list.start, list.end)? {
                tag(r, item, &mut out)?;
            }
        }
    }
    let from_list = match find(r, moov.start, moov.end, &[b"udta", b"chpl"])? {
        Some(chpl) => nero_list(&content(r, chpl)?).unwrap_or_default(),
        None => vec![],
    };
    let from_track = chapter_track(r, &traks).unwrap_or_default(); // damaged ones are no reason to refuse the book
    out.chapters = if from_track.len() >= from_list.len() { from_track } else { from_list };
    Ok(out)
}

fn tag(r: &mut (impl Read + Seek), item: Atom, out: &mut Mp4) -> Result<()> {
    let mut name: String = item.kind.iter().map(|b| *b as char).collect();
    for part in atoms(r, item.start, item.end)? {
        let body = content(r, part)?;
        let Some(value) = body.get(8..) else { continue };
        let pair = |at: usize| value.get(at..at + 2).map(|b| u16::from_be_bytes([b[0], b[1]]) as u32);
        match (&part.kind, &item.kind, body[3]) {
            (b"name", b"----", _) => name = String::from_utf8_lossy(&body[4..]).into(),
            (b"data", b"trkn", _) => (out.track, out.track_total) = (pair(2), pair(4)),
            (b"data", b"disk", _) => out.disc = pair(2),
            (b"data", b"covr", _) => out.cover = out.cover.take().or_else(|| Some(value.to_vec())),
            (b"data", _, 1) => out.tags.push((name.clone(), String::from_utf8_lossy(value).into())),
            (b"data", _, 2) => {
                let units: Vec<u16> = value.as_chunks().0.iter().map(|b| u16::from_be_bytes(*b)).collect();
                out.tags.push((name.clone(), String::from_utf16_lossy(&units)));
            }
            _ => {}
        }
    }
    Ok(())
}

fn handler(r: &mut (impl Read + Seek), trak: Atom) -> Result<[u8; 4]> {
    let Some(hdlr) = find(r, trak.start, trak.end, &[b"mdia", b"hdlr"])? else { return Ok([0; 4]) };
    Ok(content(r, hdlr)?.get(8..12).map_or([0; 4], |b| b.try_into().unwrap()))
}

fn duration(mdhd: &[u8]) -> Option<u64> {
    let long = mdhd.first()? == &1;
    let scale = u32_at(mdhd, if long { 20 } else { 12 })? as u64;
    let units = if long { u64::from_be_bytes(mdhd.get(24..32)?.try_into().ok()?) } else { u32_at(mdhd, 16)? as u64 };
    units.checked_mul(1000)?.checked_div(scale)
}

/// Files made for streaming give no length. It is the sum of all samples in all fragments.
fn in_fragments(r: &mut (impl Read + Seek), top: &[Atom], moov: Atom, trak: Atom) -> Result<u64> {
    let flags = |b: &[u8]| u32_at(b, 0).unwrap_or(0) & 0xFF_FFFF;
    let mut body = |start, end, path: &[&[u8; 4]]| match find(r, start, end, path) {
        Ok(Some(a)) => content(r, a),
        other => other.map(|_| vec![]),
    };
    let tkhd = body(trak.start, trak.end, &[b"tkhd"])?;
    let track = u32_at(&tkhd, if tkhd.first() == Some(&1) { 20 } else { 12 });
    let trex = body(moov.start, moov.end, &[b"mvex", b"trex"])?;
    let usual = u32_at(&trex, 12).unwrap_or(0) as u64;
    let mut total = 0u64;
    for moof in top.iter().filter(|a| &a.kind == b"moof") {
        for traf in atoms(r, moof.start, moof.end)?.into_iter().filter(|a| &a.kind == b"traf") {
            let mut usual = usual;
            for a in atoms(r, traf.start, traf.end)? {
                if !matches!(&a.kind, b"tfhd" | b"trun") {
                    continue;
                }
                let b = content(r, a)?;
                let has = |flag: u32| (flags(&b) & flag != 0) as usize;
                if &a.kind == b"tfhd" {
                    if u32_at(&b, 4) != track {
                        break;
                    }
                    if has(8) == 1 {
                        usual = u32_at(&b, 8 + 8 * has(1) + 4 * has(2)).unwrap_or(0) as u64;
                    }
                    continue;
                }
                let count = u32_at(&b, 4).unwrap_or(0) as usize;
                let each = 4 * (has(0x100) + has(0x200) + has(0x400) + has(0x800));
                let samples = b.get(8 + 4 * has(1) + 4 * has(4)..).unwrap_or_default();
                total += match has(0x100) {
                    1 => samples.chunks_exact(each).take(count).map(|s| u32_at(s, 0).unwrap_or(0) as u64).sum(),
                    _ => usual * count as u64,
                };
            }
        }
    }
    Ok(total)
}

fn nero_list(b: &[u8]) -> Option<Vec<Chapter>> {
    let mut at = if *b.first()? == 0 { 4 } else { 8 };
    let count = *b.get(at)?;
    at += 1;
    let mut out = vec![];
    for _ in 0..count {
        let start = u64::from_be_bytes(b.get(at..at + 8)?.try_into().ok()?);
        let len = *b.get(at + 8)? as usize;
        let title = b.get(at + 9..at + 9 + len)?;
        out.push(Chapter { title: String::from_utf8_lossy(title).into(), start_ms: start / 10_000 });
        at += 9 + len;
    }
    Some(out)
}

fn chapter_track(r: &mut (impl Read + Seek), traks: &[Atom]) -> Result<Vec<Chapter>> {
    let mut wanted = vec![];
    for t in traks {
        if let Some(chap) = find(r, t.start, t.end, &[b"tref", b"chap"])? {
            wanted.extend(u32s(&content(r, chap)?));
        }
    }
    for t in traks {
        let Some(tkhd) = find(r, t.start, t.end, &[b"tkhd"])? else { continue };
        let tkhd = content(r, tkhd)?;
        let id = u32_at(&tkhd, if tkhd.first() == Some(&1) { 20 } else { 12 });
        // The reference can also name a track of pictures, one per chapter.
        if id.is_some_and(|id| wanted.contains(&id)) && matches!(&handler(r, *t)?, b"text" | b"sbtl") {
            return text_samples(r, *t);
        }
    }
    Ok(vec![])
}

fn text_samples(r: &mut (impl Read + Seek), trak: Atom) -> Result<Vec<Chapter>> {
    let mut table = |path: &[&[u8; 4]]| -> Result<Vec<u8>> {
        match find(r, trak.start, trak.end, path)? {
            Some(a) => content(r, a),
            None => Ok(vec![]),
        }
    };
    let mdhd = table(&[b"mdia", b"mdhd"])?;
    let times = table(&[b"mdia", b"minf", b"stbl", b"stts"])?;
    let sizes = table(&[b"mdia", b"minf", b"stbl", b"stsz"])?;
    let per_chunk = table(&[b"mdia", b"minf", b"stbl", b"stsc"])?;
    let chunks32 = table(&[b"mdia", b"minf", b"stbl", b"stco"])?;
    let chunks64 = table(&[b"mdia", b"minf", b"stbl", b"co64"])?;

    let scale = u32_at(&mdhd, if mdhd.first() == Some(&1) { 20 } else { 12 }).unwrap_or(0) as u64;
    if scale == 0 {
        return Ok(vec![]);
    }
    let durations = u32s(times.get(8..).unwrap_or_default());
    let runs = durations.as_chunks().0.iter();
    let mut durations = runs.flat_map(|[count, each]| std::iter::repeat_n(*each as u64, *count as usize));
    let fixed = u32_at(&sizes, 4).unwrap_or(0);
    let count = (u32_at(&sizes, 8).unwrap_or(0) as usize).min(MAX_CHAPTERS);
    let sizes: Vec<u32> = match fixed {
        0 => u32s(sizes.get(12..).unwrap_or_default()).into_iter().take(count).collect(),
        n => vec![n; count],
    };
    let chunks: Vec<u64> = if chunks64.is_empty() {
        u32s(chunks32.get(8..).unwrap_or_default()).into_iter().map(u64::from).collect()
    } else {
        chunks64.get(8..).unwrap_or_default().as_chunks().0.iter().map(|b| u64::from_be_bytes(*b)).collect()
    };
    let runs = u32s(per_chunk.get(8..).unwrap_or_default());

    let mut out = vec![];
    let mut sizes = sizes.into_iter();
    let mut runs = runs.as_chunks().0.iter().peekable();
    let mut in_chunk = 1;
    let mut now = 0u64;
    for (i, chunk) in chunks.into_iter().enumerate() {
        if sizes.len() == 0 {
            break;
        }
        while let Some([_, count, _]) = runs.next_if(|[first, _, _]| *first as usize <= i + 1) {
            in_chunk = *count;
        }
        let mut at = chunk;
        for size in sizes.by_ref().take(in_chunk as usize) {
            let mut raw = vec![0; size.min(2048) as usize];
            r.seek(SeekFrom::Start(at))?;
            r.read_exact(&mut raw)?;
            out.push(Chapter { title: text(&raw), start_ms: now * 1000 / scale });
            now = now.saturating_add(durations.next().unwrap_or(0));
            at += size as u64;
        }
    }
    Ok(out)
}

/// A length, then UTF-8, or UTF-16 if it starts with a byte order mark.
fn text(raw: &[u8]) -> String {
    let len = raw.get(..2).map_or(0, |b| u16::from_be_bytes([b[0], b[1]]) as usize);
    let body = raw.get(2..).unwrap_or_default();
    let body = &body[..len.min(body.len())];
    let utf16 = |read: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = body[2..].as_chunks().0.iter().map(|b| read(*b)).collect();
        String::from_utf16_lossy(&units)
    };
    match body {
        [0xFE, 0xFF, ..] => utf16(u16::from_be_bytes),
        [0xFF, 0xFE, ..] => utf16(u16::from_le_bytes),
        _ => String::from_utf8_lossy(body).into(),
    }
}

fn atoms(r: &mut (impl Read + Seek), start: u64, end: u64) -> Result<Vec<Atom>> {
    let mut out = vec![];
    let mut at = start;
    while at + 8 <= end && out.len() < MAX_ATOMS {
        r.seek(SeekFrom::Start(at))?;
        let mut head = [0; 8];
        r.read_exact(&mut head)?;
        let kind = head[4..].try_into().unwrap();
        let mut header = 8;
        let mut size = u32::from_be_bytes(head[..4].try_into().unwrap()) as u64;
        if size == 1 {
            r.read_exact(&mut head)?;
            header = 16;
            size = u64::from_be_bytes(head);
        } else if size == 0 {
            size = end - at;
        }
        if size < header {
            break;
        }
        let claimed = at.saturating_add(size);
        let stop = claimed.min(end);
        out.push(Atom { kind, start: (at + header).min(stop), end: stop, lacking: claimed - stop });
        at = stop;
    }
    Ok(out)
}

fn find(r: &mut (impl Read + Seek), start: u64, end: u64, path: &[&[u8; 4]]) -> Result<Option<Atom>> {
    let Some(atom) = atoms(r, start, end)?.into_iter().find(|a| &a.kind == path[0]) else {
        return Ok(None);
    };
    if path.len() == 1 { Ok(Some(atom)) } else { find(r, atom.start, atom.end, &path[1..]) }
}

fn content(r: &mut (impl Read + Seek), a: Atom) -> Result<Vec<u8>> {
    let mut out = vec![];
    r.seek(SeekFrom::Start(a.start))?;
    r.take((a.end - a.start).min(MAX_ATOM)).read_to_end(&mut out)?;
    Ok(out)
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn u32s(b: &[u8]) -> Vec<u32> {
    b.as_chunks().0.iter().map(|b| u32::from_be_bytes(*b)).collect()
}
