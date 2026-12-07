//! UI-thread work when one PDF is dropped from a folder of PDFs, old way vs new way.
//! `cargo run --release --example drop_bench -- <folder> old|new` (drop the OS cache first)
use manga_readers_room::{library, pdf, source::PageSource};
use std::time::Instant;
fn main() {
    let dir = std::path::PathBuf::from(std::env::args().nth(1).unwrap());
    let old = std::env::args().nth(2).as_deref() == Some("old");
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .collect();
    files.sort();
    let t = Instant::now();
    let src = pdf::PdfSource::open(&files[0]).unwrap();
    if old {
        let _ = src.is_text_book();
    }
    let opened = t.elapsed();
    let mut books = 0;
    for p in &files {
        let k = if old {
            Some(library::pdf_kind(p))
        } else {
            library::classify(p)
        };
        books += k.is_some() as usize;
    }
    println!(
        "{}: open {:.1?}, folder check {:.1?} ({books} books), total {:.1?}",
        if old { "old" } else { "new" },
        opened,
        t.elapsed() - opened,
        t.elapsed()
    );
}
