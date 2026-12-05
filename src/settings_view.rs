//! The settings window: global viewing taste, controls, saving and history, novels, general.
//!
//! Per-series and per-book choices live in the reader's "View" menu; this window only holds
//! the defaults that every new book starts from.

use std::path::PathBuf;

use eframe::egui;

use crate::gpu::Filters;
use manga_readers_room::i18n::{self, t, tf};
use manga_readers_room::layout::ViewMode;
use manga_readers_room::settings::{
    Backdrop, ClickZones, Fit, NextVolume, Resume, Startup, Store, TextFont, TextTheme, UiTheme,
    WheelMode,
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
    egui::Window::new(format!("⚙ {}", t("set.title")))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(470.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                for (tab, key) in [
                    (Tab::View, "set.tab.view"),
                    (Tab::Controls, "set.tab.controls"),
                    (Tab::Saving, "set.tab.saving"),
                    (Tab::Novel, "set.tab.novel"),
                    (Tab::General, "set.tab.general"),
                ] {
                    ui.selectable_value(&mut st.tab, tab, t(key));
                }
            });
            ui.separator();
            ui.set_min_width(450.0);
            match st.tab {
                Tab::View => view_tab(ui, store, filters),
                Tab::Controls => controls_tab(ui, store),
                Tab::Saving => saving_tab(ui, st, store, &mut out),
                Tab::Novel => novel_tab(ui, store),
                Tab::General => general_tab(ui, store, &mut out),
            }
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

fn heading(ui: &mut egui::Ui, key: &'static str) {
    ui.add_space(6.0);
    ui.label(egui::RichText::new(t(key)).strong());
}

fn view_tab(ui: &mut egui::Ui, store: &mut Store, filters: &mut Filters) {
    ui.weak(t("set.view.note"));
    heading(ui, "set.view.new_books");
    let d = &mut store.default_layout;
    let mut double = d.mode == ViewMode::Double;
    if ui.checkbox(&mut double, t("img.double")).changed() {
        d.mode = if double {
            ViewMode::Double
        } else {
            ViewMode::Single
        };
    }
    ui.checkbox(&mut d.rtl, t("img.rtl"));
    ui.checkbox(&mut d.cover_alone, t("img.cover"))
        .on_hover_text(t("img.cover_tip"));
    let v = &mut store.view;
    ui.horizontal(|ui| {
        ui.label(t("set.view.fit"));
        egui::ComboBox::from_id_salt("fit")
            .selected_text(fit_name(v.fit))
            .show_ui(ui, |ui| {
                for f in [Fit::Page, Fit::Width, Fit::Height, Fit::Original] {
                    ui.selectable_value(&mut v.fit, f, fit_name(f));
                }
            });
    });

    heading(ui, "set.view.pages");
    ui.checkbox(&mut v.auto_wide_single, t("set.view.auto_wide"))
        .on_hover_text(t("set.view.auto_wide_tip"));
    ui.checkbox(&mut v.upscale_small, t("set.view.upscale"));
    ui.add(egui::Slider::new(&mut v.spread_gap, 0.0..=40.0).text(t("set.view.gap")));
    ui.checkbox(&mut v.gutter_shadow, t("set.view.shadow"));
    ui.checkbox(&mut v.page_turn_anim, t("set.view.anim"));
    ui.checkbox(&mut v.page_number, t("set.view.page_number"));
    ui.horizontal(|ui| {
        ui.label(t("set.view.backdrop"));
        for (b, key) in [
            (Backdrop::Theme, "set.view.bd.theme"),
            (Backdrop::Black, "set.view.bd.black"),
            (Backdrop::Gray, "set.view.bd.gray"),
            (Backdrop::Paper, "set.view.bd.paper"),
        ] {
            ui.selectable_value(&mut v.backdrop, b, t(key));
        }
    });

    heading(ui, "set.view.quality");
    ui.checkbox(&mut filters.high_quality, t("img.hq"))
        .on_hover_text(t("img.hq_tip"));
    ui.add_enabled(
        filters.high_quality,
        egui::Slider::new(&mut filters.sharpen, 0.0..=1.0).text(t("img.sharpen")),
    );
}

fn controls_tab(ui: &mut egui::Ui, store: &mut Store) {
    let v = &mut store.view;
    heading(ui, "set.ctl.click");
    for (z, key) in [
        (ClickZones::Halves, "set.ctl.click.halves"),
        (ClickZones::Edges, "set.ctl.click.edges"),
        (ClickZones::Off, "set.ctl.click.off"),
    ] {
        ui.radio_value(&mut v.click_zones, z, t(key));
    }
    heading(ui, "set.ctl.wheel");
    ui.radio_value(
        &mut v.wheel,
        WheelMode::ScrollThenTurn,
        t("set.ctl.wheel.scroll"),
    );
    ui.radio_value(&mut v.wheel, WheelMode::Turn, t("set.ctl.wheel.turn"));
    heading(ui, "set.ctl.next");
    for (n, key) in [
        (NextVolume::Confirm, "set.ctl.next.confirm"),
        (NextVolume::Immediate, "set.ctl.next.immediate"),
        (NextVolume::Never, "set.ctl.next.never"),
    ] {
        ui.radio_value(&mut v.next_volume, n, t(key));
    }
    ui.add_space(8.0);
    ui.weak(t("set.ctl.keys_note"));
}

fn saving_tab(ui: &mut egui::Ui, st: &mut SettingsUi, store: &mut Store, out: &mut Outcome) {
    ui.weak(t("set.save.note"));
    heading(ui, "set.save.resume");
    ui.radio_value(
        &mut store.view.resume,
        Resume::Continue,
        t("set.save.resume.continue"),
    );
    ui.radio_value(
        &mut store.view.resume,
        Resume::FromStart,
        t("set.save.resume.start"),
    );
    heading(ui, "set.save.startup");
    ui.radio_value(
        &mut store.view.startup,
        Startup::Library,
        t("set.save.startup.library"),
    );
    ui.radio_value(
        &mut store.view.startup,
        Startup::LastBook,
        t("set.save.startup.last"),
    );
    heading(ui, "set.save.history");
    let read = store.books.values().filter(|b| b.last_opened > 0).count();
    ui.label(tf("set.save.history_count", &[&read.to_string()]));
    ui.horizontal(|ui| {
        if !st.confirm_clear {
            if ui.button(t("set.save.clear")).clicked() {
                st.confirm_clear = true;
            }
        } else {
            ui.label(t("set.save.clear_confirm"));
            if ui.button(t("set.yes")).clicked() {
                out.requests.push(Request::ClearHistory);
                st.confirm_clear = false;
            }
            if ui.button(t("set.no")).clicked() {
                st.confirm_clear = false;
            }
        }
    });
    ui.add_space(6.0);
    if ui.button(t("set.save.open_folder")).clicked() {
        out.requests.push(Request::OpenDataFolder);
    }
    ui.weak(
        manga_readers_room::settings::data_dir()
            .display()
            .to_string(),
    );
}

fn novel_tab(ui: &mut egui::Ui, store: &mut Store) {
    let s = &mut store.text_style;
    ui.horizontal(|ui| {
        for (th, key) in [
            (TextTheme::Paper, "txt.theme.paper"),
            (TextTheme::Sepia, "txt.theme.sepia"),
            (TextTheme::Dark, "txt.theme.dark"),
            (TextTheme::Black, "txt.theme.black"),
        ] {
            ui.selectable_value(&mut s.theme, th, t(key));
        }
    });
    ui.horizontal(|ui| {
        ui.selectable_value(&mut s.font, TextFont::Serif, t("txt.serif"));
        ui.selectable_value(&mut s.font, TextFont::Sans, t("txt.sans"));
    });
    ui.add(egui::Slider::new(&mut s.size, 12.0..=40.0).text(t("txt.size")));
    ui.add(egui::Slider::new(&mut s.line_height, 1.2..=2.6).text(t("txt.line_height")));
    ui.add(egui::Slider::new(&mut s.para_gap, 0.0..=1.5).text(t("txt.para_gap")));
    ui.add(egui::Slider::new(&mut s.margin, 0.0..=0.15).text(t("txt.margin")));
    ui.add(egui::Slider::new(&mut s.measure, 20.0..=60.0).text(t("txt.measure")));
    ui.checkbox(&mut s.two_page, t("txt.two_page"));
    ui.checkbox(&mut s.justify, t("txt.justify"));
    ui.checkbox(&mut s.indent, t("txt.indent"));
    if ui.button(t("txt.defaults")).clicked() {
        *s = Default::default();
    }
}

fn general_tab(ui: &mut egui::Ui, store: &mut Store, out: &mut Outcome) {
    heading(ui, "menu.language");
    let sys = i18n::LANGS[i18n::system_lang()].native;
    let current = match &store.language {
        None => tf("lang.system", &[sys]),
        Some(_) => i18n::current().native.to_string(),
    };
    egui::ComboBox::from_id_salt("lang")
        .selected_text(current)
        .show_ui(ui, |ui| {
            let mut choice = None;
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
            if let Some(c) = choice {
                i18n::set_language(c.as_deref());
                store.language = c;
            }
        });
    heading(ui, "menu.theme");
    ui.horizontal(|ui| {
        for (th, key) in [
            (UiTheme::System, "theme.system"),
            (UiTheme::Night, "theme.night"),
            (UiTheme::Day, "theme.day"),
        ] {
            ui.selectable_value(&mut store.ui_theme, th, t(key));
        }
    });
    heading(ui, "lib.folders");
    let mut remove = None;
    for r in &store.roots {
        ui.horizontal(|ui| {
            if ui
                .small_button("✕")
                .on_hover_text(t("lib.remove_folder"))
                .clicked()
            {
                remove = Some(r.clone());
            }
            ui.label(r.display().to_string());
        });
    }
    if let Some(r) = remove {
        out.requests.push(Request::RemoveRoot(r));
    }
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
