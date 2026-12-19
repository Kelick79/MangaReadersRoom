//! Library home: "continue reading", a bookshelf of covers grouped by series, filters.
//!
//! Speed rules: covers are made once in the background and cached as small JPEGs in the
//! data folder; folder scans run in the background; nothing here blocks the UI thread.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};

use eframe::egui::{
    self, Align2, Color32, ColorImage, CornerRadius, FontId, Pos2, Rect, Sense, Stroke,
    TextureHandle, pos2, vec2,
};

use crate::{icons, ui_kit};
use manga_readers_room::i18n::{self, t, tf};
use manga_readers_room::library::{self, Entry, Kind};
use manga_readers_room::settings::{self, LibraryUi, Store, UiTheme};
use manga_readers_room::shelf::{self, Format, Index, Item, Note, Page, Query, Shelf, Sort};
use manga_readers_room::source;
use manga_readers_room::{presence, rescan};

#[path = "meta_view.rs"]
mod meta_view;
pub use meta_view::MetaAct;

// ---------------------------------------------------------------------------------------
// Look

#[derive(Clone, Copy)]
pub struct Look {
    pub bg: Color32,
    pub panel: Color32,
    pub panel2: Color32,
    pub ink: Color32,
    pub dim: Color32,
    pub line: Color32,
    pub accent: Color32,
    pub shelf: Color32,
    pub card: Color32,
    pub track: Color32,
    /// The chosen segment of a segmented control.
    pub raised: Color32,
    /// Floating reading bars.
    pub glass: Color32,
}

pub fn look(dark: bool) -> Look {
    if dark {
        Look {
            // Graphite with only a whisper of cool tint (blue leads red by 2-3 steps, was
            // 8-11): the indigo read as purple. Cream ink keeps it warm, not clinical.
            bg: Color32::from_rgb(0x15, 0x15, 0x18),
            panel: Color32::from_rgb(0x1B, 0x1B, 0x1E),
            panel2: Color32::from_rgb(0x25, 0x25, 0x29),
            ink: Color32::from_rgb(0xEC, 0xE6, 0xDA),
            // neutral grey, 6.1:1 on the panel (the old lavender #9A93A8 tinted every caption)
            dim: Color32::from_rgb(0x9C, 0x9A, 0x96),
            line: Color32::from_rgb(0x30, 0x30, 0x35),
            // the ribbon red, a step quieter so it reads as a mark, not an alarm
            accent: Color32::from_rgb(0xD9, 0x5F, 0x5F),
            shelf: Color32::from_rgb(0x36, 0x2E, 0x29),
            card: Color32::from_rgb(0x20, 0x20, 0x24),
            track: Color32::from_rgb(0x37, 0x37, 0x3D),
            raised: Color32::from_rgb(0x2F, 0x2F, 0x34),
            glass: Color32::from_rgba_unmultiplied(0x1A, 0x1A, 0x1D, 246),
        }
    } else {
        Look {
            bg: Color32::from_rgb(0xF4, 0xEE, 0xE2),
            panel: Color32::from_rgb(0xEB, 0xE3, 0xD3),
            panel2: Color32::from_rgb(0xDF, 0xD4, 0xBF),
            ink: Color32::from_rgb(0x2D, 0x26, 0x20),
            // 4.7:1 on the panel (the old #8A7D6C was 3.2:1, too faint for small text)
            dim: Color32::from_rgb(0x6E, 0x62, 0x52),
            line: Color32::from_rgb(0xD8, 0xCC, 0xB6),
            // white text on it: 5.4:1; a little less saturated, to match the night red
            accent: Color32::from_rgb(0xB4, 0x44, 0x48),
            shelf: Color32::from_rgb(0x9A, 0x72, 0x4C),
            card: Color32::from_rgb(0xFA, 0xF6, 0xEE),
            track: Color32::from_rgb(0xDD, 0xD2, 0xBF),
            raised: Color32::WHITE,
            glass: Color32::from_rgba_unmultiplied(0xFB, 0xF7, 0xEF, 246),
        }
    }
}

/// egui widget colours for the whole app, matching the library look.
pub fn visuals(dark: bool) -> egui::Visuals {
    let l = look(dark);
    let mut v = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    v.panel_fill = l.panel;
    // Windows and menus float one step above the page: lighter by day, the panel at night.
    v.window_fill = if dark { l.panel } else { l.card };
    v.extreme_bg_color = l.panel2;
    v.faint_bg_color = l.panel2;
    v.selection.bg_fill = l.accent.gamma_multiply(0.85);
    v.selection.stroke = Stroke::new(1.0, l.ink);
    v.hyperlink_color = l.accent;
    v.override_text_color = Some(l.ink);
    v.window_corner_radius = CornerRadius::same(10);
    v.menu_corner_radius = CornerRadius::same(8);
    for w in [
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
    ] {
        w.corner_radius = CornerRadius::same(7);
    }
    v.widgets.inactive.weak_bg_fill = l.panel2;
    v.widgets.inactive.bg_fill = l.panel2;
    v.widgets.hovered.weak_bg_fill = l.line;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, l.line);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, l.ink);
    v.window_stroke = Stroke::new(1.0, l.line);
    v.slider_trailing_fill = true;
    v
}

// ---------------------------------------------------------------------------------------
// Background work: thumbnails and folder scans

enum Thumb {
    Loading,
    Ready(TextureHandle, u64),
    Missing,
}

/// Covers kept on the GPU at once (about 0.36 MB each); the least recently shown go first.
const MAX_THUMBS: usize = 600;

type ScanResult = rescan::Found;

/// A quick look at whether the library folders can be read (drive plugged in or not).
type PlaceCheck = (HashMap<PathBuf, presence::Place>, Vec<(PathBuf, PathBuf)>);

struct ThumbQueue {
    queue: Mutex<VecDeque<PathBuf>>,
    cv: Condvar,
    /// Covers being made right now (popped from the queue, not yet sent).
    busy: AtomicUsize,
}

/// PDFs waiting for the text-layer check, with counts for the progress line.
struct PdfQueue {
    queue: Mutex<VecDeque<PathBuf>>,
    cv: Condvar,
    done: AtomicUsize,
    total: AtomicUsize,
    /// Set when the app closes, so a long check stops at once.
    cancel: AtomicBool,
}

pub struct Background {
    thumbs: HashMap<PathBuf, Thumb>,
    q: Arc<ThumbQueue>,
    thumb_rx: Receiver<(PathBuf, Option<ColorImage>)>,
    scan_tx: Sender<ScanResult>,
    scan_rx: Receiver<ScanResult>,
    pub scanning: bool,
    place_tx: Sender<PlaceCheck>,
    place_rx: Receiver<PlaceCheck>,
    place_busy: bool,
    place_at: std::time::Instant,
    /// Drive letters in use at the last check: a new one may be a drive come back.
    drives: u32,
    thumb_dir: PathBuf,
    /// After a rescan: (books newly missing, books found moved), for a quiet notice.
    pub scan_news: Option<(usize, usize)>,
    pdfq: Arc<PdfQueue>,
    pdf_rx: Receiver<(PathBuf, Kind)>,
    frame: u64,
    /// When the app started; old covers are tidied once, a little after.
    born: std::time::Instant,
    pruned: bool,
}

impl Drop for Background {
    fn drop(&mut self) {
        self.pdfq.cancel.store(true, Ordering::Relaxed);
        self.pdfq.cv.notify_all();
    }
}

impl Background {
    pub fn new(ctx: &egui::Context) -> Self {
        let q = Arc::new(ThumbQueue {
            queue: Mutex::new(VecDeque::new()),
            cv: Condvar::new(),
            busy: AtomicUsize::new(0),
        });
        let (ttx, trx) = channel();
        let dir = settings::data_dir().join("thumbs");
        // Covers are mostly waiting for the disk; a few more hands help on a fast one.
        let workers = std::thread::available_parallelism()
            .map(|n| n.get() / 2)
            .unwrap_or(2)
            .clamp(2, 4);
        for i in 0..workers {
            let (q, tx, dir, ctx) = (q.clone(), ttx.clone(), dir.clone(), ctx.clone());
            std::thread::Builder::new()
                .name(format!("thumbs-{i}"))
                .spawn(move || {
                    loop {
                        let path = {
                            let mut g = q.queue.lock().unwrap();
                            loop {
                                // newest request first: those covers are on screen now
                                if let Some(p) = g.pop_back() {
                                    q.busy.fetch_add(1, Ordering::SeqCst);
                                    break p;
                                }
                                g = q.cv.wait(g).unwrap();
                            }
                        };
                        let img = load_thumb(&dir, &path);
                        let _ = tx.send((path, img));
                        q.busy.fetch_sub(1, Ordering::SeqCst);
                        ctx.request_repaint();
                    }
                })
                .expect("spawn thumbnail worker");
        }
        let (stx, srx) = channel();
        // One worker reads PDFs to tell picture books from text books. It used to run
        // inside the folder scan, which held back every new book until the last PDF was
        // read; now books appear at once and this catches up, with a progress line.
        let pdfq = Arc::new(PdfQueue {
            queue: Mutex::new(VecDeque::new()),
            cv: Condvar::new(),
            done: AtomicUsize::new(0),
            total: AtomicUsize::new(0),
            cancel: AtomicBool::new(false),
        });
        let (ptx, prx) = channel();
        {
            let (q, ctx) = (pdfq.clone(), ctx.clone());
            std::thread::Builder::new()
                .name("pdf-check".into())
                .spawn(move || {
                    loop {
                        let path = {
                            let mut g = q.queue.lock().unwrap();
                            loop {
                                if q.cancel.load(Ordering::Relaxed) {
                                    return;
                                }
                                if let Some(p) = g.pop_front() {
                                    break p;
                                }
                                g = q.cv.wait(g).unwrap();
                            }
                        };
                        let kind = library::pdf_kind(&path);
                        q.done.fetch_add(1, Ordering::SeqCst);
                        if ptx.send((path, kind)).is_err() {
                            return;
                        }
                        // a repaint per PDF is plenty: each takes milliseconds or more
                        ctx.request_repaint();
                    }
                })
                .expect("spawn pdf check worker");
        }
        let (place_tx, place_rx) = channel();
        Self {
            thumbs: HashMap::new(),
            q,
            thumb_rx: trx,
            scan_tx: stx,
            scan_rx: srx,
            scanning: false,
            place_tx,
            place_rx,
            place_busy: false,
            place_at: std::time::Instant::now(),
            drives: presence::drive_mask(),
            thumb_dir: settings::data_dir().join("thumbs"),
            scan_news: None,
            frame: 0,
            born: std::time::Instant::now(),
            pruned: false,
            pdfq,
            pdf_rx: prx,
        }
    }

    /// Queue PDFs for the background text-layer check.
    pub fn check_pdfs(&self, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        let mut g = self.pdfq.queue.lock().unwrap();
        // a fresh batch restarts the counter once the previous one is finished
        if g.is_empty()
            && self.pdfq.done.load(Ordering::SeqCst) >= self.pdfq.total.load(Ordering::SeqCst)
        {
            self.pdfq.done.store(0, Ordering::SeqCst);
            self.pdfq.total.store(0, Ordering::SeqCst);
        }
        let n = paths.len();
        g.extend(paths);
        self.pdfq.total.fetch_add(n, Ordering::SeqCst);
        self.pdfq.cv.notify_one();
    }

    /// PDFs checked so far and in all, while a check is running.
    pub fn pdf_progress(&self) -> Option<(usize, usize)> {
        let (d, t) = (
            self.pdfq.done.load(Ordering::SeqCst),
            self.pdfq.total.load(Ordering::SeqCst),
        );
        (d < t).then_some((d, t))
    }

    /// Covers still to be made.
    pub fn covers_pending(&self) -> usize {
        self.q.queue.lock().unwrap().len() + self.q.busy.load(Ordering::SeqCst)
    }

    /// Scan the library folders on a background thread. Checking which known books are
    /// gone from disk happens there too, so a slow or sleeping drive never stalls the UI.
    /// A folder that cannot be read (unplugged drive) is left alone: see `rescan`.
    pub fn rescan(&mut self, ctx: &egui::Context, store: &Store) {
        self.rescan_in(ctx, store, None);
    }

    /// Scan one folder of the library (a library folder or any folder inside one), or
    /// the whole library with `None`.
    pub fn rescan_in(&mut self, ctx: &egui::Context, store: &Store, dir: Option<&Path>) {
        if store.roots.is_empty() || self.scanning {
            return;
        }
        self.scanning = true;
        let input = match dir {
            Some(d) => rescan::Input::of_folder(store, d),
            None => rescan::Input::of(store),
        };
        let (tx, ctx) = (self.scan_tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(rescan::scan(input));
            ctx.request_repaint();
        });
    }

    /// While a library folder cannot be read, check every few seconds in the background
    /// whether it came back (a drive plugged in, under the same or another letter). Only
    /// those folders are looked at, so a sleeping drive is never woken; a folder that
    /// goes away is noticed by the next scan or when a book in it does not open.
    fn watch_places(&mut self, ctx: &egui::Context, store: &mut Store) -> bool {
        const EVERY: std::time::Duration = std::time::Duration::from_secs(4);
        let mut changed = false;
        while let Ok((places, moved)) = self.place_rx.try_recv() {
            self.place_busy = false;
            if self.scanning {
                continue; // the scan's own answer is newer
            }
            let back: Vec<PathBuf> = store
                .places
                .keys()
                .filter(|k| store.roots.contains(k) && !places.contains_key(*k))
                .cloned()
                .collect();
            for (k, v) in places {
                if store.places.insert(k, v) != Some(v) {
                    changed = true;
                }
            }
            if !back.is_empty() || !moved.is_empty() {
                // the scan sets the places afresh; until then the books stay greyed out
                self.rescan(ctx, store);
            }
        }
        let offline: Vec<PathBuf> = store
            .roots
            .iter()
            .filter(|r| store.places.contains_key(*r))
            .cloned()
            .collect();
        if offline.is_empty() || self.scanning {
            return changed;
        }
        if !self.place_busy && self.place_at.elapsed() >= EVERY {
            self.place_busy = true;
            self.place_at = std::time::Instant::now();
            let mask = presence::drive_mask();
            let look = mask != self.drives;
            self.drives = mask;
            let serials = store.root_serials.clone();
            let (tx, ctx2) = (self.place_tx.clone(), ctx.clone());
            std::thread::spawn(move || {
                let _ = tx.send(rescan::check_places(&offline, &serials, look));
                ctx2.request_repaint();
            });
        }
        ctx.request_repaint_after(EVERY);
        if changed {
            store.touch();
        }
        changed
    }

    /// Books that moved keep their covers: rename the cached pictures.
    pub fn move_covers(&mut self, renamed: &[(PathBuf, PathBuf)]) {
        if renamed.is_empty() {
            return;
        }
        let dir = self.thumb_dir.clone();
        let pairs = renamed.to_vec();
        for (o, _) in &pairs {
            self.thumbs.remove(o);
        }
        std::thread::spawn(move || {
            for (o, n) in pairs {
                let (from, to) = (
                    dir.join(library::thumb_name(&o)),
                    dir.join(library::thumb_name(&n)),
                );
                if from.is_file() && !to.exists() {
                    let _ = std::fs::rename(from, to);
                }
            }
        });
    }

    /// Apply finished background work. Returns true if the library changed.
    pub fn pump(&mut self, ctx: &egui::Context, store: &mut Store) -> bool {
        self.frame += 1;
        while let Ok((path, img)) = self.thumb_rx.try_recv() {
            let state = match img {
                Some(img) => Thumb::Ready(
                    ctx.load_texture(
                        format!("thumb:{}", path.display()),
                        img,
                        egui::TextureOptions::LINEAR,
                    ),
                    self.frame,
                ),
                None => Thumb::Missing,
            };
            self.thumbs.insert(path, state);
        }
        self.evict();
        let mut changed = false;
        changed |= self.watch_places(ctx, store);
        while let Ok(r) = self.scan_rx.try_recv() {
            self.scanning = false;
            let m = rescan::merge(store, r);
            changed |= m.changed;
            self.move_covers(&m.renamed);
            if m.newly_missing > 0 || m.relinked > 0 {
                self.scan_news = Some((m.newly_missing, m.relinked));
            }
            let unchecked: Vec<PathBuf> = store
                .entries
                .iter()
                .filter(|e| {
                    source::has_ext(&e.path.to_string_lossy(), source::PDF_EXTS)
                        && !store.pdf_checked.contains(&e.path)
                })
                .map(|e| e.path.clone())
                .filter(|p| !self.pdfq.queue.lock().unwrap().contains(p))
                .collect();
            self.check_pdfs(unchecked);
        }
        let mut kinds = false;
        while let Ok((path, kind)) = self.pdf_rx.try_recv() {
            if let Some(e) = store.entries.iter_mut().find(|e| e.path == path)
                && e.kind != kind
            {
                e.kind = kind;
                kinds = true;
            }
            store.pdf_checked.insert(path);
            changed = true;
        }
        if kinds {
            store.regroup();
        }
        self.prune_covers(ctx, store);
        changed
    }

    /// Once per run, when the start-up scan is done and the app has settled, delete the
    /// cached covers of books that are no longer in the library (folder taken out, file
    /// gone). Off the UI thread; only the app's own cover files are touched.
    fn prune_covers(&mut self, ctx: &egui::Context, store: &Store) {
        const SETTLE: std::time::Duration = std::time::Duration::from_secs(20);
        if self.pruned || self.scanning {
            return;
        }
        let waited = self.born.elapsed();
        if waited < SETTLE {
            // an idle window draws no frames: ask for one when it is time
            ctx.request_repaint_after(SETTLE - waited);
            return;
        }
        self.pruned = true;
        // An empty library may be one that failed to load: never wipe the covers then.
        if store.entries.is_empty() {
            return;
        }
        let keep: std::collections::HashSet<String> = store
            .entries
            .iter()
            .map(|e| library::thumb_name(&e.path))
            .collect();
        // a cover written from now on belongs to a book just added: leave it
        let cutoff = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
        let dir = self.thumb_dir.clone();
        let _ = std::thread::Builder::new()
            .name("thumb-prune".into())
            .spawn(move || {
                library::prune_thumbs(&dir, &keep, cutoff);
            });
    }

    /// Drop the covers shown longest ago once too many are loaded.
    fn evict(&mut self) {
        let ready = self
            .thumbs
            .values()
            .filter(|t| matches!(t, Thumb::Ready(..)))
            .count();
        if ready <= MAX_THUMBS {
            return;
        }
        let mut ages: Vec<(u64, PathBuf)> = self
            .thumbs
            .iter()
            .filter_map(|(p, t)| match t {
                Thumb::Ready(_, used) => Some((*used, p.clone())),
                _ => None,
            })
            .collect();
        ages.sort_unstable_by_key(|(u, _)| *u);
        for (_, p) in ages.into_iter().take(ready - MAX_THUMBS * 3 / 4) {
            self.thumbs.remove(&p);
        }
    }

    fn thumb(&mut self, path: &Path) -> Option<&TextureHandle> {
        if !self.thumbs.contains_key(path) {
            self.thumbs.insert(path.to_path_buf(), Thumb::Loading);
            self.q.queue.lock().unwrap().push_back(path.to_path_buf());
            self.q.cv.notify_one();
        }
        let frame = self.frame;
        match self.thumbs.get_mut(path) {
            Some(Thumb::Ready(t, used)) => {
                *used = frame;
                Some(t)
            }
            _ => None,
        }
    }
}

fn load_thumb(dir: &Path, book: &Path) -> Option<ColorImage> {
    let file = dir.join(library::thumb_name(book));
    let bytes = match std::fs::read(&file) {
        Ok(b) => b,
        Err(_) => {
            let b = library::make_thumbnail(book, 360)?;
            let _ = std::fs::create_dir_all(dir);
            let _ = std::fs::write(&file, &b);
            b
        }
    };
    let img = image::load_from_memory(&bytes).ok()?.into_rgba8();
    Some(ColorImage::from_rgba_unmultiplied(
        [img.width() as usize, img.height() as usize],
        img.as_raw(),
    ))
}

/// Bookcloth colours for covers drawn in place of a missing picture: deep, slightly greyed
/// tones that sit well on both the graphite and the paper shelf, so a row of them reads
/// like a shelf of hardbacks rather than a row of app tiles.
const CLOTH: [(u8, u8, u8); 12] = [
    (0x6B, 0x2D, 0x30), // oxblood
    (0x2F, 0x4B, 0x3C), // forest
    (0x27, 0x38, 0x52), // navy
    (0x86, 0x66, 0x30), // ochre
    (0x2D, 0x53, 0x58), // teal
    (0x52, 0x35, 0x4E), // plum
    (0x3B, 0x3B, 0x40), // charcoal
    (0x58, 0x5C, 0x3B), // olive
    (0x87, 0x47, 0x2E), // rust
    (0x47, 0x5A, 0x74), // slate blue
    (0x6A, 0x3E, 0x2A), // tobacco
    (0x3E, 0x4F, 0x5E), // steel
];
/// Foil for the title and rules, like gilt on cloth.
const FOIL: Color32 = Color32::from_rgb(0xEE, 0xE2, 0xC4);

/// The same series always gets the same cloth, so its volumes look like a set. Each hue
/// comes in a deep and a lighter tone: 24 cloths, so neighbours rarely match.
fn cloth(key: &str) -> Color32 {
    let h = key
        .bytes()
        .fold(2166136261u32, |a, b| (a ^ b as u32).wrapping_mul(16777619));
    let n = CLOTH.len() as u32;
    let (r, g, b) = CLOTH[(h % n) as usize];
    let base = Color32::from_rgb(r, g, b);
    if (h / n) % 2 == 1 {
        shade(base, 1.28)
    } else {
        base
    }
}

fn shade(c: Color32, f: f32) -> Color32 {
    let m = |v: u8| (v as f32 * f).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgb(m(c.r()), m(c.g()), m(c.b()))
}

fn gradient_rect(painter: &egui::Painter, rect: Rect, top: Color32, bottom: Color32) {
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), top);
    mesh.colored_vertex(rect.right_top(), top);
    mesh.colored_vertex(rect.left_bottom(), bottom);
    mesh.colored_vertex(rect.right_bottom(), bottom);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 2, 3);
    painter.add(mesh);
}

/// A cloth-bound cover for a book without a picture: series title in foil, a small
/// ornament, the volume number, and the format at the foot, inside a double gilt rule.
fn paint_placeholder(p: &egui::Painter, rect: Rect, e: &Entry, is_pdf: bool) {
    let key = if e.group.is_empty() {
        &e.title
    } else {
        &e.group
    };
    let base = cloth(key);
    gradient_rect(p, rect, shade(base, 1.12), shade(base, 0.82));
    let w = rect.width();
    // linen weave: faint threads both ways
    let step = (w / 46.0).max(3.0);
    let mut y = rect.top() + step / 2.0;
    while y < rect.bottom() {
        p.line_segment(
            [pos2(rect.left(), y), pos2(rect.right(), y)],
            Stroke::new(1.0, Color32::from_white_alpha(5)),
        );
        y += step;
    }
    let mut x = rect.left() + step / 2.0;
    while x < rect.right() {
        p.line_segment(
            [pos2(x, rect.top()), pos2(x, rect.bottom())],
            Stroke::new(1.0, Color32::from_black_alpha(9)),
        );
        x += step;
    }
    // hinge groove next to the spine, as on a hardback
    let hinge = rect.left() + w * 0.1;
    p.line_segment(
        [pos2(hinge, rect.top()), pos2(hinge, rect.bottom())],
        Stroke::new(1.5, Color32::from_black_alpha(55)),
    );
    p.line_segment(
        [
            pos2(hinge + 1.5, rect.top()),
            pos2(hinge + 1.5, rect.bottom()),
        ],
        Stroke::new(1.0, Color32::from_white_alpha(14)),
    );
    // double gilt rule on the board (right of the hinge)
    let board = Rect::from_min_max(pos2(hinge + 2.0, rect.top()), rect.max);
    let pad = (w * 0.07).max(6.0);
    let outer = board.shrink(pad);
    let inner = outer.shrink(3.0);
    let foil = |a: f32| FOIL.gamma_multiply(a);
    p.rect_stroke(
        outer,
        CornerRadius::ZERO,
        Stroke::new(1.0, foil(0.55)),
        egui::StrokeKind::Middle,
    );
    p.rect_stroke(
        inner,
        CornerRadius::ZERO,
        Stroke::new(0.8, foil(0.3)),
        egui::StrokeKind::Middle,
    );

    // title: the series name (the volume has its own line), centred, up to four lines
    let title = if e.series.trim().is_empty() || e.volume.is_none() {
        e.title.as_str()
    } else {
        e.series.as_str()
    };
    let size = (w * 0.12).clamp(11.0, 19.0);
    let font = FontId::new(size, egui::FontFamily::Name(crate::text_view::COVER.into()));
    let mut job =
        egui::text::LayoutJob::simple(title.to_string(), font, foil(0.95), inner.width() - 10.0);
    job.halign = egui::Align::Center;
    job.wrap.max_rows = 4;
    job.wrap.break_anywhere = false;
    let galley = p.layout_job(job);
    let top = inner.top() + inner.height() * 0.16;
    let cx = inner.center().x;
    p.galley(
        pos2(cx, top + 1.0),
        galley.clone(),
        Color32::from_black_alpha(70),
    );
    p.galley(pos2(cx, top), galley.clone(), foil(0.95));
    // ornament: a small lozenge between two short rules
    let oy = top + galley.size().y + size * 0.9;
    let r = (w * 0.018).max(2.0);
    p.add(egui::Shape::convex_polygon(
        vec![
            pos2(cx, oy - r),
            pos2(cx + r, oy),
            pos2(cx, oy + r),
            pos2(cx - r, oy),
        ],
        foil(0.7),
        Stroke::NONE,
    ));
    for s in [-1.0, 1.0] {
        p.line_segment(
            [
                pos2(cx + s * (r + 3.0), oy),
                pos2(cx + s * (r + 3.0 + w * 0.12), oy),
            ],
            Stroke::new(0.8, foil(0.55)),
        );
    }
    // volume number, set large in the lower half
    if let Some(v) = e.volume {
        let vy = inner.top() + inner.height() * 0.66;
        p.text(
            pos2(cx, vy),
            Align2::CENTER_CENTER,
            v.to_string(),
            FontId::new(
                (w * 0.2).clamp(14.0, 30.0),
                egui::FontFamily::Name(crate::text_view::COVER.into()),
            ),
            foil(0.85),
        );
    }
    // format at the foot, letter-spaced
    let fmt = if is_pdf {
        "P D F"
    } else if e.kind == Kind::Novel {
        "N O V E L"
    } else {
        "C O M I C"
    };
    p.text(
        pos2(cx, inner.bottom() - 7.0),
        Align2::CENTER_BOTTOM,
        fmt,
        FontId::proportional((w * 0.055).clamp(7.5, 9.5)),
        foil(0.55),
    );
}

/// Paint a book cover with a soft shadow and a spine highlight.
fn paint_cover(ui: &egui::Ui, bg: &mut Background, rect: Rect, e: &Entry, l: &Look) {
    let p = ui.painter();
    // shadow
    for i in 1..=6 {
        let f = i as f32;
        p.rect_filled(
            rect.translate(vec2(0.0, f * 1.4)).expand(f * 0.6),
            CornerRadius::same(6),
            Color32::from_black_alpha((26.0 / f) as u8),
        );
    }
    let is_pdf = source::has_ext(&e.path.to_string_lossy(), source::PDF_EXTS);
    let tex = if e.kind == Kind::Comic || is_pdf {
        bg.thumb(&e.path).cloned()
    } else {
        None
    };
    match tex {
        Some(t) => {
            // cover-fit the thumbnail into the slot
            let [tw, th] = t.resolution();
            let (tw, th) = (tw as f32, th as f32);
            let slot = rect.width() / rect.height();
            let img = tw / th;
            let uv = if img > slot {
                let w = slot / img;
                // manga covers sit on the right of a wide scan
                Rect::from_min_max(pos2(1.0 - w, 0.0), pos2(1.0, 1.0))
            } else {
                let h = img / slot;
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, h))
            };
            p.image(t.id(), rect, uv, Color32::WHITE);
        }
        None => paint_placeholder(p, rect, e, is_pdf),
    }
    // spine shading + page edge highlight, like a real book
    let spine = Rect::from_min_size(rect.min, vec2(rect.width() * 0.06, rect.height()));
    p.rect_filled(spine, CornerRadius::ZERO, Color32::from_black_alpha(40));
    p.line_segment(
        [
            rect.left_top() + vec2(rect.width() * 0.06, 0.0),
            rect.left_bottom() + vec2(rect.width() * 0.06, 0.0),
        ],
        Stroke::new(1.0, Color32::from_white_alpha(28)),
    );
    p.rect_stroke(
        rect,
        CornerRadius::same(3),
        Stroke::new(1.0, l.line.gamma_multiply(0.6)),
        egui::StrokeKind::Inside,
    );
}

/// A book that cannot be opened now: greyed out, with why ("연결 안 됨", "폴더 없음",
/// "찾을 수 없음") along the bottom of the cover.
fn paint_away(
    p: &egui::Painter,
    rect: Rect,
    place: Option<presence::Place>,
    missing: bool,
    l: &Look,
) {
    let text = match place {
        Some(presence::Place::Unplugged) => t("lib.unplugged"),
        Some(presence::Place::FolderGone) => t("lib.folder_gone"),
        _ if missing => t("lib.note_missing"),
        _ => return,
    };
    p.rect_filled(rect, CornerRadius::same(3), l.bg.gamma_multiply(0.62));
    let galley = p.layout(
        text.to_string(),
        FontId::proportional(10.5),
        Color32::WHITE,
        rect.width() - 12.0,
    );
    let band = Rect::from_min_max(
        pos2(rect.left(), rect.bottom() - galley.size().y - 10.0),
        rect.right_bottom(),
    );
    p.rect_filled(band, CornerRadius::same(3), Color32::from_black_alpha(170));
    p.galley(
        pos2(rect.center().x - galley.size().x / 2.0, band.top() + 5.0),
        galley,
        Color32::WHITE,
    );
}

fn progress_bar(p: &egui::Painter, rect: Rect, f: f32, l: &Look) {
    p.rect_filled(rect, CornerRadius::same(2), l.track);
    if f > 0.0 {
        let mut r = rect;
        r.set_width(rect.width() * f.clamp(0.0, 1.0));
        p.rect_filled(r, CornerRadius::same(2), l.accent);
    }
}

fn badge(p: &egui::Painter, anchor: Pos2, text: String, fill: Color32, right: bool) {
    let galley = p.layout_no_wrap(text, FontId::proportional(11.0), Color32::WHITE);
    let size = galley.size() + vec2(14.0, 6.0);
    let min = if right {
        anchor - vec2(size.x, 0.0)
    } else {
        anchor
    };
    let r = Rect::from_min_size(min, size);
    p.rect_filled(r, CornerRadius::same(255), fill);
    p.galley(r.min + vec2(7.0, 3.0), galley, Color32::WHITE);
}

// ---------------------------------------------------------------------------------------
// View state

pub enum Action {
    Open(PathBuf),
    /// Open a bookmark: comic page or text offset.
    OpenAt(PathBuf, usize, usize),
    AddRoot,
    RemoveRoot(PathBuf),
    /// Move a library folder up (-1) or down (+1) in the list.
    MoveRoot(PathBuf, isize),
    ExcludeFolder(PathBuf),
    Rescan,
    /// Look for new and gone books in one folder only.
    RescanFolder(PathBuf),
    OpenFile,
    Theme(UiTheme),
    Language(Option<String>),
    Settings,
    Hide(Vec<PathBuf>, bool),
    Queue(Vec<PathBuf>, bool),
    QueueOrder(Vec<PathBuf>),
    Rate(Vec<PathBuf>, u8),
    RateSeries(String, u8),
    MarkRead(Vec<PathBuf>, bool),
    OffContinue(PathBuf),
    /// Put books into a stack (group, series name); an empty group takes them out.
    SetSeries(Vec<PathBuf>, String, String),
    VolumeOrder(String, Vec<PathBuf>),
    Reveal(PathBuf),
    /// Open a folder of the tree in Explorer.
    OpenFolder(PathBuf),
    RemoveBookmark(usize),
    SaveUi(LibraryUi),
    /// Book information (AI Smart 도서 정보).
    Meta(MetaAct),
    /// "기록 지우기": forget books gone from disk, with every record about them.
    Forget(Vec<PathBuf>),
    /// Take a library folder out of the library and forget every record under it.
    ForgetRoot(PathBuf),
    /// A library folder now lives somewhere else: pick where, records follow.
    Relocate(PathBuf),
}

/// A cover being dragged to a new place (보기 예약, volumes of a series).
struct Drag {
    /// Paths being moved (the dragged book, or the whole selection it belongs to).
    moving: Vec<PathBuf>,
    /// Insertion index among the page's items.
    to: Option<usize>,
}

struct MergeDialog {
    books: Vec<PathBuf>,
    search: String,
}

pub struct LibraryView {
    pub q: Query,
    index: Index,
    page: Page,
    page_key: Option<(u64, Query)>,
    /// Selected books, by path. A stack is selected when all its volumes are.
    selected: HashSet<PathBuf>,
    /// Item index of the last plain or Ctrl click, for Shift+click ranges.
    anchor: Option<usize>,
    drag: Option<Drag>,
    merge: Option<MergeDialog>,
    ui_state: LibraryUi,
    ui_loaded: bool,
    /// The book information window, when open.
    info: Option<meta_view::InfoWin>,
    /// (library rev, series without information) for the offer card.
    offer_count: (u64, usize),
    /// A folder opened from Explorer: once its books are on the shelf, open the series
    /// if they form just one.
    focus: Option<PathBuf>,
    /// A "기록 지우기" button clicked once: the second click (same id) forgets.
    confirm: Option<String>,
}

impl LibraryView {
    pub fn new() -> Self {
        Self {
            q: Query::default(),
            index: Index::default(),
            page: Page::default(),
            page_key: None,
            selected: HashSet::new(),
            anchor: None,
            drag: None,
            merge: None,
            ui_state: LibraryUi::default(),
            ui_loaded: false,
            info: None,
            offer_count: (u64::MAX, 0),
            focus: None,
            confirm: None,
        }
    }

    /// Show the books under a folder (opened from Explorer or dropped on the window).
    pub fn focus_folder(&mut self, folder: &Path) {
        self.go(Shelf::Folder(folder.to_path_buf()));
        self.q.search.clear();
        self.q.format = Format::Any;
        self.focus = Some(folder.to_path_buf());
    }

    /// Go to a shelf from elsewhere (a notice's button).
    pub fn show(&mut self, shelf: Shelf) {
        self.go(shelf);
    }

    /// A button that forgets something: the first click asks ("정말 …?") in its own
    /// label, the second does it. No dialog. Returns true on the second click.
    fn confirm_button(
        &mut self,
        ui: &mut egui::Ui,
        id: &str,
        label: &str,
        ask: &str,
        l: &Look,
    ) -> bool {
        let asking = self.confirm.as_deref() == Some(id);
        let text = if asking {
            egui::RichText::new(ask).color(Color32::WHITE)
        } else {
            egui::RichText::new(label)
        };
        let mut b = egui::Button::new(text);
        if asking {
            b = b.fill(l.accent);
        }
        let resp = ui.add(b);
        if resp.clicked() {
            if asking {
                self.confirm = None;
                return true;
            }
            self.confirm = Some(id.to_string());
        } else if asking && ui.input(|i| i.pointer.any_click()) && !resp.hovered() {
            self.confirm = None; // clicked elsewhere: never mind
        }
        false
    }

    /// Go to a shelf (from the sidebar): leaves any series and clears the selection.
    fn go(&mut self, shelf: Shelf) {
        self.focus = None;
        self.q.shelf = shelf;
        self.q.series = None;
        self.selected.clear();
        self.anchor = None;
    }

    /// Recompute the shelf only when the library or the query changed.
    fn refresh(&mut self, store: &Store) {
        if self.index.stale(store) {
            self.index = Index::build(store);
            self.page_key = None;
            // books that left the library leave the selection
            if !self.selected.is_empty() {
                let known: HashSet<&Path> =
                    store.entries.iter().map(|e| e.path.as_path()).collect();
                self.selected.retain(|p| known.contains(p.as_path()));
            }
        }
        let key = (store.rev, self.q.clone());
        if self.page_key.as_ref() != Some(&key) {
            self.page = shelf::page(store, &self.index, &self.q);
            self.page_key = Some(key);
            // a folder that holds one series opens it, as soon as its books are known
            if self.focus.is_some() && !self.page.items.is_empty() {
                self.focus = None;
                if let [only] = self.page.items.as_slice()
                    && only.group.is_some()
                {
                    self.q.series = only.group.clone();
                    self.refresh(store);
                }
            }
        }
    }

    fn item_selected(&self, store: &Store, it: &Item) -> bool {
        !self.selected.is_empty()
            && it
                .books
                .iter()
                .all(|&i| self.selected.contains(&store.entries[i].path))
    }

    /// What a menu or key acts on: the selection if `it` is part of it, else `it`.
    fn targets(&self, store: &Store, it: &Item) -> Vec<PathBuf> {
        if self.item_selected(store, it) {
            let mut v: Vec<PathBuf> = self.selected.iter().cloned().collect();
            v.sort();
            v
        } else {
            shelf::paths(store, &[it])
        }
    }

    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        store: &Store,
        bg: &mut Background,
        dark: bool,
    ) -> Vec<Action> {
        if !self.ui_loaded {
            self.ui_state = store.library_ui.clone();
            self.ui_loaded = true;
        }
        self.refresh(store);
        let l = look(dark);
        let mut out = Vec::new();
        let ui_before = self.ui_state.clone();
        self.sidebar(ui, store, bg, &l, &mut out);
        self.main(ui, store, bg, &l, &mut out);
        self.dialogs(ui.ctx(), store, &l, &mut out);
        if self.ui_state != ui_before {
            out.push(Action::SaveUi(self.ui_state.clone()));
        }
        out
    }

    // ------------------------------------------------------------------ sidebar

    fn sidebar(
        &mut self,
        ui: &mut egui::Ui,
        store: &Store,
        bg: &Background,
        l: &Look,
        out: &mut Vec<Action>,
    ) {
        egui::Panel::left("lib-side")
            .resizable(false)
            .exact_size(232.0)
            .frame(egui::Frame::NONE.fill(l.panel))
            .show(ui, |ui| {
                // footer first (bottom-up), so the shelves scroll above it
                egui::Panel::bottom("lib-side-foot")
                    .frame(
                        egui::Frame::NONE
                            .fill(l.panel)
                            .inner_margin(egui::Margin::symmetric(16, 10)),
                    )
                    .show(ui, |ui| {
                        Self::meta_footer(ui, store, l);
                        // Background work, so the library never looks stuck while it
                        // finds books, reads new PDFs or makes covers.
                        let covers = bg.covers_pending();
                        let status = if bg.scanning {
                            Some(t("lib.scanning").to_string())
                        } else if let Some((done, total)) = bg.pdf_progress() {
                            Some(tf(
                                "lib.checking_pdfs",
                                &[&done.to_string(), &total.to_string()],
                            ))
                        } else if covers > 0 {
                            Some(tf("lib.making_covers", &[&covers.to_string()]))
                        } else {
                            None
                        };
                        if let Some(status) = status {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label(egui::RichText::new(status).color(l.dim).size(12.0));
                            });
                        }
                        ui.label(
                            egui::RichText::new(concat!(
                                "v",
                                env!("CARGO_PKG_VERSION"),
                                " · ",
                                env!("CARGO_PKG_AUTHORS")
                            ))
                            .color(l.dim)
                            .size(11.0),
                        );
                    });
                egui::ScrollArea::vertical()
                    .id_salt("lib-side-scroll")
                    .auto_shrink(false)
                    .show(ui, |ui| {
                        egui::Frame::NONE
                            .inner_margin(egui::Margin {
                                left: 12,
                                right: 12,
                                top: 16,
                                bottom: 12,
                            })
                            .show(ui, |ui| self.sidebar_body(ui, store, l, out));
                    });
            });
    }

    fn sidebar_body(&mut self, ui: &mut egui::Ui, store: &Store, l: &Look, out: &mut Vec<Action>) {
        ui.spacing_mut().item_spacing.y = 2.0;
        let nav = |this: &mut Self, ui: &mut egui::Ui, s: Shelf, label: &str| {
            let on = this.q.shelf == s && this.q.series.is_none();
            let n = this.index.count(&s);
            let icon = shelf_icon(&s);
            if nav_item(ui, label, Some(n), on, 0.0, None, icon, l).clicked() {
                this.go(s);
            }
        };
        nav(self, ui, Shelf::All, t("lib.all"));
        nav(self, ui, Shelf::Reading, t("lib.reading"));
        nav(self, ui, Shelf::Unread, t("lib.unread"));
        nav(self, ui, Shelf::Finished, t("lib.finished"));
        if self.index.count(&Shelf::Tidy) > 0 {
            nav(self, ui, Shelf::Tidy, t("lib.tidy"));
        }
        nav(self, ui, Shelf::Hidden, t("lib.hidden"));

        if self.fold(ui, "lists", t("lib.my_lists"), l) {
            nav(self, ui, Shelf::Queue, t("lib.queue"));
            nav(self, ui, Shelf::Bookmarks, t("lib.bookmarks"));
            nav(self, ui, Shelf::Recent, t("lib.recent"));
            nav(self, ui, Shelf::NewVolumes, t("lib.new_volumes"));
            if self.index.count(&Shelf::Review) > 0 {
                nav(self, ui, Shelf::Review, t("lib.review"));
            }
        }

        self.meta_sidebar(ui, l);

        if self.fold(ui, "folders", t("lib.folders"), l) {
            let folders = self.index.folders.clone();
            // a node shows when every folder above it is open
            let mut shown_up_to: usize = usize::MAX; // depth below which nodes are hidden
            let mut root: Option<PathBuf> = None;
            for f in &folders {
                if f.depth == 0 {
                    root = Some(f.path.clone());
                    shown_up_to = usize::MAX;
                } else if f.depth > shown_up_to {
                    continue;
                } else {
                    shown_up_to = usize::MAX;
                }
                let open = if f.depth == 0 {
                    !self.ui_state.closed_roots.contains(&f.path)
                } else {
                    self.ui_state.open_folders.contains(&f.path)
                };
                if f.has_children && !open {
                    shown_up_to = f.depth;
                }
                let s = Shelf::Folder(f.path.clone());
                let on = self.q.shelf == s && self.q.series.is_none();
                let twisty = f.has_children.then_some(open);
                let icon = if f.has_children && open {
                    icons::FOLDER_OPEN
                } else {
                    icons::FOLDER
                };
                let away = (f.depth == 0)
                    .then(|| store.places.get(&f.path).copied())
                    .flatten();
                let label = match away {
                    Some(presence::Place::Unplugged) => {
                        format!("{} · {}", f.name, t("lib.unplugged"))
                    }
                    Some(presence::Place::FolderGone) => {
                        format!("{} · {}", f.name, t("lib.folder_gone"))
                    }
                    _ => f.name.clone(),
                };
                let resp = nav_item(
                    ui,
                    &label,
                    Some(f.count),
                    on,
                    f.depth as f32 * 12.0,
                    twisty,
                    icon,
                    l,
                )
                .on_hover_text(f.path.display().to_string());
                // the triangle toggles; the name opens the folder's shelf
                let toggle = twisty.is_some()
                    && resp.clicked()
                    && resp
                        .interact_pointer_pos()
                        .is_some_and(|p| p.x < resp.rect.left() + f.depth as f32 * 12.0 + 24.0);
                if toggle {
                    if f.depth == 0 {
                        flip(&mut self.ui_state.closed_roots, &f.path);
                    } else {
                        flip(&mut self.ui_state.open_folders, &f.path);
                    }
                } else if resp.clicked() {
                    self.go(s);
                }
                let is_root = f.depth == 0;
                let path = f.path.clone();
                let root_path = root.clone();
                let count = f.count;
                let at = store.roots.iter().position(|r| r == &f.path);
                let (can_up, can_down) = match at {
                    Some(i) => (i > 0, i + 1 < store.roots.len()),
                    None => (false, false),
                };
                resp.context_menu(|ui| {
                    // 다시 찾기 on any folder looks in that folder only: quicker on a big drive
                    if ui.button(t("lib.rescan")).clicked() {
                        out.push(Action::RescanFolder(path.clone()));
                        ui.close();
                    }
                    if is_root {
                        if can_up && ui.button(t("lib.move_up")).clicked() {
                            out.push(Action::MoveRoot(path.clone(), -1));
                            ui.close();
                        }
                        if can_down && ui.button(t("lib.move_down")).clicked() {
                            out.push(Action::MoveRoot(path.clone(), 1));
                            ui.close();
                        }
                        if can_up || can_down {
                            ui.separator();
                        }
                        if ui
                            .button(t("lib.relocate"))
                            .on_hover_text(t("lib.relocate_tip"))
                            .clicked()
                        {
                            out.push(Action::Relocate(path.clone()));
                            ui.close();
                        }
                        if ui
                            .button(t("lib.remove_folder"))
                            .on_hover_text(t("lib.remove_folder_tip"))
                            .clicked()
                        {
                            out.push(Action::RemoveRoot(path.clone()));
                            ui.close();
                        }
                        let n = count.to_string();
                        let id = format!("forget-root:{}", path.display());
                        if self.confirm_button(
                            ui,
                            &id,
                            &tf("lib.forget_root", &[&n]),
                            &tf("lib.forget_confirm", &[&n]),
                            l,
                        ) {
                            out.push(Action::ForgetRoot(path.clone()));
                            ui.close();
                        }
                    } else if root_path.is_some() && ui.button(t("lib.exclude_folder")).clicked() {
                        out.push(Action::ExcludeFolder(path.clone()));
                        ui.close();
                    }
                    if ui.button(t("lib.reveal")).clicked() {
                        out.push(Action::OpenFolder(path.clone()));
                        ui.close();
                    }
                });
            }
            ui.add_space(4.0);
            if add_row(ui, t("lib.add_folder"), l).clicked() {
                out.push(Action::AddRoot);
            }
            if !store.excluded.is_empty() {
                ui.label(
                    egui::RichText::new(tf("lib.excluded_n", &[&store.excluded.len().to_string()]))
                        .size(11.0)
                        .color(l.dim),
                )
                .on_hover_text(
                    store
                        .excluded
                        .iter()
                        .map(|p| p.display().to_string())
                        .collect::<Vec<_>>()
                        .join("\n"),
                );
            }
        }
    }

    /// A foldable sidebar section header. Returns whether it is open.
    fn fold(&mut self, ui: &mut egui::Ui, id: &str, label: &str, l: &Look) -> bool {
        ui.add_space(14.0);
        let open = !self.ui_state.collapsed.iter().any(|c| c == id);
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::click());
        let p = ui.painter();
        p.text(
            rect.left_center() + vec2(8.0, 0.0),
            Align2::LEFT_CENTER,
            label,
            FontId::proportional(12.0),
            l.dim,
        );
        ui_kit::paint_icon(
            p,
            if open {
                icons::CHEVRON_DOWN
            } else {
                icons::CHEVRON_RIGHT
            },
            Rect::from_center_size(rect.right_center() - vec2(14.0, 0.0), vec2(12.0, 12.0)),
            if resp.hovered() { l.ink } else { l.dim },
        );
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if resp.clicked() {
            if open {
                self.ui_state.collapsed.push(id.to_string());
            } else {
                self.ui_state.collapsed.retain(|c| c != id);
            }
        }
        ui.add_space(2.0);
        open
    }

    // ------------------------------------------------------------------ main area

    fn main(
        &mut self,
        ui: &mut egui::Ui,
        store: &Store,
        bg: &mut Background,
        l: &Look,
        out: &mut Vec<Action>,
    ) {
        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(l.bg)
                    .inner_margin(egui::Margin::symmetric(28, 20)),
            )
            .show(ui, |ui| {
                self.top_bar(ui, store, l, out);
                ui.add_space(14.0);
                if store.entries.is_empty() {
                    empty_state(ui, l, out);
                    return;
                }
                self.keys(ui, store, out);
                if !self.selected.is_empty() {
                    self.selection_bar(ui, store, l, out);
                    ui.add_space(10.0);
                }
                egui::ScrollArea::vertical()
                    .id_salt((
                        "lib-main",
                        format!("{:?}", self.q.shelf),
                        self.q.series.clone(),
                    ))
                    .auto_shrink(false)
                    .show(ui, |ui| {
                        if self.q.shelf == Shelf::Bookmarks && self.q.series.is_none() {
                            self.bookmarks(ui, store, bg, l, out);
                            return;
                        }
                        self.meta_offer(ui, store, l, out);
                        self.title_row(ui, store, l, out);
                        if !self.page.reading.is_empty() || !self.page.up_next.is_empty() {
                            self.continue_row(ui, store, bg, l, out);
                        }
                        if self.page.items.is_empty() {
                            ui.add_space(30.0);
                            ui.label(
                                egui::RichText::new(t("lib.nothing_here"))
                                    .color(l.dim)
                                    .size(14.0),
                            );
                            return;
                        }
                        self.grid(ui, store, bg, l, out);
                    });
            });
    }

    fn top_bar(&mut self, ui: &mut egui::Ui, store: &Store, l: &Look, out: &mut Vec<Action>) {
        ui.horizontal(|ui| {
            let w = (ui.available_width() - 680.0).clamp(140.0, 340.0);
            let r = ui.add(
                egui::TextEdit::singleline(&mut self.q.search)
                    .hint_text(t("lib.search"))
                    .desired_width(w)
                    .margin(egui::Margin {
                        left: 32,
                        right: 10,
                        top: 7,
                        bottom: 7,
                    }),
            );
            ui_kit::paint_icon(
                ui.painter(),
                icons::SEARCH,
                Rect::from_min_size(
                    pos2(r.rect.left() + 10.0, r.rect.center().y - 7.5),
                    vec2(15.0, 15.0),
                ),
                l.dim,
            );
            if r.changed() {
                self.anchor = None;
            }
            ui.add_space(6.0);
            let mut f = self.q.format;
            if crate::ui_kit::segmented(
                ui,
                &mut f,
                &[
                    (Format::Any, t("lib.fmt_all")),
                    (Format::Image, t("lib.fmt_image")),
                    (Format::Text, t("lib.fmt_text")),
                ],
            ) {
                self.q.format = f;
            }
            ui.add_space(6.0);
            let sort_name = |s: Sort| match s {
                Sort::Recent => t("lib.sort_recent"),
                Sort::Title => t("lib.sort_title"),
                Sort::Added => t("lib.sort_added"),
                Sort::Rating => t("lib.sort_rating"),
            };
            let fixed_order = self.page.reorderable || self.q.shelf == Shelf::Queue;
            ui.add_enabled_ui(!fixed_order, |ui| {
                egui::ComboBox::from_id_salt("lib-sort")
                    .selected_text(if fixed_order {
                        t("lib.sort_mine")
                    } else {
                        sort_name(self.q.sort)
                    })
                    .show_ui(ui, |ui| {
                        for s in [Sort::Recent, Sort::Title, Sort::Added, Sort::Rating] {
                            ui.selectable_value(&mut self.q.sort, s, sort_name(s));
                        }
                    });
            });
            let stars_label = |n: u8| {
                if n == 0 {
                    t("lib.min_rating_all").to_string()
                } else if n == 5 {
                    "★★★★★".to_string()
                } else {
                    tf("lib.min_rating_n", &["★".repeat(n as usize).as_str()])
                }
            };
            egui::ComboBox::from_id_salt("lib-min-rating")
                .selected_text(stars_label(self.q.min_rating))
                .show_ui(ui, |ui| {
                    for n in [0u8, 5, 4, 3, 2, 1] {
                        ui.selectable_value(&mut self.q.min_rating, n, stars_label(n));
                    }
                })
                .response
                .on_hover_text(t("lib.min_rating_tip"));
            if ui_kit::vector_button(ui, icons::REFRESH, t("lib.rescan")).clicked() {
                out.push(Action::Rescan);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui_kit::vector_button(
                    ui,
                    icons::SETTINGS,
                    &format!("{} (Ctrl+,)", t("set.title")),
                )
                .clicked()
                {
                    out.push(Action::Settings);
                }
                ui.menu_button(format!("🌐 {}", i18n::current().native), |ui| {
                    let sys = i18n::LANGS[i18n::system_lang()].native;
                    if ui
                        .selectable_label(store.language.is_none(), tf("lang.system", &[sys]))
                        .clicked()
                    {
                        out.push(Action::Language(None));
                    }
                    ui.separator();
                    for lg in i18n::LANGS {
                        let on = store.language.as_deref() == Some(lg.code);
                        if ui.selectable_label(on, lg.native).clicked() {
                            out.push(Action::Language(Some(lg.code.to_string())));
                        }
                    }
                })
                .response
                .on_hover_text(t("menu.language"));
                let icon = match store.ui_theme {
                    UiTheme::System => "◐",
                    UiTheme::Night => "☾",
                    UiTheme::Day => "☀",
                };
                ui.menu_button(icon, |ui| {
                    for (th, name) in [
                        (UiTheme::System, t("theme.system")),
                        (UiTheme::Night, t("theme.night")),
                        (UiTheme::Day, t("theme.day")),
                    ] {
                        if ui.selectable_label(store.ui_theme == th, name).clicked() {
                            out.push(Action::Theme(th));
                        }
                    }
                })
                .response
                .on_hover_text(t("menu.theme"));
                if ui
                    .button(t("btn.open_file"))
                    .on_hover_text("Ctrl+O")
                    .clicked()
                {
                    out.push(Action::OpenFile);
                }
                let _ = l;
            });
        });
    }

    /// Ctrl+A, Esc, Delete, Q (not while typing in the search box).
    fn keys(&mut self, ui: &egui::Ui, store: &Store, out: &mut Vec<Action>) {
        if ui.ctx().egui_wants_keyboard_input() {
            return;
        }
        let (all, esc, del, q) = ui.input(|i| {
            (
                i.modifiers.command && i.key_pressed(egui::Key::A),
                i.key_pressed(egui::Key::Escape),
                i.key_pressed(egui::Key::Delete),
                !i.modifiers.command && i.key_pressed(egui::Key::Q),
            )
        });
        if all {
            let items: Vec<&Item> = self.page.items.iter().collect();
            self.selected = shelf::paths(store, &items).into_iter().collect();
        }
        if esc {
            if !self.selected.is_empty() {
                self.selected.clear();
            } else if self.q.series.is_some() {
                self.q.series = None;
            }
        }
        if self.selected.is_empty() {
            return;
        }
        let sel: Vec<PathBuf> = self.selected.iter().cloned().collect();
        if del {
            out.push(Action::Hide(sel.clone(), self.q.shelf != Shelf::Hidden));
            self.selected.clear();
        } else if q {
            let all_queued = sel.iter().all(|p| store.queue.contains(p));
            out.push(Action::Queue(sel, !all_queued));
        }
    }

    fn selection_bar(&mut self, ui: &mut egui::Ui, store: &Store, l: &Look, out: &mut Vec<Action>) {
        let sel: Vec<PathBuf> = {
            let mut v: Vec<PathBuf> = self.selected.iter().cloned().collect();
            v.sort();
            v
        };
        egui::Frame::NONE
            .fill(l.panel2)
            .corner_radius(CornerRadius::same(10))
            .inner_margin(egui::Margin::symmetric(12, 6))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(tf("lib.n_selected", &[&sel.len().to_string()]))
                            .strong(),
                    );
                    ui.add_space(8.0);
                    let all_queued = sel.iter().all(|p| store.queue.contains(p));
                    if ui
                        .button(if all_queued {
                            t("lib.unqueue")
                        } else {
                            t("lib.queue_add")
                        })
                        .on_hover_text("Q")
                        .clicked()
                    {
                        out.push(Action::Queue(sel.clone(), !all_queued));
                    }
                    ui.menu_button(format!("★ {}", t("lib.rating")), |ui| {
                        rating_menu(ui, |r| out.push(Action::Rate(sel.clone(), r)));
                    });
                    if ui.button(t("lib.mark_read")).clicked() {
                        out.push(Action::MarkRead(sel.clone(), true));
                    }
                    if ui.button(t("lib.mark_unread")).clicked() {
                        out.push(Action::MarkRead(sel.clone(), false));
                    }
                    if ui.button(t("lib.merge")).clicked() {
                        self.merge = Some(MergeDialog {
                            books: sel.clone(),
                            search: String::new(),
                        });
                    }
                    let hidden_view = self.q.shelf == Shelf::Hidden;
                    if ui
                        .button(if hidden_view {
                            t("lib.unhide")
                        } else {
                            t("lib.hide")
                        })
                        .on_hover_text("Delete")
                        .clicked()
                    {
                        out.push(Action::Hide(sel.clone(), !hidden_view));
                        self.selected.clear();
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .button(format!("✕ {}", t("lib.clear_sel")))
                            .on_hover_text("Esc")
                            .clicked()
                        {
                            self.selected.clear();
                        }
                    });
                });
            });
    }

    fn title_row(&mut self, ui: &mut egui::Ui, store: &Store, l: &Look, out: &mut Vec<Action>) {
        if let Some(group) = self.q.series.clone() {
            let books: Vec<usize> = self
                .page
                .items
                .iter()
                .flat_map(|i| i.books.clone())
                .collect();
            ui.horizontal(|ui| {
                if ui.button(format!("‹ {}", t("lib.back"))).clicked() {
                    self.q.series = None;
                    self.selected.clear();
                }
                if let Some(&first) = books.first() {
                    let e = &store.entries[first];
                    let name = if e.series.is_empty() {
                        &e.title
                    } else {
                        &e.series
                    };
                    ui.label(egui::RichText::new(name).size(20.0).strong());
                    ui.label(
                        egui::RichText::new(tf("lib.volumes", &[&books.len().to_string()]))
                            .color(l.dim),
                    );
                    ui.add_space(10.0);
                    let r = shelf::series_rating(store, &group, &books);
                    if let Some(v) = stars(ui, r, 16.0, l, true) {
                        out.push(Action::RateSeries(group.clone(), v));
                    }
                }
            });
            if let Some(&first) = books.first() {
                let e = &store.entries[first];
                let name = if e.series.is_empty() {
                    e.title.clone()
                } else {
                    e.series.clone()
                };
                self.meta_strip(ui, store, &group, &name, l, out);
            }
            if self.page.reorderable {
                ui.label(
                    egui::RichText::new(t("lib.drag_volumes"))
                        .size(12.0)
                        .color(l.dim),
                );
            }
            ui.add_space(12.0);
            return;
        }
        let (title, sub) = match &self.q.shelf {
            Shelf::All => (t("lib.shelf"), t("lib.shelf_sub")),
            Shelf::Reading => (t("lib.reading"), ""),
            Shelf::Unread => (t("lib.unread"), ""),
            Shelf::Finished => (t("lib.finished"), ""),
            Shelf::Hidden => (t("lib.hidden"), t("lib.hidden_sub")),
            Shelf::Queue => (t("lib.queue"), t("lib.queue_sub")),
            Shelf::Bookmarks => (t("lib.bookmarks"), ""),
            Shelf::Recent => (t("lib.recent"), t("lib.recent_sub")),
            Shelf::NewVolumes => (t("lib.new_volumes"), t("lib.new_volumes_sub")),
            Shelf::Tidy => (t("lib.tidy"), t("lib.tidy_sub")),
            Shelf::Review => (t("lib.review"), t("lib.review_sub")),
            Shelf::Folder(_) => ("", ""),
        };
        let folder_name;
        let title = if let Shelf::Folder(f) = &self.q.shelf {
            folder_name = f
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| f.display().to_string());
            folder_name.as_str()
        } else {
            title
        };
        if !self.page.reading.is_empty() || !self.page.up_next.is_empty() {
            return; // the continue row has its own heading; the shelf heading follows it
        }
        heading(ui, title, sub, l);
        if self.q.shelf == Shelf::Tidy {
            let gone: Vec<PathBuf> = store
                .entries
                .iter()
                .filter(|e| e.missing != 0)
                .map(|e| e.path.clone())
                .collect();
            if !gone.is_empty() {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(tf("lib.missing_n", &[&gone.len().to_string()]))
                            .size(12.5)
                            .color(l.dim),
                    );
                    let n = gone.len().to_string();
                    if self.confirm_button(
                        ui,
                        "tidy-missing",
                        &tf("lib.forget_all", &[&n]),
                        &tf("lib.forget_confirm", &[&n]),
                        l,
                    ) {
                        out.push(Action::Forget(gone));
                    }
                });
                ui.add_space(6.0);
            }
        }
    }

    fn continue_row(
        &mut self,
        ui: &mut egui::Ui,
        store: &Store,
        bg: &mut Background,
        l: &Look,
        out: &mut Vec<Action>,
    ) {
        heading(ui, t("lib.continue"), t("lib.continue_sub"), l);
        let reading = self.page.reading.clone();
        let up_next = self.page.up_next.clone();
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(18.0, 18.0);
            for (i, next) in reading
                .iter()
                .map(|&i| (i, false))
                .chain(up_next.iter().map(|&i| (i, true)))
            {
                let e = &store.entries[i];
                let resp = continue_card(ui, store, bg, l, e, next);
                if resp.clicked() {
                    out.push(Action::Open(e.path.clone()));
                }
                let path = e.path.clone();
                resp.context_menu(|ui| {
                    if ui.button(t("lib.open")).clicked() {
                        out.push(Action::Open(path.clone()));
                        ui.close();
                    }
                    if next {
                        if ui.button(t("lib.unqueue")).clicked() {
                            out.push(Action::Queue(vec![path.clone()], false));
                            ui.close();
                        }
                    } else if ui.button(t("lib.off_continue")).clicked() {
                        out.push(Action::OffContinue(path.clone()));
                        ui.close();
                    }
                    if ui.button(t("lib.mark_read")).clicked() {
                        out.push(Action::MarkRead(vec![path.clone()], true));
                        ui.close();
                    }
                });
            }
        });
        ui.add_space(26.0);
        let title = match &self.q.shelf {
            Shelf::Reading => t("lib.reading"),
            _ => t("lib.shelf"),
        };
        heading(ui, title, t("lib.shelf_sub"), l);
    }

    fn grid(
        &mut self,
        ui: &mut egui::Ui,
        store: &Store,
        bg: &mut Background,
        l: &Look,
        out: &mut Vec<Action>,
    ) {
        let cover_w = 138.0;
        let cover_h = cover_w / 0.7;
        let gap = vec2(26.0, 18.0);
        let cell = vec2(cover_w, cover_h + 66.0);
        let avail = ui.available_width();
        let cols = (((avail + gap.x) / (cell.x + gap.x)).floor() as usize).max(1);
        let n = self.page.items.len();
        let stacks = self.q.series.is_none();
        let hidden_view = self.q.shelf == Shelf::Hidden;
        let reorder = self.page.reorderable;
        let pointer = ui.ctx().pointer_interact_pos();
        let mods = ui.input(|i| i.modifiers);
        let mut slots: Vec<(usize, Rect)> = Vec::new();
        let mut click: Option<(usize, egui::Modifiers)> = None;
        let mut drag_start: Option<usize> = None;
        let mut drag_end = false;
        let mut open_merge: Option<Vec<PathBuf>> = None;
        let moving: HashSet<PathBuf> = self
            .drag
            .as_ref()
            .map(|d| d.moving.iter().cloned().collect())
            .unwrap_or_default();

        for row_start in (0..n).step_by(cols) {
            let (row_rect, _) = ui.allocate_exact_size(vec2(avail, cell.y + 10.0), Sense::hover());
            if !ui.is_rect_visible(row_rect) {
                ui.add_space(gap.y);
                continue;
            }
            for col in 0..cols {
                let k = row_start + col;
                if k >= n {
                    break;
                }
                let it = self.page.items[k].clone();
                let e = &store.entries[it.books[0]];
                let min = row_rect.min + vec2(col as f32 * (cell.x + gap.x), 10.0);
                let cell_rect = Rect::from_min_size(min, cell);
                slots.push((k, cell_rect));
                let sense = if reorder {
                    Sense::click_and_drag()
                } else {
                    Sense::click()
                };
                let resp = ui.interact(cell_rect, ui.scope_id().with(("item", &e.path)), sense);
                let is_stack = stacks && it.books.len() > 1;
                let selected = self.item_selected(store, &it);
                let dimmed = moving.contains(&e.path);
                let lift = if resp.hovered() && self.drag.is_none() {
                    -4.0
                } else {
                    0.0
                };
                let cover =
                    Rect::from_min_size(min, vec2(cover_w, cover_h)).translate(vec2(0.0, lift));
                if is_stack {
                    let p = ui.painter();
                    for s in (1..=2).rev() {
                        let r = cover.translate(vec2(6.0 * s as f32, -6.0 * s as f32));
                        p.rect_filled(
                            r,
                            CornerRadius::same(4),
                            if s == 1 { l.panel2 } else { l.line },
                        );
                    }
                }
                paint_cover(ui, bg, cover, e, l);
                let p = ui.painter();
                paint_away(p, cover, store.place_of(&e.path), e.missing != 0, l);
                if dimmed {
                    p.rect_filled(cover, CornerRadius::same(3), l.bg.gamma_multiply(0.7));
                }
                let stats: Vec<shelf::Stat> =
                    it.books.iter().map(|&i| self.index.stats[i]).collect();
                let f = if is_stack {
                    stats.iter().map(|s| s.progress.unwrap_or(0.0)).sum::<f32>()
                        / stats.len() as f32
                } else {
                    stats[0].progress.unwrap_or(0.0)
                };
                if is_stack {
                    badge(
                        p,
                        cover.right_top() + vec2(-8.0, 8.0),
                        tf("lib.volumes", &[&it.books.len().to_string()]),
                        Color32::from_black_alpha(190),
                        true,
                    );
                } else if stats[0].finished() {
                    badge(
                        p,
                        cover.left_top() + vec2(8.0, 8.0),
                        t("lib.done").to_string(),
                        Color32::from_rgb(0x3A, 0xA5, 0x8A),
                        false,
                    );
                }
                // read-next ribbon (also a button on hover)
                let queued_all = it
                    .books
                    .iter()
                    .all(|&i| store.queue.contains(&store.entries[i].path));
                let ribbon = Rect::from_min_size(
                    pos2(
                        cover.right() - (if is_stack { 58.0 } else { 26.0 }),
                        cover.top(),
                    ),
                    vec2(16.0, 24.0),
                );
                if !hidden_view && (queued_all || resp.hovered()) {
                    paint_ribbon(
                        p,
                        ribbon,
                        if queued_all {
                            l.accent
                        } else {
                            Color32::from_white_alpha(150)
                        },
                    );
                }
                if selected {
                    p.rect_stroke(
                        cover.expand(3.0),
                        CornerRadius::same(6),
                        Stroke::new(3.0, l.accent),
                        egui::StrokeKind::Outside,
                    );
                    let c = cover.left_bottom() + vec2(14.0, -14.0);
                    p.circle_filled(c, 10.0, l.accent);
                    p.text(
                        c,
                        Align2::CENTER_CENTER,
                        "✔",
                        FontId::proportional(12.0),
                        Color32::WHITE,
                    );
                }
                progress_bar(
                    p,
                    Rect::from_min_size(pos2(min.x, min.y + cover_h + 8.0), vec2(cover_w, 3.0)),
                    f,
                    l,
                );
                let title = shelf::item_title(store, &it);
                let galley = text_rows(p, title, 13.0, l.ink, cover_w, 2);
                let ty = min.y + cover_h + 16.0;
                let th = galley.size().y;
                p.galley(pos2(min.x, ty), galley, l.ink);
                // stars, or why the book needs tidying
                let star_y = ty + th.max(17.0) + 4.0;
                let star_rect = Rect::from_min_size(pos2(min.x, star_y), vec2(cover_w, 16.0));
                let mut star_clicked = None;
                if let Some(note) = &it.note {
                    let text = match note {
                        Note::Ungrouped => t("lib.note_ungrouped").to_string(),
                        Note::Duplicate(v) => tf("lib.note_duplicate", &[&v.to_string()]),
                        Note::Gaps(g) => tf(
                            "lib.note_gaps",
                            &[&g.iter().map(u32::to_string).collect::<Vec<_>>().join(", ")],
                        ),
                        Note::Missing => t("lib.note_missing").to_string(),
                    };
                    p.text(
                        star_rect.left_top(),
                        Align2::LEFT_TOP,
                        text,
                        FontId::proportional(12.0),
                        l.accent,
                    );
                } else if !hidden_view {
                    let r = if is_stack {
                        it.group
                            .as_deref()
                            .and_then(|g| shelf::series_rating(store, g, &it.books))
                    } else {
                        (e.rating > 0).then_some((e.rating as f32, true))
                    };
                    if r.is_some() || resp.hovered() || ui.rect_contains_pointer(star_rect) {
                        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(star_rect));
                        star_clicked = stars(&mut child, r, 14.0, l, true);
                    }
                }
                if let Some(v) = star_clicked {
                    match (&it.group, is_stack) {
                        (Some(g), true) => out.push(Action::RateSeries(g.clone(), v)),
                        _ => out.push(Action::Rate(vec![e.path.clone()], v)),
                    }
                    continue;
                }
                let ribbon_hit = !hidden_view
                    && resp.clicked()
                    && resp
                        .interact_pointer_pos()
                        .is_some_and(|p| ribbon.expand(4.0).contains(p));
                if ribbon_hit {
                    out.push(Action::Queue(shelf::paths(store, &[&it]), !queued_all));
                } else if resp.clicked() {
                    click = Some((k, mods));
                }
                if resp.hovered() && self.drag.is_none() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if reorder && resp.drag_started() {
                    drag_start = Some(k);
                }
                if resp.drag_stopped() {
                    drag_end = true;
                }
                let resp = resp.on_hover_text(e.path.display().to_string());
                // context menu: acts on the selection if this item is in it
                let targets = self.targets(store, &it);
                let single = targets.len() == 1 || (is_stack && !selected);
                resp.context_menu(|ui| {
                    ui.set_min_width(200.0);
                    if !is_stack && targets.len() == 1 && ui.button(t("lib.open")).clicked() {
                        out.push(Action::Open(e.path.clone()));
                        ui.close();
                    }
                    if is_stack && !selected && ui.button(t("lib.open_series")).clicked() {
                        self.q.series = it.group.clone();
                        ui.close();
                    }
                    let all_q = targets.iter().all(|p| store.queue.contains(p));
                    if ui
                        .button(if all_q {
                            t("lib.unqueue")
                        } else {
                            t("lib.queue_add")
                        })
                        .clicked()
                    {
                        out.push(Action::Queue(targets.clone(), !all_q));
                        ui.close();
                    }
                    ui.menu_button(t("lib.rating"), |ui| {
                        rating_menu(ui, |r| out.push(Action::Rate(targets.clone(), r)));
                    });
                    if is_stack && !selected {
                        ui.menu_button(t("lib.series_rating"), |ui| {
                            rating_menu(ui, |r| {
                                out.push(Action::RateSeries(
                                    it.group.clone().unwrap_or_default(),
                                    r,
                                ))
                            });
                        });
                    }
                    ui.separator();
                    if ui.button(t("lib.mark_read")).clicked() {
                        out.push(Action::MarkRead(targets.clone(), true));
                        ui.close();
                    }
                    if ui.button(t("lib.mark_unread")).clicked() {
                        out.push(Action::MarkRead(targets.clone(), false));
                        ui.close();
                    }
                    if single
                        && !is_stack
                        && stats[0].reading()
                        && !stats[0].off_continue
                        && ui.button(t("lib.off_continue")).clicked()
                    {
                        out.push(Action::OffContinue(e.path.clone()));
                        ui.close();
                    }
                    ui.separator();
                    if ui.button(t("lib.merge")).clicked() {
                        open_merge = Some(targets.clone());
                        ui.close();
                    }
                    let in_stack = targets.iter().any(|p| {
                        store
                            .entries
                            .iter()
                            .any(|b| &b.path == p && !b.group.starts_with("one:"))
                    });
                    if in_stack && ui.button(t("lib.unmerge")).clicked() {
                        out.push(Action::SetSeries(
                            targets.clone(),
                            String::new(),
                            String::new(),
                        ));
                        ui.close();
                    }
                    if single && ui.button(t("lib.reveal")).clicked() {
                        out.push(Action::Reveal(e.path.clone()));
                        ui.close();
                    }
                    ui.separator();
                    let mut groups: Vec<String> = targets
                        .iter()
                        .filter_map(|p| store.entries.iter().find(|b| &b.path == p))
                        .map(|b| b.group.clone())
                        .collect();
                    groups.sort();
                    groups.dedup();
                    if groups.len() == 1 && ui.button(format!("ⓘ {}", t("meta.info"))).clicked() {
                        let name = if e.series.is_empty() {
                            e.title.clone()
                        } else {
                            e.series.clone()
                        };
                        self.info = Some(meta_view::InfoWin::new(store, &groups[0], &name));
                        ui.close();
                    }
                    Self::meta_menu(ui, groups, out);
                    ui.separator();
                    let gone: Vec<PathBuf> = targets
                        .iter()
                        .filter(|p| {
                            store
                                .entries
                                .iter()
                                .any(|b| &b.path == *p && b.missing != 0)
                        })
                        .cloned()
                        .collect();
                    if !gone.is_empty()
                        && ui
                            .button(tf("lib.forget_n", &[&gone.len().to_string()]))
                            .on_hover_text(t("lib.forget_tip"))
                            .clicked()
                    {
                        out.push(Action::Forget(gone));
                        ui.close();
                    }
                    if hidden_view {
                        if ui.button(t("lib.unhide")).clicked() {
                            out.push(Action::Hide(targets.clone(), false));
                            ui.close();
                        }
                    } else if ui
                        .add(egui::Button::new(t("lib.hide")).shortcut_text("Delete"))
                        .clicked()
                    {
                        out.push(Action::Hide(targets.clone(), true));
                        ui.close();
                    }
                });
            }
            // wooden ledge under each row
            let shelf_r = Rect::from_min_max(
                pos2(row_rect.left() - 6.0, row_rect.bottom() - 2.0),
                pos2(row_rect.right() + 6.0, row_rect.bottom() + 6.0),
            );
            let p = ui.painter();
            p.rect_filled(
                shelf_r.translate(vec2(0.0, 3.0)),
                CornerRadius::same(3),
                Color32::from_black_alpha(50),
            );
            p.rect_filled(shelf_r, CornerRadius::same(3), l.shelf);
            ui.add_space(gap.y);
        }

        if let Some(b) = open_merge {
            self.merge = Some(MergeDialog {
                books: b,
                search: String::new(),
            });
        }
        if let Some((k, m)) = click {
            self.click(store, k, m, out);
        }

        // ---- drag to reorder
        if let Some(k) = drag_start {
            let it = &self.page.items[k];
            let moving = if self.item_selected(store, it) {
                // keep the page's order among the moved books
                let items: Vec<&Item> = self
                    .page
                    .items
                    .iter()
                    .filter(|i| self.item_selected(store, i))
                    .collect();
                shelf::paths(store, &items)
            } else {
                shelf::paths(store, &[it])
            };
            self.drag = Some(Drag { moving, to: None });
        }
        if let Some(d) = &mut self.drag {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            if let Some(pos) = pointer {
                // nearest slot; before or after it by which half the pointer is on
                d.to = slots
                    .iter()
                    .min_by(|a, b| {
                        a.1.center()
                            .distance(pos)
                            .partial_cmp(&b.1.center().distance(pos))
                            .unwrap_or(std::cmp::Ordering::Equal)
                    })
                    .map(|(k, r)| if pos.x > r.center().x { k + 1 } else { *k });
                if let Some(to) = d.to {
                    let x_rect = slots
                        .iter()
                        .find(|(k, _)| *k == to)
                        .map(|(_, r)| (r.left() - gap.x / 2.0, r))
                        .or_else(|| {
                            slots
                                .iter()
                                .find(|(k, _)| k + 1 == to)
                                .map(|(_, r)| (r.right() + gap.x / 2.0, r))
                        });
                    if let Some((x, r)) = x_rect {
                        ui.painter().line_segment(
                            [pos2(x, r.top()), pos2(x, r.top() + cover_h)],
                            Stroke::new(3.0, l.accent),
                        );
                    }
                }
                // scroll while dragging near the edges
                let clip = ui.clip_rect();
                if pos.y < clip.top() + 40.0 {
                    ui.scroll_with_delta(vec2(0.0, 12.0));
                } else if pos.y > clip.bottom() - 40.0 {
                    ui.scroll_with_delta(vec2(0.0, -12.0));
                }
                ui.ctx().request_repaint();
            }
            let released = drag_end || !ui.input(|i| i.pointer.any_down());
            if released {
                let d = self.drag.take().unwrap();
                if let Some(to) = d.to {
                    let order = reorder_paths(store, &self.page.items, &d.moving, to);
                    match &self.q.series {
                        Some(g) => out.push(Action::VolumeOrder(g.clone(), order)),
                        None => out.push(Action::QueueOrder(order)),
                    }
                }
            }
        }
    }

    /// A click on item `k`: open it, or change the selection with Ctrl / Shift (or any
    /// click while something is selected).
    fn click(&mut self, store: &Store, k: usize, m: egui::Modifiers, out: &mut Vec<Action>) {
        let it = self.page.items[k].clone();
        let paths = shelf::paths(store, &[&it]);
        if m.shift {
            let a = self.anchor.unwrap_or(k);
            let (lo, hi) = (a.min(k), a.max(k));
            if !m.command {
                self.selected.clear();
            }
            for j in lo..=hi {
                let items = [&self.page.items[j]];
                self.selected.extend(shelf::paths(store, &items));
            }
            return;
        }
        if m.command || !self.selected.is_empty() {
            if self.item_selected(store, &it) {
                for p in &paths {
                    self.selected.remove(p);
                }
            } else {
                self.selected.extend(paths);
            }
            self.anchor = Some(k);
            return;
        }
        self.anchor = Some(k);
        if self.q.series.is_none() && it.books.len() > 1 {
            self.q.series = it.group.clone();
        } else {
            out.push(Action::Open(paths[0].clone()));
        }
    }

    // ------------------------------------------------------------------ bookmarks

    fn bookmarks(
        &mut self,
        ui: &mut egui::Ui,
        store: &Store,
        bg: &mut Background,
        l: &Look,
        out: &mut Vec<Action>,
    ) {
        heading(ui, t("lib.bookmarks"), t("lib.bookmarks_sub"), l);
        if store.bookmarks.is_empty() {
            ui.add_space(20.0);
            ui.label(egui::RichText::new(t("lib.no_bookmarks")).color(l.dim));
            return;
        }
        let needle = self.q.search.to_lowercase();
        let mut order: Vec<usize> = (0..store.bookmarks.len()).collect();
        order.sort_by_key(|&i| std::cmp::Reverse(store.bookmarks[i].created));
        let width = ui.available_width().min(760.0);
        for i in order {
            let b = &store.bookmarks[i];
            let e = store.entries.iter().find(|e| e.path == b.book);
            let title = e
                .map(|e| e.title.clone())
                .unwrap_or_else(|| library::display_title(&b.book));
            if !needle.is_empty()
                && !title.to_lowercase().contains(&needle)
                && !b.note.to_lowercase().contains(&needle)
                && !b.excerpt.to_lowercase().contains(&needle)
            {
                continue;
            }
            let (rect, resp) = ui.allocate_exact_size(vec2(width, 92.0), Sense::click());
            if !ui.is_rect_visible(rect) {
                continue;
            }
            let p = ui.painter();
            p.rect_filled(
                rect,
                CornerRadius::same(10),
                if resp.hovered() { l.panel2 } else { l.card },
            );
            let cover = Rect::from_min_size(rect.min + vec2(12.0, 10.0), vec2(52.0, 72.0));
            match e {
                Some(e) => paint_cover(ui, bg, cover, e, l),
                None => {
                    ui.painter()
                        .rect_filled(cover, CornerRadius::same(3), l.panel2);
                }
            }
            let p = ui.painter();
            let x = cover.right() + 14.0;
            let w = rect.right() - x - 40.0;
            p.galley(
                pos2(x, rect.top() + 12.0),
                text_rows(p, title, 15.0, l.ink, w, 1),
                l.ink,
            );
            let where_ = if b.excerpt.is_empty() {
                let total = store
                    .books
                    .get(&Store::key(&b.book))
                    .map(|s| s.page_count)
                    .unwrap_or(0);
                if total > 0 {
                    tf(
                        "lib.page_of",
                        &[&(b.page + 1).to_string(), &total.to_string()],
                    )
                } else {
                    tf("lib.page", &[&(b.page + 1).to_string()])
                }
            } else {
                let total = store
                    .books
                    .get(&Store::key(&b.book))
                    .map(|s| s.page_count)
                    .unwrap_or(0)
                    .max(1);
                format!("{:.0}%", b.text_offset as f32 * 100.0 / total as f32)
            };
            let detail = format!("{where_} · {}", ago(b.created));
            p.text(
                pos2(x, rect.top() + 36.0),
                Align2::LEFT_TOP,
                detail,
                FontId::proportional(12.0),
                l.accent,
            );
            let line = if !b.note.is_empty() {
                &b.note
            } else {
                &b.excerpt
            };
            if !line.is_empty() {
                p.galley(
                    pos2(x, rect.top() + 56.0),
                    text_rows(p, line.clone(), 13.0, l.dim, w, 1),
                    l.dim,
                );
            }
            let close =
                Rect::from_center_size(rect.right_center() - vec2(22.0, 0.0), vec2(26.0, 26.0));
            let hit_close = resp.hovered() && ui.rect_contains_pointer(close);
            if resp.hovered() {
                p.text(
                    close.center(),
                    Align2::CENTER_CENTER,
                    "✕",
                    FontId::proportional(14.0),
                    if hit_close { l.accent } else { l.dim },
                );
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if resp.clicked() {
                if hit_close {
                    out.push(Action::RemoveBookmark(i));
                } else {
                    out.push(Action::OpenAt(b.book.clone(), b.page, b.text_offset));
                }
            }
            ui.add_space(8.0);
        }
    }

    // ------------------------------------------------------------------ dialogs

    fn dialogs(&mut self, ctx: &egui::Context, store: &Store, l: &Look, out: &mut Vec<Action>) {
        self.meta_window(ctx, store, l, out);
        if let Some(m) = &mut self.merge {
            let mut open = true;
            let mut done = false;
            // candidate stacks: those in the same folders as the books first, then by name
            let dirs: HashSet<&Path> = m.books.iter().filter_map(|b| b.parent()).collect();
            let mut stacks: Vec<(String, String, usize, bool)> = Vec::new();
            let mut seen: HashMap<&str, usize> = HashMap::new();
            for e in store
                .entries
                .iter()
                .filter(|e| !e.hidden && !e.group.starts_with("one:"))
            {
                let near = e.path.parent().is_some_and(|d| dirs.contains(d));
                match seen.get(e.group.as_str()) {
                    Some(&k) => {
                        stacks[k].2 += 1;
                        stacks[k].3 |= near;
                    }
                    None => {
                        seen.insert(e.group.as_str(), stacks.len());
                        let name = if e.series.is_empty() {
                            e.title.clone()
                        } else {
                            e.series.clone()
                        };
                        stacks.push((e.group.clone(), name, 1, near));
                    }
                }
            }
            let needle = m.search.to_lowercase();
            stacks.retain(|s| needle.is_empty() || s.1.to_lowercase().contains(&needle));
            stacks.sort_by(|a, b| {
                b.3.cmp(&a.3)
                    .then_with(|| natord::compare_ignore_case(&a.1, &b.1))
            });
            egui::Window::new(t("lib.merge_title"))
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
                .open(&mut open)
                .show(ctx, |ui| {
                    ui.set_width(420.0);
                    ui.label(tf("lib.merge_body", &[&m.books.len().to_string()]));
                    ui.add_space(6.0);
                    ui.add(
                        egui::TextEdit::singleline(&mut m.search)
                            .hint_text(t("lib.search"))
                            .desired_width(f32::INFINITY),
                    );
                    ui.add_space(6.0);
                    egui::ScrollArea::vertical()
                        .max_height(300.0)
                        .show(ui, |ui| {
                            for (g, name, n, near) in stacks.iter().take(200) {
                                let label =
                                    format!("{name}  ·  {}", tf("lib.volumes", &[&n.to_string()]));
                                let r = ui.selectable_label(
                                    false,
                                    egui::RichText::new(label).color(if *near {
                                        l.ink
                                    } else {
                                        l.dim
                                    }),
                                );
                                if r.clicked() {
                                    out.push(Action::SetSeries(
                                        m.books.clone(),
                                        g.clone(),
                                        name.clone(),
                                    ));
                                    done = true;
                                }
                            }
                        });
                    ui.add_space(6.0);
                    if !m.search.trim().is_empty()
                        && ui.button(tf("lib.merge_new", &[m.search.trim()])).clicked()
                    {
                        let name = m.search.trim().to_string();
                        let anchor = m
                            .books
                            .first()
                            .and_then(|b| b.parent())
                            .map(|p| p.to_string_lossy().to_lowercase())
                            .unwrap_or_default();
                        let group = format!("{anchor}|{}", library_key(&name));
                        out.push(Action::SetSeries(m.books.clone(), group, name));
                        done = true;
                    }
                });
            if done || !open {
                self.merge = None;
                self.selected.clear();
            }
        }
    }
}

fn library_key(name: &str) -> String {
    manga_readers_room::naming::compact(name)
}

/// New full order after moving `moving` to insertion index `to` among `items`.
fn reorder_paths(store: &Store, items: &[Item], moving: &[PathBuf], to: usize) -> Vec<PathBuf> {
    let all: Vec<PathBuf> = items
        .iter()
        .flat_map(|it| it.books.iter().map(|&i| store.entries[i].path.clone()))
        .collect();
    // the insertion point counted in books, then shifted past the moved ones before it
    let before: usize = items.iter().take(to).map(|it| it.books.len()).sum();
    let shift = all
        .iter()
        .take(before)
        .filter(|p| moving.contains(p))
        .count();
    let mut rest: Vec<PathBuf> = all.into_iter().filter(|p| !moving.contains(p)).collect();
    let at = (before - shift).min(rest.len());
    for (k, p) in moving.iter().enumerate() {
        rest.insert(at + k, p.clone());
    }
    rest
}

fn flip(v: &mut Vec<PathBuf>, p: &Path) {
    if let Some(i) = v.iter().position(|x| x == p) {
        v.remove(i);
    } else {
        v.push(p.to_path_buf());
    }
}

fn rating_menu(ui: &mut egui::Ui, mut set: impl FnMut(u8)) {
    for r in (1..=5u8).rev() {
        if ui.button("★".repeat(r as usize)).clicked() {
            set(r);
            ui.close();
        }
    }
    ui.separator();
    if ui.button(t("lib.rating_clear")).clicked() {
        set(0);
        ui.close();
    }
}

/// Five stars. `value`: the rating and whether it is the reader's own (dim = an average).
/// Returns a clicked rating (clicking the current one clears it).
fn stars(
    ui: &mut egui::Ui,
    value: Option<(f32, bool)>,
    size: f32,
    l: &Look,
    interactive: bool,
) -> Option<u8> {
    let (rect, resp) = ui.allocate_exact_size(
        vec2(size * 5.0 + 4.0 * 4.0, size),
        if interactive {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let hover = resp
        .hover_pos()
        .map(|p| (((p.x - rect.left()) / (size + 4.0)).floor() as i32 + 1).clamp(1, 5) as u8);
    let (v, own) = value.unwrap_or((0.0, true));
    let p = ui.painter();
    for k in 1..=5u8 {
        let c = pos2(
            rect.left() + (k - 1) as f32 * (size + 4.0) + size / 2.0,
            rect.center().y,
        );
        let filled = match hover {
            Some(h) => k <= h,
            None => (k as f32) <= v + 0.25,
        };
        let color = if hover.is_some() {
            if filled { l.accent } else { l.line }
        } else if filled {
            if own {
                Color32::from_rgb(0xE8, 0xB4, 0x4C)
            } else {
                l.dim
            }
        } else {
            l.line
        };
        p.text(
            c,
            Align2::CENTER_CENTER,
            if filled { "★" } else { "☆" },
            FontId::proportional(size),
            color,
        );
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if resp.clicked()
        && let Some(h) = hover
    {
        let current = if own { v.round() as u8 } else { 0 };
        return Some(if h == current { 0 } else { h });
    }
    None
}

fn paint_ribbon(p: &egui::Painter, r: Rect, color: Color32) {
    let pts = vec![
        r.left_top(),
        r.right_top(),
        r.right_bottom(),
        pos2(r.center().x, r.bottom() - 6.0),
        r.left_bottom(),
    ];
    p.add(egui::Shape::convex_polygon(
        pts,
        color,
        Stroke::new(1.0, Color32::from_black_alpha(60)),
    ));
}

/// Text cut to `rows` lines, ending in "…" when it does not fit.
fn text_rows(
    p: &egui::Painter,
    text: String,
    size: f32,
    color: Color32,
    width: f32,
    rows: usize,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::single_section(
        text,
        egui::TextFormat::simple(FontId::proportional(size), color),
    );
    job.wrap = egui::text::TextWrapping {
        max_width: width,
        max_rows: rows,
        break_anywhere: rows == 1,
        overflow_character: Some('…'),
    };
    p.layout_job(job)
}

fn continue_card(
    ui: &mut egui::Ui,
    store: &Store,
    bg: &mut Background,
    l: &Look,
    e: &Entry,
    up_next: bool,
) -> egui::Response {
    let size = vec2(300.0, 150.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let hovered = resp.hovered();
    let p = ui.painter();
    p.rect_filled(
        rect,
        CornerRadius::same(14),
        if hovered { l.panel2 } else { l.card },
    );
    p.rect_stroke(
        rect,
        CornerRadius::same(14),
        Stroke::new(1.0, l.line),
        egui::StrokeKind::Inside,
    );
    let cover = Rect::from_min_size(rect.min + vec2(14.0, 14.0), vec2(86.0, 122.0));
    paint_cover(ui, bg, cover, e, l);
    let p = ui.painter();
    paint_away(p, cover, store.place_of(&e.path), e.missing != 0, l);
    if up_next {
        paint_ribbon(
            p,
            Rect::from_min_size(pos2(cover.right() - 22.0, cover.top()), vec2(14.0, 20.0)),
            l.accent,
        );
    }
    let x = cover.right() + 14.0;
    let title = text_rows(p, e.title.clone(), 15.0, l.ink, rect.right() - x - 12.0, 2);
    let th = title.size().y;
    p.galley(pos2(x, rect.top() + 16.0), title, l.ink);
    let kind = if up_next {
        t("lib.up_next")
    } else {
        match e.kind {
            Kind::Comic => t("lib.fmt_image"),
            Kind::Novel => t("lib.fmt_text"),
        }
    };
    p.text(
        pos2(x, rect.top() + 22.0 + th),
        Align2::LEFT_TOP,
        kind,
        FontId::proportional(12.0),
        l.dim,
    );
    if !up_next {
        let f = store.progress(&e.path).unwrap_or(0.0);
        let last = store
            .books
            .get(&Store::key(&e.path))
            .map(|b| b.last_opened)
            .unwrap_or(0);
        let bar = Rect::from_min_size(
            pos2(x, rect.bottom() - 40.0),
            vec2(rect.right() - x - 14.0, 4.0),
        );
        progress_bar(p, bar, f, l);
        let detail = match store.books.get(&Store::key(&e.path)) {
            Some(b) if e.kind == Kind::Comic && b.page_count > 0 => {
                format!("{} / {}", b.page + 1, b.page_count)
            }
            _ => format!("{:.0}%", f * 100.0),
        };
        p.text(
            pos2(x, rect.bottom() - 28.0),
            Align2::LEFT_TOP,
            format!("{detail} · {}", ago(last)),
            FontId::proportional(12.0),
            l.accent,
        );
    }
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// A sidebar row: name cut with "…" (full name on hover), count on the right.
/// `twisty`: Some(open) draws a fold triangle (folder tree).
#[allow(clippy::too_many_arguments)]
fn nav_item(
    ui: &mut egui::Ui,
    label: &str,
    n: Option<usize>,
    on: bool,
    indent: f32,
    twisty: Option<bool>,
    icon: &[icons::Stroke],
    l: &Look,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
    let p = ui.painter();
    if on {
        p.rect_filled(rect, CornerRadius::same(8), l.panel2);
        p.rect_filled(
            Rect::from_min_size(rect.min + vec2(0.0, 8.0), vec2(3.0, rect.height() - 16.0)),
            CornerRadius::same(2),
            l.accent,
        );
    } else if resp.hovered() {
        p.rect_filled(rect, CornerRadius::same(8), l.panel2.gamma_multiply(0.6));
    }
    let cy = rect.center().y;
    let mut x = rect.left() + 10.0 + indent;
    if let Some(open) = twisty {
        let chevron = if open {
            icons::CHEVRON_DOWN
        } else {
            icons::CHEVRON_RIGHT
        };
        let c = if resp.hovered() { l.ink } else { l.dim };
        ui_kit::paint_icon(
            p,
            chevron,
            Rect::from_center_size(pos2(x + 5.0, cy), vec2(12.0, 12.0)),
            c,
        );
    }
    if twisty.is_some() || indent > 0.0 {
        x += 14.0;
    }
    // the icon carries the accent when the row is chosen; otherwise it stays quiet
    let icon_c = if on {
        l.accent
    } else if resp.hovered() {
        l.ink
    } else {
        l.dim
    };
    if !icon.is_empty() {
        ui_kit::paint_icon(
            p,
            icon,
            Rect::from_min_size(pos2(x, cy - 8.0), vec2(16.0, 16.0)),
            icon_c,
        );
        x += 26.0;
    }
    let count = n.map(|n| n.to_string()).unwrap_or_default();
    let count_w = if count.is_empty() {
        0.0
    } else {
        8.0 + 7.0 * count.len() as f32
    };
    let w = (rect.right() - 10.0 - count_w - x).max(20.0);
    let ink = if on || resp.hovered() {
        l.ink
    } else {
        l.ink.gamma_multiply(0.86)
    };
    let galley = text_rows(p, label.to_string(), 14.0, ink, w, 1);
    let cut =
        galley.rows.first().is_some_and(|r| r.ends_with_newline) || galley.size().x >= w - 1.0;
    p.galley(pos2(x, cy - galley.size().y / 2.0), galley, ink);
    if !count.is_empty() {
        p.text(
            rect.right_center() - vec2(12.0, 0.0),
            Align2::RIGHT_CENTER,
            count,
            FontId::proportional(12.0),
            l.dim,
        );
    }
    if cut {
        return resp.on_hover_text(label);
    }
    resp
}

/// The sidebar icon for a shelf.
fn shelf_icon(s: &Shelf) -> &'static [icons::Stroke] {
    match s {
        Shelf::All => icons::ALL,
        Shelf::Reading => icons::READING,
        Shelf::Unread => icons::UNREAD,
        Shelf::Finished => icons::FINISHED,
        Shelf::Tidy => icons::TIDY,
        Shelf::Hidden => icons::HIDDEN,
        Shelf::Queue => icons::QUEUE,
        Shelf::Bookmarks => icons::BOOKMARK,
        Shelf::Recent => icons::RECENT,
        Shelf::NewVolumes => icons::NEW_VOLUMES,
        Shelf::Review => icons::REVIEW,
        Shelf::Folder(_) => icons::FOLDER,
    }
}

/// "+ Add folder" at the end of the folder tree: quiet until hovered.
fn add_row(ui: &mut egui::Ui, label: &str, l: &Look) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(rect, CornerRadius::same(8), l.panel2.gamma_multiply(0.6));
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let c = if resp.hovered() { l.ink } else { l.dim };
    let cy = rect.center().y;
    ui_kit::paint_icon(
        p,
        icons::PLUS,
        Rect::from_min_size(pos2(rect.left() + 10.0, cy - 8.0), vec2(16.0, 16.0)),
        c,
    );
    p.text(
        pos2(rect.left() + 36.0, cy),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(14.0),
        c,
    );
    resp
}

fn heading(ui: &mut egui::Ui, title: &str, sub: &str, l: &Look) {
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(title).size(19.0).strong());
        if !sub.is_empty() {
            ui.label(egui::RichText::new(sub).size(13.0).color(l.dim));
        }
    });
    ui.add_space(10.0);
}

fn empty_state(ui: &mut egui::Ui, l: &Look, out: &mut Vec<Action>) {
    ui.add_space(ui.available_height() * 0.25);
    ui.vertical_centered(|ui| {
        ui.label(
            egui::RichText::new(t("lib.empty_title"))
                .size(22.0)
                .strong(),
        );
        ui.add_space(8.0);
        ui.label(
            egui::RichText::new(t("lib.empty_body"))
                .size(14.0)
                .color(l.dim),
        );
        ui.add_space(18.0);
        if ui
            .add(
                egui::Button::new(
                    egui::RichText::new(t("lib.add_folder"))
                        .size(15.0)
                        .color(Color32::WHITE),
                )
                .fill(l.accent)
                .min_size(vec2(180.0, 38.0)),
            )
            .clicked()
        {
            out.push(Action::AddRoot);
        }
    });
}

fn ago(secs: u64) -> String {
    if secs == 0 {
        return String::new();
    }
    let d = settings::now_secs().saturating_sub(secs);
    match d {
        0..=3599 => tf("lib.ago_min", &[&(d / 60).max(1).to_string()]),
        3600..=86_399 => tf("lib.ago_hour", &[&(d / 3600).to_string()]),
        _ => tf("lib.ago_day", &[&(d / 86_400).to_string()]),
    }
}
