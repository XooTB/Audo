//! The database. People's data can only be reached with a [`User`], and only a valid token makes one.

use crate::No;
use postgres::config::{Host, SslMode};
use postgres::{Config, Row};
use r2d2_postgres::PostgresConnectionManager;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::broadcast;
use tokio_postgres_rustls::MakeRustlsConnect;

/// Run at every start, so a change to a table goes at the end: ALTER TABLE … ADD COLUMN IF NOT EXISTS.
const TABLES: &str = "
    SELECT pg_advisory_xact_lock(7283);        -- two servers may start at once
    CREATE TABLE IF NOT EXISTS meta (one BOOLEAN PRIMARY KEY CHECK (one), epoch TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS person (
        id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY, public TEXT NOT NULL UNIQUE,
        email TEXT NOT NULL UNIQUE, password TEXT, google TEXT UNIQUE,
        seq BIGINT NOT NULL DEFAULT 0, used BIGINT NOT NULL DEFAULT 0, created_at BIGINT NOT NULL);
    CREATE TABLE IF NOT EXISTS device (
        id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY, person BIGINT NOT NULL REFERENCES person ON DELETE CASCADE,
        token TEXT NOT NULL UNIQUE,            -- a hash, the token itself is only on the device
        name TEXT NOT NULL, created_at BIGINT NOT NULL, seen_at BIGINT NOT NULL);
    CREATE INDEX IF NOT EXISTS device_person ON device (person);
    CREATE TABLE IF NOT EXISTS record (
        person BIGINT NOT NULL REFERENCES person ON DELETE CASCADE, kind TEXT NOT NULL, id TEXT NOT NULL,
        changed_at BIGINT NOT NULL, body TEXT, seq BIGINT NOT NULL,
        PRIMARY KEY (person, kind, id));
    CREATE UNIQUE INDEX IF NOT EXISTS record_seq ON record (person, seq);
    CREATE TABLE IF NOT EXISTS ticket (
        purpose TEXT NOT NULL, key TEXT NOT NULL, data TEXT NOT NULL,
        tries INTEGER NOT NULL DEFAULT 0, expires_at BIGINT NOT NULL, PRIMARY KEY (purpose, key));";

const KINDS: [&str; 9] = ["copy", "details", "link", "session", "speed", "finished", "bookmark", "shelf", "on_shelf"];
const PAGE: i64 = 1000;
/// A page ends after this much text, so that a few slow readers don't fill the memory.
const PAGE_BYTES: i64 = 1 << 20;
const MAX_RECORDS: usize = 1000;
/// What a record costs besides its text, so that empty ones count too.
const OVERHEAD: i64 = 200;
pub const MAX_BODY: usize = 16 * 1024;
const MAX_DEVICES: i64 = 50;
/// Requests that use the database at the same time. The others wait for their turn.
const CONNECTIONS: u32 = 10;
const PATIENCE: Duration = Duration::from_secs(15);

type Pool = r2d2::Pool<PostgresConnectionManager<MakeRustlsConnect>>;

pub struct Store {
    /// There until the end.
    pool: Option<Pool>,
    /// The number of every user whose data just changed.
    // shortcut: known only to this server, so there can be just one; use LISTEN and NOTIFY for more.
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

/// Passwords and people's data never cross a network in the open, unless the address asks for it by `sslmode=disable`.
fn config(address: &str) -> Result<Config, postgres::Error> {
    let mut config: Config = address.parse()?;
    let near = |h: &Host| match h {
        Host::Tcp(name) => ["localhost", "127.0.0.1", "::1"].contains(&name.as_str()),
        Host::Unix(_) => true,
    };
    // The default would go on without if whoever answers says it can't encrypt.
    if config.get_ssl_mode() == SslMode::Prefer && !config.get_hosts().iter().all(near) {
        config.ssl_mode(SslMode::Require);
    }
    config.application_name("audo-server").connect_timeout(PATIENCE).tcp_user_timeout(PATIENCE);
    Ok(config)
}

#[test]
fn far_databases_are_only_reached_encrypted() {
    let mode = |address: &str| config(address).unwrap().get_ssl_mode();
    assert_eq!(mode("postgres://a:b@db.example.org/x"), SslMode::Require);
    assert_eq!(mode("postgres://a:b@db.example.org/x?sslmode=require&channel_binding=require"), SslMode::Require);
    assert_eq!(mode("host=localhost,db.example.org user=a"), SslMode::Require);
    assert_eq!(mode("postgres://a:b@localhost/x"), SslMode::Prefer);
    assert_eq!(mode("postgres://a:b@db/x?sslmode=disable"), SslMode::Disable);
}

impl Store {
    pub fn open(address: &str, max_bytes: i64) -> Result<Store, Box<dyn std::error::Error>> {
        let config = config(address)?;
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let tls = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()?
            .with_root_certificates(rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() })
            .with_no_client_auth();
        let tls = MakeRustlsConnect::new(tls);
        // Not from the pool, which tries for a while and then doesn't say what was wrong.
        let mut db = config.connect(tls.clone())?;
        db.batch_execute(TABLES)?;
        db.execute("INSERT INTO meta VALUES (true, $1) ON CONFLICT DO NOTHING", &[&&random()[..16]])?;
        // Holds no connection for later, so that a database which sleeps when nobody needs it can.
        let pool = r2d2::Pool::builder().max_size(CONNECTIONS).min_idle(Some(0)).connection_timeout(PATIENCE);
        let pool = pool.build(PostgresConnectionManager::new(config, tls))?;
        Ok(Store { pool: Some(pool), changed: broadcast::channel(1024).0, max_bytes })
    }

    /// Call after putting back a backup: devices then send again what the backup doesn't have.
    pub fn restored(&self) -> Result<(), No> {
        self.db()?.execute("UPDATE meta SET epoch = $1", &[&&random()[..16]])?;
        Ok(())
    }

    fn db(&self) -> Result<r2d2::PooledConnection<PostgresConnectionManager<MakeRustlsConnect>>, No> {
        Ok(self.pool.as_ref().ok_or(No::BROKEN)?.get()?)
    }

    // Accounts. None of these hand out anything about a person except to that person.

    /// The one place where a `User` is made.
    pub fn who(&self, token: &str) -> Result<User, No> {
        let mut db = self.db()?;
        let found = db.query_opt("SELECT person, id, seen_at FROM device WHERE token = $1", &[&hash(token)])?;
        let row = found.ok_or(No::SIGNED_OUT)?;
        let user = User { id: row.get(0), device: row.get(1) };
        if now() - row.get::<_, i64>(2) > 60_000 {
            db.execute("UPDATE device SET seen_at = $1 WHERE id = $2", &[&now(), &user.device])?;
        }
        Ok(user)
    }

    pub fn password_of(&self, email: &str) -> Result<Option<String>, No> {
        let row = self.db()?.query_opt("SELECT password FROM person WHERE email = $1", &[&email])?;
        Ok(row.and_then(|r| r.get(0)))
    }

    /// For someone who has shown that the address is theirs. Makes the account if there is none.
    /// Devices signed in with the old password are signed out.
    pub fn set_password(&self, email: &str, password: &str) -> Result<(), No> {
        let mut db = self.db()?;
        let mut tx = db.transaction()?;
        tx.execute(
            "INSERT INTO person (public, email, password, created_at) VALUES ($1, $2, $3, $4) ON CONFLICT (email) DO UPDATE SET password = $3",
            &[&&random()[..32], &email, &password, &now()],
        )?;
        tx.execute("DELETE FROM device WHERE person = (SELECT id FROM person WHERE email = $1)", &[&email])?;
        Ok(tx.commit()?)
    }

    /// The address that belongs to this Google account, which Google has verified. Every address
    /// here is verified, so the same address means the same person.
    pub fn google(&self, sub: &str, email: &str) -> Result<String, No> {
        let mut db = self.db()?;
        let mut tx = db.transaction()?;
        let email = match tx.query_opt("SELECT email FROM person WHERE google = $1", &[&sub])? {
            Some(known) => known.get(0),
            None => {
                tx.execute(
                    "INSERT INTO person (public, email, google, created_at) VALUES ($1, $2, $3, $4) ON CONFLICT (email) DO UPDATE SET google = $3",
                    &[&&random()[..32], &email, &sub, &now()],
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
        let mut db = self.db()?;
        let mut tx = db.transaction()?;
        // Locked, so that a new password waits for this device and then signs it out.
        let sql = "SELECT id, public FROM person WHERE email = $1 AND ($2::text IS NULL OR password = $2) FOR UPDATE";
        let row = tx.query_opt(sql, &[&email, &password])?.ok_or(No::WRONG)?;
        let (id, account): (i64, String) = (row.get(0), row.get(1));
        let token = random();
        let name: String = name.chars().filter(|c| !c.is_control()).take(60).collect();
        tx.execute(
            "INSERT INTO device (person, token, name, created_at, seen_at) VALUES ($1, $2, $3, $4, $4)",
            &[&id, &hash(&token), &name, &now()],
        )?;
        tx.execute(
            "DELETE FROM device WHERE person = $1 AND id NOT IN (SELECT id FROM device WHERE person = $1 ORDER BY seen_at DESC, id DESC LIMIT $2)",
            &[&id, &MAX_DEVICES],
        )?;
        tx.commit()?;
        Ok(SignedIn { token, account, email: email.into(), time: now() })
    }

    // Tickets: short-lived secrets that finish something started earlier.

    pub fn give_ticket(&self, purpose: &str, key: &str, data: &str, minutes: i64) -> Result<(), No> {
        let mut db = self.db()?;
        db.execute("DELETE FROM ticket WHERE expires_at < $1", &[&now()])?;
        db.execute(
            "INSERT INTO ticket (purpose, key, data, expires_at) VALUES ($1, $2, $3, $4)
             ON CONFLICT (purpose, key) DO UPDATE SET data = $3, tries = 0, expires_at = $4",
            &[&purpose, &key, &data, &(now() + minutes * 60_000)],
        )?;
        Ok(())
    }

    /// Works once.
    pub fn take_ticket(&self, purpose: &str, key: &str) -> Result<Option<String>, No> {
        let sql = "DELETE FROM ticket WHERE purpose = $1 AND key = $2 AND expires_at >= $3 RETURNING data";
        Ok(self.db()?.query_opt(sql, &[&purpose, &key, &now()])?.map(|r| r.get(0)))
    }

    /// Whether this is the code that was sent to the address. Five wrong tries and it is worthless.
    pub fn use_code(&self, email: &str, code: &str) -> Result<bool, No> {
        let mut db = self.db()?;
        let mut tx = db.transaction()?;
        // Locks it as well: of two right tries at once, the second finds nothing.
        let sql = "UPDATE ticket SET tries = tries + 1 WHERE purpose = 'code' AND key = $1 RETURNING data, expires_at >= $2 AND tries <= 5";
        let found = tx.query_opt(sql, &[&email, &now()])?;
        let right = found.is_some_and(|r| r.get(1) && r.get::<_, &str>(0) == hash(&format!("{email} {code}")));
        if right {
            tx.execute("DELETE FROM ticket WHERE purpose = 'code' AND key = $1", &[&email])?;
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
            // Postgres can't store text with a zero byte in it.
            let name = (1..=200).contains(&r.id.len()) && !r.id.contains('\0');
            if !KINDS.contains(&r.kind.as_str()) || !name || size > MAX_BODY || !object {
                return Err(No::BAD_RECORD);
            }
        }
        // Every question to the database takes a trip over the network, so there is none per record.
        let mut db = self.db()?;
        let mut tx = db.transaction()?;
        // The token was checked before the records arrived, and the device may have been signed out since.
        // Whoever writes has the person's records for themselves until the end.
        let sql =
            "SELECT p.seq, p.used, meta.epoch FROM meta, person p JOIN device d ON d.person = p.id WHERE p.id = $1 AND d.id = $2";
        let lock = if records.is_empty() { "" } else { " FOR NO KEY UPDATE OF p FOR KEY SHARE OF d" };
        let row = tx.query_opt(&format!("{sql}{lock}"), &[&user.id, &user.device])?.ok_or(No::SIGNED_OUT)?;
        let (before, mut used, epoch): (i64, i64, String) = (row.get(0), row.get(1), row.get(2));

        let mut seq = before;
        let time = now();
        // By kind and id: when it was changed and how big it is.
        let mut there: HashMap<(&str, &str), (i64, i64)> = HashMap::new();
        if !records.is_empty() {
            let sql = "SELECT n, changed_at, coalesce(octet_length(body), 0)::bigint
                       FROM unnest($2::text[], $3::text[]) WITH ORDINALITY AS sent (kind, id, n) JOIN record USING (kind, id) WHERE person = $1";
            let (kinds, ids): (Vec<_>, Vec<_>) = records.iter().map(|r| (&r.kind, &r.id)).unzip();
            for row in tx.query(sql, &[&user.id, &kinds, &ids])? {
                let r = &records[row.get::<_, i64>(0) as usize - 1];
                there.insert((&r.kind, &r.id), (row.get(1), row.get(2)));
            }
        }
        let mut new: HashMap<(&str, &str), (i64, Option<&str>, i64)> = HashMap::new();
        let mut kept_otherwise = vec![];
        for r in records {
            // Nothing can have been changed in the future, or it would win for ever.
            let changed_at = r.changed_at.min(time);
            let key = (r.kind.as_str(), r.id.as_str());
            let old = there.get(&key).copied();
            if old.is_some_and(|(at, _)| at >= changed_at) {
                kept_otherwise.push(key);
                continue;
            }
            if changed_at != r.changed_at {
                kept_otherwise.push(key);
            }
            let body = r.body.as_ref().map(|b| b.get());
            let size = body.map_or(0, |b| b.len() as i64);
            seq += 1;
            used += size + OVERHEAD - old.map_or(0, |(_, size)| size + OVERHEAD);
            there.insert(key, (changed_at, size));
            new.insert(key, (changed_at, body, seq));
        }
        if seq > before {
            if used > self.max_bytes {
                return Err(No::FULL);
            }
            let (keys, values): (Vec<_>, Vec<_>) = new.into_iter().unzip();
            let (kinds, ids): (Vec<_>, Vec<_>) = keys.into_iter().unzip();
            let times: Vec<_> = values.iter().map(|v| v.0).collect();
            let bodies: Vec<_> = values.iter().map(|v| v.1).collect();
            let seqs: Vec<_> = values.iter().map(|v| v.2).collect();
            tx.execute(
                "INSERT INTO record (person, kind, id, changed_at, body, seq)
                 SELECT $1, * FROM unnest($2::text[], $3::text[], $4::bigint[], $5::text[], $6::bigint[])
                 ON CONFLICT (person, kind, id) DO UPDATE SET changed_at = excluded.changed_at, body = excluded.body, seq = excluded.seq",
                &[&user.id, &kinds, &ids, &times, &bodies, &seqs],
            )?;
            tx.execute("UPDATE person SET seq = $1, used = $2 WHERE id = $3", &[&seq, &used, &user.id])?;
        }

        let known =
            cursor.split_once('.').filter(|c| c.0 == epoch).and_then(|c| c.1.parse::<i64>().ok()).filter(|c| *c <= before);
        let resend = !cursor.is_empty() && known.is_none();
        // With `resend` nothing yet: a device takes what it gets for newer than what it had sent, and what
        // a backup brought back is older. It gets everything once it has sent everything.
        let since = if resend { before } else { known.unwrap_or(0) };
        let mut reached = if resend { 0 } else { seq };
        // What this device sent itself comes after `before` and isn't sent back.
        let sql = "SELECT kind, id, changed_at, body, seq, more FROM (
                       SELECT *, count(*) OVER () AS more,
                              coalesce(sum(octet_length(body)) OVER (ORDER BY seq ROWS BETWEEN UNBOUNDED PRECEDING AND 1 PRECEDING), 0) AS earlier
                       FROM (SELECT * FROM record WHERE person = $1 AND seq > $2 AND seq <= $3 ORDER BY seq LIMIT $4::bigint + 1) AS next
                   ) AS page WHERE earlier <= $5 ORDER BY seq LIMIT $4";
        let rows = tx.query(sql, &[&user.id, &since, &before, &PAGE, &PAGE_BYTES])?;
        let more = rows.last().is_some_and(|last| last.get::<_, i64>(5) > rows.len() as i64);
        if let Some(last) = rows.last().filter(|_| more) {
            reached = last.get(4);
        }
        let mut found = rows.iter().map(record).collect::<Result<Vec<_>, _>>()?;
        if !kept_otherwise.is_empty() {
            // Where something else was kept than what was sent, the device must know, or the two differ for ever.
            let sql = "SELECT kind, id, changed_at, body
                       FROM unnest($2::text[], $3::text[]) WITH ORDINALITY AS sent (kind, id, n) JOIN record USING (kind, id) WHERE person = $1 ORDER BY n";
            let (kinds, ids): (Vec<_>, Vec<_>) = kept_otherwise.into_iter().unzip();
            for row in tx.query(sql, &[&user.id, &kinds, &ids])? {
                found.push(record(&row)?);
            }
        }
        tx.commit()?;
        if seq > before {
            let _ = self.changed.send(user.id); // nobody may be waiting
        }
        Ok(Synced { time, cursor: format!("{epoch}.{reached}"), records: found, more, resend })
    }

    pub fn devices(&self, user: &User) -> Result<Vec<Device>, No> {
        let sql = "SELECT id, name, created_at, seen_at FROM device WHERE person = $1 ORDER BY seen_at DESC";
        let device = |r: Row| {
            let id = r.get(0);
            Device { id, name: r.get(1), created_at: r.get(2), seen_at: r.get(3), this: id == user.device }
        };
        Ok(self.db()?.query(sql, &[&user.id])?.into_iter().map(device).collect())
    }

    pub fn remove_device(&self, user: &User, id: i64) -> Result<(), No> {
        match self.db()?.execute("DELETE FROM device WHERE person = $1 AND id = $2", &[&user.id, &id])? {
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
        let mut db = self.db()?;
        let sql = "SELECT email, created_at, google IS NOT NULL FROM person WHERE id = $1";
        let row = db.query_opt(sql, &[&user.id])?.ok_or(No::SIGNED_OUT)?;
        let records =
            db.query("SELECT kind, id, changed_at, body FROM record WHERE person = $1 ORDER BY kind, id", &[&user.id])?;
        let records = records.iter().map(record).collect::<Result<Vec<_>, _>>()?;
        serde_json::to_vec(&Export { email: row.get(0), created_at: row.get(1), google: row.get(2), devices, records })
            .map_err(|_| No::BROKEN)
    }

    /// Everything about the person goes with it.
    pub fn delete_account(&self, user: &User) -> Result<(), No> {
        let mut db = self.db()?;
        let mut tx = db.transaction()?;
        // Unused codes have the address in them.
        let sql =
            "DELETE FROM ticket USING person WHERE person.id = $1 AND (key = email OR strpos(data, '\"' || email || '\"') > 0)";
        tx.execute(sql, &[&user.id])?;
        tx.execute("DELETE FROM person WHERE id = $1", &[&user.id])?;
        tx.commit()?;
        let _ = self.changed.send(user.id);
        Ok(())
    }
}

impl Drop for Store {
    /// Each connection has a small runtime of its own, which mustn't end inside the server's.
    fn drop(&mut self) {
        let pool = self.pool.take();
        let _ = std::thread::spawn(move || drop(pool)).join();
    }
}

fn record(r: &Row) -> Result<Record, No> {
    let body = r.get::<_, Option<String>>(3).map(RawValue::from_string).transpose().map_err(|_| No::BROKEN)?;
    Ok(Record { kind: r.get(0), id: r.get(1), changed_at: r.get(2), body })
}
