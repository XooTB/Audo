//! The way to the files. Android shows a chosen folder only as `content://` addresses, which
//! no file function can open. The app there says how, with `reach`.

use std::fs::{self, File};
use std::io::{Error, ErrorKind, Read, Result};
use std::path::Path;
use std::sync::OnceLock;
use std::time::UNIX_EPOCH;

/// Something in a folder.
pub struct Item {
    pub name: std::ffi::OsString,
    pub folder: bool,
    /// Size, and when it was last changed. None if finding out takes extra work.
    pub stat: Option<(i64, i64)>,
}

pub trait Disk: Send + Sync {
    fn list(&self, folder: &str) -> Result<Vec<Item>>;
    fn open(&self, path: &str) -> Result<File>;
}

static DISK: OnceLock<Box<dyn Disk>> = OnceLock::new();

/// How to reach addresses. Only the first call counts.
pub fn reach(disk: Box<dyn Disk>) {
    let _ = DISK.set(disk);
}

/// The address, if it is one and not a normal path.
pub(crate) fn address(path: &Path) -> Option<&str> {
    path.to_str().filter(|p| p.starts_with("content://"))
}

fn disk() -> Result<&'static dyn Disk> {
    DISK.get().map(|d| &**d).ok_or(Error::new(ErrorKind::Unsupported, "nothing here can open this address"))
}

pub(crate) fn open(path: &Path) -> Result<File> {
    match address(path) {
        Some(address) => disk()?.open(address),
        None => File::open(path),
    }
}

pub(crate) fn read(path: &Path) -> Result<Vec<u8>> {
    let mut bytes = vec![];
    open(path)?.read_to_end(&mut bytes)?;
    Ok(bytes)
}

pub(crate) fn list(folder: &Path) -> Result<Vec<Item>> {
    if let Some(address) = address(folder) {
        return disk()?.list(address);
    }
    let item = |e: fs::DirEntry| Some(Item { name: e.file_name(), folder: e.file_type().ok()?.is_dir(), stat: None });
    Ok(fs::read_dir(folder)?.flatten().filter_map(item).collect())
}

pub(crate) fn stat(path: &Path) -> Result<(i64, i64)> {
    let m = fs::metadata(path)?;
    let modified = m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos() as i64);
    Ok((m.len() as i64, modified))
}
