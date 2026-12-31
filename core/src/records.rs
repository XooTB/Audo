//! Everything the user makes or decides is a record: one small JSON object with a kind, an id
//! and the time it last changed. The newest version of a record wins, on every device, so
//! syncing means exchanging records and nothing more.

use crate::{Library, Result};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) const TABLES: &str = "
    CREATE TABLE IF NOT EXISTS record (
        kind TEXT NOT NULL, id TEXT NOT NULL,
        changed_at INTEGER NOT NULL,
        body TEXT,                             -- null once deleted
        unsent INTEGER NOT NULL DEFAULT 1,
        PRIMARY KEY (kind, id)) STRICT, WITHOUT ROWID;
    CREATE INDEX IF NOT EXISTS by_copy ON record (kind, body ->> 'audio_id');
    CREATE TABLE IF NOT EXISTS setting (key TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT;";

/// A record as it travels between devices.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub kind: String,
    pub id: String,
    pub changed_at: i64,
    pub body: Option<serde_json::Value>,
}

pub(crate) struct Found<T> {
    pub id: String,
    pub changed_at: i64,
    pub body: T,
}

/// Milliseconds since 1970, corrected by what the sync server last said the time was.
pub(crate) fn now(db: &Connection) -> i64 {
    let clock = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
    clock + clock_offset(db)
}

pub(crate) fn clock_offset(db: &Connection) -> i64 {
    setting(db, "clock_offset").and_then(|v| v.parse().ok()).unwrap_or(0)
}

pub(crate) fn setting(db: &Connection, key: &str) -> Option<String> {
    db.query_row("SELECT value FROM setting WHERE key = ?", [key], |r| r.get(0)).optional().ok().flatten()
}

pub(crate) fn set_setting(db: &Connection, key: &str, value: Option<&str>) -> Result<()> {
    match value {
        Some(value) => db.execute("INSERT OR REPLACE INTO setting VALUES (?, ?)", [key, value])?,
        None => db.execute("DELETE FROM setting WHERE key = ?", [key])?,
    };
    Ok(())
}

pub(crate) fn random_id(db: &Connection) -> Result<String> {
    Ok(db.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?)
}

pub(crate) fn put(db: &Connection, kind: &str, id: &str, body: &impl Serialize) -> Result<()> {
    write(db, kind, id, Some(text(body)?))
}

/// With the fields in the order of the alphabet, as they come from the server. The same content
/// must be the same text, or it would count as a change.
fn text(body: &impl Serialize) -> Result<String> {
    Ok(serde_json::to_value(body)?.to_string())
}

pub(crate) fn delete(db: &Connection, kind: &str, id: &str) -> Result<()> {
    write(db, kind, id, None)
}

/// For what a device works out by itself. It is older than anything a person decides, on any
/// device, so it never overrules that.
pub(crate) fn guess(db: &Connection, kind: &str, id: &str, body: &impl Serialize) -> Result<()> {
    db.execute("INSERT INTO record VALUES (?, ?, 1, ?, 1) ON CONFLICT DO NOTHING", [kind, id, &text(body)?])?;
    Ok(())
}

/// The server takes no bigger ones.
const MAX_BODY: usize = 16 * 1024;

/// Unchanged records are left alone, so nothing is sent for them.
fn write(db: &Connection, kind: &str, id: &str, body: Option<String>) -> Result<()> {
    if body.as_ref().is_some_and(|b| b.len() > MAX_BODY) {
        return Err("this is too long to keep".into());
    }
    db.execute(
        "INSERT INTO record VALUES (?1, ?2, ?3, ?4, 1)
         ON CONFLICT DO UPDATE SET changed_at = max(?3, changed_at + 1), body = ?4, unsent = 1 WHERE body IS NOT ?4",
        params![kind, id, now(db), body],
    )?;
    Ok(())
}

pub(crate) fn get<T: DeserializeOwned>(db: &Connection, kind: &str, id: &str) -> Result<Option<Found<T>>> {
    let row =
        db.query_row("SELECT id, changed_at, body FROM record WHERE kind = ? AND id = ? AND body IS NOT NULL", [kind, id], raw);
    Ok(row.optional()?.and_then(|r| parse(r).ok()))
}

pub(crate) fn all<T: DeserializeOwned>(db: &Connection, kind: &str) -> Result<Vec<Found<T>>> {
    let mut q = db.prepare_cached("SELECT id, changed_at, body FROM record WHERE kind = ? AND body IS NOT NULL")?;
    read(q.query_map([kind], raw)?)
}

/// Leaves out what can't be read: it comes from a newer version of the app on another device.
fn read<T: DeserializeOwned>(rows: impl Iterator<Item = rusqlite::Result<Raw>>) -> Result<Vec<Found<T>>> {
    Ok(rows.collect::<rusqlite::Result<Vec<Raw>>>()?.into_iter().filter_map(|r| parse(r).ok()).collect())
}

/// Records about any copy of one book.
pub(crate) fn about<T: DeserializeOwned>(db: &Connection, kind: &str, copies: &[String]) -> Result<Vec<Found<T>>> {
    let mut q = db.prepare_cached("SELECT id, changed_at, body FROM record WHERE kind = ?1 AND body ->> 'audio_id' = ?2")?;
    let mut out = vec![];
    for copy in copies {
        out.extend(read(q.query_map([kind, copy], raw)?)?);
    }
    Ok(out)
}

type Raw = (String, i64, String);

fn raw(r: &rusqlite::Row) -> rusqlite::Result<Raw> {
    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
}

fn parse<T: DeserializeOwned>((id, changed_at, body): Raw) -> Result<Found<T>> {
    Ok(Found { id, changed_at, body: serde_json::from_str(&body)? })
}

impl Library {
    /// Settings of this device, which don't sync.
    pub fn setting(&self, key: &str) -> Option<String> {
        setting(&self.db, key)
    }

    pub fn set_setting(&self, key: &str, value: Option<&str>) -> Result<()> {
        set_setting(&self.db, key, value)
    }
}
