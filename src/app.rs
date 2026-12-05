use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use eframe::egui::{self, Color32, Key, Rect};
use eframe::egui_wgpu;

use manga_readers_room::decode::{Decoder, Event};
use manga_readers_room::layout::{Layout, LayoutOpts, ViewMode};
use manga_readers_room::settings::{BookState, Store};
use manga_readers_room::source::{self, PageSource};

use crate::gpu::{self, Filters, PageRenderer};
use crate::library_view::{self, Background, LibraryView};
use crate::text_view::{self, TextBook};
use manga_readers_room::i18n::{self, t, tf};
use manga_readers_room::library::Kind;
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
}

pub struct App {
    rs: egui_wgpu::RenderState,
    decoder: Decoder,
    store: Store,
    book: Option<Book>,
    text: Option<TextBook>,
    /// Font settings the reading font was last installed for.
    font_for: Option<(TextFont, Option<PathBuf>)>,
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
    applied_theme: Option<UiTheme>,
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
    ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let rs = cc.wgpu_render_state.clone().ok_or(t("err.no_gpu"))?;
        PageRenderer::install(&rs);
        let max_dim = rs.device.limits().max_texture_dimension_2d;
        let ctx = cc.egui_ctx.clone();
        let decoder = Decoder::new(max_dim, move || ctx.request_repaint());
        let store = Store::load();
        let mut bg = Background::new(&cc.egui_ctx);
        if !store.roots.is_empty() {
            bg.rescan(&cc.egui_ctx, store.roots.clone());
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
        };
        if let Some(p) = initial {
            app.open(&p);
        }
        Ok(app)
    }

    fn open(&mut self, path: &Path) {
        self.save_book();
        let is_text = path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| source::has_ext(n, &["txt"]));
        if is_text {
            let saved = self
                .store
                .books
                .get(&Store::key(path))
                .map(|b| b.text_offset)
                .unwrap_or(0);
            match TextBook::open(path, saved) {
                Ok(t) => {
                    self.store.remember(&t.path, Kind::Novel);
                    self.text = Some(t);
                    self.book = None;
                    self.error = None;
                    self.dirty = true;
                    self.view = View::Reader;
                    self.opened_at = Instant::now();
                }
                Err(e) => self.error = Some(e.to_string()),
            }
            return;
        }
        match source::open(path) {
            Ok((src, start)) if !src.is_empty() => {
                let src: Arc<dyn PageSource> = Arc::from(src);
                self.store.remember(src.id(), Kind::Comic);
                let key = Store::key(src.id());
                let saved = self.store.books.get(&key).cloned();
                let opts = saved
                    .as_ref()
                    .map(|b| b.layout.clone())
                    .unwrap_or_else(|| self.store.default_layout.clone());
                let page = if start > 0 {
                    start
                } else {
                    saved.map(|b| b.page).unwrap_or(0).min(src.len() - 1)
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
                });
                self.error = None;
                self.dirty = true;
                self.view = View::Reader;
                self.opened_at = Instant::now();
            }
            Ok(_) => self.error = Some(tf("err.no_images", &[&path.display().to_string()])),
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    fn save_book(&mut self) {
        if let Some(b) = &self.book {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            self.store.books.insert(
                Store::key(b.src.id()),
                BookState {
                    page: b.page,
                    page_count: b.src.len(),
                    layout: b.opts.clone(),
                    last_opened: now,
                    text_offset: 0,
                    finished: b.layout.spread_of(b.page) + 1 >= b.layout.spreads.len(),
                },
            );
        }
        if let Some(t) = &self.text {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let e = self.store.books.entry(Store::key(&t.path)).or_default();
            e.text_offset = t.offset();
            e.page_count = t.doc.total_len();
            e.finished = t.at_end();
            e.last_opened = now;
        }
        self.store.high_quality = self.filters.high_quality;
        self.store.sharpen = self.filters.sharpen;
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
                Event::Decoded(page) if page.generation == book.generation => {
                    if book.sizes[page.index].is_none() {
                        book.sizes[page.index] = Some(page.orig_size);
                        relayout = true;
                    }
                    let (device, queue) = (self.rs.device.clone(), self.rs.queue.clone());
                    self.rs
                        .renderer
                        .write()
                        .callback_resources
                        .get_mut::<PageRenderer>()
                        .unwrap()
                        .upload(&device, &queue, &page);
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
        if let Some(b) = &mut self.book {
            let p = b.layout.step(b.page, delta);
            if p != b.page {
                b.page = p;
                self.dirty = true;
                self.turned_at = Some(Instant::now());
            }
        }
    }

    fn go_to(&mut self, page: usize) {
        if let Some(b) = &mut self.book {
            let p = page.min(b.src.len().saturating_sub(1));
            b.page = b.layout.spreads[b.layout.spread_of(p)].first;
            self.dirty = true;
        }
    }

    fn update_layout(&mut self, f: impl FnOnce(&mut LayoutOpts, usize)) {
        if let Some(b) = &mut self.book {
            f(&mut b.opts, b.page);
            b.layout = Layout::compute(&b.sizes, &b.opts);
            b.page = b.layout.spreads[b.layout.spread_of(b.page)].first;
            self.store.default_layout = LayoutOpts {
                forced_single: Default::default(),
                ..b.opts.clone()
            };
            self.dirty = true;
        }
    }

    fn handle_input(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        if self.text.is_some() {
            self.handle_text_input(ctx);
            return;
        }
        let rtl = self.book.as_ref().map(|b| b.opts.rtl).unwrap_or(false);
        // In RTL books the "next" arrow points left, like turning a real manga page.
        let (left, right) = if rtl { (1, -1) } else { (-1, 1) };
        let mut nav = 0isize;
        let mut actions = Vec::new();
        let mut wheel = self.wheel_acc;
        ctx.input(|i| {
            for ev in &i.events {
                if let egui::Event::MouseWheel { unit, delta, .. } = ev {
                    // A wheel notch turns one spread; trackpads send many small deltas,
                    // so those are accumulated first.
                    let step = match unit {
                        egui::MouseWheelUnit::Point => 80.0,
                        _ => 1.0,
                    };
                    wheel += delta.y / step;
                }
                if let egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } = ev
                {
                    match key {
                        Key::ArrowLeft => nav += left,
                        Key::ArrowRight => nav += right,
                        Key::ArrowDown | Key::PageDown | Key::Space => nav += 1,
                        Key::ArrowUp | Key::PageUp | Key::Backspace => nav -= 1,
                        Key::Home => actions.push(Action::First),
                        Key::End => actions.push(Action::Last),
                        Key::D => actions.push(Action::ToggleDouble),
                        Key::R => actions.push(Action::ToggleRtl),
                        Key::C => actions.push(Action::ToggleCover),
                        Key::S => actions.push(Action::ToggleForcedSingle),
                        Key::Q => actions.push(Action::ToggleQuality),
                        Key::Tab => actions.push(Action::ToggleUi),
                        Key::F | Key::F11 => actions.push(Action::Fullscreen),
                        Key::Enter if modifiers.alt => actions.push(Action::Fullscreen),
                        Key::Escape => actions.push(Action::ExitFullscreen),
                        Key::O if modifiers.command => actions.push(Action::OpenFile),
                        _ => {}
                    }
                }
            }
            for f in &i.raw.dropped_files {
                actions.push(Action::Open(f.path().to_path_buf()));
            }
        });
        let notches = wheel.trunc();
        self.wheel_acc = wheel - notches;
        nav -= notches as isize;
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
            Action::ToggleDouble => self.update_layout(|o, _| {
                o.mode = if o.mode == ViewMode::Double {
                    ViewMode::Single
                } else {
                    ViewMode::Double
                }
            }),
            Action::ToggleRtl => self.update_layout(|o, _| o.rtl = !o.rtl),
            Action::ToggleCover => self.update_layout(|o, _| o.cover_alone = !o.cover_alone),
            Action::ToggleForcedSingle => self.update_layout(|o, page| {
                if !o.forced_single.remove(&page) {
                    o.forced_single.insert(page);
                }
            }),
            Action::ToggleQuality => {
                self.filters.high_quality = !self.filters.high_quality;
                self.dirty = true;
            }
            Action::ToggleUi => self.show_ui = !self.show_ui,
            Action::Fullscreen => {
                let fs = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!fs));
            }
            Action::ExitFullscreen => {
                if ctx.input(|i| i.viewport().fullscreen.unwrap_or(false)) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false))
                } else if self.view == View::Reader {
                    self.act(ctx, Action::Library);
                }
            }
            Action::Library => {
                self.save_book();
                self.book = None;
                self.text = None;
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
                            "zip", "cbz", "txt", "jpg", "jpeg", "png", "webp", "gif", "bmp",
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
            Action::Open(p) => self.open(&p),
        }
    }

    fn handle_text_input(&mut self, ctx: &egui::Context) {
        let mut nav = 0isize;
        let mut actions = Vec::new();
        let mut toc = false;
        let mut wheel = self.wheel_acc;
        ctx.input(|i| {
            for ev in &i.events {
                match ev {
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
                        Key::ArrowRight | Key::ArrowDown | Key::PageDown | Key::Space => nav += 1,
                        Key::ArrowLeft | Key::ArrowUp | Key::PageUp | Key::Backspace => nav -= 1,
                        Key::Home => actions.push(Action::First),
                        Key::End => actions.push(Action::Last),
                        Key::T => toc = true,
                        Key::Tab => actions.push(Action::ToggleUi),
                        Key::F | Key::F11 => actions.push(Action::Fullscreen),
                        Key::Escape => actions.push(Action::ExitFullscreen),
                        Key::O if modifiers.command => actions.push(Action::OpenFile),
                        _ => {}
                    },
                    _ => {}
                }
            }
            for f in &i.raw.dropped_files {
                actions.push(Action::Open(f.path().to_path_buf()));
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
        let mut act = None;
        let st = &mut self.store.text_style;
        let language = &mut self.store.language;
        let mut lang_changed = false;
        let before = st.clone();
        ui.horizontal_wrapped(|ui| {
            if ui
                .button(format!("📚 {}", t("lib.library")))
                .on_hover_text("Esc")
                .clicked()
            {
                act = Some(Action::Library);
            }
            if ui
                .button(t("btn.open_file"))
                .on_hover_text("Ctrl+O")
                .clicked()
            {
                act = Some(Action::OpenFile);
            }
            ui.separator();
            if let Some(tb) = &mut self.text
                && ui.selectable_label(tb.show_toc, t("txt.toc")).clicked()
            {
                tb.show_toc = !tb.show_toc;
            }
            ui.separator();
            for (th, name) in [
                (TextTheme::Paper, t("txt.theme.paper")),
                (TextTheme::Sepia, t("txt.theme.sepia")),
                (TextTheme::Dark, t("txt.theme.dark")),
                (TextTheme::Black, t("txt.theme.black")),
            ] {
                let pal = text_view::palette(th);
                let txt = egui::RichText::new(format!(" {name} "))
                    .color(pal.fg)
                    .background_color(pal.bg);
                if ui.selectable_label(st.theme == th, txt).clicked() {
                    st.theme = th;
                }
            }
            ui.separator();
            ui.selectable_value(&mut st.font, TextFont::Serif, t("txt.serif"));
            ui.selectable_value(&mut st.font, TextFont::Sans, t("txt.sans"));
            if ui
                .button(t("txt.font_file"))
                .on_hover_text(self.font_name.as_str())
                .clicked()
            {
                st.custom_font = rfd::FileDialog::new()
                    .add_filter("font", &["ttf", "otf", "ttc"])
                    .pick_file();
            }
            if st.custom_font.is_some()
                && ui
                    .small_button("✕")
                    .on_hover_text(t("txt.system_font"))
                    .clicked()
            {
                st.custom_font = None;
            }
            ui.separator();
            ui.add(
                egui::DragValue::new(&mut st.size)
                    .range(12.0..=40.0)
                    .speed(0.2)
                    .prefix(format!("{} ", t("txt.size"))),
            );
            ui.add(
                egui::DragValue::new(&mut st.line_height)
                    .range(1.2..=2.6)
                    .speed(0.01)
                    .prefix(format!("{} ", t("txt.line_height"))),
            );
            ui.menu_button(t("txt.layout"), |ui| {
                ui.add(egui::Slider::new(&mut st.margin, 0.0..=0.15).text(t("txt.margin")));
                ui.add(egui::Slider::new(&mut st.measure, 20.0..=60.0).text(t("txt.measure")));
                ui.add(egui::Slider::new(&mut st.para_gap, 0.0..=1.5).text(t("txt.para_gap")));
                ui.checkbox(&mut st.two_page, t("txt.two_page"));
                ui.checkbox(&mut st.justify, t("txt.justify"));
                ui.checkbox(&mut st.indent, t("txt.indent"));
                if ui.button(t("txt.defaults")).clicked() {
                    *st = Default::default();
                }
            });
            ui.separator();
            lang_changed = language_menu(ui, language);
        });
        if lang_changed {
            self.dirty = true;
        }

        if *st != before {
            self.dirty = true;
        }
        if let Some(a) = act {
            self.act(ui.ctx(), a);
        }
    }

    fn text_bottom_bar(&mut self, ui: &mut egui::Ui) {
        let Some(t) = &mut self.text else { return };
        let old = t.progress() * 100.0;
        let mut pct = old;
        let chapter = t
            .doc
            .chapter_at(t.pos.0)
            .map(|c| c.title.clone())
            .unwrap_or_default();
        let title = t.title();
        let changed = ui
            .horizontal(|ui| {
                ui.label(title);
                ui.separator();
                let r = ui.add(
                    egui::Slider::new(&mut pct, 0.0..=100.0)
                        .suffix("%")
                        .fixed_decimals(1),
                );
                ui.weak(chapter);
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
        let want = (st.font, st.custom_font.clone());
        if self.font_for.as_ref() != Some(&want) {
            self.font_name = text_view::install_font(&ctx, &st);
            self.font_for = Some(want);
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
        let mut act = None;
        ui.horizontal_wrapped(|ui| {
            if ui
                .button(format!("📚 {}", t("lib.library")))
                .on_hover_text("Esc")
                .clicked()
            {
                act = Some(Action::Library);
            }
            if ui
                .button(t("btn.open_file"))
                .on_hover_text("Ctrl+O")
                .clicked()
            {
                act = Some(Action::OpenFile);
            }
            if ui.button(t("btn.open_folder")).clicked() {
                act = Some(Action::OpenFolder);
            }
            ui.separator();
            if let Some(b) = &self.book {
                let o = &b.opts;
                if ui
                    .selectable_label(o.mode == ViewMode::Double, t("img.double"))
                    .clicked()
                {
                    act = Some(Action::ToggleDouble);
                }
                if ui.selectable_label(o.rtl, t("img.rtl")).clicked() {
                    act = Some(Action::ToggleRtl);
                }
                if ui
                    .selectable_label(o.cover_alone, t("img.cover"))
                    .on_hover_text(t("img.cover_tip"))
                    .clicked()
                {
                    act = Some(Action::ToggleCover);
                }
                let forced = o.forced_single.contains(&b.page);
                if ui
                    .selectable_label(forced, t("img.single_here"))
                    .on_hover_text(t("img.single_here_tip"))
                    .clicked()
                {
                    act = Some(Action::ToggleForcedSingle);
                }
                ui.separator();
            }
            if ui
                .selectable_label(self.filters.high_quality, t("img.hq"))
                .on_hover_text(t("img.hq_tip"))
                .clicked()
            {
                act = Some(Action::ToggleQuality);
            }
            ui.add_enabled(
                self.filters.high_quality,
                egui::Slider::new(&mut self.filters.sharpen, 0.0..=1.0).text(t("img.sharpen")),
            );
            ui.menu_button(t("img.adjust"), |ui| {
                ui.add(
                    egui::Slider::new(&mut self.filters.brightness, -0.3..=0.3)
                        .text(t("img.brightness")),
                );
                ui.add(
                    egui::Slider::new(&mut self.filters.contrast, 0.5..=1.8)
                        .text(t("img.contrast")),
                );
                ui.add(egui::Slider::new(&mut self.filters.gamma, 0.5..=2.0).text(t("img.gamma")));
                if ui.button(t("img.reset")).clicked() {
                    self.filters.brightness = 0.0;
                    self.filters.contrast = 1.0;
                    self.filters.gamma = 1.0;
                }
            });
            ui.separator();
            if language_menu(ui, &mut self.store.language) {
                self.dirty = true;
            }
        });
        if let Some(a) = act {
            self.act(ui.ctx(), a);
        }
    }

    fn bottom_bar(&mut self, ui: &mut egui::Ui) {
        let Some(b) = &self.book else { return };
        let n = b.src.len();
        let mut page = b.page + 1;
        let title = b.src.title();
        let name = b.src.page_name(b.page).to_string();
        let resp = ui
            .horizontal(|ui| {
                ui.label(title);
                ui.separator();
                let r =
                    ui.add(egui::Slider::new(&mut page, 1..=n.max(1)).suffix(format!(" / {n}")));
                ui.weak(name);
                r
            })
            .inner;
        if resp.changed() {
            self.go_to(page - 1);
        }
    }

    fn draw_pages(&mut self, ui: &mut egui::Ui) {
        let full = ui.max_rect();
        ui.painter().rect_filled(full, 0.0, Color32::from_gray(18));
        let Some(book) = &self.book else {
            ui.centered_and_justified(|ui| {
                ui.label(
                    egui::RichText::new(format!("{}\n{}", t("welcome"), t("welcome.keys")))
                        .size(16.0)
                        .color(Color32::GRAY),
                );
            });
            return;
        };
        if let Some(e) = &self.error {
            ui.colored_label(Color32::LIGHT_RED, e);
        }

        // Click left/right half to turn pages (direction follows reading order).
        let resp = ui.interact(full, ui.scope_id().with("pages"), egui::Sense::click());

        let spread = book.layout.spreads[book.layout.spread_of(book.page)];
        let (l, r) = spread.screen_order(book.opts.rtl);
        let aspect = |p: usize| {
            book.sizes[p]
                .map(|(w, h)| w as f32 / h as f32)
                .unwrap_or(0.7)
        };
        let slots: Vec<(usize, f32)> = [l, r]
            .into_iter()
            .flatten()
            .map(|p| (p, aspect(p)))
            .collect();
        // Fit the whole spread on screen, pages share a common height.
        let total_aspect: f32 = slots.iter().map(|s| s.1).sum();
        let h = full.height().min(full.width() / total_aspect);
        let w_total = h * total_aspect;
        let ppp = ui.ctx().pixels_per_point();
        let snap = |v: f32| (v * ppp).round() / ppp;
        let mut x = full.center().x - w_total / 2.0;
        let y = full.center().y - h / 2.0;

        let painter = ui.painter_at(full);
        let renderer = self.rs.renderer.read();
        let pr = renderer.callback_resources.get::<PageRenderer>().unwrap();
        for (p, a) in &slots {
            let w = h * a;
            let rect = Rect::from_min_max(
                egui::pos2(snap(x), snap(y)),
                egui::pos2(snap(x + w), snap(y + h)),
            );
            if let Some(g) = pr.pages.get(p) {
                gpu::paint_page(&painter, rect, ppp, *p, g, self.filters);
            } else {
                painter.rect_stroke(
                    rect,
                    0.0,
                    (1.0, Color32::from_gray(50)),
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
            x += w;
        }
        drop(renderer);

        if resp.clicked()
            && let Some(pos) = resp.interact_pointer_pos()
        {
            let left_half = pos.x < full.center().x;
            let rtl = book.opts.rtl;
            self.go(if left_half == rtl { 1 } else { -1 });
        }
    }
}

impl App {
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
                        p.y < screen.top() + 64.0
                    } else {
                        p.y > screen.bottom() - 56.0
                    }
            })
        };
        let fresh = self.opened_at.elapsed() < Duration::from_millis(1800);
        let menus = egui::Popup::is_any_open(&ctx);
        let show_top = self.show_ui || fresh || menus || near(true);
        let show_bottom = self.show_ui || fresh || near(false);
        let fill = ui.visuals().panel_fill.gamma_multiply(0.96);
        let frame = egui::Frame::NONE
            .fill(fill)
            .inner_margin(egui::Margin::symmetric(10, 6));
        if show_top {
            egui::Area::new(egui::Id::unique("reader-top"))
                .fixed_pos(screen.left_top())
                .order(egui::Order::Foreground)
                .show(&ctx, |ui| {
                    frame.show(ui, |ui| {
                        ui.set_width(screen.width() - 20.0);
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
                .anchor(egui::Align2::LEFT_BOTTOM, egui::Vec2::ZERO)
                .order(egui::Order::Foreground)
                .show(&ctx, |ui| {
                    frame.show(ui, |ui| {
                        ui.set_width(screen.width() - 20.0);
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
    }

    fn library(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let dark = ctx.theme() == egui::Theme::Dark;
        if let Some(err) = self.error.clone() {
            let l = library_view::look(dark);
            egui::Panel::bottom("lib-error")
                .frame(egui::Frame::NONE.fill(l.panel).inner_margin(10))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.colored_label(l.accent, &err);
                        if ui.small_button("✕").clicked() {
                            self.error = None;
                        }
                    });
                });
        }
        let action = egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| self.lib.ui(ui, &self.store, &mut self.bg, dark))
            .inner;
        let Some(action) = action else { return };
        match action {
            library_view::Action::Open(p) => self.open(&p),
            library_view::Action::OpenFile => self.act(&ctx, Action::OpenFile),
            library_view::Action::AddRoot => {
                if let Some(p) = rfd::FileDialog::new().pick_folder()
                    && !self.store.roots.contains(&p)
                {
                    self.store.roots.push(p);
                    self.bg.rescan(&ctx, self.store.roots.clone());
                    self.dirty = true;
                }
            }
            library_view::Action::RemoveRoot(r) => {
                self.store.roots.retain(|x| x != &r);
                // Books under that folder leave the shelf; their reading state is kept.
                self.store.entries.retain(|e| !e.path.starts_with(&r));
                self.dirty = true;
            }
            library_view::Action::Rescan => self.bg.rescan(&ctx, self.store.roots.clone()),
            library_view::Action::Theme(th) => {
                self.store.ui_theme = th;
                self.dirty = true;
            }
            library_view::Action::Language(l) => {
                i18n::set_language(l.as_deref());
                self.store.language = l;
                self.dirty = true;
            }
        }
    }

    fn handle_library_input(&mut self, ctx: &egui::Context) {
        let mut actions = Vec::new();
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
                        Key::Escape => actions.push(Action::ExitFullscreen),
                        Key::O if modifiers.command => actions.push(Action::OpenFile),
                        _ => {}
                    }
                }
            }
            for f in &i.raw.dropped_files {
                actions.push(Action::Open(f.path().to_path_buf()));
            }
        });
        for a in actions {
            self.act(ctx, a);
        }
    }

    /// The library and menus use the bookshelf look; "System" follows Windows' setting.
    fn apply_theme(&mut self, ctx: &egui::Context) {
        if self.applied_theme == Some(self.store.ui_theme) {
            return;
        }
        ctx.set_visuals_of(egui::Theme::Dark, library_view::visuals(true));
        ctx.set_visuals_of(egui::Theme::Light, library_view::visuals(false));
        ctx.set_theme(match self.store.ui_theme {
            UiTheme::System => egui::ThemePreference::System,
            UiTheme::Night => egui::ThemePreference::Dark,
            UiTheme::Day => egui::ThemePreference::Light,
        });
        self.applied_theme = Some(self.store.ui_theme);
    }
}

enum Action {
    First,
    Last,
    ToggleDouble,
    ToggleRtl,
    ToggleCover,
    ToggleForcedSingle,
    ToggleQuality,
    ToggleUi,
    Fullscreen,
    ExitFullscreen,
    OpenFile,
    OpenFolder,
    Open(PathBuf),
    Library,
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.pump_events();
        if self.view == View::Library {
            self.handle_library_input(&ctx);
        } else {
            self.handle_input(&ctx);
        }
        self.schedule();

        let title = if let Some(b) = &self.book {
            format!(
                "{} — {}/{} — MangaReadersRoom",
                b.src.title(),
                b.page + 1,
                b.src.len()
            )
        } else if let Some(t) = &self.text {
            format!(
                "{} — {:.0}% — MangaReadersRoom",
                t.title(),
                t.progress() * 100.0
            )
        } else {
            "MangaReadersRoom".to_string()
        };
        if title != self.last_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.last_title = title;
        }

        self.apply_theme(&ctx);
        if self.bg.pump(&ctx, &mut self.store) {
            self.dirty = true;
        }

        if self.view == View::Library {
            self.library(ui);
        } else {
            self.reader(ui);
        }

        if self.dirty && self.last_save.elapsed() > Duration::from_secs(3) {
            self.save_book();
        }
        if let Some(t) = self.turned_at.take() {
            log::debug!("page turn handled in {:?}", t.elapsed());
        }
    }

    fn on_exit(&mut self) {
        self.save_book();
    }
}

/// Language picker, shown at the end of the menu bar in every mode.
/// Returns true if the language changed.
fn language_menu(ui: &mut egui::Ui, language: &mut Option<String>) -> bool {
    let mut choice: Option<Option<String>> = None;
    ui.menu_button(format!("🌐 {}", i18n::current().native), |ui| {
        let sys = i18n::LANGS[i18n::system_lang()].native;
        if ui
            .selectable_label(language.is_none(), tf("lang.system", &[sys]))
            .clicked()
        {
            choice = Some(None);
        }
        ui.separator();
        for l in i18n::LANGS {
            let on = language.as_deref() == Some(l.code);
            if ui.selectable_label(on, l.native).clicked() {
                choice = Some(Some(l.code.to_string()));
            }
        }
    })
    .response
    .on_hover_text(t("menu.language"));
    match choice {
        Some(c) => {
            i18n::set_language(c.as_deref());
            *language = c;
            ui.ctx().request_repaint();
            true
        }
        None => false,
    }
}
