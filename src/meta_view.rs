//! The shelf's side of "AI Smart 도서 정보": the genre/tag filter in the sidebar, the
//! series information strip with its AI button, the "확인 필요" picker and editor, the
//! one-time offer card, and the quiet progress line.

use eframe::egui::{self, Align2, CornerRadius, FontId, Sense, Stroke, pos2, vec2};

use manga_readers_room::i18n::{t, tf};
use manga_readers_room::meta::{self, SeriesMeta, State, Via, tags};
use manga_readers_room::settings::Store;
use manga_readers_room::shelf::Shelf;

use super::{Action, LibraryView, Look};

/// What the shelf asks the app to do with book information.
pub enum MetaAct {
    /// The one-time offer was answered.
    Offer { online: bool, ai: bool },
    /// "정보 다시 찾기" for these groups.
    Refind(Vec<String>),
    /// Search one group with the reader's own query.
    Search(String, String),
    /// The reader chose candidate `k` of a group in "확인 필요".
    Pick(String, usize),
    /// "정보 없음": stop looking this series up.
    Skip(String),
    /// "정보 지우기".
    Clear(Vec<String>),
    /// The reader edited the information (it is locked from then on).
    Edit(String, Box<SeriesMeta>),
    /// Open Options at the AI section.
    Settings,
    /// Fetch the synopsis of a series found before synopses were kept.
    Describe(String),
    /// Translate a series' synopsis with the reader's AI.
    Translate(String),
}

/// The information window for one series.
/// How long the info window shows "찾는 중…" before saying it found nothing yet.
const SEARCH_PATIENCE: std::time::Duration = std::time::Duration::from_secs(60);

pub struct InfoWin {
    pub group: String,
    pub name: String,
    query: String,
    tags: Vec<String>,
    edited: bool,
    /// The synopsis of an older entry was asked for once.
    asked_desc: bool,
    /// Show the original synopsis instead of the translation.
    original: bool,
}

impl InfoWin {
    pub fn new(store: &Store, group: &str, name: &str) -> Self {
        let m = store.meta.get(group);
        Self {
            group: group.to_string(),
            name: name.to_string(),
            query: m
                .map(|m| m.query.clone())
                .filter(|q| !q.is_empty())
                .unwrap_or_else(|| meta::query::clean(name)),
            tags: m.map(|m| m.tags.clone()).unwrap_or_default(),
            edited: false,
            asked_desc: false,
            original: false,
        }
    }
}

fn act(out: &mut Vec<Action>, a: MetaAct) {
    out.push(Action::Meta(a));
}

/// A small rounded chip; returns its response.
fn chip(ui: &mut egui::Ui, text: &str, on: bool, l: &Look) -> egui::Response {
    let font = FontId::proportional(12.5);
    let g = ui.painter().layout_no_wrap(
        text.to_string(),
        font,
        if on { egui::Color32::WHITE } else { l.ink },
    );
    let size = vec2(g.size().x + 16.0, 24.0);
    let (r, resp) = ui.allocate_exact_size(size, Sense::click());
    let fill = if on {
        l.accent
    } else if resp.hovered() {
        l.panel2
    } else {
        l.panel2.gamma_multiply(0.6)
    };
    ui.painter().rect_filled(r, CornerRadius::same(12), fill);
    ui.painter().galley(
        pos2(r.left() + 8.0, r.center().y - g.size().y / 2.0),
        g,
        l.ink,
    );
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// The AI button: a sparkle that shows whether the AI step is on.
fn ai_button(ui: &mut egui::Ui, store: &Store, l: &Look) -> egui::Response {
    let on = store.meta_prefs.online && store.meta_prefs.ai && !store.meta.clis.is_empty();
    let label = if on {
        format!("✨ {}", t("meta.ai_on"))
    } else {
        format!("✨ {}", t("meta.ai_off"))
    };
    let tip = if store.meta.clis.is_empty() {
        t("meta.ai_tip_none")
    } else if on {
        t("meta.ai_tip_on")
    } else {
        t("meta.ai_tip_off")
    };
    chip(ui, &label, on, l).on_hover_text(tip)
}

impl LibraryView {
    // ---------------------------------------------------------------- sidebar

    /// "장르·태그": chips with counts; several chosen = series with all of them.
    pub(super) fn meta_sidebar(&mut self, ui: &mut egui::Ui, l: &Look) {
        if self.index.tags.is_empty() {
            return;
        }
        if !self.fold(ui, "tags", t("lib.tags"), l) {
            return;
        }
        let tag_list = self.index.tags.clone();
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
            for (id, n) in &tag_list {
                let on = self.q.tags.contains(id);
                let label = format!("{} {}", t(tags::key(id)), n);
                if chip(ui, &label, on, l).clicked() {
                    if on {
                        self.q.tags.retain(|x| x != id);
                    } else {
                        self.q.tags.push(id.clone());
                    }
                    self.q.series = None;
                    self.selected.clear();
                }
            }
        });
        if !self.q.tags.is_empty() {
            ui.add_space(2.0);
            if ui
                .add(
                    egui::Button::new(
                        egui::RichText::new(t("lib.tags_clear"))
                            .size(12.0)
                            .color(l.dim),
                    )
                    .frame(false),
                )
                .clicked()
            {
                self.q.tags.clear();
            }
        }
    }

    /// The quiet progress line in the sidebar footer.
    pub(super) fn meta_footer(ui: &mut egui::Ui, store: &Store, l: &Look) {
        let p = store.meta.progress;
        if p.total == 0 {
            return;
        }
        ui.horizontal(|ui| {
            let text = if p.offline {
                t("meta.offline").to_string()
            } else if p.paused {
                tf("meta.paused", &[&p.done.to_string(), &p.total.to_string()])
            } else {
                ui.spinner();
                tf("meta.finding", &[&p.done.to_string(), &p.total.to_string()])
            };
            ui.label(egui::RichText::new(text).color(l.dim).size(12.0));
        });
    }

    // ------------------------------------------------------------ offer card

    /// Once, on the library home: offer to look series up (and to use the AI CLI found).
    pub(super) fn meta_offer(
        &mut self,
        ui: &mut egui::Ui,
        store: &Store,
        l: &Look,
        out: &mut Vec<Action>,
    ) {
        if store.meta_prefs.asked
            || store.meta_prefs.online
            || self.q.shelf != Shelf::All
            || self.q.series.is_some()
            || store.entries.len() < 2
        {
            return;
        }
        if self.offer_count.0 != store.rev {
            let mut groups: Vec<&str> = store
                .entries
                .iter()
                .filter(|e| !e.hidden && store.meta.get(&e.group).is_none())
                .map(|e| e.group.as_str())
                .collect();
            groups.sort_unstable();
            groups.dedup();
            self.offer_count = (store.rev, groups.len());
        }
        let n = self.offer_count.1;
        if n == 0 {
            return;
        }
        // about 6 s per series at the sources' polite pace
        let minutes = ((n * 6) as f32 / 60.0).ceil().max(1.0) as usize;
        egui::Frame::NONE
            .fill(l.panel)
            .stroke(Stroke::new(1.0, l.line))
            .corner_radius(12)
            .inner_margin(egui::Margin::symmetric(18, 14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    egui::RichText::new(format!("✨ {}", t("meta.offer_title")))
                        .size(16.0)
                        .strong(),
                );
                ui.add_space(2.0);
                ui.label(
                    egui::RichText::new(tf(
                        "meta.offer_body",
                        &[&n.to_string(), &minutes.to_string()],
                    ))
                    .size(13.0)
                    .color(l.dim),
                );
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let primary = |ui: &mut egui::Ui, text: &str| {
                        ui.add(
                            egui::Button::new(
                                egui::RichText::new(text).color(egui::Color32::WHITE),
                            )
                            .fill(l.accent),
                        )
                    };
                    if let Some(cli) = store.meta.clis.first() {
                        if primary(ui, &tf("meta.offer_ai", &[cli.name()])).clicked() {
                            act(
                                out,
                                MetaAct::Offer {
                                    online: true,
                                    ai: true,
                                },
                            );
                        }
                        if ui.button(t("meta.offer_no_ai")).clicked() {
                            act(
                                out,
                                MetaAct::Offer {
                                    online: true,
                                    ai: false,
                                },
                            );
                        }
                    } else if primary(ui, t("meta.offer_on")).clicked() {
                        act(
                            out,
                            MetaAct::Offer {
                                online: true,
                                ai: false,
                            },
                        );
                    }
                    if ui.button(t("meta.offer_later")).clicked() {
                        act(
                            out,
                            MetaAct::Offer {
                                online: false,
                                ai: false,
                            },
                        );
                    }
                });
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(t("set.info.privacy"))
                        .size(11.0)
                        .color(l.dim),
                );
            });
        ui.add_space(14.0);
    }

    // ---------------------------------------------------------- series strip

    /// Under a series' title: original title, authors, status, tags, sources, and the
    /// AI button and "정보" button.
    pub(super) fn meta_strip(
        &mut self,
        ui: &mut egui::Ui,
        store: &Store,
        group: &str,
        name: &str,
        l: &Look,
        out: &mut Vec<Action>,
    ) {
        let m = store.meta.get(group);
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
            match m {
                Some(m) if m.has_info() => {
                    let mut bits: Vec<String> = Vec::new();
                    if let Some(orig) = m.titles.first()
                        && meta::score::similarity(orig, name) < 0.99
                    {
                        bits.push(orig.clone());
                    }
                    if !m.authors.is_empty() {
                        bits.push(
                            m.authors
                                .iter()
                                .take(2)
                                .cloned()
                                .collect::<Vec<_>>()
                                .join(", "),
                        );
                    }
                    if let Some(s) = m.status {
                        bits.push(t(s.key()).to_string());
                    }
                    if let Some(y) = m.year {
                        bits.push(y.to_string());
                    }
                    if let Some(c) = &m.country {
                        bits.push(country_name(c));
                    }
                    if !m.publishers.is_empty() {
                        bits.push(m.publishers[0].clone());
                    }
                    ui.label(
                        egui::RichText::new(bits.join(" · "))
                            .size(13.0)
                            .color(l.dim),
                    );
                    for id in &m.tags {
                        if chip(ui, t(tags::key(id)), self.q.tags.contains(id), l)
                            .on_hover_text(t("meta.tag_tip"))
                            .clicked()
                        {
                            self.q.series = None;
                            self.q.shelf = Shelf::All;
                            self.q.tags = vec![id.clone()];
                        }
                    }
                    for (src, url) in &m.links {
                        ui.hyperlink_to(egui::RichText::new(src).size(12.0), url);
                    }
                    if m.via == Via::Ai {
                        ui.label(
                            egui::RichText::new(t("meta.via_ai"))
                                .size(11.0)
                                .color(l.dim),
                        );
                    }
                }
                Some(m) if m.state == State::Review => {
                    let r = ui.add(
                        egui::Label::new(
                            egui::RichText::new(tf(
                                "meta.review_n",
                                &[&m.candidates.len().to_string()],
                            ))
                            .size(13.0)
                            .color(l.accent)
                            .underline(),
                        )
                        .sense(Sense::click()),
                    );
                    if r.clicked() {
                        self.info = Some(InfoWin::new(store, group, name));
                    }
                }
                Some(m) if m.state == State::NotFound => {
                    ui.label(
                        egui::RichText::new(t("meta.not_found"))
                            .size(13.0)
                            .color(l.dim),
                    );
                }
                Some(_) => {
                    ui.label(
                        egui::RichText::new(t("meta.skipped"))
                            .size(13.0)
                            .color(l.dim),
                    );
                }
                None if store.meta_prefs.online => {
                    ui.label(
                        egui::RichText::new(t("meta.waiting"))
                            .size(13.0)
                            .color(l.dim),
                    );
                }
                None => {
                    ui.label(egui::RichText::new(t("meta.off")).size(13.0).color(l.dim));
                }
            }
            let ai = ai_button(ui, store, l);
            let on = store.meta_prefs.online && store.meta_prefs.ai && !store.meta.clis.is_empty();
            if on {
                // on: what it is doing, and "look up again"
                egui::Popup::menu(&ai).show(|ui| {
                    ui.set_min_width(220.0);
                    let cli = store
                        .meta_prefs
                        .cli
                        .or_else(|| store.meta.clis.first().copied())
                        .unwrap_or_default();
                    ui.label(
                        egui::RichText::new(format!("{} · {}", cli.name(), store.meta_prefs.model(cli)))
                            .size(12.0)
                            .color(l.dim),
                    );
                    if let Some((ok, msg)) = &store.meta.ai_note {
                        ui.label(
                            egui::RichText::new(msg)
                                .size(12.0)
                                .color(if *ok { l.dim } else { l.accent }),
                        );
                    }
                    ui.separator();
                    if ui.button(t("meta.refind")).clicked() {
                        act(out, MetaAct::Refind(vec![group.to_string()]));
                        ui.close();
                    }
                    if ui.button(t("meta.ai_settings")).clicked() {
                        act(out, MetaAct::Settings);
                        ui.close();
                    }
                });
            } else if ai.clicked() {
                act(out, MetaAct::Settings);
            }
            if chip(ui, &format!("ⓘ {}", t("meta.info")), false, l).clicked() {
                self.info = Some(InfoWin::new(store, group, name));
            }
        });
        if let Some((false, msg)) = &store.meta.ai_note {
            ui.label(egui::RichText::new(msg).size(11.0).color(l.dim));
        }
    }

    // ------------------------------------------------------- context menu

    pub(super) fn meta_menu(ui: &mut egui::Ui, groups: Vec<String>, out: &mut Vec<Action>) {
        if ui.button(t("meta.refind")).clicked() {
            act(out, MetaAct::Refind(groups.clone()));
            ui.close();
        }
        if ui.button(t("meta.clear")).clicked() {
            act(out, MetaAct::Clear(groups));
            ui.close();
        }
    }

    // ------------------------------------------------------------- window

    pub(super) fn meta_window(
        &mut self,
        ctx: &egui::Context,
        store: &Store,
        l: &Look,
        out: &mut Vec<Action>,
    ) {
        let Some(w) = &mut self.info else { return };
        let mut open = true;
        let mut close = false;
        let m = store.meta.get(&w.group).cloned();
        egui::Window::new(format!("ⓘ {}", w.name))
            .id(egui::Id::unique("meta-info"))
            .collapsible(false)
            .resizable(false)
            .default_width(460.0)
            .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .open(&mut open)
            .show(ctx, |ui| {
                ui.set_width(460.0);
                // search
                ui.label(
                    egui::RichText::new(t("meta.search_label"))
                        .size(12.0)
                        .color(l.dim),
                );
                ui.horizontal(|ui| {
                    let r = ui.add(egui::TextEdit::singleline(&mut w.query).desired_width(330.0));
                    let go = ui.button(t("meta.search")).clicked()
                        || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                    if go && !w.query.trim().is_empty() {
                        act(
                            out,
                            MetaAct::Search(w.group.clone(), w.query.trim().to_string()),
                        );
                    }
                });
                if !store.meta_prefs.online {
                    ui.label(
                        egui::RichText::new(t("meta.search_turns_on"))
                            .size(11.0)
                            .color(l.dim),
                    );
                }
                // only this series' own search: the library's background lookup shows
                // its progress on the shelf, not here
                if let Some(since) = store.meta.searching.get(&w.group) {
                    if since.elapsed() < SEARCH_PATIENCE {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(
                                egui::RichText::new(t("meta.searching"))
                                    .size(12.0)
                                    .color(l.dim),
                            );
                        });
                        ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
                    } else {
                        ui.label(
                            egui::RichText::new(t("meta.search_slow"))
                                .size(12.0)
                                .color(l.dim),
                        );
                    }
                } else if let Some((g, note)) = &store.meta.search_note
                    && *g == w.group
                {
                    ui.label(egui::RichText::new(note).size(12.0).color(l.dim));
                }
                ui.add_space(8.0);
                if let Some(m) = &m
                    && m.has_info()
                {
                    synopsis(ui, w, m, store, l, out);
                }
                // candidates (for "확인 필요", and to switch a wrong match)
                if let Some(m) = &m
                    && !m.candidates.is_empty()
                {
                    ui.label(
                        egui::RichText::new(t("meta.candidates"))
                            .size(12.0)
                            .color(l.dim),
                    );
                    for (k, c) in m.candidates.iter().enumerate() {
                        let chosen = m.has_info()
                            && ((c.source == "anilist" && m.anilist == Some(c.id))
                                || (c.source == "mangaupdates" && m.mangaupdates == Some(c.id)));
                        egui::Frame::NONE
                            .fill(if chosen { l.panel2 } else { l.panel })
                            .corner_radius(8)
                            .inner_margin(egui::Margin::symmetric(10, 6))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.vertical(|ui| {
                                        ui.label(egui::RichText::new(c.title()).strong());
                                        let main = manga_readers_room::naming::compact(c.title());
                                        let mut sub: Vec<String> = c
                                            .titles
                                            .iter()
                                            .skip(1)
                                            .filter(|x| manga_readers_room::naming::compact(x) != main)
                                            .take(2)
                                            .cloned()
                                            .collect();
                                        if let Some(a) = c.authors.first() {
                                            sub.push(a.clone());
                                        }
                                        if let Some(y) = c.year {
                                            sub.push(y.to_string());
                                        }
                                        if !c.format.is_empty() {
                                            sub.push(c.format.clone());
                                        }
                                        sub.push(meta::source_name(&c.source).to_string());
                                        ui.label(
                                            egui::RichText::new(sub.join(" · "))
                                                .size(12.0)
                                                .color(l.dim),
                                        );
                                    });
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if chosen {
                                                ui.label(egui::RichText::new("✓").color(l.accent));
                                            } else if ui.button(t("meta.pick")).clicked() {
                                                act(out, MetaAct::Pick(w.group.clone(), k));
                                            }
                                        },
                                    );
                                });
                            });
                        ui.add_space(3.0);
                    }
                    ui.add_space(6.0);
                }
                // tags: the reader can fix them; an edit is kept from then on
                ui.label(
                    egui::RichText::new(t("meta.tags_edit"))
                        .size(12.0)
                        .color(l.dim),
                );
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                    for id in tags::TAGS {
                        let on = w.tags.iter().any(|x| x == id);
                        if chip(ui, t(tags::key(id)), on, l).clicked() {
                            if on {
                                w.tags.retain(|x| x != id);
                            } else {
                                w.tags.push(id.to_string());
                            }
                            w.edited = true;
                        }
                    }
                });
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(w.edited, egui::Button::new(t("meta.save_edit")))
                        .clicked()
                    {
                        let mut n = m.clone().unwrap_or_default();
                        // keep the canonical order
                        n.tags = tags::TAGS
                            .iter()
                            .filter(|x| w.tags.iter().any(|y| y == *x))
                            .map(|x| x.to_string())
                            .collect();
                        act(out, MetaAct::Edit(w.group.clone(), Box::new(n)));
                        w.edited = false;
                    }
                    if ui.button(t("meta.refind")).clicked() {
                        act(out, MetaAct::Refind(vec![w.group.clone()]));
                    }
                    if m.as_ref().is_none_or(|m| m.state != State::Skipped)
                        && ui
                            .button(t("meta.skip"))
                            .on_hover_text(t("meta.skip_tip"))
                            .clicked()
                    {
                        act(out, MetaAct::Skip(w.group.clone()));
                        close = true;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ai_button(ui, store, l).clicked() {
                            act(out, MetaAct::Settings);
                        }
                    });
                });
                if m.as_ref()
                    .is_some_and(|m| m.locked && m.state == State::Found)
                {
                    ui.label(
                        egui::RichText::new(t("meta.locked"))
                            .size(11.0)
                            .color(l.dim),
                    );
                }
            });
        if !open || close || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.info = None;
        }
    }
}

fn country_name(c: &str) -> String {
    match c {
        "JP" => t("meta.country.jp").to_string(),
        "KR" => t("meta.country.kr").to_string(),
        "CN" | "TW" | "HK" => t("meta.country.cn").to_string(),
        _ => c.to_string(),
    }
}

/// The series' synopsis: open by default (it folds), with its source, and a translation
/// by the reader's own AI when they ask for one.
fn synopsis(
    ui: &mut egui::Ui,
    w: &mut InfoWin,
    m: &SeriesMeta,
    store: &Store,
    l: &Look,
    out: &mut Vec<Action>,
) {
    if m.description.is_none() && !m.desc_checked && !w.asked_desc && store.meta_prefs.online {
        w.asked_desc = true;
        act(out, MetaAct::Describe(w.group.clone()));
    }
    let lang = manga_readers_room::i18n::current().code;
    let busy_desc = store.meta.describing.as_deref() == Some(w.group.as_str());
    let header = match &m.description_source {
        // Wikipedia's text is CC BY-SA: name the licence with the source
        Some(src) if src == "Wikipedia" => {
            format!("{} · Wikipedia (CC BY-SA 4.0)", t("meta.synopsis"))
        }
        Some(src) => format!("{} · {}", t("meta.synopsis"), src),
        None => t("meta.synopsis").to_string(),
    };
    egui::CollapsingHeader::new(egui::RichText::new(header).size(12.0).color(l.dim))
        .id_salt(("meta-synopsis", &w.group))
        .default_open(true)
        .show(ui, |ui| {
            let Some(original) = &m.description else {
                ui.horizontal(|ui| {
                    if busy_desc {
                        ui.spinner();
                    }
                    let msg = if busy_desc {
                        t("meta.synopsis_loading")
                    } else {
                        t("meta.no_synopsis")
                    };
                    ui.label(egui::RichText::new(msg).size(12.0).color(l.dim));
                });
                return;
            };
            let translated = m
                .translation
                .as_ref()
                .filter(|(code, _)| code == lang)
                .map(|(_, text)| text.as_str());
            let text = match translated {
                Some(tr) if !w.original => tr,
                _ => original.as_str(),
            };
            egui::ScrollArea::vertical()
                .id_salt(("meta-synopsis-text", &w.group))
                .max_height(170.0)
                .show(ui, |ui| {
                    ui.add(egui::Label::new(egui::RichText::new(text).size(13.0)).wrap());
                });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if translated.is_some() {
                    let label = if w.original {
                        t("meta.show_translation")
                    } else {
                        t("meta.show_original")
                    };
                    if ui.small_button(label).clicked() {
                        w.original = !w.original;
                    }
                    if !w.original {
                        ui.label(
                            egui::RichText::new(t("meta.translated_by_ai"))
                                .size(11.0)
                                .color(l.dim),
                        );
                    }
                } else if lang != "en" {
                    let busy = store.meta.translating.as_deref() == Some(w.group.as_str());
                    ui.add_enabled_ui(!busy && store.meta.translating.is_none(), |ui| {
                        if ui
                            .small_button(format!("✨ {}", t("meta.translate")))
                            .on_hover_text(t("meta.translate_tip"))
                            .clicked()
                        {
                            act(out, MetaAct::Translate(w.group.clone()));
                        }
                    });
                    if busy {
                        ui.spinner();
                        ui.label(
                            egui::RichText::new(t("meta.translating"))
                                .size(12.0)
                                .color(l.dim),
                        );
                    }
                }
            });
            if let Some((g, msg)) = &store.meta.translate_note
                && g == &w.group
            {
                ui.add(
                    egui::Label::new(egui::RichText::new(msg).size(12.0).color(l.accent)).wrap(),
                );
            }
        });
    ui.add_space(6.0);
}
