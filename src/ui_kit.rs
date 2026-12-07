//! Small widgets shared by the reader bars, the View menu and the settings window, so
//! they all follow the same rules: 14 pt body, 12 pt captions, 32 pt controls, an 8 pt
//! grid, and the accent colour only for things that are switched on.

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontId, Layout, Rect, RichText, Sense, Stroke, Ui,
    Vec2,
};

use crate::library_view::{self, Look};

pub const CONTROL_H: f32 = 32.0;
pub const ROW_H: f32 = 44.0;

pub fn pal(ui: &Ui) -> Look {
    library_view::look(ui.visuals().dark_mode)
}

/// Pick one of a few values: options sit side by side, the chosen one is raised.
pub fn segmented<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, opts: &[(T, &str)]) -> bool {
    let p = pal(ui);
    let font = FontId::proportional(13.0);
    let widths: Vec<f32> = opts
        .iter()
        .map(|(_, l)| {
            ui.painter()
                .layout_no_wrap(l.to_string(), font.clone(), p.ink)
                .size()
                .x
                + 20.0
        })
        .collect();
    let total = widths.iter().sum::<f32>() + 4.0;
    // Always left to right, even inside a right-aligned row.
    let (outer, _) = ui.allocate_exact_size(Vec2::new(total, CONTROL_H), Sense::hover());
    ui.painter()
        .rect_filled(outer, CornerRadius::same(8), p.panel2);
    let mut changed = false;
    let mut x = outer.left() + 2.0;
    for ((v, label), w) in opts.iter().zip(widths) {
        let r = Rect::from_min_size(
            egui::pos2(x, outer.top() + 2.0),
            Vec2::new(w, CONTROL_H - 4.0),
        );
        x += w;
        let salt = (outer.min.x as i32, outer.min.y as i32, *label);
        let resp = ui.interact(r, ui.scope_id().with(salt), Sense::click());
        let on = *v == *value;
        if on {
            ui.painter().rect_filled(r, CornerRadius::same(6), p.raised);
            ui.painter().rect_stroke(
                r,
                CornerRadius::same(6),
                Stroke::new(1.0, p.line),
                egui::StrokeKind::Inside,
            );
        } else if resp.hovered() {
            ui.painter()
                .rect_filled(r, CornerRadius::same(6), p.raised.gamma_multiply(0.45));
        }
        ui.painter().text(
            r.center(),
            Align2::CENTER_CENTER,
            *label,
            font.clone(),
            if on { p.ink } else { p.dim },
        );
        if resp.clicked() && !on {
            *value = *v;
            changed = true;
        }
    }
    changed
}

/// An on/off switch. Returns true when flipped.
pub fn switch(ui: &mut Ui, on: &mut bool) -> bool {
    let p = pal(ui);
    let size = Vec2::new(36.0, 20.0);
    let (r, resp) = ui.allocate_exact_size(size, Sense::click());
    if resp.clicked() {
        *on = !*on;
    }
    let t = ui.ctx().animate_bool_responsive(resp.id, *on);
    let track = if *on { p.accent } else { p.line };
    ui.painter().rect_filled(r, CornerRadius::same(10), track);
    let x = egui::lerp((r.left() + 10.0)..=(r.right() - 10.0), t);
    ui.painter()
        .circle_filled(egui::pos2(x, r.center().y), 7.0, Color32::WHITE);
    resp.clicked()
}

/// A square, borderless button for a single glyph (⚙, ?, ✕).
pub fn icon_button(ui: &mut Ui, glyph: &str, tip: &str) -> egui::Response {
    let p = pal(ui);
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(CONTROL_H), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(r, CornerRadius::same(8), p.panel2);
    }
    ui.painter().text(
        r.center(),
        Align2::CENTER_CENTER,
        glyph,
        FontId::proportional(16.0),
        p.ink,
    );
    resp.on_hover_text(tip)
}

/// [`icon_button`] for a line icon from [`crate::icons`].
pub fn vector_button(ui: &mut Ui, icon: &[crate::icons::Stroke], tip: &str) -> egui::Response {
    let p = pal(ui);
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(CONTROL_H), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(r, CornerRadius::same(8), p.panel2);
    }
    let c = if resp.hovered() {
        p.ink
    } else {
        p.ink.gamma_multiply(0.8)
    };
    paint_icon(
        ui.painter(),
        icon,
        Rect::from_center_size(r.center(), Vec2::splat(17.0)),
        c,
    );
    resp.on_hover_text(tip)
}

/// A text button without a box until hovered.
pub fn ghost_button(ui: &mut Ui, text: &str) -> egui::Response {
    let p = pal(ui);
    let font = FontId::proportional(14.0);
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, p.ink);
    let size = Vec2::new(galley.size().x + 24.0, CONTROL_H);
    let (r, resp) = ui.allocate_exact_size(size, Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(r, CornerRadius::same(8), p.panel2);
    }
    ui.painter().galley(
        egui::pos2(r.left() + 12.0, r.center().y - galley.size().y / 2.0),
        galley,
        p.ink,
    );
    resp
}

/// A thin vertical rule between groups in a bar.
pub fn bar_divider(ui: &mut Ui) {
    let p = pal(ui);
    let (r, _) = ui.allocate_exact_size(Vec2::new(9.0, 20.0), Sense::hover());
    ui.painter()
        .vline(r.center().x, r.y_range(), Stroke::new(1.0, p.line));
}

/// Small muted heading above a group of rows.
pub fn section(ui: &mut Ui, text: &str) {
    let p = pal(ui);
    ui.add_space(12.0);
    ui.label(RichText::new(text).size(12.0).strong().color(p.dim));
    ui.add_space(2.0);
}

/// A settings row: label (and an optional one-line explanation) on the left, the
/// control right-aligned, at least 44 pt tall, with a faint line under it.
pub fn row(ui: &mut Ui, label: &str, desc: Option<&str>, control: impl FnOnce(&mut Ui)) {
    let p = pal(ui);
    let w = ui.available_width();
    let r = ui
        .allocate_ui_with_layout(
            Vec2::new(w, ROW_H),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.set_min_size(Vec2::new(w, ROW_H));
                let lh = 19.0 + if desc.is_some() { 18.0 } else { 0.0 };
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.add_space(((ROW_H - lh) / 2.0).max(4.0));
                    ui.label(RichText::new(label).size(14.0));
                    if let Some(d) = desc {
                        ui.label(RichText::new(d).size(12.0).color(p.dim));
                    }
                    ui.add_space(4.0);
                });
                ui.with_layout(Layout::right_to_left(Align::Center), control);
            },
        )
        .response
        .rect;
    ui.painter().hline(
        r.x_range(),
        r.bottom(),
        Stroke::new(1.0, p.line.gamma_multiply(0.5)),
    );
}

/// The frame of a floating reading bar.
pub fn glass_frame(ui: &Ui) -> egui::Frame {
    let p = pal(ui);
    egui::Frame::NONE
        .fill(p.glass)
        .corner_radius(CornerRadius::same(12))
        .inner_margin(egui::Margin::symmetric(8, 8))
        .stroke(Stroke::new(1.0, p.line.gamma_multiply(0.6)))
        .shadow(egui::Shadow {
            offset: [0, 6],
            blur: 24,
            spread: 0,
            color: Color32::from_black_alpha(70),
        })
}

/// Lay out a bar in three zones: left-aligned, centred, right-aligned.
pub fn three_zones(
    ui: &mut Ui,
    left: impl FnOnce(&mut Ui),
    centre: impl FnOnce(&mut Ui),
    right: impl FnOnce(&mut Ui),
) {
    let full = ui.available_rect_before_wrap();
    let h = CONTROL_H;
    let id = ui.scope_id().with("bar-centre-w");
    let centre_w: f32 = ui.ctx().data(|d| d.get_temp(id)).unwrap_or(300.0);
    let left_rect = Rect::from_min_size(full.min, Vec2::new(full.width(), h));
    let mut lui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(left_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    left(&mut lui);
    let left_end = lui.min_rect().right();
    let mut rui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(left_rect)
            .layout(Layout::right_to_left(Align::Center)),
    );
    right(&mut rui);
    let right_start = rui.min_rect().left();
    // centre on the window, but never over the side groups
    let x = (full.center().x - centre_w / 2.0)
        .max(left_end + 8.0)
        .min(right_start - 8.0 - centre_w);
    let mut cui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(Rect::from_min_size(
                egui::pos2(x, full.top()),
                Vec2::new(centre_w + 40.0, h),
            ))
            .layout(Layout::left_to_right(Align::Center)),
    );
    centre(&mut cui);
    let w = cui.min_rect().width();
    if (w - centre_w).abs() > 0.5 {
        ui.ctx().data_mut(|d| d.insert_temp(id, w));
        ui.ctx().request_repaint();
    }
    ui.allocate_rect(
        Rect::from_min_size(full.min, Vec2::new(full.width(), h)),
        Sense::hover(),
    );
}

/// Draw a line icon from [`crate::icons`] centred in `rect` (drawn in a 24-unit box).
pub fn paint_icon(p: &egui::Painter, icon: &[crate::icons::Stroke], rect: Rect, color: Color32) {
    let s = rect.width().min(rect.height()) / 24.0;
    let o = rect.center() - egui::vec2(12.0, 12.0) * s;
    // Lucide is drawn at 2 units on 24; a touch lighter reads better at sidebar sizes.
    let stroke = egui::Stroke::new((1.75 * s).max(1.1), color);
    for (pts, closed) in icon {
        let pts: Vec<egui::Pos2> = pts
            .iter()
            .map(|[x, y]| o + egui::vec2(*x, *y) * s)
            .collect();
        if *closed {
            p.add(egui::Shape::closed_line(pts, stroke));
        } else {
            p.add(egui::Shape::line(pts, stroke));
        }
    }
}
