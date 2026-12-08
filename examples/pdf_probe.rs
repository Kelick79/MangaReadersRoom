//! `cargo run --release --example pdf_probe -- file.pdf...`
//! Prints how each page of a PDF would be shown (passed through or rendered), whether
//! the book counts as text, and how long opening and decoding take.

use std::time::Instant;

use manga_readers_room::decode::{decode_with_mips, mips_of_pixels};
use manga_readers_room::pdf::{self, PdfSource, Plan};
use manga_readers_room::source::PageSource;

fn main() {
    env_logger::init();
    for arg in std::env::args().skip(1) {
        let path = std::path::Path::new(&arg);
        let t = Instant::now();
        let text = pdf::is_text_book(path);
        let classify = t.elapsed();
        let t = Instant::now();
        let src = match PdfSource::open(path) {
            Ok(s) => s,
            Err(e) => {
                println!("{arg}: ERROR {e}");
                continue;
            }
        };
        println!(
            "{arg}: {} pages, text book: {text} ({classify:.1?}), rtl: {:?}, open {:.1?}",
            src.len(),
            src.prefers_rtl(),
            t.elapsed()
        );
        for i in 0..src.len() {
            let f = src.facts(i).clone();
            let t = Instant::now();
            // the same route the reader's decoder takes
            let r = match src.read_pixels(i) {
                Some(p) => p
                    .map_err(|e| e.to_string())
                    .and_then(|p| mips_of_pixels(p, 8192)),
                None => src
                    .read(i)
                    .map_err(|e| e.to_string())
                    .and_then(|b| decode_with_mips(&b, 8192)),
            };
            let plan = match f.plan {
                Plan::Jpeg { .. } => "jpeg".to_string(),
                Plan::Bitmap { bits, channels, .. } => format!("bitmap {channels}x{bits}bit"),
                Plan::Render => "render".to_string(),
            };
            match r {
                Ok((size, _)) => println!(
                    "  p{:>3} {plan:<16} full={} text={} {}x{} {:.1?}",
                    i + 1,
                    f.full_page_image,
                    f.visible_text,
                    size.0,
                    size.1,
                    t.elapsed()
                ),
                Err(e) => println!("  p{:>3} {plan:<16} ERROR {e}", i + 1),
            }
        }
    }
}
