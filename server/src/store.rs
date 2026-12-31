//! The database. People's data can only be reached with a [`User`], and only a valid token makes one.

use crate::No;
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use std::path::Path;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::broadcast;

const TABLES: &str = "
    CREATE TABLE IF NOT EXISTS meta (one INTEGER PRIMARY KEY CHECK (one = 1), epoch TEXT NOT NULL) STRICT;
    -- AUTOINCREMENT: the number of a deleted account is never given to someone else.
    CREATE TABLE IF NOT EXISTS user (
        id INTEGER PRIMARY KEY AUTOINCREMENT, public TEXT NOT NULL UNIQUE,
        email TEXT NOT NULL UNIQUE, password TEXT, google TEXT UNIQUE,
        seq INTEGER NOT NULL DEFAULT 0, used INTEGER NOT NULL DEFAULT 0, created_at INTEGER NOT NULL) STRICT;
    CREATE TABLE IF NOT EXISTS device (
        id INTEGER PRIMARY KEY AUTOINCREMENT, user INTEGER NOT NULL REFERENCES user ON DELETE CASCADE,
        token TEXT NOT NULL UNIQUE,            -- a hash, the token itself is only on the device
        name TEXT NOT NULL, created_at INTEGER NOT NULL, seen_at INTEGER NOT NULL) STRICT;
    CREATE INDEX IF NOT EXISTS device_user ON device (user);
    CREATE TABLE IF NOT EXISTS record (
        user INTEGER NOT NULL REFERENCES user ON DELETE CASCADE, kind TEXT NOT NULL, id TEXT NOT NULL,
        changed_at INTEGER NOT NULL, body TEXT, seq INTEGER NOT NULL,
        PRIMARY KEY (user, kind, id)) STRICT, WITHOUT ROWID;
    CREATE UNIQUE INDEX IF NOT EXISTS record_seq ON record (user, seq);
    CREATE TABLE IF NOT EXISTS ticket (
        purpose TEXT NOT NULL, key TEXT NOT NULL, data TEXT NOT NULL,
        tries INTEGER NOT NULL DEFAULT 0, expires_at INTEGER NOT NULL, PRIMARY KEY (purpose, key)) STRICT;";

const KINDS: [&str; 9] = ["copy", "details", "link", "session", "speed", "finished", "bookmark", "shelf", "on_shelf"];
const PAGE: usize = 1000;
/// A page ends after this much text, so that a few slow readers don't fill the memory.
const PAGE_BYTES: usize = 1 << 20;
/// Nobody else is served while they are written.
const MAX_RECORDS: usize = 1000;
/// What a record costs besides its text, so that empty ones count too.
const OVERHEAD: i64 = 200;
pub const MAX_BODY: usize = 16 * 1024;
const MAX_DEVICES: i64 = 50;

pub struct Store {
    // shortcut: one connection, so one request at a time; use a pool for reading when that gets slow.
    db: Mutex<Connection>,
    /// The number of every user whose data just changed.
    pub changed: broadcast::Sender<i64>,
    max_bytes: i64,
}

/// Someone who has shown a valid token. There is no other way to get one, so code that forgets
/// to check the token has nothing to pass to the functions below and doesn't compile:
///
/// ```compile_fail
/// let someone = audo_server::store::User { id: 1, device: 1 };
/// ```
pub struct User {
    id: i64,
    device: i64,
}

impl User {
    pub fn number(&self) -> i64 {
        self.id
    }

    pub fn device(&self) -> i64 {
        self.device
    }
}

#[derive(Serialize, Deserialize)]
pub struct Record {
    pub kind: String,
    pub id: String,
    pub changed_at: i64,
    /// Kept as it came. Null once deleted.
    pub body: Option<Box<RawValue>>,
}

#[derive(Serialize)]
pub struct Synced {
    pub time: i64,
    pub cursor: String,
    pub records: Vec<Record>,
    pub more: bool,
    /// This server doesn't know the cursor, as after a restored backup. Send everything again.
    pub resend: bool,
}

#[derive(Serialize)]
pub struct Device {
    pub id: i64,
    pub name: String,
    pub created_at: i64,
    pub seen_at: i64,
    pub this: bool,
}

#[derive(Serialize)]
pub struct SignedIn {
    pub token: String,
    pub account: String,
    pub email: String,
    pub time: i64,
}

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

pub fn random() -> String {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).expect("the system gives random numbers");
    blake3::Hash::from_bytes(bytes).to_hex().to_string()
}

pub fn hash(secret: &str) -> String {
    blake3::hash(secret.as_bytes()).to_hex().to_string()
}

impl Store {
    pub fn open(path: &Path, max_bytes: i64) -> rusqlite::Result<Store> {
        let mut db = Connection::open(path)?;
        // What streams the backup writes here too. Reading first and writing later fails if it did in between.
        db.set_transaction_behavior(TransactionBehavior::Immediate);
        // The journal mode is what streaming backups need too.
        db.execute_batch(
            "PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = ON; PRAGMA busy_timeout = 5000;",
        )?;
        db.execute_batch(TABLES)?;
        db.execute("INSERT OR IGNORE INTO meta VALUES (1, ?)", [&random()[..16]])?;
        Ok(Store { db: Mutex::new(db), changed: broadcast::channel(1024).0, max_bytes })
    }

    /// Call after putting back a backup: devices then send again what the backup doesn't have.
    pub fn restored(&self) -> rusqlite::Result<()> {
        self.db().execute("UPDATE meta SET epoch = ?", [&random()[..16]])?;
        Ok(())
    }

    fn db(&self) -> std::sync::MutexGuard<'_, Connection> {
        // A panic elsewhere has rolled its transaction back, so the connection is still good.
        self.db.lock().unwrap_or_else(|e| e.into_inner())
    }

    // Accounts. None of these hand out anything about a person except to that person.

    /// The one place where a `User` is made.
    pub fn who(&self, token: &str) -> Result<User, No> {
        let db = self.db();
        let sql = "SELECT user, id, seen_at FROM device WHERE token = ?";
        let found = db.query_row(sql, [hash(token)], |r| Ok((User { id: r.get(0)?, device: r.get(1)? }, r.get::<_, i64>(2)?)));
        let (user, seen_at) = found.optional()?.ok_or(No::SIGNED_OUT)?;
        if now() - seen_at > 60_000 {
            db.execute("UPDATE device SET seen_at = ? WHERE id = ?", [now(), user.device])?;
        }
        Ok(user)
    }

    pub fn password_of(&self, email: &str) -> Result<Option<String>, No> {
        let row = self.db().query_row("SELECT password FROM user WHERE email = ?", [email], |r| r.get(0));
        Ok(row.optional()?.flatten())
    }

    /// For someone who has shown that the address is theirs. Makes the account if there is none.
    /// Devices signed in with the old password are signed out.
    pub fn set_password(&self, email: &str, password: &str) -> Result<(), No> {
        let mut db = self.db();
        let tx = db.transaction()?;
        tx.execute(
            "INSERT INTO user (public, email, password, created_at) VALUES (?1, ?2, ?3, ?4) ON CONFLICT (email) DO UPDATE SET password = ?3",
            params![&random()[..32], email, password, now()],
        )?;
        tx.execute("DELETE FROM device WHERE user = (SELECT id FROM user WHERE email = ?)", [email])?;
        Ok(tx.commit()?)
    }

    /// The address that belongs to this Google account, which Google has verified. Every address
    /// here is verified, so the same address means the same person.
    pub fn google(&self, sub: &str, email: &str) -> Result<String, No> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let known: Option<String> = tx.query_row("SELECT email FROM user WHERE google = ?", [sub], |r| r.get(0)).optional()?;
        let email = match known {
            Some(known) => known,
            None => {
                tx.execute(
                    "INSERT INTO user (public, email, google, created_at) VALUES (?1, ?2, ?3, ?4) ON CONFLICT (email) DO UPDATE SET google = ?3",
                    params![&random()[..32], email, sub, now()],
                )?;
                email.into()
            }
        };
        tx.commit()?;
        Ok(email)
    }

    /// Call only when the person has proved to be the owner of this address. If that was by password,
    /// give its hash: it may have been changed while it was being checked.
    pub fn add_device(&self, email: &str, name: &str, password: Option<&str>) -> Result<SignedIn, No> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let sql = "SELECT id, public FROM user WHERE email = ?1 AND (?2 IS NULL OR password = ?2)";
        let found = tx.query_row(sql, params![email, password], |r| Ok((r.get(0)?, r.get(1)?)));
        let (id, account): (i64, String) = found.optional()?.ok_or(No::WRONG)?;
        let token = random();
        let name: String = name.chars().filter(|c| !c.is_control()).take(60).collect();
        tx.execute(
            "INSERT INTO device (user, token, name, created_at, seen_at) VALUES (?1, ?2, ?3, ?4, ?4)",
            params![id, hash(&token), name, now()],
        )?;
        tx.execute(
            "DELETE FROM device WHERE user = ?1 AND id NOT IN (SELECT id FROM device WHERE user = ?1 ORDER BY seen_at DESC, id DESC LIMIT ?2)",
            [id, MAX_DEVICES],
        )?;
        tx.commit()?;
        Ok(SignedIn { token, account, email: email.into(), time: now() })
    }

    // Tickets: short-lived secrets that finish something started earlier.

    pub fn give_ticket(&self, purpose: &str, key: &str, data: &str, minutes: i64) -> Result<(), No> {
        let db = self.db();
        db.execute("DELETE FROM ticket WHERE expires_at < ?", [now()])?;
        let expires = now() + minutes * 60_000;
        db.execute(
            "INSERT OR REPLACE INTO ticket (purpose, key, data, expires_at) VALUES (?, ?, ?, ?)",
            params![purpose, key, data, expires],
        )?;
        Ok(())
    }

    /// Works once.
    pub fn take_ticket(&self, purpose: &str, key: &str) -> Result<Option<String>, No> {
        let sql = "DELETE FROM ticket WHERE purpose = ? AND key = ? AND expires_at >= ? RETURNING data";
        Ok(self.db().query_row(sql, params![purpose, key, now()], |r| r.get(0)).optional()?)
    }

    /// Whether this is the code that was sent to the address. Five wrong tries and it is worthless.
    pub fn use_code(&self, email: &str, code: &str) -> Result<bool, No> {
        let mut db = self.db();
        let tx = db.transaction()?;
        tx.execute("UPDATE ticket SET tries = tries + 1 WHERE purpose = 'code' AND key = ?", [email])?;
        let sql = "SELECT data FROM ticket WHERE purpose = 'code' AND key = ? AND expires_at >= ? AND tries <= 5";
        let wanted: Option<String> = tx.query_row(sql, params![email, now()], |r| r.get(0)).optional()?;
        let right = wanted.is_some_and(|w| w == hash(&format!("{email} {code}")));
        if right {
            tx.execute("DELETE FROM ticket WHERE purpose = 'code' AND key = ?", [email])?;
        }
        tx.commit()?;
        Ok(right)
    }

    // A person's own data. Every statement here is bound to `user.id`.

    /// Takes in changes and gives back what the device hasn't seen.
    pub fn sync(&self, user: &User, cursor: &str, records: &[Record]) -> Result<Synced, No> {
        if records.len() > MAX_RECORDS {
            return Err(No::BAD_RECORD);
        }
        for r in records {
            let size = r.body.as_ref().map_or(0, |b| b.get().len());
            let object = r.body.as_ref().is_none_or(|b| b.get().starts_with('{'));
            if !KINDS.contains(&r.kind.as_str()) || r.id.is_empty() || r.id.len() > 200 || size > MAX_BODY || !object {
                return Err(No::BAD_RECORD);
            }
        }
        let mut db = self.db();
        let tx = db.transaction()?;
        let epoch: String = tx.query_row("SELECT epoch FROM meta", [], |r| r.get(0))?;
        // The token was checked before the records arrived, and the device may have been signed out since.
        let sql = "SELECT seq, used FROM user JOIN device ON device.user = user.id WHERE user.id = ? AND device.id = ?";
        let (before, mut used): (i64, i64) =
            tx.query_row(sql, [user.id, user.device], |r| Ok((r.get(0)?, r.get(1)?))).optional()?.ok_or(No::SIGNED_OUT)?;

        let mut seq = before;
        let mut kept_otherwise = vec![];
        let time = now();
        for r in records {
            // Nothing can have been changed in the future, or it would win for ever.
            let changed_at = r.changed_at.min(time);
            let sql =
                "SELECT changed_at, ifnull(length(CAST(body AS BLOB)), 0) FROM record WHERE user = ? AND kind = ? AND id = ?";
            let old: Option<(i64, i64)> =
                tx.prepare_cached(sql)?.query_row(params![user.id, r.kind, r.id], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
            if old.is_some_and(|(at, _)| at >= changed_at) {
                kept_otherwise.push(r);
                continue;
            }
            if changed_at != r.changed_at {
                kept_otherwise.push(r);
            }
            let body = r.body.as_ref().map(|b| b.get());
            seq += 1;
            used += body.map_or(0, |b| b.len() as i64) + OVERHEAD - old.map_or(0, |(_, size)| size + OVERHEAD);
            tx.prepare_cached("INSERT OR REPLACE INTO record VALUES (?, ?, ?, ?, ?, ?)")?
                .execute(params![user.id, r.kind, r.id, changed_at, body, seq])?;
        }
        if used > self.max_bytes && seq > before {
            return Err(No::FULL); // the transaction is rolled back
        }

        let known =
            cursor.split_once('.').filter(|c| c.0 == epoch).and_then(|c| c.1.parse::<i64>().ok()).filter(|c| *c <= before);
        let resend = !cursor.is_empty() && known.is_none();
        // With `resend` nothing yet: a device takes what it gets for newer than what it had sent, and what
        // a backup brought back is older. It gets everything once it has sent everything.
        let since = if resend { before } else { known.unwrap_or(0) };
        let (mut found, mut size, mut more) = (vec![], 0, false);
        let mut reached = if resend { 0 } else { seq };
        {
            // What this device sent itself comes after `before` and isn't sent back.
            let sql = "SELECT kind, id, changed_at, body, seq FROM record WHERE user = ? AND seq > ? AND seq <= ? ORDER BY seq";
            let mut q = tx.prepare_cached(sql)?;
            let mut rows = q.query([user.id, since, before])?;
            let mut last = since;
            while let Some(row) = rows.next()? {
                if found.len() == PAGE || size > PAGE_BYTES {
                    (more, reached) = (true, last);
                    break;
                }
                let r = record(row)?;
                size += r.body.as_ref().map_or(0, |b| b.get().len());
                found.push(r);
                last = row.get(4)?;
            }
        }
        let kept = kept_otherwise.iter().map(|r| {
            let sql = "SELECT kind, id, changed_at, body FROM record WHERE user = ? AND kind = ? AND id = ?";
            tx.prepare_cached(sql)?.query_row(params![user.id, r.kind, r.id], record)
        });
        let kept = kept.collect::<rusqlite::Result<Vec<_>>>()?;
        if seq > before {
            tx.execute("UPDATE user SET seq = ?, used = ? WHERE id = ?", [seq, used, user.id])?;
        }
        tx.commit()?;
        if seq > before {
            let _ = self.changed.send(user.id); // nobody may be waiting
        }
        // Where something else was kept than what was sent, the device must know, or the two differ for ever.
        found.extend(kept);
        Ok(Synced { time, cursor: format!("{epoch}.{reached}"), records: found, more, resend })
    }

    pub fn devices(&self, user: &User) -> Result<Vec<Device>, No> {
        let db = self.db();
        let mut q = db.prepare_cached("SELECT id, name, created_at, seen_at FROM device WHERE user = ? ORDER BY seen_at DESC")?;
        let device = |r: &Row| {
            let id = r.get(0)?;
            Ok(Device { id, name: r.get(1)?, created_at: r.get(2)?, seen_at: r.get(3)?, this: id == user.device })
        };
        Ok(q.query_map([user.id], device)?.collect::<rusqlite::Result<_>>()?)
    }

    pub fn remove_device(&self, user: &User, id: i64) -> Result<(), No> {
        match self.db().execute("DELETE FROM device WHERE user = ? AND id = ?", [user.id, id])? {
            0 => Err(No::NOT_FOUND),
            _ => Ok(()),
        }
    }

    pub fn sign_out(&self, user: &User) -> Result<(), No> {
        self.remove_device(user, user.device)
    }

    /// As JSON text, because reading the records into values would change numbers and fail on deep ones.
    pub fn export(&self, user: &User) -> Result<Vec<u8>, No> {
        #[derive(Serialize)]
        struct Export {
            email: String,
            created_at: i64,
            google: bool,
            devices: Vec<Device>,
            records: Vec<Record>,
        }
        let devices = self.devices(user)?;
        let db = self.db();
        let sql = "SELECT email, created_at, google IS NOT NULL FROM user WHERE id = ?";
        let (email, created_at, google): (String, i64, bool) =
            db.query_row(sql, [user.id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        let mut q = db.prepare("SELECT kind, id, changed_at, body FROM record WHERE user = ? ORDER BY kind, id")?;
        let records = q.query_map([user.id], record)?.collect::<rusqlite::Result<Vec<_>>>()?;
        serde_json::to_vec(&Export { email, created_at, google, devices, records }).map_err(|_| No::BROKEN)
    }

    /// Everything about the person goes with it.
    pub fn delete_account(&self, user: &User) -> Result<(), No> {
        let mut db = self.db();
        let tx = db.transaction()?;
        // Unused codes have the address in them.
        let sql = "DELETE FROM ticket WHERE EXISTS
                   (SELECT 1 FROM user WHERE id = ? AND (key = email OR instr(data, '\"' || email || '\"')))";
        tx.execute(sql, [user.id])?;
        tx.execute("DELETE FROM user WHERE id = ?", [user.id])?;
        tx.commit()?;
        let _ = self.changed.send(user.id);
        Ok(())
    }
}

fn record(r: &Row) -> rusqlite::Result<Record> {
    let body: Option<String> = r.get(3)?;
    let body = body.map(RawValue::from_string).transpose();
    let body = body.map_err(|e| rusqlite::Error::FromSqlConversionFailure(3, rusqlite::types::Type::Text, Box::new(e)))?;
    Ok(Record { kind: r.get(0)?, id: r.get(1)?, changed_at: r.get(2)?, body })
}
