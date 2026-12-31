//! Audo's core: reads audiobook files, groups them into books, recognises the same book in
//! another copy, and keeps the library. It plays nothing and draws nothing.

mod art;
mod audio_id;
mod books;
mod disk;
mod file;
mod frames;
mod history;
mod library;
mod lookup;
mod matching;
mod mp4;
mod place;
mod records;
mod sync;

pub use art::{Picture, Rgb, Thumb, picture, words_on};
pub use books::{Book, BookFile, cover};
pub use disk::{Disk, Item, reach};
pub use file::{FileInfo, read_file};
pub use history::{Bookmark, Listening, Resume, Session, Shelf, Stats, rewind_after};
pub use library::{Entry, Library, Scan};
pub use lookup::OPEN_LIBRARY;
pub use matching::{Copy, Verdict, compare, search};
pub use place::{Accuracy, Place};
pub use records::Record;
pub use sync::{Account, Device, Google, Problem, Server, SignedIn};

use serde::{Deserialize, Serialize};

pub type Error = Box<dyn std::error::Error + Send + Sync>;
pub type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Chapter {
    pub title: String,
    pub start_ms: u64,
}
