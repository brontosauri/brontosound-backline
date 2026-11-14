//! The audio clip editor, like Ableton's sample editor: settings on the left; on the right warp,
//! the clip's own ruler and the waveform with its fades, attacks and warp markers.

use crate::blocks::{self, Span, db, setting, signed};
use crate::timeline::Pane;
use crate::widgets::{self, Look};
use crate::{View, songs, theme};
use backline_app::App;
use backline_model::{AudioBlock, Block, BlockKind, Fade, TempoMap, WarpMarker, WarpMode, bar_len};
use egui::{Align, Align2, CursorIcon, Key, Layout, Painter, Pos2, Rect, Sense, Shape, Stroke, Ui, pos2, vec2};
use std::collections::HashMap;

const SIDE: f32 = 236.0;
const TOOLS: f32 = 48.0;
const RULER: f32 = 24.0;
/// The least height the editor needs: warp, the ruler, a waveform.
pub(crate) const LEAST: f32 = TOOLS + RULER + 10.0 + 120.0 + 12.0;

/// A drag on the waveform.
#[derive(Clone, Copy, PartialEq)]
enum Drag {
    FadeIn,
    FadeOut,
    BendIn,
    BendOut,
    Marker(usize),
    Start,
    End,
}

#[derive(Default)]
pub(crate) struct AudioView {
    /// Attacks of each file, seconds.
    hits: HashMap<String, Vec<f64>>,
    /// The warp marker selected.
    marker: Option<usize>,
    drag: Option<Drag>,
}

fn attacks<'a>(app: &mut App, v: &'a mut View, file: &str) -> &'a [f64] {
    if !v.audio.hits.contains_key(file) {
        let hits = app.engine.audio_clip(&app.project.root.join(file)).map(|c| backline_engine::transients(&c));
        v.audio.hits.insert(file.to_string(), hits.unwrap_or_default());
    }
    v.audio.hits.get(file).map_or(&[], Vec::as_slice)
}

/// Beats it plays, given the file.
fn natural_len(a: &AudioBlock, map: &TempoMap, offset: f64, at: f64, secs: f64) -> f64 {
    a.beats_for(map, offset, at, (secs - offset).max(0.0))
}

/// Settings on the left, the waveform on the right. In a low panel, the main settings in a row.
pub(crate) fn editor(ui: &mut Ui, app: &mut App, v: &mut View, song: &str, b: &mut Block, height: f32) {
    let map = songs::tempo_map(app);
    let (at, offset) = (b.at, b.offset);
    let len = app.project.songs.get(song).map_or(b.len, |s| s.block_len(b));
    let secs = blocks::clip_seconds(
        app,
        match &b.kind {
            BlockKind::Audio(a) => &a.file,
            _ => return,
        },
    );
    let BlockKind::Audio(a) = &mut b.kind else { return };
    if ui.available_width() < 560.0 {
        egui::ScrollArea::horizontal().id_salt("audio_row").show(ui, |ui| {
            egui::Frame::new().inner_margin(egui::Margin::symmetric(16, 14)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    widgets::label(ui, "Plays through");
                    blocks::patch_pick(ui, app, false, &mut a.patch, 170.0);
                    ui.add_space(12.0);
                    widgets::label(ui, "Warp");
                    widgets::switch(ui, &mut a.warp.on, "Warp");
                    ui.add_space(12.0);
                    gain(ui, a, 150.0);
                });
            });
        });
        return;
    }
    let area = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), height));
    ui.allocate_rect(area, Sense::hover());
    let side = Rect::from_min_size(area.min, vec2(SIDE, area.height()));
    let main = Rect::from_min_max(pos2(side.right() + 1.0, area.top()), area.max);
    ui.painter().rect_filled(
        Rect::from_min_size(pos2(side.right(), area.top()), vec2(1.0, area.height())),
        0.0,
        theme::edge(),
    );
    widgets::region(ui, side.shrink2(vec2(16.0, 14.0)), |ui| {
        ui.spacing_mut().item_spacing.y = 8.0;
        egui::ScrollArea::vertical().id_salt("audio_side").auto_shrink([false, false]).show(ui, |ui| {
            blocks::plays_through(ui, app, v, false, &mut a.patch, &mut a.output, SIDE - 32.0);
            let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
            ui.painter().rect_filled(line, 0.0, theme::edge());
            gain(ui, a, 92.0);
            setting(ui, "Transpose", |ui| {
                let text = signed(i32::from(a.transpose), "st");
                a.transpose = widgets::whole(ui, a.transpose.into(), 1, -48..=48, &text, 112.0) as i8;
            });
            setting(ui, "Detune", |ui| {
                let text = signed(i32::from(a.detune), "ct");
                a.detune = widgets::whole(ui, a.detune.into(), 1, -50..=50, &text, 112.0) as i8;
            });
            setting(ui, "Reverse", |ui| _ = widgets::switch(ui, &mut a.reverse, "Reverse"));
            setting(ui, "Loop", |ui| _ = widgets::switch(ui, &mut a.looped, "Loop"));
        });
    });
    let tool = Rect::from_min_max(pos2(main.left() + 12.0, main.top()), pos2(main.right() - 12.0, main.top() + TOOLS));
    let was_on = a.warp.on;
    widgets::region(ui, tool, |ui| {
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ui.set_height(TOOLS);
            warp_bar(ui, app, a, &map, at);
        });
    });
    if a.warp.on != was_on && !a.looped {
        b.len = natural_len(a, &map, offset, at, secs);
    }
    ui.painter().rect_filled(
        Rect::from_min_size(pos2(main.left(), tool.bottom()), vec2(main.width(), 1.0)),
        0.0,
        theme::edge(),
    );
    let ruler = Rect::from_min_max(
        pos2(main.left() + 12.0, tool.bottom() + 1.0),
        pos2(main.right() - 12.0, tool.bottom() + 1.0 + RULER),
    );
    let wave = Rect::from_min_max(pos2(ruler.left(), ruler.bottom() + 10.0), pos2(ruler.right(), main.bottom() - 12.0));
    waveform(ui, app, v, b, (ruler, wave), &map, len, secs);
}

fn gain(ui: &mut Ui, a: &mut AudioBlock, width: f32) {
    ui.horizontal(|ui| {
        ui.set_min_height(32.0);
        ui.add_sized([56.0, 16.0], egui::Label::new(theme::t("Gain", 12.5, 400.0).color(theme::text3())));
        let mut t = (a.gain_db + 60.0) / 72.0;
        let r = widgets::slider(ui, &mut t, width);
        if r.changed() {
            a.gain_db = (t * 72.0 - 60.0).round();
        }
        if r.double_clicked() {
            a.gain_db = 0.0;
        }
        ui.label(theme::t(db(a.gain_db), 13.0, 400.0).color(theme::text2()));
    });
}

/// Warp, its mode, and the file's own tempo.
fn warp_bar(ui: &mut Ui, app: &mut App, a: &mut AudioBlock, map: &TempoMap, at: f64) {
    ui.spacing_mut().item_spacing.x = 8.0;
    widgets::label(ui, "Warp");
    widgets::switch(ui, &mut a.warp.on, "Warp");
    ui.add_space(6.0);
    let modes = [
        (WarpMode::Beats, "Beats"),
        (WarpMode::Tones, "Tones"),
        (WarpMode::Complex, "Complex"),
        (WarpMode::Repitch, "Re-pitch"),
    ];
    let options: Vec<(WarpMode, String)> = modes.iter().map(|(m, l)| (*m, l.to_string())).collect();
    widgets::choose(ui, "warp_mode", &mut a.warp.mode, &options, 112.0);
    ui.add_space(8.0);
    widgets::label(ui, "Original");
    let text = format!("{:.2} bpm", a.warp.bpm);
    widgets::number(ui, &mut a.warp.bpm, 1.0, 20.0..=400.0, &text, 136.0);
    if widgets::button(ui, Look::Secondary, None, "÷2", 30.0).clicked() {
        a.warp.bpm = (a.warp.bpm / 2.0).max(20.0);
    }
    if widgets::button(ui, Look::Secondary, None, "×2", 30.0).clicked() {
        a.warp.bpm = (a.warp.bpm * 2.0).min(400.0);
    }
    if a.warp.bpm <= 0.0 || widgets::button(ui, Look::Secondary, None, "Detect", 62.0).clicked() {
        let clip = app.engine.audio_clip(&app.project.root.join(&a.file)).ok();
        let song = map.bpm_at(at);
        a.warp.bpm = clip.and_then(|c| backline_engine::detect_bpm(&c, song)).unwrap_or(song);
    }
}

/// Fading gain drawn as a line from the bottom to the top of `r`.
fn fade_line(p: &Painter, r: Rect, fade: Fade, out: bool) {
    let n = 24;
    let (x0, w) = if out { (r.right(), -r.width()) } else { (r.left(), r.width()) };
    let pts: Vec<Pos2> = (0..=n)
        .map(|k| {
            let t = k as f32 / n as f32;
            pos2(x0 + t * w, r.bottom() - fade.gain(t) * r.height())
        })
        .collect();
    let mut shade: Vec<Pos2> = pts.clone();
    shade.push(pos2(x0 + w, r.top()));
    shade.push(pos2(x0, r.top()));
    let mesh_color = theme::field().gamma_multiply(0.72);
    for s in shade.windows(2) {
        if let [a, b] = s {
            let top = |q: Pos2| pos2(q.x, r.top());
            p.add(Shape::convex_polygon(vec![*a, *b, top(*b), top(*a)], mesh_color, Stroke::NONE));
        }
    }
    p.add(Shape::line(pts, Stroke::new(1.5, theme::text1())));
}

/// The ruler and the waveform, the whole file across. Dragged: fades, their bend, warp markers,
/// the start and end.
#[allow(clippy::too_many_arguments)]
fn waveform(
    ui: &mut Ui,
    app: &mut App,
    v: &mut View,
    b: &mut Block,
    (ruler, r): (Rect, Rect),
    map: &TempoMap,
    len: f64,
    secs: f64,
) {
    let (at, offset) = (b.at, b.offset);
    let BlockKind::Audio(a) = &b.kind else { return };
    let file = a.file.clone();
    let secs = secs.max(0.01);
    let looped = a.looped;
    let hits = attacks(app, v, &file).to_vec();
    let mut a = a.clone();
    let x = |s: f64| r.left() + (s / secs) as f32 * r.width();
    let inv = |px: f32| f64::from((px - r.left()) / r.width().max(1.0)) * secs;
    let from = offset;
    let to = (offset + a.file_seconds(map, offset, at, at + len)).min(secs);
    let p = ui.painter().clone();
    p.rect_filled(r, 9.0, theme::field());
    let id = ui.scope_id().with("wave");
    let resp = ui.interact(r.expand2(vec2(8.0, 0.0)), id, Sense::click_and_drag());
    let head = ui.interact(ruler, id.with("head"), Sense::click_and_drag());
    if resp.is_pointer_button_down_on() || head.is_pointer_button_down_on() {
        v.tl.pane = Pane::Editor;
    }
    let q = p.with_clip_rect(r.intersect(ui.clip_rect()));
    let peaks = blocks::peaks(app, v, &file).map(<[_]>::to_vec);
    match &peaks {
        Some(pk) => {
            let span = Span { secs, from: 0.0, span: secs, looped: false, reverse: a.reverse };
            blocks::wave(&q, r.shrink2(vec2(0.0, 18.0)), pk, span, theme::audio().color.gamma_multiply(0.8));
        }
        None => {
            theme::text(&q, r.center(), Align2::CENTER_CENTER, "The file can't be read", 13.0, 400.0, theme::problem());
        }
    }
    // Outside the clip is dimmed.
    let dim = theme::field().gamma_multiply(0.67);
    q.rect_filled(Rect::from_min_max(r.min, pos2(x(from), r.bottom())), 0.0, dim);
    q.rect_filled(Rect::from_min_max(pos2(x(to), r.top()), r.max), 0.0, dim);
    for h in &hits {
        q.rect_filled(Rect::from_min_size(pos2(x(*h), r.top() + 2.0), vec2(1.0, 7.0)), 0.0, theme::text3());
    }
    // Fades, in the file's time.
    let fade_secs = |beats: f64| a.file_seconds(map, offset, at, at + beats);
    let fi_x = x(from + fade_secs(a.fade_in.len));
    let fo_x = x((to - (fade_secs(len) - fade_secs((len - a.fade_out.len).max(0.0)))).max(from));
    let fade_top = r.top() + 9.0;
    if a.fade_in.len > 0.0 {
        fade_line(&q, Rect::from_min_max(pos2(x(from), fade_top), pos2(fi_x, r.bottom())), a.fade_in, false);
    }
    if a.fade_out.len > 0.0 {
        fade_line(&q, Rect::from_min_max(pos2(fo_x, fade_top), pos2(x(to), r.bottom())), a.fade_out, true);
    }
    let handles = [(fi_x, Drag::FadeIn), (fo_x, Drag::FadeOut)];
    for (hx, _) in handles {
        p.circle(pos2(hx, fade_top), 7.0, theme::text1(), Stroke::new(2.0, theme::field()));
    }
    // Warp markers.
    if a.warp.on {
        for (k, m) in a.warp.markers.iter().enumerate() {
            let c = if v.audio.marker == Some(k) { theme::accent() } else { theme::tempo().text };
            let mx = x(m.at);
            q.rect_filled(Rect::from_min_max(pos2(mx - 1.0, r.top()), pos2(mx + 1.0, r.bottom())), 0.0, c);
            q.rect_filled(Rect::from_min_size(pos2(mx - 5.0, r.top()), vec2(10.0, 12.0)), 3.0, c);
        }
    }
    // Start and end, and the bars of the clip.
    ruler_marks(&p, ruler, x(from), x(to));
    if looped {
        let brace = Rect::from_min_max(pos2(x(from), ruler.top()), pos2(x(to), ruler.top() + 4.0));
        p.rect_filled(brace, egui::CornerRadius { nw: 0, ne: 0, sw: 3, se: 3 }, theme::text2());
    }
    bars(&p, ruler, &a, map, at, offset, len, &x);

    let pos = ui.input(|i| i.pointer.interact_pos());
    let pressed = ui.input(|i| i.pointer.primary_pressed());
    if resp.double_clicked()
        && a.warp.on
        && let Some(at_px) = resp.interact_pointer_pos()
    {
        // A marker lands on the nearest attack.
        let near = hits.iter().copied().min_by(|p, q| (x(*p) - at_px.x).abs().total_cmp(&(x(*q) - at_px.x).abs()));
        let s = near.filter(|h| (x(*h) - at_px.x).abs() < 12.0).unwrap_or(inv(at_px.x));
        let beat = a.warp.beat_at(s);
        a.warp.markers.push(WarpMarker { at: s, beat });
        a.warp.tidy();
        v.audio.marker = a.warp.markers.iter().position(|m| m.at == s);
    } else if pressed && let Some(at_px) = pos {
        if head.contains_pointer() {
            let (sx, ex) = (x(from), x(to));
            v.audio.drag = if (at_px.x - sx).abs() < 12.0 {
                Some(Drag::Start)
            } else if (at_px.x - ex).abs() < 12.0 {
                Some(Drag::End)
            } else {
                None
            };
        } else if resp.contains_pointer() {
            let near = |hx: f32, hy: f32| (at_px - pos2(hx, hy)).length() < 12.0;
            let mid = r.top() + r.height() / 2.0;
            let mark = a.warp.markers.iter().position(|m| (x(m.at) - at_px.x).abs() < 6.0).filter(|_| a.warp.on);
            v.audio.drag = if near(fi_x, fade_top) {
                Some(Drag::FadeIn)
            } else if near(fo_x, fade_top) {
                Some(Drag::FadeOut)
            } else if let Some(k) = mark {
                v.audio.marker = Some(k);
                Some(Drag::Marker(k))
            } else if a.fade_in.len > 0.0 && at_px.x > x(from) && at_px.x < fi_x && (at_px.y - mid).abs() < 40.0 {
                Some(Drag::BendIn)
            } else if a.fade_out.len > 0.0 && at_px.x > fo_x && at_px.x < x(to) && (at_px.y - mid).abs() < 40.0 {
                Some(Drag::BendOut)
            } else {
                v.audio.marker = None;
                None
            };
        }
    }
    let mut offset_new = offset;
    let mut len_new = None;
    let mut at_new = at;
    if let (Some(d), Some(now)) = (v.audio.drag, pos) {
        let s = inv(now.x).clamp(0.0, secs);
        let dy = ui.input(|i| i.pointer.delta().y);
        match d {
            Drag::FadeIn => {
                a.fade_in.len = a.beats_for(map, offset, at, (s - from).max(0.0)).min(len - a.fade_out.len);
            }
            Drag::FadeOut => {
                let keep = a.beats_for(map, offset, at, (s - from).max(0.0));
                a.fade_out.len = (len - keep).clamp(0.0, len - a.fade_in.len);
            }
            Drag::BendIn => a.fade_in.bend = (a.fade_in.bend + dy / 80.0).clamp(-1.0, 1.0),
            Drag::BendOut => a.fade_out.bend = (a.fade_out.bend + dy / 80.0).clamp(-1.0, 1.0),
            Drag::Marker(k) => {
                let prev = k.checked_sub(1).and_then(|p| a.warp.markers.get(p)).map_or(0.0, |m| m.at);
                let next = a.warp.markers.get(k + 1).map_or(secs, |m| m.at);
                if let Some(m) = a.warp.markers.get_mut(k) {
                    m.at = s.clamp(prev + 0.01, next - 0.01);
                }
            }
            Drag::Start => {
                let s = s.min(to - 0.01);
                offset_new = s;
                let moved = a.file_seconds(map, offset, at, at) + (s - offset);
                at_new = (at + a.beats_for(map, offset, at, moved.max(0.0))).max(0.0);
                if moved < 0.0 {
                    at_new = (at - a.beats_for(map, s, at, -moved)).max(0.0);
                }
                len_new = Some((at + len - at_new).max(0.25));
            }
            Drag::End => {
                len_new = Some(a.beats_for(map, offset, at, (s - from).max(0.01)).max(0.25));
            }
        }
        if matches!(d, Drag::Start | Drag::End) {
            ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
        }
    }
    if ui.input(|i| i.pointer.any_released()) {
        v.audio.drag = None;
    }
    if !ui.ctx().egui_wants_keyboard_input()
        && v.tl.pane == Pane::Editor
        && v.menu.is_none()
        && ui.input(|i| i.key_pressed(Key::Delete) || i.key_pressed(Key::Backspace))
        && let Some(k) = v.audio.marker.take().filter(|k| *k < a.warp.markers.len())
    {
        a.warp.markers.remove(k);
    }
    b.kind = BlockKind::Audio(a);
    b.offset = offset_new;
    b.at = at_new;
    if let Some(l) = len_new {
        b.len = l;
    }
}

/// The clip's start and end flags.
fn ruler_marks(p: &Painter, r: Rect, a: f32, z: f32) {
    let c = theme::text2();
    let top = r.top() + 6.0;
    p.rect_filled(Rect::from_min_size(pos2(a, top), vec2(2.0, 12.0)), 0.0, c);
    p.add(Shape::convex_polygon(
        vec![pos2(a + 2.0, top), pos2(a + 10.0, top + 4.0), pos2(a + 2.0, top + 8.0)],
        c,
        Stroke::NONE,
    ));
    p.rect_filled(Rect::from_min_size(pos2(z - 2.0, top), vec2(2.0, 12.0)), 0.0, c);
    p.add(Shape::convex_polygon(
        vec![pos2(z - 2.0, top), pos2(z - 10.0, top + 4.0), pos2(z - 2.0, top + 8.0)],
        c,
        Stroke::NONE,
    ));
}

/// Bar numbers along the clip.
#[allow(clippy::too_many_arguments)]
fn bars(p: &Painter, r: Rect, a: &AudioBlock, map: &TempoMap, at: f64, offset: f64, len: f64, x: &dyn Fn(f64) -> f32) {
    let bar = bar_len(map.sig_at(at));
    let mut k = 0.0;
    let mut last = f32::NEG_INFINITY;
    while k < len + 1e-6 {
        let b = at + k;
        let px = x(offset + a.file_seconds(map, offset, at, b)).max(r.left() + 14.0);
        if px - last >= 44.0 && px < r.right() - 16.0 {
            let text = map.bar_beat(b + 1e-9).0.to_string();
            theme::text(p, pos2(px, r.top() + 5.0), Align2::LEFT_TOP, &text, 11.0, 500.0, theme::text3());
            last = px;
        }
        k += bar;
    }
}
