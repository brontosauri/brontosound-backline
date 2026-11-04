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

/// Where Play starts on the editing pages.
#[derive(Clone, Copy, PartialEq, Default)]
pub(crate) enum PlayFrom {
    /// Where the playhead stopped, on the grid.
    Playhead,
    /// The last selected block.
    Selection,
    /// Where the timeline was last clicked.
    #[default]
    LastStart,
}

/// A block being moved or resized.
pub(crate) struct BlockDrag {
    index: usize,
    at: f64,
    len: f64,
    resize: bool,
    /// Where the pointer was pressed.
    origin: Pos2,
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
                    let kind = BlockKind::Tempo(TempoBlock { points: vec![point] });
                    insert(app, song, Block { row, at, len: 0.0, kind }, &[]);
                }
                Some(false) => {
                    if let Some(t) = timeline_mut(app, song) {
                        t.rows += 1;
                        app.commit("Add row");
                    }
                }
                None => {}
            }
            ui.add_space(8.0);
            if widgets::icon_button_sized(ui, Icon::Plus, "Zoom in", 28.0, theme::TEXT2).clicked() {
                v.zoom = (v.zoom * 1.25).min(80.0);
            }
            let mut t = ((v.zoom / 3.0).ln() / (80.0f32 / 3.0).ln()).clamp(0.0, 1.0);
            if widgets::slider(ui, &mut t, 64.0).changed() {
                v.zoom = 3.0 * (80.0f32 / 3.0).powf(t);
            }
            if widgets::icon_button_sized(ui, Icon::Minus, "Zoom out", 28.0, theme::TEXT2).clicked() {
                v.zoom = (v.zoom / 1.25).max(3.0);
            }
            ui.add_space(8.0);
            let snaps = [(-1.0, "Bar"), (1.0, "Beat"), (0.5, "1/2 beat"), (0.25, "1/4 beat"), (0.0, "Off")];
            let options: Vec<(u8, String)> =
                snaps.iter().enumerate().map(|(i, s)| (i as u8, s.1.to_string())).collect();
            let mut i = snaps.iter().position(|s| s.0 == v.snap).unwrap_or(1) as u8;
            if widgets::choose(ui, "snap", &mut i, &options, 94.0) {
                v.snap = snaps.get(usize::from(i)).map_or(1.0, |s| s.0);
            }
            widgets::label(ui, "Snap to");
            ui.add_space(8.0);
            let froms = [
                (PlayFrom::Playhead, "Playhead"),
                (PlayFrom::Selection, "Selection"),
                (PlayFrom::LastStart, "Last start"),
            ];
            let options: Vec<(PlayFrom, String)> = froms.iter().map(|(f, l)| (*f, l.to_string())).collect();
            widgets::choose(ui, "play_from", &mut v.play_from, &options, 102.0);
            widgets::label(ui, "Play from");
            ui.add_space(12.0);
            // The scene tabs get what is left, and scroll when there are many.
            egui::ScrollArea::horizontal()
                .id_salt("scene_tabs")
                .auto_shrink([false, true])
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .show(ui, |ui| {
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| scene_tabs(ui, app, song));
                });
        });
    });
}

/// Main, then a tab per scene, then a new scene.
fn scene_tabs(ui: &mut Ui, app: &mut App, song: &str) {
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
    if widgets::icon_button_sized(ui, Icon::Plus, "New scene", 30.0, theme::TEXT2).clicked() {
        let name = unique_name("Scene", |n| scenes.iter().any(|s| s == n));
        if let Some(s) = app.project.songs.get_mut(song) {
            s.scenes.insert(name.clone(), Timeline::default());
        }
        app.commit("New scene");
        app.cue(Some(song), Some(&name));
        widgets::start_rename(ui.ctx(), "scene", &name);
    }
}

/// Adds `block`, checking scene cycles. `rows` moves the timeline's other blocks to make room.
pub(crate) fn insert(app: &mut App, song: &str, block: Block, rows: &[u32]) {
    if let (BlockKind::Scene(name), Some(s)) = (&block.kind, app.project.songs.get(song)) {
        let inside = app.ui.scene.as_deref();
        if inside == Some(name.as_str()) || inside.is_some_and(|cur| s.uses_scene(Some(name), cur)) {
            app.message = Some(format!("{name} can't go inside itself"));
            return;
        }
    }
    let Some(t) = timeline_mut(app, song) else { return };
    for (b, row) in t.blocks.iter_mut().zip(rows) {
        b.row = *row;
    }
    t.rows = t.rows.max(block.row + 1);
    t.blocks.push(Block { at: block.at.max(0.0), ..block });
    let i = t.blocks.len() - 1;
    app.ui.block = Some(i);
    app.commit("Add block");
}

/// `beat` on the nearest line of `grid` (beats; negative: a bar; 0: off).
fn snap(grid: f64, tempo: &TempoMap, beat: f64) -> f64 {
    snap_by(grid, tempo, beat, f64::round)
}

/// `beat` on the line of `grid` at or before it.
pub(crate) fn snap_down(grid: f64, tempo: &TempoMap, beat: f64) -> f64 {
    snap_by(grid, tempo, beat, |x| (x + 1e-9).floor())
}

fn snap_by(grid: f64, tempo: &TempoMap, beat: f64, round: fn(f64) -> f64) -> f64 {
    let grid = if grid < 0.0 { bar_len(tempo.sig_at(beat)) } else { grid };
    if grid <= 0.0 { beat.max(0.0) } else { (round(beat / grid) * grid).max(0.0) }
}

/// "Bar 5", "Bar 5.3" or "Bar 5.3.2" (sixteenths), as fine as `grid`; with the time when off.
fn position(tempo: &TempoMap, beat: f64, grid: f64) -> String {
    let (bar, b) = tempo.bar_beat(beat + 1e-9);
    let n = b.floor() as i64;
    if grid < 0.0 {
        format!("Bar {bar}")
    } else if grid >= 1.0 {
        format!("Bar {bar}.{n}")
    } else if grid > 0.0 {
        format!("Bar {bar}.{n}.{}", (b.fract() * 4.0 + 1e-6).floor() as i64 + 1)
    } else {
        format!("Bar {bar}.{n} · {}", widgets::clock(tempo.seconds_at(beat)))
    }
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
            let h = if tempo_lane(tl.blocks.iter(), r) { 40.0 } else { tall };
            let out = (y, h);
            y += h;
            out
        })
        .collect()
}

/// Whether row `r` holds only tempo changes: the Tempo lane, short and closed to other blocks.
fn tempo_lane<'a>(blocks: impl Iterator<Item = &'a Block>, r: u32) -> bool {
    let mut on = blocks.filter(|b| b.row == r).peekable();
    on.peek().is_some() && on.all(|b| matches!(b.kind, BlockKind::Tempo(_)))
}

/// Rows to show: at least `tl.rows`, and always an empty one at the bottom.
fn shown_rows(tl: &Timeline) -> u32 {
    tl.blocks.iter().map(|b| b.row + 2).max().unwrap_or(1).max(tl.rows).clamp(1, 64)
}

/// The row at `y` from the top of the lanes; below the last, the next one.
fn row_at(layout: &[(f32, f32)], y: f32) -> u32 {
    layout.iter().position(|(top, h)| y < top + h).unwrap_or(layout.len()) as u32
}

fn is_flag(kind: &BlockKind) -> bool {
    matches!(kind, BlockKind::Preset(_) | BlockKind::Tempo(_))
}

/// Where a block draws in a row at `top`: clips and scenes as long as they play, flags as wide
/// as their text.
fn block_rect(p: &Painter, b: &Block, song: &Song, left: f32, top: f32, height: f32, px: f32) -> Rect {
    let x = left + b.at as f32 * px;
    if is_flag(&b.kind) {
        let w = theme::galley(p, &flag_text(&b.kind), 12.0, 600.0, 240.0).size().x + 36.0;
        Rect::from_min_size(pos2(x, top + 6.0), vec2(w, 26.0))
    } else {
        let w = (song.block_len(b) as f32 * px - 2.0).max(14.0);
        Rect::from_min_size(pos2(x + 1.0, top + 6.0), vec2(w, height - 12.0))
    }
}

/// Rows for blocks spanning `spans` (row, start, end) once a block lands on `new`: the blocks it
/// overlaps move to the lane `below`, pushing what they overlap there in turn.
fn make_room(spans: &[(u32, f64, f64)], new: (u32, f64, f64), below: impl Fn(u32) -> Option<u32>) -> Vec<u32> {
    let mut rows: Vec<u32> = spans.iter().map(|s| s.0).collect();
    let mut queue = vec![(usize::MAX, new)];
    while let Some((pusher, (row, a, b))) = queue.pop() {
        let Some(next) = below(row) else { continue };
        for (i, (r, s)) in rows.iter_mut().zip(spans).enumerate() {
            if i != pusher && *r == row && s.1 < b && a < s.2 {
                *r = next;
                queue.push((i, (next, s.1, s.2)));
            }
        }
    }
    rows
}

fn lanes(ui: &mut Ui, app: &mut App, v: &mut View, song_name: &str) {
    let Some(song) = app.project.songs.get(song_name).cloned() else { return };
    let scene = app.ui.scene.clone();
    let Some(tl) = song.timeline(scene.as_deref()).cloned() else { return };
    if let Some(b) = app.ui.block.and_then(|i| tl.blocks.get(i)) {
        v.picked = Some(b.at);
    }
    let tempo = tempo_map(app);
    let (px, grid) = (v.zoom, v.snap);
    let tall = if scene.is_some() { 64.0 } else { 76.0 };
    let width = ui.available_width();
    let origin = ui.cursor().min;
    let p = ui.painter().clone();

    // A block of this timeline or a browser item being dragged over the lanes shows where it
    // would land; what it overlaps there moves down a lane. Release does what the preview shows.
    let base = row_layout(&tl, shown_rows(&tl), tall);
    let bottom = origin.y + base.last().map_or(RULER, |(y, h)| y + h);
    let over = Rect::from_min_max(pos2(origin.x + LABELS, origin.y), pos2(origin.x + width, bottom));
    let pointer = ui.ctx().pointer_interact_pos();
    if !ui.input(|i| i.pointer.any_down() || i.pointer.any_released()) {
        v.drag = None;
    }
    let mut moving: Option<(Option<usize>, Block)> = None;
    if let Some(d) = &v.drag
        && let Some(b) = tl.blocks.get(d.index)
        && let Some(pos) = pointer
    {
        let dx = f64::from((pos.x - d.origin.x) / px);
        let mut nb = b.clone();
        if d.resize {
            nb.len = (snap(grid, &tempo, d.at + d.len + dx) - d.at).max(0.25);
        } else {
            nb.at = snap(grid, &tempo, d.at + dx);
            nb.row = row_at(&base, pos.y - origin.y).min(63);
        }
        moving = Some((Some(d.index), nb));
    } else if let Some(drag) = egui::DragAndDrop::payload::<Drag>(ui.ctx())
        && ui.rect_contains_pointer(over)
        && let Some(pos) = pointer
    {
        let at = snap(grid, &tempo, f64::from((pos.x - over.left() + v.scroll) / px));
        moving = new_block(app, &drag, row_at(&base, pos.y - origin.y).min(63), at, &tempo).map(|g| (None, g));
    }
    let mut shown = tl.clone();
    if let Some((index, nb)) = &mut moving {
        let others = || tl.blocks.iter().enumerate().filter(|(i, _)| Some(*i) != *index).map(|(_, b)| b);
        let open = |r: u32| !tempo_lane(others(), r);
        if let (BlockKind::Tempo(_), Some(b)) = (&nb.kind, index.and_then(|i| tl.blocks.get(i))) {
            nb.row = b.row;
        } else {
            nb.row = (nb.row..64).find(|r| open(*r)).unwrap_or(nb.row);
            let span = |b: &Block| (b.row, b.at, f64::from(block_rect(&p, b, &song, 0.0, 0.0, tall, px).right() / px));
            let spans: Vec<_> = tl
                .blocks
                .iter()
                .enumerate()
                .map(|(i, b)| if Some(i) == *index { (u32::MAX, 0.0, 0.0) } else { span(b) })
                .collect();
            let below = |r: u32| (r + 1..64).find(|x| open(*x));
            for (b, row) in shown.blocks.iter_mut().zip(make_room(&spans, span(nb), below)) {
                b.row = row;
            }
        }
        match index.and_then(|i| shown.blocks.get_mut(i)) {
            Some(b) => *b = nb.clone(),
            None => shown.blocks.push(nb.clone()),
        }
    }

    let layout = row_layout(&shown, shown_rows(&shown), tall);
    let height = layout.last().map_or(RULER, |(y, h)| y + h);
    let (area, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let labels = Rect::from_min_size(area.min, vec2(LABELS, height));
    let lanes = Rect::from_min_max(pos2(area.left() + LABELS, area.top()), area.max);
    p.line_segment(
        [pos2(area.left(), area.top() + RULER), pos2(area.right(), area.top() + RULER)],
        Stroke::new(1.0, theme::EDGE),
    );
    for (i, (y, h)) in layout.iter().enumerate() {
        let bottom = area.top() + y + h;
        if i + 1 < layout.len() {
            p.line_segment([pos2(area.left(), bottom), pos2(area.right(), bottom)], Stroke::new(1.0, theme::EDGE));
        }
        if *h < 50.0 {
            let at = pos2(labels.left() + 14.0, area.top() + y + h / 2.0);
            theme::text(&p, at, Align2::LEFT_CENTER, "Tempo", 12.0, 400.0, theme::TEXT3);
        }
    }
    let len = song.len(scene.as_deref());
    let beats = (len + 16.0).max(f64::from(lanes.width() / px));
    let playhead = app.engine.shared().beat();
    let start = match v.play_from {
        PlayFrom::Playhead => None,
        PlayFrom::Selection => Some(v.picked.unwrap_or(0.0)),
        PlayFrom::LastStart => Some(v.start),
    };
    let mut stopped = None;
    let mut seek = None;
    let mut enter = None;
    let out = widgets::region(ui, lanes, |ui| {
        egui::ScrollArea::horizontal().id_salt("timeline").show(ui, |ui| {
            let size = vec2(beats as f32 * px, height);
            let (rect, bg) = ui.allocate_exact_size(size, Sense::click());
            let p = ui.painter().clone();
            grid_lines(&p, rect, &tempo, px, beats);
            let at_x = |x: f32| snap(grid, &tempo, f64::from((x - rect.left()) / px));
            let ruler = Rect::from_min_size(rect.min, vec2(rect.width(), RULER));
            let ruler_resp = ui.interact(ruler, ui.scope_id().with("ruler"), Sense::click());
            let hover = ruler_resp.hover_pos().map(|pos| at_x(pos.x));
            if ruler_resp.clicked()
                && let Some(pos) = ruler_resp.interact_pointer_pos()
            {
                seek = Some(at_x(pos.x));
            }
            ruler_resp.on_hover_cursor(egui::CursorIcon::Crosshair);
            for (i, b) in tl.blocks.iter().enumerate() {
                let b = shown.blocks.get(i).unwrap_or(b);
                let Some(&(ry, rh)) = layout.get(b.row as usize) else { continue };
                // Blocks glide to a new row; the one being dragged follows the pointer.
                let held = v.drag.as_ref().is_some_and(|d| d.index == i);
                let id = egui::Id::unique(("block_y", song_name, &scene, i));
                let top = rect.top() + ui.ctx().animate_value_with_time(id, ry, if held { 0.0 } else { 0.15 });
                let selected = app.ui.block == Some(i);
                let r = block_rect(&p, b, &song, rect.left(), top, rh, px);
                if is_flag(&b.kind) {
                    flag(&p, r, top + rh - 6.0, &b.kind, look(app, &b.kind), selected);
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
                if resp.drag_started()
                    && let Some(origin) = ui.input(|i| i.pointer.press_origin()).or(resp.interact_pointer_pos())
                {
                    let resize = resizable && at_edge(origin);
                    v.drag = Some(BlockDrag { index: i, at: b.at, len: b.len, resize, origin });
                    app.ui.block = Some(i);
                }
                if resp.drag_stopped() {
                    stopped = Some(i);
                }
            }
            if let Some((None, g)) = &moving
                && let Some(&(ry, rh)) = layout.get(g.row as usize)
            {
                let mut gp = p.clone();
                gp.multiply_opacity(0.5);
                let top = rect.top() + ry;
                let r = block_rect(&gp, g, &song, rect.left(), top, rh, px);
                if is_flag(&g.kind) {
                    flag(&gp, r, top + rh - 6.0, &g.kind, look(app, &g.kind), false);
                } else {
                    block_body(&gp, ui.clip_rect(), r, g, false, app, v, &song, px);
                }
            }
            if let Some(pos) = bg.interact_pointer_pos().filter(|_| bg.clicked()) {
                app.ui.block = None;
                if pos.y < rect.top() + RULER {
                    seek = Some(at_x(pos.x));
                }
            }
            // Where Play starts, as an outline under the playhead.
            if let Some(s) = start {
                let x = rect.left() + s as f32 * px;
                let tri =
                    vec![pos2(x - 5.5, rect.top() + 1.0), pos2(x + 5.5, rect.top() + 1.0), pos2(x, rect.top() + 9.5)];
                p.add(Shape::closed_line(tri, Stroke::new(1.5, theme::ACCENT)));
            }
            let x = rect.left() + playhead as f32 * px;
            p.line_segment([pos2(x, rect.top()), pos2(x, rect.bottom())], Stroke::new(2.0, theme::ACCENT));
            let tri = vec![pos2(x - 6.0, rect.top()), pos2(x + 6.0, rect.top()), pos2(x, rect.top() + 10.0)];
            p.add(Shape::convex_polygon(tri, theme::ACCENT, Stroke::NONE));
            if let Some(h) = hover {
                let x = rect.left() + h as f32 * px;
                widgets::cursor(&p, x, rect.top(), rect.bottom(), &position(&tempo, h, grid), ui.clip_rect());
            }
        })
    });
    v.scroll = out.state.clamped_offset().x;
    match moving {
        Some((None, g))
            if ui.input(|i| i.pointer.any_released())
                && egui::DragAndDrop::take_payload::<Drag>(ui.ctx()).is_some() =>
        {
            let rows: Vec<u32> = shown.blocks.iter().map(|b| b.row).collect();
            drop(app, song_name, g, &rows);
        }
        Some((Some(i), _)) if stopped == Some(i) => {
            v.drag = None;
            if shown.blocks != tl.blocks
                && let Some(t) = timeline_mut(app, song_name)
            {
                t.blocks = shown.blocks;
                app.commit("Move block");
            }
        }
        _ => {}
    }
    if stopped.is_some() {
        v.drag = None;
    }
    if let Some(beat) = seek {
        app.engine.seek(beat);
        v.start = beat;
    }
    if let Some(s) = enter {
        app.cue(Some(song_name), Some(&s));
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

/// A block's icon and colors; a patch change takes its patch's.
fn look(app: &App, kind: &BlockKind) -> (Icon, theme::Signal) {
    match kind {
        BlockKind::Preset(p) => crate::chain::patch_look(&app.project, &p.name),
        kind => (Icon::Tempo, theme::block(kind)),
    }
}

/// A patch change or a tempo change: a flag on a pole.
fn flag(p: &Painter, r: Rect, bottom: f32, kind: &BlockKind, (icon, sig): (Icon, theme::Signal), selected: bool) {
    let pole = if selected { theme::ACCENT } else { sig.color };
    p.rect_filled(Rect::from_min_max(pos2(r.left(), r.top()), pos2(r.left() + 2.0, bottom)), 0.0, pole);
    let tab = Rect::from_min_max(pos2(r.left() + 2.0, r.top()), r.max);
    let round = egui::CornerRadius { nw: 0, sw: 0, ne: 6, se: 6 };
    p.rect_filled(tab, round, sig.fill);
    if selected {
        p.rect_stroke(tab, round, Stroke::new(1.5, theme::ACCENT), StrokeKind::Inside);
    }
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

/// The block a browser item makes. Clips keep the path they were dragged from.
fn new_block(app: &mut App, drag: &Drag, row: u32, at: f64, tempo: &TempoMap) -> Option<Block> {
    let (kind, len) = match drag {
        Drag::Preset(name) => {
            let mut pb = PresetBlock { name: name.clone(), ..Default::default() };
            blocks::fit(app, &mut pb);
            (BlockKind::Preset(pb), 0.0)
        }
        Drag::Scene(name) => (BlockKind::Scene(name.clone()), 0.0),
        Drag::Clip(path) => {
            let full = app.project.root.join(path);
            if backline_app::is_midi(path) {
                let beats = app.engine.midi_clip(&full).map_or(4.0, |c| c.beats);
                let bar = bar_len(tempo.sig_at(at));
                let player = app
                    .project
                    .midi_players
                    .iter()
                    .find(|(_, m)| m.instrument.is_some())
                    .map_or_else(|| backline_model::DEFAULT.to_string(), |(n, _)| n.clone());
                (
                    BlockKind::Midi(MidiBlock { file: path.clone(), player, ..Default::default() }),
                    ((beats / bar).ceil().max(1.0)) * bar,
                )
            } else {
                let secs = app.engine.audio_clip(&full).map_or(4.0, |c| c.seconds());
                (
                    BlockKind::Audio(AudioBlock { file: path.clone(), ..Default::default() }),
                    secs * tempo.bpm_at(at) / 60.0,
                )
            }
        }
        Drag::Device(_) | Drag::Song(_) | Drag::Control(_) | Drag::Row(_) | Drag::PatchFile(_) | Drag::Tile(_) => {
            return None;
        }
    };
    Some(Block { row, at, len, kind })
}

/// Puts a browser item down; `rows` moves other blocks out of its way. Clips from outside the
/// project are copied in.
fn drop(app: &mut App, song: &str, mut block: Block, rows: &[u32]) {
    if let BlockKind::Audio(AudioBlock { file, .. }) | BlockKind::Midi(MidiBlock { file, .. }) = &mut block.kind {
        match import_clip(app, file) {
            Ok(rel) => *file = rel,
            Err(e) => {
                app.message = Some(e);
                return;
            }
        }
    }
    insert(app, song, block, rows);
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
