//! Databases for tests, on the throwaway Postgres that server/test-db.sh starts.

use postgres::{Client, NoTls};

pub fn address(name: &str) -> String {
    let server =
        std::env::var("AUDO_TEST_DB").expect("a Postgres to test with. Run it like this: sh server/test-db.sh cargo test");
    format!("{server} dbname={name}")
}

pub fn open(name: &str) -> Client {
    Client::connect(&address(name), NoTls).unwrap()
}

/// An empty one, unless it is there already.
pub fn make(name: &str) {
    let mut db = open("postgres");
    if db.query_opt("SELECT 1 FROM pg_database WHERE datname = $1", &[&name]).unwrap().is_none() {
        db.batch_execute(&format!("CREATE DATABASE {name}")).unwrap();
    }
}

/// Puts a copy of a live database elsewhere, while it is being written to.
pub fn copy(from: &str, to: &str) {
    make(to);
    let run = "set -e; pg_dump \"$1\" >\"$0\"; psql -qX -v ON_ERROR_STOP=1 -f \"$0\" \"$2\" >/dev/null; rm \"$0\"";
    let file = std::env::temp_dir().join(format!("{to}.sql"));
    let done = std::process::Command::new("sh").args(["-c", run]).arg(file).args([address(from), address(to)]).status();
    assert!(done.unwrap().success());
}
