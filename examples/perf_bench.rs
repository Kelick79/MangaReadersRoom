//! `cargo run --release --example perf_bench -- decode <book> [pages]`
//! `cargo run --release --example perf_bench -- store <paths.tsv>`
//! `cargo run --release --example perf_bench -- covers <library folder>`
//! `cargo run --release --example perf_bench -- text <novel.txt>`
//! Times the hot paths without a window: page decode (split into stages) and the
//! library store at the size of a real collection.

use std::time::{Duration, Instant};

use manga_readers_room::{decode, source};

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(|s| s.as_str()) {
        Some("decode") => decode_bench(&args[2], args.get(3).and_then(|s| s.parse().ok())),
        Some("store") => store_bench(&args[2]),
        // a library.json holding every book of a path list, for timing the library screen
        Some("mkstore") => {
            let store = store_from(&args[2]);
            std::fs::write(&args[3], serde_json::to_vec(&store).unwrap()).unwrap();
        }
        Some("text") => {
            let bytes = std::fs::read(&args[2]).unwrap();
            let t = Instant::now();
            let n = 5;
            for _ in 0..n {
                let doc = manga_readers_room::text::TextDoc::from_bytes(&bytes);
                std::hint::black_box(doc);
            }
            let doc = manga_readers_room::text::TextDoc::from_bytes(&bytes);
            println!(
                "novel: {} KB, {} paragraphs, {} chapters, {}: read into pages in {:.1} ms",
                bytes.len() / 1024,
                doc.paras.len(),
                doc.chapters.len(),
                doc.encoding,
                ms(t.elapsed()) / n as f64
            );
        }
        Some("covers") => covers_bench(&args[2]),
        // a library.json whose only library folder is <root>, for timing the app itself
        Some("mklib") => {
            let mut store = manga_readers_room::settings::Store::default();
            store.roots = vec![args[2].clone().into()];
            store.high_quality = true;
            std::fs::write(&args[3], serde_json::to_vec(&store).unwrap()).unwrap();
        }
        _ => eprintln!("usage: perf_bench decode <book> [pages] | store <paths.tsv>"),
    }
}

fn decode_bench(book: &str, pages: Option<usize>) {
    let t = Instant::now();
    let (src, _) = source::open(std::path::Path::new(book)).expect("open");
    println!("open: {:.2} ms, {} pages", ms(t.elapsed()), src.len());
    let n = pages.unwrap_or(24).min(src.len());
    let (mut read, mut total, mut bytes, mut out) = (Duration::ZERO, Duration::ZERO, 0, 0);
    let mut worst = Duration::ZERO;
    for i in 0..n {
        let t = Instant::now();
        let b = src.read(i).unwrap();
        read += t.elapsed();
        bytes += b.len();
        let t = Instant::now();
        let (_, levels) = decode::decode_with_mips(&b, 16384).unwrap();
        let d = t.elapsed();
        total += d;
        worst = worst.max(d);
        out += levels.iter().map(|l| l.pixels.len()).sum::<usize>();
    }
    let k = n as f64;
    println!(
        "per page: read {:.2} ms, decode+mips {:.2} ms (worst {:.2}), {:.0} KB in, {:.1} MB out",
        ms(read) / k,
        ms(total) / k,
        ms(worst),
        bytes as f64 / k / 1024.0,
        out as f64 / k / 1048576.0
    );
}

fn store_from(tsv: &str) -> manga_readers_room::settings::Store {
    use manga_readers_room::library::{Entry, Kind};
    use manga_readers_room::settings::{BookState, Store};
    let text = std::fs::read_to_string(tsv).unwrap();
    let mut store = Store::default();
    for line in text.lines() {
        let Some(("file", p)) = line.split_once('\t') else {
            continue;
        };
        let path = std::path::PathBuf::from(p);
        let kind = match path.extension().and_then(|e| e.to_str()).unwrap_or("") {
            "zip" | "cbz" | "pdf" | "ZIP" | "PDF" => Kind::Comic,
            "txt" | "TXT" => Kind::Novel,
            _ => continue,
        };
        store.entries.push(Entry::new(&path, kind, 1_700_000_000));
    }
    for (i, e) in store.entries.iter().enumerate() {
        if i % 3 == 0 {
            store.books.insert(
                Store::key(&e.path),
                BookState {
                    page: i % 180,
                    page_count: 200,
                    last_opened: 1_700_000_000 + i as u64,
                    ..Default::default()
                },
            );
        }
    }
    store.regroup();
    store
}

/// Builds a library from a list of real paths ("file|dir \t path" lines) and times what
/// the app does with it on start, on every save and when the shelf is rebuilt.
fn store_bench(tsv: &str) {
    use manga_readers_room::settings::Store;
    use manga_readers_room::shelf;
    let mut store = store_from(tsv);
    println!("{} books", store.entries.len());
    let time = |name: &str, f: &mut dyn FnMut()| {
        let t = Instant::now();
        let n = 10;
        for _ in 0..n {
            f();
        }
        println!("{name}: {:.2} ms", ms(t.elapsed()) / n as f64);
    };
    let mut bytes = Vec::new();
    time("save: serialise (UI thread)", &mut || {
        bytes = serde_json::to_vec(&store).unwrap()
    });
    println!("library.json: {} KB", bytes.len() / 1024);
    time("start: parse", &mut || {
        let _: Store = serde_json::from_slice(&bytes).unwrap();
    });
    time("start: re-read names", &mut || {
        manga_readers_room::settings::refresh_names(&mut store.entries)
    });
    time("start: regroup", &mut || store.regroup());
    let mut idx = shelf::Index::build(&store);
    time("shelf: index", &mut || idx = shelf::Index::build(&store));
    let q = shelf::Query::default();
    time("shelf: page (all books)", &mut || {
        let _ = shelf::page(&store, &idx, &q);
    });
    let q = shelf::Query {
        search: "a".into(),
        ..Default::default()
    };
    time("shelf: page (search)", &mut || {
        let _ = shelf::page(&store, &idx, &q);
    });
}

/// Cover thumbnails for every book in a folder, one after another (the app runs a few
/// of these side by side).
fn covers_bench(dir: &str) {
    let found = manga_readers_room::library::scan(std::path::Path::new(dir), 6);
    let t = Instant::now();
    let (mut n, mut bytes, mut worst) = (0, 0, Duration::ZERO);
    for (p, _, _) in &found {
        let t1 = Instant::now();
        if let Some(b) = manga_readers_room::library::make_thumbnail(p, 360) {
            n += 1;
            bytes += b.len();
        }
        worst = worst.max(t1.elapsed());
    }
    println!(
        "{n} covers of {} books: {:.2} ms each (worst {:.1}), {} KB each",
        found.len(),
        ms(t.elapsed()) / n.max(1) as f64,
        ms(worst),
        bytes / n.max(1) / 1024
    );
}
