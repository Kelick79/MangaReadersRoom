//! The settings window: global viewing taste, controls, saving and history, novels, general.
//!
//! Per-series and per-book choices live in the reader's "View" menu; this window only holds
//! the defaults that every new book starts from.

use std::path::PathBuf;

use eframe::egui;

use crate::gpu::Filters;
use crate::ui_kit;
use manga_readers_room::i18n::{self, t, tf};
use manga_readers_room::layout::ViewMode;
use manga_readers_room::settings::{
    Backdrop, ClickZones, DEFAULT_HIGH_QUALITY, DEFAULT_SHARPEN, Fit, NextVolume, Resume, Startup,
    Store, TextFont, TextTheme, UiTheme, ViewPrefs, WheelMode,
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    View,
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
}

pub enum Request {
    AddRoot,
    RemoveRoot(PathBuf),
    ClearHistory,
    OpenDataFolder,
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
                        (Tab::Controls, "🖱", "set.tab.controls"),
                        (Tab::Saving, "💾", "set.tab.saving"),
                        (Tab::Novel, "📝", "set.tab.novel"),
                        (Tab::General, "⚙", "set.tab.general"),
                    ] {
                        if nav_item(ui, &format!("{icon}  {}", t(key)), st.tab == tab) {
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
                                    Tab::Controls => controls_tab(ui, st, store),
                                    Tab::Saving => saving_tab(ui, st, store, &mut out),
                                    Tab::Novel => novel_tab(ui, st, store),
                                    Tab::General => general_tab(ui, store, &mut out),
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

fn nav_item(ui: &mut egui::Ui, text: &str, on: bool) -> bool {
    let p = ui_kit::pal(ui);
    let (r, resp) = ui.allocate_exact_size(egui::vec2(168.0, 36.0), egui::Sense::click());
    let r = r.shrink2(egui::vec2(8.0, 1.0));
    if on {
        ui.painter()
            .rect_filled(r, 8.0, p.accent.gamma_multiply(0.14));
        ui.painter().rect_filled(
            egui::Rect::from_min_size(r.min, egui::vec2(3.0, r.height())),
            2.0,
            p.accent,
        );
    } else if resp.hovered() {
        ui.painter().rect_filled(r, 8.0, p.panel2);
    }
    ui.painter().text(
        egui::pos2(r.left() + 12.0, r.center().y),
        egui::Align2::LEFT_CENTER,
        text,
        egui::FontId::proportional(14.0),
        if on { p.ink } else { p.dim },
    );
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
        ui_kit::segmented(
            ui,
            &mut s.font,
            &[
                (TextFont::Serif, t("txt.serif")),
                (TextFont::Sans, t("txt.sans")),
            ],
        );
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
        let font = s.custom_font.take();
        *s = Default::default();
        s.custom_font = font;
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

fn general_tab(ui: &mut egui::Ui, store: &mut Store, out: &mut Outcome) {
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
    for r in &store.roots {
        ui_kit::row(ui, &r.display().to_string(), None, |ui| {
            if ui_kit::icon_button(ui, "✕", t("lib.remove_folder")).clicked() {
                remove = Some(r.clone());
            }
        });
    }
    if let Some(r) = remove {
        out.requests.push(Request::RemoveRoot(r));
    }
    ui.add_space(8.0);
    if ui.button(t("lib.add_folder")).clicked() {
        out.requests.push(Request::AddRoot);
    }
}

fn fit_name(f: Fit) -> &'static str {
    t(match f {
        Fit::Page => "fit.page",
        Fit::Width => "fit.width",
        Fit::Height => "fit.height",
        Fit::Original => "fit.original",
    })
}
