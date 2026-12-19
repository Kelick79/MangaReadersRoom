//! Personal library: scanning library folders, series grouping, cover thumbnails.
//!
//! Everything here is cheap to keep in memory (a few hundred bytes per book) and is
//! persisted with the rest of the settings, so the library shows instantly on start and
//! is refreshed by a background rescan.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::naming;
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
    /// Series name as written; books sharing `group` are shown as one stack.
    pub series: String,
    pub volume: Option<u32>,
    /// Unix seconds when first seen.
    pub added: u64,
    /// Which stack the book belongs to (see [`identify`]). Recomputed on load.
    #[serde(default)]
    pub group: String,
    /// Hidden from every shelf but "숨긴 책"; a rescan does not bring it back.
    #[serde(default)]
    pub hidden: bool,
    /// The reader's own rating, 1 to 5 stars; 0 = not rated.
    #[serde(default)]
    pub rating: u8,
    /// Unix seconds when a scan of its (connected) library folder first missed it; 0 =
    /// on disk. A missing book leaves every shelf but "정리 필요" and keeps its records,
    /// so it comes back as it was if it turns up again.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub missing: u64,
    /// What the book looks like on disk (size and time, or picture count and sizes),
    /// to recognise it after it was moved or renamed. 0 = not known yet.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub fp: u64,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

impl Entry {
    pub fn new(path: &Path, kind: Kind, added: u64) -> Self {
        let id = identify(path);
        Self {
            path: path.to_path_buf(),
            kind,
            title: id.title,
            series: id.series,
            volume: id.volume,
            added,
            group: id.group,
            hidden: false,
            rating: 0,
            missing: 0,
            fp: 0,
        }
    }

    /// Recompute the name-derived fields (after the naming rules improved).
    pub fn refresh(&mut self) {
        let id = identify(&self.path);
        self.title = id.title;
        self.series = id.series;
        self.volume = id.volume;
        self.group = id.group;
    }
}

/// What a book's path says about it.
#[derive(Clone, Debug, PartialEq)]
pub struct Identity {
    /// Shown under the cover: the file name, or "Series 003권" when the name is a bare number.
    pub title: String,
    pub series: String,
    pub volume: Option<u32>,
    /// Books with the same group form one series stack.
    pub group: String,
}

/// Read series, volume and stack from a path alone (no disk access, so it is cheap to
/// run over thousands of books).
///
/// The folder is the strongest hint: a book named only "003권" takes its folder's name,
/// and a book whose name and folder name agree ("가디언/철갑기사 가디언 26권") takes the
/// shorter, shared name. Folders that only repeat the series or describe the files
/// ("1~6권+일러스트", "pdf") are looked through when deciding which shelf a stack sits on,
/// so the same series split over sub-folders still forms one stack.
pub fn identify(path: &Path) -> Identity {
    if let Some((archive, _)) = source::split_archive_path(path) {
        return identify_archive_volume(path, &archive);
    }
    let stem = display_title(path);
    let (mut series, mut volume) = naming::split(&stem);
    let mut title = stem.clone();
    let parent = path.parent();
    let folder = |p: Option<&Path>| {
        p.and_then(|p| p.file_name())
            .map(|n| naming::folder_series(&n.to_string_lossy()))
            .unwrap_or_default()
    };
    let fs = folder(parent);
    let related = |a: &str, b: &str| {
        let (a, b) = (naming::compact(a), naming::compact(b));
        a.chars().count() >= 2 && b.chars().count() >= 2 && (a.contains(&b) || b.contains(&a))
    };
    // "01. Title - Subtitle" / "27 Subtitle" inside a series folder: number first
    if let Some((n, rest)) = naming::leading_number(&stem)
        && (volume.is_none() || !fs.is_empty())
    {
        let rest_series = rest
            .split(" - ")
            .next()
            .unwrap_or(&rest)
            .split('-')
            .next()
            .unwrap_or(&rest)
            .trim()
            .to_string();
        volume = Some(n);
        series = if !fs.is_empty() {
            fs.clone()
        } else {
            rest_series
        };
    }
    if naming::compact(&series).is_empty() {
        // "003권" inside "Title 1~201화": the folder is the title
        let mut p = parent;
        let mut name = fs.clone();
        for _ in 0..2 {
            if !name.is_empty() {
                break;
            }
            p = p.and_then(Path::parent);
            name = folder(p);
        }
        if !name.is_empty() {
            title = format!("{name} {}", stem.trim());
            series = name;
        } else {
            series = stem.clone();
        }
    } else if related(&series, &fs) {
        let shorter =
            if naming::compact(&fs).chars().count() < naming::compact(&series).chars().count() {
                fs.clone()
            } else {
                series.clone()
            };
        series = shorter;
    }
    if volume.is_none() {
        volume = naming::number_after_series(&stem, &series);
    }
    if !series.is_empty() && !stem.chars().any(char::is_alphabetic) && title == stem {
        title = format!("{series} {}", stem.trim());
    }
    // The shelf the stack sits on: the first folder up that is not about this series.
    let mut anchor = parent;
    for _ in 0..3 {
        let Some(a) = anchor else { break };
        let name = folder(Some(a));
        let raw = a
            .file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        // "1~6권+일러스트", "pdf": a folder that describes the files, not a shelf
        let describes_files = name.is_empty()
            && (raw.chars().any(|c| c.is_ascii_digit())
                || ["pdf", "zip", "txt", "images", "img", "scan"].contains(&raw.as_str()));
        let about_series = describes_files || related(&name, &series);
        if !about_series || a.parent().is_none() {
            break;
        }
        anchor = a.parent();
    }
    let anchor = anchor
        .map(|a| a.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let key = naming::compact(&series);
    let group = if key.is_empty() {
        format!("one:{}", path.display())
    } else {
        format!("{anchor}|{key}")
    };
    Identity {
        title,
        series,
        volume,
        group,
    }
}

/// A volume folder inside an archive ("하나비 2부 01~15完.zip/15完"): the archive is the
/// series and its own stack (parts in one folder do not mix), the folder is the volume.
fn identify_archive_volume(path: &Path, archive: &Path) -> Identity {
    let name = display_title(archive);
    let series = naming::tidy(&naming::strip_brackets(&name));
    // drop a trailing range such as "01~15完", but keep "2부 천공기"
    let series = match series.rfind(|c: char| c.is_whitespace()) {
        Some(i)
            if series[i..].chars().any(|c| c.is_ascii_digit())
                && naming::split(&series[i..]).0.is_empty() =>
        {
            series[..i].trim().to_string()
        }
        _ => series,
    };
    let folder = display_title(path);
    let volume = naming::leading_number(&folder)
        .map(|(n, _)| n)
        .or_else(|| naming::split(&folder).1);
    Identity {
        title: format!("{series} {folder}"),
        series,
        volume,
        group: format!("zip:{}", archive.to_string_lossy().to_lowercase()),
    }
}

/// Whether a book is still on disk (for a volume inside an archive: the archive).
pub fn book_exists(path: &Path) -> bool {
    path.exists() || source::split_archive_path(path).is_some_and(|(archive, _)| archive.is_file())
}

/// Replace archives that hold volume folders with one book per volume. `probed` caches
/// what each archive holds (empty = one book), so only new archives are opened.
/// Returns the archives probed this time.
pub fn expand_archives(
    found: &mut Vec<(PathBuf, Kind, u64)>,
    probed: &HashMap<String, Vec<String>>,
) -> HashMap<String, Vec<String>> {
    let mut fresh = HashMap::new();
    let mut out = Vec::with_capacity(found.len());
    for (p, k, fp) in found.drain(..) {
        let is_archive = p
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| source::has_ext(n, ARCHIVE_EXTS));
        if !is_archive {
            out.push((p, k, fp));
            continue;
        }
        let key = p.to_string_lossy().into_owned();
        let vols = match probed.get(&key) {
            Some(v) => v.clone(),
            None => {
                let v = source::archive_volumes(&p).unwrap_or_default();
                fresh.insert(key, v.clone());
                v
            }
        };
        if vols.is_empty() {
            out.push((p, k, fp));
        } else {
            out.extend(
                vols.iter()
                    .map(|f| (p.join(f), Kind::Comic, fingerprint(&[fp, hash_str(f)]))),
            );
        }
    }
    *found = out;
    fresh
}

/// Second pass over a whole library: in a folder named after a series, books whose own
/// names did not say so ("외전 …", "나우없 5권", "유키노ss") join that series' stack.
/// Folders named after nothing in them (collections, "기타") are left alone.
pub fn regroup(entries: &mut [Entry]) {
    let mut by_dir: HashMap<PathBuf, Vec<usize>> = HashMap::new();
    for (i, e) in entries.iter().enumerate() {
        if let Some(p) = e.path.parent() {
            by_dir.entry(p.to_path_buf()).or_default().push(i);
        }
    }
    for (dir, idx) in by_dir {
        if idx.len() < 2 {
            continue;
        }
        if entries[idx[0]].group.starts_with("zip:") {
            continue;
        }
        let fs = dir
            .file_name()
            .map(|n| naming::folder_series(&n.to_string_lossy()))
            .unwrap_or_default();
        let fk = naming::compact(&fs);
        if fk.chars().count() < 2 {
            continue;
        }
        // the stack in this folder that the folder is named after (the biggest one)
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for &i in &idx {
            let sk = naming::compact(&entries[i].series);
            if sk.chars().count() >= 2 && (sk.contains(&fk) || fk.contains(&sk)) {
                *counts.entry(entries[i].group.as_str()).or_default() += 1;
            }
        }
        let Some((target, _)) = counts.into_iter().max_by_key(|(_, n)| *n) else {
            continue;
        };
        let target = target.to_string();
        let Some(series) = idx
            .iter()
            .find(|&&i| entries[i].group == target)
            .map(|&i| entries[i].series.clone())
        else {
            continue;
        };
        for &i in &idx {
            if entries[i].group != target {
                entries[i].group = target.clone();
                entries[i].series = series.clone();
            }
        }
    }
}

/// Key that groups the volumes of one series; series view settings are stored under it.
pub fn series_key(path: &Path) -> String {
    identify(path).group
}

/// The key 0.2 stored series settings under, read so those settings are not lost.
pub fn legacy_series_key(path: &Path) -> String {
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
        .filter(|e| e.kind == Kind::Comic && e.group == key && (e.missing == 0 || e.path == path))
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

/// The book's name without its file extension. Looks only at the name (no disk access):
/// a folder named "Vol. 3" keeps its dot because "3" is not a book extension.
pub fn display_title(path: &Path) -> String {
    let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
        return path.display().to_string();
    };
    match name.rsplit_once('.') {
        Some((stem, ext))
            if !stem.is_empty() && BOOK_EXTS.iter().any(|b| b.eq_ignore_ascii_case(ext)) =>
        {
            stem.to_string()
        }
        _ => name,
    }
}

/// Extensions that are stripped from titles.
const BOOK_EXTS: &[&str] = &[
    "zip", "cbz", "txt", "pdf", "rar", "cbr", "7z", "cb7", "epub",
];

/// What kind of book a path is, if any. Cheap: it never opens a file, so it is safe on
/// the UI thread. PDFs answer [`Kind::Comic`] here; whether one is really a text book is
/// worked out later in the background ([`pdf_kind`]).
pub fn classify(path: &Path) -> Option<Kind> {
    let name = path.file_name()?.to_str()?;
    if path.is_dir() {
        return is_image_folder(path).then_some(Kind::Comic);
    }
    if source::has_ext(name, ARCHIVE_EXTS) || source::has_ext(name, source::PDF_EXTS) {
        Some(Kind::Comic)
    } else if source::has_ext(name, &["txt"]) {
        Some(Kind::Novel)
    } else {
        None
    }
}

/// A PDF with a real text layer is a text book; scans (even with OCR text) are comics.
/// Reads part of the file: call it off the UI thread.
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

/// Walk a library folder (up to `max_depth` levels) and return every book in it, with
/// its fingerprint (see [`Entry::fp`]).
pub fn scan(root: &Path, max_depth: usize) -> Vec<(PathBuf, Kind, u64)> {
    let mut out = Vec::new();
    walk(root, max_depth, &mut out);
    out
}

/// Mix numbers into a fingerprint; never 0 (0 means "not known").
pub fn fingerprint(parts: &[u64]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &p in parts {
        for b in p.to_le_bytes() {
            h ^= b as u64;
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
    }
    h | 1
}

fn hash_str(s: &str) -> u64 {
    fingerprint(&s.bytes().map(u64::from).collect::<Vec<_>>())
}

fn file_print(m: &std::fs::Metadata) -> u64 {
    let secs = m
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    fingerprint(&[m.len(), secs])
}

fn walk(dir: &Path, depth: usize, out: &mut Vec<(PathBuf, Kind, u64)>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let (mut images, mut image_bytes) = (0u64, 0u64);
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
            continue;
        }
        // on Windows the directory listing already holds size and time: no extra reads
        let print = || e.metadata().map(|m| file_print(&m)).unwrap_or(0);
        if source::has_ext(&name, ARCHIVE_EXTS) {
            out.push((p, Kind::Comic, print()));
        } else if source::has_ext(&name, source::PDF_EXTS) {
            // the text-layer check runs afterwards, only for PDFs not seen before
            out.push((p, Kind::Comic, print()));
        } else if source::has_ext(&name, &["txt"]) {
            out.push((p, Kind::Novel, print()));
        } else if source::has_ext(&name, IMAGE_EXTS) {
            images += 1;
            image_bytes += e.metadata().map(|m| m.len()).unwrap_or(0);
        }
    }
    // A folder full of images is itself a book (one chapter or volume).
    if images >= 3 {
        out.push((
            dir.to_path_buf(),
            Kind::Comic,
            fingerprint(&[images, image_bytes]),
        ));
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
        let key = e.group.clone();
        if !map.contains_key(&key) {
            order.push(key.clone());
        }
        map.entry(key).or_default().push(e);
    }
    order
        .into_iter()
        .map(|k| {
            let mut v = map.remove(&k).unwrap();
            v.sort_by(|a, b| {
                a.volume
                    .cmp(&b.volume)
                    .then_with(|| natord::compare_ignore_case(&a.title, &b.title))
            });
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

/// Delete cached covers that no book in the library uses any more: books hidden stay
/// (the 숨긴 책 shelf shows them), books on an unplugged drive stay (their covers could
/// not be made again until it is back); only books that left the library entirely, by
/// a folder taken out or a file gone for good, lose theirs. Only files this app names
/// (`thumb_name`: 16 hex digits + `.jpg`) directly inside `dir` are ever touched, and
/// none written after `cutoff`, so a cover made for a book added meanwhile survives.
/// Returns the number of files and bytes removed.
pub fn prune_thumbs(
    dir: &Path,
    keep: &std::collections::HashSet<String>,
    cutoff: std::time::SystemTime,
) -> (usize, u64) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return (0, 0);
    };
    let (mut n, mut bytes) = (0, 0);
    for ent in rd.flatten() {
        let name = ent.file_name();
        let Some(name) = name.to_str() else { continue };
        let ours = name.len() == 20
            && name.ends_with(".jpg")
            && name[..16].bytes().all(|b| b.is_ascii_hexdigit());
        if !ours || keep.contains(name) {
            continue;
        }
        // never follow a link, never touch a folder
        let Ok(md) = std::fs::symlink_metadata(ent.path()) else {
            continue;
        };
        if !md.file_type().is_file() || md.modified().map_or(true, |t| t > cutoff) {
            continue;
        }
        if std::fs::remove_file(ent.path()).is_ok() {
            n += 1;
            bytes += md.len();
        }
    }
    (n, bytes)
}

/// Decode the first page of a comic and return a JPEG thumbnail `height` pixels tall.
pub fn make_thumbnail(path: &Path, height: u32) -> Option<Vec<u8>> {
    crate::decode::ensure_formats();
    let img = if source::has_ext(&path.to_string_lossy(), source::PDF_EXTS) {
        // A PDF cover that pdfium has to draw is drawn small, not at reading size.
        let pdf = crate::pdf::PdfSource::open(path).ok()?;
        (0..source::PageSource::len(&pdf).min(3)).find_map(|i| pdf.cover(i, height * 2))?
    } else {
        let (src, _) = source::open(path).ok()?;
        let bytes = (0..src.len().min(3)).find_map(|i| src.read(i).ok())?;
        image::load_from_memory(&bytes).ok()?
    };
    // A quick box reduction to about twice the size first: Lanczos over a full-size
    // scan costs several times more and looks the same at cover size.
    let k = img.height() / (height * 2).max(1);
    let img = crate::decode::box_reduce(img, k);
    let w = (img.width() as f32 * height as f32 / img.height().max(1) as f32).round() as u32;
    let thumb = img.resize_exact(w.max(1), height, image::imageops::FilterType::Lanczos3);
    let mut out = Vec::new();
    // a grey cover stays grey: a smaller file that is quicker to write and to load
    let thumb = match thumb {
        g @ image::DynamicImage::ImageLuma8(_) => g,
        other => image::DynamicImage::ImageRgb8(other.into_rgb8()),
    };
    thumb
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
    fn folder_names_the_series() {
        let id = |p: &str| identify(Path::new(p));
        let a = id("/c/_Done/별똥별 사냥꾼, 다시 하늘로 1~201화/003권");
        let b = id("/c/_Done/별똥별 사냥꾼, 다시 하늘로 1~201화/002");
        assert_eq!(a.title, "별똥별 사냥꾼, 다시 하늘로 003권");
        assert_eq!(a.volume, Some(3));
        assert_eq!(a.group, b.group);
        // another series' bare "003" stays apart
        assert_ne!(a.group, id("/c/_Done/은빛여정 1~121화/003").group);
    }

    #[test]
    fn subfolder_editions_and_illustrations_join_the_series() {
        let id = |p: &str| identify(Path::new(p));
        let top = id("/n/나는 우산이 없다/나는 우산이 없다 8권.txt");
        let sub = id("/n/나는 우산이 없다/나는 우산이 없다 1~6권+일러스트/나는 우산이 없다 01.txt");
        let ill = id(
            "/n/나는 우산이 없다/나는 우산이 없다 1~6권+일러스트/나는 우산이 없다 1권 일러스트.zip",
        );
        assert_eq!(top.group, sub.group);
        assert_eq!(top.group, ill.group);
        assert_eq!(ill.volume, Some(1));
    }

    #[test]
    fn regroup_pulls_side_stories_into_the_folder_series() {
        let e = |p: &str| Entry::new(Path::new(p), Kind::Novel, 0);
        let mut list = vec![
            e("/n/오늘부터 성주/1권 오늘부터 (별)이 뜨는 자유업!.txt"),
            e("/n/오늘부터 성주/2권 이번엔 (별)자가 붙는 비밀병기!.txt"),
            e("/n/오늘부터 성주/외전 별나라에서 다시 만나요.txt"),
            e("/n/기타/도토리.txt"),
            e("/n/기타/솔방울.txt"),
        ];
        regroup(&mut list);
        assert_eq!(list[0].group, list[2].group);
        assert_ne!(list[3].group, list[4].group);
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
            .map(|(p, k, fp)| {
                assert_ne!(fp, 0);
                format!("{}:{:?}", p.file_name().unwrap().to_string_lossy(), k)
            })
            .collect();
        found.sort();
        assert_eq!(found, ["a.cbz:Comic", "ch1:Comic", "n.txt:Novel"]);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn volumes_inside_an_archive() {
        let a = Path::new("/c/하나비 1~4부/하나비 2부 천공기[모리 하루토] 01~15完.zip");
        let id = identify(&a.join("15完"));
        assert_eq!(id.series, "하나비 2부 천공기");
        assert_eq!(id.volume, Some(15));
        assert!(id.group.starts_with("zip:"));
        let other = identify(&Path::new("/c/하나비 1~4부/하나비 3부 01~10.zip").join("01"));
        assert_ne!(id.group, other.group);
        let nested = identify(&a.join("하나비/03"));
        assert_eq!((nested.volume, nested.group), (Some(3), id.group));
    }

    #[test]
    fn prune_thumbs_keeps_live_covers_and_foreign_files() {
        use std::collections::HashSet;
        let dir = std::env::temp_dir().join(format!("mrr-prune-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        let live = thumb_name(Path::new("/books/a.cbz"));
        let gone = thumb_name(Path::new("/books/b.cbz"));
        for f in [
            &live,
            &gone,
            &"notes.txt".to_string(),
            &"0123456789abcdeg.jpg".to_string(),
        ] {
            std::fs::write(dir.join(f), b"x").unwrap();
        }
        let keep: HashSet<String> = [live.clone()].into();
        // a cutoff in the past protects everything (covers made "just now")
        let past = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        assert_eq!(prune_thumbs(&dir, &keep, past), (0, 0));
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(60);
        assert_eq!(prune_thumbs(&dir, &keep, later), (1, 1));
        assert!(dir.join(&live).exists() && !dir.join(&gone).exists());
        assert!(dir.join("notes.txt").exists() && dir.join("0123456789abcdeg.jpg").exists());
        assert!(dir.join("sub").is_dir());
        // a missing folder is fine
        assert_eq!(prune_thumbs(&dir.join("nope"), &keep, later), (0, 0));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
