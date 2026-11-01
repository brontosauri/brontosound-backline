//! Songs: the timeline of blocks (preset, audio, MIDI, tempo, scene), scenes, and the block
//! editor.

use crate::instruments::{combo, rename};
use crate::{Drag, View, browser, chain, name_entry, theme, widgets};
use backline_app::App;
use backline_model::{
    AudioBlock, AudioPlayer, Block, BlockKind, Curve, MidiBlock, MidiPlayer, PresetBlock, Song, TempoBlock, TempoMap,
    TempoPoint, Timeline, bar_len, unique_name,
};
use egui::{Align2, FontId, Key, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};

const RULER: f32 = 24.0;
const ROW: f32 = 46.0;

/// A block being moved or resized.
pub(crate) struct BlockDrag {
    index: usize,
    at: f64,
    row: u32,
    len: f64,
    resize: bool,
    delta: egui::Vec2,
}

/// Tempo map of what the transport plays.
pub(crate) fn tempo_map(app: &App) -> TempoMap {
    app.ui
        .song
        .as_ref()
        .and_then(|s| app.project.songs.get(s))
        .and_then(|s| s.tempo_map(app.ui.scene.as_deref()).ok())
        .unwrap_or_default()
}

pub fn show(ui: &mut Ui, app: &mut App, v: &mut View) {
    browser::show(ui, app, v, true);
    browser::import_pending(ui, app);
    header(ui, app, v);
    let Some(song) = app.ui.song.clone().filter(|s| app.project.songs.contains_key(s)) else {
        widgets::hint(ui, "Create a song to start.");
        return;
    };
    if app.ui.scene.as_ref().is_some_and(|s| !app.project.songs.get(&song).is_some_and(|x| x.scenes.contains_key(s))) {
        app.ui.scene = None;
    }
    toolbar(ui, app, v, &song);
    timeline(ui, app, v, &song);
    status(ui, app, &song);
    ui.separator();
    egui::ScrollArea::vertical().id_salt("block_editor").show(ui, |ui| editor(ui, app, v, &song));
}

fn header(ui: &mut Ui, app: &mut App, v: &mut View) {
    ui.horizontal(|ui| {
        let names: Vec<String> = app.project.songs.keys().cloned().collect();
        let current = app.ui.song.clone().unwrap_or_default();
        egui::ComboBox::from_id_salt("song").width(200.0).selected_text(RichText::new(&current).strong()).show_ui(
            ui,
            |ui| {
                for n in names {
                    if ui.selectable_label(n == current, &n).clicked() {
                        app.cue(Some(&n), None);
                    }
                }
            },
        );
        if let Some(name) = name_entry(ui, &mut v.new_name, "➕ New song", |n| app.project.songs.contains_key(n)) {
            app.project.songs.insert(name.clone(), Song { main: default_song(), ..Default::default() });
            app.commit("New song");
            app.cue(Some(&name), None);
        }
        if !current.is_empty() && ui.button("Delete song").clicked() {
            app.project.songs.remove(&current);
            app.commit("Delete song");
            let next = app.project.songs.keys().next().cloned();
            app.cue(next.as_deref(), None);
        }
    });
    let Some(song) = app.ui.song.clone() else { return };
    ui.horizontal(|ui| {
        if let Some(new) = rename(ui, "song", &song) {
            app.message = app.rename_song(&song, &new).err();
        }
        ui.label(RichText::new("›").color(theme::MUTED));
        if ui.selectable_label(app.ui.scene.is_none(), "Main scene").clicked() {
            app.cue(Some(&song), None);
        }
        let scenes: Vec<String> =
            app.project.songs.get(&song).map(|s| s.scenes.keys().cloned().collect()).unwrap_or_default();
        for s in scenes {
            if ui
                .selectable_label(app.ui.scene.as_ref() == Some(&s), RichText::new(&s).color(theme::INSTRUMENT))
                .clicked()
            {
                app.cue(Some(&song), Some(&s));
            }
        }
        let id = egui::Id::unique("new_scene");
        let mut buf = ui.ctx().data_mut(|d| d.get_temp::<String>(id)).unwrap_or_default();
        let taken = |n: &str| app.project.songs.get(&song).is_some_and(|s| s.scenes.contains_key(n));
        if let Some(name) = name_entry(ui, &mut buf, "➕ Scene", taken) {
            if let Some(s) = app.project.songs.get_mut(&song) {
                s.scenes.insert(name.clone(), Timeline::default());
            }
            app.commit("New scene");
            app.cue(Some(&song), Some(&name));
        }
        ui.ctx().data_mut(|d| d.insert_temp(id, buf));
        if let Some(scene) = app.ui.scene.clone()
            && ui.button("Delete scene").clicked()
        {
            if let Some(s) = app.project.songs.get_mut(&song) {
                s.scenes.remove(&scene);
                for t in std::iter::once(&mut s.main).chain(s.scenes.values_mut()) {
                    t.blocks.retain(|b| b.kind != BlockKind::Scene(scene.clone()));
                }
            }
            app.commit("Delete scene");
            app.cue(Some(&song), None);
        }
    });
}

fn default_song() -> Timeline {
    Timeline {
        blocks: vec![Block { row: 0, at: 0.0, len: 0.0, kind: BlockKind::Tempo(TempoBlock::default()) }],
        ..Default::default()
    }
}

fn timeline_mut<'a>(app: &'a mut App, song: &str) -> Option<&'a mut Timeline> {
    let scene = app.ui.scene.clone();
    app.project.songs.get_mut(song)?.timeline_mut(scene.as_deref())
}

fn toolbar(ui: &mut Ui, app: &mut App, v: &mut View, song: &str) {
    ui.horizontal(|ui| {
        let at = app.engine.shared().beat();
        let presets: Vec<String> = app.project.presets.keys().cloned().collect();
        let scenes: Vec<String> =
            app.project.songs.get(song).map(|s| s.scenes.keys().cloned().collect()).unwrap_or_default();
        let mut add = None;
        ui.label("Add at playhead:");
        if ui.button("Tempo").clicked() {
            add = Some(BlockKind::Tempo(TempoBlock::default()));
        }
        ui.menu_button("Preset", |ui| {
            for p in &presets {
                if ui.button(p).clicked() {
                    add = Some(BlockKind::Preset(PresetBlock { name: p.clone(), ..Default::default() }));
                }
            }
        });
        ui.menu_button("Scene", |ui| {
            for s in &scenes {
                if ui.button(s).clicked() {
                    add = Some(BlockKind::Scene(s.clone()));
                }
            }
        });
        if let Some(kind) = add {
            insert(app, song, at, 0, kind, 0.0);
        }
        ui.separator();
        ui.label("Zoom");
        ui.add(egui::Slider::new(&mut v.zoom, 6.0..=120.0).show_value(false));
        ui.label("Snap");
        let snaps = [("Bar", -1.0), ("Beat", 1.0), ("1/2", 0.5), ("1/4", 0.25), ("Off", 0.0)];
        let label = snaps.iter().find(|s| s.1 == v.snap).map_or("Beat", |s| s.0);
        egui::ComboBox::from_id_salt("snap").width(60.0).selected_text(label).show_ui(ui, |ui| {
            for (name, s) in snaps {
                ui.selectable_value(&mut v.snap, s, name);
            }
        });
        if ui.button("➕ Row").clicked()
            && let Some(t) = timeline_mut(app, song)
        {
            t.rows += 1;
            app.commit("Add row");
        }
    });
}

/// Adds a block, checking scene cycles.
fn insert(app: &mut App, song: &str, at: f64, row: u32, kind: BlockKind, len: f64) {
    if let (BlockKind::Scene(name), Some(s)) = (&kind, app.project.songs.get(song)) {
        let inside = app.ui.scene.as_deref();
        if inside == Some(name.as_str()) || inside.is_some_and(|cur| s.uses_scene(Some(name), cur)) {
            app.message = Some(format!("Scene `{name}` cannot contain itself"));
            return;
        }
    }
    let Some(t) = timeline_mut(app, song) else { return };
    t.rows = t.rows.max(row + 1);
    t.blocks.push(Block { row, at: at.max(0.0), len, kind });
    let i = t.blocks.len() - 1;
    app.ui.block = Some(i);
    app.commit("Add block");
}

fn snap(grid: f64, tempo: &TempoMap, beat: f64) -> f64 {
    let grid = if grid < 0.0 { bar_len(tempo.sig_at(beat)) } else { grid };
    if grid <= 0.0 { beat.max(0.0) } else { ((beat / grid).round() * grid).max(0.0) }
}

fn label(b: &Block) -> String {
    let stem =
        |f: &str| std::path::Path::new(f).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    match &b.kind {
        BlockKind::Preset(p) => p.name.clone(),
        BlockKind::Audio(a) => format!("🔊 {}", stem(&a.file)),
        BlockKind::Midi(m) => format!("🎼 {}", stem(&m.file)),
        BlockKind::Tempo(t) => {
            let (first, last) = (t.points.first(), t.points.last());
            match (first, last) {
                (Some(a), Some(b)) if t.points.len() > 1 => format!("{:.0}➡{:.0} bpm", a.bpm, b.bpm),
                (Some(a), _) => format!("{:.0} bpm {}/{}", a.bpm, a.sig[0], a.sig[1]),
                _ => "Tempo".into(),
            }
        }
        BlockKind::Scene(s) => format!("🔳 {s}"),
    }
}

fn timeline(ui: &mut Ui, app: &mut App, v: &mut View, song_name: &str) {
    let Some(song) = app.project.songs.get(song_name).cloned() else { return };
    let scene = app.ui.scene.clone();
    let Some(tl) = song.timeline(scene.as_deref()).cloned() else { return };
    let tempo = tempo_map(app);
    let px = v.zoom;
    let beats = (song.len(scene.as_deref()) + 32.0).max(64.0);
    let rows = tl.rows.max(tl.blocks.iter().map(|b| b.row + 1).max().unwrap_or(1)).max(1);
    let playhead = app.engine.shared().beat();
    let grid = v.snap;
    let mut action: Option<(usize, Block)> = None;
    let mut seek = None;
    let mut dropped = None;
    let mut enter = None;
    egui::ScrollArea::horizontal().id_salt("timeline").show(ui, |ui| {
        let size = vec2(beats as f32 * px, RULER + rows as f32 * ROW);
        let (rect, bg) = ui.allocate_exact_size(size, Sense::click());
        let p = ui.painter().clone();
        p.rect_filled(rect, 4.0, theme::BG);
        for r in 0..rows {
            let y = rect.top() + RULER + r as f32 * ROW;
            let fill = if r % 2 == 0 { theme::PANEL } else { theme::BG };
            p.rect_filled(Rect::from_min_size(pos2(rect.left(), y), vec2(rect.width(), ROW)), 0.0, fill);
        }
        let mut beat = 0.0;
        while beat < beats {
            let x = rect.left() + beat as f32 * px;
            let (bar, b) = tempo.bar_beat(beat);
            if (b - 1.0).abs() < 1e-6 {
                p.line_segment([pos2(x, rect.top()), pos2(x, rect.bottom())], Stroke::new(1.0, theme::LINE));
                if px * bar_len(tempo.sig_at(beat)) as f32 > 24.0 {
                    p.text(
                        pos2(x + 3.0, rect.top() + 4.0),
                        Align2::LEFT_TOP,
                        bar.to_string(),
                        FontId::proportional(11.0),
                        theme::MUTED,
                    );
                }
            } else if px > 14.0 {
                p.line_segment(
                    [pos2(x, rect.top() + RULER), pos2(x, rect.bottom())],
                    Stroke::new(0.5, theme::LINE.gamma_multiply(0.5)),
                );
            }
            beat += 1.0;
        }
        let ruler = Rect::from_min_size(rect.min, vec2(rect.width(), RULER));
        let ruler_resp = ui.interact(ruler, ui.scope_id().with("ruler"), Sense::click());
        if ruler_resp.clicked()
            && let Some(pos) = ruler_resp.interact_pointer_pos()
        {
            seek = Some(((pos.x - rect.left()) / px).max(0.0) as f64);
        }
        for (i, b) in tl.blocks.iter().enumerate() {
            let len = song.block_len(b);
            let x = rect.left() + b.at as f32 * px;
            let w = if len > 0.0 { len as f32 * px } else { 16.0 };
            let r = Rect::from_min_size(
                pos2(x, rect.top() + RULER + b.row as f32 * ROW + 3.0),
                vec2(w.max(16.0), ROW - 6.0),
            );
            let color = theme::block(&b.kind);
            let selected = app.ui.block == Some(i);
            p.rect_filled(r, 4.0, color.gamma_multiply(if selected { 0.55 } else { 0.3 }));
            p.rect_stroke(r, 4.0, Stroke::new(if selected { 2.0 } else { 1.0 }, color), egui::StrokeKind::Inside);
            // Instant blocks are narrow: their label runs to the right.
            let clip = if len > 0.0 { r.intersect(rect) } else { rect };
            p.with_clip_rect(clip).text(
                r.left_center() + vec2(5.0, 0.0),
                Align2::LEFT_CENTER,
                label(b),
                FontId::proportional(12.0),
                theme::TEXT,
            );
            let resp = ui.interact(r, ui.scope_id().with(("block", i)), Sense::click_and_drag());
            let resizable = matches!(b.kind, BlockKind::Audio(_) | BlockKind::Midi(_));
            if resp.hovered() && resizable && resp.hover_pos().is_some_and(|h| h.x > r.right() - 8.0) {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            }
            if resp.clicked() {
                app.ui.block = Some(i);
            }
            if resp.double_clicked()
                && let BlockKind::Scene(s) = &b.kind
            {
                enter = Some(s.clone());
            }
            if resp.drag_started() {
                let resize = resizable && resp.interact_pointer_pos().is_some_and(|h| h.x > r.right() - 8.0);
                v.drag =
                    Some(BlockDrag { index: i, at: b.at, row: b.row, len: b.len, resize, delta: egui::Vec2::ZERO });
                app.ui.block = Some(i);
            }
            if resp.dragged()
                && let Some(d) = v.drag.as_mut().filter(|d| d.index == i)
            {
                d.delta += resp.drag_delta();
                let mut nb = b.clone();
                if d.resize {
                    nb.len = (snap(grid, &tempo, d.at + d.len + f64::from(d.delta.x / px)) - d.at).max(0.25);
                } else {
                    nb.at = snap(grid, &tempo, d.at + f64::from(d.delta.x / px));
                    nb.row = (i64::from(d.row) + (d.delta.y / ROW).round() as i64).clamp(0, 63) as u32;
                }
                if nb != *b {
                    action = Some((i, nb));
                }
            }
            if resp.drag_stopped() {
                v.drag = None;
            }
        }
        if let Some(pos) = bg.interact_pointer_pos().filter(|_| bg.clicked()) {
            app.ui.block = None;
            if pos.y < rect.top() + RULER {
                seek = Some(((pos.x - rect.left()) / px) as f64);
            }
        }
        if let Some(drag) = bg.dnd_release_payload::<Drag>()
            && let Some(pos) = ui.ctx().pointer_interact_pos()
        {
            let beat = snap(grid, &tempo, f64::from((pos.x - rect.left()) / px));
            let row = ((pos.y - rect.top() - RULER) / ROW).floor().clamp(0.0, 63.0) as u32;
            dropped = Some(((*drag).clone(), beat, row));
        }
        let x = rect.left() + playhead as f32 * px;
        p.line_segment([pos2(x, rect.top()), pos2(x, rect.bottom())], Stroke::new(2.0, theme::ACCENT));
    });
    if let Some((i, nb)) = action
        && let Some(t) = timeline_mut(app, song_name)
        && let Some(b) = t.blocks.get_mut(i)
    {
        *b = nb;
        app.commit("Move block");
    }
    if let Some(beat) = seek {
        app.engine.seek(beat);
    }
    if let Some(s) = enter {
        app.cue(Some(song_name), Some(&s));
    }
    if let Some((drag, beat, row)) = dropped {
        drop(app, song_name, drag, beat, row, &tempo);
    }
    let delete = ui.input(|i| i.key_pressed(Key::Delete) || i.key_pressed(Key::Backspace))
        && !ui.ctx().egui_wants_keyboard_input();
    if delete
        && let Some(i) = app.ui.block.take()
        && let Some(t) = timeline_mut(app, song_name)
        && i < t.blocks.len()
    {
        t.blocks.remove(i);
        app.commit("Delete block");
    }
}

/// A browser item dropped on the timeline.
fn drop(app: &mut App, song: &str, drag: Drag, beat: f64, row: u32, tempo: &TempoMap) {
    let kind = match drag {
        Drag::Preset(name) => (BlockKind::Preset(PresetBlock { name, ..Default::default() }), 0.0),
        Drag::Scene(name) => (BlockKind::Scene(name), 0.0),
        Drag::Device(_) => return,
        Drag::Clip(path) => {
            let rel = match import_clip(app, &path) {
                Ok(r) => r,
                Err(e) => {
                    app.message = Some(e);
                    return;
                }
            };
            let full = app.project.root.join(&rel);
            if backline_app::is_midi(&rel) {
                let beats = app.engine.midi_clip(&full).map_or(4.0, |c| c.beats);
                let bar = bar_len(tempo.sig_at(beat));
                let player = app
                    .project
                    .midi_players
                    .iter()
                    .find(|(_, m)| m.instrument.is_some())
                    .map_or_else(|| backline_model::DEFAULT.to_string(), |(n, _)| n.clone());
                (
                    BlockKind::Midi(MidiBlock { file: rel, player, ..Default::default() }),
                    ((beats / bar).ceil().max(1.0)) * bar,
                )
            } else {
                let secs = app.engine.audio_clip(&full).map_or(4.0, |c| c.seconds());
                (BlockKind::Audio(AudioBlock { file: rel, ..Default::default() }), secs * tempo.bpm_at(beat) / 60.0)
            }
        }
    };
    insert(app, song, beat, row, kind.0, kind.1);
}

/// A clip path inside the project; files from elsewhere are copied into `clips/`.
fn import_clip(app: &App, path: &str) -> Result<String, String> {
    let p = std::path::Path::new(path);
    if !p.is_absolute() {
        return Ok(path.to_string());
    }
    if let Ok(rel) = p.strip_prefix(&app.project.root) {
        return Ok(rel.to_string_lossy().replace('\\', "/"));
    }
    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).ok_or("not a file")?;
    let dir = app.project.root.join("clips");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let target = unique_name(&name, |n| dir.join(n).exists());
    std::fs::copy(p, dir.join(&target)).map_err(|e| e.to_string())?;
    Ok(format!("clips/{target}"))
}

fn status(ui: &mut Ui, app: &App, song: &str) {
    let sh = app.engine.shared();
    let tempo = tempo_map(app);
    let beat = sh.beat();
    let (bar, b) = tempo.bar_beat(beat);
    let secs = tempo.seconds_at(beat);
    let len = app.project.songs.get(song).map_or(0.0, |s| s.len(app.ui.scene.as_deref()));
    let total = tempo.seconds_at(len);
    widgets::hint(
        ui,
        &format!(
            "{:.1} bpm · bar {bar} beat {} · {}:{:04.1} of {}:{:04.1} · double-click a scene to open it · Delete removes the selected block",
            sh.bpm(),
            b.floor(),
            (secs / 60.0).floor(),
            secs % 60.0,
            (total / 60.0).floor(),
            total % 60.0
        ),
    );
}

/// Inputs a preset block can listen to.
fn inputs(app: &App) -> Vec<String> {
    let mut out = vec![backline_model::ALL_INPUTS.to_string()];
    out.extend(app.settings.inputs.iter().map(|b| b.name.clone()));
    out.extend(app.settings.audio_inputs.iter().map(|b| b.name.clone()));
    out
}

fn editor(ui: &mut Ui, app: &mut App, v: &mut View, song: &str) {
    let Some(i) = app.ui.block else {
        widgets::hint(
            ui,
            "Select a block to edit it. Drag presets, clips and scenes from the browser onto the timeline.",
        );
        return;
    };
    let Some(mut b) = timeline_mut(app, song).and_then(|t| t.blocks.get(i)).cloned() else { return };
    let before = b.clone();
    let presets: Vec<String> = app.project.presets.keys().cloned().collect();
    let mut delete = false;
    ui.horizontal(|ui| {
        widgets::heading(ui, b.kind.label());
        ui.label("at beat");
        ui.add(egui::DragValue::new(&mut b.at).range(0.0..=100_000.0).speed(0.25));
        ui.label("row");
        ui.add(egui::DragValue::new(&mut b.row).range(0..=63));
        if matches!(b.kind, BlockKind::Audio(_) | BlockKind::Midi(_)) {
            ui.label("length");
            ui.add(egui::DragValue::new(&mut b.len).range(0.25..=100_000.0).speed(0.25).suffix(" beats"));
        }
        delete = ui.button("Delete").clicked();
    });
    let mut player_changed = false;
    match &mut b.kind {
        BlockKind::Preset(pb) => {
            ui.horizontal(|ui| {
                ui.label("Input");
                combo(ui, "pb_input", &mut pb.input, &inputs(app));
                let ch = pb.channel.map_or("any channel".to_string(), |c| format!("channel {c}"));
                egui::ComboBox::from_id_salt("pb_ch").selected_text(ch).show_ui(ui, |ui| {
                    ui.selectable_value(&mut pb.channel, None, "any channel");
                    for c in 1..=16 {
                        ui.selectable_value(&mut pb.channel, Some(c), format!("channel {c}"));
                    }
                });
                ui.label(RichText::new("➡").size(18.0));
                combo(ui, "pb_preset", &mut pb.name, &presets);
                ui.label(RichText::new("➡").size(18.0));
                let out = app.project.presets.get(&pb.name).map_or("?".to_string(), |p| p.output.clone());
                ui.label(RichText::new(out).color(theme::MUTED));
            });
            widgets::hint(ui, "Switches what this input plays, instantly. Other inputs keep their preset.");
        }
        BlockKind::Audio(ab) => {
            let clips: Vec<String> = app.clips.iter().filter(|c| !backline_app::is_midi(c)).cloned().collect();
            ui.horizontal(|ui| {
                ui.label("File");
                combo(ui, "ab_file", &mut ab.file, &clips);
                ui.label("Gain");
                ui.add(egui::DragValue::new(&mut ab.gain_db).range(-60.0..=12.0).speed(0.2).suffix(" dB"));
                ui.checkbox(&mut ab.looped, "Loop");
            });
            waveform(ui, app, v, &ab.file);
            player_changed = audio_player(ui, app, &mut ab.player);
        }
        BlockKind::Midi(mb) => {
            let clips: Vec<String> = app.clips.iter().filter(|c| backline_app::is_midi(c)).cloned().collect();
            ui.horizontal(|ui| {
                ui.label("File");
                combo(ui, "mb_file", &mut mb.file, &clips);
                ui.label("Transpose");
                ui.add(egui::DragValue::new(&mut mb.transpose).range(-48..=48));
                ui.checkbox(&mut mb.looped, "Loop");
            });
            roll(ui, app, &mb.file);
            player_changed = midi_player(ui, app, &mut mb.player);
        }
        BlockKind::Tempo(t) => tempo_editor(ui, t),
        BlockKind::Scene(s) => {
            let scenes: Vec<String> =
                app.project.songs.get(song).map(|x| x.scenes.keys().cloned().collect()).unwrap_or_default();
            ui.horizontal(|ui| {
                combo(ui, "scene_pick", s, &scenes);
                if ui.button("Open scene").clicked() {
                    let s = s.clone();
                    app.cue(Some(song), Some(&s));
                }
            });
            widgets::hint(ui, "Edit the scene once and every place it is used follows.");
        }
    }
    if delete {
        if let Some(t) = timeline_mut(app, song) {
            t.blocks.remove(i);
        }
        app.ui.block = None;
        app.commit("Delete block");
    } else if b != before || player_changed {
        if let Some(slot) = timeline_mut(app, song).and_then(|t| t.blocks.get_mut(i)) {
            *slot = b;
        }
        app.commit("Edit block");
    }
}

fn waveform(ui: &mut Ui, app: &mut App, v: &mut View, file: &str) {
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
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 80.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 4.0, theme::BG);
    let Some(peaks) = v.peaks.get(file) else {
        p.text(rect.center(), Align2::CENTER_CENTER, "No audio", FontId::proportional(12.0), theme::MUTED);
        return;
    };
    let n = peaks.len().max(1);
    for x in 0..rect.width() as usize {
        let (lo, hi) = peaks.get(x * n / rect.width().max(1.0) as usize).copied().unwrap_or_default();
        let cx = rect.left() + x as f32;
        let cy = rect.center().y;
        let h = rect.height() / 2.0;
        p.line_segment([pos2(cx, cy - hi * h), pos2(cx, cy - lo * h)], Stroke::new(1.0, theme::AUDIO_FX));
    }
}

fn roll(ui: &mut Ui, app: &mut App, file: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 90.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 4.0, theme::BG);
    let Ok(clip) = app.engine.midi_clip(&app.project.root.join(file)) else {
        p.text(rect.center(), Align2::CENTER_CENTER, "No MIDI", FontId::proportional(12.0), theme::MUTED);
        return;
    };
    let beats = clip.beats.max(1.0);
    let notes: Vec<u8> = clip.events.iter().filter(|e| e.1[0] & 0xF0 == 0x90).map(|e| e.1[1]).collect();
    let (lo, hi) = (notes.iter().min().copied().unwrap_or(48), notes.iter().max().copied().unwrap_or(72));
    let span = f32::from(hi.saturating_sub(lo).max(1)) + 1.0;
    let mut open: Vec<(u8, f64)> = Vec::new();
    for (at, m) in &clip.events {
        match m[0] & 0xF0 {
            0x90 if m[2] > 0 => open.push((m[1], *at)),
            0x80 | 0x90 => {
                if let Some(k) = open.iter().position(|(n, _)| *n == m[1]) {
                    let (n, start) = open.swap_remove(k);
                    let x0 = rect.left() + (start / beats) as f32 * rect.width();
                    let x1 = rect.left() + (*at / beats) as f32 * rect.width();
                    let y = rect.bottom() - (f32::from(n - lo) + 1.0) / span * rect.height();
                    let h = (rect.height() / span).max(2.0);
                    p.rect_filled(Rect::from_min_max(pos2(x0, y), pos2(x1.max(x0 + 2.0), y + h)), 1.0, theme::MIDI_FX);
                }
            }
            _ => {}
        }
    }
}

fn audio_player(ui: &mut Ui, app: &mut App, player: &mut String) -> bool {
    let names: Vec<String> = app.project.audio_players.keys().cloned().collect();
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label("Player");
        changed |= combo(ui, "ab_player", player, &names);
        if ui.button("➕ New player").clicked() {
            let name = unique_name("Player", |n| app.project.audio_players.contains_key(n));
            app.project.audio_players.insert(name.clone(), AudioPlayer::default());
            *player = name;
            changed = true;
        }
    });
    let outputs: Vec<String> = app.settings.outputs.iter().map(|b| b.name.clone()).collect();
    let Some(p) = app.project.audio_players.get_mut(player) else { return changed };
    widgets::card().show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label("Effects");
            let mut ids = slot_ids(&p.chain);
            let mut out = chain::Out::default();
            let mut sel = None;
            chain::chain(ui, &mut p.chain, &mut ids, &mut sel, &mut out);
            changed |= out.changed;
            ui.label("➡");
            changed |= combo(ui, "ab_out", &mut p.output, &outputs);
        });
        widgets::hint(ui, "Players are shared: every clip using this player gets these effects.");
    });
    changed
}

fn midi_player(ui: &mut Ui, app: &mut App, player: &mut String) -> bool {
    let names: Vec<String> = app.project.midi_players.keys().cloned().collect();
    let presets: Vec<String> = app.project.presets.keys().cloned().collect();
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label("Player");
        changed |= combo(ui, "mb_player", player, &names);
        if ui.button("➕ New player").clicked() {
            let name = unique_name("Player", |n| app.project.midi_players.contains_key(n));
            app.project.midi_players.insert(name.clone(), MidiPlayer::default());
            *player = name;
            changed = true;
        }
    });
    let audio_outs: Vec<String> = app.settings.outputs.iter().map(|b| b.name.clone()).collect();
    let midi_outs: Vec<String> = app.settings.midi_outputs.iter().map(|b| b.name.clone()).collect();
    let Some(p) = app.project.midi_players.get_mut(player) else { return changed };
    widgets::card().show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label("MIDI effects");
            let mut ids = slot_ids(&p.chain);
            let mut out = chain::Out::default();
            let mut sel = None;
            chain::chain(ui, &mut p.chain, &mut ids, &mut sel, &mut out);
            changed |= out.changed;
            ui.label("➡");
            let current = p.instrument.clone().unwrap_or_else(|| "no instrument (MIDI out)".into());
            egui::ComboBox::from_id_salt("mb_inst").selected_text(current).show_ui(ui, |ui| {
                changed |= ui.selectable_value(&mut p.instrument, None, "no instrument (MIDI out)").changed();
                for n in &presets {
                    changed |= ui.selectable_value(&mut p.instrument, Some(n.clone()), n).changed();
                }
            });
            ui.label("➡");
            let outs = if p.instrument.is_some() { &audio_outs } else { &midi_outs };
            changed |= combo(ui, "mb_out", &mut p.output, outs);
        });
        widgets::hint(ui, "With an instrument the player outputs audio; without one it sends MIDI to the output bus.");
    });
    changed
}

fn slot_ids(chain: &[backline_model::Slot]) -> Vec<String> {
    let mut ids = Vec::new();
    backline_model::walk(chain, &mut |s| ids.push(s.id.clone()));
    ids
}

fn tempo_editor(ui: &mut Ui, t: &mut TempoBlock) {
    let mut remove = None;
    let many = t.points.len() > 1;
    egui::Grid::new("tempo_points").striped(true).show(ui, |ui| {
        for h in ["at beat", "bpm", "signature", "curve to next", ""] {
            ui.label(RichText::new(h).color(theme::MUTED));
        }
        ui.end_row();
        for (i, pt) in t.points.iter_mut().enumerate() {
            ui.add(egui::DragValue::new(&mut pt.at).range(0.0..=10_000.0).speed(0.25));
            ui.add(egui::DragValue::new(&mut pt.bpm).range(20.0..=400.0).speed(0.2));
            ui.horizontal(|ui| {
                ui.add(egui::DragValue::new(&mut pt.sig[0]).range(1..=32));
                ui.label("/");
                egui::ComboBox::from_id_salt(("den", i)).width(40.0).selected_text(pt.sig[1].to_string()).show_ui(
                    ui,
                    |ui| {
                        for d in [2u8, 4, 8, 16] {
                            ui.selectable_value(&mut pt.sig[1], d, d.to_string());
                        }
                    },
                );
            });
            egui::ComboBox::from_id_salt(("tc", i)).width(100.0).selected_text(pt.curve.label()).show_ui(ui, |ui| {
                for c in Curve::ALL {
                    ui.selectable_value(&mut pt.curve, c, c.label());
                }
            });
            if many && ui.small_button("✖").clicked() {
                remove = Some(i);
            }
            ui.end_row();
        }
    });
    if let Some(i) = remove {
        t.points.remove(i);
    }
    if ui.button("➕ Point").on_hover_text("More points make the tempo move over time").clicked() {
        let last = t.points.last().cloned().unwrap_or_default();
        t.points.push(TempoPoint { at: last.at + 4.0, ..last });
    }
    // The tempo curve.
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width().min(600.0), 70.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 4.0, theme::BG);
    let flat = vec![backline_model::Flat { at: 0.0, len: t.len(), kind: BlockKind::Tempo(t.clone()) }];
    let map = TempoMap::new(&flat);
    let len = t.len().max(1.0);
    let (lo, hi) = t.points.iter().fold((f64::MAX, f64::MIN), |(lo, hi), p| (lo.min(p.bpm), hi.max(p.bpm)));
    let span = (hi - lo).max(10.0);
    let pts: Vec<egui::Pos2> = (0..=100)
        .map(|k| {
            let beat = len * f64::from(k) / 100.0;
            let y = rect.bottom() - 8.0 - ((map.bpm_at(beat) - lo) / span) as f32 * (rect.height() - 16.0);
            pos2(rect.left() + rect.width() * k as f32 / 100.0, y)
        })
        .collect();
    p.add(egui::Shape::line(pts, Stroke::new(2.0, theme::TEMPO)));
    widgets::hint(ui, "One point is an instant change. With more, the tempo moves between points along each curve.");
}
