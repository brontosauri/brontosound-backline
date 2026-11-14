//! The editor of a tempo change. An instant one is a tempo and a meter; a curve is a graph of this
//! block alone, with the tempo around it greyed for context.

use crate::timeline;
use crate::widgets::{self, Look, Step};
use crate::{View, actions, songs, theme};
use backline_app::App;
use backline_model::{Block, BlockKind, Curve, Song, TempoBlock, TempoPoint, bar_len};
use egui::{Align2, Key, Painter, Pos2, Rect, Sense, Shape, Stroke, Ui, pos2, vec2};
use web_time::Instant;

/// Tap tempo: the last taps.
#[derive(Default)]
pub(crate) struct Taps(Vec<Instant>);

impl Taps {
    /// One more tap; the tempo they make, once they make one.
    fn tap(&mut self) -> Option<f64> {
        let now = Instant::now();
        if self.0.last().is_some_and(|t| now.duration_since(*t).as_secs_f64() > 2.0) {
            self.0.clear();
        }
        self.0.push(now);
        if self.0.len() > 6 {
            self.0.remove(0);
        }
        let (first, last) = (self.0.first()?, self.0.last()?);
        let beats = self.0.len().checked_sub(1).filter(|n| *n > 0)?;
        Some((beats as f64 * 60.0 / last.duration_since(*first).as_secs_f64().max(0.01)).round().clamp(20.0, 400.0))
    }
}

const SIGS: [[u8; 2]; 8] = [[2, 4], [3, 4], [4, 4], [5, 4], [6, 8], [7, 8], [9, 8], [12, 8]];

fn sig_field(ui: &mut Ui, id: &str, sig: &mut [u8; 2]) {
    let mut options: Vec<([u8; 2], String)> = SIGS.iter().map(|s| (*s, format!("{}/{}", s[0], s[1]))).collect();
    if !options.iter().any(|s| s.0 == *sig) {
        options.insert(0, (*sig, format!("{}/{}", sig[0], sig[1])));
    }
    widgets::choose(ui, id, sig, &options, 96.0);
}

pub(crate) fn field<R>(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 5.0;
        widgets::label(ui, label);
        add(ui)
    })
    .inner
}

/// An instant change: the tempo, a Tap button and the meter.
pub(crate) fn instant(ui: &mut Ui, v: &mut View, t: &mut TempoBlock) {
    let Some(pt) = t.points.first_mut() else { return };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 18.0;
        field(ui, "Tempo", |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let text = format!("{:.0} bpm", pt.bpm);
                widgets::number(ui, &mut pt.bpm, 1.0, 20.0..=400.0, &text, 124.0);
                if widgets::button(ui, Look::Secondary, None, "Tap", 32.0).clicked()
                    && let Some(bpm) = v.taps.tap()
                {
                    pt.bpm = bpm;
                }
            });
        });
        field(ui, "Time signature", |ui| sig_field(ui, "sig", &mut pt.sig));
    });
}

/// The tempo around `b` as the song has it, without `b` itself.
fn around(song: &Song, scene: Option<&str>, i: usize) -> backline_model::TempoMap {
    let mut other = song.clone();
    if let Some(x) = other.timeline_mut(scene).and_then(|t| t.blocks.get_mut(i)) {
        x.off = true;
    }
    other.tempo_map(scene).unwrap_or_default()
}

/// A curve: drag points, double-click the line to add one, Del removes the selected point; the
/// fields edit the selected point.
pub(crate) fn curve(ui: &mut Ui, app: &App, v: &mut View, song: &str, i: usize, b: &mut Block) {
    let Some(s) = app.project.songs.get(song) else { return };
    let scene = app.ui.scene.as_deref();
    let map = songs::tempo_map(app);
    let context = around(s, scene, i);
    let at = b.at;
    let BlockKind::Tempo(t) = &mut b.kind else { return };
    let len = t.len().max(0.25);
    // A bar of context on each side.
    let bar = bar_len(map.sig_at(at));
    let (from, to) = ((at - 2.0 * bar).max(0.0), at + len + 2.0 * bar);
    let before = context.bpm_at((at - 0.01).max(0.0));
    let after = t.points.last().map_or(before, |p| p.bpm);
    let lo_hi = t.points.iter().map(|p| p.bpm).chain([before]);
    let (lo, hi) = lo_hi.fold((f64::MAX, f64::MIN), |(l, h), b| (l.min(b), h.max(b)));
    let pad = ((hi - lo) * 0.18).max(4.0);
    let (lo, hi) = (lo - pad, hi + pad);
    let height = (ui.available_height() - 72.0).clamp(90.0, 240.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click_and_drag());
    let p = ui.painter();
    let plot = Rect::from_min_max(pos2(rect.left() + 36.0, rect.top() + 4.0), pos2(rect.right(), rect.bottom() - 22.0));
    p.rect_filled(plot, 9.0, theme::field());
    let x = |beat: f64| plot.left() + ((beat - from) / (to - from)) as f32 * plot.width();
    let y = |bpm: f64| plot.bottom() - ((bpm - lo) / (hi - lo)) as f32 * plot.height();
    let inv_x = |px: f32| from + f64::from((px - plot.left()) / plot.width()) * (to - from);
    let inv_y = |py: f32| lo + f64::from((plot.bottom() - py) / plot.height()) * (hi - lo);
    p.rect_filled(Rect::from_min_max(pos2(x(at), plot.top()), pos2(x(at + len), plot.bottom())), 0.0, theme::card());
    grid_and_labels(p, plot, rect, from, to, lo, hi, &map);
    // What's around it, greyed.
    let dashed = Stroke::new(1.5, theme::text3().gamma_multiply(0.7));
    p.extend(Shape::dashed_line(&[pos2(plot.left(), y(before)), pos2(x(at), y(before))], dashed, 4.0, 4.0));
    p.extend(Shape::dashed_line(&[pos2(x(at + len), y(after)), pos2(plot.right(), y(after))], dashed, 4.0, 4.0));
    let line: Vec<Pos2> = (0..=64)
        .map(|k| {
            let beat = len * f64::from(k) / 64.0;
            pos2(x(at + beat), y(t.bpm_at(beat)))
        })
        .collect();
    p.add(Shape::line(line, Stroke::new(2.0, theme::tempo().text)));

    // Points: pick, drag, add, remove.
    let hit = |pos: Pos2, t: &TempoBlock| {
        t.points
            .iter()
            .enumerate()
            .map(|(k, pt)| (k, pos2(x(at + pt.at), y(pt.bpm)).distance(pos)))
            .filter(|(_, d)| *d < 16.0)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|n| n.0)
    };
    if (resp.drag_started() || resp.clicked())
        && let Some(pos) = resp.interact_pointer_pos()
    {
        v.point = hit(pos, t).or(v.point);
    }
    if resp.double_clicked()
        && let Some(pos) = resp.interact_pointer_pos()
        && hit(pos, t).is_none()
    {
        let beat = timeline::floor(&v.tl, &map, inv_x(pos.x) - at).clamp(0.0, len);
        let bpm = inv_y(pos.y).round().clamp(20.0, 400.0);
        let sig = t.points.first().map_or([4, 4], |p| p.sig);
        t.points.push(TempoPoint { at: beat, bpm, sig, curve: Curve::Linear });
        t.points.sort_by(|a, b| a.at.total_cmp(&b.at));
        v.point = t.points.iter().position(|p| p.at == beat);
    }
    if resp.dragged()
        && let Some(pos) = resp.interact_pointer_pos()
    {
        let beat = timeline::floor(&v.tl, &map, inv_x(pos.x) - at + 0.125).max(0.0);
        let n = t.points.len();
        if let Some(k) = v.point.filter(|k| *k < n) {
            let prev = k.checked_sub(1).and_then(|p| t.points.get(p)).map_or(0.0, |p| p.at);
            let next = t.points.get(k + 1).map_or(f64::INFINITY, |p| p.at);
            if let Some(pt) = t.points.get_mut(k) {
                if k > 0 {
                    pt.at = beat.clamp(prev + 0.25, next - 0.25);
                }
                pt.bpm = inv_y(pos.y).round().clamp(20.0, 400.0);
            }
        }
    }
    let selected = v.point.filter(|k| *k < t.points.len()).unwrap_or(0);
    if ui.input(|i| i.key_pressed(Key::Delete) || i.key_pressed(Key::Backspace))
        && !ui.ctx().egui_wants_keyboard_input()
        && v.tl.pane == timeline::Pane::Editor
        && t.points.len() > 1
        && selected > 0
    {
        t.points.remove(selected);
        v.point = None;
    }
    let painter = ui.painter();
    for (k, pt) in t.points.iter().enumerate() {
        let c = pos2(x(at + pt.at), y(pt.bpm));
        if k == selected {
            painter.circle_stroke(c, 9.0, Stroke::new(2.0, theme::accent()));
            chip(painter, c, &format!("{:.0} bpm", pt.bpm));
        }
        painter.circle_filled(c, 5.5, theme::tempo().text);
    }
    if resp.is_pointer_button_down_on() {
        v.tl.pane = timeline::Pane::Editor;
    }
    ui.add_space(4.0);
    point_fields(ui, v, &map, at, t);
}

/// A small tag beside a point.
fn chip(p: &Painter, c: Pos2, text: &str) {
    let g = theme::galley(p, text, 11.5, 650.0, 200.0);
    let r = Rect::from_min_size(pos2(c.x + 12.0, c.y + 5.0), g.size() + vec2(14.0, 6.0));
    p.rect_filled(r, 5.0, theme::accent_fill());
    p.galley(r.min + vec2(7.0, 3.0), g, theme::accent_text());
}

/// The bars along the graph and the tempos up its side.
#[allow(clippy::too_many_arguments)]
fn grid_and_labels(
    p: &Painter,
    plot: Rect,
    rect: Rect,
    from: f64,
    to: f64,
    lo: f64,
    hi: f64,
    map: &backline_model::TempoMap,
) {
    let x = |beat: f64| plot.left() + ((beat - from) / (to - from)) as f32 * plot.width();
    let y = |bpm: f64| plot.bottom() - ((bpm - lo) / (hi - lo)) as f32 * plot.height();
    let mut beat = from;
    while beat <= to {
        let (bar, b) = map.bar_beat(beat);
        if (b - 1.0).abs() < 1e-6 {
            p.line_segment(
                [pos2(x(beat), plot.top()), pos2(x(beat), plot.bottom())],
                Stroke::new(1.0, theme::grid_bar()),
            );
            let at = pos2(x(beat) + 2.0, rect.bottom() - 4.0);
            theme::text(p, at, Align2::LEFT_BOTTOM, &bar.to_string(), 11.0, 500.0, theme::text3());
        }
        beat += 1.0;
    }
    for k in [0.18, 0.5, 0.82] {
        let bpm = (lo + (hi - lo) * k).round();
        let line = [pos2(plot.left(), y(bpm)), pos2(plot.right(), y(bpm))];
        p.line_segment(line, Stroke::new(1.0, theme::edge()));
        theme::text(
            p,
            pos2(rect.left(), y(bpm)),
            Align2::LEFT_CENTER,
            &format!("{bpm:.0}"),
            11.0,
            500.0,
            theme::text3(),
        );
    }
}

fn point_fields(ui: &mut Ui, v: &mut View, map: &backline_model::TempoMap, at: f64, t: &mut TempoBlock) {
    let n = t.points.len();
    let k = v.point.filter(|k| *k < n).unwrap_or(0);
    let Some(pt) = t.points.get_mut(k) else { return };
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(18.0, 6.0);
        ui.add_sized(
            [56.0, 36.0],
            egui::Label::new(theme::t(format!("Point {}", k + 1), 14.0, 650.0).color(theme::accent_text())),
        );
        field(ui, "At bar", |ui| {
            let (bar, beat) = map.bar_beat(at + pt.at);
            let text = if (beat - 1.0).abs() < 0.01 { bar.to_string() } else { format!("{bar}.{}", beat.floor()) };
            let bars = bar_len(pt.sig);
            let by = match widgets::stepper(ui, &text, &text, 104.0) {
                Step::Same => 0.0,
                Step::By(d) => f64::from(d) * bars,
                // "5" or "5.3": a bar, and a beat in it.
                Step::Typed(t) => typed_place(&t, bar, beat, bars),
            };
            if k > 0 {
                pt.at = (pt.at + by).max(0.25);
            }
        });
        field(ui, "Tempo", |ui| {
            let text = format!("{:.0} bpm", pt.bpm);
            widgets::number(ui, &mut pt.bpm, 1.0, 20.0..=400.0, &text, 124.0);
        });
        field(ui, "Time signature", |ui| sig_field(ui, "sig", &mut pt.sig));
        if k + 1 < n {
            field(ui, &format!("Curve to point {}", k + 2), |ui| {
                let options: Vec<(Curve, String)> = [
                    (Curve::Linear, "Linear"),
                    (Curve::S, "Smooth"),
                    (Curve::Exponential, "Late"),
                    (Curve::Logarithmic, "Early"),
                ]
                .iter()
                .map(|(c, l)| (*c, l.to_string()))
                .collect();
                widgets::choose(ui, "curve", &mut pt.curve, &options, 120.0);
            });
        }
    });
    let keep = t.points.get(k).map(|p| p.at);
    t.points.sort_by(|a, b| a.at.total_cmp(&b.at));
    if keep.is_some() {
        v.point = t.points.iter().position(|p| Some(p.at) == keep);
    }
}

/// The subtitle: where it plays.
pub(crate) fn place(app: &App, song: &str, b: &Block, i: usize) -> String {
    let Some(s) = app.project.songs.get(song) else { return String::new() };
    let main = s.tempo_map(None).unwrap_or_default();
    let local = songs::tempo_map(app);
    let BlockKind::Tempo(t) = &b.kind else { return String::new() };
    let points = if t.is_curve() { format!(" · {} points", t.points.len()) } else { String::new() };
    let Some(scene) = app.ui.scene.as_ref() else {
        return if t.is_curve() {
            format!("{}{points}", actions::span_text(&local, b.at, b.at + t.len()))
        } else {
            format!("Bar {}", local.bar_beat(b.at + 1e-9).0)
        };
    };
    let block = (Some(scene.clone()), i);
    let bars: Vec<String> = s
        .tempo_uses(None)
        .iter()
        .filter(|u| u.block() == Some(&block))
        .map(|u| main.bar_beat(u.start + 1e-9).0.to_string())
        .collect();
    let plays = match bars.as_slice() {
        [] => String::new(),
        [one] => format!(" · plays at bar {one} of the song"),
        many => format!(" · plays at bars {} of the song", crate::list_names(many)),
    };
    format!("{scene}, bar {}{plays}{points}", local.bar_beat(b.at + 1e-9).0)
}

/// How many beats away the place typed as `text` ("5", or "5.3" for its third beat) is from beat
/// `beat` of bar `bar`.
fn typed_place(text: &str, bar: i64, beat: f64, bars: f64) -> f64 {
    let t = text.trim();
    let (to_bar, to_beat) = t.split_once('.').unwrap_or((t, "1"));
    match (to_bar.parse::<f64>(), to_beat.parse::<f64>()) {
        (Ok(b), Ok(n)) if b.is_finite() && n.is_finite() => (b - bar as f64) * bars + n - beat,
        _ => 0.0,
    }
}
