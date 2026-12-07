//! `cargo run --release --example library_bench -- <folder>`
//! Times the library work that touches every book in a folder: scanning (with the PDF
//! text-layer check), classifying each file, opening each book and making its cover.

use std::time::Instant;

use manga_readers_room::library;
use manga_readers_room::source;

fn main() {
    let dir = std::path::PathBuf::from(std::env::args().nth(1).expect("folder"));
    let t = Instant::now();
    let found = library::scan(&dir, 6);
    println!("scan: {} books in {:.2?}", found.len(), t.elapsed());

    let t = Instant::now();
    let files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .collect();
    let n = files
        .iter()
        .filter(|p| library::classify(p).is_some())
        .count();
    println!("classify each file: {n} in {:.2?}", t.elapsed());

    let t = Instant::now();
    for (p, _, _) in &found {
        let _ = source::open(p);
    }
    println!("open each book: {:.2?}", t.elapsed());

    let t = Instant::now();
    let mut slowest = (std::time::Duration::ZERO, String::new());
    for (p, _, _) in found.iter().take(10) {
        let t1 = Instant::now();
        let _ = library::make_thumbnail(p, 360);
        if t1.elapsed() > slowest.0 {
            slowest = (t1.elapsed(), p.display().to_string());
        }
    }
    println!(
        "cover for 10 books: {:.2?} (slowest {:.2?})",
        t.elapsed(),
        slowest.0
    );
}
