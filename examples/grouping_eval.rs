//! Measures series grouping against a list of real paths (not committed).
//! Usage: cargo run --example grouping_eval -- paths.tsv   (lines: "file|dir \t path")
use manga_readers_room::library::{self, Entry, Kind};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

fn main() {
    let file = std::env::args().nth(1).expect("paths.tsv");
    let text = std::fs::read_to_string(file).unwrap();
    let mut images: HashMap<PathBuf, usize> = HashMap::new();
    let mut books: Vec<(PathBuf, Kind)> = Vec::new();
    for line in text.lines() {
        let Some((ty, p)) = line.split_once('\t') else {
            continue;
        };
        let path = PathBuf::from(p);
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if ty != "file" {
            continue;
        }
        match ext.as_str() {
            "zip" | "cbz" | "pdf" => books.push((path, Kind::Comic)),
            "txt" => books.push((path, Kind::Novel)),
            "jpg" | "jpeg" | "png" | "webp" | "gif" | "bmp" => {
                *images
                    .entry(path.parent().unwrap().to_path_buf())
                    .or_default() += 1
            }
            _ => {}
        }
    }
    for (d, n) in images {
        if n >= 3 {
            books.push((d, Kind::Comic));
        }
    }
    books.sort_by(|a, b| a.0.cmp(&b.0));
    let mut entries: Vec<Entry> = books.iter().map(|(p, k)| Entry::new(p, *k, 0)).collect();
    library::regroup(&mut entries);
    // Old rule, for comparison: kind + lowercase series from the file name only.
    let old_key = |e: &Entry| {
        let (s, v) = library::split_series(&library::display_title(&e.path));
        if v.is_some() {
            format!("{:?}:{}", e.kind, s)
        } else {
            format!("one:{}", e.path.display())
        }
    };
    let report = |name: &str, key: &dyn Fn(&Entry) -> String, title: &dyn Fn(&Entry) -> String| {
        let mut by_folder: HashMap<&Path, Vec<&Entry>> = HashMap::new();
        for e in &entries {
            by_folder
                .entry(e.path.parent().unwrap())
                .or_default()
                .push(e);
        }
        let mut group_size: HashMap<String, usize> = HashMap::new();
        for e in &entries {
            *group_size.entry(key(e)).or_default() += 1;
        }
        let multi: Vec<_> = by_folder.iter().filter(|(_, v)| v.len() >= 2).collect();
        let in_multi: usize = multi.iter().map(|(_, v)| v.len()).sum();
        let mut split_folders = Vec::new();
        let mut grouped = 0;
        for (f, v) in &multi {
            let keys: HashSet<String> = v.iter().map(|e| key(e)).collect();
            grouped += v.iter().filter(|e| group_size[&key(e)] >= 2).count();
            if keys.len() > 1 {
                split_folders.push((f.to_path_buf(), keys.len(), v.len()));
            }
        }
        let bare = entries
            .iter()
            .filter(|e| {
                let t = title(e);
                let c: String = t.chars().filter(|c| c.is_alphabetic()).collect();
                c.is_empty() || c.chars().all(|c| "권화vol".contains(c))
            })
            .count();
        let stacks = group_size.values().filter(|&&n| n >= 2).count();
        println!("== {name}");
        println!(
            "books {} | folders with 2+ books {} ({} books) | stacks {}",
            entries.len(),
            multi.len(),
            in_multi,
            stacks
        );
        println!(
            "books in those folders that joined a stack: {:.1}%",
            100.0 * grouped as f64 / in_multi as f64
        );
        println!(
            "folders split over 2+ stacks: {} ({:.1}%)",
            split_folders.len(),
            100.0 * split_folders.len() as f64 / multi.len() as f64
        );
        println!("titles that are only a number: {bare}");
        split_folders.sort_by_key(|x| std::cmp::Reverse(x.1));
        split_folders
    };
    report("old rules", &old_key, &|e: &Entry| {
        library::display_title(&e.path)
    });
    let split = report("new rules", &|e: &Entry| e.group.clone(), &|e: &Entry| {
        e.title.clone()
    });
    if std::env::args().any(|a| a == "-n") {
        for e in &entries {
            let c: String = e.title.chars().filter(|c| c.is_alphabetic()).collect();
            if c.is_empty() || c.chars().all(|c| "권화vol".contains(c)) {
                println!("{}", e.path.display());
            }
        }
    }
    if std::env::args().any(|a| a == "-v") {
        for (f, k, n) in split.iter().take(40) {
            println!("\n{} ({k} stacks / {n} books)", f.display());
            let mut seen = HashSet::new();
            for e in entries
                .iter()
                .filter(|e| e.path.parent() == Some(f.as_path()))
            {
                if seen.insert(e.group.clone()) {
                    println!(
                        "   {:<50} -> {} / {:?}",
                        e.path.file_name().unwrap().to_string_lossy(),
                        e.series,
                        e.volume
                    );
                }
            }
        }
    }
}
#[allow(dead_code)]
fn _x() {}
