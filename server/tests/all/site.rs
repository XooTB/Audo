//! A server of its own for every test, on this computer only: a new database, a mailer that keeps
//! the mails, and something that answers like Google.

use audo_server::{Config, google::Google, server, store::Store};
use rusqlite::{Connection, types::Value as Cell};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tokio::net::TcpListener;
use tokio::sync::oneshot;

pub const CAP: i64 = 50 << 20;
pub const PASSWORD: &str = "correct horse";
/// The tests say with this where a visitor comes from, as a proxy would.
pub const IP: &str = "x-test-ip";

pub struct Folder(PathBuf);

impl Folder {
    pub fn new() -> Folder {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let name = format!("audo-server-test-{}-{}", std::process::id(), COUNT.fetch_add(1, Relaxed));
        let path = std::env::temp_dir().join(name);
        std::fs::create_dir(&path).unwrap();
        Folder(path)
    }

    pub fn db(&self) -> PathBuf {
        self.0.join("audo.db")
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

type Shared<T> = Arc<Mutex<T>>;

pub struct Site {
    pub url: String,
    /// Address and text.
    pub mails: Shared<Vec<(String, String)>>,
    /// What "Google" says about whoever brings this code.
    pub claims: Shared<HashMap<String, Value>>,
    /// The forms "Google" was sent.
    pub forms: Shared<Vec<String>>,
    agent: ureq::Agent,
    visitors: AtomicU32,
    running: Option<(oneshot::Sender<()>, JoinHandle<()>)>,
    pub folder: Folder, // last, so that it goes when the server has stopped
}

#[derive(Debug)]
pub struct Answer {
    pub status: u16,
    pub location: String,
    pub text: String,
}

impl Answer {
    pub fn json(&self) -> Value {
        serde_json::from_str(&self.text).unwrap_or_else(|e| panic!("{e}: {self:?}"))
    }

    /// The answer, if it went well.
    #[track_caller]
    pub fn ok(&self) -> Value {
        assert_eq!(self.status, 200, "{self:?}");
        self.json()
    }

    #[track_caller]
    pub fn refused(&self, status: u16, error: &str) {
        assert_eq!((self.status, self.json()["error"].as_str()), (status, Some(error)), "{self:?}");
    }
}

impl Site {
    pub fn new() -> Site {
        Site::with(CAP, Some(IP))
    }

    pub fn with(cap: i64, ip_header: Option<&str>) -> Site {
        let folder = Folder::new();
        let store = Store::open(&folder.db(), cap).unwrap();
        Site::start(folder, store, ip_header, false)
    }

    /// With `hurry`, the server never waits: when it has nothing else to do, its clock jumps ahead.
    pub fn start(folder: Folder, store: Store, ip_header: Option<&str>, hurry: bool) -> Site {
        let mails = Shared::<Vec<(String, String)>>::default();
        let (claims, forms) = (Shared::<HashMap<String, Value>>::default(), Shared::<Vec<String>>::default());
        let ip_header = ip_header.map(|h| h.parse().unwrap());
        let (tell, told) = std::sync::mpsc::channel();
        let (stop, stopped) = oneshot::channel::<()>();
        let (post, answers, seen) = (Arc::clone(&mails), Arc::clone(&claims), Arc::clone(&forms));
        let thread = std::thread::spawn(move || {
            use tokio::runtime::Builder;
            let mut builder = if hurry { Builder::new_current_thread() } else { Builder::new_multi_thread() };
            let builder = if hurry { builder.start_paused(true) } else { builder.worker_threads(2) };
            let runtime = builder.enable_all().build().unwrap();
            runtime.block_on(async {
                let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
                let google_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
                let url = format!("http://{}", listener.local_addr().unwrap());
                let mut google = Google::new("our-id".into(), "our secret&".into());
                google.sign_in_url = "http://127.0.0.1:1/auth".into();
                google.token_url = format!("http://{}/token", google_listener.local_addr().unwrap());
                let mail = Box::new(move |to: &str, _: &str, text: &str| {
                    post.lock().unwrap().push((to.into(), text.into()));
                    Ok(())
                });
                let app = server(Config { url: url.clone(), mail, google: Some(google), ip_header }, store);
                tell.send(url).unwrap();
                tokio::select! {
                    e = axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()) => panic!("{e:?}"),
                    e = axum::serve(google_listener, fake_google(answers, seen)) => panic!("{e:?}"),
                    _ = stopped => {}
                }
            });
            runtime.shutdown_timeout(Duration::from_secs(1));
        });
        let agent = ureq::Agent::config_builder().http_status_as_error(false).max_redirects(0).max_redirects_will_error(false);
        // The server hangs up after a request that it didn't read to the end.
        let agent = agent.max_idle_connections(0);
        let agent = agent.timeout_global(Some(Duration::from_secs(20))).build().into();
        let url = told.recv().unwrap();
        Site { url, mails, claims, forms, agent, visitors: 0.into(), running: Some((stop, thread)), folder }
    }

    /// Every request comes from somewhere else unless `headers` says otherwise, so limits don't get in the way.
    pub fn send(&self, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> Answer {
        self.try_send(method, path, headers, body).unwrap_or_else(|| panic!("no answer to {method} {path}"))
    }

    pub fn try_send(&self, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> Option<Answer> {
        let mut request = ureq::http::Request::builder().method(method).uri(format!("{}{path}", self.url));
        request = request.header("Content-Type", "application/json");
        if !headers.iter().any(|h| h.0 == IP) {
            request = request.header(IP, std::net::Ipv4Addr::from((10 << 24) + self.visitors.fetch_add(1, Relaxed)).to_string());
        }
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let mut answer = self.agent.run(request.body(body.to_string()).unwrap()).ok()?;
        let location = answer.headers().get("location").map_or("", |l| l.to_str().unwrap()).to_string();
        let text = answer.body_mut().with_config().limit(100 << 20).read_to_string().unwrap();
        Some(Answer { status: answer.status().as_u16(), location, text })
    }

    pub fn post(&self, path: &str, body: Value) -> Answer {
        self.send("POST", path, &[], &body.to_string())
    }

    /// Asks for a code and reads the mail.
    pub fn code(&self, email: &str) -> String {
        let count = || self.mails.lock().unwrap().iter().filter(|m| m.0 == email).count();
        let before = count();
        self.post("/v1/code", json!({ "email": email })).ok();
        until("the mail", || count() > before);
        let mails = self.mails.lock().unwrap();
        let text = &mails.iter().rfind(|m| m.0 == email).unwrap().1;
        text.lines().next().unwrap().strip_prefix("Your code is ").unwrap().to_string()
    }

    pub fn password(&self, email: &str, code: &str, password: &str) -> Answer {
        self.post("/v1/password", json!({ "email": email, "code": code, "password": password, "device": "first" }))
    }

    pub fn sign_up(&self, email: &str) -> Phone<'_> {
        self.phone(self.password(email, &self.code(email), PASSWORD).ok())
    }

    pub fn sign_in(&self, email: &str, device: &str) -> Phone<'_> {
        self.phone(self.post("/v1/signin", json!({ "email": email, "password": PASSWORD, "device": device })).ok())
    }

    pub fn phone(&self, signed_in: Value) -> Phone<'_> {
        let text = |name: &str| signed_in[name].as_str().unwrap().to_string();
        Phone { site: self, token: text("token"), account: text("account"), email: text("email") }
    }

    pub fn open_db(&self) -> Connection {
        let db = Connection::open(self.folder.db()).unwrap();
        db.busy_timeout(Duration::from_secs(5)).unwrap();
        db
    }

    pub fn number(&self, email: &str) -> i64 {
        self.open_db().query_row("SELECT id FROM user WHERE email = ?", [email], |r| r.get(0)).unwrap()
    }

    /// All that is stored about someone, to the last byte.
    pub fn stored(&self, email: &str) -> String {
        let (db, number) = (self.open_db(), self.number(email));
        let mut all = String::new();
        for sql in [
            "SELECT * FROM user WHERE id = ?",
            "SELECT * FROM device WHERE user = ? ORDER BY id",
            "SELECT * FROM record WHERE user = ? ORDER BY kind, id",
        ] {
            let mut q = db.prepare(sql).unwrap();
            let columns = q.column_count();
            let mut rows = q.query([number]).unwrap();
            while let Some(row) = rows.next().unwrap() {
                let cells: Vec<Cell> = (0..columns).map(|i| row.get(i).unwrap()).collect();
                all += &format!("{cells:?}\n");
            }
        }
        all
    }
}

impl Drop for Site {
    fn drop(&mut self) {
        if let Some((stop, thread)) = self.running.take() {
            let _ = stop.send(());
            let _ = thread.join();
        }
    }
}

fn fake_google(claims: Shared<HashMap<String, Value>>, forms: Shared<Vec<String>>) -> axum::Router {
    use axum::http::StatusCode;
    use base64::Engine;
    let token = async move |form: String| {
        forms.lock().unwrap().push(form.clone());
        let code = form.split('&').find_map(|f| f.strip_prefix("code=")).unwrap_or("");
        match claims.lock().unwrap().get(code) {
            Some(claims) => {
                let claims = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(claims.to_string());
                Ok(json!({ "id_token": format!("e30.{claims}.c2ln") }).to_string())
            }
            None => Err(StatusCode::BAD_REQUEST),
        }
    };
    axum::Router::new().route("/token", axum::routing::post(token))
}

/// A signed-in device.
pub struct Phone<'a> {
    pub site: &'a Site,
    pub token: String,
    pub account: String,
    pub email: String,
}

impl Phone<'_> {
    pub fn ask(&self, method: &str, path: &str, body: &str) -> Answer {
        self.site.send(method, path, &[("Authorization", &format!("Bearer {}", self.token))], body)
    }

    pub fn sync(&self, cursor: &str, records: &[Value]) -> Value {
        self.ask("POST", "/v1/sync", &exchange(cursor, records, false)).ok()
    }

    pub fn wait(&self, cursor: &str) -> Answer {
        self.ask("POST", "/v1/sync", &exchange(cursor, &[], true))
    }

    /// The number of this device.
    pub fn id(&self) -> i64 {
        let all = self.ask("GET", "/v1/devices", "").ok();
        all.as_array().unwrap().iter().find(|d| d["this"] == true).unwrap()["id"].as_i64().unwrap()
    }

    /// Sends the head of a request, which the server checks the token of, and keeps the body back.
    pub fn begin(&self, path: &str, body: &str) -> Begun {
        let mut stream = TcpStream::connect(self.site.url.strip_prefix("http://").unwrap()).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let (token, size) = (&self.token, body.len());
        let head = format!(
            "POST {path} HTTP/1.1\r\nHost: test\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\n\
             Content-Length: {size}\r\nExpect: 100-continue\r\nConnection: close\r\n\r\n"
        );
        stream.write_all(head.as_bytes()).unwrap();
        let mut answer = BufReader::new(stream);
        let mut line = String::new();
        answer.read_line(&mut line).unwrap();
        assert!(line.starts_with("HTTP/1.1 100"), "{line}");
        Begun(answer, body.into())
    }
}

pub struct Begun(BufReader<TcpStream>, String);

impl Begun {
    pub fn finish(mut self) -> Answer {
        self.0.get_mut().write_all(self.1.as_bytes()).unwrap();
        let mut text = String::new();
        self.0.read_to_string(&mut text).unwrap();
        let (head, text) = text.trim_start().split_once("\r\n\r\n").unwrap();
        let status = head.split(' ').nth(1).unwrap().parse().unwrap();
        Answer { status, location: String::new(), text: text.into() }
    }
}

pub fn now() -> i64 {
    audo_server::store::now()
}

pub fn exchange(cursor: &str, records: &[Value], wait: bool) -> String {
    json!({ "clock": now(), "cursor": cursor, "records": records, "wait": wait }).to_string()
}

pub fn record(kind: &str, id: &str, changed_at: i64, body: Value) -> Value {
    json!({ "kind": kind, "id": id, "changed_at": changed_at, "body": body })
}

pub fn ids(answer: &Value) -> Vec<&str> {
    answer["records"].as_array().unwrap().iter().map(|r| r["id"].as_str().unwrap()).collect()
}

#[track_caller]
pub fn until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(10), "waited too long for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Puts a copy of a live database elsewhere, while it is being written to.
pub fn copy(from: &Path, to: &Path) {
    Connection::open(from).unwrap().execute("VACUUM INTO ?", [to.to_str().unwrap()]).unwrap();
}
