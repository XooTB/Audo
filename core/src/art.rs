//! Cover pictures: small ones kept in the library, and the one colour a book lends the app.

use crate::{Book, Library, Result, cover};
use image::codecs::jpeg::JpegEncoder;
use image::{ImageReader, RgbImage, imageops::FilterType};
use rusqlite::{OptionalExtension, params};
use std::io::Cursor;

pub(crate) const TABLES: &str = "
    CREATE TABLE IF NOT EXISTS cover (
        audio_id TEXT PRIMARY KEY, jpeg BLOB, color INTEGER) STRICT;";

/// Sharp at 180 points on a screen with double density.
const THUMB: u32 = 360;

pub type Rgb = [u8; 3];

const LIGHT_WORDS: Rgb = [241, 240, 238];
const DARK_WORDS: Rgb = [28, 27, 27];

/// The colour for words on a book's colour.
pub fn words_on(color: Rgb) -> Rgb {
    if contrast(color, LIGHT_WORDS) > contrast(color, DARK_WORDS) { LIGHT_WORDS } else { DARK_WORDS }
}

/// Enough for small and slightly faded words, too (WCAG AA asks for 4.5).
const READABLE: f64 = 6.0;

/// Covers shout. The colour taken from them doesn't.
const CALM: f64 = 0.42;

pub struct Picture {
    pub width: u32,
    pub height: u32,
    /// Three bytes per pixel, row by row.
    pub rgb: Vec<u8>,
}

pub struct Thumb {
    pub picture: Picture,
    /// The cover's main hue, calm enough for `words_on` it. None for a grey cover.
    pub color: Option<Rgb>,
}

/// The whole cover, at most `max` pixels on a side.
pub fn picture(book: &Book, max: u32) -> Option<Picture> {
    let image = decode(&cover(book)?)?;
    let fits = image.width() <= max && image.height() <= max;
    Some(raw(if fits { image } else { image::DynamicImage::from(image).resize(max, max, FilterType::Triangle).into_rgb8() }))
}

fn raw(image: RgbImage) -> Picture {
    Picture { width: image.width(), height: image.height(), rgb: image.into_raw() }
}

pub(crate) fn decode(bytes: &[u8]) -> Option<RgbImage> {
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    (limits.max_image_width, limits.max_image_height) = (Some(12_000), Some(12_000));
    reader.limits(limits);
    Some(reader.decode().ok()?.into_rgb8())
}

impl Library {
    /// A small square cover. Made on first use, so call this away from the UI.
    pub fn thumb(&self, audio_id: &str) -> Result<Option<Thumb>> {
        type Row = (Option<Vec<u8>>, Option<u32>);
        let known: Option<Row> = self
            .db
            .query_row("SELECT jpeg, color FROM cover WHERE audio_id = ?", [audio_id], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        if let Some((jpeg, color)) = known {
            return Ok(jpeg.and_then(|j| decode(&j)).map(|image| Thumb { picture: raw(image), color: color.map(unpack) }));
        }
        let book = self.book(audio_id)?;
        let small = cover(&book)
            .and_then(|c| decode(&c))
            .map(|image| image::DynamicImage::from(image).resize_to_fill(THUMB, THUMB, FilterType::Triangle).into_rgb8());
        if small.is_none() && std::fs::File::open(&book.files[0].path).is_err() {
            return Ok(None); // the disk is away, so nobody knows
        }
        let color = small.as_ref().and_then(color);
        let mut jpeg = None;
        if let Some(image) = &small {
            JpegEncoder::new_with_quality(jpeg.insert(vec![]), 88).encode_image(image)?;
        }
        self.db.execute("INSERT OR REPLACE INTO cover VALUES (?, ?, ?)", params![audio_id, jpeg, color.map(pack)])?;
        Ok(small.map(|image| Thumb { picture: raw(image), color }))
    }
}

fn pack([r, g, b]: Rgb) -> u32 {
    u32::from_be_bytes([0, r, g, b])
}

fn unpack(rgb: u32) -> Rgb {
    let [_, r, g, b] = rgb.to_be_bytes();
    [r, g, b]
}

/// The hue that covers most of the picture, counting strong colours more than faint ones.
fn color(image: &RgbImage) -> Option<Rgb> {
    const BINS: usize = 24;
    let mut bins = [(0.0, [0.0; 3]); BINS];
    let mut looked_at = 0.0;
    for pixel in image.pixels().step_by(13) {
        looked_at += 1.0;
        let (hue, saturation, lightness) = hsl(pixel.0);
        if saturation < 0.25 || !(0.12..0.92).contains(&lightness) {
            continue;
        }
        let weight = saturation * (1.0 - (2.0 * lightness - 1.0).abs());
        let bin = &mut bins[(hue / 360.0 * BINS as f64) as usize % BINS];
        bin.0 += weight;
        for (sum, channel) in bin.1.iter_mut().zip(pixel.0) {
            *sum += weight * channel as f64;
        }
    }
    let (weight, sum) = bins.into_iter().max_by(|a, b| a.0.total_cmp(&b.0))?;
    if weight < looked_at * 0.01 {
        return None;
    }
    let (hue, saturation, _) = hsl(sum.map(|s| (s / weight) as u8));
    if (36.0..78.0).contains(&hue) {
        return Some(from_hsl(hue, saturation.min(CALM), 0.52)); // a dark yellow is mud
    }
    let darker = (0..45).map(|step| from_hsl(hue, saturation.min(CALM), 0.45 - step as f64 * 0.01));
    darker.into_iter().find(|c| contrast(*c, LIGHT_WORDS) >= READABLE)
}

fn contrast(a: Rgb, b: Rgb) -> f64 {
    let (a, b) = (luminance(a) + 0.05, luminance(b) + 0.05);
    a.max(b) / a.min(b)
}

fn luminance(color: Rgb) -> f64 {
    let [r, g, b] = color.map(|c| {
        let c = c as f64 / 255.0;
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    });
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn hsl(color: Rgb) -> (f64, f64, f64) {
    let [r, g, b] = color.map(|c| c as f64 / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let (lightness, spread) = ((max + min) / 2.0, max - min);
    if spread == 0.0 {
        return (0.0, 0.0, lightness);
    }
    let hue = match max {
        m if m == r => (g - b) / spread,
        m if m == g => (b - r) / spread + 2.0,
        _ => (r - g) / spread + 4.0,
    };
    ((hue * 60.0).rem_euclid(360.0), spread / (1.0 - (2.0 * lightness - 1.0).abs()), lightness)
}

fn from_hsl(hue: f64, saturation: f64, lightness: f64) -> Rgb {
    let lightness = lightness.clamp(0.0, 1.0);
    let spread = saturation * lightness.min(1.0 - lightness);
    [0.0, 8.0, 4.0].map(|n| {
        let k = (n + hue / 30.0) % 12.0;
        ((lightness - spread * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)) * 255.0).round() as u8
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_survive_the_round_trip() {
        for color in [[255, 0, 0], [12, 200, 90], [3, 7, 250], [128, 128, 128], [255, 255, 255], [90, 30, 60]] {
            let (h, s, l) = hsl(color);
            assert!(from_hsl(h, s, l).iter().zip(color).all(|(a, b)| a.abs_diff(b) <= 1), "{color:?}");
        }
    }

    #[test]
    fn the_color_is_the_main_hue_and_calm() {
        // Mostly black and white, with some of a colour and a little blue: like many covers.
        for (r, g, b, hue) in [(250, 210, 20, 50.0), (220, 20, 20, 0.0), (20, 200, 60, 133.0), (250, 120, 200, 323.0)] {
            let image = RgbImage::from_fn(100, 100, |x, y| {
                image::Rgb(match (x, y) {
                    (..20, _) => [r, g, b],
                    (20..25, _) => [20, 60, 220],
                    (_, ..50) => [0, 0, 0],
                    _ => [255, 255, 255],
                })
            });
            let color = color(&image).unwrap();
            let (h, s, _) = hsl(color);
            let apart = ((h - hue + 180.0).rem_euclid(360.0) - 180.0).abs();
            assert!(apart < 4.0, "{color:?} has another hue");
            assert!(s <= CALM + 0.02 && contrast(color, words_on(color)) >= READABLE, "{color:?}");
        }
        let grey = RgbImage::from_pixel(50, 50, image::Rgb([120, 121, 120]));
        assert!(color(&grey).is_none());
    }
}
