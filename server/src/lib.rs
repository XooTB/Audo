//! The sync server. It stores small records per person and hands them to that person's devices.
//! It never looks inside them.

pub mod google;
pub mod limits;
pub mod store;

use argon2::Argon2;
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use axum::RequestExt;
use axum::body::HttpBody;
use axum::extract::{ConnectInfo, DefaultBodyLimit, FromRequest, FromRequestParts, Path, Request, State};
use axum::http::{HeaderName, HeaderValue, StatusCode, header, request::Parts};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use limits::{Limits, neighbourhood};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::future::poll_fn;
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::sync::{Arc, LazyLock};
use std::time::Duration;
use store::{Device, Record, SignedIn, Store, Synced, User, now};
use tokio::sync::Semaphore;

/// Address, subject, text.
pub type Mailer = Box<dyn Fn(&str, &str, &str) -> Result<(), Box<dyn std::error::Error>> + Send + Sync>;

pub struct Config {
    /// How this server is reached from outside, without a slash at the end.
    pub url: String,
    pub mail: Mailer,
    pub google: Option<google::Google>,
    /// Where a proxy in front puts the visitor's address. Only name one that the proxy always sets.
    pub ip_header: Option<HeaderName>,
}

pub struct Server {
    config: Config,
    store: Store,
    limits: Limits,
    /// Checking a password takes 19 MB, so only a few at once. The work goes on when the visitor
    /// hangs up, so it holds the permit itself.
    hashing: Arc<Semaphore>,
}

/// A refusal: what the app is told. Nothing in it says anything about another person.
#[derive(Debug)]
pub struct No(StatusCode, &'static str);

impl No {
    pub const BAD_REQUEST: No = No(StatusCode::BAD_REQUEST, "bad-request");
    pub const BAD_RECORD: No = No(StatusCode::BAD_REQUEST, "bad-record");
    pub const BAD_EMAIL: No = No(StatusCode::BAD_REQUEST, "bad-email");
    pub const BAD_PASSWORD: No = No(StatusCode::BAD_REQUEST, "bad-password");
    pub const WRONG: No = No(StatusCode::FORBIDDEN, "wrong-password");
    pub const WRONG_CODE: No = No(StatusCode::FORBIDDEN, "wrong-code");
    pub const GOOGLE: No = No(StatusCode::BAD_GATEWAY, "google");
    pub const SIGNED_OUT: No = No(StatusCode::UNAUTHORIZED, "signed-out");
    pub const NOT_FOUND: No = No(StatusCode::NOT_FOUND, "not-found");
    pub const TOO_OFTEN: No = No(StatusCode::TOO_MANY_REQUESTS, "too-often");
    pub const FULL: No = No(StatusCode::INSUFFICIENT_STORAGE, "full");
    pub const BROKEN: No = No(StatusCode::INTERNAL_SERVER_ERROR, "broken");
}

impl IntoResponse for No {
    fn into_response(self) -> Response {
        (self.0, axum::Json(json!({ "error": self.1 }))).into_response()
    }
}

impl From<postgres::Error> for No {
    fn from(e: postgres::Error) -> No {
        // Postgres takes any text but the one with a zero in it, and no app of ours sends that.
        if e.code() == Some(&postgres::error::SqlState::CHARACTER_NOT_IN_REPERTOIRE) {
            return No::BAD_REQUEST;
        }
        eprintln!("database: {e}");
        No::BROKEN
    }
}

impl From<r2d2::Error> for No {
    fn from(e: r2d2::Error) -> No {
        eprintln!("database: {e}");
        No::BROKEN
    }
}

/// JSON in and out, with refusals in our own form.
pub struct Json<T>(pub T);

impl<S: Send + Sync, T: serde::de::DeserializeOwned> FromRequest<S> for Json<T> {
    type Rejection = No;
    async fn from_request(request: Request, state: &S) -> Result<Self, No> {
        axum::Json::from_request(request, state).await.map(|j| Json(j.0)).map_err(|_| No::BAD_REQUEST)
    }
}

impl<T: Serialize> IntoResponse for Json<T> {
    fn into_response(self) -> Response {
        axum::Json(self.0).into_response()
    }
}

/// The token of the request, checked.
struct Token(User, String);

impl FromRequestParts<Arc<Server>> for Token {
    type Rejection = No;
    async fn from_request_parts(parts: &mut Parts, server: &Arc<Server>) -> Result<Self, No> {
        let header = parts.headers.get(header::AUTHORIZATION).and_then(|h| h.to_str().ok());
        let token = header.and_then(|h| h.strip_prefix("Bearer ")).ok_or(No::SIGNED_OUT)?.to_string();
        let server = server.clone();
        blocking(move || {
            let user = server.store.who(&token)?;
            // One device can use up only half of what a person's devices have together.
            let often = !server.limits.allow(format!("device {}", user.device()), 120.0, 0.5)
                || !server.limits.allow(format!("user {}", user.number()), 240.0, 0.25);
            if often { Err(No::TOO_OFTEN) } else { Ok(Token(user, token)) }
        })
        .await
    }
}

/// Where the request comes from, for limits.
struct Visitor(String);

impl FromRequestParts<Arc<Server>> for Visitor {
    type Rejection = No;
    async fn from_request_parts(parts: &mut Parts, server: &Arc<Server>) -> Result<Self, No> {
        let ip = match &server.config.ip_header {
            // The last one, as some proxies put theirs after what the visitor sent.
            Some(name) => {
                let given = parts.headers.get_all(name).iter().next_back();
                given.and_then(|h| h.to_str().ok()).and_then(|h| h.trim().parse::<IpAddr>().ok())
            }
            None => parts.extensions.get::<ConnectInfo<SocketAddr>>().map(|c| c.0.ip()),
        };
        Ok(Visitor(ip.map_or("unknown".into(), neighbourhood)))
    }
}

/// Runs something that uses the disk or the processor for a while.
async fn blocking<T: Send + 'static>(work: impl FnOnce() -> Result<T, No> + Send + 'static) -> Result<T, No> {
    tokio::task::spawn_blocking(work).await.unwrap_or(Err(No::BROKEN))
}

pub fn server(config: Config, store: Store) -> axum::Router {
    // Else the memory that checking a password took is kept for next time, once for every thread that did it.
    #[cfg(target_env = "gnu")]
    // SAFETY: it only changes a number that the allocator reads.
    unsafe {
        libc::mallopt(libc::M_MMAP_THRESHOLD, 1 << 20);
    }
    let server = Arc::new(Server { config, store, limits: Limits::default(), hashing: Arc::new(Semaphore::new(3)) });
    axum::Router::new()
        .route("/v1/info", get(info))
        .route("/v1/code", post(send_code))
        .route("/v1/password", post(set_password))
        .route("/v1/signin", post(sign_in))
        .route("/google/start", get(google::start))
        .route("/google/callback", get(google::callback))
        .route("/v1/google", post(google::finish))
        .route("/v1/signout", post(sign_out))
        .route("/v1/devices", get(devices))
        .route("/v1/devices/{id}", delete(remove_device))
        .route("/v1/export", get(export))
        .route("/v1/account", delete(delete_account))
        .route("/v1/sync", post(sync).layer(DefaultBodyLimit::max(4 << 20)))
        .layer(DefaultBodyLimit::max(16 << 10))
        .layer(axum::middleware::map_response(protect))
        .with_state(server)
}

async fn info(State(server): State<Arc<Server>>) -> Json<serde_json::Value> {
    Json(json!({ "audo": 1, "google": server.config.google.is_some(), "time": now() }))
}

/// Trimmed and in lower case, or nothing if it can't be an address.
pub fn email(text: &str) -> Option<String> {
    let text = text.trim().to_lowercase();
    let (name, domain) = text.rsplit_once('@')?;
    let ok = !name.is_empty() && domain.contains('.') && !domain.starts_with('.') && !domain.ends_with('.');
    let plain = !text.chars().any(|c| c.is_whitespace() || c.is_control() || "<>,;:\"\\()[]".contains(c));
    (ok && plain && text.len() <= 254 && !name.contains('@')).then_some(text)
}

#[derive(Deserialize)]
struct Address {
    email: String,
}

/// Mails a code. Signing up and a forgotten password are the same thing: showing that the address
/// is yours, then choosing a password. The answer is the same whether there is an account or not.
async fn send_code(State(server): State<Arc<Server>>, visitor: Visitor, Json(q): Json<Address>) -> Result<Json<()>, No> {
    let email = email(&q.email).ok_or(No::BAD_EMAIL)?;
    if !server.limits.allow(format!("code from {}", visitor.0), 10.0, 120.0)
        || !server.limits.allow(format!("code to {email}"), 4.0, 900.0)
    {
        return Err(No::TOO_OFTEN);
    }
    let mut bytes = [0; 8];
    getrandom::fill(&mut bytes).map_err(|_| No::BROKEN)?;
    let code = format!("{:08}", u64::from_le_bytes(bytes) % 100_000_000);
    let text = format!(
        "Your code is {} {}\n\nType it into the app to choose a password. It works for 15 minutes.\n\n\
         If you didn't ask for this, do nothing. Nobody can get in without the code, so don't pass it on.\n",
        &code[..4],
        &code[4..],
    );
    let (store, to) = (server.clone(), email.clone());
    blocking(move || store.store.give_ticket("code", &to, &store::hash(&format!("{to} {code}")), 15)).await?;
    // Sent afterwards, so the time it takes says nothing either.
    tokio::task::spawn_blocking(move || {
        if let Err(e) = (server.config.mail)(&email, "Your sign-in code", &text) {
            eprintln!("mail: {e}");
        }
    });
    Ok(Json(()))
}

#[derive(Deserialize)]
struct NewPassword {
    email: String,
    code: String,
    password: String,
    device: String,
}

async fn set_password(
    State(server): State<Arc<Server>>,
    visitor: Visitor,
    Json(q): Json<NewPassword>,
) -> Result<Json<SignedIn>, No> {
    let email = email(&q.email).ok_or(No::BAD_EMAIL)?;
    if !(8..=200).contains(&q.password.chars().count()) {
        return Err(No::BAD_PASSWORD);
    }
    if !server.limits.allow(format!("password from {}", visitor.0), 20.0, 10.0) {
        return Err(No::TOO_OFTEN);
    }
    let code: String = q.code.chars().filter(|c| !c.is_whitespace() && *c != '-').collect();
    let turn = server.hashing.clone().acquire_owned().await.map_err(|_| No::BROKEN)?;
    blocking(move || {
        let _turn = turn;
        if !server.store.use_code(&email, &code)? {
            return Err(No::WRONG_CODE);
        }
        server.store.set_password(&email, &hash_password(&q.password)?)?;
        server.store.add_device(&email, &q.device, None).map(Json)
    })
    .await
}

fn hash_password(password: &str) -> Result<String, No> {
    let mut salt = [0; 16];
    getrandom::fill(&mut salt).map_err(|_| No::BROKEN)?;
    let salt = SaltString::encode_b64(&salt).map_err(|_| No::BROKEN)?;
    Ok(Argon2::default().hash_password(password.as_bytes(), &salt).map_err(|_| No::BROKEN)?.to_string())
}

#[derive(Deserialize)]
struct SignIn {
    email: String,
    password: String,
    device: String,
}

async fn sign_in(State(server): State<Arc<Server>>, visitor: Visitor, Json(q): Json<SignIn>) -> Result<Json<SignedIn>, No> {
    /// Checked when there is no account, so that takes as long as a wrong password.
    static NOBODY: LazyLock<String> = LazyLock::new(|| hash_password("nobody").expect("this always works"));
    let email = email(&q.email).ok_or(No::BAD_EMAIL)?;
    if !server.limits.allow(format!("password from {}", visitor.0), 20.0, 10.0)
        || !server.limits.allow(format!("password for {email}"), 10.0, 60.0)
        || q.password.len() > 800
    {
        return Err(No::TOO_OFTEN);
    }
    let turn = server.hashing.clone().acquire_owned().await.map_err(|_| No::BROKEN)?;
    blocking(move || {
        let _turn = turn;
        let known = server.store.password_of(&email)?;
        let hash = PasswordHash::new(known.as_deref().unwrap_or(&NOBODY)).map_err(|_| No::BROKEN)?;
        let right = Argon2::default().verify_password(q.password.as_bytes(), &hash).is_ok();
        if !right || known.is_none() {
            return Err(No::WRONG);
        }
        server.store.add_device(&email, &q.device, known.as_deref()).map(Json)
    })
    .await
}

async fn sign_out(State(server): State<Arc<Server>>, Token(user, _): Token) -> Result<Json<()>, No> {
    blocking(move || server.store.sign_out(&user).map(Json)).await
}

async fn devices(State(server): State<Arc<Server>>, Token(user, _): Token) -> Result<Json<Vec<Device>>, No> {
    blocking(move || server.store.devices(&user).map(Json)).await
}

async fn remove_device(State(server): State<Arc<Server>>, Token(user, _): Token, Path(id): Path<i64>) -> Result<Json<()>, No> {
    blocking(move || server.store.remove_device(&user, id).map(Json)).await
}

async fn export(State(server): State<Arc<Server>>, Token(user, _): Token) -> Result<impl IntoResponse, No> {
    // It can be as big as the account, and stays in memory until it is sent.
    if !server.limits.allow(format!("export {}", user.number()), 3.0, 600.0) {
        return Err(No::TOO_OFTEN);
    }
    let json = blocking(move || server.store.export(&user)).await?;
    Ok(([(header::CONTENT_TYPE, "application/json")], json))
}

async fn delete_account(State(server): State<Arc<Server>>, Token(user, _): Token) -> Result<Json<()>, No> {
    blocking(move || server.store.delete_account(&user).map(Json)).await
}

#[derive(Deserialize)]
struct Exchange {
    /// What the device thinks the time is.
    clock: i64,
    /// From the last answer, empty at first.
    cursor: String,
    records: Vec<Record>,
    /// Keep the request open until there is something new.
    #[serde(default)]
    wait: bool,
}

/// How wrong a device's clock may be before its changes are refused, so it can put their times right first.
const CLOCK_MS: u64 = 10_000;
const WAIT: Duration = Duration::from_secs(50);

async fn sync(State(server): State<Arc<Server>>, token: Result<Token, No>, request: Request) -> Result<Response, No> {
    // The device said what time it was before sending the rest, which can take a while.
    let arrived = now();
    let Token(user, token) = match token {
        Ok(token) => token,
        Err(no) => {
            // A device only listens when it has sent everything. Hanging up before that looks like being offline.
            let mut rest = request.with_limited_body().into_body();
            while let Some(Ok(_)) = poll_fn(|cx| Pin::new(&mut rest).poll_frame(cx)).await {}
            return Err(no);
        }
    };
    let Json(q) = Json::<Exchange>::from_request(request, &server).await?;
    if arrived.abs_diff(q.clock) > CLOCK_MS {
        return Ok((StatusCode::CONFLICT, axum::Json(json!({ "error": "clock", "time": now() }))).into_response());
    }
    let mut changes = server.store.changed.subscribe();
    let number = user.number();
    let run = async |user: User, cursor: String, records: Vec<Record>| -> Result<Synced, No> {
        let server = server.clone();
        blocking(move || server.store.sync(&user, &cursor, &records)).await
    };
    let mut answer = run(user, q.cursor, q.records).await?;
    if q.wait && answer.records.is_empty() && !answer.resend {
        let changed = async {
            // Falling behind means something was missed, so look.
            while changes.recv().await.is_ok_and(|n| n != number) {}
        };
        if tokio::time::timeout(WAIT, changed).await.is_ok() {
            // It may have been signed out in the meantime.
            let (store, token) = (server.clone(), token);
            let user = blocking(move || store.store.who(&token)).await?;
            answer = run(user, answer.cursor, vec![]).await?;
        }
    }
    Ok(Json(answer).into_response())
}

/// Nothing here is for browsers to keep, frame or run.
async fn protect(mut response: Response) -> Response {
    for (name, value) in [
        (header::CACHE_CONTROL, "no-store"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::REFERRER_POLICY, "no-referrer"),
        (header::CONTENT_SECURITY_POLICY, "default-src 'none'; frame-ancestors 'none'"),
    ] {
        response.headers_mut().insert(name, HeaderValue::from_static(value));
    }
    response
}

#[test]
fn addresses() {
    assert_eq!(email(" Ann@Example.org ").as_deref(), Some("ann@example.org"));
    for bad in [
        "",
        "ann",
        "@example.org",
        "ann@",
        "ann@example",
        "a@b@example.org",
        "ann@example.org\nBcc: x@y.z",
        "Ann <a@example.org>",
    ] {
        assert_eq!(email(bad), None, "{bad}");
    }
}
