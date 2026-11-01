//! Knobs, faders, meters, the on-screen keyboard.

use crate::theme;
use backline_devices::{ParamInfo, Unit};
use egui::{Align2, Color32, FontId, Pos2, Rect, Response, Sense, Stroke, Ui, pos2, vec2};
use std::f32::consts::PI;

/// A parameter knob: drag up/down, double-click for the default. Shows name and value.
pub fn knob(ui: &mut Ui, value: &mut f32, info: &ParamInfo) -> Response {
    if matches!(info.unit, Unit::Choice) && !info.choices.is_empty() {
        return choice(ui, value, info);
    }
    let size = vec2(64.0, 76.0);
    let (rect, mut resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let mut t = info.to_normalized(*value);
    if resp.dragged() {
        let d = resp.drag_delta();
        t = (t + (d.x - d.y) / 150.0).clamp(0.0, 1.0);
        *value = info.from_normalized(t);
        resp.mark_changed();
    }
    if resp.double_clicked() {
        *value = info.default;
        t = info.to_normalized(*value);
        resp.mark_changed();
    }
    let p = ui.painter();
    let c = pos2(rect.center().x, rect.top() + 28.0);
    let r = 18.0;
    let (a0, a1) = (0.75 * PI, 2.25 * PI);
    arc(p, c, r, a0, a1, Stroke::new(4.0, theme::LINE));
    arc(p, c, r, a0, a0 + (a1 - a0) * t, Stroke::new(4.0, theme::ACCENT));
    let a = a0 + (a1 - a0) * t;
    p.line_segment([c, c + vec2(a.cos(), a.sin()) * (r - 6.0)], Stroke::new(2.0, theme::TEXT));
    p.text(
        pos2(c.x, rect.bottom() - 18.0),
        Align2::CENTER_CENTER,
        short(info.name, 11),
        FontId::proportional(11.0),
        theme::MUTED,
    );
    p.text(
        pos2(c.x, rect.bottom() - 5.0),
        Align2::CENTER_CENTER,
        info.format(*value),
        FontId::proportional(11.0),
        theme::TEXT,
    );
    resp.on_hover_text(format!("{} — drag to change, double-click to reset", info.name))
}

fn choice(ui: &mut Ui, value: &mut f32, info: &ParamInfo) -> Response {
    ui.vertical(|ui| {
        ui.set_width(96.0);
        ui.label(egui::RichText::new(info.name).small().color(theme::MUTED));
        let mut i = value.round() as usize;
        let r = egui::ComboBox::from_id_salt(ui.next_auto_id()).width(90.0).selected_text(info.format(*value)).show_ui(
            ui,
            |ui| {
                let mut changed = false;
                for (k, label) in info.choices.iter().enumerate() {
                    changed |= ui.selectable_value(&mut i, k, *label).changed();
                }
                changed
            },
        );
        let mut resp = r.response;
        if r.inner == Some(true) {
            *value = i as f32;
            resp.mark_changed();
        }
        resp
    })
    .inner
}

fn arc(p: &egui::Painter, c: Pos2, r: f32, a0: f32, a1: f32, stroke: Stroke) {
    let n = 24;
    let pts: Vec<Pos2> =
        (0..=n).map(|i| a0 + (a1 - a0) * i as f32 / n as f32).map(|a| c + vec2(a.cos(), a.sin()) * r).collect();
    p.add(egui::Shape::line(pts, stroke));
}

pub fn short(s: &str, n: usize) -> String {
    if s.chars().count() <= n { s.to_string() } else { s.chars().take(n.saturating_sub(1)).collect::<String>() + "…" }
}

/// Vertical volume fader in dB with a level meter beside it.
pub fn fader(ui: &mut Ui, db: &mut f32, level: f32, height: f32) -> Response {
    let (rect, mut resp) = ui.allocate_exact_size(vec2(36.0, height), Sense::click_and_drag());
    let to_t = |db: f32| ((db + 60.0) / 66.0).clamp(0.0, 1.0);
    if resp.dragged() {
        let t = (to_t(*db) - resp.drag_delta().y / height).clamp(0.0, 1.0);
        *db = (t * 66.0 - 60.0).round().clamp(-60.0, 6.0);
        resp.mark_changed();
    }
    if resp.double_clicked() {
        *db = 0.0;
        resp.mark_changed();
    }
    let p = ui.painter();
    let track = Rect::from_min_size(pos2(rect.left() + 6.0, rect.top()), vec2(6.0, height));
    p.rect_filled(track, 3.0, theme::BG);
    let y = rect.bottom() - to_t(*db) * height;
    p.rect_filled(Rect::from_center_size(pos2(track.center().x, y), vec2(18.0, 8.0)), 2.0, theme::TEXT);
    meter(p, Rect::from_min_size(pos2(rect.right() - 10.0, rect.top()), vec2(6.0, height)), level);
    resp.on_hover_text(format!("{db:.0} dB — double-click for 0 dB"))
}

/// A peak meter (linear level), green to red.
pub fn meter(p: &egui::Painter, rect: Rect, level: f32) {
    p.rect_filled(rect, 2.0, theme::BG);
    let db = 20.0 * level.max(1e-6).log10();
    let t = ((db + 60.0) / 60.0).clamp(0.0, 1.0);
    let color = if db > -1.0 {
        theme::BAD
    } else if db > -9.0 {
        theme::TEMPO
    } else {
        theme::OK
    };
    p.rect_filled(Rect::from_min_max(pos2(rect.left(), rect.bottom() - rect.height() * t), rect.max), 2.0, color);
}

/// A status light.
pub fn dot(ui: &mut Ui, ok: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
    ui.painter().circle_filled(rect.center(), 5.0, theme::status(ok));
    resp
}

/// Piano keyboard from `low` for `white_keys` white keys; `lit` keys are drawn pressed and
/// `mouse` tracks the key under the pointer. Returns notes pressed (`true`) and released.
pub fn keyboard(
    ui: &mut Ui,
    low: u8,
    white_keys: usize,
    lit: &[u8],
    mouse: &mut Option<u8>,
    height: f32,
) -> Vec<(u8, bool)> {
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(width, height), Sense::click_and_drag());
    let w = width / white_keys as f32;
    let p = ui.painter();
    let is_black = |n: u8| matches!(n % 12, 1 | 3 | 6 | 8 | 10);
    let mut whites = Vec::new();
    let mut blacks = Vec::new();
    let mut note = low;
    let mut x = rect.left();
    while whites.len() < white_keys && note < 128 {
        if is_black(note) {
            blacks.push((note, Rect::from_min_size(pos2(x - w * 0.3, rect.top()), vec2(w * 0.6, height * 0.6))));
        } else {
            whites.push((note, Rect::from_min_size(pos2(x, rect.top()), vec2(w - 1.0, height))));
            x += w;
        }
        note += 1;
    }
    for (n, r) in &whites {
        let fill = if lit.contains(n) { theme::ACCENT } else { Color32::from_gray(225) };
        p.rect_filled(*r, 2.0, fill);
        if n % 12 == 0 {
            p.text(
                r.center_bottom() - vec2(0.0, 8.0),
                Align2::CENTER_CENTER,
                format!("C{}", i32::from(*n) / 12 - 2),
                FontId::proportional(9.0),
                Color32::DARK_GRAY,
            );
        }
    }
    for (n, r) in &blacks {
        p.rect_filled(*r, 2.0, if lit.contains(n) { theme::ACCENT } else { Color32::from_gray(30) });
    }
    let mut out = Vec::new();
    let pressed = resp.is_pointer_button_down_on();
    let hit = resp
        .interact_pointer_pos()
        .and_then(|pos| blacks.iter().chain(whites.iter()).find(|(_, r)| r.contains(pos)).map(|(n, _)| *n));
    match (pressed, hit) {
        (true, Some(n)) if *mouse != Some(n) => {
            if let Some(c) = mouse.replace(n) {
                out.push((c, false));
            }
            out.push((n, true));
        }
        (true, Some(_)) => {}
        _ => {
            if let Some(c) = mouse.take() {
                out.push((c, false));
            }
        }
    }
    out
}

/// A heading with some space above.
pub fn heading(ui: &mut Ui, text: &str) {
    ui.add_space(4.0);
    ui.label(egui::RichText::new(text).strong().size(15.0).color(theme::TEXT));
}

/// A dim one-line hint.
pub fn hint(ui: &mut Ui, text: &str) {
    ui.label(egui::RichText::new(text).small().color(theme::MUTED));
}

/// A rounded card frame.
pub fn card() -> egui::Frame {
    egui::Frame::new().fill(theme::CARD).corner_radius(6.0).inner_margin(8.0).stroke(Stroke::new(1.0, theme::LINE))
}
