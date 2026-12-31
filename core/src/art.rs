//! Cover pictures: small ones kept in the library, and the one colour a book lends the app.

use crate::{Book, Library, Result, cover};
use image::codecs::jpeg::JpegEncoder;
use image::{ImageReader, RgbImage, imageops::FilterType};
use rusqlite::{OptionalExtension, params};
use std::io::Cursor;

pub(crate) const TABLES: &str = "
    CREATE TABLE IF NOT EXISTS cover (
        audio_id TEXT PRIMARY KEY, jpeg BLOB, light INTEGER, dark INTEGER) STRICT;";

/// Sharp at 180 points on a screen with double density.
const THUMB: u32 = 360;

/// Text and controls need this much contrast to be readable (WCAG AA).
const READABLE: f64 = 4.5;

pub type Rgb = [u8; 3];

/// The backgrounds the colours are made for.
pub const PAPER: Rgb = [255, 255, 255];
pub const NIGHT: Rgb = [14, 14, 14];

pub struct Picture {
    pub width: u32,
    pub height: u32,
    /// Three bytes per pixel, row by row.
    pub rgb: Vec<u8>,
}

/// The cover's main colour, made readable on a light and on a dark background.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Accent {
    pub light: Rgb,
    pub dark: Rgb,
}

pub struct Thumb {
    pub picture: Picture,
    /// None for a cover without colour.
    pub accent: Option<Accent>,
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
        type Row = (Option<Vec<u8>>, Option<u32>, Option<u32>);
        let known: Option<Row> = self
            .db
            .query_row("SELECT jpeg, light, dark FROM cover WHERE audio_id = ?", [audio_id], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .optional()?;
        if let Some((jpeg, light, dark)) = known {
            let accent = light.zip(dark).map(|(light, dark)| Accent { light: unpack(light), dark: unpack(dark) });
            return Ok(jpeg.and_then(|j| decode(&j)).map(|image| Thumb { picture: raw(image), accent }));
        }
        let book = self.book(audio_id)?;
        let small = cover(&book)
            .and_then(|c| decode(&c))
            .map(|image| image::DynamicImage::from(image).resize_to_fill(THUMB, THUMB, FilterType::Triangle).into_rgb8());
        if small.is_none() && std::fs::File::open(&book.files[0].path).is_err() {
            return Ok(None); // the disk is away, so nobody knows
        }
        let accent = small.as_ref().and_then(accent);
        let mut jpeg = None;
        if let Some(image) = &small {
            JpegEncoder::new_with_quality(jpeg.insert(vec![]), 88).encode_image(image)?;
        }
        self.db.execute(
            "INSERT OR REPLACE INTO cover VALUES (?, ?, ?, ?)",
            params![audio_id, jpeg, accent.map(|a| pack(a.light)), accent.map(|a| pack(a.dark))],
        )?;
        Ok(small.map(|image| Thumb { picture: raw(image), accent }))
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
fn accent(image: &RgbImage) -> Option<Accent> {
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
    let color = sum.map(|s| (s / weight) as u8);
    Some(Accent { light: readable(color, PAPER), dark: readable(color, NIGHT) })
}

/// The same hue, darker or lighter until it can be read on the background.
fn readable(color: Rgb, background: Rgb) -> Rgb {
    let (hue, saturation, mut lightness) = hsl(color);
    let step = if luminance(background) > 0.5 { -0.01 } else { 0.01 };
    loop {
        let out = from_hsl(hue, saturation, lightness);
        if contrast(out, background) >= READABLE || !(0.0..=1.0).contains(&lightness) {
            return out;
        }
        lightness += step;
    }
}

pub fn contrast(a: Rgb, b: Rgb) -> f64 {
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
    fn the_accent_is_the_main_hue_and_readable() {
        // Mostly black and white, with some yellow and a little blue: like many covers.
        let image = RgbImage::from_fn(100, 100, |x, y| {
            image::Rgb(match (x, y) {
                (..20, _) => [250, 210, 20],
                (20..25, _) => [20, 60, 220],
                (_, ..50) => [0, 0, 0],
                _ => [255, 255, 255],
            })
        });
        let accent = accent(&image).unwrap();
        for (color, background) in [(accent.light, PAPER), (accent.dark, NIGHT)] {
            assert!((40.0..60.0).contains(&hsl(color).0), "{color:?} is not yellow");
            assert!(contrast(color, background) >= READABLE);
        }
        let grey = RgbImage::from_pixel(50, 50, image::Rgb([120, 121, 120]));
        assert!(super::accent(&grey).is_none());
    }
}
