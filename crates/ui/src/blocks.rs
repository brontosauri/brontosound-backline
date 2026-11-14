//! The editor of what's selected: one block, or what several share. Clip and tempo editors live in
//! `audio.rs`, `midi.rs` and `tempo.rs`; here are the frame around them, patch changes and scenes.

use crate::actions::{self, Cmd};
use crate::chain;
use crate::icons::{self, Icon};
use crate::menus::{Menu, Row, item, sub};
use crate::songs::{self, stem};
use crate::timeline::{self, Pane};
use crate::widgets::{self, Look, Step};
use crate::{Drag, Services, View, audio, midi, tempo, theme};
use backline_app::App;
use backline_model::{ALL_INPUTS, Block, BlockKind, MASTER, Note, PresetBlock, Slot, SlotKind, bar_len};
use egui::{
    Align, Align2, Color32, Frame, Layout, Margin, Mesh, Painter, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui,
    pos2, vec2,
};

pub(crate) fn editor(ui: &mut Ui, app: &mut App, v: &mut View, services: &Services, song: &str) {
    let height = ui.available_height().max(120.0);
    let frame = Frame::new().fill(theme::panel()).stroke(Stroke::new(1.0, theme::edge())).corner_radius(14);
    let shown = frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.set_min_height(height - 2.0);
        ui.spacing_mut().item_spacing.y = 0.0;
        let n = actions::timeline(app).map_or(0, |t| t.blocks.len());
        app.ui.blocks.retain(|i| *i < n);
        match app.ui.blocks.clone().as_slice() {
            [] => {
                ui.add_space((height / 2.0 - 12.0).max(10.0));
                ui.vertical_centered(|ui| ui.label(theme::t("No block selected", 14.0, 400.0).color(theme::text3())));
            }
            [i] => _ = ui.push_id(*i, |ui| one(ui, app, v, services, song, *i, height)),
            many => several(ui, app, v, services, song, many),
        }
    });
    if ui.input(|i| i.pointer.primary_pressed()) && shown.response.contains_pointer() {
        v.tl.pane = Pane::Editor;
    }
}

/// The least height of the editor: the head and what a clip's editor needs.
pub(crate) fn least(touch: bool) -> f32 {
    // Touch makes the head's buttons taller.
    HEAD + midi::LEAST.max(audio::LEAST) + if touch { 16.0 } else { 4.0 }
}

/// The head's height: a title line with its tile.
const HEAD: f32 = 12.0 + 32.0 + 12.0 + 1.0;

/// Draws `add` at least `least` tall: in a panel lower than that, it scrolls.
fn tall(ui: &mut Ui, body: f32, least: f32, add: impl FnOnce(&mut Ui, f32)) {
    if body >= least {
        add(ui, body);
        return;
    }
    egui::ScrollArea::vertical().id_salt("block_tall").max_height(body).auto_shrink([false, true]).show(ui, |ui| {
        add(ui, least);
    });
}

/// A clip's title: a click, or Rename, makes its name a field. The file is renamed, so every block
/// playing it follows. Returns whether it was.
fn clip_title(ui: &mut Ui, app: &mut App, icon: Icon, sig: (Color32, Color32), file: &str, sub: &str) -> bool {
    widgets::tile(ui, icon, sig.0, sig.1, 32.0);
    let name = actions::file_stem(file);
    let mut renamed = false;
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.set_max_width((ui.available_width() - 300.0).max(120.0));
        match widgets::title_field(ui, "clip", &name, 16.0) {
            Some(Some(new)) => {
                let ext = std::path::Path::new(file).extension().map(|e| e.to_string_lossy().into_owned());
                let full = ext.map_or_else(|| new.clone(), |e| format!("{new}.{e}"));
                app.message = app.rename_clip(file, &full).err();
                renamed = true;
            }
            Some(None) => {}
            None => {
                let label = egui::Label::new(theme::t(stem(file), 16.0, 650.0)).truncate().sense(Sense::click());
                let r = ui.add(label).on_hover_cursor(egui::CursorIcon::Text);
                if r.clicked() {
                    widgets::start_rename(ui.ctx(), "clip", &name);
                }
            }
        }
        ui.add(egui::Label::new(theme::t(sub, 13.0, 400.0).color(theme::text2())).truncate());
    });
    renamed
}

/// A title line with a tile.
fn title(ui: &mut Ui, icon: Icon, sig: (Color32, Color32), title: &str, sub: &str) {
    widgets::tile(ui, icon, sig.0, sig.1, 32.0);
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.set_max_width((ui.available_width() - 300.0).max(120.0));
        ui.add(egui::Label::new(theme::t(title, 16.0, 650.0)).truncate());
        ui.add(egui::Label::new(theme::t(sub, 13.0, 400.0).color(theme::text2())).truncate());
    });
}

fn head(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    Frame::new().inner_margin(Margin::symmetric(16, 12)).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            add(ui);
        });
    });
    let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(line, 0.0, theme::edge());
}

/// The three-dot button of a block: its menu.
fn more(ui: &mut Ui, app: &App, v: &mut View) {
    let r = widgets::icon_button_sized(ui, Icon::More, "More for this block", 36.0, theme::text2());
    if r.clicked() {
        v.menu = actions::block_menu(app, r.rect.left_bottom() + vec2(-210.0, 4.0));
    }
}

/// Bars a block covers, for its subtitle.
fn bars(app: &App, song: &str, b: &Block) -> String {
    let map = songs::tempo_map(app);
    let len = app.project.songs.get(song).map_or(0.0, |s| s.block_len(b));
    let (a, z) = (map.bar_beat(b.at + 1e-9).0, map.bar_beat((b.at + len - 1e-6).max(b.at)).0 + 1);
    format!("bars {a} to {z}")
}

/// Where else a clip file plays: "Also plays in VERSE". `None` when this timeline alone uses it.
fn also_plays(app: &App, song: &str, file: &str) -> Option<String> {
    let s = app.project.songs.get(song)?;
    let here = app.ui.scene.clone();
    let mut others: Vec<String> =
        s.file_users(file).into_iter().filter(|t| *t != here).map(|t| t.unwrap_or_else(|| "Main".into())).collect();
    for (name, other) in &app.project.songs {
        if name != song && !other.file_users(file).is_empty() {
            others.push(name.clone());
        }
    }
    (!others.is_empty()).then(|| format!("Also plays in {}", crate::list_names(&others)))
}

fn one(ui: &mut Ui, app: &mut App, v: &mut View, services: &Services, song: &str, i: usize, height: f32) {
    let Some(mut b) = actions::timeline(app).and_then(|t| t.blocks.get(i)).cloned() else { return };
    let before = b.clone();
    let mut cmd = None;
    let mut renamed = false;
    match &b.kind {
        BlockKind::Audio(a) => {
            let map = songs::tempo_map(app);
            let secs = app.project.songs.get(song).map_or(0.0, |s| {
                let len = s.block_len(&b);
                a.file_seconds(&map, b.offset, b.at, b.at + len)
            });
            let sub = format!("Audio clip · {} · {}", bars(app, song, &b), widgets::clock(secs));
            let sig = theme::audio();
            head(ui, |ui| {
                renamed = clip_title(ui, app, Icon::Audio, (sig.tile, sig.color), &a.file, &sub);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    more(ui, app, v);
                    if services.pick_file.is_some() && widgets::secondary(ui, None, "Replace file").clicked() {
                        cmd = Some(Cmd::ReplaceFile);
                    }
                });
            });
        }
        BlockKind::Midi(m) => {
            let map = songs::tempo_map(app);
            let inside = app.ui.scene.as_ref().map(|s| format!("{s}, ")).unwrap_or_default();
            let mut sub = format!("MIDI clip · {inside}{}", bars(app, song, &b));
            if m.looped {
                let period = midi::period(app, m, &map, b.at);
                let bar = bar_len(map.sig_at(b.at));
                sub += &if (period - bar).abs() < 1e-6 {
                    " · loops every bar".to_string()
                } else {
                    format!(" · loops every {} bars", (period / bar).round())
                };
            }
            let also = also_plays(app, song, &m.file);
            let sig = theme::midi();
            head(ui, |ui| {
                renamed = clip_title(ui, app, Icon::Midi, (sig.tile, sig.color), &m.file, &sub);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    more(ui, app, v);
                    if services.pick_file.is_some() && widgets::secondary(ui, None, "Replace file").clicked() {
                        cmd = Some(Cmd::ReplaceFile);
                    }
                    if let Some(text) = &also {
                        if widgets::secondary(ui, None, "Make unique").clicked() {
                            cmd = Some(Cmd::MakeUnique);
                        }
                        widgets::chip(ui, text, theme::hover(), theme::text2());
                    }
                });
            });
        }
        BlockKind::Preset(p) => {
            let (icon, sig) = chain::patch_look(&app.project, &p.name);
            let map = songs::tempo_map(app);
            let inside = app.ui.scene.as_ref().map(|s| format!(" of {s}")).unwrap_or_default();
            let sub = format!("Patch change at bar {}{inside}", map.bar_beat(b.at + 1e-9).0);
            let name = p.name.clone();
            head(ui, |ui| {
                title(ui, icon, (sig.tile, sig.color), &name, &sub);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    more(ui, app, v);
                    if widgets::secondary(ui, None, "Edit patch").clicked() {
                        cmd = Some(Cmd::EditPatch(name.clone()));
                    }
                });
            });
        }
        BlockKind::Tempo(t) => {
            let name = if t.is_curve() { "Tempo curve" } else { "Tempo change" };
            let sub = tempo::place(app, song, &b, i);
            let sig = theme::tempo();
            head(ui, |ui| {
                title(ui, Icon::Tempo, (sig.tile, sig.text), name, &sub);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    more(ui, app, v);
                    if widgets::secondary(ui, Some(Icon::Plus), "Add point").clicked() {
                        cmd = Some(Cmd::AddPoint);
                    }
                });
            });
        }
        BlockKind::Scene(s) => {
            let sub = format!("Scene · {}", bars(app, song, &b));
            let name = s.clone();
            let sig = theme::scene();
            head(ui, |ui| {
                title(ui, Icon::Scene, (sig.tile, sig.color), &name, &sub);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    more(ui, app, v);
                    if widgets::secondary(ui, None, "Open scene").clicked() {
                        cmd = Some(Cmd::OpenScene(name.clone()));
                    }
                });
            });
        }
    }
    if renamed {
        return;
    }
    let body = (ui.max_rect().top() + height - 4.0 - ui.cursor().top()).max(40.0);
    let padded = |ui: &mut Ui, add: &mut dyn FnMut(&mut Ui)| {
        egui::ScrollArea::vertical().id_salt("block_body").max_height(body).auto_shrink([false, true]).show(ui, |ui| {
            Frame::new().inner_margin(Margin::symmetric(16, 14)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                add(ui);
            });
        });
    };
    match &mut b.kind {
        BlockKind::Audio(_) => tall(ui, body, audio::LEAST, |ui, h| audio::editor(ui, app, v, song, &mut b, h)),
        BlockKind::Midi(_) => tall(ui, body, midi::LEAST, |ui, h| midi::editor(ui, app, v, &mut b, i, h)),
        BlockKind::Preset(pb) => {
            let pb = &mut *pb;
            padded(ui, &mut |ui| patch_change(ui, app, v, pb));
        }
        BlockKind::Tempo(t) => {
            if t.is_curve() {
                Frame::new().inner_margin(Margin { left: 16, right: 16, top: 12, bottom: 12 }).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.set_height((body - 26.0).max(40.0));
                    tempo::curve(ui, app, v, song, i, &mut b);
                });
            } else {
                padded(ui, &mut |ui| tempo::instant(ui, v, t));
            }
        }
        BlockKind::Scene(_) => padded(ui, &mut |ui| scene(ui, app, v, song, &mut b)),
    }
    if b != before {
        let label = if matches!(b.kind, BlockKind::Tempo(_)) { "Edit tempo" } else { "Edit block" };
        actions::edit(app, v, label, "changed", |s, sc| {
            if let Some(slot) = s.timeline_mut(sc).and_then(|t| t.blocks.get_mut(i)) {
                *slot = b;
            }
        });
    }
    if let Some(c) = cmd {
        actions::run(ui.ctx(), app, v, services, c);
    }
}

/// "1 bar", "4 bars", "3.50 bars".
fn bars_text(n: f64) -> String {
    match n {
        n if (n - 1.0).abs() < 0.005 => "1 bar".to_string(),
        n if (n - n.round()).abs() < 0.005 => format!("{n:.0} bars"),
        n => format!("{n:.2} bars"),
    }
}

/// A scene's use: how long it lasts and, beside it, what it plays. Loop and its length are the
/// scene's: every use follows.
fn scene(ui: &mut Ui, app: &mut App, v: &mut View, song: &str, b: &mut Block) {
    let BlockKind::Scene(name) = &b.kind else { return };
    let name = name.clone();
    let Some(s) = app.project.songs.get(song) else { return };
    let Some(t) = s.scenes.get(&name) else { return };
    let bar = bar_len(songs::tempo_map(app).sig_at(b.at));
    let (used, period) = (s.block_len(b), s.len(Some(&name)));
    let least = 0.25 / bar;
    let most = if t.looped { 4096.0 } else { ((period - b.offset) / bar).max(least) };
    let (mut use_bars, mut loop_bars) = (used / bar, period / bar);
    let (mut looped, mut resized, mut loop_sized) = (t.looped, false, false);
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            ui.set_width(204.0);
            ui.spacing_mut().item_spacing.y = 12.0;
            setting(ui, "Length", |ui| {
                let text = bars_text(use_bars);
                resized = widgets::number(ui, &mut use_bars, 1.0, least..=most, &text, 112.0);
            });
            setting(ui, "Loop", |ui| _ = widgets::switch(ui, &mut looped, "Loop"));
            if t.looped {
                setting(ui, "Loop length", |ui| {
                    let text = bars_text(loop_bars);
                    loop_sized = widgets::number(ui, &mut loop_bars, 1.0, least..=4096.0, &text, 112.0);
                });
            }
        });
        ui.add_space(24.0);
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 72.0), Sense::hover());
        let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        p.rect_filled(rect, 9.0, theme::scene().fill);
        let px = (rect.width() - 16.0) / used.max(1.0) as f32;
        let period = t.looped.then_some(period);
        timeline::preview(&p, rect.translate(vec2(8.0, -14.0)), t, s, px, b.offset, period);
    });
    if resized {
        b.len = use_bars * bar;
    }
    if loop_sized || looped != t.looped {
        actions::edit(app, v, "Edit scene", "changed", |s, _| {
            if let Some(t) = s.scenes.get_mut(&name) {
                t.looped = looped;
                if loop_sized {
                    t.length = Some(loop_bars * bar);
                }
            }
        });
    }
}

/// Several blocks: what they span, and the settings they share; different values read "Mixed".
fn several(ui: &mut Ui, app: &mut App, v: &mut View, services: &Services, song: &str, which: &[usize]) {
    let Some(s) = app.project.songs.get(song) else { return };
    let Some(t) = s.timeline(app.ui.scene.as_deref()) else { return };
    let picked: Vec<&Block> = which.iter().filter_map(|i| t.blocks.get(*i)).collect();
    let map = songs::tempo_map(app);
    let start = picked.iter().map(|b| b.at).fold(f64::INFINITY, f64::min);
    let end = picked.iter().map(|b| b.at + s.block_len(b)).fold(0.0, f64::max);
    let count = |f: fn(&BlockKind) -> bool| picked.iter().filter(|b| f(&b.kind)).count();
    let (audio, midi, scenes, others) = (
        count(|k| matches!(k, BlockKind::Audio(_))),
        count(|k| matches!(k, BlockKind::Midi(_))),
        count(|k| matches!(k, BlockKind::Scene(_))),
        count(|k| matches!(k, BlockKind::Preset(_) | BlockKind::Tempo(_))),
    );
    let mut kinds = Vec::new();
    for (n, one, many) in [
        (midi, "MIDI clip", "MIDI clips"),
        (audio, "audio clip", "audio clips"),
        (scenes, "scene", "scenes"),
        (others, "change", "changes"),
    ] {
        match n {
            0 => {}
            1 => kinds.push(format!("1 {one}")),
            n => kinds.push(format!("{n} {many}")),
        }
    }
    let clips = audio + midi;
    let what = if clips == which.len() {
        format!("{} clips selected", which.len())
    } else {
        format!("{} blocks selected", which.len())
    };
    let sub = format!("{} · {}", actions::span_text(&map, start, end), kinds.join(", "));
    let loops: Vec<bool> = picked
        .iter()
        .filter_map(|b| match &b.kind {
            BlockKind::Audio(a) => Some(a.looped),
            BlockKind::Midi(m) => Some(m.looped),
            _ => None,
        })
        .collect();
    let shifts: Vec<i8> = picked
        .iter()
        .filter_map(|b| match &b.kind {
            BlockKind::Audio(a) => Some(a.transpose),
            BlockKind::Midi(m) => Some(m.transpose),
            _ => None,
        })
        .collect();
    let mut cmd = None;
    let sig = (theme::accent_fill(), theme::accent_text());
    head(ui, |ui| {
        title(ui, Icon::All, sig, &what, &sub);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if widgets::icon_button_sized(ui, Icon::Trash, "Delete", 36.0, theme::text2()).clicked() {
                cmd = Some(Cmd::Delete);
            }
            if widgets::button(ui, Look::Secondary, None, "Deactivate", 36.0).clicked() {
                cmd = Some(Cmd::Deactivate);
            }
            if widgets::button(ui, Look::Secondary, None, "Duplicate", 36.0).clicked() {
                cmd = Some(Cmd::Duplicate);
            }
            if widgets::button(ui, Look::Secondary, Some(Icon::Scene), "Group to scene", 36.0).clicked() {
                cmd = Some(Cmd::Group);
            }
        });
    });
    let mut set_loop = None;
    let mut shift = 0;
    let mut set_shift: Option<i32> = None;
    if !loops.is_empty() {
        Frame::new().inner_margin(Margin { left: 16, right: 16, top: 14, bottom: 18 }).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 18.0;
                tempo::field(ui, "Loop", |ui| {
                    let same = loops.iter().all(|l| Some(l) == loops.first());
                    let text = match (same, loops.first()) {
                        (true, Some(true)) => "On",
                        (true, _) => "Off",
                        _ => "Mixed",
                    };
                    widgets::select(ui, "loops", text, 120.0, |ui| {
                        if widgets::item(ui, same && loops.first() == Some(&true), "On").clicked() {
                            set_loop = Some(true);
                        }
                        if widgets::item(ui, same && loops.first() == Some(&false), "Off").clicked() {
                            set_loop = Some(false);
                        }
                    });
                });
                tempo::field(ui, "Transpose", |ui| {
                    let same = shifts.iter().all(|x| Some(x) == shifts.first());
                    let text =
                        if same { shifts.first().copied().unwrap_or(0).to_string() } else { "Mixed".to_string() };
                    let now = shifts.first().copied().unwrap_or(0);
                    let start = if same { now.to_string() } else { String::new() };
                    match widgets::stepper(ui, &text, &start, 128.0) {
                        Step::Same => {}
                        Step::By(d) => shift = d,
                        Step::Typed(t) => set_shift = t.trim().replace('−', "-").parse().ok(),
                    }
                });
            });
        });
    }
    if set_loop.is_some() || shift != 0 || set_shift.is_some() {
        let which = which.to_vec();
        actions::edit(app, v, "Edit block", "changed", |s, sc| {
            let Some(t) = s.timeline_mut(sc) else { return };
            for i in &which {
                let (looped, transpose) = match t.blocks.get_mut(*i).map(|b| &mut b.kind) {
                    Some(BlockKind::Audio(a)) => (&mut a.looped, &mut a.transpose),
                    Some(BlockKind::Midi(m)) => (&mut m.looped, &mut m.transpose),
                    _ => continue,
                };
                if let Some(on) = set_loop {
                    *looped = on;
                }
                *transpose = set_shift.unwrap_or(i32::from(*transpose) + shift).clamp(-48, 48) as i8;
            }
        });
    }
    if let Some(c) = cmd {
        actions::run(ui.ctx(), app, v, services, c);
    }
}

/// The patch a clip plays through: one patch, or None.
pub(crate) fn patch_pick(ui: &mut Ui, app: &App, midi: bool, patch: &mut Option<String>, width: f32) {
    let usable = |n: &&String| {
        let flow = backline_engine::preset_flow(&app.project, n);
        flow.is_some_and(|f| f.0 == midi)
    };
    let mut names: Vec<String> = app.project.patch_order().iter().filter(usable).cloned().collect();
    names.retain(|n| Some(n) != patch.as_ref());
    if let Some(p) = patch.clone() {
        names.insert(0, p);
    }
    let text = patch.clone().unwrap_or_else(|| "None".into());
    let height = if v_touch(ui) { 44.0 } else { 34.0 };
    widgets::select_h(ui, "plays_through", &text, width, height, |ui| {
        if widgets::item(ui, patch.is_none(), "None").clicked() {
            *patch = None;
        }
        for n in &names {
            if widgets::item(ui, patch.as_ref() == Some(n), n).clicked() {
                *patch = Some(n.clone());
            }
        }
    });
}

fn v_touch(ui: &Ui) -> bool {
    widgets::touch(ui.ctx())
}

/// "Plays through" and "Sends to", the same for both kinds of clip. Chains are built as patches,
/// in Patches.
pub(crate) fn plays_through(
    ui: &mut Ui,
    app: &App,
    v: &mut View,
    midi: bool,
    patch: &mut Option<String>,
    output: &mut String,
    width: f32,
) {
    tempo::field(ui, "Plays through", |ui| patch_pick(ui, app, midi, patch, width));
    let gives_midi = match patch {
        Some(p) => flow(app, p).1,
        None => midi,
    };
    let options: Vec<String> = if gives_midi {
        app.settings.midi_outputs.iter().map(|b| b.name.clone()).collect()
    } else {
        app.settings.outputs.iter().map(|b| b.name.clone()).collect()
    };
    if !options.contains(output)
        && let Some(first) = options.first()
    {
        *output = first.clone();
    }
    tempo::field(ui, "Sends to", |ui| widgets::combo(ui, "sends_to", output, &options, width));
    if let Some(name) = patch.clone()
        && widgets::button(ui, Look::Secondary, None, "Edit patch", 30.0).clicked()
    {
        v.edit_patch = Some(name);
    }
}

/// A row of a clip's settings: a label on the left, its control on the right.
pub(crate) fn setting(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.set_min_height(32.0);
        widgets::label(ui, label);
        ui.with_layout(Layout::right_to_left(Align::Center), add);
    });
}

/// "−2 dB".
pub(crate) fn db(x: f32) -> String {
    if x < -0.05 { format!("−{:.0} dB", -x) } else { format!("{x:.0} dB") }
}

/// "+2", "−2", "0".
pub(crate) fn signed(x: i32, unit: &str) -> String {
    let sp = if unit.is_empty() { "" } else { " " };
    match x {
        0 => format!("0{sp}{unit}"),
        x if x > 0 => format!("+{x}{sp}{unit}"),
        x => format!("−{}{sp}{unit}", -x),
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

/// What part of a clip a waveform shows.
#[derive(Clone, Copy)]
pub(crate) struct Span {
    /// The file's length, seconds.
    pub(crate) secs: f64,
    /// Where it starts.
    pub(crate) from: f64,
    /// How many seconds it shows.
    pub(crate) span: f64,
    /// Repeats past the file's end.
    pub(crate) looped: bool,
    pub(crate) reverse: bool,
}

/// A waveform across `rect`.
pub(crate) fn wave(p: &Painter, rect: Rect, peaks: &[(f32, f32)], s: Span, color: Color32) {
    let n = peaks.len();
    if n == 0 || s.secs <= 0.0 || rect.width() < 1.0 {
        return;
    }
    let cy = rect.center().y;
    let h = rect.height() / 2.0;
    let mut mesh = Mesh::default();
    // Only what the painter shows: long clips are wide.
    let clip = p.clip_rect();
    let first = (clip.left() - rect.left()).max(0.0) as usize;
    let last = ((clip.right() - rect.left()).min(rect.width())).max(0.0) as usize;
    for x in first..last {
        let mut t = s.from + x as f64 / f64::from(rect.width()) * s.span;
        if s.looped {
            t = t.rem_euclid(s.secs);
        } else if t >= s.secs {
            break;
        }
        let along = if s.reverse { 1.0 - t / s.secs } else { t / s.secs };
        let (lo, hi) = peaks.get(((along * n as f64) as usize).min(n - 1)).copied().unwrap_or_default();
        let cx = rect.left() + x as f32;
        let r = Rect::from_min_max(pos2(cx, cy - hi.max(0.01) * h), pos2(cx + 1.0, cy - lo.min(-0.01) * h));
        mesh.add_colored_rect(r, color);
    }
    p.add(Shape::mesh(mesh));
}

/// Notes across `rect`: `len` beats from `offset`, repeating every `period` beats.
pub(crate) fn notes(
    p: &Painter,
    rect: Rect,
    notes: &[Note],
    len: f64,
    offset: f64,
    period: Option<f64>,
    color: Color32,
) {
    let (lo, hi) = notes.iter().fold((127u8, 0u8), |(lo, hi), n| (lo.min(n.pitch), hi.max(n.pitch)));
    if lo > hi || len <= 0.0 {
        return;
    }
    let span = f32::from(hi - lo) + 1.0;
    let h = (rect.height() / span).clamp(2.0, 6.0);
    let x = |b: f64| rect.left() + (b / len) as f32 * rect.width();
    let period = period.filter(|l| *l > 0.0).unwrap_or(f64::INFINITY);
    let mut base = if period.is_finite() { (offset / period).floor() * period } else { 0.0 };
    while base - offset < len {
        for n in notes {
            let start = n.start + base - offset;
            if n.start >= period || start >= len || start + n.len <= 0.0 {
                continue;
            }
            let y = rect.bottom() - (f32::from(n.pitch - lo) + 1.0) / span * (rect.height() - h) - h / 2.0;
            let (a, z) = (x(start.max(0.0)), x((start + n.len).min(len)));
            p.rect_filled(Rect::from_min_max(pos2(a, y), pos2(z.max(a + 2.0), y + h)).intersect(rect), 1.0, color);
        }
        if !period.is_finite() {
            break;
        }
        base += period;
        if base - offset < len {
            let lx = x(base - offset);
            p.line_segment(
                [pos2(lx, rect.top()), pos2(lx, rect.bottom())],
                Stroke::new(1.0, Color32::from_white_alpha(70)),
            );
        }
    }
}

/// An arrow-headed cable `width` long, centered in a `height` tall space.
fn arrow(ui: &mut Ui, width: f32, height: f32, midi: bool) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let y = rect.center().y;
    let p = ui.painter();
    widgets::cable(p, pos2(rect.left(), y), pos2(rect.right() - 9.0, y), midi);
    let color = if midi { theme::midi().color } else { theme::audio().color };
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

/// The patch card's title size, and what the card needs beside the title.
const TITLE: f32 = 22.0;
const CARD_EXTRA: f32 = 18.0 * 2.0 + 34.0 + 8.0 + 42.0 + 2.0;

fn patch_change(ui: &mut Ui, app: &mut App, v: &mut View, pb: &mut PresetBlock) {
    let before = pb.name.clone();
    let (takes_midi, gives_midi) = flow(app, &pb.name);
    // The cables meet the card halfway down.
    let card = ui.scope_id().with("patch_card");
    let tall = ui.data(|d| d.get_temp::<f32>(card)).unwrap_or(150.0);
    // Measured out here: inside, the width is what the content took last frame. The card grows
    // with its name while there's room; the cables take the rest.
    let room = ui.available_width() - 236.0 - 196.0;
    let name = theme::galley_w(ui.painter(), &pb.name, TITLE, 700.0, 92.0, 420.0).size().x;
    let width = (name + CARD_EXTRA).min(room - 48.0).max(300.0);
    let cable = ((room - width) / 2.0).max(24.0);
    egui::ScrollArea::horizontal().id_salt("patch_change").show(ui, |ui| {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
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
            });
            arrow(ui, cable, tall, takes_midi);
            ui.vertical(|ui| {
                ui.set_width(width);
                let r = patch_card(ui, app, v, pb, width - CARD_EXTRA);
                ui.data_mut(|d| d.insert_temp(card, r.height()));
            });
            arrow(ui, cable, tall, gives_midi);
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

/// The patch that plays: a right-click opens what can be done with it, the title picks another.
/// Returns where it drew.
fn patch_card(ui: &mut Ui, app: &App, v: &mut View, pb: &mut PresetBlock, title: f32) -> Rect {
    let (icon, sig) = chain::patch_look(&app.project, &pb.name);
    let frame = Frame::new()
        .fill(theme::card())
        .stroke(Stroke::new(1.5, sig.edge))
        .corner_radius(14)
        .inner_margin(Margin::symmetric(18, 16));
    let rect = frame
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 14.0;
            ui.horizontal(|ui| {
                widgets::tile(ui, icon, sig.tile, sig.color, 34.0);
                let title = widgets::title_button(ui, &pb.name, TITLE, title);
                egui::Popup::menu(&title).width(240.0).show(|ui| {
                    for n in app.project.patch_order() {
                        if widgets::item(ui, n == pb.name, &n).clicked() {
                            pb.name = n;
                        }
                    }
                });
            });
            match app.project.presets.get(&pb.name) {
                Some(p) => chain_preview(ui, &p.chain),
                None => {
                    let text = format!("There is no patch called {}", pb.name);
                    _ = ui.label(theme::t(text, 13.0, 400.0).color(theme::problem()));
                }
            }
        })
        .response
        .rect;
    // From the input: the title and the chips under the pointer take clicks of their own.
    if ui.input(|i| i.pointer.secondary_clicked())
        && ui.rect_contains_pointer(rect)
        && let Some(pos) = ui.ctx().pointer_interact_pos()
    {
        v.menu = Some(patch_menu(app, pos, &pb.name));
    }
    swap_zone(ui, rect, pb);
    rect
}

fn patch_menu(app: &App, pos: Pos2, name: &str) -> Menu {
    let swap = app.project.patch_order().into_iter().map(|n| {
        let icon = chain::patch_look(&app.project, &n).0;
        item(icon, n.clone(), Cmd::SwapPatch(n.clone())).check(n == name).row()
    });
    let rows = vec![
        sub(Icon::Replace, "Swap", swap.collect()).row(),
        item(Icon::Open, "Edit patch", Cmd::EditPatch(name.to_string())).row(),
        Row::Sep,
        item(Icon::Trash, "Remove", Cmd::Delete).danger().row(),
    ];
    Menu::new(pos, 200.0, rows)
}

/// Over the card while a patch is dragged over it, as on a block of a chain.
fn swap_zone(ui: &mut Ui, rect: Rect, pb: &mut PresetBlock) {
    let dragged = egui::DragAndDrop::payload::<Drag>(ui.ctx());
    if !dragged.is_some_and(|d| matches!(*d, Drag::Preset(_))) || !ui.rect_contains_pointer(rect) {
        return;
    }
    let p = ui.painter().clone();
    let zone = rect.shrink(6.0);
    p.rect_filled(rect, 14.0, theme::card().gamma_multiply(0.75));
    p.rect(zone, 9.0, theme::accent_fill(), Stroke::new(1.5, theme::accent()), StrokeKind::Inside);
    let text = format!("Replace {}", pb.name);
    theme::text_max(
        &p,
        zone.center(),
        Align2::CENTER_CENTER,
        &text,
        12.5,
        600.0,
        theme::accent_text(),
        zone.width() - 12.0,
    );
    let z = ui.interact(zone, ui.scope_id().with("swap_zone"), Sense::hover());
    if let Some(d) = z.dnd_release_payload::<Drag>()
        && let Drag::Preset(name) = &*d
    {
        pb.name = name.clone();
    }
}

/// A chain in small: its devices in a row; a rack has a row per layer, inside a box.
fn chain_preview(ui: &mut Ui, chain: &[Slot]) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
        for (i, s) in chain.iter().enumerate() {
            if i > 0 {
                let (r, _) = ui.allocate_exact_size(vec2(12.0, 22.0), Sense::hover());
                icons::paint(ui.painter(), r.shrink2(vec2(0.0, 5.0)), Icon::Right, theme::faint());
            }
            match &s.kind {
                SlotKind::Layers { layers } => {
                    let rack = |ui: &mut Ui| {
                        ui.spacing_mut().item_spacing.y = 4.0;
                        for l in layers {
                            chain_preview(ui, &l.chain);
                        }
                    };
                    rack_box(ui, rack);
                }
                SlotKind::Chain { chain, .. } => rack_box(ui, |ui| chain_preview(ui, chain)),
                _ => {
                    let (name, sig) = chain::label(s);
                    widgets::chip(ui, &name, sig.tile, sig.text);
                }
            }
        }
    });
}

fn rack_box(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    Frame::new().stroke(Stroke::new(1.0, theme::edge())).corner_radius(8).inner_margin(5).show(ui, |ui| {
        ui.vertical(add);
    });
}
