//! A real sync server on this computer, which keeps the mails it would send.

use audo_core::Server;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

#[allow(dead_code)]
#[path = "../../../server/tests/all/db.rs"]
pub mod db;

pub type Mails = Arc<Mutex<Vec<String>>>;

pub struct Cloud {
    pub server: Server,
    pub mails: Mails,
    #[allow(dead_code)]
    pub runtime: tokio::runtime::Runtime,
}

/// The database for what would be a file in the test's own folder. The end of the path is what differs.
pub fn database(path: &std::path::Path) -> String {
    let name: String =
        path.to_str().unwrap().chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).collect();
    format!("x{}", &name[name.len().saturating_sub(60)..])
}

/// `at` keeps the address when the server is started again.
pub fn cloud(path: &std::path::Path, at: &str, restored: bool) -> Cloud {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let mails = Mails::default();
    let kept = mails.clone();
    let listener = runtime.block_on(tokio::net::TcpListener::bind(at)).unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let name = database(path);
    db::make(&name);
    let store = audo_server::store::Store::open(&db::address(&name), 10 << 20).unwrap();
    if restored {
        store.restored().unwrap();
    }
    let config = audo_server::Config {
        url: url.clone(),
        mail: Box::new(move |_, _, text| {
            kept.lock().unwrap().push(text.into());
            Ok(())
        }),
        google: None,
        ip_header: None,
    };
    let app = audo_server::server(config, store).into_make_service_with_connect_info::<SocketAddr>();
    runtime.spawn(async { axum::serve(listener, app).await });
    Cloud { server: Server::new(&url).unwrap(), mails, runtime }
}
