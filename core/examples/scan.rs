//! Lists the books in a folder without changing anything: cargo run --release --example scan -- FOLDER [--json]

use audo_core::{Library, Result, cover, search};
use std::time::Instant;

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let folder = args.first().ok_or("usage: scan FOLDER [--json]")?;
    let mut library = Library::in_memory()?;
    library.add_folder(folder.as_ref())?;
    let start = Instant::now();
    let scan = library.rescan()?;
    let took = start.elapsed();
    if args.iter().any(|a| a == "--json") {
        let books = library.entries()?.iter().map(|e| library.book(&e.audio_id)).collect::<Result<Vec<_>>>()?;
        println!("{}", serde_json::to_string(&books)?);
        return Ok(());
    }
    for e in library.entries()? {
        let b = library.book(&e.audio_id)?;
        println!(
            "{}\n    by {} · read by {} · {}",
            b.title,
            b.author.as_deref().unwrap_or("?"),
            b.narrator.as_deref().unwrap_or("?"),
            hms(b.duration_ms)
        );
        let art = cover(&b).map_or("none".into(), |c| format!("{} KB", c.len() / 1024));
        println!("    {} file(s) · {} chapters · cover {art}", b.files.len(), b.chapters.len());
        for c in b.chapters.iter().take(3) {
            println!("      {} {}", hms(c.start_ms), c.title);
        }
    }
    for (path, why) in &scan.unreadable {
        println!("UNREADABLE {}: {why}", path.display());
    }
    for (a, b) in library.questions()? {
        println!("SAME BOOK? {} ({}) / {} ({})", a.title, hms(a.duration_ms), b.title, hms(b.duration_ms));
    }
    println!("\n{} books from {} files in {took:.2?}", scan.books, scan.files_read);
    let start = Instant::now();
    library.rescan()?;
    println!("rescan with nothing changed: {:.2?}", start.elapsed());
    let start = Instant::now();
    let entries = library.entries()?;
    println!("list all books: {:.2?}", start.elapsed());
    let start = Instant::now();
    println!("search for 'th 1': {} found in {:.2?}", search(&entries, "th 1").len(), start.elapsed());
    Ok(())
}

fn hms(ms: u64) -> String {
    let s = ms / 1000;
    format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}
