//! Library home: "continue reading", a bookshelf of covers grouped by series, filters.
//!
//! Speed rules: covers are made once in the background and cached as small JPEGs in the
//! data folder; folder scans run in the background; nothing here blocks the UI thread.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};

use eframe::egui::{
    self, Align2, Color32, ColorImage, CornerRadius, FontId, Pos2, Rect, Sense, Stroke,
    TextureHandle, pos2, vec2,
};

use manga_readers_room::i18n::{self, t, tf};
use manga_readers_room::library::{self, Entry, Kind};
use manga_readers_room::settings::{self, Store, UiTheme};
use manga_readers_room::source;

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
    Ready(TextureHandle),
    Missing,
}

struct ThumbQueue {
    queue: Mutex<VecDeque<PathBuf>>,
    cv: Condvar,
}

pub struct Background {
    thumbs: HashMap<PathBuf, Thumb>,
    q: Arc<ThumbQueue>,
    thumb_rx: Receiver<(PathBuf, Option<ColorImage>)>,
    scan_tx: Sender<Vec<(PathBuf, Kind)>>,
    scan_rx: Receiver<Vec<(PathBuf, Kind)>>,
    pub scanning: bool,
}

impl Background {
    pub fn new(ctx: &egui::Context) -> Self {
        let q = Arc::new(ThumbQueue {
            queue: Mutex::new(VecDeque::new()),
            cv: Condvar::new(),
        });
        let (ttx, trx) = channel();
        let dir = settings::data_dir().join("thumbs");
        for i in 0..2 {
            let (q, tx, dir, ctx) = (q.clone(), ttx.clone(), dir.clone(), ctx.clone());
            std::thread::Builder::new()
                .name(format!("thumbs-{i}"))
                .spawn(move || {
                    loop {
                        let path = {
                            let mut g = q.queue.lock().unwrap();
                            loop {
                                if let Some(p) = g.pop_front() {
                                    break p;
                                }
                                g = q.cv.wait(g).unwrap();
                            }
                        };
                        let img = load_thumb(&dir, &path);
                        let _ = tx.send((path, img));
                        ctx.request_repaint();
                    }
                })
                .expect("spawn thumbnail worker");
        }
        let (stx, srx) = channel();
        Self {
            thumbs: HashMap::new(),
            q,
            thumb_rx: trx,
            scan_tx: stx,
            scan_rx: srx,
            scanning: false,
        }
    }

    pub fn rescan(&mut self, ctx: &egui::Context, roots: Vec<PathBuf>) {
        if roots.is_empty() || self.scanning {
            return;
        }
        self.scanning = true;
        let (tx, ctx) = (self.scan_tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let found = roots.iter().flat_map(|r| library::scan(r, 6)).collect();
            let _ = tx.send(found);
            ctx.request_repaint();
        });
    }

    /// Apply finished background work. Returns true if the library changed.
    pub fn pump(&mut self, ctx: &egui::Context, store: &mut Store) -> bool {
        while let Ok((path, img)) = self.thumb_rx.try_recv() {
            let state = match img {
                Some(img) => Thumb::Ready(ctx.load_texture(
                    format!("thumb:{}", path.display()),
                    img,
                    egui::TextureOptions::LINEAR,
                )),
                None => Thumb::Missing,
            };
            self.thumbs.insert(path, state);
        }
        let mut changed = false;
        while let Ok(found) = self.scan_rx.try_recv() {
            self.scanning = false;
            for (p, k) in found {
                if !store.entries.iter().any(|e| e.path == p) {
                    store.entries.push(Entry::new(&p, k, settings::now_secs()));
                    changed = true;
                }
            }
            // Forget scanned books that disappeared (books opened by hand stay listed
            // until they are gone from disk too).
            let before = store.entries.len();
            store.entries.retain(|e| e.path.exists());
            changed |= store.entries.len() != before;
        }
        changed
    }

    fn thumb(&mut self, path: &Path) -> Option<&TextureHandle> {
        if !self.thumbs.contains_key(path) {
            self.thumbs.insert(path.to_path_buf(), Thumb::Loading);
            self.q.queue.lock().unwrap().push_back(path.to_path_buf());
            self.q.cv.notify_one();
        }
        match self.thumbs.get(path) {
            Some(Thumb::Ready(t)) => Some(t),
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

// ---------------------------------------------------------------------------------------
// View state

#[derive(Clone, Debug, PartialEq)]
pub enum Filter {
    All,
    Reading,
    Finished,
    Comics,
    Novels,
    Root(PathBuf),
}

#[derive(Clone, Copy, PartialEq)]
pub enum Sort {
    Recent,
    Title,
    Added,
}

pub enum Action {
    Open(PathBuf),
    AddRoot,
    RemoveRoot(PathBuf),
    Rescan,
    OpenFile,
    Theme(UiTheme),
    Language(Option<String>),
    Settings,
}

pub struct LibraryView {
    pub filter: Filter,
    pub sort: Sort,
    pub search: String,
    /// Series being browsed (drilled into), by its key.
    pub series: Option<String>,
    icon: Option<TextureHandle>,
}

impl LibraryView {
    pub fn new() -> Self {
        Self {
            filter: Filter::All,
            sort: Sort::Recent,
            search: String::new(),
            series: None,
            icon: None,
        }
    }
}

fn status(store: &Store, e: &Entry) -> (Option<f32>, u64) {
    let st = store.books.get(&Store::key(&e.path));
    (
        store.progress(&e.path),
        st.map(|b| b.last_opened).unwrap_or(0),
    )
}

fn series_key(e: &Entry) -> String {
    format!("{:?}:{}", e.kind, e.series)
}

/// Deterministic cover colours for books without an image (novels, missing covers).
fn cover_colors(title: &str) -> (Color32, Color32) {
    const PAIRS: [((u8, u8, u8), (u8, u8, u8)); 8] = [
        ((0xFF, 0x8A, 0x5C), (0xB8, 0x32, 0x5A)),
        ((0x59, 0xC3, 0xC3), (0x22, 0x57, 0x7A)),
        ((0xF6, 0xD3, 0x65), (0xC8, 0x6B, 0x2A)),
        ((0xE9, 0xD8, 0xB4), (0x8E, 0x6F, 0x4A)),
        ((0xA1, 0xC4, 0xFD), (0x4B, 0x5F, 0xA8)),
        ((0x9B, 0x8C, 0xFF), (0x3D, 0x2C, 0x8D)),
        ((0xFF, 0x9A, 0x9E), (0xA8, 0x3A, 0x5A)),
        ((0x8F, 0xD3, 0xA8), (0x2E, 0x6B, 0x55)),
    ];
    let h = title
        .bytes()
        .fold(7u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32));
    let ((a, b, c), (d, e, f)) = PAIRS[(h % 8) as usize];
    (Color32::from_rgb(a, b, c), Color32::from_rgb(d, e, f))
}

fn gradient_rect(painter: &egui::Painter, rect: Rect, top: Color32, bottom: Color32, r: u8) {
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), top);
    mesh.colored_vertex(rect.right_top(), top);
    mesh.colored_vertex(rect.left_bottom(), bottom);
    mesh.colored_vertex(rect.right_bottom(), bottom);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 2, 3);
    painter.add(mesh);
    if r > 0 {
        // soften corners by drawing the rounded outline in the background colour later
    }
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
        None => {
            let (a, b) = cover_colors(&e.title);
            gradient_rect(p, rect, a, b, 6);
            let galley = p.layout(
                e.title.clone(),
                FontId::proportional((rect.width() * 0.11).clamp(11.0, 16.0)),
                Color32::WHITE,
                rect.width() - 16.0,
            );
            let pos = pos2(rect.left() + 9.0, rect.bottom() - 9.0 - galley.size().y);
            p.galley(
                pos + vec2(0.0, 1.0),
                galley.clone(),
                Color32::from_black_alpha(120),
            );
            p.galley(pos, galley, Color32::WHITE);
            if e.kind == Kind::Novel {
                p.text(
                    rect.left_top() + vec2(9.0, 8.0),
                    Align2::LEFT_TOP,
                    if is_pdf { "PDF" } else { "TXT" },
                    FontId::proportional(10.0),
                    Color32::from_white_alpha(170),
                );
            }
        }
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

impl LibraryView {
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        store: &Store,
        bg: &mut Background,
        dark: bool,
    ) -> Option<Action> {
        let l = look(dark);
        let mut action = None;
        if self.icon.is_none() {
            let img = image::load_from_memory(include_bytes!("../packaging/icons/icon-256.png"))
                .map(|i| i.into_rgba8())
                .ok();
            self.icon = img.map(|i| {
                ui.ctx().load_texture(
                    "app-icon",
                    ColorImage::from_rgba_unmultiplied(
                        [i.width() as usize, i.height() as usize],
                        i.as_raw(),
                    ),
                    egui::TextureOptions::LINEAR,
                )
            });
        }

        // ---------------- sidebar
        egui::Panel::left("lib-side")
            .resizable(false)
            .exact_size(220.0)
            .frame(
                egui::Frame::NONE
                    .fill(l.panel)
                    .inner_margin(egui::Margin::symmetric(14, 18)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if let Some(icon) = &self.icon {
                        ui.add(egui::Image::new((icon.id(), vec2(30.0, 30.0))));
                    }
                    ui.label(egui::RichText::new("MangaReadersRoom").size(15.0).strong());
                });
                ui.add_space(16.0);
                let count = |f: &Filter| {
                    store
                        .entries
                        .iter()
                        .filter(|e| matches(store, e, f))
                        .count()
                };
                let mut nav = |ui: &mut egui::Ui, f: Filter, label: &str| {
                    let on = self.filter == f;
                    let n = count(&f);
                    let resp = nav_item(ui, label, n, on, &l);
                    if resp.clicked() {
                        self.filter = f;
                        self.series = None;
                    }
                };
                nav(ui, Filter::All, t("lib.all"));
                nav(ui, Filter::Reading, t("lib.reading"));
                nav(ui, Filter::Finished, t("lib.finished"));
                section(ui, t("lib.kinds"), &l);
                nav(ui, Filter::Comics, t("lib.comics"));
                nav(ui, Filter::Novels, t("lib.novels"));
                section(ui, t("lib.folders"), &l);
                for r in &store.roots {
                    let name = r
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| r.display().to_string());
                    let f = Filter::Root(r.clone());
                    let on = self.filter == f;
                    let resp = nav_item(ui, &name, count(&f), on, &l)
                        .on_hover_text(r.display().to_string());
                    if resp.clicked() {
                        self.filter = f;
                        self.series = None;
                    }
                    resp.context_menu(|ui| {
                        if ui.button(t("lib.remove_folder")).clicked() {
                            action = Some(Action::RemoveRoot(r.clone()));
                            ui.close();
                        }
                    });
                }
                if ui
                    .add(
                        egui::Button::new(egui::RichText::new(t("lib.add_folder")).color(l.dim))
                            .frame(false),
                    )
                    .clicked()
                {
                    action = Some(Action::AddRoot);
                }
                if bg.scanning {
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(
                            egui::RichText::new(t("lib.scanning"))
                                .color(l.dim)
                                .size(12.0),
                        );
                    });
                }
                ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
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
            });

        // ---------------- main
        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(l.bg)
                    .inner_margin(egui::Margin::symmetric(30, 22)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let w = (ui.available_width() - 420.0).max(160.0);
                    ui.add(
                        egui::TextEdit::singleline(&mut self.search)
                            .hint_text(format!("🔍 {}", t("lib.search")))
                            .desired_width(w)
                            .margin(vec2(10.0, 7.0)),
                    );
                    egui::ComboBox::from_id_salt("lib-sort")
                        .selected_text(match self.sort {
                            Sort::Recent => t("lib.sort_recent"),
                            Sort::Title => t("lib.sort_title"),
                            Sort::Added => t("lib.sort_added"),
                        })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.sort, Sort::Recent, t("lib.sort_recent"));
                            ui.selectable_value(&mut self.sort, Sort::Title, t("lib.sort_title"));
                            ui.selectable_value(&mut self.sort, Sort::Added, t("lib.sort_added"));
                        });
                    if ui.button("⟳").on_hover_text(t("lib.rescan")).clicked() {
                        action = Some(Action::Rescan);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        // Right to left: settings, language, theme, then "open file".
                        if ui
                            .button("⚙")
                            .on_hover_text(format!("{} (Ctrl+,)", t("set.title")))
                            .clicked()
                        {
                            action = Some(Action::Settings);
                        }
                        ui.menu_button(format!("🌐 {}", i18n::current().native), |ui| {
                            let sys = i18n::LANGS[i18n::system_lang()].native;
                            if ui
                                .selectable_label(
                                    store.language.is_none(),
                                    tf("lang.system", &[sys]),
                                )
                                .clicked()
                            {
                                action = Some(Action::Language(None));
                            }
                            ui.separator();
                            for lg in i18n::LANGS {
                                let on = store.language.as_deref() == Some(lg.code);
                                if ui.selectable_label(on, lg.native).clicked() {
                                    action = Some(Action::Language(Some(lg.code.to_string())));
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
                                    action = Some(Action::Theme(th));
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
                            action = Some(Action::OpenFile);
                        }
                    });
                });
                ui.add_space(16.0);

                let q = self.search.to_lowercase();
                let mut list: Vec<&Entry> = store
                    .entries
                    .iter()
                    .filter(|e| matches(store, e, &self.filter))
                    .filter(|e| {
                        q.is_empty()
                            || e.title.to_lowercase().contains(&q)
                            || e.path.to_string_lossy().to_lowercase().contains(&q)
                    })
                    .collect();
                match self.sort {
                    Sort::Recent => list.sort_by_key(|e| {
                        (
                            std::cmp::Reverse(status(store, e).1),
                            std::cmp::Reverse(e.added),
                        )
                    }),
                    Sort::Title => {
                        list.sort_by(|a, b| natord::compare_ignore_case(&a.title, &b.title))
                    }
                    Sort::Added => list.sort_by_key(|e| std::cmp::Reverse(e.added)),
                }

                if store.entries.is_empty() {
                    empty_state(ui, &l, &mut action);
                    return;
                }

                egui::ScrollArea::vertical()
                    .auto_shrink(false)
                    .show(ui, |ui| {
                        if let Some(key) = self.series.clone() {
                            let mut vols: Vec<&Entry> = list
                                .iter()
                                .copied()
                                .filter(|e| series_key(e) == key)
                                .collect();
                            // Volumes read in order, whatever the shelf sort is.
                            vols.sort_by(|a, b| {
                                a.volume
                                    .cmp(&b.volume)
                                    .then_with(|| natord::compare_ignore_case(&a.title, &b.title))
                            });
                            ui.horizontal(|ui| {
                                if ui.button(format!("‹ {}", t("lib.back"))).clicked() {
                                    self.series = None;
                                }
                                if let Some(first) = vols.first() {
                                    ui.heading(series_title(first));
                                    ui.label(
                                        egui::RichText::new(tf(
                                            "lib.volumes",
                                            &[&vols.len().to_string()],
                                        ))
                                        .color(l.dim),
                                    );
                                }
                            });
                            ui.add_space(14.0);
                            let groups: Vec<Vec<&Entry>> =
                                vols.into_iter().map(|e| vec![e]).collect();
                            if let Some(a) = self.shelf(ui, store, bg, &l, &groups, false) {
                                action = Some(a);
                            }
                            return;
                        }

                        // Continue reading
                        if q.is_empty() && matches!(self.filter, Filter::All | Filter::Reading) {
                            let mut reading: Vec<&Entry> = list
                                .iter()
                                .copied()
                                .filter(|e| matches!(status(store, e).0, Some(p) if p < 0.995))
                                .collect();
                            reading.sort_by_key(|e| std::cmp::Reverse(status(store, e).1));
                            if !reading.is_empty() {
                                heading(ui, t("lib.continue"), t("lib.continue_sub"), &l);
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = vec2(18.0, 18.0);
                                    for e in reading.iter().take(4) {
                                        if self.continue_card(ui, store, bg, &l, e) {
                                            action = Some(Action::Open(e.path.clone()));
                                        }
                                    }
                                });
                                ui.add_space(26.0);
                            }
                        }

                        heading(ui, t("lib.shelf"), t("lib.shelf_sub"), &l);
                        let groups = library::group(list.iter().copied());
                        if let Some(a) = self.shelf(ui, store, bg, &l, &groups, true) {
                            action = Some(a);
                        }
                    });
            });
        action
    }

    fn continue_card(
        &self,
        ui: &mut egui::Ui,
        store: &Store,
        bg: &mut Background,
        l: &Look,
        e: &Entry,
    ) -> bool {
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
        let x = cover.right() + 14.0;
        let title = p.layout(
            e.title.clone(),
            FontId::proportional(15.0),
            l.ink,
            rect.right() - x - 12.0,
        );
        let th = title.size().y;
        p.galley(pos2(x, rect.top() + 16.0), title, l.ink);
        let kind = match e.kind {
            Kind::Comic => t("lib.comic"),
            Kind::Novel => t("lib.novel"),
        };
        p.text(
            pos2(x, rect.top() + 22.0 + th),
            Align2::LEFT_TOP,
            kind,
            FontId::proportional(12.0),
            l.dim,
        );
        let (prog, last) = status(store, e);
        let f = prog.unwrap_or(0.0);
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
        if hovered {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        resp.clicked()
    }

    fn shelf(
        &mut self,
        ui: &mut egui::Ui,
        store: &Store,
        bg: &mut Background,
        l: &Look,
        groups: &[Vec<&Entry>],
        stack_series: bool,
    ) -> Option<Action> {
        let mut action = None;
        let cover_w = 138.0;
        let cover_h = cover_w / 0.7;
        let gap = vec2(26.0, 18.0);
        let cell = vec2(cover_w, cover_h + 46.0);
        let avail = ui.available_width();
        let cols = (((avail + gap.x) / (cell.x + gap.x)).floor() as usize).max(1);
        for row in groups.chunks(cols) {
            let (row_rect, _) = ui.allocate_exact_size(vec2(avail, cell.y + 14.0), Sense::hover());
            // only paint rows on screen (big libraries stay fast)
            if !ui.is_rect_visible(row_rect) {
                ui.add_space(gap.y);
                continue;
            }
            for (i, g) in row.iter().enumerate() {
                let e = g[0];
                let min = row_rect.min + vec2(i as f32 * (cell.x + gap.x), 10.0);
                let cover = Rect::from_min_size(min, vec2(cover_w, cover_h));
                let resp = ui.interact(
                    cover.union(Rect::from_min_size(min, cell)),
                    ui.scope_id().with(("book", &e.path)),
                    Sense::click(),
                );
                let lift = if resp.hovered() { -4.0 } else { 0.0 };
                let cover = cover.translate(vec2(0.0, lift));
                let is_stack = stack_series && g.len() > 1;
                if is_stack {
                    let p = ui.painter();
                    for k in (1..=2).rev() {
                        let r = cover.translate(vec2(6.0 * k as f32, -6.0 * k as f32));
                        p.rect_filled(
                            r,
                            CornerRadius::same(4),
                            if k == 1 { l.panel2 } else { l.line },
                        );
                    }
                }
                paint_cover(ui, bg, cover, e, l);
                let p = ui.painter();
                let prog: Vec<Option<f32>> = g.iter().map(|e| status(store, e).0).collect();
                let f = if is_stack {
                    prog.iter().map(|p| p.unwrap_or(0.0)).sum::<f32>() / g.len() as f32
                } else {
                    prog[0].unwrap_or(0.0)
                };
                if is_stack {
                    badge(
                        p,
                        cover.right_top() + vec2(-8.0, 8.0),
                        tf("lib.volumes", &[&g.len().to_string()]),
                        Color32::from_black_alpha(190),
                        true,
                    );
                } else if prog[0].is_some_and(|p| p >= 0.995) {
                    badge(
                        p,
                        cover.left_top() + vec2(8.0, 8.0),
                        t("lib.done").to_string(),
                        Color32::from_rgb(0x3A, 0xA5, 0x8A),
                        false,
                    );
                }
                progress_bar(
                    p,
                    Rect::from_min_size(pos2(min.x, min.y + cover_h + 8.0), vec2(cover_w, 3.0)),
                    f,
                    l,
                );
                let title = if is_stack {
                    series_title(e)
                } else {
                    e.title.clone()
                };
                let galley = p.layout(title, FontId::proportional(13.0), l.ink, cover_w);
                let clip =
                    Rect::from_min_size(pos2(min.x, min.y + cover_h + 16.0), vec2(cover_w, 34.0));
                p.with_clip_rect(clip).galley(clip.min, galley, l.ink);
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                let resp = resp.on_hover_text(e.path.display().to_string());
                if resp.clicked() {
                    if is_stack {
                        self.series = Some(series_key(e));
                    } else {
                        action = Some(Action::Open(e.path.clone()));
                    }
                }
            }
            // wooden ledge under each row
            let ledge = Rect::from_min_size(
                pos2(row_rect.left(), row_rect.top() + 10.0 + cover_h + 4.0),
                vec2(avail, 0.0),
            );
            let _ = ledge;
            let shelf = Rect::from_min_max(
                pos2(row_rect.left() - 6.0, row_rect.bottom() - 2.0),
                pos2(row_rect.right() + 6.0, row_rect.bottom() + 6.0),
            );
            let p = ui.painter();
            p.rect_filled(
                shelf.translate(vec2(0.0, 3.0)),
                CornerRadius::same(3),
                Color32::from_black_alpha(50),
            );
            p.rect_filled(shelf, CornerRadius::same(3), l.shelf);
            ui.add_space(gap.y);
        }
        action
    }
}

fn series_title(e: &Entry) -> String {
    // Use the original casing: strip the volume part from the display title.
    let t = e.title.trim();
    let lower = t.to_lowercase();
    match lower.find(&e.series) {
        Some(i) if !e.series.is_empty() => t[i..i + e.series.len()].to_string(),
        _ => t.to_string(),
    }
}

fn matches(store: &Store, e: &Entry, f: &Filter) -> bool {
    match f {
        Filter::All => true,
        Filter::Reading => matches!(store.progress(&e.path), Some(p) if p < 0.995),
        Filter::Finished => matches!(store.progress(&e.path), Some(p) if p >= 0.995),
        Filter::Comics => e.kind == Kind::Comic,
        Filter::Novels => e.kind == Kind::Novel,
        Filter::Root(r) => e.path.starts_with(r),
    }
}

fn nav_item(ui: &mut egui::Ui, label: &str, n: usize, on: bool, l: &Look) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
    let p = ui.painter();
    if on {
        p.rect_filled(rect, CornerRadius::same(8), l.panel2);
        p.rect_filled(
            Rect::from_min_size(rect.min, vec2(3.0, rect.height())),
            CornerRadius::same(2),
            l.accent,
        );
    } else if resp.hovered() {
        p.rect_filled(rect, CornerRadius::same(8), l.panel2.gamma_multiply(0.6));
    }
    p.text(
        rect.left_center() + vec2(12.0, 0.0),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(14.0),
        l.ink,
    );
    p.text(
        rect.right_center() - vec2(10.0, 0.0),
        Align2::RIGHT_CENTER,
        n.to_string(),
        FontId::proportional(12.0),
        l.dim,
    );
    resp
}

fn section(ui: &mut egui::Ui, label: &str, l: &Look) {
    ui.add_space(14.0);
    ui.label(egui::RichText::new(label).size(11.0).color(l.dim));
    ui.add_space(2.0);
}

fn heading(ui: &mut egui::Ui, title: &str, sub: &str, l: &Look) {
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(title).size(19.0).strong());
        ui.label(egui::RichText::new(sub).size(13.0).color(l.dim));
    });
    ui.add_space(10.0);
}

fn empty_state(ui: &mut egui::Ui, l: &Look, action: &mut Option<Action>) {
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
            *action = Some(Action::AddRoot);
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

#[allow(dead_code)]
fn _unused(_: Pos2) {}
