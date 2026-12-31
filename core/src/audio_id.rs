//! Recognises the same audio whatever its tags say, without reading the whole file:
//! the length of the audio data, plus samples from its start, middle and end.

use crate::frames::read_at;
use std::io::{Read, Result, Seek, SeekFrom};

const SAMPLE: u64 = 64 << 10;

pub(crate) fn audio_id(r: &mut (impl Read + Seek), start: u64, end: u64) -> Result<String> {
    let len = end.saturating_sub(start);
    let last = len.saturating_sub(SAMPLE);
    let mut hash = blake3::Hasher::new();
    hash.update(&len.to_le_bytes());
    for offset in [0, last / 2, last] {
        let mut sample = read_at(r, start + offset, SAMPLE.min(len) as usize)?;
        blank_ogg_pages(&mut sample);
        hash.update(&sample);
    }
    Ok(hash.finalize().to_hex()[..32].to_string())
}

/// Changing the tags of an Ogg file renumbers all its pages, so page numbers and checksums don't count.
fn blank_ogg_pages(sample: &mut Vec<u8>) {
    let pages: Vec<usize> = sample.windows(4).enumerate().filter(|(_, w)| w == b"OggS").map(|(i, _)| i).collect();
    let (Some(&first), Some(&last)) = (pages.first(), pages.last()) else { return };
    if first == last {
        return;
    }
    for page in pages {
        if let Some(numbers) = sample.get_mut(page + 18..page + 26) {
            numbers.fill(0);
        }
    }
    sample.truncate(last);
    sample.drain(..first);
}

/// Audio starts on the page after the codec's header packets, one of which holds the tags.
pub(crate) fn ogg_audio_range(r: &mut (impl Read + Seek), header_packets: usize) -> Result<Option<(u64, u64)>> {
    let end = r.seek(SeekFrom::End(0))?;
    let (mut at, mut packets) = (0, 0);
    while packets < header_packets {
        let head = read_at(r, at, 27 + 255)?;
        let segments = match head.get(26) {
            Some(n) if head.starts_with(b"OggS") => head.get(27..27 + *n as usize),
            _ => None,
        };
        let Some(segments) = segments else { return Ok(None) };
        packets += segments.iter().filter(|s| **s < 255).count();
        at += 27 + segments.len() as u64 + segments.iter().map(|s| *s as u64).sum::<u64>();
    }
    Ok(Some((at, end)))
}

/// Audio starts after the last metadata block.
pub(crate) fn flac_audio_range(r: &mut (impl Read + Seek)) -> Result<Option<(u64, u64)>> {
    let end = r.seek(SeekFrom::End(0))?;
    let head = read_at(r, 0, 1 << 16)?;
    let Some(marker) = head.windows(4).position(|w| w == b"fLaC") else { return Ok(None) };
    let mut at = marker as u64 + 4;
    loop {
        let block = read_at(r, at, 4)?;
        if block.len() < 4 {
            return Ok(None);
        }
        at += 4 + u32::from_be_bytes([0, block[1], block[2], block[3]]) as u64;
        if block[0] & 0x80 != 0 {
            return Ok(Some((at, end)));
        }
    }
}
