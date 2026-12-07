//! Personal library: scanning library folders, series grouping, cover thumbnails.
//!
//! Everything here is cheap to keep in memory (a few hundred bytes per book) and is
//! persisted with the rest of the settings, so the library shows instantly on start and
//! is refreshed by a background rescan.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::source::{self, ARCHIVE_EXTS, IMAGE_EXTS};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Kind {
    Comic,
    Novel,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Entry {
    pub path: PathBuf,
    pub kind: Kind,
    pub title: String,
    /// Normalised series name; books sharing it are shown as one stack.
    pub series: String,
    pub volume: Option<u32>,
    /// Unix seconds when first seen.
    pub added: u64,
}

impl Entry {
    pub fn new(path: &Path, kind: Kind, added: u64) -> Self {
        let title = display_title(path);
        let (series, volume) = split_series(&title);
        Self {
            path: path.to_path_buf(),
            kind,
            title,
            series,
            volume,
            added,
        }
    }
}

/// Key that groups the volumes of one series (same folder, same normalised name).
pub fn series_key(path: &Path) -> String {
    let (series, _) = split_series(&display_title(path));
    let parent = path
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    format!("{parent}|{}", series.to_lowercase())
}

/// The volume after (`delta` = 1) or before (-1) `path` in its series, among known books.
pub fn neighbour_volume(entries: &[Entry], path: &Path, delta: isize) -> Option<PathBuf> {
    let key = series_key(path);
    let mut vols: Vec<&Entry> = entries
        .iter()
        .filter(|e| e.kind == Kind::Comic && series_key(&e.path) == key)
        .collect();
    vols.sort_by(|a, b| {
        a.volume
            .cmp(&b.volume)
            .then_with(|| natord::compare_ignore_case(&a.title, &b.title))
    });
    let i = vols.iter().position(|e| e.path == path)? as isize + delta;
    (i >= 0)
        .then(|| vols.get(i as usize).map(|e| e.path.clone()))
        .flatten()
}

/// Like [`neighbour_volume`], but looks at the files next to the book on disk, so it
/// also works for books outside the library folders.
pub fn neighbour_on_disk(path: &Path, delta: isize) -> Option<PathBuf> {
    let dir = path.parent()?;
    let entries: Vec<Entry> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|d| d.path())
        .filter_map(|p| classify(&p).map(|k| Entry::new(&p, k, 0)))
        .collect();
    neighbour_volume(&entries, path, delta)
}

pub fn display_title(path: &Path) -> String {
    let name = if path.is_dir() {
        path.file_name()
    } else {
        path.file_stem()
    };
    name.map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// What kind of book a path is, if any.
pub fn classify(path: &Path) -> Option<Kind> {
    let name = path.file_name()?.to_str()?;
    if path.is_dir() {
        return is_image_folder(path).then_some(Kind::Comic);
    }
    if source::has_ext(name, ARCHIVE_EXTS) {
        Some(Kind::Comic)
    } else if source::has_ext(name, source::PDF_EXTS) {
        Some(pdf_kind(path))
    } else if source::has_ext(name, &["txt"]) {
        Some(Kind::Novel)
    } else {
        None
    }
}

/// A PDF with a real text layer is a text book; scans (even with OCR text) are comics.
pub fn pdf_kind(path: &Path) -> Kind {
    if crate::pdf::is_text_book(path) {
        Kind::Novel
    } else {
        Kind::Comic
    }
}

fn is_image_folder(dir: &Path) -> bool {
    std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .filter(|e| {
                    e.file_name()
                        .to_str()
                        .is_some_and(|n| source::has_ext(n, IMAGE_EXTS))
                })
                .take(3)
                .count()
                >= 3
        })
        .unwrap_or(false)
}

/// Walk a library folder (up to `max_depth` levels) and return every book in it.
pub fn scan(root: &Path, max_depth: usize) -> Vec<(PathBuf, Kind)> {
    let mut out = Vec::new();
    walk(root, max_depth, &mut out);
    out
}

fn walk(dir: &Path, depth: usize, out: &mut Vec<(PathBuf, Kind)>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut images = 0;
    let mut subdirs = Vec::new();
    for e in rd.filter_map(|e| e.ok()) {
        let p = e.path();
        let Some(name) = p.file_name().and_then(|n| n.to_str()).map(str::to_owned) else {
            continue;
        };
        if name.starts_with('.') || name.starts_with('$') {
            continue;
        }
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_dir() {
            subdirs.push(p);
        } else if source::has_ext(&name, ARCHIVE_EXTS) {
            out.push((p, Kind::Comic));
        } else if source::has_ext(&name, source::PDF_EXTS) {
            let k = pdf_kind(&p);
            out.push((p, k));
        } else if source::has_ext(&name, &["txt"]) {
            out.push((p, Kind::Novel));
        } else if source::has_ext(&name, IMAGE_EXTS) {
            images += 1;
        }
    }
    // A folder full of images is itself a book (one chapter or volume).
    if images >= 3 {
        out.push((dir.to_path_buf(), Kind::Comic));
    }
    if depth > 0 {
        for d in subdirs {
            walk(&d, depth - 1, out);
        }
    }
}

/// Split "Title 07", "Title v07", "Title 7권", "[Author] Title 第7巻", "Title - 07화" into
/// a normalised series name and a volume number.
pub fn split_series(title: &str) -> (String, Option<u32>) {
    // Drop bracketed tags: [Author], (2019), 【完】
    let mut t = String::new();
    let mut depth = 0;
    for c in title.chars() {
        match c {
            '[' | '(' | '【' | '（' => depth += 1,
            ']' | ')' | '】' | '）' => depth = (depth - 1).max(0),
            _ if depth == 0 => t.push(c),
            _ => {}
        }
    }
    let t = t.replace(['_', '.'], " ");
    let chars: Vec<char> = t.trim().chars().collect();
    // Find the last run of ASCII or full-width digits.
    let is_digit = |c: char| c.is_ascii_digit() || ('０'..='９').contains(&c);
    let Some(end) = chars.iter().rposition(|&c| is_digit(c)) else {
        return (normalise(&t), None);
    };
    let mut start = end;
    while start > 0 && is_digit(chars[start - 1]) {
        start -= 1;
    }
    let digits: String = chars[start..=end]
        .iter()
        .map(|&c| {
            if c.is_ascii_digit() {
                c
            } else {
                char::from_u32(c as u32 - '０' as u32 + '0' as u32).unwrap_or('0')
            }
        })
        .collect();
    let volume = digits.parse::<u32>().ok().filter(|&v| v < 10_000);
    // What follows the number must be a unit or nothing ("7권", "7巻", "07화", "vol 3").
    let tail: String = chars[end + 1..]
        .iter()
        .collect::<String>()
        .trim()
        .to_lowercase();
    let tail_ok = tail.is_empty()
        || [
            "권", "巻", "卷", "화", "話", "话", "편", "부", "集", "册", "冊",
        ]
        .iter()
        .any(|u| tail == *u);
    if !tail_ok {
        return (normalise(&t), None);
    }
    let mut head: String = chars[..start].iter().collect();
    // strip "v", "vol", "vol.", "第", "제", "#", "-" right before the number
    loop {
        let h = head.trim_end();
        let lower = h.to_lowercase();
        let cut = [
            "volume", "vol", "v", "第", "제", "#", "-", "～", "~", "ep", "ch",
        ]
        .iter()
        .find(|p| lower.ends_with(*p) && (p.len() > 1 || !lower.ends_with("ev")))
        .map(|p| h.len() - p.len());
        match cut {
            Some(n) if n < h.len() => head = h[..n].to_string(),
            _ => break,
        }
    }
    let series = normalise(&head);
    if series.is_empty() {
        return (normalise(&t), None);
    }
    (series, volume)
}

fn normalise(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_matches(|c: char| c == '-' || c == '~' || c.is_whitespace())
        .to_lowercase()
}

/// Group entries into series. Returns groups in input order; single books are groups of one.
pub fn group<'a>(entries: impl IntoIterator<Item = &'a Entry>) -> Vec<Vec<&'a Entry>> {
    let mut order: Vec<String> = Vec::new();
    let mut map: HashMap<String, Vec<&Entry>> = HashMap::new();
    for e in entries {
        let key = if e.volume.is_some() {
            format!("{:?}:{}", e.kind, e.series)
        } else {
            format!("single:{}", e.path.display())
        };
        if !map.contains_key(&key) {
            order.push(key.clone());
        }
        map.entry(key).or_default().push(e);
    }
    order
        .into_iter()
        .map(|k| {
            let mut v = map.remove(&k).unwrap();
            v.sort_by_key(|e| e.volume.unwrap_or(0));
            v
        })
        .collect()
}

/// File name of the cached cover thumbnail for a book.
pub fn thumb_name(path: &Path) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    path.hash(&mut h);
    format!("{:016x}.jpg", h.finish())
}

/// Decode the first page of a comic and return a JPEG thumbnail `height` pixels tall.
pub fn make_thumbnail(path: &Path, height: u32) -> Option<Vec<u8>> {
    let (src, _) = source::open(path).ok()?;
    let bytes = (0..src.len().min(3)).find_map(|i| src.read(i).ok())?;
    let img = image::load_from_memory(&bytes).ok()?;
    let w = (img.width() as f32 * height as f32 / img.height().max(1) as f32).round() as u32;
    let thumb = img.resize_exact(w.max(1), height, image::imageops::FilterType::Lanczos3);
    let mut out = Vec::new();
    thumb
        .into_rgb8()
        .write_to(
            &mut std::io::Cursor::new(&mut out),
            image::ImageFormat::Jpeg,
        )
        .ok()?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_volume_in_same_series() {
        let e = |p: &str| Entry::new(Path::new(p), Kind::Comic, 0);
        let list = vec![
            e("/m/Berserk 10.zip"),
            e("/m/Berserk 2.zip"),
            e("/m/Berserk 1.zip"),
            e("/m/Other 1.zip"),
            e("/n/Berserk 3.zip"),
        ];
        let p = |s: &str| Some(PathBuf::from(s));
        assert_eq!(
            neighbour_volume(&list, Path::new("/m/Berserk 2.zip"), 1),
            p("/m/Berserk 10.zip")
        );
        assert_eq!(
            neighbour_volume(&list, Path::new("/m/Berserk 2.zip"), -1),
            p("/m/Berserk 1.zip")
        );
        assert_eq!(
            neighbour_volume(&list, Path::new("/m/Berserk 10.zip"), 1),
            None
        );
        assert_eq!(
            neighbour_volume(&list, Path::new("/m/Berserk 1.zip"), -1),
            None
        );
    }

    #[test]
    fn series_split() {
        let s = |t| split_series(t);
        assert_eq!(s("별빛 항로 07"), ("별빛 항로".into(), Some(7)));
        assert_eq!(s("별빛 항로 7권"), ("별빛 항로".into(), Some(7)));
        assert_eq!(s("[작가] 별빛 항로 v03"), ("별빛 항로".into(), Some(3)));
        assert_eq!(s("Star Route Vol.12"), ("star route".into(), Some(12)));
        assert_eq!(s("海の家 第２巻"), ("海の家".into(), Some(2)));
        assert_eq!(s("Title - 05화"), ("title".into(), Some(5)));
        assert_eq!(s("Title_v01"), ("title".into(), Some(1)));
        assert_eq!(s("달빛 서점"), ("달빛 서점".into(), None));
        // a number that is part of the title, not a volume
        assert_eq!(s("2001 space"), ("2001 space".into(), None));
        assert_eq!(s("7"), ("7".into(), None));
    }

    #[test]
    fn grouping_keeps_order_and_sorts_volumes() {
        let e = |p: &str, k| Entry::new(Path::new(p), k, 0);
        let list = [
            e("/a/별빛 항로 02.cbz", Kind::Comic),
            e("/a/달빛 서점.txt", Kind::Novel),
            e("/a/별빛 항로 01.cbz", Kind::Comic),
        ];
        let g = group(list.iter());
        assert_eq!(g.len(), 2);
        assert_eq!(
            g[0].iter().map(|e| e.volume).collect::<Vec<_>>(),
            [Some(1), Some(2)]
        );
        assert_eq!(g[1][0].title, "달빛 서점");
    }

    #[test]
    fn scan_finds_archives_texts_and_image_folders() {
        let root = std::env::temp_dir().join(format!("mrr-lib-{}", std::process::id()));
        let ch = root.join("series").join("ch1");
        std::fs::create_dir_all(&ch).unwrap();
        for i in 0..3 {
            std::fs::write(ch.join(format!("{i}.jpg")), b"x").unwrap();
        }
        std::fs::write(root.join("a.cbz"), b"x").unwrap();
        std::fs::write(root.join("n.txt"), b"x").unwrap();
        std::fs::write(root.join("readme.md"), b"x").unwrap();
        let mut found: Vec<String> = scan(&root, 3)
            .into_iter()
            .map(|(p, k)| format!("{}:{:?}", p.file_name().unwrap().to_string_lossy(), k))
            .collect();
        found.sort();
        assert_eq!(found, ["a.cbz:Comic", "ch1:Comic", "n.txt:Novel"]);
        std::fs::remove_dir_all(&root).ok();
    }
}
