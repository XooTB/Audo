//! A real sync server on this computer, which keeps the mails it would send.

use audo_core::Server;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

pub type Mails = Arc<Mutex<Vec<String>>>;

pub struct Cloud {
    pub server: Server,
    pub mails: Mails,
    #[allow(dead_code)]
    pub runtime: tokio::runtime::Runtime,
}

/// `at` keeps the address when the server is started again.
pub fn cloud(db: &std::path::Path, at: &str, restored: bool) -> Cloud {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let mails = Mails::default();
    let kept = mails.clone();
    let listener = runtime.block_on(tokio::net::TcpListener::bind(at)).unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let store = audo_server::store::Store::open(db, 10 << 20).unwrap();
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
