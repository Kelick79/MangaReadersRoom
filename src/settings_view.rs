//! The settings window: global viewing taste, controls, saving and history, novels, general.
//!
//! Per-series and per-book choices live in the reader's "View" menu; this window only holds
//! the defaults that every new book starts from.

use std::path::PathBuf;

use eframe::egui;

use crate::gpu::Filters;
use crate::{icons, ui_kit};
use manga_readers_room::i18n::{self, t, tf};
use manga_readers_room::layout::ViewMode;
use manga_readers_room::settings::{
    Backdrop, ClickZones, DEFAULT_HIGH_QUALITY, DEFAULT_SHARPEN, Fit, NextVolume, Resume, Startup,
    Store, TextTheme, UiTheme, ViewPrefs, WheelMode,
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    View,
    /// "AI 도서 정보": its own tab near the top, so it is easy to find.
    BookInfo,
    Controls,
    Saving,
    Novel,
    General,
}

#[derive(Default)]
pub struct SettingsUi {
    pub open: bool,
    pub tab: Tab,
    confirm_clear: bool,
    /// The tab whose "restore defaults" button was pressed once and awaits a second press.
    confirm_reset: Option<Tab>,
    more: bool,
    /// Draw attention to the AI switch (opened from the series info panel).
    pub highlight_ai: Option<std::time::Instant>,
    confirm_meta_clear: bool,
    /// The library folder whose "기록까지 모두 지우기" was pressed once.
    confirm_forget: Option<PathBuf>,
}

pub enum Request {
    AddRoot,
    RemoveRoot(PathBuf),
    /// Move a library folder up (-1) or down (+1).
    MoveRoot(PathBuf, isize),
    /// Take a library folder out and forget every record under it.
    ForgetRoot(PathBuf),
    /// Pick where a library folder lives now.
    Relocate(PathBuf),
    ClearHistory,
    OpenDataFolder,
    /// Look up every series without information now.
    MetaFindNow,
    /// Forget every lookup (the reader's own edits stay).
    MetaClearAll,
    /// Test one AI CLI: found, signed in, answers.
    MetaCheckCli(manga_readers_room::meta::CliKind),
    /// Look for the AI CLIs again.
    MetaRedetect,
    /// The online/AI switches or the CLI changed.
    MetaPrefsChanged,
}

#[derive(Default)]
pub struct Outcome {
    pub changed: bool,
    pub requests: Vec<Request>,
}

pub fn show(
    ctx: &egui::Context,
    st: &mut SettingsUi,
    store: &mut Store,
    filters: &mut Filters,
) -> Outcome {
    let mut out = Outcome::default();
    let before = (
        store.view.clone(),
        store.default_layout.clone(),
        store.text_style.clone(),
        store.language.clone(),
        store.ui_theme,
        (filters.high_quality, filters.sharpen),
    );
    let mut open = st.open;
    // Fixed size, so switching tabs never makes the window jump.
    egui::Window::new("settings")
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .fixed_size([640.0, 520.0])
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .frame(
            egui::Frame::window(&ctx.style_of(ctx.theme()))
                .inner_margin(0)
                .corner_radius(14),
        )
        .show(ctx, |ui| {
            let p = ui_kit::pal(ui);
            ui.horizontal(|ui| {
                ui.set_min_height(52.0);
                ui.add_space(20.0);
                ui.label(egui::RichText::new(t("set.title")).size(20.0).strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(10.0);
                    if ui_kit::icon_button(ui, "✕", "Esc").clicked() {
                        open = false;
                    }
                });
            });
            let r = ui.min_rect();
            ui.painter()
                .hline(r.x_range(), r.bottom(), egui::Stroke::new(1.0, p.line));
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                // left: sections
                ui.vertical(|ui| {
                    ui.set_width(168.0);
                    ui.add_space(12.0);
                    for (tab, icon, key) in [
                        (Tab::View, "📖", "set.tab.view"),
                        (Tab::BookInfo, "✨", "set.tab.info"),
                        (Tab::Controls, "🖱", "set.tab.controls"),
                        (Tab::Saving, "💾", "set.tab.saving"),
                        (Tab::Novel, "📝", "set.tab.novel"),
                        (Tab::General, "⚙", "set.tab.general"),
                    ] {
                        if nav_item(ui, icon, t(key), st.tab == tab) {
                            st.tab = tab;
                            st.confirm_reset = None;
                        }
                    }
                });
                let r = ui.min_rect();
                ui.painter().vline(
                    r.right(),
                    r.top()..=r.top() + 468.0,
                    egui::Stroke::new(1.0, p.line),
                );
                // right: the form
                ui.vertical(|ui| {
                    ui.add_space(4.0);
                    egui::ScrollArea::vertical()
                        .max_height(460.0)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            egui::Frame::NONE
                                .inner_margin(egui::Margin {
                                    left: 24,
                                    right: 24,
                                    top: 0,
                                    bottom: 16,
                                })
                                .show(ui, |ui| match st.tab {
                                    Tab::View => view_tab(ui, st, store, filters),
                                    Tab::BookInfo => info_tab(ui, st, store, &mut out),
                                    Tab::Controls => controls_tab(ui, st, store),
                                    Tab::Saving => saving_tab(ui, st, store, &mut out),
                                    Tab::Novel => novel_tab(ui, st, store),
                                    Tab::General => general_tab(ui, st, store, &mut out),
                                });
                        });
                });
            });
        });
    st.open = open;
    let after = (
        store.view.clone(),
        store.default_layout.clone(),
        store.text_style.clone(),
        store.language.clone(),
        store.ui_theme,
        (filters.high_quality, filters.sharpen),
    );
    out.changed |= before != after;
    out
}

/// One section in the left column. A name too long for the column (Russian, French)
/// wraps onto a second line, and the item grows with it.
fn nav_item(ui: &mut egui::Ui, icon: &str, name: &str, on: bool) -> bool {
    const W: f32 = 168.0;
    const TEXT_LEFT: f32 = 20.0;
    const TEXT_RIGHT: f32 = 12.0;
    let p = ui_kit::pal(ui);
    let font = egui::FontId::proportional(14.0);
    let color = if on { p.ink } else { p.dim };
    let icon = ui
        .painter()
        .layout_no_wrap(format!("{icon}  "), font.clone(), color);
    let name_x = TEXT_LEFT + icon.size().x;
    let name = ui
        .painter()
        .layout(name.to_string(), font, color, W - TEXT_RIGHT - name_x);
    let h = (name.size().y + 14.0).max(36.0);
    let (r, resp) = ui.allocate_exact_size(egui::vec2(W, h), egui::Sense::click());
    let bg = r.shrink2(egui::vec2(8.0, 1.0));
    if on {
        ui.painter()
            .rect_filled(bg, 8.0, p.accent.gamma_multiply(0.14));
        ui.painter().rect_filled(
            egui::Rect::from_min_size(bg.min, egui::vec2(3.0, bg.height())),
            2.0,
            p.accent,
        );
    } else if resp.hovered() {
        ui.painter().rect_filled(bg, 8.0, p.panel2);
    }
    for (x, galley) in [(TEXT_LEFT, icon), (name_x, name)] {
        let pos = egui::pos2(r.left() + x, r.center().y - galley.size().y / 2.0);
        ui.painter().galley(pos, galley, color);
    }
    resp.clicked()
}

fn sw(ui: &mut egui::Ui, label: &str, desc: Option<&str>, v: &mut bool) {
    ui_kit::row(ui, label, desc, |ui| {
        ui_kit::switch(ui, v);
    });
}

fn view_tab(ui: &mut egui::Ui, st: &mut SettingsUi, store: &mut Store, filters: &mut Filters) {
    ui_kit::section(ui, t("set.view.new_books"));
    let d = &mut store.default_layout;
    ui_kit::row(ui, t("set.row.mode"), None, |ui| {
        ui_kit::segmented(
            ui,
            &mut d.mode,
            &[
                (ViewMode::Single, t("view.single")),
                (ViewMode::Double, t("view.double")),
                (ViewMode::Scroll, t("view.scroll")),
            ],
        );
    });
    ui_kit::row(ui, t("set.row.dir"), None, |ui| {
        ui_kit::segmented(
            ui,
            &mut d.rtl,
            &[(false, t("view.ltr")), (true, t("view.rtl_long"))],
        );
    });
    sw(
        ui,
        t("set.row.cover"),
        Some(t("set.row.cover_desc")),
        &mut d.cover_alone,
    );
    let v = &mut store.view;
    ui_kit::row(ui, t("set.row.fit"), None, |ui| {
        egui::ComboBox::from_id_salt("fit")
            .selected_text(fit_name(v.fit))
            .show_ui(ui, |ui| {
                for f in [Fit::Page, Fit::Width, Fit::Height, Fit::Original] {
                    ui.selectable_value(&mut v.fit, f, fit_name(f));
                }
            });
    });
    ui_kit::section(ui, t("set.sec.screen"));
    ui_kit::row(ui, t("set.view.backdrop"), None, |ui| {
        ui_kit::segmented(
            ui,
            &mut v.backdrop,
            &[
                (Backdrop::Theme, t("set.view.bd.theme")),
                (Backdrop::Black, t("set.view.bd.black")),
                (Backdrop::Gray, t("set.view.bd.gray")),
                (Backdrop::Paper, t("set.view.bd.paper")),
            ],
        );
    });
    sw(
        ui,
        t("img.hq_short"),
        Some(t("img.hq_tip")),
        &mut filters.high_quality,
    );
    ui.add_space(8.0);
    let more = if st.more { "▾" } else { "▸" };
    if ui
        .add(
            egui::Button::new(
                egui::RichText::new(format!("{more} {}", t("set.more"))).color(ui_kit::pal(ui).dim),
            )
            .frame(false),
        )
        .on_hover_text(t("set.more_tip"))
        .clicked()
    {
        st.more = !st.more;
    }
    if st.more {
        sw(
            ui,
            t("set.view.auto_wide"),
            Some(t("set.view.auto_wide_tip")),
            &mut v.auto_wide_single,
        );
        sw(ui, t("set.view.upscale"), None, &mut v.upscale_small);
        ui_kit::row(ui, t("set.view.gap"), None, |ui| {
            ui.add(egui::Slider::new(&mut v.spread_gap, 0.0..=40.0).suffix(" px"));
        });
        sw(ui, t("set.view.shadow"), None, &mut v.gutter_shadow);
        sw(ui, t("set.view.anim"), None, &mut v.page_turn_anim);
        sw(ui, t("set.view.page_number"), None, &mut v.page_number);
        ui_kit::row(ui, t("img.sharpen"), None, |ui| {
            ui.add_enabled(
                filters.high_quality,
                egui::Slider::new(&mut filters.sharpen, 0.0..=1.0),
            );
        });
    }
    ui.add_space(12.0);
    ui.label(
        egui::RichText::new(t("set.view.note"))
            .size(12.0)
            .color(ui_kit::pal(ui).dim),
    );
    if reset_button(ui, st, Tab::View, t("set.reset.view_tip")) {
        let d = ViewPrefs::default();
        let v = &mut store.view;
        v.fit = d.fit;
        v.backdrop = d.backdrop;
        v.upscale_small = d.upscale_small;
        v.auto_wide_single = d.auto_wide_single;
        v.spread_gap = d.spread_gap;
        v.gutter_shadow = d.gutter_shadow;
        v.page_turn_anim = d.page_turn_anim;
        v.page_number = d.page_number;
        store.default_layout = Default::default();
        filters.high_quality = DEFAULT_HIGH_QUALITY;
        filters.sharpen = DEFAULT_SHARPEN;
        filters.brightness = 0.0;
        filters.contrast = 1.0;
        filters.gamma = 1.0;
    }
}

fn controls_tab(ui: &mut egui::Ui, st: &mut SettingsUi, store: &mut Store) {
    let v = &mut store.view;
    ui_kit::section(ui, t("set.ctl.click"));
    ui_kit::row(ui, t("set.ctl.click_row"), None, |ui| {
        ui_kit::segmented(
            ui,
            &mut v.click_zones,
            &[
                (ClickZones::Halves, t("set.ctl.click.halves_short")),
                (ClickZones::Edges, t("set.ctl.click.edges_short")),
                (ClickZones::Off, t("set.ctl.click.off")),
            ],
        );
    });
    ui_kit::row(ui, t("set.ctl.wheel"), None, |ui| {
        ui_kit::segmented(
            ui,
            &mut v.wheel,
            &[
                (WheelMode::ScrollThenTurn, t("set.ctl.wheel.scroll_short")),
                (WheelMode::Turn, t("set.ctl.wheel.turn_short")),
            ],
        );
    });
    ui_kit::section(ui, t("set.ctl.next"));
    for (n, key) in [
        (NextVolume::Confirm, "set.ctl.next.confirm"),
        (NextVolume::Immediate, "set.ctl.next.immediate"),
        (NextVolume::Never, "set.ctl.next.never"),
    ] {
        ui_kit::row(ui, t(key), None, |ui| {
            ui.radio_value(&mut v.next_volume, n, "");
        });
    }
    ui.add_space(12.0);
    ui.label(
        egui::RichText::new(t("set.ctl.keys_note"))
            .size(12.0)
            .color(ui_kit::pal(ui).dim),
    );
    if reset_button(ui, st, Tab::Controls, t("set.reset.controls_tip")) {
        let d = ViewPrefs::default();
        let v = &mut store.view;
        v.click_zones = d.click_zones;
        v.wheel = d.wheel;
        v.next_volume = d.next_volume;
    }
}

fn saving_tab(ui: &mut egui::Ui, st: &mut SettingsUi, store: &mut Store, out: &mut Outcome) {
    let dim = ui_kit::pal(ui).dim;
    ui_kit::section(ui, t("set.save.when"));
    ui.label(
        egui::RichText::new(t("set.save.note"))
            .size(13.0)
            .color(dim),
    );
    ui_kit::row(ui, t("set.save.resume"), None, |ui| {
        ui_kit::segmented(
            ui,
            &mut store.view.resume,
            &[
                (Resume::Continue, t("set.save.resume.continue_short")),
                (Resume::FromStart, t("set.save.resume.start")),
            ],
        );
    });
    ui_kit::row(ui, t("set.save.startup"), None, |ui| {
        ui_kit::segmented(
            ui,
            &mut store.view.startup,
            &[
                (Startup::Library, t("set.save.startup.library_short")),
                (Startup::LastBook, t("set.save.startup.last_short")),
            ],
        );
    });
    ui_kit::section(ui, t("set.save.history"));
    let read = store.books.values().filter(|b| b.last_opened > 0).count();
    let count = tf("set.save.history_count", &[&read.to_string()]);
    let mut clear = false;
    ui_kit::row(ui, &count, None, |ui| {
        if !st.confirm_clear {
            if ui.button(t("set.save.clear")).clicked() {
                st.confirm_clear = true;
            }
        } else {
            if ui.button(t("set.no")).clicked() {
                st.confirm_clear = false;
            }
            if ui
                .button(egui::RichText::new(t("set.yes")).color(ui_kit::pal(ui).accent))
                .clicked()
            {
                clear = true;
            }
        }
    });
    if st.confirm_clear {
        ui.label(
            egui::RichText::new(t("set.save.clear_confirm"))
                .size(12.0)
                .color(dim),
        );
    }
    if clear {
        out.requests.push(Request::ClearHistory);
        st.confirm_clear = false;
    }
    ui_kit::section(ui, t("set.save.data"));
    let dir = manga_readers_room::settings::data_dir()
        .display()
        .to_string();
    ui_kit::row(ui, t("set.save.data_where"), Some(&dir), |ui| {
        if ui.button(t("set.save.open_folder")).clicked() {
            out.requests.push(Request::OpenDataFolder);
        }
    });
}

fn novel_tab(ui: &mut egui::Ui, st: &mut SettingsUi, store: &mut Store) {
    let s = &mut store.text_style;
    ui_kit::section(ui, t("set.novel.look"));
    ui_kit::row(ui, t("set.novel.paper"), None, |ui| {
        ui_kit::segmented(
            ui,
            &mut s.theme,
            &[
                (TextTheme::Paper, t("txt.theme.paper")),
                (TextTheme::Sepia, t("txt.theme.sepia")),
                (TextTheme::Dark, t("txt.theme.dark")),
                (TextTheme::Black, t("txt.theme.black")),
            ],
        );
    });
    ui_kit::row(ui, t("set.novel.font"), None, |ui| {
        crate::text_view::font_picker(ui, s, 220.0);
    });
    for (label, val, range, step) in [
        (t("txt.size"), &mut s.size, 12.0..=40.0, 1.0),
        (t("txt.line_height"), &mut s.line_height, 1.2..=2.6, 0.05),
        (t("txt.para_gap"), &mut s.para_gap, 0.0..=1.5, 0.05),
        (t("txt.margin"), &mut s.margin, 0.0..=0.15, 0.005),
        (t("txt.measure"), &mut s.measure, 20.0..=60.0, 1.0),
    ] {
        ui_kit::row(ui, label, None, |ui| {
            ui.add(egui::Slider::new(val, range).step_by(step));
        });
    }
    ui_kit::section(ui, t("set.novel.page"));
    sw(ui, t("txt.two_page"), None, &mut s.two_page);
    sw(ui, t("txt.justify"), None, &mut s.justify);
    sw(ui, t("txt.indent"), None, &mut s.indent);
    if reset_button(ui, st, Tab::Novel, t("set.reset.novel_tip")) {
        // keep a font file the user picked; it is not a "taste" setting
        let (font, index) = (s.custom_font.take(), s.custom_font_index);
        *s = Default::default();
        s.custom_font = font;
        s.custom_font_index = index;
    }
}

/// "Restore defaults" at the bottom of a tab. The first press asks, the second one resets,
/// so a stray click never wipes a setup. Returns true when the user confirmed.
fn reset_button(ui: &mut egui::Ui, st: &mut SettingsUi, tab: Tab, tip: &str) -> bool {
    ui.add_space(16.0);
    let mut reset = false;
    ui.horizontal(|ui| {
        if st.confirm_reset == Some(tab) {
            ui.label(egui::RichText::new(t("set.reset.confirm")).size(13.0));
            if ui_kit::ghost_button(ui, t("set.reset.yes")).clicked() {
                reset = true;
                st.confirm_reset = None;
            }
            if ui_kit::ghost_button(ui, t("set.reset.no")).clicked() {
                st.confirm_reset = None;
            }
        } else if ui_kit::ghost_button(ui, t("set.reset"))
            .on_hover_text(tip)
            .clicked()
        {
            st.confirm_reset = Some(tab);
        }
    });
    reset
}

fn general_tab(ui: &mut egui::Ui, st: &mut SettingsUi, store: &mut Store, out: &mut Outcome) {
    ui_kit::section(ui, t("set.sec.app"));
    let sys = i18n::LANGS[i18n::system_lang()].native;
    let current = match &store.language {
        None => tf("lang.system", &[sys]),
        Some(_) => i18n::current().native.to_string(),
    };
    let mut choice = None;
    ui_kit::row(ui, t("menu.language"), None, |ui| {
        egui::ComboBox::from_id_salt("lang")
            .selected_text(current)
            .show_ui(ui, |ui| {
                if ui
                    .selectable_label(store.language.is_none(), tf("lang.system", &[sys]))
                    .clicked()
                {
                    choice = Some(None);
                }
                for l in i18n::LANGS {
                    let on = store.language.as_deref() == Some(l.code);
                    if ui.selectable_label(on, l.native).clicked() {
                        choice = Some(Some(l.code.to_string()));
                    }
                }
            });
    });
    if let Some(c) = choice {
        i18n::set_language(c.as_deref());
        store.language = c;
    }
    ui_kit::row(ui, t("menu.theme"), None, |ui| {
        ui_kit::segmented(
            ui,
            &mut store.ui_theme,
            &[
                (UiTheme::System, t("theme.system_short")),
                (UiTheme::Night, t("theme.night")),
                (UiTheme::Day, t("theme.day")),
            ],
        );
    });
    ui_kit::section(ui, t("lib.folders"));
    let mut remove = None;
    let last = store.roots.len().saturating_sub(1);
    for (i, r) in store.roots.iter().enumerate() {
        let away = store.places.get(r).copied();
        let desc = match away {
            Some(manga_readers_room::presence::Place::Unplugged) => Some(t("lib.unplugged_desc")),
            Some(manga_readers_room::presence::Place::FolderGone) => {
                Some(t("lib.folder_gone_desc"))
            }
            _ => None,
        };
        ui_kit::row(ui, &r.display().to_string(), None, |ui| {
            if ui_kit::icon_button(ui, "✕", t("lib.remove_folder")).clicked() {
                remove = Some(r.clone());
            }
            // the list's order is the order of the sidebar's 서재 폴더
            ui.add_enabled_ui(i < last, |ui| {
                if ui_kit::vector_button(ui, icons::CHEVRON_DOWN, t("lib.move_down")).clicked() {
                    out.requests.push(Request::MoveRoot(r.clone(), 1));
                }
            });
            ui.add_enabled_ui(i > 0, |ui| {
                if ui_kit::vector_button(ui, icons::CHEVRON_UP, t("lib.move_up")).clicked() {
                    out.requests.push(Request::MoveRoot(r.clone(), -1));
                }
            });
        });
        if let Some(desc) = desc {
            // the drive is unplugged or the folder gone: say so, and what can be done
            ui.label(
                egui::RichText::new(desc)
                    .size(12.0)
                    .color(ui_kit::pal(ui).dim),
            );
            ui.horizontal(|ui| {
                if ui
                    .button(t("lib.relocate"))
                    .on_hover_text(t("lib.relocate_tip"))
                    .clicked()
                {
                    out.requests.push(Request::Relocate(r.clone()));
                }
                let n = store
                    .entries
                    .iter()
                    .filter(|e| e.path.starts_with(r))
                    .count();
                let n = n.to_string();
                let asking = st.confirm_forget.as_ref() == Some(r);
                let label = if asking {
                    tf("lib.forget_confirm", &[&n])
                } else {
                    tf("lib.forget_root", &[&n])
                };
                if ui.button(label).clicked() {
                    if asking {
                        out.requests.push(Request::ForgetRoot(r.clone()));
                        st.confirm_forget = None;
                    } else {
                        st.confirm_forget = Some(r.clone());
                    }
                }
            });
            ui.add_space(6.0);
        }
    }
    if let Some(r) = remove {
        out.requests.push(Request::RemoveRoot(r));
    }
    ui.add_space(8.0);
    if ui.button(t("lib.add_folder")).clicked() {
        out.requests.push(Request::AddRoot);
    }
    about_section(ui);
}

/// The project site. The support link goes to a section there rather than to a
/// payment page, so the way to support can change without a new release.
const SITE_URL: &str = "https://kelick79.github.io/MangaReadersRoom/";
const SUPPORT_URL: &str = "https://kelick79.github.io/MangaReadersRoom/#support";

/// Version, author, the website and a way to support development. Support unlocks
/// nothing: every feature is free (Store policy 10.8 keeps donations reward-free).
fn about_section(ui: &mut egui::Ui) {
    ui_kit::section(ui, t("set.sec.about"));
    let version = concat!(
        "v",
        env!("CARGO_PKG_VERSION"),
        " · ",
        env!("CARGO_PKG_AUTHORS")
    );
    ui_kit::row(ui, "Manga Readers Room", Some(version), |ui| {
        ui.hyperlink_to(t("set.about.site"), SITE_URL);
    });
    ui_kit::row(
        ui,
        t("set.about.support"),
        Some(t("set.about.support_desc")),
        |ui| {
            ui.hyperlink_to(t("set.about.support_link"), SUPPORT_URL);
        },
    );
}

fn fit_name(f: Fit) -> &'static str {
    t(match f {
        Fit::Page => "fit.page",
        Fit::Width => "fit.width",
        Fit::Height => "fit.height",
        Fit::Original => "fit.original",
    })
}

/// "AI 도서 정보": online lookup, the AI step and what is sent.
fn info_tab(ui: &mut egui::Ui, st: &mut SettingsUi, store: &mut Store, out: &mut Outcome) {
    use manga_readers_room::meta::{CliKind, State};
    let p = ui_kit::pal(ui);
    let before = store.meta_prefs.clone();
    ui.add_space(8.0);
    ui.label(
        egui::RichText::new(t("set.info.intro"))
            .size(13.0)
            .color(p.dim),
    );

    ui_kit::section(ui, t("set.info.sec.online"));
    ui_kit::row(
        ui,
        t("set.info.online"),
        Some(t("set.info.online_desc")),
        |ui| {
            ui_kit::switch(ui, &mut store.meta_prefs.online);
        },
    );

    ui_kit::section(ui, t("set.info.sec.ai"));
    let found = store.meta.clis.clone();
    let flash = st
        .highlight_ai
        .is_some_and(|t0| t0.elapsed() < std::time::Duration::from_secs(3));
    if flash {
        ui.ctx().request_repaint();
    }
    let desc = if found.is_empty() {
        t("set.info.ai_none").to_string()
    } else {
        tf(
            "set.info.ai_found",
            &[&found
                .iter()
                .map(|c| c.name())
                .collect::<Vec<_>>()
                .join(", ")],
        )
    };
    let row_top = ui.cursor().top();
    ui_kit::row(ui, t("set.info.ai"), Some(&desc), |ui| {
        if found.is_empty() {
            // Shown off while there is nothing to run; the saved choice stays.
            ui.add_enabled_ui(false, |ui| ui_kit::switch(ui, &mut false));
        } else {
            ui_kit::switch(ui, &mut store.meta_prefs.ai);
        }
    });
    if flash {
        let r = egui::Rect::from_min_max(
            egui::pos2(ui.min_rect().left() - 6.0, row_top),
            egui::pos2(ui.min_rect().right() + 6.0, ui.cursor().top()),
        );
        ui.painter().rect_stroke(
            r,
            8,
            egui::Stroke::new(2.0, p.accent),
            egui::StrokeKind::Outside,
        );
    }
    if found.is_empty() {
        ui.add(
            egui::Label::new(
                egui::RichText::new(t("set.info.install_intro"))
                    .size(12.0)
                    .color(p.dim),
            )
            .wrap(),
        );
    }
    ui_kit::row(ui, t("set.info.cli"), Some(t("set.info.cli_desc")), |ui| {
        let mut c = store.meta_prefs.cli;
        egui::ComboBox::from_id_salt("meta-cli")
            .selected_text(c.map(|k| k.name()).unwrap_or(t("set.info.cli_auto")))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut c, None, t("set.info.cli_auto"));
                for k in [CliKind::Claude, CliKind::Codex] {
                    ui.selectable_value(&mut c, Some(k), k.name());
                }
            });
        store.meta_prefs.cli = c;
    });
    for kind in [CliKind::Claude, CliKind::Codex] {
        cli_card(ui, store, out, kind, &p);
    }
    ui.horizontal(|ui| {
        ui.add_enabled_ui(!store.meta.detecting, |ui| {
            if ui
                .button(t("set.info.redetect"))
                .on_hover_text(t("set.info.redetect_tip"))
                .clicked()
            {
                out.requests.push(Request::MetaRedetect);
            }
        });
        if store.meta.detecting {
            ui.spinner();
        }
    });
    ui_kit::row(
        ui,
        t("set.info.daily"),
        Some(t("set.info.daily_desc")),
        |ui| {
            ui.add(egui::DragValue::new(&mut store.meta_prefs.daily_ai_calls).range(0..=100));
            ui.label(
                egui::RichText::new(tf(
                    "set.info.used_today",
                    &[&store.meta.ai_calls_today().to_string()],
                ))
                .size(12.0)
                .color(p.dim),
            );
        },
    );
    ui.add_space(4.0);
    ui.label(
        egui::RichText::new(t("set.info.privacy"))
            .size(12.0)
            .color(p.dim),
    );
    ui.label(
        egui::RichText::new(t("set.info.privacy_tr"))
            .size(12.0)
            .color(p.dim),
    );

    ui_kit::section(ui, t("set.info.sec.reading"));
    ui_kit::row(
        ui,
        t("set.info.direction"),
        Some(t("set.info.direction_desc")),
        |ui| {
            ui_kit::switch(ui, &mut store.meta_prefs.auto_direction);
        },
    );

    ui_kit::section(ui, t("set.info.sec.found"));
    let count = |s: State| store.meta.series.values().filter(|m| m.state == s).count();
    ui.label(
        egui::RichText::new(tf(
            "set.info.counts",
            &[
                &count(State::Found).to_string(),
                &count(State::Review).to_string(),
                &(count(State::NotFound) + count(State::Skipped)).to_string(),
            ],
        ))
        .size(13.0),
    );
    ui.horizontal(|ui| {
        ui.add_enabled_ui(store.meta_prefs.online, |ui| {
            if ui.button(t("set.info.find_now")).clicked() {
                out.requests.push(Request::MetaFindNow);
            }
        });
        let label = if st.confirm_meta_clear {
            t("set.info.clear_confirm")
        } else {
            t("set.info.clear")
        };
        if ui.button(label).clicked() {
            if st.confirm_meta_clear {
                out.requests.push(Request::MetaClearAll);
                st.confirm_meta_clear = false;
            } else {
                st.confirm_meta_clear = true;
            }
        }
    });
    ui.add_space(6.0);
    ui.label(
        egui::RichText::new(t("set.info.sources"))
            .size(11.0)
            .color(p.dim),
    );
    if store.meta_prefs != before {
        out.changed = true;
        out.requests.push(Request::MetaPrefsChanged);
    }
}

/// One AI CLI: installed or not (with version), its model, and a connection test;
/// or, when missing, a link to its official install page.
fn cli_card(
    ui: &mut egui::Ui,
    store: &mut Store,
    out: &mut Outcome,
    kind: manga_readers_room::meta::CliKind,
    p: &crate::library_view::Look,
) {
    use manga_readers_room::meta::{CliKind, ai};
    let seen = store
        .meta
        .cli_found
        .iter()
        .find(|(k, _, _)| *k == kind)
        .cloned();
    let title = match kind {
        CliKind::Claude => "Claude Code",
        CliKind::Codex => "Codex CLI",
    };
    ui.add_space(6.0);
    egui::Frame::new()
        .stroke(egui::Stroke::new(1.0, p.dim.gamma_multiply(0.35)))
        .corner_radius(8)
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(title).strong());
                ui.add_space(8.0);
                match &seen {
                    Some((_, path, version)) => {
                        let mut v = version.clone().unwrap_or_default();
                        if !store.meta_prefs.path_mut(kind).trim().is_empty() {
                            v = format!("{v} · {}", t("set.info.custom_path"));
                        }
                        ui.label(
                            egui::RichText::new(tf("set.info.cli_installed", &[&v]))
                                .size(12.0)
                                .color(p.dim),
                        )
                        .on_hover_text(path);
                    }
                    None => {
                        ui.label(
                            egui::RichText::new(t("set.info.cli_missing"))
                                .size(12.0)
                                .color(p.accent),
                        );
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    // a chosen file shows "Automatic" to undo it, else "Choose file…"
                    if !store.meta_prefs.path_mut(kind).trim().is_empty() {
                        if ui
                            .small_button(t("set.info.auto_path"))
                            .on_hover_text(format!(
                                "{}\n{}",
                                t("set.info.auto_path_tip"),
                                store.meta_prefs.path_mut(kind)
                            ))
                            .clicked()
                        {
                            store.meta_prefs.path_mut(kind).clear();
                            out.requests.push(Request::MetaPrefsChanged);
                            out.requests.push(Request::MetaRedetect);
                        }
                    } else if ui
                        .small_button(t("set.info.pick_path"))
                        .on_hover_text(t("set.info.pick_path_tip"))
                        .clicked()
                    {
                        let mut dlg = rfd::FileDialog::new();
                        if cfg!(windows) {
                            dlg = dlg.add_filter("CLI", &["exe", "cmd", "bat"]);
                        }
                        if let Some(f) = dlg.pick_file() {
                            *store.meta_prefs.path_mut(kind) = f.display().to_string();
                            out.requests.push(Request::MetaPrefsChanged);
                            out.requests.push(Request::MetaRedetect);
                        }
                    }
                });
            });
            if seen.is_some() {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(tf("set.info.model", &[kind.name()]))
                            .size(12.0)
                            .color(p.dim),
                    );
                    let m = match kind {
                        CliKind::Claude => &mut store.meta_prefs.claude_model,
                        CliKind::Codex => &mut store.meta_prefs.codex_model,
                    };
                    ui.add_space(6.0);
                    ui.add(
                        egui::TextEdit::singleline(m)
                            .desired_width(120.0)
                            .hint_text(kind.default_model()),
                    )
                    .on_hover_text(tf("set.info.model_desc", &[kind.default_model()]));
                    ui.add_space(8.0);
                    let busy = store.meta.checking.is_some();
                    ui.add_enabled_ui(!busy, |ui| {
                        if ui.button(t("set.info.check")).clicked() {
                            out.requests.push(Request::MetaCheckCli(kind));
                        }
                    });
                    if store.meta.checking == Some(kind) {
                        ui.spinner();
                        let secs = store
                            .meta
                            .checking_since
                            .map_or(0, |t| t.elapsed().as_secs());
                        ui.label(
                            egui::RichText::new(tf("set.info.checking_secs", &[&secs.to_string()]))
                                .size(12.0)
                                .color(p.dim),
                        );
                        ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
                    }
                });
                if let Some((ok, msg)) = store.meta.cli_checks.get(&kind) {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(format!("{} {msg}", if *ok { "✓" } else { "✕" }))
                                .size(12.0)
                                .color(if *ok { p.dim } else { p.accent }),
                        )
                        .wrap(),
                    );
                }
            } else {
                let (label, url) = match kind {
                    CliKind::Claude => (t("set.info.install_claude"), ai::claude_install_url()),
                    CliKind::Codex => (t("set.info.install_codex"), ai::CODEX_INSTALL.to_string()),
                };
                if ui.link(label).on_hover_text(&url).clicked() {
                    ai::open_link(&url);
                }
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(t("set.info.missing_hint"))
                            .size(12.0)
                            .color(p.dim),
                    )
                    .wrap(),
                );
                // what the search found but could not use, so the cause is visible
                for n in &store.meta.cli_notes {
                    ui.add(
                        egui::Label::new(egui::RichText::new(n).size(11.0).color(p.dim))
                            .wrap(),
                    );
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_section_names_stay_in_the_left_column() {
        for name in [
            "Сохранение и история",
            "Sauvegarde et historique",
            "General",
        ] {
            let mut right = 0.0;
            let mut out = egui::Context::default().run_ui(egui::RawInput::default(), |ui| {
                right = ui.cursor().left() + 168.0;
                nav_item(ui, "💾", name, false);
            });
            // nothing uploads the font texture here; egui asks for that to be said
            out.textures_delta.clear();
            for s in &out.shapes {
                if let egui::Shape::Text(t) = &s.shape {
                    let r = t.visual_bounding_rect();
                    assert!(r.right() <= right - 8.0, "{name:?} {r:?} past {right}");
                }
            }
        }
    }
}
