//! Exact length of MP3 and raw AAC, which don't reliably say how long they are.
//!
//! An MP3 may start with a header giving its frame count. Without one, or when it is wrong
//! because files were glued together, its size gives the length if the bitrate never changes.
//! If it does, the only honest answer is to walk every frame.

use std::io::{Read, Result, Seek, SeekFrom};

pub(crate) struct Stream {
    /// Where the audio is, leaving out tags at both ends.
    pub start: u64,
    pub end: u64,
    pub duration_ms: u64,
}

struct Frame {
    len: usize,
    samples: u32,
    rate: u32,
    kbps: u32,
}

/// Bytes needed to read any frame header.
const HEAD: usize = 7;

pub(crate) fn mp3(r: &mut (impl Read + Seek)) -> Result<Option<Stream>> {
    let Some((start, end)) = audio_range(r, mp3_frame)? else { return Ok(None) };
    let head = read_at(r, start, 256)?;
    let first = mp3_frame(&head).expect("audio_range starts at a frame");
    let duration_ms = match counted_frames(&head) {
        // A header for less audio than the file holds describes only the first of several glued files.
        Some((frames, bytes)) if (bytes as u64).abs_diff(end - start) <= (end - start) / 100 + 4096 => {
            frames as u64 * first.samples as u64 * 1000 / first.rate as u64
        }
        _ if constant_bitrate(r, start, end, &first)? => (end - start) * 8 / first.kbps as u64,
        _ => walk(r, start, end, mp3_frame)?,
    };
    Ok(Some(Stream { start, end, duration_ms }))
}

pub(crate) fn aac(r: &mut (impl Read + Seek)) -> Result<Option<Stream>> {
    let Some((start, end)) = audio_range(r, aac_frame)? else { return Ok(None) };
    Ok(Some(Stream { start, end, duration_ms: walk(r, start, end, aac_frame)? }))
}

fn mp3_frame(b: &[u8]) -> Option<Frame> {
    const V1: [u32; 15] = [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320];
    const V2: [u32; 15] = [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];
    let b = b.get(..4)?;
    // Eleven sync bits, then version and layer; layer III is 01.
    if b[0] != 0xFF || b[1] & 0xE6 != 0xE2 {
        return None;
    }
    let (kbps, samples, divide) = match b[1] >> 3 & 3 {
        3 => (V1, 1152, 1),
        2 => (V2, 576, 2),
        0 => (V2, 576, 4),
        _ => return None,
    };
    let kbps = *kbps.get(b[2] as usize >> 4).filter(|k| **k > 0)?;
    let rate = *[44100, 48000, 32000].get(b[2] as usize >> 2 & 3)? / divide;
    let len = samples / 8 * kbps * 1000 / rate + (b[2] as u32 >> 1 & 1);
    Some(Frame { len: len as usize, samples, rate, kbps })
}

fn aac_frame(b: &[u8]) -> Option<Frame> {
    const RATES: [u32; 13] = [96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350];
    let b = b.get(..HEAD)?;
    if b[0] != 0xFF || b[1] & 0xF6 != 0xF0 {
        return None;
    }
    let rate = *RATES.get(b[2] as usize >> 2 & 15)?;
    let len = (b[3] as usize & 3) << 11 | (b[4] as usize) << 3 | b[5] as usize >> 5;
    (len > HEAD).then_some(Frame { len, samples: 1024 * (b[6] as u32 % 4 + 1), rate, kbps: 0 })
}

/// Frame and byte counts from a Xing, Info or VBRI header.
fn counted_frames(b: &[u8]) -> Option<(u32, u32)> {
    let int = |at: usize| Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?));
    if b.get(36..40) == Some(b"VBRI") {
        return Some((int(50)?, int(46)?));
    }
    let at = b.windows(4).take(48).position(|w| w == b"Xing" || w == b"Info")?;
    let has_both = int(at + 4)? & 3 == 3;
    has_both.then_some((int(at + 8)?, int(at + 12)?))
}

/// Looks at 32 places spread over the file, about 40 frames each.
fn constant_bitrate(r: &mut (impl Read + Seek), start: u64, end: u64, first: &Frame) -> Result<bool> {
    const PLACES: u64 = 32;
    const SIZE: u64 = 16 << 10;
    if end - start < PLACES * SIZE {
        return Ok(false); // small enough to walk
    }
    for place in 0..PLACES {
        let buf = read_at(r, start + (end - start - SIZE) / (PLACES - 1) * place, SIZE as usize)?;
        let sync = (0..buf.len()).find(|&i| mp3_frame(&buf[i..]).is_some_and(|f| follows(&buf, i + f.len, mp3_frame)));
        let Some(mut i) = sync else { return Ok(false) };
        while i + HEAD <= buf.len() {
            match mp3_frame(&buf[i..]) {
                Some(f) if f.kbps == first.kbps && f.rate == first.rate => i += f.len,
                _ => return Ok(false),
            }
        }
    }
    Ok(true)
}

fn walk(r: &mut (impl Read + Seek), start: u64, end: u64, frame: fn(&[u8]) -> Option<Frame>) -> Result<u64> {
    let mut seconds = 0.0;
    let mut at = start;
    let mut in_sync = true;
    while at < end {
        let buf = read_at(r, at, (end - at).min(1 << 20) as usize)?;
        if buf.len() < HEAD {
            break;
        }
        let mut i = 0;
        while i + HEAD <= buf.len() {
            // After damage, any two bytes can look like a header, so ask for two in a row.
            match frame(&buf[i..]).filter(|f| in_sync || follows(&buf, i + f.len, frame)) {
                Some(f) => {
                    seconds += f.samples as f64 / f.rate as f64;
                    i += f.len;
                    in_sync = true;
                }
                None => {
                    i += 1;
                    in_sync = false;
                }
            }
        }
        at += i as u64;
    }
    Ok((seconds * 1000.0) as u64)
}

fn follows(buf: &[u8], at: usize, frame: fn(&[u8]) -> Option<Frame>) -> bool {
    at + HEAD > buf.len() || frame(&buf[at..]).is_some()
}

fn audio_range(r: &mut (impl Read + Seek), frame: fn(&[u8]) -> Option<Frame>) -> Result<Option<(u64, u64)>> {
    let mut end = r.seek(SeekFrom::End(0))?;
    let mut start = 0;
    loop {
        let h = read_at(r, start, 10)?;
        if h.len() < 10 || &h[..3] != b"ID3" {
            break;
        }
        let size = h[6..10].iter().fold(0, |n, b| n << 7 | (*b & 0x7F) as u64);
        start += 10 + size + if h[5] & 0x10 != 0 { 10 } else { 0 };
    }
    if end >= 128 && read_at(r, end - 128, 3)? == b"TAG" {
        end -= 128;
    }
    if end >= 32 {
        let footer = read_at(r, end - 32, 32)?;
        if footer.starts_with(b"APETAGEX") {
            let size = u32::from_le_bytes(footer[12..16].try_into().unwrap()) as u64;
            let header = if footer[23] & 0x80 != 0 { 32 } else { 0 };
            end = end.saturating_sub(size + header);
        }
    }
    if start >= end {
        return Ok(None);
    }
    // Some files have junk or padding between the tag and the audio.
    for size in [16 << 10, crate::file::JUNK] {
        let buf = read_at(r, start, size.min((end - start) as usize))?;
        let first = (0..buf.len()).find(|&i| frame(&buf[i..]).is_some_and(|f| follows(&buf, i + f.len, frame)));
        if let Some(i) = first {
            return Ok(Some((start + i as u64, end)));
        }
    }
    Ok(None)
}

pub(crate) fn read_at(r: &mut (impl Read + Seek), at: u64, len: usize) -> Result<Vec<u8>> {
    let mut buf = Vec::with_capacity(len);
    r.seek(SeekFrom::Start(at))?;
    r.take(len as u64).read_to_end(&mut buf)?;
    Ok(buf)
}
