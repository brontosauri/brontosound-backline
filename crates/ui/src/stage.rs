//! Stage mode: big, readable, hard to misclick. Space plays and pauses, ⬅/➡ (or a surface's
//! prev/next buttons, or a foot switch sending PageUp/PageDown) change song, Esc ends the show.
//! Clicking the song map or the setlist moves there, to recover from a slip or to rehearse a
//! part; Lock makes the song map ignore clicks.

use crate::icons::{self, Icon};
use crate::{View, playing, songs, theme, toggle_play, widgets};
use backline_app::{App, Page, Snap};
use backline_model::{ALL_INPUTS, BlockKind, TempoMap, bar_len, flatten};
use egui::{
    Align, Align2, Color32, CursorIcon, Frame, Layout, Margin, Rect, Response, Sense, Shape, Stroke, StrokeKind, Ui,
    Vec2, pos2, vec2,
};

const LINE: Color32 = Color32::from_rgb(0x23, 0x23, 0x2F);
const SIDE: Color32 = Color32::from_rgb(0x17, 0x17, 0x22);
const FOOT: Color32 = Color32::from_rgb(0x14, 0x14, 0x1E);
const BOX: Color32 = Color32::from_rgb(0x1A, 0x1A, 0x25);
const BOX_EDGE: Color32 = Color32::from_rgb(0x26, 0x26, 0x34);
const BUTTON: Color32 = Color32::from_rgb(0x26, 0x26, 0x34);
const BUTTON_HOVER: Color32 = Color32::from_rgb(0x34, 0x35, 0x4A);
const BEAT_OFF: Color32 = Color32::from_rgb(0x2B, 0x2B, 0x38);
const PAST: Color32 = Color32::from_rgb(0x1A, 0x1B, 0x26);
const PLAYED: Color32 = Color32::from_rgb(0x7E, 0x80, 0x94);
const UPCOMING: Color32 = Color32::from_rgb(0x22, 0x2B, 0x42);

pub fn show(ui: &mut Ui, app: &mut App, v: &View) {
    let songs = app.setlist_songs();
    let current = app.ui.song.clone().unwrap_or_default();
    let index = songs.iter().position(|s| *s == current);
    ui.style_mut().visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
    egui::Panel::top("stage_top")
        .exact_size(64.0)
        .resizable(false)
        .frame(Frame::new().fill(theme::FIELD).inner_margin(Margin::symmetric(24, 0)))
        .show(ui, |ui| header(ui, app, v, &songs, index));
    egui::Panel::bottom("stage_bottom")
        .exact_size(116.0)
        .resizable(false)
        .frame(Frame::new().fill(FOOT).inner_margin(Margin::symmetric(44, 0)))
        .show(ui, |ui| footer(ui, app, &songs, index));
    egui::Panel::right("stage_setlist")
        .exact_size(360.0)
        .resizable(false)
        .frame(Frame::new().fill(SIDE).inner_margin(Margin::symmetric(16, 24)))
        .show(ui, |ui| setlist(ui, app, &songs, index));
    egui::CentralPanel::default()
        .frame(Frame::new().fill(theme::FIELD).inner_margin(Margin { left: 44, right: 44, top: 36, bottom: 28 }))
        .show(ui, |ui| main(ui, app, &current));
}

/// "bar 9.1".
fn bar_at(tempo: &TempoMap, beat: f64) -> String {
    let (bar, b) = tempo.bar_beat(beat + 1e-9);
    format!("bar {bar}.{}", b.floor() as i64)
}

/// A big button for stage mode.
fn big(ui: &mut Ui, icon: Icon, icon_color: Color32, text: &str, height: f32, after: bool) -> Response {
    let size = if height > 50.0 { 17.0 } else { 14.0 };
    let g = theme::galley(ui.painter(), text, size, 650.0, f32::INFINITY);
    let icon_w = if height > 50.0 { 22.0 } else { 18.0 };
    let pad = if height > 50.0 { 22.0 } else { 14.0 };
    let (rect, resp) = ui.allocate_exact_size(vec2(pad * 2.0 + icon_w + 10.0 + g.size().x, height), Sense::click());
    let on = ui.is_enabled();
    let dim = |c: Color32| if on { c } else { c.gamma_multiply(0.45) };
    let p = ui.painter();
    let fill = if resp.hovered() && on { BUTTON_HOVER } else { BUTTON };
    p.rect_filled(rect, if height > 50.0 { 14.0 } else { 10.0 }, dim(fill));
    let y = rect.center().y;
    let (icon_x, text_x) = if after {
        (rect.right() - pad - icon_w, rect.left() + pad)
    } else {
        (rect.left() + pad, rect.left() + pad + icon_w + 10.0)
    };
    icons::paint(p, Rect::from_min_size(pos2(icon_x, y - icon_w / 2.0), Vec2::splat(icon_w)), icon, dim(icon_color));
    p.galley(pos2(text_x, y - g.size().y / 2.0), g, dim(theme::TEXT));
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, on, text));
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

fn header(ui: &mut Ui, app: &mut App, v: &View, songs: &[String], index: Option<usize>) {
    let rect = ui.max_rect();
    let p = ui.painter().clone();
    let y = rect.center().y;
    let g = theme::galley(&p, "Live", 14.0, 700.0, 99.0);
    let pill = Rect::from_min_size(pos2(rect.left(), y - 15.0), vec2(g.size().x + 41.0, 30.0));
    p.rect_filled(pill, 15.0, Color32::from_rgb(0x4A, 0x1F, 0x25));
    p.circle_filled(pos2(pill.left() + 16.5, y), 4.5, Color32::from_rgb(0xFF, 0x5D, 0x5D));
    p.galley(pos2(pill.left() + 29.0, y - g.size().y / 2.0), g, theme::PROBLEM_LIGHT);
    let name = app.ui.setlist.clone().unwrap_or_default();
    let r =
        theme::text_max(&p, pos2(pill.right() + 20.0, y), Align2::LEFT_CENTER, &name, 15.0, 600.0, theme::TEXT, 220.0);
    if let Some(i) = index {
        let of = format!("Song {} of {}", i + 1, songs.len());
        theme::text(&p, pos2(r.right() + 20.0, y), Align2::LEFT_CENTER, &of, 15.0, 400.0, theme::TEXT3);
    }
    let on = v.since.map_or(0.0, |t| t.elapsed().as_secs_f64());
    let time = theme::text(
        &p,
        pos2(rect.center().x + 34.0, y),
        Align2::CENTER_CENTER,
        &widgets::clock(on),
        24.0,
        650.0,
        theme::TEXT,
    );
    theme::text(&p, pos2(time.left() - 10.0, y + 1.0), Align2::RIGHT_CENTER, "On stage", 14.0, 400.0, theme::TEXT3);
    widgets::region(ui, rect, |ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            if widgets::button(ui, widgets::Look::Ghost, None, "End show", 40.0).on_hover_text("Esc").clicked() {
                app.set_page(Page::Home);
            }
            if big(ui, Icon::Panic, theme::PROBLEM, "Silence all notes", 40.0, false).clicked() {
                app.engine.panic();
            }
        });
    });
}

fn main(ui: &mut Ui, app: &mut App, song: &str) {
    let width = ui.available_width();
    let mut size = 132.0;
    let w = theme::galley_w(ui.painter(), song, size, 800.0, 72.0, f32::INFINITY).size().x;
    if w > width {
        size = (size * width / w).max(56.0);
    }
    ui.label(theme::tw(song, size, 800.0, 72.0));
    ui.add_space(18.0);
    readouts(ui, app, song);
    ui.add_space(18.0);
    song_map(ui, app, song);
    ui.add_space(18.0);
    keyboards(ui, app, song);
}

/// The beat, bar, tempo, meter and time, on one baseline.
fn readouts(ui: &mut Ui, app: &App, song: &str) {
    let sh = app.engine.shared();
    let beat = sh.beat();
    let tempo = songs::tempo_map(app);
    let (bar, b) = tempo.bar_beat(beat);
    let sig = sh.sig();
    let now = widgets::clock(tempo.seconds_at(beat));
    let total = songs::seconds(app, song).map(|t| format!(" of {}", widgets::clock(t))).unwrap_or_default();
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::hover());
    let p = ui.painter();
    let base = rect.top() + 40.0;
    let n = usize::from(sig[0].clamp(1, 16));
    let lit = playing(app).then(|| (b.floor() as usize).saturating_sub(1));
    for i in 0..n {
        let r = Rect::from_min_size(pos2(rect.left() + i as f32 * 30.0, base - 27.0), Vec2::splat(22.0));
        let on = if i == 0 { theme::ACCENT } else { theme::TEXT2 };
        p.rect_filled(r, 6.0, if lit == Some(i) { on } else { BEAT_OFF });
    }
    let big = |text: String| (text, 44.0, 700.0, theme::TEXT);
    let small = |text: &str, size: f32| (text.to_string(), size, 400.0, theme::TEXT3);
    let mut x = rect.left() + n as f32 * 30.0 + 28.0;
    for parts in [
        vec![small("Bar  ", 16.0), big(format!("{bar}.{}", b.floor() as i64))],
        vec![big(format!("{:.0}", sh.bpm())), small("  bpm", 16.0)],
        vec![big(format!("{}/{}", sig[0], sig[1]))],
        vec![big(now), small(&total, 18.0)],
    ] {
        x = theme::baseline(p, x, base, &parts) + 36.0;
    }
}

/// The song's scenes under a bar ruler, the one playing lit. Clicking either moves there:
/// at once when stopped, else at the next snap line.
fn song_map(ui: &mut Ui, app: &mut App, name: &str) {
    let Some(song) = app.project.songs.get(name) else { return };
    let len = song.len(None).max(1.0);
    let tempo = songs::tempo_map(app);
    let scenes = song.scene_blocks();
    let flags: Vec<f64> = flatten(song, None)
        .unwrap_or_default()
        .into_iter()
        .filter(|f| f.at > 0.0 && matches!(f.kind, BlockKind::Preset(_)))
        .map(|f| f.at)
        .collect();
    let sh = app.engine.shared();
    let beat = sh.beat().min(len);
    let jump = sh.jump();
    let (snap, locked) = (app.ui.snap, app.ui.locked);
    let mut parts = scenes.clone();
    if parts.is_empty() {
        parts.push((name.to_string(), 0.0, len));
    }
    let current = parts.iter().position(|s| s.1 <= beat && beat < s.1 + s.2);
    let unit = 4.0 / f64::from(tempo.sig_at(beat)[1]);
    let snap_word = match snap {
        Snap::Beat => "beat",
        Snap::Scene => "scene",
        _ => "bar",
    };

    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::hover());
    widgets::region(ui, row, |ui| {
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 28.0;
            if let Some(c) = current.and_then(|i| parts.get(i)) {
                ui.label(theme::t(&c.0, 30.0, 700.0));
            }
            if let Some((to, at)) = jump {
                let what = match scenes.iter().find(|s| (s.1 - to).abs() < 1e-6) {
                    Some(s) => format!("{} from bar {}", s.0, tempo.bar_beat(to + 1e-9).0),
                    None => widgets::sentence(&bar_at(&tempo, to)),
                };
                let beats = ((at - beat) / unit).ceil().max(1.0) as i64;
                let wait = if beats == 1 { "in 1 beat".to_string() } else { format!("in {beats} beats") };
                if waiting(ui, &format!("{what}, after this {snap_word}"), &wait) {
                    app.engine.cancel_jump();
                }
            } else {
                let next = parts.iter().find(|s| s.1 > beat);
                let until = next.map_or(len, |n| n.1);
                let bars = ((until - beat) / bar_len(tempo.sig_at(beat))).ceil().max(1.0) as i64;
                let when = if bars == 1 { "1 bar".to_string() } else { format!("{bars} bars") };
                let text = match next {
                    Some(n) => format!("{} next, in {when}", n.0),
                    None if beat >= len - 1e-6 => "End of the song".to_string(),
                    None => format!("Song ends in {when}"),
                };
                ui.label(theme::t(text, 20.0, 400.0).color(theme::TEXT2));
            }
        });
    });

    let width = ui.available_width();
    let sense = if locked { Sense::hover() } else { Sense::click() };
    let (ruler, ruler_resp) = ui.allocate_exact_size(vec2(width, 26.0), sense);
    let (lane, _) = ui.allocate_exact_size(vec2(width, 64.0), Sense::hover());
    let x = |b: f64| ruler.left() + (b / len) as f32 * ruler.width();
    let mut hover = None;
    let mut target = None;
    if !locked && let Some(pos) = ruler_resp.hover_pos() {
        let raw = f64::from(((pos.x - ruler.left()) / ruler.width()).clamp(0.0, 1.0)) * len;
        let t = snap.floor(raw, &tempo, &scenes);
        hover = Some(t);
        if ruler_resp.clicked() {
            target = Some(t);
        }
    }
    ruler_resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Slider, !locked, "Song position"));
    if !locked {
        ruler_resp.on_hover_cursor(CursorIcon::Crosshair);
    }
    ruler_marks(ui.painter(), ruler, len, &tempo, &x);
    // Patch changes, as flags.
    for at in &flags {
        let (p, fx, color) = (ui.painter(), x(*at), theme::INSTRUMENT.color);
        p.rect_filled(Rect::from_min_max(pos2(fx, ruler.bottom() - 12.0), pos2(fx + 2.0, ruler.bottom())), 0.0, color);
        p.rect_filled(Rect::from_min_size(pos2(fx, ruler.bottom() - 12.0), vec2(8.0, 7.0)), 2.0, color);
    }

    for (i, (label, at, l)) in parts.iter().enumerate() {
        let r = Rect::from_min_max(pos2(x(*at) + 2.0, lane.top()), pos2(x(at + l) - 2.0, lane.bottom()));
        if r.width() < 2.0 {
            continue;
        }
        let bar = tempo.bar_beat(at + 1e-9).0;
        let resp = ui.interact(r, ui.scope_id().with(("scene", i)), sense);
        let hot = resp.hovered() && !locked;
        if hot {
            hover = Some(*at);
        }
        if resp.clicked() {
            target = Some(*at);
        }
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, !locked, format!("{label} from bar {bar}")));
        if !locked {
            resp.on_hover_cursor(CursorIcon::PointingHand);
        }
        let (fill, edge, fg, sub) = if Some(i) == current {
            (theme::SCENE.fill, theme::SCENE.color, theme::TEXT, theme::TEXT2)
        } else if at + l <= beat {
            (PAST, PAST, PLAYED, theme::FAINT)
        } else {
            (UPCOMING, UPCOMING, theme::TEXT2, theme::TEXT3)
        };
        let fill = if hot { fill.lerp_to_gamma(Color32::WHITE, 0.07) } else { fill };
        let edge = if jump.is_some_and(|j| (j.0 - at).abs() < 1e-6) { theme::ACCENT } else { edge };
        let p = ui.painter();
        p.rect(r, 10.0, fill, Stroke::new(2.0, edge), StrokeKind::Inside);
        if Some(i) == current {
            let done = Rect::from_min_max(r.min, pos2(x(beat).clamp(r.left(), r.right()), r.bottom())).shrink(2.0);
            p.rect_filled(done, 8.0, theme::SCENE.color.gamma_multiply(0.28));
        }
        let left = r.left() + 12.0;
        theme::text_max(
            p,
            pos2(left, r.center().y - 8.0),
            Align2::LEFT_CENTER,
            label,
            15.0,
            650.0,
            fg,
            r.width() - 20.0,
        );
        let b = format!("Bar {bar}");
        theme::text_max(
            p,
            pos2(left, r.center().y + 12.0),
            Align2::LEFT_CENTER,
            &b,
            12.0,
            400.0,
            sub,
            r.width() - 20.0,
        );
    }

    let p = ui.painter();
    let (top, bottom) = (ruler.top(), lane.bottom());
    if let Some((to, _)) = jump {
        let jx = x(to);
        p.extend(Shape::dashed_line(&[pos2(jx, top), pos2(jx, bottom)], Stroke::new(2.0, theme::ACCENT), 5.0, 4.0));
    }
    let px = x(beat);
    p.rect_filled(Rect::from_min_max(pos2(px - 1.5, top), pos2(px + 1.5, bottom + 6.0)), 2.0, theme::ACCENT);
    if let Some(h) = hover {
        let hx = x(h);
        p.line_segment([pos2(hx, top), pos2(hx, bottom)], Stroke::new(1.0, theme::TEXT));
        let (bar, b) = tempo.bar_beat(h + 1e-9);
        let text = match (scenes.iter().find(|s| (s.1 - h).abs() < 1e-6), snap) {
            (Some(s), _) => format!("{} · bar {bar}", s.0),
            (None, Snap::Bar) => format!("Bar {bar}"),
            (None, Snap::Off) => format!("Bar {bar}.{} · {}", b.floor() as i64, widgets::clock(tempo.seconds_at(h))),
            _ => format!("Bar {bar}.{}", b.floor() as i64),
        };
        let g = theme::galley(p, &text, 11.0, 600.0, 300.0);
        let w = g.size().x + 16.0;
        let cx = hx.clamp(ruler.left() + w / 2.0, (ruler.right() - w / 2.0).max(ruler.left() + w / 2.0));
        let chip = Rect::from_center_size(pos2(cx, top + 9.0), vec2(w, 18.0));
        p.rect_filled(chip, 6.0, theme::HOVER);
        p.galley(chip.center() - g.size() / 2.0, g, theme::TEXT);
    }

    if let Some(t) = target {
        app.jump(t, snap);
    }
}

/// The jump waiting for its moment, with a Cancel button; `true` when cancelled.
fn waiting(ui: &mut Ui, what: &str, wait: &str) -> bool {
    let frame = Frame::new().inner_margin(Margin { left: 16, right: 4, top: 4, bottom: 4 }).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            ui.label(theme::t(what, 15.0, 600.0).color(theme::ACCENT_TEXT));
            ui.label(theme::t(wait, 15.0, 400.0).color(theme::TEXT2));
            widgets::button(ui, widgets::Look::Secondary, None, "Cancel", 28.0).clicked()
        })
        .inner
    });
    widgets::dashed(ui.painter(), frame.response.rect, 18.0, theme::ACCENT);
    frame.inner
}

/// Bar lines (numbered every few bars) and beat ticks.
fn ruler_marks(p: &egui::Painter, ruler: Rect, len: f64, tempo: &TempoMap, x: &impl Fn(f64) -> f32) {
    p.line_segment([ruler.left_bottom(), ruler.right_bottom()], Stroke::new(1.0, theme::LINE));
    let px_per_beat = ruler.width() / len as f32;
    let mut every = 4;
    while every < 1024 && every as f32 * 4.0 * px_per_beat < 32.0 {
        every *= 2;
    }
    let tick = |at: f64, h: f32, color: Color32| {
        let tx = x(at);
        p.line_segment([pos2(tx, ruler.bottom() - h), pos2(tx, ruler.bottom())], Stroke::new(1.0, color));
    };
    let mut start = 0.0;
    for _ in 0..10_000 {
        if start > len + 1e-9 {
            break;
        }
        let sig = tempo.sig_at(start + 1e-9);
        let unit = 4.0 / f64::from(sig[1]);
        let bar = tempo.bar_beat(start + 1e-9).0;
        if (bar - 1) % every == 0 {
            tick(start, 14.0, theme::TEXT3);
            if start < len - 1e-9 {
                let pos = pos2(x(start) + 4.0, ruler.top() + 1.0);
                theme::text(p, pos, Align2::LEFT_TOP, &bar.to_string(), 11.0, 500.0, theme::TEXT3);
            }
        } else if px_per_beat * 4.0 >= 4.0 {
            tick(start, 8.0, theme::DASH);
        }
        if unit as f32 * px_per_beat >= 6.0 {
            for k in 1..sig[0] {
                let b = start + f64::from(k) * unit;
                if b < len {
                    tick(b, 4.0, theme::LINE);
                }
            }
        }
        start += bar_len(sig);
    }
}

/// What each keyboard plays now, and when that changes.
fn keyboards(ui: &mut Ui, app: &App, name: &str) {
    let beat = app.engine.shared().beat();
    let tempo = songs::tempo_map(app);
    let flat = app.project.songs.get(name).and_then(|s| flatten(s, None).ok()).unwrap_or_default();
    let mut cards: Vec<(String, String, String)> = app
        .engine
        .live()
        .into_iter()
        .map(|(bus, key)| {
            let patch = key.strip_prefix("preset/").unwrap_or(&key).to_string();
            let next = flat
                .iter()
                .filter(|f| f.at > beat)
                .filter_map(|f| match &f.kind {
                    BlockKind::Preset(pb) if pb.input == bus && pb.name != patch => Some((f.at, pb.name.clone())),
                    _ => None,
                })
                .min_by(|a, b| a.0.total_cmp(&b.0));
            let later = match next {
                Some((at, n)) => format!("Switches to {n} at bar {}", tempo.bar_beat(at).0),
                None => "Stays on for the rest of the song".into(),
            };
            let bus = if bus == ALL_INPUTS { "Any keyboard".to_string() } else { bus };
            (bus, patch, later)
        })
        .collect();
    if cards.is_empty() {
        cards.push(("Keyboards".into(), "Nothing playing".into(), "Patches switch on as the song plays".into()));
    }
    let width = ui.available_width();
    let cols = (((width + 16.0) / 316.0).floor() as usize).clamp(1, cards.len().max(1));
    let w = (width - 16.0 * (cols - 1) as f32) / cols as f32;
    for row in cards.chunks(cols) {
        let (rect, _) = ui.allocate_exact_size(vec2(width, 132.0), Sense::hover());
        let p = ui.painter();
        for (i, (bus, patch, later)) in row.iter().enumerate() {
            let r = Rect::from_min_size(pos2(rect.left() + i as f32 * (w + 16.0), rect.top()), vec2(w, 132.0));
            p.rect(r, 16.0, BOX, Stroke::new(1.0, BOX_EDGE), StrokeKind::Inside);
            let left = r.left() + 22.0;
            icons::paint(
                p,
                Rect::from_min_size(pos2(left, r.top() + 18.0), Vec2::splat(20.0)),
                Icon::Keyboard,
                theme::TEXT2,
            );
            theme::text_max(
                p,
                pos2(left + 30.0, r.top() + 28.0),
                Align2::LEFT_CENTER,
                bus,
                15.0,
                400.0,
                theme::TEXT2,
                w - 74.0,
            );
            let g = theme::galley_w(p, patch, 36.0, 750.0, 85.0, w - 44.0);
            p.galley(pos2(left, r.top() + 46.0), g, theme::INSTRUMENT.text);
            theme::text_max(
                p,
                pos2(left, r.bottom() - 18.0),
                Align2::LEFT_BOTTOM,
                later,
                14.0,
                400.0,
                theme::TEXT3,
                w - 44.0,
            );
        }
        ui.add_space(8.0);
    }
}

fn setlist(ui: &mut Ui, app: &mut App, songs: &[String], index: Option<usize>) {
    let beat = app.engine.shared().beat();
    let tempo = songs::tempo_map(app);
    let left: f64 = songs
        .iter()
        .enumerate()
        .filter(|(i, _)| index.is_none_or(|c| *i >= c))
        .filter_map(|(i, s)| {
            songs::seconds(app, s).map(|d| if Some(i) == index { d - tempo.seconds_at(beat) } else { d })
        })
        .sum();
    ui.horizontal(|ui| {
        ui.add_space(10.0);
        ui.label(theme::t("Setlist", 16.0, 650.0));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_space(10.0);
            let mins = (left / 60.0).ceil().max(0.0) as i64;
            ui.label(theme::t(format!("{mins} min left"), 14.0, 400.0).color(theme::TEXT3));
        });
    });
    ui.add_space(10.0);
    let mut cue = None;
    egui::ScrollArea::vertical().show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        for (i, s) in songs.iter().enumerate() {
            let done = index.is_some_and(|c| i < c);
            let now = Some(i) == index;
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 60.0), Sense::click());
            let p = ui.painter();
            if now {
                p.rect_filled(r, 12.0, Color32::from_rgb(0x26, 0x26, 0x38));
            } else if resp.hovered() {
                p.rect_filled(r, 12.0, theme::NAV_HOVER);
            }
            let y = r.center().y;
            let num = if now {
                theme::ACCENT
            } else if done {
                PLAYED
            } else {
                theme::TEXT3
            };
            theme::text(p, pos2(r.left() + 14.0, y), Align2::LEFT_CENTER, &(i + 1).to_string(), 16.0, 650.0, num);
            let len = songs::seconds(app, s).map(widgets::clock).unwrap_or_default();
            let len_rect = theme::text(
                p,
                pos2(r.right() - 14.0, y),
                Align2::RIGHT_CENTER,
                &len,
                15.0,
                400.0,
                if done { PLAYED } else { theme::TEXT2 },
            );
            let mut right = len_rect.left() - 12.0;
            let mark = if done {
                Some((Icon::Check, PLAYED))
            } else {
                crate::song_problem(app, s).map(|_| (Icon::Alert, theme::PROBLEM))
            };
            if let Some((icon, color)) = mark {
                icons::paint(p, Rect::from_center_size(pos2(right - 9.0, y), Vec2::splat(18.0)), icon, color);
                right -= 30.0;
            }
            let weight = if now { 700.0 } else { 500.0 };
            let x = r.left() + 50.0;
            theme::text_max(
                p,
                pos2(x, y),
                Align2::LEFT_CENTER,
                s,
                20.0,
                weight,
                if done { PLAYED } else { theme::TEXT },
                right - x,
            );
            let what = if now { format!("Restart {s}") } else { format!("Cue {s}") };
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &what));
            if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                cue = Some(s.clone());
            }
        }
    });
    if let Some(s) = cue {
        app.cue(Some(&s), None);
    }
}

/// Off, Beat, Bar, Scene: where clicks on the song map land, and what a jump waits for.
fn snap_picker(ui: &mut Ui, app: &mut App) {
    let p = ui.painter().clone();
    let labels: Vec<_> = Snap::ALL.iter().map(|s| (*s, theme::galley(&p, s.label(), 15.0, 600.0, 99.0))).collect();
    let widths: Vec<f32> = labels.iter().map(|(_, g)| (g.size().x + 28.0).max(60.0)).collect();
    let total = widths.iter().sum::<f32>() + 2.0 * (widths.len() as f32 - 1.0) + 6.0;
    let (rect, _) = ui.allocate_exact_size(vec2(total, 48.0), Sense::hover());
    p.rect(rect, 10.0, theme::FIELD, Stroke::new(1.0, theme::LINE), StrokeKind::Inside);
    let mut x = rect.left() + 3.0;
    for (i, ((snap, g), w)) in labels.into_iter().zip(widths).enumerate() {
        let r = Rect::from_min_size(pos2(x, rect.top() + 3.0), vec2(w, rect.height() - 6.0));
        x += w + 2.0;
        let resp = ui.interact(r, ui.scope_id().with(("snap", i)), Sense::click());
        let on = app.ui.snap == snap;
        if on {
            p.rect_filled(r, 7.0, theme::HOVER);
        }
        let color = if on || resp.hovered() { theme::TEXT } else { theme::TEXT2 };
        p.galley(r.center() - g.size() / 2.0, g, color);
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, snap.label()));
        if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
            app.ui.snap = snap;
        }
    }
}

fn footer(ui: &mut Ui, app: &mut App, songs: &[String], index: Option<usize>) {
    let rect = ui.max_rect();
    widgets::region(ui, rect, |ui| {
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            if big(ui, Icon::Start, theme::TEXT, "Restart song", 64.0, false).clicked() {
                app.engine.seek(0.0);
            }
            let play = playing(app);
            let (r, resp) = ui.allocate_exact_size(Vec2::splat(84.0), Sense::click());
            let p = ui.painter();
            p.circle_filled(r.center(), 42.0, if resp.hovered() { theme::ACCENT_HOVER } else { theme::ACCENT });
            let icon = if play { Icon::Pause } else { Icon::Play };
            icons::paint(p, Rect::from_center_size(r.center(), Vec2::splat(34.0)), icon, theme::ON_ACCENT);
            let tip = if play { "Pause (Space)" } else { "Play (Space)" };
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
            if resp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tip).clicked() {
                toggle_play(app);
            }
            let has_next = index.map_or(!songs.is_empty(), |i| i + 1 < songs.len());
            ui.add_enabled_ui(has_next, |ui| {
                if big(ui, Icon::Next, theme::TEXT, "Next song", 64.0, true).clicked() {
                    app.step_song(1);
                }
            });
            ui.add_space(8.0);
            let (d, _) = ui.allocate_exact_size(vec2(1.0, 44.0), Sense::hover());
            ui.painter().rect_filled(d, 0.0, theme::EDGE);
            ui.add_space(8.0);
            let locked = app.ui.locked;
            if !locked {
                ui.label(theme::t("Snap to", 14.0, 400.0).color(theme::TEXT2));
                snap_picker(ui, app);
            }
            let (icon, color, text) =
                if locked { (Icon::Lock, theme::ACCENT, "Locked") } else { (Icon::Unlock, theme::TEXT2, "Lock") };
            if big(ui, icon, color, text, 48.0, false).clicked() {
                app.ui.locked = !locked;
                app.engine.cancel_jump();
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.with_layout(Layout::top_down(Align::Max), |ui| {
                    ui.add_space(26.0);
                    ui.spacing_mut().item_spacing.y = 2.0;
                    let line = |ui: &mut Ui, text: egui::RichText| ui.add(egui::Label::new(text).truncate());
                    match index.and_then(|i| songs.get(i + 1)) {
                        Some(next) => {
                            line(ui, theme::t("Up next", 14.0, 400.0).color(theme::TEXT3));
                            line(ui, theme::tw(next, 26.0, 750.0, 85.0));
                            let detail = app.project.songs.get(next).map(|s| {
                                let bpm = s.tempo_map(None).map_or(120.0, |t| t.bpm_at(0.0));
                                match songs::first_patch(s) {
                                    Some(p) => format!("{bpm:.0} bpm, starts with {p}"),
                                    None => format!("{bpm:.0} bpm"),
                                }
                            });
                            line(ui, theme::t(detail.unwrap_or_default(), 14.0, 400.0).color(theme::TEXT2));
                        }
                        None => {
                            line(ui, theme::t("Up next", 14.0, 400.0).color(theme::TEXT3));
                            line(ui, theme::tw("End of the show", 26.0, 750.0, 85.0));
                        }
                    }
                });
            });
        });
    });
}
