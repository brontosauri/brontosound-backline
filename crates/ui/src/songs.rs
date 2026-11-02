//! Songs: the timeline of blocks (patch changes, clips, tempo, scenes) and the song's scenes.
//! Clips and scenes take time, so they have length; patch changes and tempo points happen at an
//! instant, so they are flags on a pole. The selected block's editor is in `blocks.rs`.

use crate::icons::{self, Icon};
use crate::widgets::{self, Look};
use crate::{Drag, Services, View, blocks, browser, theme};
use backline_app::App;
use backline_model::{
    AudioBlock, Block, BlockKind, MidiBlock, PresetBlock, Song, TempoBlock, TempoMap, TempoPoint, Timeline, bar_len,
    flatten, unique_name,
};
use egui::{
    Align, Align2, Frame, Key, Layout, Margin, Painter, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui, Vec2, pos2,
    vec2,
};

const RULER: f32 = 28.0;
const LABELS: f32 = 72.0;
const DROP: f32 = 46.0;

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

/// How long a song plays, in seconds; `None` when nothing in it takes time.
pub(crate) fn seconds(app: &App, name: &str) -> Option<f64> {
    let s = app.project.songs.get(name)?;
    let secs = s.tempo_map(None).ok()?.seconds_at(s.len(None));
    (secs >= 0.5).then_some(secs)
}

/// The patch a song starts with.
pub(crate) fn first_patch(song: &Song) -> Option<String> {
    flatten(song, None)
        .ok()?
        .into_iter()
        .filter_map(|f| match f.kind {
            BlockKind::Preset(p) => Some((f.at, p.name)),
            _ => None,
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|x| x.1)
}

/// A new song (a tempo and nothing else), opened with its name ready to type.
pub(crate) fn new_song(app: &mut App, ctx: &egui::Context) {
    let name = unique_name("New song", |n| app.project.songs.contains_key(n));
    let main = Timeline {
        blocks: vec![Block { row: 0, at: 0.0, len: 0.0, kind: BlockKind::Tempo(TempoBlock::default()) }],
        ..Default::default()
    };
    app.project.songs.insert(name.clone(), Song { main, ..Default::default() });
    app.commit("New song");
    app.cue(Some(&name), None);
    app.set_page(backline_app::Page::Songs);
    widgets::start_rename(ctx, "song", &name);
}

pub fn show(ui: &mut Ui, app: &mut App, v: &mut View, services: &Services) {
    browser::show(ui, app, v, services, browser::Footer::Hint("Drag a clip, patch or scene onto the timeline."));
    browser::import_pending(ui, app);
    let Some(song) = app.ui.song.clone().filter(|s| app.project.songs.contains_key(s)) else {
        ui.add_space(80.0);
        ui.vertical_centered(|ui| {
            ui.label(theme::tw("No songs yet", 22.0, 700.0, 92.0));
            widgets::hint(ui, "A song is a timeline: patch changes, backing tracks, MIDI clips and scenes.");
            ui.add_space(8.0);
            if widgets::primary(ui, Some(Icon::Plus), "New song").clicked() {
                new_song(app, ui.ctx());
            }
        });
        return;
    };
    if app.ui.scene.as_ref().is_some_and(|s| !app.project.songs.get(&song).is_some_and(|x| x.scenes.contains_key(s))) {
        app.ui.scene = None;
    }
    ui.spacing_mut().item_spacing.y = 12.0;
    match app.ui.scene.clone() {
        None => header(ui, app, &song),
        Some(scene) => scene_header(ui, app, &song, &scene),
    }
    timeline_panel(ui, app, v, &song);
    blocks::editor(ui, app, v, &song);
}

fn header(ui: &mut Ui, app: &mut App, song: &str) {
    ui.horizontal(|ui| {
        ui.set_min_height(44.0);
        ui.spacing_mut().item_spacing.x = 24.0;
        if widgets::renaming(ui.ctx(), "song") {
            if let Some(new) = widgets::editable_title(ui, "song", song, 22.0) {
                app.message = app.rename_song(song, &new).err();
            }
        } else {
            song_picker(ui, app, song);
        }
        if let Some(s) = app.project.songs.get(song) {
            let tempo = s.tempo_map(None).unwrap_or_default();
            let sig = tempo.sig_at(0.0);
            let secs = tempo.seconds_at(s.len(None));
            for (label, value) in [
                ("Tempo", format!("{:.0} bpm", tempo.bpm_at(0.0))),
                ("Time", format!("{}/{}", sig[0], sig[1])),
                ("Length", widgets::clock(secs)),
            ] {
                ui.label(theme::job(&[
                    (format!("{label}  "), 12.5, 400.0, theme::TEXT3),
                    (value, 14.0, 600.0, theme::TEXT),
                ]));
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let mut delete = false;
            widgets::more(ui, "More song actions", |ui| {
                if widgets::action(ui, Icon::Pencil, "Rename song").clicked() {
                    widgets::start_rename(ui.ctx(), "song", song);
                }
                if widgets::danger(ui, Icon::Trash, "Delete song").clicked() {
                    delete = true;
                }
            });
            if widgets::secondary(ui, Some(Icon::Plus), "New song").clicked() {
                new_song(app, ui.ctx());
            }
            if delete {
                app.project.songs.remove(song);
                app.commit("Delete song");
                let next = app.project.songs.keys().next().cloned();
                app.cue(next.as_deref(), None);
            }
        });
    });
}

/// The song's name; opens the list of songs.
fn song_picker(ui: &mut Ui, app: &mut App, song: &str) {
    let resp = widgets::title_button(ui, song, 22.0).on_hover_text("Switch song");
    let names: Vec<String> = app.project.songs.keys().cloned().collect();
    let mut cue = None;
    let mut new = false;
    egui::Popup::menu(&resp).width(260.0).show(|ui| {
        for n in &names {
            if widgets::item(ui, n == song, n).clicked() {
                cue = Some(n.clone());
            }
        }
        ui.separator();
        new = widgets::action(ui, Icon::Plus, "New song").clicked();
    });
    if let Some(n) = cue {
        app.cue(Some(&n), None);
    }
    if new {
        new_song(app, ui.ctx());
    }
}

fn scene_header(ui: &mut Ui, app: &mut App, song: &str, scene: &str) {
    ui.horizontal(|ui| {
        ui.set_min_height(44.0);
        ui.spacing_mut().item_spacing.x = 14.0;
        if widgets::button(ui, Look::Secondary, Some(Icon::Left), "Main scene", 34.0).clicked() {
            app.cue(Some(song), None);
        }
        ui.spacing_mut().item_spacing.x = 8.0;
        let link = ui.add(egui::Label::new(theme::t(song, 15.0, 600.0).color(theme::TEXT2)).sense(Sense::click()));
        if link.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            app.cue(Some(song), None);
        }
        let (r, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
        icons::paint(ui.painter(), r, Icon::Right, theme::FAINT);
        let (r, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
        icons::paint(ui.painter(), r, Icon::Scene, theme::SCENE.color);
        if let Some(new) = widgets::editable_title(ui, "scene", scene, 22.0) {
            rename_scene(app, song, scene, &new);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let mut delete = false;
            widgets::more(ui, "More scene actions", |ui| {
                if widgets::action(ui, Icon::Pencil, "Rename scene").clicked() {
                    widgets::start_rename(ui.ctx(), "scene", scene);
                }
                delete = widgets::danger(ui, Icon::Trash, "Delete scene").clicked();
            });
            if delete {
                if let Some(s) = app.project.songs.get_mut(song) {
                    s.scenes.remove(scene);
                    for t in std::iter::once(&mut s.main).chain(s.scenes.values_mut()) {
                        t.blocks.retain(|b| b.kind != BlockKind::Scene(scene.to_string()));
                    }
                }
                app.commit("Delete scene");
                app.cue(Some(song), None);
                return;
            }
            let text = scene_uses(app, song, scene);
            let g = theme::galley(ui.painter(), &text, 13.0, 400.0, 520.0);
            let (rect, _) = ui.allocate_exact_size(vec2(g.size().x + 47.0, 32.0), Sense::hover());
            let p = ui.painter();
            p.rect_filled(rect, 8.0, theme::SCENE.tile);
            let icon = Rect::from_min_size(pos2(rect.left() + 12.0, rect.center().y - 7.5), Vec2::splat(15.0));
            icons::paint(p, icon, Icon::Info, theme::SCENE.color);
            p.galley(pos2(rect.left() + 35.0, rect.center().y - g.size().y / 2.0), g, theme::SCENE.text);
        });
    });
}

/// Where a scene plays in the song, in words.
fn scene_uses(app: &App, song: &str, scene: &str) -> String {
    let Some(s) = app.project.songs.get(song) else { return String::new() };
    let tempo = s.tempo_map(None).unwrap_or_default();
    let mut bars: Vec<String> = s
        .main
        .blocks
        .iter()
        .filter(|b| b.kind == BlockKind::Scene(scene.to_string()))
        .map(|b| tempo.bar_beat(b.at).0.to_string())
        .collect();
    let nested =
        s.scenes.iter().filter(|(_, t)| t.blocks.iter().any(|b| b.kind == BlockKind::Scene(scene.to_string())));
    bars.extend(nested.map(|(n, _)| format!("inside {n}")));
    match bars.len() {
        0 => "Not in the song yet: drag it onto the main scene.".into(),
        1 => format!("Used once, at bar {}.", bars.join("")),
        2 => format!("Used twice, at bars {}. Edits here change both.", crate::list_names(&bars)),
        n => format!("Used {n} times. Edits here change them all."),
    }
}

fn rename_scene(app: &mut App, song: &str, old: &str, new: &str) {
    let Some(s) = app.project.songs.get_mut(song) else { return };
    if s.scenes.contains_key(new) {
        app.message = Some(format!("There is already a scene called {new}"));
        return;
    }
    let Some(t) = s.scenes.remove(old) else { return };
    s.scenes.insert(new.to_string(), t);
    for t in std::iter::once(&mut s.main).chain(s.scenes.values_mut()) {
        for b in &mut t.blocks {
            if b.kind == BlockKind::Scene(old.to_string()) {
                b.kind = BlockKind::Scene(new.to_string());
            }
        }
    }
    app.ui.scene = Some(new.to_string());
    app.commit("Rename scene");
}

pub(crate) fn timeline_mut<'a>(app: &'a mut App, song: &str) -> Option<&'a mut Timeline> {
    let scene = app.ui.scene.clone();
    app.project.songs.get_mut(song)?.timeline_mut(scene.as_deref())
}

fn timeline_panel(ui: &mut Ui, app: &mut App, v: &mut View, song: &str) {
    Frame::new().fill(theme::PANEL).stroke(Stroke::new(1.0, theme::EDGE)).corner_radius(14).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 0.0;
        Frame::new().inner_margin(Margin::symmetric(14, 10)).show(ui, |ui| toolbar(ui, app, v, song));
        let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
        ui.painter().rect_filled(line, 0.0, theme::EDGE);
        lanes(ui, app, v, song);
    });
}

/// A tab of the scene bar.
fn tab(ui: &mut Ui, on: bool, icon: Option<Icon>, text: &str) -> egui::Response {
    let weight = if on { 650.0 } else { 600.0 };
    let g = theme::galley(ui.painter(), text, 13.0, weight, 200.0);
    let icon_w = if icon.is_some() { 21.0 } else { 0.0 };
    let (rect, resp) = ui.allocate_exact_size(vec2(g.size().x + icon_w + 22.0, 30.0), Sense::click());
    let p = ui.painter();
    if on || resp.hovered() {
        p.rect_filled(rect, 8.0, if on { theme::HOVER } else { theme::GHOST_HOVER });
    }
    let mut x = rect.left() + 11.0;
    if let Some(icon) = icon {
        icons::paint(
            p,
            Rect::from_min_size(pos2(x, rect.center().y - 7.0), Vec2::splat(14.0)),
            icon,
            theme::SCENE.color,
        );
        x += icon_w;
    }
    let color = if on || resp.hovered() { theme::TEXT } else { theme::TEXT2 };
    p.galley(pos2(x, rect.center().y - g.size().y / 2.0), g, color);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, on, text));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn toolbar(ui: &mut Ui, app: &mut App, v: &mut View, song: &str) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        if tab(ui, app.ui.scene.is_none(), None, "Main").clicked() {
            app.cue(Some(song), None);
        }
        let scenes: Vec<String> =
            app.project.songs.get(song).map(|s| s.scenes.keys().cloned().collect()).unwrap_or_default();
        for s in &scenes {
            if tab(ui, app.ui.scene.as_ref() == Some(s), Some(Icon::Scene), s).clicked() {
                app.cue(Some(song), Some(s));
            }
        }
        if widgets::button(ui, Look::Ghost, Some(Icon::Plus), "Scene", 30.0)
            .on_hover_text("A new scene: edit it once, use it many times")
            .clicked()
        {
            let name = unique_name("Scene", |n| scenes.iter().any(|s| s == n));
            if let Some(s) = app.project.songs.get_mut(song) {
                s.scenes.insert(name.clone(), Timeline::default());
            }
            app.commit("New scene");
            app.cue(Some(song), Some(&name));
            widgets::start_rename(ui.ctx(), "scene", &name);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let mut add = None;
            widgets::more(ui, "More timeline actions", |ui| {
                if widgets::action(ui, Icon::Tempo, "Add a tempo change at the playhead").clicked() {
                    add = Some(true);
                }
                if widgets::action(ui, Icon::Plus, "Add a row").clicked() {
                    add = Some(false);
                }
            });
            match add {
                Some(true) => {
                    let at = app.engine.shared().beat();
                    let point = TempoPoint { bpm: app.engine.shared().bpm().round(), ..Default::default() };
                    let row = timeline_mut(app, song)
                        .and_then(|t| t.blocks.iter().find(|b| matches!(b.kind, BlockKind::Tempo(_))).map(|b| b.row))
                        .unwrap_or(0);
                    insert(app, song, at, row, BlockKind::Tempo(TempoBlock { points: vec![point] }), 0.0);
                }
                Some(false) => {
                    if let Some(t) = timeline_mut(app, song) {
                        t.rows += 1;
                        app.commit("Add row");
                    }
                }
                None => {}
            }
            ui.add_space(12.0);
            if widgets::icon_button_sized(ui, Icon::Plus, "Zoom in", 28.0, theme::TEXT2).clicked() {
                v.zoom = (v.zoom * 1.25).min(80.0);
            }
            let mut t = ((v.zoom / 3.0).ln() / (80.0f32 / 3.0).ln()).clamp(0.0, 1.0);
            if widgets::slider(ui, &mut t, 80.0).changed() {
                v.zoom = 3.0 * (80.0f32 / 3.0).powf(t);
            }
            if widgets::icon_button_sized(ui, Icon::Minus, "Zoom out", 28.0, theme::TEXT2).clicked() {
                v.zoom = (v.zoom / 1.25).max(3.0);
            }
            ui.add_space(12.0);
            let snaps = [(-1.0, "Bar"), (1.0, "Beat"), (0.5, "1/2 beat"), (0.25, "1/4 beat"), (0.0, "Off")];
            let options: Vec<(u8, String)> =
                snaps.iter().enumerate().map(|(i, s)| (i as u8, s.1.to_string())).collect();
            let mut i = snaps.iter().position(|s| s.0 == v.snap).unwrap_or(1) as u8;
            ui.scope(|ui| {
                if widgets::choose(ui, "snap", &mut i, &options, 104.0) {
                    v.snap = snaps.get(usize::from(i)).map_or(1.0, |s| s.0);
                }
            });
            ui.add_space(4.0);
            widgets::label(ui, "Snap to");
        });
    });
}

/// Adds a block, checking scene cycles.
pub(crate) fn insert(app: &mut App, song: &str, at: f64, row: u32, kind: BlockKind, len: f64) {
    if let (BlockKind::Scene(name), Some(s)) = (&kind, app.project.songs.get(song)) {
        let inside = app.ui.scene.as_deref();
        if inside == Some(name.as_str()) || inside.is_some_and(|cur| s.uses_scene(Some(name), cur)) {
            app.message = Some(format!("{name} can't go inside itself"));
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

pub(crate) fn stem(file: &str) -> String {
    std::path::Path::new(file).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

/// What a flag says.
fn flag_text(kind: &BlockKind) -> String {
    match kind {
        BlockKind::Preset(p) => p.name.clone(),
        BlockKind::Tempo(t) => match (t.points.first(), t.points.last()) {
            (Some(a), Some(b)) if t.points.len() > 1 => format!("{:.0} to {:.0} bpm", a.bpm, b.bpm),
            (Some(a), _) => format!("{:.0} bpm, {}/{}", a.bpm, a.sig[0], a.sig[1]),
            _ => "Tempo".into(),
        },
        _ => String::new(),
    }
}

/// Row tops and heights: rows holding only tempo are short.
fn row_layout(tl: &Timeline, rows: u32, tall: f32) -> Vec<(f32, f32)> {
    let mut y = RULER;
    (0..rows)
        .map(|r| {
            let mut kinds = tl.blocks.iter().filter(|b| b.row == r).peekable();
            let tempo = kinds.peek().is_some()
                && tl.blocks.iter().filter(|b| b.row == r).all(|b| matches!(b.kind, BlockKind::Tempo(_)));
            let h = if tempo { 40.0 } else { tall };
            let out = (y, h);
            y += h;
            out
        })
        .collect()
}

fn lanes(ui: &mut Ui, app: &mut App, v: &mut View, song_name: &str) {
    let Some(song) = app.project.songs.get(song_name).cloned() else { return };
    let scene = app.ui.scene.clone();
    let Some(tl) = song.timeline(scene.as_deref()).cloned() else { return };
    let tempo = tempo_map(app);
    let px = v.zoom;
    let rows = tl.rows.max(tl.blocks.iter().map(|b| b.row + 1).max().unwrap_or(1)).max(1);
    let layout = row_layout(&tl, rows, if scene.is_some() { 64.0 } else { 76.0 });
    let height = layout.last().map_or(RULER, |(y, h)| y + h);
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), height + DROP), Sense::hover());
    let labels = Rect::from_min_size(area.min, vec2(LABELS, height));
    let lanes = Rect::from_min_max(pos2(area.left() + LABELS, area.top()), pos2(area.right(), area.top() + height));
    let p = ui.painter().clone();
    p.line_segment(
        [pos2(area.left(), area.top() + RULER), pos2(area.right(), area.top() + RULER)],
        Stroke::new(1.0, theme::EDGE),
    );
    for (y, h) in &layout {
        let bottom = area.top() + y + h;
        p.line_segment([pos2(area.left(), bottom), pos2(area.right(), bottom)], Stroke::new(1.0, theme::EDGE));
        if *h < 50.0 {
            let at = pos2(labels.left() + 14.0, area.top() + y + h / 2.0);
            theme::text(&p, at, Align2::LEFT_CENTER, "Tempo", 12.0, 400.0, theme::TEXT3);
        }
    }
    let len = song.len(scene.as_deref());
    let beats = (len + 16.0).max(f64::from(lanes.width() / px));
    let playhead = app.engine.shared().beat();
    let grid = v.snap;
    let mut action: Option<(usize, Block)> = None;
    let mut seek = None;
    let mut dropped = None;
    let mut enter = None;
    let row_at = |y: f32| -> u32 { layout.iter().position(|(top, h)| y < top + h).map_or(rows, |r| r as u32) };
    let out = widgets::region(ui, lanes, |ui| {
        egui::ScrollArea::horizontal().id_salt("timeline").show(ui, |ui| {
            let size = vec2(beats as f32 * px, height);
            let (rect, bg) = ui.allocate_exact_size(size, Sense::click());
            let p = ui.painter().clone();
            grid_lines(&p, rect, &tempo, px, beats);
            let ruler = Rect::from_min_size(rect.min, vec2(rect.width(), RULER));
            let ruler_resp = ui.interact(ruler, ui.scope_id().with("ruler"), Sense::click());
            if ruler_resp.clicked()
                && let Some(pos) = ruler_resp.interact_pointer_pos()
            {
                seek = Some(((pos.x - rect.left()) / px).max(0.0) as f64);
            }
            for (i, b) in tl.blocks.iter().enumerate() {
                let Some(&(ry, rh)) = layout.get(b.row as usize) else { continue };
                let top = rect.top() + ry;
                let x = rect.left() + b.at as f32 * px;
                let selected = app.ui.block == Some(i);
                let instant = matches!(b.kind, BlockKind::Preset(_) | BlockKind::Tempo(_));
                let r = if instant {
                    let w = theme::galley(&p, &flag_text(&b.kind), 12.0, 600.0, 240.0).size().x + 36.0;
                    Rect::from_min_size(pos2(x, top + 6.0), vec2(w, 26.0))
                } else {
                    let w = (song.block_len(b) as f32 * px - 2.0).max(14.0);
                    Rect::from_min_size(pos2(x + 1.0, top + 6.0), vec2(w, rh - 12.0))
                };
                if instant {
                    flag(&p, r, top + rh - 6.0, &b.kind, selected);
                } else {
                    block_body(&p, ui.clip_rect(), r, b, selected, app, v, &song, px);
                }
                let resp = ui.interact(r, ui.scope_id().with(("block", i)), Sense::click_and_drag());
                let resizable = matches!(b.kind, BlockKind::Audio(_) | BlockKind::Midi(_));
                let at_edge = |h: Pos2| h.x > r.right() - 8.0;
                if resp.hovered() && resizable && resp.hover_pos().is_some_and(at_edge) {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                }
                if resp.clicked() {
                    app.ui.block = Some(i);
                    v.point = None;
                }
                if resp.double_clicked()
                    && let BlockKind::Scene(s) = &b.kind
                {
                    enter = Some(s.clone());
                }
                if resp.drag_started() {
                    let resize = resizable && resp.interact_pointer_pos().is_some_and(at_edge);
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
                        let start = layout.get(d.row as usize).map_or(0.0, |(y, h)| y + h / 2.0);
                        nb.row = row_at(start + d.delta.y).min(63);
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
                dropped = Some(((*drag).clone(), beat, row_at(pos.y - rect.top()).min(63)));
            }
            let x = rect.left() + playhead as f32 * px;
            p.line_segment([pos2(x, rect.top()), pos2(x, rect.bottom())], Stroke::new(2.0, theme::ACCENT));
            let tri = vec![pos2(x - 6.0, rect.top()), pos2(x + 6.0, rect.top()), pos2(x, rect.top() + 10.0)];
            p.add(Shape::convex_polygon(tri, theme::ACCENT, Stroke::NONE));
        })
    });
    // Below the rows: a new row.
    let zone =
        Rect::from_min_max(pos2(lanes.left(), lanes.bottom() + 7.0), pos2(lanes.right() - 8.0, area.bottom() - 8.0));
    let resp = widgets::region(ui, zone, |ui| {
        widgets::drop_zone(ui, zone.size(), "Drop a clip, patch or scene here to start a new row")
    });
    if let Some(drag) = resp.dnd_release_payload::<Drag>()
        && let Some(pos) = ui.ctx().pointer_interact_pos()
    {
        let beat = snap(grid, &tempo, f64::from((pos.x - lanes.left() + out.state.clamped_offset().x) / px));
        dropped = Some(((*drag).clone(), beat, rows));
    }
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

/// Bars in the ruler and down the rows; beats when there is room.
fn grid_lines(p: &Painter, rect: Rect, tempo: &TempoMap, px: f32, beats: f64) {
    let bar_px = px * bar_len(tempo.sig_at(0.0)) as f32;
    let every = [1, 2, 4, 8, 16, 32].into_iter().find(|n| *n as f32 * bar_px >= 30.0).unwrap_or(64);
    let rows_top = rect.top() + RULER;
    let mut beat = 0.0;
    while beat < beats {
        let x = rect.left() + beat as f32 * px;
        let (bar, b) = tempo.bar_beat(beat);
        if (b - 1.0).abs() < 1e-6 {
            let major = (bar - 1) % every == 0;
            let color = if major { theme::RULER_MAJOR } else { theme::GRID_BAR };
            p.line_segment(
                [pos2(x, rect.top() + if major { 0.0 } else { 14.0 }), pos2(x, rows_top)],
                Stroke::new(1.0, color),
            );
            p.line_segment([pos2(x, rows_top), pos2(x, rect.bottom())], Stroke::new(1.0, theme::GRID_BAR));
            if major {
                let at = pos2(x + 4.0, rect.top() + 7.0);
                theme::text(p, at, Align2::LEFT_TOP, &bar.to_string(), 11.0, 600.0, theme::TEXT3);
            }
        } else if px >= 8.0 {
            p.line_segment([pos2(x, rows_top), pos2(x, rect.bottom())], Stroke::new(1.0, theme::GRID_BEAT));
        }
        beat += 1.0;
    }
}

/// A patch change or a tempo change: a flag on a pole.
fn flag(p: &Painter, r: Rect, bottom: f32, kind: &BlockKind, selected: bool) {
    let sig = theme::block(kind);
    let pole = if selected { theme::ACCENT } else { sig.color };
    p.rect_filled(Rect::from_min_max(pos2(r.left(), r.top()), pos2(r.left() + 2.0, bottom)), 0.0, pole);
    let tab = Rect::from_min_max(pos2(r.left() + 2.0, r.top()), r.max);
    let round = egui::CornerRadius { nw: 0, sw: 0, ne: 6, se: 6 };
    p.rect_filled(tab, round, sig.fill);
    if selected {
        p.rect_stroke(tab, round, Stroke::new(1.5, theme::ACCENT), StrokeKind::Inside);
    }
    let icon = if matches!(kind, BlockKind::Tempo(_)) { Icon::Tempo } else { Icon::Keyboard };
    icons::paint(
        p,
        Rect::from_min_size(pos2(tab.left() + 7.0, tab.center().y - 6.5), Vec2::splat(13.0)),
        icon,
        sig.color,
    );
    theme::text_max(
        p,
        pos2(tab.left() + 26.0, tab.center().y),
        Align2::LEFT_CENTER,
        &flag_text(kind),
        12.0,
        600.0,
        theme::TEXT,
        240.0,
    );
}

/// A clip or a scene: a box as long as it plays.
#[allow(clippy::too_many_arguments)]
fn block_body(
    p: &Painter,
    clip: Rect,
    r: Rect,
    b: &Block,
    selected: bool,
    app: &mut App,
    v: &mut View,
    song: &Song,
    px: f32,
) {
    let sig = theme::block(&b.kind);
    let stroke = if selected { Stroke::new(2.0, theme::ACCENT) } else { Stroke::new(1.0, sig.edge) };
    p.rect(r, 7.0, sig.fill, stroke, StrokeKind::Inside);
    let p = p.with_clip_rect(r.shrink(1.0).intersect(clip));
    let (icon, name) = match &b.kind {
        BlockKind::Audio(a) => (Icon::Audio, stem(&a.file)),
        BlockKind::Midi(m) => (Icon::Midi, stem(&m.file)),
        BlockKind::Scene(s) => (Icon::Scene, s.clone()),
        _ => (Icon::Audio, String::new()),
    };
    icons::paint(&p, Rect::from_min_size(pos2(r.left() + 7.0, r.top() + 5.0), Vec2::splat(12.0)), icon, sig.color);
    let label =
        theme::text(&p, pos2(r.left() + 24.0, r.top() + 11.0), Align2::LEFT_CENTER, &name, 12.0, 600.0, theme::TEXT);
    let looped =
        matches!(&b.kind, BlockKind::Midi(m) if m.looped) || matches!(&b.kind, BlockKind::Audio(a) if a.looped);
    if looped {
        let r = Rect::from_min_size(pos2(label.right() + 6.0, r.top() + 4.5), Vec2::splat(13.0));
        icons::paint(&p, r, Icon::Loop, sig.text);
    }
    let body = Rect::from_min_max(pos2(r.left(), r.top() + 21.0), pos2(r.right(), r.bottom() - 4.0));
    match &b.kind {
        BlockKind::Audio(a) => {
            let len = song.block_len(b);
            if let Some(peaks) = blocks::peaks(app, v, &a.file) {
                let secs = blocks::clip_seconds(app, &a.file).max(0.01);
                let span = len * 60.0 / app.engine.shared().bpm().max(1.0);
                blocks::wave(&p, body, peaks, secs, span, a.looped, sig.color.gamma_multiply(0.75));
            }
        }
        BlockKind::Midi(m) => {
            let full = app.project.root.join(&m.file);
            if let Ok(clip) = app.engine.midi_clip(&full) {
                let len = song.block_len(b);
                blocks::notes(&p, body.shrink2(vec2(0.0, 2.0)), &clip, len, m.looped, sig.text, px);
            }
        }
        BlockKind::Scene(s) => {
            if let Some(t) = song.scenes.get(s) {
                preview(&p, body.shrink2(vec2(8.0, 2.0)), t, song, px);
            }
        }
        _ => {}
    }
}

/// What a scene holds, in miniature: one thin line per row.
pub(crate) fn preview(p: &Painter, r: Rect, t: &Timeline, song: &Song, px: f32) {
    for b in &t.blocks {
        let y = r.top() + b.row as f32 * 9.0;
        if y + 5.0 > r.bottom() {
            continue;
        }
        let x = r.left() + b.at as f32 * px;
        let sig = theme::block(&b.kind);
        match &b.kind {
            BlockKind::Preset(_) => {
                _ = p.rect_filled(Rect::from_min_size(pos2(x, y - 2.0), vec2(3.0, 10.0)), 1.0, sig.color)
            }
            BlockKind::Tempo(_) => {}
            _ => {
                let w = (song.block_len(b) as f32 * px).max(4.0);
                p.rect_filled(Rect::from_min_size(pos2(x, y), vec2(w, 5.0)), 2.0, sig.color.gamma_multiply(0.7));
            }
        }
    }
}

/// A browser item dropped on the timeline.
fn drop(app: &mut App, song: &str, drag: Drag, beat: f64, row: u32, tempo: &TempoMap) {
    let kind = match drag {
        Drag::Preset(name) => (BlockKind::Preset(PresetBlock { name, ..Default::default() }), 0.0),
        Drag::Scene(name) => (BlockKind::Scene(name), 0.0),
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
        Drag::Device(_) | Drag::Song(_) | Drag::Control(_) | Drag::Row(_) => return,
    };
    insert(app, song, beat, row, kind.0, kind.1);
}

/// A clip path inside the project; files from elsewhere are copied into `clips/`.
pub(crate) fn import_clip(app: &App, path: &str) -> Result<String, String> {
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
