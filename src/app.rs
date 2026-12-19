use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, Key, Rect, Vec2};
use eframe::egui_wgpu;

use manga_readers_room::decode::{Decoder, Event};
use manga_readers_room::layout::{Layout, LayoutOpts, ViewMode};
use manga_readers_room::library;
use manga_readers_room::settings::{
    Backdrop, BookState, ClickZones, Fit, NEVER_WIDE, NextVolume, PrefSource, Resume, Startup,
    Store, WheelMode, now_secs,
};
use manga_readers_room::source::{self, PageSource};

use crate::gpu::{self, Filters, PageRenderer};
use crate::library_view::{self, Background, LibraryView};

#[path = "library_actions.rs"]
mod library_actions;
#[path = "meta_glue.rs"]
mod meta_glue;
use crate::settings_view::{self, SettingsUi};
use crate::text_view::{self, TextBook};
use crate::ui_kit;
use manga_readers_room::i18n::{self, t, tf};
use manga_readers_room::library::Kind;
use manga_readers_room::presence::{self, Place};
use manga_readers_room::settings::UiTheme;
use manga_readers_room::settings::{TextFont, TextTheme};

/// Keep at most this much page texture data on the GPU.
const GPU_BUDGET: usize = 768 * 1024 * 1024;
/// How many spreads ahead / behind to prefetch.
const AHEAD: isize = 3;
const BEHIND: isize = 1;

struct Book {
    src: Arc<dyn PageSource>,
    generation: u64,
    sizes: Vec<Option<(u32, u32)>>,
    failed: Vec<Option<String>>,
    opts: LayoutOpts,
    layout: Layout,
    page: usize,
    fit: Fit,
    /// Multiplies the fit size (Ctrl+wheel, +/-).
    zoom: f32,
    /// Offset of the spread from the window centre, in points.
    pan: Vec2,
    /// How far the spread sticks out of the window on each side (last frame).
    overflow: Vec2,
    pan_to: Option<PanTo>,
    /// Where the view settings come from.
    pref: PrefSource,
    /// Page-turn animation: start time and slide direction.
    anim: Option<(Instant, f32)>,
    /// Scroll mode: how far the top of the window is below the top of `page`, in points.
    scroll: f32,
    /// Scroll mode: the furthest the window can be scrolled within the last page.
    scroll_max_last: f32,
    /// Look at the first page sizes once and switch a webtoon to scroll mode (only when
    /// neither the series nor the book has a layout of its own).
    detect_webtoon: bool,
}

/// A book being read from disk on its own thread, so a slow, sleeping or unplugged
/// drive never freezes the window.
struct Opening {
    rx: std::sync::mpsc::Receiver<Opened>,
    title: String,
    since: Instant,
}

/// What the opening thread is asked to do. Everything it needs is copied in, so it
/// never touches the library.
struct OpenRequest {
    path: PathBuf,
    jump: Option<(usize, usize)>,
    /// Opened from the library: when the book is not there, look at its folder (and the
    /// drive's serial number) to say why, instead of just failing.
    check: Option<(PathBuf, Option<u32>)>,
    /// The archive's volume folders, when they are known already.
    volumes: Option<Vec<String>>,
    /// The volume the reader was in last.
    prefer: Option<PathBuf>,
    /// Text novels: the encoding the reader picked for this book.
    encoding: Option<String>,
}

enum Loaded {
    Text(manga_readers_room::text::TextDoc),
    Pages(Box<dyn PageSource>, usize),
}

struct Opened {
    asked: PathBuf,
    /// The book itself, or the volume inside the archive that was opened.
    path: PathBuf,
    /// The volume folders of `asked`, when it is an archive.
    volumes: Option<Vec<String>>,
    jump: Option<(usize, usize)>,
    /// The book was not found: how its folder looks right now.
    gone: Option<Place>,
    result: std::io::Result<Loaded>,
}

/// The disk work of opening a book. Runs on its own thread.
fn load_book(r: OpenRequest) -> Opened {
    let name = |p: &Path| {
        p.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string()
    };
    if let Some((dir, serial)) = &r.check
        && !library::book_exists(&r.path)
    {
        return Opened {
            gone: Some(presence::place(dir, *serial)),
            result: Err(std::io::ErrorKind::NotFound.into()),
            path: r.path.clone(),
            asked: r.path,
            volumes: None,
            jump: r.jump,
        };
    }
    // an archive of volume folders opens at the volume being read, else the first
    let volumes = (source::has_ext(&name(&r.path), source::ARCHIVE_EXTS) && r.path.is_file())
        .then(|| {
            r.volumes
                .unwrap_or_else(|| source::archive_volumes(&r.path).unwrap_or_default())
        });
    let path = match &volumes {
        Some(v) if !v.is_empty() => r
            .prefer
            .filter(|p| v.iter().any(|f| r.path.join(f) == *p))
            .unwrap_or_else(|| r.path.join(&v[0])),
        _ => r.path.clone(),
    };
    let result = if source::has_ext(&name(&path), &["txt"]) {
        std::fs::read(&path).map(|b| {
            Loaded::Text(manga_readers_room::text::TextDoc::from_bytes_as(
                &b,
                r.encoding.as_deref(),
            ))
        })
    } else {
        source::open(&path).map(|(src, start)| Loaded::Pages(src, start))
    };
    Opened {
        asked: r.path,
        path,
        volumes,
        jump: r.jump,
        gone: None,
        result,
    }
}

#[derive(Clone, Copy)]
enum PanTo {
    Start,
    End,
}

pub struct App {
    rs: egui_wgpu::RenderState,
    decoder: Decoder<gpu::GpuPage>,
    store: Store,
    book: Option<Book>,
    text: Option<TextBook>,
    /// Font settings the reading font was last installed for.
    font_for: Option<(TextFont, Option<PathBuf>, u32)>,
    font_name: String,
    last_title: String,
    filters: Filters,
    /// Reading bars pinned open (Tab). Otherwise they appear near the window edges.
    show_ui: bool,
    opened_at: Instant,
    error: Option<String>,
    last_save: Instant,
    dirty: bool,
    turned_at: Option<Instant>,
    wheel_acc: f32,
    view: View,
    lib: LibraryView,
    bg: Background,
    applied_theme: Option<(UiTheme, Option<bool>)>,
    /// The library's light/dark state, remembered for "theme" backdrops while reading.
    lib_dark: bool,
    max_dim: u32,
    view_rect: Rect,
    last_turn: Instant,
    toast: Option<(String, Instant)>,
    /// Library notice at the bottom (hidden books, added folders) with an optional button.
    notice: Option<library_actions::Notice>,
    /// Open the next book at this place (bookmark): comic page, text offset.
    jump: Option<(usize, usize)>,
    /// Shown "last page" and found the next volume: the next "next" opens it.
    next_armed: Option<(PathBuf, Instant)>,
    settings: SettingsUi,
    show_help: bool,
    pointer_moved: Instant,
    /// Book information lookups (AI Smart 도서 정보).
    meta: meta_glue::MetaRun,
    /// When the process started, until the first frame has been drawn (for the log).
    started: Option<Instant>,
    /// A page turn whose spread is not on screen yet (for the log).
    turn_wait: Option<Instant>,
    ctx: egui::Context,
    /// The book being opened, while its drive is slow to answer.
    opening: Option<Opening>,
    /// The next `open` comes from the library: a missing book says why.
    open_checked: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    Library,
    Reader,
}

impl App {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        initial: Option<PathBuf>,
        started: Instant,
    ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        // `RUST_LOG=perf=debug` prints where a start, a page upload or a slow frame went
        log::debug!(target: "perf", "start: window and GPU ready at {:.1?}", started.elapsed());
        let t0 = Instant::now();
        let rs = cc.wgpu_render_state.clone().ok_or(t("err.no_gpu"))?;
        let uploader = PageRenderer::install(&rs);
        text_view::install_ui_fonts(&cc.egui_ctx);
        let max_dim = rs.device.limits().max_texture_dimension_2d;
        let ctx = cc.egui_ctx.clone();
        let decoder = Decoder::new(
            max_dim,
            move || ctx.request_repaint(),
            move |page| {
                let t = Instant::now();
                let gpu = uploader.upload(&page);
                log::debug!(
                    target: "perf",
                    "upload: page {} ({:.1} MB) {:.1?} on its decoder thread",
                    page.index + 1,
                    page.byte_size() as f64 / 1048576.0,
                    t.elapsed()
                );
                gpu
            },
        );
        log::debug!(target: "perf", "start: renderer, fonts, decoder {:.1?}", t0.elapsed());
        let t0 = Instant::now();
        let store = Store::load();
        log::debug!(target: "perf", "start: library loaded {:.1?} ({} books)", t0.elapsed(), store.entries.len());
        let mut bg = Background::new(&cc.egui_ctx);
        if !store.roots.is_empty() {
            bg.rescan(&cc.egui_ctx, &store);
        }
        i18n::set_language(store.language.as_deref());
        // On a software rasterizer (VM, remote desktop without GPU) the 8x8-tap shader is
        // too slow, so start in bilinear mode there. The user can still press Q.
        let software = rs.adapter.get_info().device_type == eframe::wgpu::DeviceType::Cpu;
        let filters = Filters {
            high_quality: store.high_quality && !software,
            sharpen: store.sharpen,
            brightness: 0.0,
            contrast: 1.0,
            gamma: 1.0,
        };
        let mut app = Self {
            rs,
            decoder,
            store,
            book: None,
            text: None,
            font_for: None,
            font_name: String::new(),
            last_title: String::new(),
            filters,
            show_ui: false,
            opened_at: Instant::now(),
            error: None,
            last_save: Instant::now(),
            dirty: false,
            turned_at: None,
            wheel_acc: 0.0,
            view: View::Library,
            lib: LibraryView::new(),
            bg,
            applied_theme: None,
            lib_dark: cc.egui_ctx.theme() == egui::Theme::Dark,
            max_dim,
            view_rect: Rect::from_min_size(egui::Pos2::ZERO, Vec2::splat(800.0)),
            last_turn: Instant::now(),
            toast: None,
            notice: None,
            jump: None,
            next_armed: None,
            settings: SettingsUi::default(),
            show_help: false,
            pointer_moved: Instant::now(),
            meta: Default::default(),
            started: Some(started),
            turn_wait: None,
            ctx: cc.egui_ctx.clone(),
            opening: None,
            open_checked: false,
        };
        app.meta_start(&cc.egui_ctx);
        if let Some(p) = initial {
            if p.is_dir() {
                // same rule as dropping a folder: a series folder goes to the library
                app.dropped(&cc.egui_ctx, &p);
            } else {
                app.open(&p);
            }
        } else if app.store.view.startup == Startup::LastBook
            && let Some(p) = app.last_book()
        {
            app.open(&p);
        }
        Ok(app)
    }

    /// Open a book. The disk work runs on its own thread; a drive that answers at once
    /// (nearly always) is waited for, so the book is there in the same frame. A slow,
    /// sleeping or unplugged drive leaves the window alive with "Opening …" instead.
    fn open(&mut self, path: &Path) {
        self.save_book();
        self.next_armed = None;
        self.toast = None;
        let check = std::mem::take(&mut self.open_checked).then(|| {
            let root = self.store.roots.iter().find(|r| path.starts_with(r));
            let dir = root
                .map(PathBuf::as_path)
                .or(path.parent())
                .unwrap_or(path)
                .to_path_buf();
            let serial = self.store.root_serials.get(&Store::key(&dir)).copied();
            (dir, serial)
        });
        let volumes = self.store.archives.get(&Store::key(path)).cloned();
        let prefer = volumes.as_ref().and_then(|vols| {
            let last = |p: &PathBuf| {
                self.store
                    .books
                    .get(&Store::key(p))
                    .map(|b| b.last_opened)
                    .unwrap_or(0)
            };
            vols.iter()
                .map(|f| path.join(f))
                .max_by_key(|p| last(p))
                .filter(|p| last(p) > 0)
        });
        let request = OpenRequest {
            path: path.to_path_buf(),
            jump: self.jump.take(),
            check,
            volumes,
            prefer,
            encoding: self
                .store
                .books
                .get(&Store::key(path))
                .and_then(|b| b.encoding.clone()),
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(load_book(request));
            ctx.request_repaint();
        });
        // Before the first frame (a book opened from Explorer) wait a little longer:
        // better a moment more than the library flashing by.
        let wait = if self.started.is_some() { 250 } else { 40 };
        match rx.recv_timeout(Duration::from_millis(wait)) {
            Ok(opened) => self.finish_open(opened),
            Err(_) => {
                self.opening = Some(Opening {
                    rx,
                    title: library::display_title(path),
                    since: Instant::now(),
                })
            }
        }
    }

    /// The book came off the disk (or did not): show it.
    fn finish_open(&mut self, o: Opened) {
        self.opening = None;
        if let Some(place) = o.gone {
            self.book_gone(&o.asked, place);
            return;
        }
        if let Some(vols) = &o.volumes {
            self.store
                .archives
                .entry(Store::key(&o.asked))
                .or_insert_with(|| vols.clone());
            // every volume joins the library, so "next volume" finds them
            for f in vols {
                self.store.remember(&o.asked.join(f), Kind::Comic);
            }
            if !vols.is_empty() {
                self.store.entries.retain(|e| e.path != o.asked);
                self.store.touch();
            }
        }
        let path = o.path.as_path();
        // the book on screen may have moved on while this one was being read
        if self.dirty {
            self.save_book();
        }
        // reading a book takes it off "보기 예약"
        self.store.queue.retain(|q| q != path);
        let from_start = self.store.view.resume == Resume::FromStart;
        let jump = o.jump;
        match o.result {
            Ok(Loaded::Text(doc)) => {
                let saved = self
                    .store
                    .books
                    .get(&Store::key(path))
                    .map(|b| b.text_offset)
                    .filter(|_| !from_start)
                    .unwrap_or(0);
                let saved = jump.map(|j| j.1).unwrap_or(saved);
                let t = TextBook::from_doc(path, doc, saved);
                self.store.remember(&t.path, Kind::Novel);
                self.text = Some(t);
                self.book = None;
                self.error = None;
                self.dirty = true;
                self.view = View::Reader;
                self.opened_at = Instant::now();
            }
            Ok(Loaded::Pages(src, start)) if !src.is_empty() => {
                let src: Arc<dyn PageSource> = Arc::from(src);
                // Whether a new PDF is really a text book is checked in the background,
                // so opening never waits on it.
                self.store.remember(src.id(), Kind::Comic);
                if source::has_ext(&src.id().to_string_lossy(), source::PDF_EXTS)
                    && !self.store.pdf_checked.contains(src.id())
                {
                    self.bg.check_pdfs(vec![src.id().to_path_buf()]);
                }
                let key = Store::key(src.id());
                let saved_page = self.store.books.get(&key).map(|b| b.page);
                let (mut opts, fit, pref) = self.store.resolve_view(src.id());
                // A PDF that declares right-to-left reading gets it until the reader
                // picks a layout for the series or the book. (L2R is the PDF default and
                // often written without meaning it, so only R2L is honoured.)
                if pref == PrefSource::Default && src.prefers_rtl() == Some(true) {
                    opts.rtl = true;
                }
                let page = if let Some((p, _)) = jump {
                    p.min(src.len() - 1)
                } else if start > 0 {
                    start
                } else if from_start {
                    0
                } else {
                    saved_page.unwrap_or(0).min(src.len() - 1)
                };
                let generation = self.decoder.set_source(src.clone());
                if let Some(pr) = self
                    .rs
                    .renderer
                    .write()
                    .callback_resources
                    .get_mut::<PageRenderer>()
                {
                    pr.pages.clear();
                }
                let n = src.len();
                let sizes = vec![None; n];
                let layout = Layout::compute(&sizes, &opts);
                self.text = None;
                self.book = Some(Book {
                    src,
                    generation,
                    sizes,
                    failed: vec![None; n],
                    opts,
                    layout,
                    page,
                    fit,
                    zoom: 1.0,
                    pan: Vec2::ZERO,
                    overflow: Vec2::ZERO,
                    pan_to: Some(PanTo::Start),
                    pref,
                    anim: None,
                    scroll: 0.0,
                    scroll_max_last: 0.0,
                    detect_webtoon: pref == PrefSource::Default,
                });
                self.error = None;
                self.dirty = true;
                self.view = View::Reader;
                self.opened_at = Instant::now();
            }
            Ok(Loaded::Pages(..)) => {
                self.error = Some(tf("err.no_images", &[&path.display().to_string()]))
            }
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    /// Read the open novel again in another encoding (`None` = detect it), at about the
    /// same place, and remember the choice for this book.
    fn set_text_encoding(&mut self, pick: Option<String>) {
        let Some(tb) = &self.text else { return };
        let path = tb.path.clone();
        let progress = tb.progress() as f64;
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(e) => {
                self.error = Some(e.to_string());
                return;
            }
        };
        let doc = manga_readers_room::text::TextDoc::from_bytes_as(&bytes, pick.as_deref());
        // offsets count bytes of the decoded text, which change with the encoding
        let offset = (progress * doc.total_len() as f64) as usize;
        let mut t = TextBook::from_doc(&path, doc, offset);
        if let Some(old) = &self.text {
            t.show_toc = old.show_toc;
        }
        self.text = Some(t);
        self.store
            .books
            .entry(Store::key(&path))
            .or_default()
            .encoding = pick;
        self.dirty = true;
    }

    /// Copy the open book's position and view into the store (without writing to disk).
    fn sync_book_state(&mut self) {
        let now = now_secs();
        if let Some(b) = &self.book {
            let own = b.pref == PrefSource::Book;
            self.store.books.insert(
                Store::key(b.src.id()),
                BookState {
                    page: b.page,
                    page_count: b.src.len(),
                    layout: b.opts.clone(),
                    last_opened: now,
                    text_offset: 0,
                    finished: b.layout.spread_of(b.page) + 1 >= b.layout.spreads.len(),
                    fit: own.then_some(b.fit),
                    own_layout: own,
                    off_continue: false,
                    encoding: None,
                },
            );
        }
        if let Some(t) = &self.text {
            let e = self.store.books.entry(Store::key(&t.path)).or_default();
            e.text_offset = t.offset();
            e.page_count = t.doc.total_len();
            e.finished = t.at_end();
            e.last_opened = now;
            e.off_continue = false;
        }
        self.store.high_quality = self.filters.high_quality;
        self.store.sharpen = self.filters.sharpen;
    }

    fn save_book(&mut self) {
        self.sync_book_state();
        self.store.save();
        self.dirty = false;
        self.last_save = Instant::now();
    }

    fn pump_events(&mut self) {
        let mut relayout = false;
        while let Ok(ev) = self.decoder.events.try_recv() {
            let Some(book) = &mut self.book else { continue };
            match ev {
                Event::Size {
                    generation,
                    index,
                    size,
                } if generation == book.generation => {
                    book.sizes[index] = Some(size);
                    relayout = true;
                }
                Event::Decoded {
                    generation,
                    index,
                    orig_size,
                    page,
                } if generation == book.generation => {
                    if book.sizes[index].is_none() {
                        book.sizes[index] = Some(orig_size);
                        relayout = true;
                    }
                    self.rs
                        .renderer
                        .write()
                        .callback_resources
                        .get_mut::<PageRenderer>()
                        .unwrap()
                        .pages
                        .insert(index, page);
                }
                Event::Failed {
                    generation,
                    index,
                    error,
                } if generation == book.generation => {
                    book.failed[index] = Some(error);
                }
                _ => {}
            }
        }
        if relayout && let Some(b) = &mut self.book {
            if b.detect_webtoon
                && let Some(webtoon) = looks_like_webtoon(&b.sizes)
            {
                b.detect_webtoon = false;
                if webtoon {
                    b.opts.mode = ViewMode::Scroll;
                    b.scroll = 0.0;
                }
            }
            b.layout = Layout::compute(&b.sizes, &b.opts);
        }
    }

    /// Ask the decoder for the current spread first, then neighbours; evict far pages.
    fn schedule(&mut self) {
        let Some(book) = &self.book else { return };
        let cur = book.layout.spread_of(book.page) as isize;
        let mut order: Vec<usize> = Vec::new();
        let mut push_spread = |s: isize| {
            if s >= 0 && (s as usize) < book.layout.len() {
                order.extend(book.layout.spreads[s as usize].pages());
            }
        };
        push_spread(cur);
        for d in 1..=AHEAD.max(BEHIND) {
            if d <= AHEAD {
                push_spread(cur + d);
            }
            if d <= BEHIND {
                push_spread(cur - d);
            }
        }
        let failed = &book.failed;
        let page = book.page;
        let mut r = self.rs.renderer.write();
        let pr = r.callback_resources.get_mut::<PageRenderer>().unwrap();
        let wanted: Vec<usize> = order
            .iter()
            .copied()
            .filter(|p| !pr.pages.contains_key(p) && failed[*p].is_none())
            .collect();
        // Evict farthest-from-current pages that are outside the prefetch window.
        let mut total: usize = pr.pages.values().map(|p| p.bytes).sum();
        if total > GPU_BUDGET {
            let mut keys: Vec<usize> = pr
                .pages
                .keys()
                .copied()
                .filter(|k| !order.contains(k))
                .collect();
            keys.sort_by_key(|k| std::cmp::Reverse(k.abs_diff(page)));
            for k in keys {
                if total <= GPU_BUDGET {
                    break;
                }
                if let Some(p) = pr.pages.remove(&k) {
                    total -= p.bytes;
                }
            }
        }
        drop(r);
        self.decoder.request(wanted);
    }

    fn go(&mut self, delta: isize) {
        let Some(b) = &mut self.book else { return };
        let p = b.layout.step(b.page, delta);
        if p != b.page {
            b.page = p;
            b.scroll = 0.0;
            b.pan_to = Some(if delta > 0 { PanTo::Start } else { PanTo::End });
            if self.store.view.page_turn_anim {
                // The new spread slides in from the side the reader is turning toward.
                let sign = if (delta > 0) != b.opts.rtl { 1.0 } else { -1.0 };
                b.anim = Some((Instant::now(), sign));
            }
            self.dirty = true;
            self.next_armed = None;
            self.turned_at = Some(Instant::now());
            self.turn_wait = Some(Instant::now());
            self.last_turn = Instant::now();
        } else if delta > 0 {
            self.past_last_page();
        } else {
            self.next_armed = None;
        }
    }

    fn go_to(&mut self, page: usize) {
        if let Some(b) = &mut self.book {
            let p = page.min(b.src.len().saturating_sub(1));
            b.page = b.layout.spreads[b.layout.spread_of(p)].first;
            b.pan_to = Some(PanTo::Start);
            self.dirty = true;
            self.last_turn = Instant::now();
        }
    }

    /// Change the book's view. Unless the reader chose "this book only", the change is
    /// remembered for the whole series, so the next volume opens the same way.
    fn update_layout(&mut self, f: impl FnOnce(&mut LayoutOpts, &mut Fit, &Layout, usize)) {
        let Some(b) = &mut self.book else { return };
        let before = (b.opts.mode, b.opts.rtl, b.opts.cover_alone, b.fit);
        f(&mut b.opts, &mut b.fit, &b.layout, b.page);
        b.layout = Layout::compute(&b.sizes, &b.opts);
        b.page = b.layout.spreads[b.layout.spread_of(b.page)].first;
        let after = (b.opts.mode, b.opts.rtl, b.opts.cover_alone, b.fit);
        if before != after && b.pref != PrefSource::Book {
            self.store.remember_series(b.src.id(), &b.opts, b.fit);
            b.pref = PrefSource::Series;
        }
        self.dirty = true;
    }

    /// Re-read the inherited view after a default or series setting changed.
    fn reapply_prefs(&mut self) {
        self.sync_book_state();
        let auto_wide = self.store.view.auto_wide_single;
        let Some(b) = &mut self.book else { return };
        if b.pref == PrefSource::Book {
            b.opts.wide_ratio = if auto_wide { 1.0 } else { NEVER_WIDE };
        } else {
            let (mut o, fit, pref) = self.store.resolve_view(b.src.id());
            o.forced_single = std::mem::take(&mut b.opts.forced_single);
            b.opts = o;
            b.fit = fit;
            b.pref = pref;
        }
        b.layout = Layout::compute(&b.sizes, &b.opts);
        b.page = b.layout.spreads[b.layout.spread_of(b.page)].first;
        b.pan_to = Some(PanTo::Start);
        self.dirty = true;
    }

    /// "Next" was pressed on the last spread.
    fn past_last_page(&mut self) {
        let Some(b) = &self.book else { return };
        let path = b.src.id().to_path_buf();
        let next = || self.neighbour(&path, 1);
        match self.store.view.next_volume {
            NextVolume::Never => self.show_toast(t("toast.last_page").to_string()),
            NextVolume::Immediate => match next() {
                Some(p) => self.open(&p),
                None => self.show_toast(t("toast.no_next").to_string()),
            },
            NextVolume::Confirm => {
                // A held-down key repeats; only a fresh press after the notice opens.
                match self.next_armed.clone() {
                    Some((p, at)) => {
                        if at.elapsed() > Duration::from_millis(350) {
                            self.open(&p);
                        }
                    }
                    None => match next() {
                        Some(p) => {
                            let title = self.book_title(&p);
                            self.show_toast(tf("toast.next", &[&title]));
                            self.next_armed = Some((p, Instant::now()));
                        }
                        None => self.show_toast(t("toast.no_next").to_string()),
                    },
                }
            }
        }
    }

    /// The bookmark on the page (spread) or text screen now showing, if any.
    fn bookmark_here(&self) -> Option<usize> {
        if let Some(b) = &self.book {
            let id = b.src.id();
            let sp = b.layout.spreads.get(b.layout.spread_of(b.page))?;
            let pages = [Some(sp.first), sp.second];
            return self
                .store
                .bookmarks
                .iter()
                .position(|m| m.book == id && pages.contains(&Some(m.page)));
        }
        let t = self.text.as_ref()?;
        let here = t.offset();
        // the same screen: within a few hundred characters of where it was set
        self.store
            .bookmarks
            .iter()
            .position(|m| m.book == t.path && m.text_offset.abs_diff(here) < 300)
    }

    fn toggle_bookmark(&mut self) {
        if let Some(i) = self.bookmark_here() {
            self.store.bookmarks.remove(i);
            self.show_toast(t("bm.removed").to_string());
        } else if let Some(b) = &self.book {
            let sp = b.layout.spreads[b.layout.spread_of(b.page)];
            let page = sp.second.map(|s| s.min(sp.first)).unwrap_or(sp.first);
            self.store
                .bookmarks
                .push(manga_readers_room::settings::Bookmark {
                    book: b.src.id().to_path_buf(),
                    page,
                    created: manga_readers_room::settings::now_secs(),
                    ..Default::default()
                });
            self.show_toast(tf("bm.added", &[&(page + 1).to_string()]));
        } else if let Some(tb) = &self.text {
            let para = tb.pos.0;
            let excerpt: String = tb
                .doc
                .paras
                .iter()
                .skip(para)
                .find(|p| !p.trim().is_empty())
                .map(|p| p.trim().chars().take(80).collect())
                .unwrap_or_default();
            self.store
                .bookmarks
                .push(manga_readers_room::settings::Bookmark {
                    book: tb.path.clone(),
                    text_offset: tb.offset(),
                    excerpt,
                    created: manga_readers_room::settings::now_secs(),
                    ..Default::default()
                });
            self.show_toast(tf(
                "bm.added_text",
                &[&format!("{:.0}", tb.progress() * 100.0)],
            ));
        } else {
            return;
        }
        self.store.touch();
        self.dirty = true;
    }

    /// The next or previous volume: in the library's stack (the reader's own order and
    /// merges), else among the files beside the book.
    fn neighbour(&self, path: &Path, delta: isize) -> Option<PathBuf> {
        if self.store.entries.iter().any(|e| e.path == path) {
            self.store.neighbour(path, delta)
        } else {
            library::neighbour_on_disk(path, delta)
        }
    }

    fn book_title(&self, path: &Path) -> String {
        self.store
            .entries
            .iter()
            .find(|e| e.path == path)
            .map(|e| e.title.clone())
            .unwrap_or_else(|| library::display_title(path))
    }

    fn open_neighbour(&mut self, delta: isize) {
        let Some(b) = &self.book else { return };
        let id = b.src.id().to_path_buf();
        match self.neighbour(&id, delta) {
            Some(p) => self.open(&p),
            None => self.show_toast(
                t(if delta > 0 {
                    "toast.no_next"
                } else {
                    "toast.no_prev"
                })
                .to_string(),
            ),
        }
    }

    fn show_toast(&mut self, msg: String) {
        self.toast = Some((msg, Instant::now()));
    }

    /// Space / wheel on a page taller than the window: scroll first, turn at the edge.
    fn scroll_or_turn(&mut self, dir: isize, step: f32) {
        let Some(b) = &mut self.book else { return };
        if b.opts.mode == ViewMode::Scroll {
            let at_end = b.page + 1 >= b.src.len() && b.scroll >= b.scroll_max_last - 0.5;
            if dir > 0 && at_end {
                self.past_last_page();
            } else {
                b.scroll += dir as f32 * step;
                self.dirty = true;
                self.last_turn = Instant::now();
            }
            return;
        }
        let oy = b.overflow.y;
        if oy > 0.5 {
            if dir > 0 && b.pan.y > -oy + 0.5 {
                b.pan.y = (b.pan.y - step).max(-oy);
                return;
            }
            if dir < 0 && b.pan.y < oy - 0.5 {
                b.pan.y = (b.pan.y + step).min(oy);
                return;
            }
        }
        self.go(dir);
    }

    fn zoom_by(&mut self, factor: f32, anchor: Option<egui::Pos2>) {
        let c = self.view_rect.center();
        let Some(b) = &mut self.book else { return };
        let z = (b.zoom * factor).clamp(0.25, 8.0);
        let k = z / b.zoom;
        b.zoom = z;
        b.pan = match anchor {
            Some(p) => {
                // keep the point under the cursor where it is
                let d = p - c - b.pan;
                p - c - d * k
            }
            None => b.pan * k,
        };
    }

    fn handle_input(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        if self.text.is_some() {
            self.handle_text_input(ctx);
            return;
        }
        // A vertical strip has no reading direction: arrows always mean down/up.
        let rtl = self
            .book
            .as_ref()
            .map(|b| b.opts.rtl && b.opts.mode != ViewMode::Scroll)
            .unwrap_or(false);
        // In RTL books the "next" arrow points left, like turning a real manga page.
        let (left, right) = if rtl { (1, -1) } else { (-1, 1) };
        let mut nav = 0isize;
        let mut advance = 0isize;
        let mut actions = Vec::new();
        let mut wheel = self.wheel_acc;
        let mut zoom = 0.0f32;
        let pointer = ctx.input(|i| i.pointer.latest_pos());
        // Wheel over a menu or window scrolls that, not the book.
        let popup_open = egui::Popup::is_any_open(ctx);
        let over_popup = popup_open
            || pointer
                .and_then(|p| ctx.layer_id_at(p))
                .is_some_and(|l| l.order != egui::Order::Background);
        ctx.input(|i| {
            for ev in &i.events {
                match ev {
                    egui::Event::MouseWheel {
                        unit,
                        delta,
                        modifiers,
                        ..
                    } if !over_popup => {
                        // A wheel notch is one step; trackpads send many small deltas,
                        // so those are accumulated first.
                        let step = match unit {
                            egui::MouseWheelUnit::Point => 80.0,
                            _ => 1.0,
                        };
                        if modifiers.command {
                            zoom += delta.y / step;
                        } else {
                            wheel += delta.y / step;
                        }
                    }
                    egui::Event::PointerButton {
                        button,
                        pressed: true,
                        ..
                    } => match button {
                        egui::PointerButton::Extra1 => nav -= 1,
                        egui::PointerButton::Extra2 => nav += 1,
                        _ => {}
                    },
                    egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } => match key {
                        Key::ArrowLeft => nav += left,
                        Key::ArrowRight => nav += right,
                        Key::Space if modifiers.shift => advance -= 1,
                        Key::ArrowDown | Key::PageDown | Key::Space => advance += 1,
                        Key::ArrowUp | Key::PageUp | Key::Backspace => advance -= 1,
                        Key::Home => actions.push(Action::First),
                        Key::End => actions.push(Action::Last),
                        Key::D => actions.push(Action::ToggleDouble),
                        Key::R => actions.push(Action::ToggleRtl),
                        Key::C | Key::S => actions.push(Action::SwapPairs),
                        Key::Q => actions.push(Action::ToggleQuality),
                        Key::B => actions.push(Action::Bookmark),
                        Key::Tab => actions.push(Action::ToggleUi),
                        Key::F | Key::F11 => actions.push(Action::Fullscreen),
                        Key::Enter if modifiers.alt => actions.push(Action::Fullscreen),
                        Key::Escape if !popup_open => actions.push(Action::ExitFullscreen),
                        Key::O if modifiers.command => actions.push(Action::OpenFile),
                        Key::Comma if modifiers.command => actions.push(Action::Settings),
                        Key::Questionmark => actions.push(Action::Help),
                        Key::Slash if modifiers.shift => actions.push(Action::Help),
                        Key::Num1 => actions.push(Action::Fit(Fit::Page)),
                        Key::Num2 => actions.push(Action::Fit(Fit::Width)),
                        Key::Num3 => actions.push(Action::Fit(Fit::Height)),
                        Key::Num4 => actions.push(Action::Fit(Fit::Original)),
                        Key::Plus | Key::Equals => zoom += 1.0,
                        Key::Minus => zoom -= 1.0,
                        Key::Num0 => actions.push(Action::ZoomReset),
                        Key::OpenBracket => actions.push(Action::Volume(-1)),
                        Key::CloseBracket => actions.push(Action::Volume(1)),
                        _ => {}
                    },
                    _ => {}
                }
            }
            for f in &i.raw.dropped_files {
                actions.push(Action::Dropped(f.path().to_path_buf()));
            }
        });
        let notches = wheel.trunc();
        self.wheel_acc = wheel - notches;
        let wheel_steps = -(notches as isize);
        if zoom != 0.0 {
            self.zoom_by(1.15f32.powf(zoom), pointer);
        }
        let view_h = self.view_rect.height();
        for _ in 0..advance.abs() {
            self.scroll_or_turn(advance.signum(), view_h * 0.85);
        }
        for _ in 0..wheel_steps.abs() {
            match self.store.view.wheel {
                WheelMode::ScrollThenTurn => self.scroll_or_turn(wheel_steps.signum(), 120.0),
                WheelMode::Turn => self.go(wheel_steps.signum()),
            }
        }
        if nav != 0 {
            self.go(nav);
        }
        for a in actions {
            self.act(ctx, a);
        }
    }

    fn act(&mut self, ctx: &egui::Context, a: Action) {
        match a {
            Action::First => self.go_to(0),
            Action::Last => self.go_to(usize::MAX),
            Action::ToggleDouble => self.update_layout(|o, _, _, _| {
                o.mode = match o.mode {
                    ViewMode::Double => ViewMode::Single,
                    ViewMode::Single | ViewMode::Scroll => ViewMode::Double,
                }
            }),
            Action::SetMode(m) => self.update_layout(|o, _, _, _| o.mode = m),
            Action::ToggleRtl => self.update_layout(|o, _, _, _| o.rtl = !o.rtl),
            Action::ToggleCover => self.update_layout(|o, _, _, _| o.cover_alone = !o.cover_alone),
            // One key for "the pairs are off by one": on the first spread that is the
            // cover setting; further in, re-pair from the page on screen.
            Action::SwapPairs => self.update_layout(|o, _, layout, page| {
                let s = layout.spread_of(page);
                if s == 0 {
                    o.cover_alone = !o.cover_alone;
                } else {
                    let first = layout.spreads[s].first;
                    if !o.forced_single.remove(&first) {
                        o.forced_single.insert(first);
                    }
                }
            }),
            Action::Fit(f) => {
                self.update_layout(|_, fit, _, _| *fit = f);
                if let Some(b) = &mut self.book {
                    b.zoom = 1.0;
                    b.pan_to = Some(PanTo::Start);
                }
            }
            Action::ZoomReset => {
                if let Some(b) = &mut self.book {
                    b.zoom = 1.0;
                    b.pan_to = Some(PanTo::Start);
                }
            }
            Action::ToggleOwn => {
                if let Some(b) = &mut self.book {
                    if b.pref == PrefSource::Book {
                        b.pref = PrefSource::Default;
                        self.reapply_prefs();
                    } else {
                        b.pref = PrefSource::Book;
                        self.dirty = true;
                    }
                }
            }
            Action::ResetBook => {
                if let Some(b) = &mut self.book {
                    b.pref = PrefSource::Default;
                    b.opts.forced_single.clear();
                    b.zoom = 1.0;
                    self.reapply_prefs();
                }
            }
            Action::Volume(d) => self.open_neighbour(d),
            Action::ToggleQuality => {
                self.filters.high_quality = !self.filters.high_quality;
                self.dirty = true;
            }
            Action::ToggleUi => self.show_ui = !self.show_ui,
            Action::Settings => self.settings.open = !self.settings.open,
            Action::Help => self.show_help = !self.show_help,
            Action::Fullscreen => {
                let fs = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!fs));
            }
            Action::ExitFullscreen => {
                if self.show_help {
                    self.show_help = false;
                } else if self.settings.open {
                    self.settings.open = false;
                } else if ctx.input(|i| i.viewport().fullscreen.unwrap_or(false)) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false))
                } else if self.view == View::Reader {
                    self.act(ctx, Action::Library);
                }
            }
            Action::Library => {
                self.opening = None;
                self.save_book();
                self.book = None;
                self.text = None;
                self.next_armed = None;
                self.toast = None;
                if let Some(pr) = self
                    .rs
                    .renderer
                    .write()
                    .callback_resources
                    .get_mut::<PageRenderer>()
                {
                    pr.pages.clear();
                }
                self.view = View::Library;
            }
            Action::OpenFile => {
                if let Some(p) = rfd::FileDialog::new()
                    .add_filter(
                        t("dlg.books"),
                        &[
                            "zip", "cbz", "rar", "cbr", "7z", "cb7", "epub", "pdf", "txt", "jpg",
                            "jpeg", "png", "webp", "gif", "bmp", "avif", "jxl",
                        ],
                    )
                    .pick_file()
                {
                    self.open(&p);
                }
            }
            Action::OpenFolder => {
                if let Some(p) = rfd::FileDialog::new().pick_folder() {
                    self.open(&p);
                }
            }
            Action::Dropped(p) => self.dropped(ctx, &p),
            Action::Bookmark => self.toggle_bookmark(),
        }
    }

    fn handle_text_input(&mut self, ctx: &egui::Context) {
        let mut nav = 0isize;
        let mut actions = Vec::new();
        let mut toc = false;
        let mut wheel = self.wheel_acc;
        // Esc on an open menu only closes the menu.
        let popup_open = egui::Popup::is_any_open(ctx);
        ctx.input(|i| {
            for ev in &i.events {
                match ev {
                    egui::Event::PointerButton {
                        button,
                        pressed: true,
                        ..
                    } => match button {
                        egui::PointerButton::Extra1 => nav -= 1,
                        egui::PointerButton::Extra2 => nav += 1,
                        _ => {}
                    },
                    egui::Event::MouseWheel { unit, delta, .. } => {
                        let step = match unit {
                            egui::MouseWheelUnit::Point => 80.0,
                            _ => 1.0,
                        };
                        wheel += delta.y / step;
                    }
                    egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } => match key {
                        Key::Space if modifiers.shift => nav -= 1,
                        Key::Comma if modifiers.command => actions.push(Action::Settings),
                        Key::Questionmark => actions.push(Action::Help),
                        Key::Slash if modifiers.shift => actions.push(Action::Help),
                        Key::ArrowRight | Key::ArrowDown | Key::PageDown | Key::Space => nav += 1,
                        Key::ArrowLeft | Key::ArrowUp | Key::PageUp | Key::Backspace => nav -= 1,
                        Key::Home => actions.push(Action::First),
                        Key::End => actions.push(Action::Last),
                        Key::T => toc = true,
                        Key::B => actions.push(Action::Bookmark),
                        Key::Tab => actions.push(Action::ToggleUi),
                        Key::F | Key::F11 => actions.push(Action::Fullscreen),
                        Key::Escape if !popup_open => actions.push(Action::ExitFullscreen),
                        Key::O if modifiers.command => actions.push(Action::OpenFile),
                        _ => {}
                    },
                    _ => {}
                }
            }
            for f in &i.raw.dropped_files {
                actions.push(Action::Dropped(f.path().to_path_buf()));
            }
        });
        let notches = wheel.trunc();
        self.wheel_acc = wheel - notches;
        nav -= notches as isize;
        if let Some(t) = &mut self.text {
            if nav != 0 {
                t.turn(nav);
            }
            if toc {
                t.show_toc = !t.show_toc;
            }
        }
        for a in actions {
            match a {
                Action::First => {
                    if let Some(t) = &mut self.text {
                        t.jump_para(0);
                    }
                }
                Action::Last => {
                    if let Some(t) = &mut self.text {
                        t.jump_fraction(1.0);
                    }
                }
                a => self.act(ctx, a),
            }
        }
    }

    fn text_top_bar(&mut self, ui: &mut egui::Ui) {
        let (mut a1, mut a3) = (None, None);
        let Some(tb) = &self.text else { return };
        let title = tb.title();
        let chapter = tb
            .doc
            .chapter_at(tb.pos.0)
            .map(|c| c.title.clone())
            .unwrap_or_default();
        let sub = if chapter.is_empty() {
            format!("{:.0}%", tb.progress() * 100.0)
        } else {
            format!("{chapter} · {:.0}%", tb.progress() * 100.0)
        };
        let before = self.store.text_style.clone();
        let mut toc = false;
        let marked = self.bookmark_here().is_some();
        let detected = tb.doc.encoding;
        let picked = self
            .store
            .books
            .get(&Store::key(&tb.path))
            .and_then(|b| b.encoding.clone());
        let mut pick: Option<Option<String>> = None;
        // both the centre and the right zone edit the style
        let style = std::cell::RefCell::new(self.store.text_style.clone());
        ui_kit::three_zones(
            ui,
            |ui| {
                if ui_kit::ghost_button(ui, &format!("‹ {}", t("lib.library")))
                    .on_hover_text("Esc")
                    .clicked()
                {
                    a1 = Some(Action::Library);
                }
                ui_kit::bar_divider(ui);
                bar_title(ui, &title, &sub);
            },
            |ui| {
                let st = &mut *style.borrow_mut();
                if ui_kit::ghost_button(ui, t("txt.toc_short"))
                    .on_hover_text("T")
                    .clicked()
                {
                    toc = true;
                }
                ui_kit::bar_divider(ui);
                for (th, key) in [
                    (TextTheme::Paper, "txt.theme.paper"),
                    (TextTheme::Sepia, "txt.theme.sepia"),
                    (TextTheme::Dark, "txt.theme.dark"),
                    (TextTheme::Black, "txt.theme.black"),
                ] {
                    if swatch(ui, text_view::palette(th).bg, st.theme == th)
                        .on_hover_text(t(key))
                        .clicked()
                    {
                        st.theme = th;
                    }
                }
                ui_kit::bar_divider(ui);
                ui_kit::segmented(
                    ui,
                    &mut st.two_page,
                    &[(false, t("view.single")), (true, t("view.double"))],
                );
                ui.add_space(6.0);
                text_view::font_picker(ui, st, 150.0);
                ui.add_space(6.0);
                if ui_kit::ghost_button(ui, "A−").clicked() {
                    st.size = (st.size - 1.0).max(12.0);
                }
                ui.label(
                    egui::RichText::new(format!("{:.0}", st.size))
                        .size(12.0)
                        .color(ui_kit::pal(ui).dim),
                );
                if ui_kit::ghost_button(ui, "A+").clicked() {
                    st.size = (st.size + 1.0).min(40.0);
                }
            },
            |ui| {
                if ui_kit::icon_button(ui, "?", t("help.title")).clicked() {
                    a3 = Some(Action::Help);
                }
                if ui_kit::icon_button(ui, "⚙", t("set.title")).clicked() {
                    a3 = Some(Action::Settings);
                }
                let tip = if marked { t("bm.remove") } else { t("bm.add") };
                if ui_kit::icon_button(ui, if marked { "🔖✔" } else { "🔖" }, &format!("{tip} (B)"))
                    .clicked()
                {
                    a3 = Some(Action::Bookmark);
                }
                ui.menu_button(t("txt.layout"), |ui| {
                    let st = &mut *style.borrow_mut();
                    ui.set_min_width(260.0);
                    ui.set_max_width(300.0);
                    ui_kit::section(ui, t("txt.layout"));
                    ui.add(
                        egui::Slider::new(&mut st.line_height, 1.2..=2.6)
                            .text(t("txt.line_height")),
                    );
                    ui.add(egui::Slider::new(&mut st.para_gap, 0.0..=1.5).text(t("txt.para_gap")));
                    ui.add(egui::Slider::new(&mut st.margin, 0.0..=0.15).text(t("txt.margin")));
                    ui.add(egui::Slider::new(&mut st.measure, 20.0..=60.0).text(t("txt.measure")));
                    menu_switch(ui, t("txt.two_page"), &mut st.two_page, || {});
                    menu_switch(ui, t("txt.justify"), &mut st.justify, || {});
                    menu_switch(ui, t("txt.indent"), &mut st.indent, || {});
                    ui.separator();
                    ui_kit::section(ui, t("txt.encoding"));
                    if let Some(p) = encoding_picker(ui, picked.as_deref(), detected) {
                        if p != picked {
                            pick = Some(p);
                        }
                    }
                    ui.separator();
                    if ui.button(t("txt.defaults")).clicked() {
                        *st = Default::default();
                    }
                });
            },
        );
        self.store.text_style = style.into_inner();
        if toc && let Some(tb) = &mut self.text {
            tb.show_toc = !tb.show_toc;
        }
        if let Some(p) = pick {
            self.set_text_encoding(p);
        }
        if self.store.text_style != before {
            self.dirty = true;
        }
        if let Some(a) = a1.or(a3) {
            self.act(ui.ctx(), a);
        }
    }

    fn text_bottom_bar(&mut self, ui: &mut egui::Ui) {
        let Some(t) = &mut self.text else { return };
        let p = ui_kit::pal(ui);
        let old = t.progress() * 100.0;
        let mut pct = old;
        let changed = ui
            .horizontal(|ui| {
                ui.set_min_height(ui_kit::CONTROL_H);
                ui.add_space(8.0);
                ui.spacing_mut().slider_width = (ui.available_width() - 64.0).max(80.0);
                let r = ui.add(egui::Slider::new(&mut pct, 0.0..=100.0).show_value(false));
                ui.label(
                    egui::RichText::new(format!("{old:.1}%"))
                        .size(12.0)
                        .color(p.dim),
                );
                // the slider can report a change from its own rounding; only act on real moves
                r.changed() && (r.dragged() || r.has_focus()) && (pct - old).abs() > 0.01
            })
            .inner;
        if changed {
            t.jump_fraction(pct / 100.0);
            self.dirty = true;
        }
    }

    fn draw_text(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let st = self.store.text_style.clone();
        let want = (st.font, st.custom_font.clone(), st.custom_font_index);
        if self.font_for.as_ref() != Some(&want) {
            self.font_name = text_view::install_font(&ctx, &st);
            self.font_for = Some(want);
            if let Some(t) = &mut self.text {
                t.clear_cache();
            }
            // The new font family only exists from the next pass on.
            ui.painter()
                .rect_filled(ui.max_rect(), 0.0, text_view::palette(st.theme).bg);
            ctx.request_repaint();
            return;
        }
        let Some(t) = &mut self.text else { return };
        if let Some(p) = text_view::toc(&ctx, t) {
            t.jump_para(p);
            self.dirty = true;
        }
        let full = ui.max_rect();
        let resp = ui.interact(full, ui.scope_id().with("text"), egui::Sense::click());
        if text_view::draw(ui, t, &st) {
            self.dirty = true;
        }
        if resp.clicked()
            && let Some(pos) = resp.interact_pointer_pos()
        {
            // left third = back, rest = forward (like most e-readers)
            let d = if pos.x < full.left() + full.width() / 3.0 {
                -1
            } else {
                1
            };
            t.turn(d);
            ctx.request_repaint();
        }
    }

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        let (mut a1, mut a2, mut a3) = (None, None, None);
        let Some(b) = &self.book else { return };
        let mut mode = b.opts.mode;
        let mut rtl = b.opts.rtl;
        let title = b.src.title().to_string();
        let n = b.src.len();
        let spread = b.layout.spreads[b.layout.spread_of(b.page)];
        let pages = match spread.second {
            Some(s) => format!("{}–{}", spread.first.min(s) + 1, spread.first.max(s) + 1),
            None => (spread.first + 1).to_string(),
        };
        let marked = self.bookmark_here().is_some();
        ui_kit::three_zones(
            ui,
            |ui| {
                if ui_kit::ghost_button(ui, &format!("‹ {}", t("lib.library")))
                    .on_hover_text("Esc")
                    .clicked()
                {
                    a1 = Some(Action::Library);
                }
                ui_kit::bar_divider(ui);
                bar_title(ui, &title, &tf("bar.pages", &[&pages, &n.to_string()]));
            },
            |ui| {
                if ui_kit::segmented(
                    ui,
                    &mut mode,
                    &[
                        (ViewMode::Single, t("view.single")),
                        (ViewMode::Double, t("view.double")),
                        (ViewMode::Scroll, t("view.scroll")),
                    ],
                ) {
                    a2 = Some(Action::SetMode(mode));
                }
                ui.add_space(8.0);
                if ui_kit::segmented(
                    ui,
                    &mut rtl,
                    &[(false, t("view.ltr")), (true, t("view.rtl"))],
                ) {
                    a2 = Some(Action::ToggleRtl);
                }
                ui.add_space(4.0);
                if ui_kit::ghost_button(ui, &format!("⇄ {}", t("view.swap_short")))
                    .on_hover_text(t("img.swap_tip"))
                    .clicked()
                {
                    a2 = Some(Action::SwapPairs);
                }
            },
            |ui| {
                if ui_kit::icon_button(ui, "?", t("help.title")).clicked() {
                    a3 = Some(Action::Help);
                }
                if ui_kit::icon_button(ui, "⚙", t("set.title")).clicked() {
                    a3 = Some(Action::Settings);
                }
                let tip = if marked { t("bm.remove") } else { t("bm.add") };
                if ui_kit::icon_button(ui, if marked { "🔖✔" } else { "🔖" }, &format!("{tip} (B)"))
                    .clicked()
                {
                    a3 = Some(Action::Bookmark);
                }
                ui.menu_button(t("view.menu"), |ui| {
                    if let Some(a) = self.view_menu(ui, false) {
                        a3 = Some(a);
                        ui.close();
                    }
                });
            },
        );
        if let Some(a) = a1.or(a2).or(a3) {
            self.act(ui.ctx(), a);
        }
    }

    /// The "View" menu, also shown on right-click over the page.
    fn view_menu(&mut self, ui: &mut egui::Ui, context: bool) -> Option<Action> {
        let b = self.book.as_ref()?;
        let p = ui_kit::pal(ui);
        let mut act = None;
        ui.set_min_width(260.0);
        ui.set_max_width(270.0);
        ui.spacing_mut().button_padding = egui::vec2(8.0, 6.0);
        let scope = match b.pref {
            PrefSource::Default => t("view.scope.default"),
            PrefSource::Series => t("view.scope.series"),
            PrefSource::Book => t("view.scope.book"),
        };
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(t("view.scope")).size(12.0).color(p.dim));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(egui::RichText::new(scope).size(12.0).strong());
            });
        });
        ui_kit::section(ui, t("view.sec.fit"));
        let mut fit = b.fit;
        if ui_kit::segmented(
            ui,
            &mut fit,
            &[
                (Fit::Page, t("fit.page.short")),
                (Fit::Width, t("fit.width.short")),
                (Fit::Height, t("fit.height.short")),
                (Fit::Original, t("fit.original.short")),
            ],
        ) {
            act = Some(Action::Fit(fit));
        }
        ui_kit::section(ui, t("view.sec.pairs"));
        let mut cover = b.opts.cover_alone;
        menu_switch(ui, t("set.row.cover"), &mut cover, || {
            act = Some(Action::ToggleCover)
        });
        if menu_item(ui, &format!("⇄ {}", t("view.swap_short")), "C") {
            act = Some(Action::SwapPairs);
        }
        ui_kit::section(ui, t("view.sec.quality"));
        let mut hq = self.filters.high_quality;
        menu_switch(ui, t("img.hq_short"), &mut hq, || {
            act = Some(Action::ToggleQuality)
        });
        ui.menu_button(t("img.adjust_more"), |ui| {
            ui.set_min_width(240.0);
            ui.add_enabled(
                self.filters.high_quality,
                egui::Slider::new(&mut self.filters.sharpen, 0.0..=1.0).text(t("img.sharpen")),
            );
            ui.add(
                egui::Slider::new(&mut self.filters.brightness, -0.3..=0.3)
                    .text(t("img.brightness")),
            );
            ui.add(
                egui::Slider::new(&mut self.filters.contrast, 0.5..=1.8).text(t("img.contrast")),
            );
            ui.add(egui::Slider::new(&mut self.filters.gamma, 0.5..=2.0).text(t("img.gamma")));
            if ui.button(t("img.reset")).clicked() {
                self.filters.brightness = 0.0;
                self.filters.contrast = 1.0;
                self.filters.gamma = 1.0;
            }
        });
        ui.separator();
        let b = self.book.as_ref()?;
        let mut own = b.pref == PrefSource::Book;
        menu_switch(ui, t("view.this_book_only"), &mut own, || {
            act = Some(Action::ToggleOwn)
        });
        if ui
            .add(
                egui::Button::new(egui::RichText::new(t("view.reset_book")).color(p.dim))
                    .frame(false),
            )
            .on_hover_text(t("view.reset_book_tip"))
            .clicked()
        {
            act = Some(Action::ResetBook);
        }
        if context {
            ui.separator();
            if menu_item(ui, t("view.fullscreen_short"), "F") {
                act = Some(Action::Fullscreen);
            }
            if menu_item(ui, t("btn.open_file_short"), "Ctrl+O") {
                act = Some(Action::OpenFile);
            }
            if menu_item(ui, t("btn.open_folder_short"), "") {
                act = Some(Action::OpenFolder);
            }
            if menu_item(ui, t("set.title"), "Ctrl+,") {
                act = Some(Action::Settings);
            }
            if menu_item(ui, t("lib.library"), "Esc") {
                act = Some(Action::Library);
            }
        }
        act
    }

    fn bottom_bar(&mut self, ui: &mut egui::Ui) {
        let Some(b) = &self.book else { return };
        let n = b.src.len();
        let mut page = b.page + 1;
        let p = ui_kit::pal(ui);
        let resp = ui
            .horizontal(|ui| {
                ui.set_min_height(ui_kit::CONTROL_H);
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(page.to_string())
                        .size(12.0)
                        .color(p.dim),
                );
                ui.spacing_mut().slider_width = (ui.available_width() - 48.0).max(80.0);
                let r = ui.add(egui::Slider::new(&mut page, 1..=n.max(1)).show_value(false));
                ui.label(egui::RichText::new(n.to_string()).size(12.0).color(p.dim));
                r
            })
            .inner;
        if resp.changed() {
            self.go_to(page - 1);
        }
    }

    fn draw_pages(&mut self, ui: &mut egui::Ui) {
        let full = ui.max_rect();
        self.view_rect = full;
        let dark = ui.visuals().dark_mode;
        let vp = self.store.view.clone();
        let backdrop = backdrop_color(vp.backdrop, dark);
        ui.painter().rect_filled(full, 0.0, backdrop);
        let filters = self.filters;
        let max_dim = self.max_dim as f32;
        let ppp = ui.ctx().pixels_per_point();
        let Some(book) = &mut self.book else {
            return;
        };
        if let Some(e) = &self.error {
            ui.colored_label(Color32::LIGHT_RED, e);
        }
        if book.opts.mode == ViewMode::Scroll {
            self.draw_scroll(ui, full);
            return;
        }

        let resp = ui.interact(
            full,
            ui.scope_id().with("pages"),
            egui::Sense::click_and_drag(),
        );

        let spread = book.layout.spreads[book.layout.spread_of(book.page)];
        let (l, r) = spread.screen_order(book.opts.rtl);
        let size = |p: usize| book.sizes[p].unwrap_or((700, 1000));
        let slots: Vec<(usize, f32)> = [l, r]
            .into_iter()
            .flatten()
            .map(|p| {
                let (w, h) = size(p);
                (p, w as f32 / h.max(1) as f32)
            })
            .collect();
        let gap = if slots.len() == 2 { vp.spread_gap } else { 0.0 };
        let total_aspect: f32 = slots.iter().map(|s| s.1).sum();
        let widest = slots.iter().map(|s| s.1).fold(0.0, f32::max);
        // Pages of a spread share a common height.
        let native_h = slots.iter().map(|s| size(s.0).1).max().unwrap_or(1000) as f32 / ppp;
        let (fw, fh) = (full.width() - gap, full.height());
        let mut h = match book.fit {
            Fit::Page => fh.min(fw / total_aspect),
            Fit::Width => fw / total_aspect,
            Fit::Height => fh,
            Fit::Original => native_h,
        };
        if !vp.upscale_small && book.fit != Fit::Original {
            h = h.min(native_h);
        }
        h *= book.zoom;
        // The page is drawn in one pass, so it cannot be larger than a GPU viewport.
        let limit = max_dim * 0.98 / ppp / widest.max(1.0);
        if h > limit {
            book.zoom *= limit / h;
            h = limit;
        }
        let w_total = h * total_aspect + gap;
        let over = Vec2::new(
            ((w_total - full.width()) / 2.0).max(0.0),
            ((h - full.height()) / 2.0).max(0.0),
        );
        book.overflow = over;
        if let Some(to) = book.pan_to.take() {
            // Start where reading starts: top, and the right edge in RTL books.
            let x = if book.opts.rtl { -over.x } else { over.x };
            book.pan = match to {
                PanTo::Start => Vec2::new(x, over.y),
                PanTo::End => Vec2::new(-x, -over.y),
            };
        }
        if resp.dragged() {
            book.pan += resp.drag_delta();
        }
        book.pan = book.pan.clamp(-over, over);

        let mut slide = 0.0;
        let mut fade = 0.0;
        if let Some((t0, sign)) = book.anim {
            let t = t0.elapsed().as_secs_f32() / 0.16;
            if t < 1.0 {
                slide = sign * 36.0 * (1.0 - t) * (1.0 - t);
                fade = 1.0 - t;
                ui.ctx().request_repaint();
            } else {
                book.anim = None;
            }
        }

        let snap = |v: f32| (v * ppp).round() / ppp;
        let origin = full.center() + book.pan + Vec2::new(slide, 0.0) - Vec2::new(w_total, h) / 2.0;
        let mut x = origin.x;
        let painter = ui.painter_at(full);
        let mut rects = Vec::new();
        let renderer = self.rs.renderer.read();
        let pr = renderer.callback_resources.get::<PageRenderer>().unwrap();
        if slots.iter().all(|(p, _)| pr.pages.contains_key(p))
            && let Some(t) = self.turn_wait.take()
        {
            log::debug!(target: "perf", "turn: page {} on screen {:.1?} after the last turn", book.page + 1, t.elapsed());
        }
        for (p, a) in &slots {
            let w = h * a;
            let rect = Rect::from_min_max(
                egui::pos2(snap(x), snap(origin.y)),
                egui::pos2(snap(x + w), snap(origin.y + h)),
            );
            rects.push(rect);
            if let Some(g) = pr.pages.get(p) {
                gpu::paint_page(&painter, rect, ppp, *p, g, filters);
            } else {
                painter.rect_stroke(
                    rect,
                    0.0,
                    (1.0, Color32::from_gray(90).gamma_multiply(0.5)),
                    egui::StrokeKind::Inside,
                );
                let msg = match &book.failed[*p] {
                    Some(e) => tf("err.read_failed", &[book.src.page_name(*p), e]),
                    None => "…".to_string(),
                };
                painter.text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    msg,
                    egui::FontId::proportional(14.0),
                    Color32::GRAY,
                );
            }
            x += w + gap;
        }
        drop(renderer);

        if vp.gutter_shadow && rects.len() == 2 {
            gutter_shadow(&painter, rects[0], rects[1]);
        }
        if fade > 0.0 {
            painter.rect_filled(full, 0.0, backdrop.gamma_multiply(fade * 0.7));
        }
        if vp.page_number {
            let n = book.src.len();
            let label = match spread.second {
                Some(s) => format!(
                    "{}–{} / {n}",
                    spread.first.min(s) + 1,
                    spread.first.max(s) + 1
                ),
                None => format!("{} / {n}", spread.first + 1),
            };
            let galley = painter.layout_no_wrap(
                label,
                egui::FontId::proportional(13.0),
                Color32::from_gray(230),
            );
            let pos = egui::pos2(
                full.center().x - galley.size().x / 2.0,
                full.bottom() - galley.size().y - 14.0,
            );
            painter.rect_filled(
                Rect::from_min_size(pos, galley.size()).expand2(Vec2::new(9.0, 4.0)),
                10.0,
                Color32::from_black_alpha(130),
            );
            painter.galley(pos, galley, Color32::WHITE);
        }

        let can_pan = over.x > 0.5 || over.y > 0.5;
        if can_pan && resp.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        } else if can_pan && resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }

        let rtl = book.opts.rtl;
        if resp.clicked()
            && let Some(pos) = resp.interact_pointer_pos()
        {
            let fr = (pos.x - full.left()) / full.width();
            let left = match vp.click_zones {
                ClickZones::Halves => Some(fr < 0.5),
                ClickZones::Edges if fr < 0.3 => Some(true),
                ClickZones::Edges if fr > 0.7 => Some(false),
                _ => None,
            };
            if let Some(left) = left {
                // the left side is "next" in a right-to-left book
                self.go(if left == rtl { 1 } else { -1 });
            }
        }
        let mut menu_act = None;
        resp.context_menu(|ui| {
            if let Some(a) = self.view_menu(ui, true) {
                menu_act = Some(a);
                ui.close();
            }
        });
        if let Some(a) = menu_act {
            self.act(ui.ctx(), a);
        }
    }
}

impl App {
    /// Webtoon mode: pages one under another in a column, scrolled with the wheel, keys
    /// or by dragging. `page` is the page at the top of the window.
    fn draw_scroll(&mut self, ui: &mut egui::Ui, full: Rect) {
        let filters = self.filters;
        let max_dim = self.max_dim as f32;
        let ppp = ui.ctx().pixels_per_point();
        let Some(book) = &mut self.book else { return };
        let n = book.src.len();
        let resp = ui.interact(
            full,
            ui.scope_id().with("scroll"),
            egui::Sense::click_and_drag(),
        );
        // a readable column: the window width, at most about a phone-and-a-half wide
        let column = (full.width().min(900.0) * book.zoom).min(full.width() * 4.0);
        let height = |p: usize| {
            let (w, h) = book.sizes[p].unwrap_or((800, 2000));
            column * h as f32 / w.max(1) as f32
        };
        if book.pan_to.take().is_some() {
            book.scroll = 0.0;
        }
        if resp.dragged() {
            book.scroll -= resp.drag_delta().y;
            self.dirty = true;
            self.last_turn = Instant::now();
        }
        // keep `page` the page at the top and `scroll` inside it
        while book.scroll < 0.0 && book.page > 0 {
            book.page -= 1;
            book.scroll += height(book.page);
        }
        while book.page + 1 < n && book.scroll >= height(book.page) {
            book.scroll -= height(book.page);
            book.page += 1;
        }
        book.scroll_max_last = if book.page + 1 >= n {
            (height(book.page) - full.height()).max(0.0)
        } else {
            f32::INFINITY
        };
        book.scroll = book.scroll.clamp(0.0, book.scroll_max_last.max(0.0));

        let painter = ui.painter_at(full);
        let renderer = self.rs.renderer.read();
        let pr = renderer.callback_resources.get::<PageRenderer>().unwrap();
        let snap = |v: f32| (v * ppp).round() / ppp;
        let mut y = full.top() - book.scroll;
        let mut p = book.page;
        while p < n && y < full.bottom() {
            let h = height(p);
            // one draw call per page: a very tall strip is narrowed to fit the GPU limit
            let limit = max_dim * 0.98 / ppp;
            let (w, hh) = if h > limit {
                (column * limit / h, limit)
            } else {
                (column, h)
            };
            let x = full.center().x - w / 2.0;
            let rect = Rect::from_min_max(
                egui::pos2(snap(x), snap(y)),
                egui::pos2(snap(x + w), snap(y + hh)),
            );
            if let Some(g) = pr.pages.get(&p) {
                gpu::paint_page(&painter, rect, ppp, p, g, filters);
            } else {
                let msg = match &book.failed[p] {
                    Some(e) => tf("err.read_failed", &[book.src.page_name(p), e]),
                    None => "…".to_string(),
                };
                painter.text(
                    egui::pos2(
                        full.center().x,
                        (y + hh / 2.0).clamp(full.top() + 40.0, full.bottom() - 40.0),
                    ),
                    egui::Align2::CENTER_CENTER,
                    msg,
                    egui::FontId::proportional(14.0),
                    Color32::GRAY,
                );
            }
            y += h;
            p += 1;
        }
        drop(renderer);
        if self.store.view.page_number {
            let label = format!("{} / {n}", book.page + 1);
            let galley =
                painter.layout_no_wrap(label, egui::FontId::proportional(13.0), Color32::WHITE);
            let pos = egui::pos2(
                full.center().x - galley.size().x / 2.0,
                full.bottom() - galley.size().y - 14.0,
            );
            painter.rect_filled(
                Rect::from_min_size(pos, galley.size()).expand2(Vec2::new(9.0, 4.0)),
                10.0,
                Color32::from_black_alpha(130),
            );
            painter.galley(pos, galley, Color32::WHITE);
        }
        if resp.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }
        let mut menu_act = None;
        resp.context_menu(|ui| {
            if let Some(a) = self.view_menu(ui, true) {
                menu_act = Some(a);
                ui.close();
            }
        });
        if let Some(a) = menu_act {
            self.act(ui.ctx(), a);
        }
    }

    fn reader(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let text_mode = self.text.is_some();
        // The page always gets the whole window; the bars float over it so nothing
        // reflows when they come and go.
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                if text_mode {
                    self.draw_text(ui)
                } else {
                    self.draw_pages(ui)
                }
            });

        let screen = ctx.content_rect();
        let pointer = ctx.input(|i| i.pointer.latest_pos());
        let near = |top: bool| {
            pointer.is_some_and(|p| {
                screen.contains(p)
                    && if top {
                        p.y < screen.top() + 76.0
                    } else {
                        p.y > screen.bottom() - 68.0
                    }
            })
        };
        let fresh = self.opened_at.elapsed() < Duration::from_millis(1800);
        let menus = egui::Popup::is_any_open(&ctx);
        let show_top = self.show_ui || fresh || menus || near(true);
        let show_bottom = self.show_ui || fresh || near(false);
        let frame = ui_kit::glass_frame(ui);
        let bar_w = screen.width() - 24.0 - 16.0;
        if show_top {
            egui::Area::new(egui::Id::unique("reader-top"))
                .fixed_pos(screen.left_top() + Vec2::new(12.0, 12.0))
                .order(egui::Order::Foreground)
                .show(&ctx, |ui| {
                    frame.show(ui, |ui| {
                        ui.set_width(bar_w);
                        if text_mode {
                            self.text_top_bar(ui)
                        } else {
                            self.top_bar(ui)
                        }
                    });
                });
        }
        if show_bottom {
            egui::Area::new(egui::Id::unique("reader-bottom"))
                .anchor(egui::Align2::LEFT_BOTTOM, Vec2::new(12.0, -12.0))
                .order(egui::Order::Foreground)
                .show(&ctx, |ui| {
                    frame.show(ui, |ui| {
                        ui.set_width(bar_w);
                        if text_mode {
                            self.text_bottom_bar(ui)
                        } else {
                            self.bottom_bar(ui)
                        }
                    });
                });
        }
        if fresh && !self.show_ui {
            ctx.request_repaint_after(Duration::from_millis(1900));
        }

        if let Some((msg, at)) = &self.toast {
            let age = at.elapsed();
            let life = if self.next_armed.is_some() { 6.0 } else { 3.0 };
            if age.as_secs_f32() > life {
                self.toast = None;
            } else {
                let lift = if show_bottom { 80.0 } else { 28.0 };
                egui::Area::new(egui::Id::unique("reader-toast"))
                    .anchor(egui::Align2::CENTER_BOTTOM, Vec2::new(0.0, -lift))
                    .order(egui::Order::Tooltip)
                    .interactable(false)
                    .show(&ctx, |ui| {
                        egui::Frame::NONE
                            .fill(Color32::from_black_alpha(200))
                            .corner_radius(12)
                            .inner_margin(egui::Margin::symmetric(16, 9))
                            .show(ui, |ui| {
                                ui.label(egui::RichText::new(msg).color(Color32::WHITE).size(15.0));
                            });
                    });
                ctx.request_repaint_after(Duration::from_millis(250));
            }
        }

        // In fullscreen the mouse cursor hides after a moment of stillness.
        let moved = ctx.input(|i| i.pointer.delta() != Vec2::ZERO || i.pointer.any_down());
        if moved {
            self.pointer_moved = Instant::now();
        }
        let fullscreen = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
        if fullscreen && !show_top && !show_bottom && !self.settings.open && !self.show_help {
            if self.pointer_moved.elapsed() > Duration::from_secs(2) {
                ctx.set_cursor_icon(egui::CursorIcon::None);
            } else {
                ctx.request_repaint_after(Duration::from_millis(2100));
            }
        }
    }

    /// "Opening …" once a book has kept the reader waiting for a moment.
    fn opening_notice(&mut self, ctx: &egui::Context) {
        let Some(o) = &self.opening else { return };
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            // the thread finishes on its own; its answer is simply not used
            self.opening = None;
            return;
        }
        const QUIET: Duration = Duration::from_millis(300);
        let waited = o.since.elapsed();
        if waited < QUIET {
            ctx.request_repaint_after(QUIET - waited);
            return;
        }
        egui::Area::new(egui::Id::unique("opening"))
            .anchor(egui::Align2::CENTER_BOTTOM, Vec2::new(0.0, -28.0))
            .order(egui::Order::Tooltip)
            .interactable(false)
            .show(ctx, |ui| {
                egui::Frame::NONE
                    .fill(Color32::from_black_alpha(200))
                    .corner_radius(12)
                    .inner_margin(egui::Margin::symmetric(16, 9))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.add(egui::Spinner::new().size(14.0).color(Color32::WHITE));
                            ui.label(
                                egui::RichText::new(tf("toast.opening", &[&o.title]))
                                    .color(Color32::WHITE)
                                    .size(15.0),
                            );
                        });
                    });
            });
    }

    fn handle_library_input(&mut self, ctx: &egui::Context) {
        let mut actions = Vec::new();
        let popup_open = egui::Popup::is_any_open(ctx);
        ctx.input(|i| {
            for ev in &i.events {
                if let egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } = ev
                {
                    match key {
                        Key::F11 => actions.push(Action::Fullscreen),
                        Key::Escape if !popup_open => actions.push(Action::ExitFullscreen),
                        Key::O if modifiers.command => actions.push(Action::OpenFile),
                        Key::Comma if modifiers.command => actions.push(Action::Settings),
                        _ => {}
                    }
                }
            }
            for f in &i.raw.dropped_files {
                actions.push(Action::Dropped(f.path().to_path_buf()));
            }
        });
        for a in actions {
            self.act(ctx, a);
        }
    }

    /// The most recently read book that still exists (for "open the last book on start").
    fn last_book(&self) -> Option<PathBuf> {
        self.store
            .books
            .iter()
            .filter(|(_, b)| b.last_opened > 0)
            .max_by_key(|(_, b)| b.last_opened)
            .map(|(k, _)| PathBuf::from(k))
            .filter(|p| p.exists())
    }

    fn settings_window(&mut self, ctx: &egui::Context) {
        if !self.settings.open {
            return;
        }
        let before_view = (self.store.view.clone(), self.store.default_layout.clone());
        let out = settings_view::show(ctx, &mut self.settings, &mut self.store, &mut self.filters);
        if out.changed {
            self.dirty = true;
        }
        if (self.store.view.clone(), self.store.default_layout.clone()) != before_view {
            self.reapply_prefs();
        }
        for r in out.requests {
            match r {
                settings_view::Request::AddRoot => {
                    if let Some(p) = rfd::FileDialog::new().pick_folder()
                        && !self.store.roots.contains(&p)
                    {
                        self.store.roots.push(p);
                        self.bg.rescan(ctx, &self.store);
                        self.dirty = true;
                    }
                }
                settings_view::Request::RemoveRoot(r) => {
                    self.lib_action(ctx, library_view::Action::RemoveRoot(r));
                }
                settings_view::Request::MoveRoot(r, by) => {
                    self.lib_action(ctx, library_view::Action::MoveRoot(r, by));
                }
                settings_view::Request::ForgetRoot(r) => {
                    self.lib_action(ctx, library_view::Action::ForgetRoot(r));
                }
                settings_view::Request::Relocate(r) => {
                    self.lib_action(ctx, library_view::Action::Relocate(r));
                }
                settings_view::Request::ClearHistory => {
                    for b in self.store.books.values_mut() {
                        b.page = 0;
                        b.text_offset = 0;
                        b.finished = false;
                        b.last_opened = 0;
                    }
                    self.save_book();
                }
                settings_view::Request::OpenDataFolder => {
                    let dir = manga_readers_room::settings::data_dir();
                    let _ = std::fs::create_dir_all(&dir);
                    #[cfg(windows)]
                    let cmd = "explorer";
                    #[cfg(not(windows))]
                    let cmd = "xdg-open";
                    let _ = std::process::Command::new(cmd).arg(&dir).spawn();
                }
                r => self.meta_request(ctx, &r),
            }
        }
    }

    /// The library and menus use the bookshelf look; "System" follows Windows' setting.
    fn apply_theme(&mut self, ctx: &egui::Context) {
        // In the library the chosen theme applies; while reading, the bars and menus take
        // the light or dark look of what is behind them (the page backdrop or the novel's
        // paper), so a paper page never gets a navy bar.
        let reading = (self.view == View::Reader).then(|| self.reader_dark());
        let want = (self.store.ui_theme, reading);
        if self.applied_theme == Some(want) {
            if reading.is_none() {
                self.lib_dark = ctx.theme() == egui::Theme::Dark;
            }
            return;
        }
        ctx.set_visuals_of(egui::Theme::Dark, library_view::visuals(true));
        ctx.set_visuals_of(egui::Theme::Light, library_view::visuals(false));
        ctx.set_theme(match (reading, self.store.ui_theme) {
            (Some(true), _) => egui::ThemePreference::Dark,
            (Some(false), _) => egui::ThemePreference::Light,
            (None, UiTheme::System) => egui::ThemePreference::System,
            (None, UiTheme::Night) => egui::ThemePreference::Dark,
            (None, UiTheme::Day) => egui::ThemePreference::Light,
        });
        self.applied_theme = Some(want);
    }

    /// Whether what is behind the reading bars is dark.
    fn reader_dark(&self) -> bool {
        if let Some(t) = &self.text {
            let _ = t;
            return matches!(
                self.store.text_style.theme,
                TextTheme::Dark | TextTheme::Black
            );
        }
        match self.store.view.backdrop {
            Backdrop::Theme => match self.store.ui_theme {
                UiTheme::Night => true,
                UiTheme::Day => false,
                UiTheme::System => self.lib_dark,
            },
            Backdrop::Black | Backdrop::Gray => true,
            Backdrop::Paper => false,
        }
    }
}

enum Action {
    First,
    Last,
    ToggleDouble,
    ToggleRtl,
    ToggleCover,
    SwapPairs,
    Fit(Fit),
    ZoomReset,
    ToggleOwn,
    ResetBook,
    Volume(isize),
    Settings,
    Help,
    ToggleQuality,
    ToggleUi,
    Fullscreen,
    ExitFullscreen,
    OpenFile,
    OpenFolder,
    /// A file or folder dropped on the window.
    Dropped(PathBuf),
    Library,
    /// Add or remove a bookmark at the current page (B).
    Bookmark,
    SetMode(ViewMode),
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let frame_start = Instant::now();
        if let Some(o) = &self.opening {
            match o.rx.try_recv() {
                Ok(opened) => self.finish_open(opened),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.opening = None,
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        self.pump_events();
        if self.view == View::Library {
            self.handle_library_input(&ctx);
        } else {
            self.handle_input(&ctx);
        }
        self.schedule();

        let title = if let Some(b) = &self.book {
            format!(
                "{} — {}/{} — Manga Readers Room",
                b.src.title(),
                b.page + 1,
                b.src.len()
            )
        } else if let Some(t) = &self.text {
            format!(
                "{} — {:.0}% — Manga Readers Room",
                t.title(),
                t.progress() * 100.0
            )
        } else {
            "Manga Readers Room".to_string()
        };
        if title != self.last_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.last_title = title;
        }

        self.apply_theme(&ctx);
        if self.bg.pump(&ctx, &mut self.store) {
            self.dirty = true;
        }
        self.meta_tick(&ctx);

        if self.view == View::Library {
            self.library(ui);
        } else {
            self.reader(ui);
        }
        self.opening_notice(&ctx);
        self.settings_window(&ctx);
        if self.show_help {
            help_window(&ctx, &mut self.show_help);
        }

        // Save shortly after the reader stops turning pages (and at least every 3 s while
        // turning), so a crash or power cut loses at most a page or two.
        if self.dirty {
            if self.last_turn.elapsed() >= Duration::from_millis(800)
                || self.last_save.elapsed() >= Duration::from_secs(3)
            {
                self.save_book();
            } else {
                ctx.request_repaint_after(Duration::from_millis(850));
            }
        }
        if let Some(t) = self.turned_at.take() {
            log::debug!("page turn handled in {:?}", t.elapsed());
        }
        if let Some(s) = self.started.take() {
            log::debug!(target: "perf", "start: first frame built at {:.1?}", s.elapsed());
        }
        let frame = frame_start.elapsed();
        if frame > Duration::from_millis(12) {
            log::debug!(target: "perf", "slow frame: {frame:.1?}");
        }
    }

    fn on_exit(&mut self) {
        self.meta_exit();
        self.sync_book_state();
        self.store.save_now();
    }
}

/// Is this a webtoon (pages much taller than wide)? `None` until enough sizes are known.
fn looks_like_webtoon(sizes: &[Option<(u32, u32)>]) -> Option<bool> {
    let want = sizes.len().min(6);
    let known: Vec<(u32, u32)> = sizes.iter().take(12).flatten().copied().collect();
    if known.len() < want || want == 0 {
        return None;
    }
    let tall = known
        .iter()
        .filter(|(w, h)| *h as f32 > *w as f32 * 2.5)
        .count();
    Some(tall * 2 > known.len())
}

fn backdrop_color(b: Backdrop, dark: bool) -> Color32 {
    match b {
        // near-neutral, so black-and-white scans get no colour cast
        Backdrop::Theme if dark => Color32::from_rgb(14, 14, 15),
        Backdrop::Theme | Backdrop::Paper => Color32::from_rgb(236, 229, 214),
        Backdrop::Black => Color32::BLACK,
        Backdrop::Gray => Color32::from_gray(58),
    }
}

/// A soft shadow at the binding, so a two-page spread reads like an open book.
fn gutter_shadow(painter: &egui::Painter, left: Rect, right: Rect) {
    let mut mesh = egui::Mesh::default();
    let mut band = |r: Rect, seam_on_right: bool| {
        let w = r.width() * 0.06;
        let (x0, x1) = if seam_on_right {
            (r.right() - w, r.right())
        } else {
            (r.left(), r.left() + w)
        };
        let clear = Color32::TRANSPARENT;
        let dark = Color32::from_black_alpha(70);
        let (c0, c1) = if seam_on_right {
            (clear, dark)
        } else {
            (dark, clear)
        };
        let i = mesh.vertices.len() as u32;
        mesh.colored_vertex(egui::pos2(x0, r.top()), c0);
        mesh.colored_vertex(egui::pos2(x1, r.top()), c1);
        mesh.colored_vertex(egui::pos2(x1, r.bottom()), c1);
        mesh.colored_vertex(egui::pos2(x0, r.bottom()), c0);
        mesh.add_triangle(i, i + 1, i + 2);
        mesh.add_triangle(i, i + 2, i + 3);
    };
    band(left, true);
    band(right, false);
    painter.add(egui::Shape::mesh(mesh));
}

/// The keyboard and mouse cheat sheet (`?`).
fn help_window(ctx: &egui::Context, open: &mut bool) {
    const ROWS: &[(&str, &str)] = &[
        ("← →", "help.arrows"),
        ("Space / Shift+Space", "help.space"),
        ("🖱 wheel", "help.wheel"),
        ("🖱 ◀ ▶", "help.mouse_side"),
        ("🖱 click", "help.click"),
        ("🖱 right", "help.right_click"),
        ("Home / End", "help.home_end"),
        ("[ / ]", "help.volume"),
        ("D", "img.double"),
        ("R", "img.rtl"),
        ("C", "help.swap"),
        ("1 2 3 4", "help.fit"),
        ("Ctrl+wheel  + − 0", "help.zoom"),
        ("drag", "help.drag"),
        ("Q", "img.hq"),
        ("B", "bm.add"),
        ("F / F11", "help.fullscreen"),
        ("Tab", "help.tab"),
        ("Esc", "help.esc"),
        ("Ctrl+,", "set.title"),
    ];
    egui::Window::new(t("help.title"))
        .open(open)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
        .show(ctx, |ui| {
            egui::Grid::new("help-grid")
                .num_columns(2)
                .spacing([18.0, 6.0])
                .striped(true)
                .show(ui, |ui| {
                    for (k, v) in ROWS {
                        ui.monospace(*k);
                        ui.label(t(v));
                        ui.end_row();
                    }
                });
            ui.add_space(6.0);
            ui.weak(t("help.no_double_click"));
        });
}

/// Book title over a smaller line (pages, chapter or percentage).
fn bar_title(ui: &mut egui::Ui, title: &str, sub: &str) {
    let p = ui_kit::pal(ui);
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.add_space(-1.0);
        ui.add(egui::Label::new(egui::RichText::new(title).size(14.0).strong()).truncate());
        ui.label(egui::RichText::new(sub).size(12.0).color(p.dim));
    });
}

/// A menu line with a switch on the right.
/// The novel's encoding: "Automatic (what was detected)" or one picked by hand.
/// Returns the choice clicked.
fn encoding_picker(
    ui: &mut egui::Ui,
    picked: Option<&str>,
    detected: &str,
) -> Option<Option<String>> {
    let name = |e: &str| match e {
        "EUC-KR" => t("txt.enc.korean"),
        "Shift_JIS" => t("txt.enc.japanese"),
        "GBK" => t("txt.enc.zh_hans"),
        "Big5" => t("txt.enc.zh_hant"),
        "windows-1252" => t("txt.enc.western"),
        _ => "",
    };
    let label = |e: &str| match name(e) {
        "" => e.to_string(),
        n => format!("{n} ({e})"),
    };
    let auto = tf("txt.enc.auto", &[&label(detected)]);
    let shown = picked.map_or(auto.clone(), label);
    let mut out = None;
    // a submenu, not a combo box: a click in a combo box would close the menu around it
    ui.menu_button(shown, |ui| {
        if ui.selectable_label(picked.is_none(), auto.as_str()).clicked() {
            out = Some(None);
        }
        ui.separator();
        for e in manga_readers_room::text::MANUAL {
            if ui.selectable_label(picked == Some(*e), label(e)).clicked() {
                out = Some(Some(e.to_string()));
            }
        }
    });
    out
}

fn menu_switch(ui: &mut egui::Ui, label: &str, on: &mut bool, mut flipped: impl FnMut()) {
    ui.horizontal(|ui| {
        ui.set_min_height(30.0);
        ui.label(label);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui_kit::switch(ui, on) {
                flipped();
            }
        });
    });
}

/// A menu line with its shortcut, dimmed, on the right.
fn menu_item(ui: &mut egui::Ui, label: &str, key: &str) -> bool {
    let p = ui_kit::pal(ui);
    let w = ui.available_width();
    let (r, resp) = ui.allocate_exact_size(egui::vec2(w, 30.0), egui::Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(r, 6.0, p.panel2);
    }
    ui.painter().text(
        egui::pos2(r.left() + 6.0, r.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(14.0),
        p.ink,
    );
    ui.painter().text(
        egui::pos2(r.right() - 6.0, r.center().y),
        egui::Align2::RIGHT_CENTER,
        key,
        egui::FontId::proportional(12.0),
        p.dim,
    );
    resp.clicked()
}

/// A round colour sample for picking the novel's page colour.
fn swatch(ui: &mut egui::Ui, color: Color32, on: bool) -> egui::Response {
    let p = ui_kit::pal(ui);
    let (r, resp) =
        ui.allocate_exact_size(egui::vec2(26.0, ui_kit::CONTROL_H), egui::Sense::click());
    let c = r.center();
    if on {
        ui.painter()
            .circle_stroke(c, 12.0, egui::Stroke::new(2.0, p.accent));
    }
    ui.painter().circle_filled(c, 9.0, color);
    ui.painter()
        .circle_stroke(c, 9.0, egui::Stroke::new(1.0, p.line));
    resp
}
