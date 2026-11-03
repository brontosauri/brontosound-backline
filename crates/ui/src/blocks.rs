//! The editor of the selected block: clips and the players that sound them, patch changes,
//! tempo, scenes.

use crate::chain::{self, End};
use crate::icons::{self, Icon};
use crate::songs::{self, stem, timeline_mut};
use crate::widgets::{self, Look};
use crate::{Drag, View, theme};
use backline_app::{App, Page};
use backline_engine::MidiClip;
use backline_model::{
    ALL_INPUTS, AudioBlock, Block, BlockKind, Curve, MASTER, MidiBlock, PresetBlock, TempoBlock, TempoPoint, bar_len,
    unique_name,
};
use egui::{
    Align, Align2, Color32, Frame, Layout, Margin, Mesh, Painter, Rect, Sense, Shape, Stroke, Ui, Vec2, pos2, vec2,
};

enum Act {
    Delete,
    AddPoint,
    Open(String),
    EditPatch(String),
    Replace(String),
}

pub(crate) fn editor(ui: &mut Ui, app: &mut App, v: &mut View, song: &str) {
    let height = ui.available_height().max(260.0);
    Frame::new().fill(theme::PANEL).stroke(Stroke::new(1.0, theme::EDGE)).corner_radius(14).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.set_min_height(height - 2.0);
        ui.spacing_mut().item_spacing.y = 0.0;
        let block = app.ui.block.and_then(|i| Some((i, timeline_mut(app, song)?.blocks.get(i)?.clone())));
        let Some((i, mut b)) = block else {
            ui.add_space((height / 2.0 - 40.0).max(20.0));
            ui.vertical_centered(|ui| {
                ui.label(theme::t("Select a block to edit it", 16.0, 650.0));
                ui.add_space(4.0);
                widgets::hint(ui, "Drag patches, clips and scenes from the browser onto the timeline.");
            });
            return;
        };
        let before = b.clone();
        let act = header(ui, app, song, &b);
        let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
        ui.painter().rect_filled(line, 0.0, theme::EDGE);
        let mut players = false;
        let body = (ui.max_rect().top() + height - 4.0 - ui.cursor().top()).max(60.0);
        egui::ScrollArea::vertical().id_salt("block_body").max_height(body).auto_shrink([false, true]).show(ui, |ui| {
            Frame::new().inner_margin(16).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 6.0;
                let len = app.project.songs.get(song).map_or(0.0, |s| s.block_len(&b));
                let at = b.at;
                match &mut b.kind {
                    BlockKind::Audio(ab) => players = audio(ui, app, v, ab, at, len),
                    BlockKind::Midi(mb) => players = midi(ui, app, mb),
                    BlockKind::Preset(pb) => patch_change(ui, app, pb),
                    BlockKind::Tempo(_) => tempo(ui, app, v, song, &mut b),
                    BlockKind::Scene(s) => scene(ui, app, song, s),
                }
            });
        });
        match act {
            Some(Act::Delete) => {
                if let Some(t) = timeline_mut(app, song) {
                    t.blocks.remove(i);
                }
                app.ui.block = None;
                app.commit("Delete block");
                return;
            }
            Some(Act::AddPoint) => {
                if let BlockKind::Tempo(t) = &mut b.kind {
                    let beat = app.engine.shared().beat();
                    let map = songs::tempo_map(app);
                    let at = ((beat - b.at).max(0.0) * 4.0).round() / 4.0;
                    if !t.points.iter().any(|p| (p.at - at).abs() < 0.01) {
                        let bpm = map.bpm_at(beat).round();
                        t.points.push(TempoPoint { at, bpm, sig: map.sig_at(beat), curve: Curve::Linear });
                        v.point = Some(t.points.len() - 1);
                    }
                }
            }
            Some(Act::Open(scene)) => app.cue(Some(song), Some(&scene)),
            Some(Act::EditPatch(name)) => {
                app.ui.preset = Some(name);
                app.ui.device = None;
                app.set_page(Page::Instruments);
            }
            Some(Act::Replace(file)) => match &mut b.kind {
                BlockKind::Audio(a) => a.file = file,
                BlockKind::Midi(m) => m.file = file,
                _ => {}
            },
            None => {}
        }
        if b != before || players {
            if let Some(slot) = timeline_mut(app, song).and_then(|t| t.blocks.get_mut(i)) {
                *slot = b;
            }
            app.commit("Edit block");
        }
    });
}

fn header(ui: &mut Ui, app: &mut App, song: &str, b: &Block) -> Option<Act> {
    let mut act = None;
    let sig = match &b.kind {
        BlockKind::Preset(p) => chain::patch_look(&app.project, &p.name).1,
        kind => theme::block(kind),
    };
    let tempo = songs::tempo_map(app);
    let len = app.project.songs.get(song).map_or(0.0, |s| s.block_len(b));
    let bar = |beat: f64| tempo.bar_beat(beat).0;
    let bars = format!("bars {} to {}", bar(b.at), bar((b.at + len - 0.001).max(b.at)));
    let inside = app.ui.scene.as_ref().map(|s| format!(" of {s}")).unwrap_or_default();
    let (icon, title, sub) = match &b.kind {
        BlockKind::Audio(a) => {
            (Icon::Audio, stem(&a.file), format!("Audio clip, {bars}{}", if a.looped { ", looped" } else { "" }))
        }
        BlockKind::Midi(m) => {
            (Icon::Midi, stem(&m.file), format!("MIDI clip, {bars}{}", if m.looped { ", looped" } else { "" }))
        }
        BlockKind::Preset(p) => {
            let icon = chain::patch_look(&app.project, &p.name).0;
            (icon, p.name.clone(), format!("Patch change at bar {}{inside}", bar(b.at)))
        }
        BlockKind::Tempo(t) => {
            let n = t.points.len();
            let points = if n == 1 { "1 point".to_string() } else { format!("{n} points") };
            (Icon::Tempo, "Tempo".into(), format!("Tempo change at bar {}{inside}, {points}", bar(b.at)))
        }
        BlockKind::Scene(s) => (Icon::Scene, s.clone(), format!("Scene, {bars}")),
    };
    Frame::new().inner_margin(Margin { left: 16, right: 14, top: 12, bottom: 12 }).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            widgets::tile(ui, icon, sig.tile, sig.color, 32.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.label(theme::t(&title, 16.0, 650.0));
                widgets::label(ui, &sub);
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                widgets::more(ui, "More block actions", |ui| {
                    if widgets::danger(ui, Icon::Trash, "Delete block").clicked() {
                        act = Some(Act::Delete);
                    }
                });
                match &b.kind {
                    BlockKind::Audio(_) | BlockKind::Midi(_) => {
                        let midi = matches!(b.kind, BlockKind::Midi(_));
                        let resp = widgets::button(ui, Look::Secondary, None, "Replace file", 32.0);
                        let clips: Vec<String> =
                            app.clips.iter().filter(|c| backline_app::is_midi(c) == midi).cloned().collect();
                        egui::Popup::menu(&resp).width(260.0).show(|ui| {
                            for c in &clips {
                                if widgets::item(ui, false, c).clicked() {
                                    act = Some(Act::Replace(c.clone()));
                                }
                            }
                            if clips.is_empty() {
                                widgets::hint(ui, "Put clips in the project folder.");
                            }
                        });
                    }
                    BlockKind::Preset(p) => {
                        if widgets::secondary(ui, None, "Edit patch").clicked() {
                            act = Some(Act::EditPatch(p.name.clone()));
                        }
                    }
                    BlockKind::Tempo(_) => {
                        if widgets::secondary(ui, Some(Icon::Plus), "Add point at playhead").clicked() {
                            act = Some(Act::AddPoint);
                        }
                    }
                    BlockKind::Scene(s) => {
                        if widgets::secondary(ui, None, "Open scene").clicked() {
                            act = Some(Act::Open(s.clone()));
                        }
                    }
                }
            });
        });
    });
    act
}

/// Two columns with a line between them; the left one takes `share` of the width. `add`
/// draws the left column (`true`), then the right one.
fn columns(ui: &mut Ui, share: f32, mut add: impl FnMut(&mut Ui, bool)) {
    let w = ui.available_width();
    let lw = ((w - 41.0) * share).floor();
    let r = ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 20.0;
        ui.vertical(|ui| {
            ui.set_width(lw);
            add(ui, true);
        });
        ui.add_space(1.0);
        ui.vertical(|ui| {
            ui.set_width(ui.available_width());
            add(ui, false);
        });
    });
    let x = r.response.rect.left() + lw + 20.0;
    let rect = r.response.rect;
    ui.painter().line_segment([pos2(x, rect.top()), pos2(x, rect.bottom())], Stroke::new(1.0, theme::EDGE));
}

/// "−2 dB".
fn db(x: f32) -> String {
    if x < -0.05 { format!("−{:.0} dB", -x) } else { format!("{x:.0} dB") }
}

fn field<R>(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 8.0;
        widgets::label(ui, label);
        add(ui)
    })
    .inner
}

fn audio(ui: &mut Ui, app: &mut App, v: &mut View, ab: &mut AudioBlock, at: f64, len: f64) -> bool {
    let mut players = false;
    columns(ui, 1.45 / 2.45, |ui, left| {
        if !left {
            players = audio_player(ui, app, &mut ab.player);
            return;
        }
        {
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 136.0), Sense::hover());
            let p = ui.painter();
            p.rect_filled(rect, 10.0, theme::FIELD);
            let tempo = songs::tempo_map(app);
            ruler(p, rect, len / bar_len(tempo.sig_at(at)));
            let wave_rect =
                Rect::from_min_max(pos2(rect.left(), rect.top() + 26.0), pos2(rect.right(), rect.bottom() - 6.0));
            let secs = clip_seconds(app, &ab.file);
            let span = len * 60.0 / tempo.bpm_at(at).max(1.0);
            match peaks(app, v, &ab.file) {
                Some(peaks) => {
                    wave(ui.painter(), wave_rect, peaks, secs, span, ab.looped, theme::AUDIO.color.gamma_multiply(0.85))
                }
                None => {
                    _ = theme::text(
                        ui.painter(),
                        wave_rect.center(),
                        Align2::CENTER_CENTER,
                        "The file can't be read",
                        13.0,
                        400.0,
                        theme::PROBLEM,
                    )
                }
            }
            ui.add_space(14.0);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 24.0;
                field(ui, "Volume", |ui| {
                    ui.horizontal(|ui| {
                        let mut t = (ab.gain_db + 60.0) / 72.0;
                        let r = widgets::slider(ui, &mut t, 180.0);
                        if r.changed() {
                            ab.gain_db = (t * 72.0 - 60.0).round();
                        }
                        if r.double_clicked() {
                            ab.gain_db = 0.0;
                        }
                        ui.label(theme::t(db(ab.gain_db), 13.0, 400.0));
                    });
                });
                field(ui, "Loop", |ui| widgets::switch(ui, &mut ab.looped, "Loop"));
            });
        }
    });
    players
}

/// Bar numbers along the top of a clip view.
fn ruler(p: &Painter, rect: Rect, bars: f64) {
    let n = bars.ceil().max(1.0) as usize;
    let bar_px = rect.width() / bars.max(0.25) as f32;
    let step = [1, 2, 4, 8, 16, 32].into_iter().find(|k| *k as f32 * bar_px >= 28.0).unwrap_or(64);
    for k in (0..n).step_by(step) {
        let x = rect.left() + (k as f64 / bars) as f32 * rect.width();
        p.line_segment([pos2(x, rect.top()), pos2(x, rect.top() + 22.0)], Stroke::new(1.0, theme::EDGE));
        theme::text(
            p,
            pos2(x + 6.0, rect.top() + 5.0),
            Align2::LEFT_TOP,
            &(k + 1).to_string(),
            11.0,
            400.0,
            theme::TEXT3,
        );
    }
}

/// Peaks of a clip's first channel, computed once.
pub(crate) fn peaks<'a>(app: &mut App, v: &'a mut View, file: &str) -> Option<&'a [(f32, f32)]> {
    if !v.peaks.contains_key(file)
        && let Ok(clip) = app.engine.audio_clip(&app.project.root.join(file))
    {
        const COLS: usize = 1024;
        let frames = clip.frames().max(1);
        let peaks = (0..COLS)
            .map(|c| {
                let (a, b) = (c * frames / COLS, ((c + 1) * frames / COLS).max(c * frames / COLS + 1));
                clip.channels
                    .first()
                    .and_then(|ch| ch.get(a..b.min(ch.len())))
                    .map_or((0.0, 0.0), |s| s.iter().fold((0.0f32, 0.0f32), |(lo, hi), x| (lo.min(*x), hi.max(*x))))
            })
            .collect();
        v.peaks.insert(file.to_string(), peaks);
    }
    v.peaks.get(file).map(Vec::as_slice)
}

pub(crate) fn clip_seconds(app: &mut App, file: &str) -> f64 {
    app.engine.audio_clip(&app.project.root.join(file)).map_or(0.0, |c| c.seconds())
}

/// A waveform: `span` seconds of a `secs`-long clip across `rect`, repeating when looped.
pub(crate) fn wave(p: &Painter, rect: Rect, peaks: &[(f32, f32)], secs: f64, span: f64, looped: bool, color: Color32) {
    let n = peaks.len();
    if n == 0 || secs <= 0.0 || rect.width() < 1.0 {
        return;
    }
    let cy = rect.center().y;
    let h = rect.height() / 2.0;
    let mut mesh = Mesh::default();
    for x in 0..rect.width() as usize {
        let mut t = x as f64 / f64::from(rect.width()) * span;
        if looped {
            t %= secs;
        } else if t >= secs {
            break;
        }
        let i = ((t / secs) * n as f64) as usize;
        let (lo, hi) = peaks.get(i.min(n - 1)).copied().unwrap_or_default();
        let cx = rect.left() + x as f32;
        let r = Rect::from_min_max(pos2(cx, cy - hi.max(0.01) * h), pos2(cx + 1.0, cy - lo.min(-0.01) * h));
        mesh.add_colored_rect(r, color);
    }
    p.add(Shape::mesh(mesh));
}

/// Notes of a MIDI clip across `rect` (`len` beats, repeating when looped).
pub(crate) fn notes(p: &Painter, rect: Rect, clip: &MidiClip, len: f64, looped: bool, color: Color32, _px: f32) {
    let beats = clip.beats.max(0.25);
    let (lo, hi) = clip
        .events
        .iter()
        .filter(|e| e.1[0] & 0xF0 == 0x90 && e.1[2] > 0)
        .fold((127u8, 0u8), |(lo, hi), e| (lo.min(e.1[1]), hi.max(e.1[1])));
    if lo > hi {
        return;
    }
    let span = f32::from(hi - lo) + 1.0;
    let h = (rect.height() / span).clamp(2.0, 6.0);
    let x = |b: f64| rect.left() + (b / len.max(0.25)) as f32 * rect.width();
    let mut start = 0.0;
    while start < len {
        for (on, off, n) in pairs(clip) {
            if start + on >= len {
                break;
            }
            let y = rect.bottom() - (f32::from(n - lo) + 1.0) / span * (rect.height() - h) - h / 2.0;
            let r = Rect::from_min_max(
                pos2(x(start + on), y),
                pos2(x((start + off).min(len)).max(x(start + on) + 2.0), y + h),
            );
            p.rect_filled(r.intersect(rect), 1.0, color);
        }
        if !looped {
            break;
        }
        start += beats;
        if start < len {
            let lx = x(start);
            p.line_segment(
                [pos2(lx, rect.top()), pos2(lx, rect.bottom())],
                Stroke::new(1.0, Color32::from_white_alpha(70)),
            );
        }
    }
}

/// Note on and off beats with their pitch.
fn pairs(clip: &MidiClip) -> Vec<(f64, f64, u8)> {
    let mut open: Vec<(u8, f64)> = Vec::new();
    let mut out = Vec::new();
    for (at, m) in &clip.events {
        match m[0] & 0xF0 {
            0x90 if m[2] > 0 => open.push((m[1], *at)),
            0x80 | 0x90 => {
                if let Some(k) = open.iter().position(|(n, _)| *n == m[1]) {
                    let (n, start) = open.swap_remove(k);
                    out.push((start, *at, n));
                }
            }
            _ => {}
        }
    }
    out
}

fn midi(ui: &mut Ui, app: &mut App, mb: &mut MidiBlock) -> bool {
    let mut players = false;
    columns(ui, 1.5 / 2.5, |ui, left| {
        if !left {
            players = midi_player(ui, app, &mut mb.player);
            return;
        }
        {
            let clip = app.engine.midi_clip(&app.project.root.join(&mb.file)).ok();
            match &clip {
                Some(c) => roll(ui, c),
                None => _ = widgets::hint(ui, "The file can't be read."),
            }
            ui.add_space(14.0);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 24.0;
                field(ui, "Transpose", |ui| {
                    let text = match mb.transpose {
                        0 => "0".to_string(),
                        t if t > 0 => format!("+{t}"),
                        t => format!("−{}", -i32::from(t)),
                    };
                    let d = widgets::stepper(ui, &text, 104.0);
                    mb.transpose = (i32::from(mb.transpose) + d).clamp(-48, 48) as i8;
                });
                field(ui, "Loop", |ui| {
                    ui.horizontal(|ui| {
                        widgets::switch(ui, &mut mb.looped, "Loop");
                        if let Some(c) = &clip {
                            let bars = (c.beats / 4.0).ceil().max(1.0);
                            let text = if bars == 1.0 { "1 bar".to_string() } else { format!("{bars:.0} bars") };
                            ui.label(theme::t(text, 13.0, 400.0).color(theme::TEXT2));
                        }
                    });
                });
            });
        }
    });
    players
}

/// General MIDI drum names.
fn drum(n: u8) -> Option<&'static str> {
    Some(match n {
        35 | 36 => "Kick",
        37 => "Side stick",
        38 | 40 => "Snare",
        39 => "Clap",
        42 => "Closed hat",
        44 => "Pedal hat",
        46 => "Open hat",
        41 | 43 | 45 => "Low tom",
        47 | 48 | 50 => "High tom",
        49 | 57 => "Crash",
        51 | 59 => "Ride",
        56 => "Cowbell",
        _ => return None,
    })
}

/// The clip's notes: a step grid for drums, a piano roll for the rest.
fn roll(ui: &mut Ui, clip: &MidiClip) {
    let pairs = pairs(clip);
    let mut pitches: Vec<u8> = pairs.iter().map(|p| p.2).collect();
    pitches.sort_unstable_by(|a, b| b.cmp(a));
    pitches.dedup();
    let drums = clip.events.iter().all(|e| e.1[0] & 0x0F == 9) && pitches.len() <= 10;
    let beats = clip.beats.max(1.0);
    if drums && !pitches.is_empty() {
        let step = if beats > 16.0 { 0.5 } else { 0.25 };
        let cells = ((beats / step).ceil() as usize).clamp(1, 64);
        let (rect, _) =
            ui.allocate_exact_size(vec2(ui.available_width(), 20.0 + pitches.len() as f32 * 26.0), Sense::hover());
        let p = ui.painter();
        let grid = Rect::from_min_max(pos2(rect.left() + 84.0, rect.top()), rect.max);
        let bars = (beats / 4.0).ceil().max(1.0) as usize;
        for k in 0..bars {
            let x = grid.left() + k as f32 / bars as f32 * grid.width();
            p.line_segment([pos2(x, rect.top()), pos2(x, rect.top() + 16.0)], Stroke::new(1.0, theme::RULER_MAJOR));
            theme::text(
                p,
                pos2(x + 5.0, rect.top() + 1.0),
                Align2::LEFT_TOP,
                &(k + 1).to_string(),
                11.0,
                600.0,
                theme::TEXT3,
            );
        }
        let cw = grid.width() / cells as f32;
        for (row, n) in pitches.iter().enumerate() {
            let y = rect.top() + 20.0 + row as f32 * 26.0;
            let name = drum(*n).map_or_else(|| widgets::note_name(*n), String::from);
            theme::text_max(
                p,
                pos2(rect.left(), y + 11.0),
                Align2::LEFT_CENTER,
                &name,
                12.5,
                400.0,
                theme::TEXT2,
                80.0,
            );
            for c in 0..cells {
                let (a, b) = (c as f64 * step, (c + 1) as f64 * step);
                let vel = clip
                    .events
                    .iter()
                    .find(|e| e.1[0] & 0xF0 == 0x90 && e.1[1] == *n && e.1[2] > 0 && e.0 >= a - 1e-6 && e.0 < b - 1e-6)
                    .map(|e| e.1[2]);
                let gap = if c % 4 == 0 && c > 0 { 3.0 } else { 1.0 };
                let r = Rect::from_min_size(pos2(grid.left() + c as f32 * cw + gap, y), vec2(cw - 1.0 - gap, 22.0));
                let fill = match vel {
                    Some(v) => theme::MIDI.color.gamma_multiply(0.45 + 0.55 * f32::from(v) / 127.0),
                    None => theme::CELL,
                };
                p.rect_filled(r, 3.0, fill);
            }
        }
    } else {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 150.0), Sense::hover());
        ui.painter().rect_filled(rect, 10.0, theme::FIELD);
        ruler(ui.painter(), rect, beats / 4.0);
        let body = Rect::from_min_max(
            pos2(rect.left() + 4.0, rect.top() + 28.0),
            pos2(rect.right() - 4.0, rect.bottom() - 8.0),
        );
        notes(ui.painter(), body, clip, beats, false, theme::MIDI.text, 0.0);
    }
}

/// The player row: pick one, or copy this one for this clip. Returns (picked, copy).
fn player_pick(ui: &mut Ui, id: &str, player: &mut String, names: &[String]) -> (bool, bool) {
    ui.horizontal(|ui| {
        let w = (ui.available_width() - 110.0).max(120.0);
        let picked = widgets::combo(ui, id, player, names, w);
        let copy = widgets::secondary(ui, None, "Save as new").on_hover_text("A copy of this player, for this clip");
        (picked, copy.clicked())
    })
    .inner
}

fn audio_player(ui: &mut Ui, app: &mut App, player: &mut String) -> bool {
    ui.spacing_mut().item_spacing.y = 12.0;
    title(ui, "Player", "Effects and output for this clip");
    let names: Vec<String> = app.project.audio_players.keys().cloned().collect();
    let (mut changed, copy) = player_pick(ui, "audio_player", player, &names);
    if copy {
        let new = unique_name(&format!("{player} copy"), |n| app.project.audio_players.contains_key(n));
        let copy = app.project.audio_players.get(player.as_str()).cloned().unwrap_or_default();
        app.project.audio_players.insert(new.clone(), copy);
        *player = new;
        changed = true;
    }
    let outputs: Vec<String> = app.settings.outputs.iter().map(|b| b.name.clone()).collect();
    let key = format!("audio/{player}");
    let Some(p) = app.project.audio_players.get_mut(player.as_str()) else { return changed };
    changed |= chain::small(ui, &key, &mut p.chain, "Drop an effect", false, End::Output(&mut p.output, &outputs));
    let users = app
        .project
        .songs
        .values()
        .flat_map(|s| std::iter::once(&s.main).chain(s.scenes.values()))
        .flat_map(|t| &t.blocks)
        .filter(|b| matches!(&b.kind, BlockKind::Audio(a) if a.player == *player))
        .count();
    if users > 1 {
        widgets::hint(ui, &format!("Changing {player} changes every clip that uses it."));
    }
    changed
}

fn midi_player(ui: &mut Ui, app: &mut App, player: &mut String) -> bool {
    ui.spacing_mut().item_spacing.y = 12.0;
    title(ui, "Player", "Which sound plays these notes");
    let names: Vec<String> = app.project.midi_players.keys().cloned().collect();
    let (mut changed, copy) = player_pick(ui, "midi_player", player, &names);
    if copy {
        let new = unique_name(&format!("{player} copy"), |n| app.project.midi_players.contains_key(n));
        let copy = app.project.midi_players.get(player.as_str()).cloned().unwrap_or_default();
        app.project.midi_players.insert(new.clone(), copy);
        *player = new;
        changed = true;
    }
    let presets: Vec<String> = app
        .project
        .presets
        .keys()
        .filter(|n| backline_engine::preset_flow(&app.project, n) == Some((true, false)))
        .cloned()
        .collect();
    let audio_outs: Vec<String> = app.settings.outputs.iter().map(|b| b.name.clone()).collect();
    let midi_outs: Vec<String> = app.settings.midi_outputs.iter().map(|b| b.name.clone()).collect();
    let key = format!("midi/{player}");
    let Some(p) = app.project.midi_players.get_mut(player.as_str()) else { return changed };
    let end = End::Instrument {
        instrument: &mut p.instrument,
        presets: &presets,
        output: &mut p.output,
        audio: &audio_outs,
        midi: &midi_outs,
    };
    changed |= chain::small(ui, &key, &mut p.chain, "Drop a MIDI effect", true, end);
    let note = if p.instrument.is_some() {
        "Remove the instrument to send the notes to a MIDI output instead."
    } else {
        "Pick a patch to play these notes here, or send them to a MIDI output."
    };
    widgets::hint(ui, note);
    changed
}

fn title(ui: &mut Ui, title: &str, sub: &str) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.label(theme::t(title, 14.0, 650.0));
        widgets::label(ui, sub);
    });
}

/// An arrow-headed cable `width` long, centered in a `height` tall space.
fn arrow(ui: &mut Ui, width: f32, height: f32, midi: bool) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let y = rect.center().y;
    let p = ui.painter();
    widgets::cable(p, pos2(rect.left(), y), pos2(rect.right() - 9.0, y), midi);
    let color = if midi { theme::MIDI.color } else { theme::AUDIO.color };
    let head = vec![pos2(rect.right() - 10.0, y - 6.0), pos2(rect.right(), y), pos2(rect.right() - 10.0, y + 6.0)];
    p.add(Shape::convex_polygon(head, color, Stroke::NONE));
}

/// What patch `name` takes and gives: `(midi_in, midi_out)`; MIDI to audio when it is empty.
fn flow(app: &App, name: &str) -> (bool, bool) {
    backline_engine::preset_flow(&app.project, name).unwrap_or((true, false))
}

/// Moves a patch change's input and output to buses of the kind its patch takes and gives.
/// Buses this computer doesn't know stay: the project may come from another one.
pub(crate) fn fit(app: &App, pb: &mut PresetBlock) {
    let (takes_midi, gives_midi) = flow(app, &pb.name);
    let s = &app.settings;
    if takes_midi && s.audio_input(&pb.input).is_some() {
        pb.input = ALL_INPUTS.into();
    }
    if !takes_midi
        && (pb.input == ALL_INPUTS || s.input(&pb.input).is_some())
        && let Some(b) = s.audio_inputs.first()
    {
        pb.input = b.name.clone();
    }
    if gives_midi
        && s.output(&pb.output).is_some()
        && let Some(b) = s.midi_outputs.first()
    {
        pb.output = b.name.clone();
    }
    if !gives_midi && s.midi_output(&pb.output).is_some() {
        pb.output = MASTER.into();
    }
}

/// A picker of `(value, label, detail)` options.
fn bus_pick(ui: &mut Ui, id: &str, value: &mut String, options: &[(String, String, String)], width: f32) {
    let current = options.iter().find(|o| o.0 == *value).map_or(value.clone(), |o| o.1.clone());
    let mut pick = None;
    widgets::select(ui, id, &current, width, |ui| {
        for (v, label, detail) in options {
            if widgets::item_detail(ui, v == value, label, detail).clicked() {
                pick = Some(v.clone());
            }
        }
    });
    if let Some(v) = pick {
        *value = v;
    }
}

fn patch_change(ui: &mut Ui, app: &mut App, pb: &mut PresetBlock) {
    let presets: Vec<String> = app.project.presets.keys().cloned().collect();
    let before = pb.name.clone();
    let (takes_midi, gives_midi) = flow(app, &pb.name);
    egui::ScrollArea::horizontal().id_salt("patch_change").show(ui, |ui| {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let cable = ((ui.available_width() - 236.0 - 300.0 - 196.0) / 2.0).max(32.0);
            ui.vertical(|ui| {
                ui.set_width(236.0);
                ui.add_space(22.0);
                ui.spacing_mut().item_spacing.y = 6.0;
                widgets::label(ui, "Plays from");
                let mut options = Vec::new();
                if takes_midi {
                    options.push((
                        ALL_INPUTS.to_string(),
                        "Any keyboard".to_string(),
                        "Every connected keyboard".to_string(),
                    ));
                    for b in &app.settings.inputs {
                        let ports: Vec<String> = b.sources.iter().map(|s| s.port.clone()).collect();
                        let detail = if ports.is_empty() {
                            "No keyboards in it yet".into()
                        } else {
                            format!("Group: {}", crate::list_names(&ports))
                        };
                        options.push((b.name.clone(), b.name.clone(), detail));
                    }
                } else {
                    for b in &app.settings.audio_inputs {
                        options.push((b.name.clone(), b.name.clone(), "Audio input".into()));
                    }
                }
                bus_pick(ui, "plays_from", &mut pb.input, &options, 236.0);
                if takes_midi {
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        widgets::label(ui, "Channel");
                        let mut opts: Vec<(Option<u8>, String)> = vec![(None, "Any".into())];
                        opts.extend((1..=16).map(|c| (Some(c), c.to_string())));
                        widgets::choose(ui, "channel", &mut pb.channel, &opts, 84.0);
                    });
                }
                widgets::hint(ui, "Other inputs keep the patch they have.");
            });
            arrow(ui, cable, 230.0, takes_midi);
            ui.vertical(|ui| {
                ui.set_width(300.0);
                patch_card(ui, app, pb, &presets);
            });
            arrow(ui, cable, 230.0, gives_midi);
            ui.vertical(|ui| {
                ui.set_width(196.0);
                ui.add_space(22.0);
                ui.spacing_mut().item_spacing.y = 6.0;
                widgets::label(ui, "Sends to");
                let options: Vec<(String, String, String)> = if gives_midi {
                    app.settings.midi_outputs.iter().map(|b| (b.name.clone(), b.name.clone(), b.port.clone())).collect()
                } else {
                    app.settings
                        .outputs
                        .iter()
                        .map(|b| (b.name.clone(), b.name.clone(), crate::home::channels(app, &b.name)))
                        .collect()
                };
                bus_pick(ui, "sends_to", &mut pb.output, &options, 196.0);
            });
        });
    });
    if pb.name != before {
        fit(app, pb);
    }
}

fn patch_card(ui: &mut Ui, app: &App, pb: &mut PresetBlock, presets: &[String]) {
    let (icon, sig) = chain::patch_look(&app.project, &pb.name);
    let frame = Frame::new()
        .fill(theme::CARD)
        .stroke(Stroke::new(1.5, sig.edge))
        .corner_radius(14)
        .inner_margin(Margin::symmetric(18, 16));
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 14.0;
        ui.horizontal(|ui| {
            widgets::tile(ui, icon, sig.tile, sig.color, 34.0);
            let resp = widgets::title_button(ui, &pb.name, 22.0);
            egui::Popup::menu(&resp).width(240.0).show(|ui| {
                for n in presets {
                    if widgets::item(ui, *n == pb.name, n).clicked() {
                        pb.name = n.clone();
                    }
                }
            });
        });
        match app.project.presets.get(&pb.name) {
            Some(p) => {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                    for (i, s) in p.chain.iter().enumerate() {
                        if i > 0 {
                            let (r, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
                            icons::paint(ui.painter(), r, Icon::Right, theme::FAINT);
                        }
                        let (name, sig) = chain::label(s);
                        widgets::chip(ui, &name, sig.tile, sig.text);
                    }
                    if p.chain.is_empty() {
                        widgets::hint(ui, "This patch is empty.");
                    }
                });
            }
            None => {
                _ = ui
                    .label(theme::t(format!("There is no patch called {}", pb.name), 13.0, 400.0).color(theme::PROBLEM))
            }
        }
        let r = widgets::drop_zone(ui, vec2(ui.available_width(), 40.0), "Drop another patch here to swap it");
        if let Some(d) = r.dnd_release_payload::<Drag>()
            && let Drag::Preset(name) = &*d
        {
            pb.name = name.clone();
        }
    });
}

fn scene(ui: &mut Ui, app: &App, song: &str, name: &mut String) {
    let Some(s) = app.project.songs.get(song) else { return };
    let scenes: Vec<String> = s.scenes.keys().cloned().collect();
    ui.horizontal(|ui| {
        widgets::label(ui, "Plays");
        widgets::combo(ui, "scene_pick", name, &scenes, 220.0);
    });
    ui.add_space(8.0);
    if let Some(t) = s.scenes.get(name.as_str()) {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 96.0), Sense::hover());
        let p = ui.painter();
        p.rect_filled(rect, 10.0, theme::SCENE.fill);
        let len = s.len(Some(name.as_str())).max(1.0);
        let inner = rect.shrink2(vec2(14.0, 14.0));
        songs::preview(p, inner, t, s, inner.width() / len as f32);
    }
    ui.add_space(8.0);
    widgets::hint(
        ui,
        "Edit the scene once and every place it is used follows. Double-click it on the timeline to open it.",
    );
}

fn tempo(ui: &mut Ui, app: &App, v: &mut View, song: &str, b: &mut Block) {
    let at = b.at;
    let BlockKind::Tempo(t) = &mut b.kind else { return };
    let Some(s) = app.project.songs.get(song) else { return };
    let scene = app.ui.scene.as_deref();
    let map = songs::tempo_map(app);
    let len = s.len(scene).max(at + t.len() + 8.0).max(4.0);
    let samples: Vec<f64> = (0..=200).map(|k| map.bpm_at(len * f64::from(k) / 200.0)).collect();
    let (min, max) = samples
        .iter()
        .chain(t.points.iter().map(|p| &p.bpm))
        .fold((f64::MAX, f64::MIN), |(lo, hi), b| (lo.min(*b), hi.max(*b)));
    let mid = (min + max) / 2.0;
    let half = ((max - min) / 2.0 + 6.0).max(10.0);
    let (lo, hi) = (mid - half, mid + half);
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 170.0), Sense::click_and_drag());
    let p = ui.painter();
    p.rect_filled(rect, 10.0, theme::FIELD);
    let plot = Rect::from_min_max(
        pos2(rect.left() + 44.0, rect.top() + 18.0),
        pos2(rect.right() - 20.0, rect.bottom() - 14.0),
    );
    let x = |beat: f64| plot.left() + (beat / len) as f32 * plot.width();
    let y = |bpm: f64| plot.bottom() - ((bpm - lo) / (hi - lo)) as f32 * plot.height();
    for k in [0.2, 0.5, 0.8] {
        let bpm = (lo + (hi - lo) * k).round();
        p.line_segment([pos2(plot.left(), y(bpm)), pos2(plot.right(), y(bpm))], Stroke::new(1.0, theme::GRID_BAR));
        theme::text(
            p,
            pos2(rect.left() + 10.0, y(bpm)),
            Align2::LEFT_CENTER,
            &format!("{bpm:.0}"),
            11.0,
            400.0,
            theme::TEXT3,
        );
    }
    let pts: Vec<egui::Pos2> =
        samples.iter().enumerate().map(|(k, bpm)| pos2(x(len * k as f64 / 200.0), y(*bpm))).collect();
    let mut mesh = Mesh::default();
    let fill = Color32::from_white_alpha(12);
    for w in pts.windows(2) {
        if let [a, b] = w {
            let base = mesh.vertices.len() as u32;
            for q in [*a, *b, pos2(b.x, plot.bottom()), pos2(a.x, plot.bottom())] {
                mesh.colored_vertex(q, fill);
            }
            mesh.add_triangle(base, base + 1, base + 2);
            mesh.add_triangle(base, base + 2, base + 3);
        }
    }
    p.add(Shape::mesh(mesh));
    p.add(Shape::line(pts, Stroke::new(2.0, theme::TEMPO.text)));
    let selected = v.point.filter(|k| *k < t.points.len()).unwrap_or(0);
    // Pick and drag points.
    if (resp.drag_started() || resp.clicked())
        && let Some(pos) = resp.interact_pointer_pos()
    {
        let near = t
            .points
            .iter()
            .enumerate()
            .map(|(k, pt)| (k, pos2(x(at + pt.at), y(pt.bpm)).distance(pos)))
            .filter(|(_, d)| *d < 16.0)
            .min_by(|a, b| a.1.total_cmp(&b.1));
        v.point = near.map(|n| n.0).or(v.point);
    }
    if resp.dragged()
        && let Some(pos) = resp.interact_pointer_pos()
        && let Some(pt) = v.point.and_then(|k| t.points.get_mut(k))
    {
        let beat = (f64::from((pos.x - plot.left()) / plot.width()) * len - at).max(0.0);
        pt.at = beat.round();
        pt.bpm = (lo + f64::from((plot.bottom() - pos.y) / plot.height()) * (hi - lo)).round().clamp(20.0, 400.0);
    }
    for (k, pt) in t.points.iter().enumerate() {
        let c = pos2(x(at + pt.at), y(pt.bpm));
        if k == selected {
            p.circle_filled(c, 11.0, theme::ACCENT);
            p.circle_filled(c, 8.0, theme::FIELD);
            p.circle_filled(c, 6.0, theme::ACCENT);
            label(p, c, &format!("{:.0} bpm", pt.bpm), theme::ACCENT_FILL, theme::ACCENT_TEXT);
        } else {
            p.circle(c, 6.0, theme::FIELD, Stroke::new(2.0, theme::TEMPO.text));
            if k == 0 {
                label(p, c, &format!("{:.0} bpm, {}/{}", pt.bpm, pt.sig[0], pt.sig[1]), theme::CARD, theme::TEXT);
            }
        }
    }
    // The song's scenes under the curve, and bar numbers.
    ui.add_space(8.0);
    let (strip, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
    let strip = Rect::from_min_max(pos2(plot.left(), strip.top()), pos2(plot.right(), strip.bottom()));
    if scene.is_none() {
        for blk in &s.main.blocks {
            if let BlockKind::Scene(name) = &blk.kind {
                let r = Rect::from_min_max(
                    pos2(x(blk.at) + 1.5, strip.top()),
                    pos2(x(blk.at + s.block_len(blk)) - 1.5, strip.bottom()),
                );
                ui.painter().rect_filled(r, 4.0, theme::SCENE.tile);
                let pos = pos2(r.left() + 6.0, r.center().y);
                theme::text_max(
                    ui.painter(),
                    pos,
                    Align2::LEFT_CENTER,
                    name,
                    11.0,
                    400.0,
                    theme::TEXT2,
                    r.width() - 8.0,
                );
            }
        }
    }
    let (ticks, _) = ui.allocate_exact_size(vec2(ui.available_width(), 16.0), Sense::hover());
    for k in 0..8 {
        let beat = len * f64::from(k) / 8.0;
        let pos = pos2(x(beat), ticks.center().y);
        theme::text(
            ui.painter(),
            pos,
            Align2::CENTER_CENTER,
            &map.bar_beat(beat).0.to_string(),
            11.0,
            400.0,
            theme::TEXT3,
        );
    }
    ui.add_space(14.0);
    let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(line, 0.0, theme::EDGE);
    ui.add_space(14.0);
    point_editor(ui, v, &map, at, t);
}

/// A small tag beside a point.
fn label(p: &Painter, c: egui::Pos2, text: &str, bg: Color32, fg: Color32) {
    let g = theme::galley(p, text, 12.0, 650.0, 200.0);
    let r = Rect::from_min_size(pos2(c.x + 12.0, c.y - 30.0), g.size() + vec2(14.0, 4.0));
    p.rect_filled(r, 5.0, bg);
    p.galley(r.min + vec2(7.0, 2.0), g, fg);
}

fn point_editor(ui: &mut Ui, v: &mut View, map: &backline_model::TempoMap, at: f64, t: &mut TempoBlock) {
    let n = t.points.len();
    let k = v.point.filter(|k| *k < n).unwrap_or(0);
    let mut remove = false;
    let Some(pt) = t.points.get_mut(k) else { return };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 18.0;
        ui.add_sized(
            [70.0, 32.0],
            egui::Label::new(theme::t(format!("Point {}", k + 1), 13.0, 650.0).color(theme::ACCENT_TEXT)),
        );
        field(ui, "At bar", |ui| {
            let (bar, beat) = map.bar_beat(at + pt.at);
            let text = if (beat - 1.0).abs() < 0.01 { bar.to_string() } else { format!("{bar}.{}", beat.floor()) };
            let d = widgets::stepper(ui, &text, 96.0);
            pt.at = (pt.at + f64::from(d) * bar_len(pt.sig)).max(0.0);
        });
        field(ui, "Tempo", |ui| {
            let d = widgets::stepper(ui, &format!("{:.0} bpm", pt.bpm), 124.0);
            pt.bpm = (pt.bpm + f64::from(d)).clamp(20.0, 400.0);
        });
        field(ui, "Time signature", |ui| {
            let mut sigs: Vec<([u8; 2], String)> = [[2, 4], [3, 4], [4, 4], [5, 4], [6, 8], [7, 8], [9, 8], [12, 8]]
                .iter()
                .map(|s| (*s, format!("{}/{}", s[0], s[1])))
                .collect();
            if !sigs.iter().any(|s| s.0 == pt.sig) {
                sigs.insert(0, (pt.sig, format!("{}/{}", pt.sig[0], pt.sig[1])));
            }
            widgets::choose(ui, "sig", &mut pt.sig, &sigs, 90.0);
        });
        if k + 1 < n {
            field(ui, "How it gets to the next point", |ui| {
                let options = [
                    (Curve::Linear, "Even"),
                    (Curve::S, "Smooth"),
                    (Curve::Exponential, "Late"),
                    (Curve::Logarithmic, "Early"),
                ];
                widgets::segmented(ui, &mut pt.curve, &options, 280.0);
            });
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if n > 1 && widgets::icon_button(ui, Icon::Trash, "Delete this point").clicked() {
                remove = true;
            }
        });
    });
    if remove {
        t.points.remove(k);
        v.point = None;
    }
}
