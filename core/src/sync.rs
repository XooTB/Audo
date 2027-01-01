//! Keeps this device in step with the person's others, through a server that only passes
//! records on. Everything here waits for the network, so call it away from the UI, with a
//! `Library` of its own. The token belongs in the system's keychain; the core never stores it.

use crate::library::{copies_here, recognise};
use crate::records::{Record, clock_offset, guess, now, set_setting, setting};
use crate::{Copy, Library, Result};
use rusqlite::{Connection, Transaction, TransactionBehavior, params};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fmt;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::time::{Duration, Instant};

pub(crate) const TABLES: &str = "
    -- The records of people who were signed in here before someone else was.
    CREATE TABLE IF NOT EXISTS other_record (
        owner TEXT NOT NULL, kind TEXT NOT NULL, id TEXT NOT NULL, changed_at INTEGER NOT NULL,
        body TEXT, unsent INTEGER NOT NULL, PRIMARY KEY (owner, kind, id)) STRICT, WITHOUT ROWID;
    CREATE INDEX IF NOT EXISTS unsent ON record (kind, id) WHERE unsent = 1;";

/// Why something didn't work.
#[derive(Clone, Debug, PartialEq)]
pub enum Problem {
    Offline,
    /// The address is not that of a sync server, or isn't https.
    NotAServer,
    /// This device was signed out, here or from another one.
    SignedOut,
    WrongPassword,
    WrongCode,
    BadEmail,
    BadPassword,
    TooOften,
    Full,
    Cancelled,
    Other(String),
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Problem::Offline => "The server can't be reached",
            Problem::NotAServer => "There is no sync server at this address",
            Problem::SignedOut => "This device was signed out",
            Problem::WrongPassword => "The email address or the password is wrong",
            Problem::WrongCode => "This code is wrong or too old",
            Problem::BadEmail => "This isn't an email address",
            Problem::BadPassword => "The password needs at least 8 characters",
            Problem::TooOften => "Too many tries. Wait a few minutes",
            Problem::Full => "Your account is full",
            Problem::Cancelled => "Signing in was cancelled",
            Problem::Other(what) => what,
        })
    }
}

impl std::error::Error for Problem {}

impl From<crate::Error> for Problem {
    fn from(e: crate::Error) -> Problem {
        Problem::Other(e.to_string())
    }
}

impl From<rusqlite::Error> for Problem {
    fn from(e: rusqlite::Error) -> Problem {
        Problem::Other(e.to_string())
    }
}

type Done<T> = std::result::Result<T, Problem>;

#[derive(Clone, Debug)]
pub struct Server {
    address: String,
    /// Keeps connections open for a while, so pressing play doesn't have to wait for a new one.
    agent: ureq::Agent,
}

/// A server and the token of this device.
#[derive(Clone, Debug)]
pub struct Account {
    pub server: Server,
    pub token: String,
    /// Whose it is, as in `SignedIn`. Nothing is exchanged while the library is someone else's.
    pub person: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct SignedIn {
    pub token: String,
    /// The same person always has the same one.
    pub account: String,
    pub email: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Device {
    pub id: i64,
    pub name: String,
    pub seen_at: i64,
    /// The one asking.
    pub this: bool,
}

/// A sign-in with Google that was started: open `url` in the browser.
pub struct Google {
    pub url: String,
    secret: String,
    listener: TcpListener,
}

#[derive(Deserialize)]
struct Answer {
    /// The cursor it was asked with.
    #[serde(skip)]
    since: String,
    time: i64,
    cursor: String,
    records: Vec<Record>,
    more: bool,
    resend: bool,
}

const WAITS: Duration = Duration::from_secs(70);

impl Server {
    /// Only over an encrypted connection, except to this computer itself.
    pub fn new(address: &str) -> Done<Server> {
        let address = address.trim().trim_end_matches('/');
        let address = if address.contains("://") { address.to_string() } else { format!("https://{address}") };
        let (scheme, rest) = address.split_once("://").unwrap_or_default();
        let host = rest.rsplit_once(':').map_or(rest, |h| h.0);
        let ok = scheme == "https" || scheme == "http" && ["127.0.0.1", "localhost", "[::1]"].contains(&host);
        let plain = !rest.is_empty() && !rest.contains(['/', '@', '?', '#', ' ']);
        if !ok || !plain {
            return Err(Problem::NotAServer);
        }
        // Redirects are not followed: the token is for this address only.
        let config = ureq::Agent::config_builder().http_status_as_error(false).max_redirects(0).user_agent("audo");
        let agent = config.timeout_connect(Some(Duration::from_secs(10))).max_idle_age(Duration::from_secs(50)).build().into();
        Ok(Server { address, agent })
    }

    pub fn address(&self) -> &str {
        &self.address
    }

    fn ask<T: DeserializeOwned>(&self, method: &str, path: &str, token: Option<&str>, body: Option<Value>) -> Done<T> {
        let answer = self.send(method, path, token, body, Duration::from_secs(30))?;
        match answer.0 {
            200 => serde_json::from_value(answer.1).map_err(|_| Problem::NotAServer),
            _ => Err(problem(&answer.1)),
        }
    }

    fn send(&self, method: &str, path: &str, token: Option<&str>, body: Option<Value>, limit: Duration) -> Done<(u16, Value)> {
        let mut request = ureq::http::Request::builder().method(method).uri(format!("{}{path}", self.address));
        if let Some(token) = token {
            request = request.header("Authorization", format!("Bearer {token}"));
        }
        let request = request.header("Content-Type", "application/json");
        let request = request.body(body.map_or(String::new(), |b| b.to_string())).map_err(|_| Problem::NotAServer)?;
        let request = self.agent.configure_request(request).timeout_global(Some(limit)).build();
        let mut response = self.agent.run(request).map_err(|_| Problem::Offline)?;
        let status = response.status().as_u16();
        // A page of the longest records there can be.
        let answer = response.body_mut().with_config().limit(32 << 20).read_json::<Value>();
        match answer {
            Ok(answer) => Ok((status, answer)),
            Err(ureq::Error::Json(_)) if status < 500 => Err(Problem::NotAServer),
            Err(_) => Err(Problem::Offline),
        }
    }

    /// Whether Google can be used. Also shows that there is a sync server.
    pub fn has_google(&self) -> Done<bool> {
        let info: Value = self.ask("GET", "/v1/info", None, None)?;
        if info["audo"] != 1 {
            return Err(Problem::NotAServer);
        }
        Ok(info["google"] == true)
    }

    /// Mails a code, for a new account or a new password.
    pub fn send_code(&self, email: &str) -> Done<()> {
        self.ask("POST", "/v1/code", None, Some(json!({ "email": email })))
    }

    pub fn set_password(&self, email: &str, code: &str, password: &str, device: &str) -> Done<SignedIn> {
        let body = json!({ "email": email, "code": code, "password": password, "device": device });
        self.ask("POST", "/v1/password", None, Some(body))
    }

    pub fn sign_in(&self, email: &str, password: &str, device: &str) -> Done<SignedIn> {
        self.ask("POST", "/v1/signin", None, Some(json!({ "email": email, "password": password, "device": device })))
    }

    /// For apps that the browser can open again through a link. Gives the address to open in the browser
    /// and a secret to keep until `google_back`.
    pub fn google_link(&self) -> Done<(String, String)> {
        let secret = [random()?, random()?].concat();
        Ok((self.google_start(&secret, "audo%3Asignin"), secret))
    }

    /// `link` is what the app was opened with.
    pub fn google_back(&self, link: &str, secret: &str, device: &str) -> Done<SignedIn> {
        let code = link.strip_prefix("audo:signin?").and_then(google_code).ok_or(Problem::Cancelled)?;
        self.google_finish(code, secret, device)
    }

    fn google_start(&self, secret: &str, back: &str) -> String {
        let challenge = blake3::hash(secret.as_bytes()).to_hex();
        format!("{}/google/start?challenge={challenge}&back={back}", self.address)
    }

    fn google_finish(&self, code: &str, secret: &str, device: &str) -> Done<SignedIn> {
        self.ask("POST", "/v1/google", None, Some(json!({ "code": code, "secret": secret, "device": device })))
    }

    pub fn google(&self) -> Done<Google> {
        let secret = [random()?, random()?].concat();
        let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| Problem::Other(e.to_string()))?;
        let port = listener.local_addr().map_err(|e| Problem::Other(e.to_string()))?.port();
        let url = self.google_start(&secret, &format!("http%3A%2F%2F127.0.0.1%3A{port}%2F"));
        Ok(Google { url, secret, listener })
    }
}

impl Google {
    /// Waits for the browser to come back, for ten minutes at most or until `cancelled` says so.
    pub fn finish(self, server: &Server, device: &str, cancelled: impl Fn() -> bool) -> Done<SignedIn> {
        let io = |e: std::io::Error| Problem::Other(e.to_string());
        self.listener.set_nonblocking(true).map_err(io)?;
        let start = Instant::now();
        loop {
            if cancelled() || start.elapsed() > Duration::from_secs(600) {
                return Err(Problem::Cancelled);
            }
            let Ok((stream, _)) = self.listener.accept() else {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            };
            let Some(answer) = answer_browser(stream) else { continue };
            let code = answer.ok_or(Problem::Cancelled)?;
            return server.google_finish(&code, &self.secret, device);
        }
    }
}

fn google_code(query: &str) -> Option<&str> {
    query.strip_prefix("code=").filter(|c| c.len() == 64 && c.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// The code the browser brings, none if the person said no. Nothing for other requests, such as for an icon.
fn answer_browser(mut stream: std::net::TcpStream) -> Option<Option<String>> {
    stream.set_nonblocking(false).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    let mut line = String::new();
    BufReader::new(std::io::Read::take(&stream, 4096)).read_line(&mut line).ok()?;
    let query = line.strip_prefix("GET /?")?.split(' ').next()?;
    let code = google_code(query);
    let answer = match code {
        Some(code) => Some(code.to_string()),
        None if query.starts_with("error=") => None,
        None => return None,
    };
    let text = if code.is_some() { "You are signed in" } else { "Signing in was cancelled" };
    let page = format!(
        "<!doctype html><meta charset=utf-8><title>{text}</title><style>:root{{color-scheme:light dark}}\
         body{{font:800 44px/1.1 sans-serif;letter-spacing:-.03em;margin:12vh 10vw}}p{{font:400 17px sans-serif;letter-spacing:0}}\
         </style>{text}<p>You can close this page and go back to the app."
    );
    let head =
        format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", page.len());
    let _ = stream.write_all((head + &page).as_bytes()); // the code is what counts
    Some(answer)
}

fn random() -> Done<String> {
    crate::records::random_id(&Connection::open_in_memory()?).map_err(Problem::from)
}

fn problem(answer: &Value) -> Problem {
    match answer["error"].as_str().unwrap_or("") {
        "signed-out" => Problem::SignedOut,
        "wrong-password" => Problem::WrongPassword,
        "wrong-code" => Problem::WrongCode,
        "bad-email" => Problem::BadEmail,
        "bad-password" => Problem::BadPassword,
        "too-often" => Problem::TooOften,
        "full" => Problem::Full,
        "broken" => Problem::Offline, // it will be back
        "" => Problem::NotAServer,
        other => Problem::Other(format!("The server says: {other}")),
    }
}

impl Account {
    fn ask<T: DeserializeOwned>(&self, method: &str, path: &str) -> Done<T> {
        self.server.ask(method, path, Some(&self.token), None)
    }

    pub fn devices(&self) -> Done<Vec<Device>> {
        self.ask("GET", "/v1/devices")
    }

    pub fn remove_device(&self, id: i64) -> Done<()> {
        self.ask("DELETE", &format!("/v1/devices/{id}"))
    }

    pub fn sign_out(&self) -> Done<()> {
        self.ask("POST", "/v1/signout")
    }

    /// Everything the server knows about the person, as text to save.
    pub fn export(&self) -> Done<String> {
        let all: Value = self.ask("GET", "/v1/export")?;
        Ok(format!("{all:#}"))
    }
}

impl Library {
    /// The address of whoever's records these are, also after signing out.
    pub fn owner(&self) -> Option<String> {
        self.setting("owner_email")
    }

    /// The account of who signed in last, with the token the app kept.
    pub fn account(&self, server: Server, token: String) -> Option<Account> {
        Some(Account { server, token, person: self.setting("owner")? })
    }

    /// Call after signing in. Records made before anyone signed in become this person's. Those of
    /// someone else are set aside until that person comes back, and never sent.
    pub fn signed_in(&self, who: &SignedIn) -> Result<()> {
        let tx = immediate(&self.db)?;
        let (owner, email) = (setting(&tx, "owner"), setting(&tx, "owner_email"));
        // An account that was deleted and made again has the same address.
        let same = owner.as_ref().is_none_or(|o| *o == who.account) || email.as_ref() == Some(&who.email);
        if !same {
            tx.execute("INSERT OR REPLACE INTO other_record SELECT ?, kind, id, changed_at, body, unsent FROM record", [&owner])?;
            tx.execute("DELETE FROM record", [])?;
            tx.execute(
                "INSERT INTO record SELECT kind, id, changed_at, body, unsent FROM other_record WHERE owner = ?",
                [&who.account],
            )?;
            tx.execute("DELETE FROM other_record WHERE owner = ?", [&who.account])?;
        }
        if owner.as_ref() != Some(&who.account) {
            start_over(&tx)?;
        }
        set_setting(&tx, "owner", Some(&who.account))?;
        set_setting(&tx, "owner_email", Some(&who.email))?;
        learn(&tx, &copies_here(&tx)?)?;
        Ok(tx.commit()?)
    }

    /// Deletes everything on the server. This device keeps its history, as nobody's in particular.
    pub fn delete_account(&self, account: &Account) -> Done<()> {
        account.ask::<()>("DELETE", "/v1/account")?;
        let tx = immediate(&self.db)?;
        belongs_to(&tx, account)?;
        set_setting(&tx, "owner", None)?;
        set_setting(&tx, "owner_email", None)?;
        Ok(tx.commit()?)
    }

    /// Whether something changed here that the server doesn't know yet.
    pub fn has_unsent(&self) -> Result<bool> {
        Ok(self.db.prepare_cached("SELECT 1 FROM record WHERE unsent = 1 LIMIT 1")?.exists([])?)
    }

    /// Sends what changed here and takes in what changed elsewhere. True if there was any of that.
    pub fn sync(&self, account: &Account) -> Done<bool> {
        let mut news = false;
        let mut corrected = false;
        loop {
            let unsent = self.unsent(account)?;
            let Some(answer) = self.exchange(account, &unsent, false)? else {
                if std::mem::replace(&mut corrected, true) {
                    return Err(Problem::Other("The clock of this device keeps changing".into()));
                }
                continue;
            };
            let Some(changed) = self.take_in(account, &unsent, &answer)? else { continue };
            news |= changed;
            if !answer.more && !answer.resend && self.unsent(account)?.is_empty() {
                return Ok(news);
            }
        }
    }

    /// Waits up to a minute for something to change elsewhere, and takes it in.
    pub fn listen(&self, account: &Account) -> Done<bool> {
        match self.exchange(account, &[], true)? {
            Some(answer) => Ok(self.take_in(account, &[], &answer)?.unwrap_or(false)),
            None => Ok(false),
        }
    }

    /// About a megabyte of them.
    fn unsent(&self, account: &Account) -> Done<Vec<Record>> {
        let tx = self.db.unchecked_transaction()?; // someone else may be signing in right now
        belongs_to(&tx, account)?;
        let mut q = tx.prepare_cached("SELECT kind, id, changed_at, body FROM record WHERE unsent = 1 LIMIT 500")?;
        let mut size = 0;
        let mut out = vec![];
        let mut rows = q.query([])?;
        while let Some(r) = rows.next()? {
            let body: Option<String> = r.get(3)?;
            size += body.as_ref().map_or(0, String::len);
            out.push(Record {
                kind: r.get(0)?,
                id: r.get(1)?,
                changed_at: r.get(2)?,
                body: body.map(|b| serde_json::from_str(&b)).transpose().map_err(crate::Error::from)?,
            });
            if size > 1 << 20 {
                break;
            }
        }
        Ok(out)
    }

    /// Nothing if the clock was wrong. It is right now, so try again.
    fn exchange(&self, account: &Account, records: &[Record], wait: bool) -> Done<Option<Answer>> {
        #[derive(Serialize)]
        struct Exchange<'a> {
            clock: i64,
            cursor: String,
            records: &'a [Record],
            wait: bool,
        }
        let cursor = setting(&self.db, "cursor").unwrap_or_default();
        let sent = Instant::now();
        let body = json!(Exchange { clock: now(&self.db), cursor: cursor.clone(), records, wait });
        let limit = if wait { WAITS } else { Duration::from_secs(30) };
        let (status, answer) = account.server.send("POST", "/v1/sync", Some(&account.token), Some(body), limit)?;
        match status {
            200 => {
                let mut answer: Answer = serde_json::from_value(answer).map_err(|_| Problem::NotAServer)?;
                answer.since = cursor;
                // Small differences are put right quietly. A long wait says nothing about the clock.
                let on_the_way = sent.elapsed().as_millis() as i64;
                if !wait && on_the_way < 2000 {
                    let off = answer.time + on_the_way / 2 - now(&self.db);
                    if off.abs() > 1000 {
                        self.correct_clock(off, false)?;
                    }
                }
                Ok(Some(answer))
            }
            409 => {
                let time = answer["time"].as_i64().ok_or(Problem::NotAServer)?;
                self.correct_clock(time - now(&self.db), true)?;
                Ok(None)
            }
            _ => Err(problem(&answer)),
        }
    }

    /// `off` is what the clock was behind. Then what it dated and nobody has seen is put right as well.
    fn correct_clock(&self, off: i64, records: bool) -> Result<()> {
        let tx = immediate(&self.db)?;
        set_setting(&tx, "clock_offset", Some(&(clock_offset(&tx) + off).to_string()))?;
        if records {
            tx.execute("UPDATE record SET changed_at = max(changed_at + ?, 2) WHERE unsent = 1 AND changed_at > 1", [off])?;
            for (kind, field) in [("session", "started_at"), ("session", "ended_at"), ("bookmark", "created_at")] {
                tx.execute(
                    "UPDATE record SET body = json_set(body, ?1, (body ->> ?1) + ?2) WHERE unsent = 1 AND kind = ?3 AND body IS NOT NULL",
                    params![format!("$.{field}"), off, kind],
                )?;
            }
        }
        Ok(tx.commit()?)
    }

    /// Whether anything changed. Nothing if the answer came too late to be used.
    fn take_in(&self, account: &Account, sent: &[Record], answer: &Answer) -> Done<Option<bool>> {
        let tx = immediate(&self.db)?;
        belongs_to(&tx, account)?;
        for r in sent {
            // Unless it changed again in the meantime.
            tx.prepare_cached("UPDATE record SET unsent = 0 WHERE kind = ? AND id = ? AND changed_at = ?")
                .and_then(|mut q| q.execute(params![r.kind, r.id, r.changed_at]))?;
        }
        // Sending and waiting for news happen side by side. If the other one was faster, this is old.
        if setting(&tx, "cursor").unwrap_or_default() != answer.since {
            tx.commit()?;
            return Ok(None);
        }
        let mut news = false;
        let mut new_copies: Vec<Copy> = vec![];
        for r in &answer.records {
            let body = r.body.as_ref().map(Value::to_string);
            let sql = "SELECT count(*) FROM record WHERE kind = ? AND id = ?";
            let known: i64 = tx.prepare_cached(sql)?.query_row([&r.kind, &r.id], |r| r.get(0))?;
            // What the server has seen from here, it has judged. Its choice counts for everyone.
            let sql =
                "INSERT INTO record VALUES (?1, ?2, ?3, ?4, 0) ON CONFLICT DO UPDATE SET changed_at = ?3, body = ?4, unsent = 0
                       WHERE (unsent = 0 OR ?3 >= changed_at) AND (body IS NOT ?4 OR changed_at != ?3)";
            let changed = tx.prepare_cached(sql)?.execute(params![r.kind, r.id, r.changed_at, body])?;
            news |= changed > 0;
            if known == 0 && r.kind == "copy" {
                new_copies.extend(r.body.clone().and_then(|b| serde_json::from_value(b).ok()));
            }
        }
        set_setting(&tx, "cursor", Some(&answer.cursor))?;
        if answer.resend {
            tx.execute("UPDATE record SET unsent = 1", [])?;
        }
        learn(&tx, &new_copies)?;
        tx.commit()?;
        Ok(Some(news))
    }
}

fn belongs_to(db: &Connection, account: &Account) -> Done<()> {
    (setting(db, "owner").as_ref() == Some(&account.person)).then_some(()).ok_or(Problem::Cancelled)
}

/// Everything is sent and fetched again. What the other side already has does no harm.
fn start_over(db: &Connection) -> Result<()> {
    set_setting(db, "cursor", None)?;
    db.execute("UPDATE record SET unsent = 1", [])?;
    Ok(())
}

/// Recognises books of this device among copies that are new to it. An answer the user gave on
/// another device may still be on its way, and wins when it arrives.
fn learn(db: &Connection, new: &[Copy]) -> Result<()> {
    if new.is_empty() {
        return Ok(());
    }
    let mut here = copies_here(db)?;
    for copy in &here {
        guess(db, "copy", &copy.audio_id, copy)?;
    }
    for copy in new {
        here.retain(|c| c.audio_id != copy.audio_id);
        recognise(db, copy, &here)?;
    }
    Ok(())
}

/// Reading first and writing later in one transaction fails when someone else writes in between.
fn immediate(db: &Connection) -> Result<Transaction<'_>> {
    Ok(Transaction::new_unchecked(db, TransactionBehavior::Immediate)?)
}

#[test]
fn addresses() {
    for (given, meant) in [
        ("sync.example.org", "https://sync.example.org"),
        (" https://sync.example.org:8443/ ", "https://sync.example.org:8443"),
        ("http://127.0.0.1:8080", "http://127.0.0.1:8080"),
        ("http://localhost", "http://localhost"),
    ] {
        assert_eq!(Server::new(given).unwrap().address(), meant);
    }
    for bad in [
        "",
        "http://sync.example.org",
        "http://127.0.0.1.example.org",
        "ftp://a.b",
        "https://me@a.b",
        "https://a.b/c",
        "http://localhost@a.b:1",
    ] {
        assert_eq!(Server::new(bad).unwrap_err(), Problem::NotAServer, "{bad}");
    }
}

#[test]
fn clock() {
    let lib = Library::in_memory().unwrap();
    let before = now(&lib.db);
    lib.correct_clock(5000, false).unwrap();
    lib.correct_clock(-2000, true).unwrap();
    assert!((now(&lib.db) - before - 3000).abs() < 1000);
}
