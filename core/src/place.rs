//! Where you are in a book, in a form another copy of the same recording can use.

use crate::Book;
use serde::{Deserialize, Serialize};

/// Carries the shape of the copy it was measured in, so it can be read without that copy.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub audio_id: String,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub chapter: usize,
    pub chapter_count: usize,
    /// How far through the chapter, from 0 to 1.
    pub chapter_part: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Accuracy {
    Exact,
    /// The same chapter, scaled to its length here.
    Chapter,
    /// Only scaled by the length of the whole book.
    Rough,
}

impl Book {
    /// The file holding a moment of the book, and the time within that file.
    pub fn locate(&self, position_ms: u64) -> (usize, u64) {
        let mut left = position_ms.min(self.duration_ms);
        for (i, file) in self.files.iter().enumerate() {
            if left < file.duration_ms || i + 1 == self.files.len() {
                return (i, left.min(file.duration_ms));
            }
            left -= file.duration_ms;
        }
        (0, 0)
    }

    /// The reverse of `locate`.
    pub fn position(&self, file: usize, offset_ms: u64) -> u64 {
        self.files.iter().take(file).map(|f| f.duration_ms).sum::<u64>() + offset_ms
    }

    pub fn chapter_at(&self, position_ms: u64) -> usize {
        self.chapters.partition_point(|c| c.start_ms <= position_ms).saturating_sub(1)
    }

    pub fn chapter_end(&self, chapter: usize) -> u64 {
        self.chapters.get(chapter + 1).map_or(self.duration_ms, |c| c.start_ms)
    }

    pub fn place(&self, position_ms: u64) -> Place {
        let position_ms = position_ms.min(self.duration_ms);
        let chapter = self.chapter_at(position_ms);
        let start = self.chapters[chapter].start_ms;
        let length = self.chapter_end(chapter) - start;
        Place {
            audio_id: self.audio_id.clone(),
            position_ms,
            duration_ms: self.duration_ms,
            chapter,
            chapter_count: self.chapters.len(),
            chapter_part: (position_ms - start) as f64 / length.max(1) as f64,
        }
    }

    /// The same moment in this copy.
    pub fn find(&self, place: &Place) -> (u64, Accuracy) {
        if place.audio_id == self.audio_id {
            return (place.position_ms.min(self.duration_ms), Accuracy::Exact);
        }
        let part = place.position_ms as f64 / place.duration_ms.max(1) as f64;
        let rough = ((part * self.duration_ms as f64) as u64).min(self.duration_ms);
        if place.chapter_count == self.chapters.len() && place.chapter < self.chapters.len() {
            let start = self.chapters[place.chapter].start_ms;
            let length = self.chapter_end(place.chapter) - start;
            let by_chapter = start + (place.chapter_part.clamp(0.0, 1.0) * length as f64) as u64;
            // Copies of one recording differ by 3% at most. Further off means the chapters only
            // happen to be equal in number.
            if by_chapter.abs_diff(rough) <= self.duration_ms / 33 {
                return (by_chapter, Accuracy::Chapter);
            }
        }
        (rough, Accuracy::Rough)
    }
}
