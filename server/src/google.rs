//! Signing in with Google, the way native apps should: the app opens the system browser and
//! listens on this computer (or for its own address on Android) for a one-time code. The code is
//! worthless without the secret the app started with, and a link sent to someone else brings
//! the code to that person's own computer, never to the sender.

use crate::store::{hash, random};
use crate::{Json, No, Server, Visitor, blocking};
use axum::extract::{Query, State};
use axum::response::Redirect;
use base64::Engine;
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

pub struct Google {
    pub client_id: String,
    pub client_secret: String,
    pub sign_in_url: String,
    pub token_url: String,
}

impl Google {
    pub fn new(client_id: String, client_secret: String) -> Google {
        Google {
            client_id,
            client_secret,
            sign_in_url: "https://accounts.google.com/o/oauth2/v2/auth".into(),
            token_url: "https://oauth2.googleapis.com/token".into(),
        }
    }
}

#[derive(Deserialize)]
pub struct Start {
    /// The hash of the app's secret.
    challenge: String,
    /// Where the app listens.
    back: String,
}

/// Only to the app itself, never to a web address.
fn allowed(back: &str) -> bool {
    let port = back.strip_prefix("http://127.0.0.1:").and_then(|b| b.strip_suffix('/'));
    back == "audo:signin" || port.is_some_and(|p| p.parse::<u16>().is_ok())
}

fn escape(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

pub(crate) async fn start(State(server): State<Arc<Server>>, visitor: Visitor, Query(q): Query<Start>) -> Result<Redirect, No> {
    let google = server.config.google.as_ref().ok_or(No::NOT_FOUND)?;
    if !allowed(&q.back) || q.challenge.len() != 64 {
        return Err(No::BAD_REQUEST);
    }
    // Each one is kept for ten minutes.
    if !server.limits.allow(format!("google from {}", visitor.0), 20.0, 10.0) {
        return Err(No::TOO_OFTEN);
    }
    let state = random();
    let url = format!(
        "{}?client_id={}&redirect_uri={}&response_type=code&scope=openid%20email&prompt=select_account&state={state}",
        google.sign_in_url,
        escape(&google.client_id),
        escape(&format!("{}/google/callback", server.config.url)),
    );
    let data = json!([q.challenge, q.back]).to_string();
    blocking(move || server.store.give_ticket("google-state", &hash(&state), &data, 10)).await?;
    Ok(Redirect::to(&url))
}

#[derive(Deserialize)]
pub struct Callback {
    state: String,
    code: Option<String>,
}

pub async fn callback(State(server): State<Arc<Server>>, Query(q): Query<Callback>) -> Result<Redirect, No> {
    blocking(move || {
        let started = server.store.take_ticket("google-state", &hash(&q.state))?.ok_or(No::BAD_REQUEST)?;
        let (challenge, back): (String, String) = serde_json::from_str(&started).map_err(|_| No::BAD_REQUEST)?;
        // Without a code the person said no.
        let Some(code) = q.code else { return Ok(Redirect::to(&format!("{back}?error=cancelled"))) };
        let (sub, email) = ask_google(&server, &code).map_err(|e| {
            eprintln!("google: {e}");
            No::GOOGLE
        })?;
        let email = server.store.google(&sub, &email)?;
        let code = random();
        server.store.give_ticket("google-code", &hash(&code), &json!([challenge, email]).to_string(), 5)?;
        Ok(Redirect::to(&format!("{back}?code={code}")))
    })
    .await
}

fn ask_google(server: &Server, code: &str) -> Result<(String, String), Box<dyn std::error::Error>> {
    let google = server.config.google.as_ref().ok_or("not set up")?;
    let redirect = format!("{}/google/callback", server.config.url);
    let form = [
        ("code", code),
        ("client_id", &google.client_id),
        ("client_secret", &google.client_secret),
        ("redirect_uri", &redirect),
        ("grant_type", "authorization_code"),
    ];
    let agent: ureq::Agent =
        ureq::Agent::config_builder().timeout_global(Some(std::time::Duration::from_secs(15))).build().into();
    let answer: Value = agent.post(&google.token_url).send_form(form)?.body_mut().read_json()?;
    // It comes straight from Google over HTTPS, which vouches for it, so the signature needn't be checked.
    let token = answer["id_token"].as_str().ok_or("no id_token")?;
    let claims = token.split('.').nth(1).ok_or("not a token")?;
    let claims: Value = serde_json::from_slice(&base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(claims)?)?;
    if claims["aud"] != google.client_id.as_str() || claims["exp"].as_i64().unwrap_or(0) * 1000 < crate::store::now() {
        return Err("a token for someone else, or an old one".into());
    }
    if claims["email_verified"] != true {
        return Err("Google hasn't verified this address".into());
    }
    let sub = claims["sub"].as_str().filter(|s| !s.is_empty()).ok_or("no account id")?;
    let email = crate::email(claims["email"].as_str().unwrap_or("")).ok_or("no address")?;
    Ok((sub.into(), email))
}

#[derive(Deserialize)]
pub struct Finish {
    code: String,
    secret: String,
    device: String,
}

pub async fn finish(State(server): State<Arc<Server>>, Json(q): Json<Finish>) -> Result<Json<crate::store::SignedIn>, No> {
    blocking(move || {
        let ticket = server.store.take_ticket("google-code", &hash(&q.code))?.ok_or(No::WRONG_CODE)?;
        let (challenge, email): (String, String) = serde_json::from_str(&ticket).map_err(|_| No::WRONG_CODE)?;
        if hash(&q.secret) != challenge {
            return Err(No::WRONG_CODE);
        }
        server.store.add_device(&email, &q.device, None).map(Json)
    })
    .await
}

#[test]
fn only_back_to_the_app() {
    for good in ["http://127.0.0.1:4711/", "audo:signin"] {
        assert!(allowed(good), "{good}");
    }
    for bad in [
        "https://evil.example/",
        "http://127.0.0.1:80@evil.example/",
        "http://127.0.0.1.evil.example:1/",
        "http://127.0.0.1:/",
        "audo:signin2",
    ] {
        assert!(!allowed(bad), "{bad}");
    }
}
