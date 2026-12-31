//! Settings come from the environment:
//!
//! AUDO_DB            the address of a Postgres database: postgres://name:password@host/database
//! AUDO_LISTEN        default 127.0.0.1:8080
//! AUDO_URL           how people reach it, such as https://sync.example.org
//! AUDO_SMTP          smtps://name:password@host, else codes are written to the log
//! AUDO_MAIL_FROM     the sender's address
//! AUDO_GOOGLE_ID, AUDO_GOOGLE_SECRET    to offer signing in with Google
//! AUDO_IP_HEADER     the header in which a proxy in front gives the visitor's address
//!
//! `audo-server restored` must be run once after putting back a backup.

use audo_server::{Config, Mailer, google::Google, server, store::Store};
use std::env::var;
use std::net::SocketAddr;

type Error = Box<dyn std::error::Error>;

fn main() -> Result<(), Error> {
    let store = Store::open(&var("AUDO_DB").map_err(|_| "AUDO_DB is missing: the address of a Postgres database")?, 50 << 20)?;
    match std::env::args().nth(1).as_deref() {
        None => {}
        Some("restored") => return store.restored().map_err(|_| "that failed".into()),
        Some(other) => return Err(format!("unknown command: {other}").into()),
    }
    tokio::runtime::Runtime::new()?.block_on(serve(store))
}

async fn serve(store: Store) -> Result<(), Error> {
    let listen = var("AUDO_LISTEN").unwrap_or("127.0.0.1:8080".into());
    let config = Config {
        url: var("AUDO_URL").unwrap_or(format!("http://{listen}")).trim_end_matches('/').into(),
        mail: mailer()?,
        google: var("AUDO_GOOGLE_ID").ok().zip(var("AUDO_GOOGLE_SECRET").ok()).map(|(id, secret)| Google::new(id, secret)),
        ip_header: var("AUDO_IP_HEADER").ok().map(|h| h.parse()).transpose()?,
    };
    let listener = tokio::net::TcpListener::bind(&listen).await?;
    eprintln!("listening on {listen}");
    let app = server(config, store).into_make_service_with_connect_info::<SocketAddr>();
    let mut stop = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    // Requests that wait for news would hold up a restart, so they are cut off. Devices ask again.
    tokio::select! {
        done = axum::serve(listener, app) => done?,
        _ = stop.recv() => {}
        _ = tokio::signal::ctrl_c() => {}
    }
    Ok(())
}

fn mailer() -> Result<Mailer, Error> {
    use lettre::{Message, SmtpTransport, Transport};
    let Ok(url) = var("AUDO_SMTP") else {
        return Ok(Box::new(|to, subject, text| {
            eprintln!("no mail is set up, so here it is\nTo: {to}\nSubject: {subject}\n\n{text}");
            Ok(())
        }));
    };
    let smtp = SmtpTransport::from_url(&url)?.build();
    let from: lettre::message::Mailbox = var("AUDO_MAIL_FROM").map_err(|_| "AUDO_MAIL_FROM is missing")?.parse()?;
    Ok(Box::new(move |to, subject, text| {
        let mail = Message::builder().from(from.clone()).to(to.parse()?).subject(subject).body(text.to_string())?;
        smtp.send(&mail)?;
        Ok(())
    }))
}
