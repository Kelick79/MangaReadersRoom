//! Looks one series up the way the app does (no AI): cargo run --example meta_probe -- "진격의 거인"
use manga_readers_room::meta::{score, sources};

fn main() {
    let q = std::env::args().nth(1).unwrap_or_else(|| "진격의 거인".into());
    for (name, r) in [
        ("AniList", sources::anilist_search(&q)),
        ("MangaUpdates", sources::mangaupdates_search(&q)),
        ("Wikipedia+Wikidata", sources::wikidata_search(&q)),
    ] {
        match r {
            Ok(c) => {
                println!("{name}: {} results", c.len());
                for (s, c) in score::rank(&q, manga_readers_room::library::Kind::Comic, c) {
                    println!("  {s:.2} {} {:?} {:?} {:?}", c.title(), c.year, c.format, c.country);
                }
            }
            Err(e) => println!("{name}: {e:?}"),
        }
    }
    if let Ok(c) = sources::wikidata_search(&q)
        && let Some(first) = c.first()
    {
        println!("synopsis: {:?}", sources::wiki_synopsis(first).map(|s| s.0.chars().take(120).collect::<String>()));
    }
}
