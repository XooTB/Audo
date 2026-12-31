//! Loads covers away from the UI.

use audo_core::{Accent, Book, Library, Picture, Thumb};
use gtk::{gdk, gio, glib};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;

/// About 0.5 MB each.
const KEEP: usize = 150;

type Small = Option<(gdk::Texture, Option<Accent>)>;

thread_local! {
    static KNOWN: RefCell<HashMap<String, Small>> = RefCell::default();
    /// Each background thread's own connection.
    static LIB: RefCell<Option<Library>> = const { RefCell::new(None) };
}

fn texture(p: Picture) -> gdk::Texture {
    let bytes = glib::Bytes::from_owned(p.rgb);
    gdk::MemoryTexture::new(p.width as i32, p.height as i32, gdk::MemoryFormat::R8g8b8, &bytes, p.width as usize * 3).into()
}

/// Runs this on another thread, with a connection of its own.
async fn aside<T: Send + 'static>(work: impl FnOnce(&Library) -> Option<T> + Send + 'static) -> Option<T> {
    let work = move || {
        LIB.with_borrow_mut(|lib| {
            if lib.is_none() {
                *lib = Library::open(&db_path()).ok();
            }
            work(lib.as_ref()?)
        })
    };
    gio::spawn_blocking(work).await.unwrap_or(None)
}

/// Asks Open Library for what the files don't say. True if that brought something.
pub async fn look_up(audio_id: String) -> bool {
    #[cfg(not(test))]
    let hosts = Some(audo_core::OPEN_LIBRARY.map(String::from));
    // Tests never ask the real one.
    #[cfg(test)]
    let hosts = std::env::var("AUDO_LOOKUP").ok().map(|at| [at.clone(), at]);
    let Some(hosts) = hosts else { return false };
    // Offline it fails, and is tried again when the book is next opened.
    aside(move |lib| lib.look_up(&audio_id, hosts.each_ref().map(|h| h.as_str())).ok()).await.unwrap_or(false)
}

/// The small cover at once, if it was loaded before.
pub fn known(audio_id: &str) -> Option<Small> {
    KNOWN.with_borrow(|k| k.get(audio_id).cloned())
}

pub async fn small(audio_id: String) -> Small {
    if let Some(known) = known(&audio_id) {
        return known;
    }
    let id = audio_id.clone();
    let thumb: Option<Thumb> = aside(move |lib| lib.thumb(&id).ok()?).await;
    let small = thumb.map(|t| (texture(t.picture), t.accent));
    KNOWN.with_borrow_mut(|k| {
        if k.len() >= KEEP {
            k.clear();
        }
        k.insert(audio_id, small.clone());
    });
    small
}

/// Forgets what is loaded, after books changed.
pub fn forget() {
    KNOWN.with_borrow_mut(HashMap::clear);
}

pub async fn large(book: Book) -> Option<gdk::Texture> {
    gio::spawn_blocking(move || audo_core::picture(&book, 1200)).await.ok()?.map(texture)
}

pub fn db_path() -> PathBuf {
    glib::user_data_dir().join(crate::APP_ID).join("library.db")
}
