//! Songs: the page, its transport and scene tabs. The timeline is in `timeline.rs`, the selected
//! block's editor in `blocks.rs`.

use crate::actions::{self, Cmd};
use crate::icons::{self, Icon};
use crate::menus::{self, Menu, Row, item};
use crate::timeline::{self, Pane};
use crate::widgets::{self, Look};
use crate::{Drag, Services, View, blocks, browser, playing, theme};
use backline_app::App;
use backline_model::{Block, BlockKind, MidiBlock, PresetBlock, Song, TempoMap, Timeline, flatten, unique_name};
use egui::{Align, Align2, Frame, Layout, Margin, Rect, Sense, Stroke, Ui, Vec2, pos2, vec2};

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

/// A new song, opened with its name ready to type.
pub(crate) fn new_song(app: &mut App, ctx: &egui::Context) {
    let name = app.new_song();
    app.set_page(backline_app::Page::Songs);
    widgets::start_rename(ctx, "song", &name);
}

pub fn show(ui: &mut Ui, app: &mut App, v: &mut View, services: &Services) {
    browser::show(ui, app, v, services, browser::Footer::Preview);
    let open = app.ui.open.clone().filter(|s| app.project.songs.contains_key(s));
    if open.is_none() && app.ui.open.is_some() {
        app.close_song();
    }
    drop_song(ui, app, v);
    let Some(song) = open else {
        blank(ui, app);
        return;
    };
    if app.ui.scene.as_ref().is_some_and(|s| !app.project.songs.get(&song).is_some_and(|x| x.scenes.contains_key(s))) {
        app.ui.scene = None;
    }
    actions::keys(ui.ctx(), app, v, services);
    ui.spacing_mut().item_spacing.y = 12.0;
    header(ui, app, v, &song);
    let room = ui.available_height();
    let lanes = rows_shown(app, v);
    let wanted = 52.0 + 40.0 + lanes + 2.0;
    let least = 52.0 + 40.0 + if v.fit.touch { 84.0 } else { 72.0 } + 2.0;
    let editor = if v.fit.touch { 218.0 } else { 130.0 };
    let height =
        if v.tl.editor_hidden { room } else { v.tl.height.unwrap_or(wanted).clamp(least, (room - editor).max(least)) };
    timeline_panel(ui, app, v, services, &song, height);
    if !v.tl.editor_hidden {
        split(ui, v, height);
        blocks::editor(ui, app, v, services, &song);
    }
}

/// The empty page: nothing is picked for you.
fn blank(ui: &mut Ui, app: &mut App) {
    let none = app.project.songs.is_empty();
    ui.with_layout(Layout::top_down(Align::Center), |ui| {
        ui.add_space((ui.available_height() / 2.0 - 110.0).max(40.0));
        ui.spacing_mut().item_spacing.y = 16.0;
        let sig = theme::TEMPO;
        widgets::tile(ui, Icon::Song, sig.tile, sig.text, 40.0);
        ui.vertical_centered(|ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.label(theme::tw(if none { "No songs yet" } else { "No song open" }, 20.0, 700.0, 92.0));
            if !none {
                ui.horizontal(|ui| {
                    let g = theme::galley(ui.painter(), "Pick one in Files", 13.0, 400.0, 300.0);
                    let width = g.size().x + 22.0;
                    ui.add_space((ui.available_width() - width) / 2.0);
                    let (r, _) = ui.allocate_exact_size(vec2(width, 20.0), Sense::hover());
                    let p = ui.painter();
                    p.galley(pos2(r.left(), r.center().y - g.size().y / 2.0), g, theme::TEXT2);
                    let arrow = Rect::from_center_size(pos2(r.right() - 8.0, r.center().y), Vec2::splat(16.0));
                    icons::paint(p, arrow, Icon::Arrow, theme::TEXT2);
                });
            }
        });
        if widgets::button(ui, Look::Secondary, Some(Icon::Plus), "New song", 36.0).clicked() {
            new_song(app, ui.ctx());
        }
    });
}

/// A song dropped on the page opens; one from another folder is copied in first.
fn drop_song(ui: &Ui, app: &mut App, v: &mut View) {
    if !ui.input(|i| i.pointer.any_released()) || !ui.rect_contains_pointer(ui.max_rect()) {
        return;
    }
    let is_song = egui::DragAndDrop::payload::<Drag>(ui.ctx())
        .is_some_and(|d| matches!(*d, Drag::Song(_) | Drag::FolderSong(..)));
    if !is_song {
        return;
    }
    match egui::DragAndDrop::take_payload::<Drag>(ui.ctx()).as_deref() {
        Some(Drag::Song(n)) => actions::files(ui.ctx(), app, v, Cmd::OpenSong(n.clone())),
        Some(Drag::FolderSong(dir, n)) => {
            actions::files(ui.ctx(), app, v, Cmd::ImportSong(dir.clone(), n.clone()));
        }
        _ => {}
    }
}

/// Lanes' height for the timeline as it stands.
fn rows_shown(app: &App, v: &View) -> f32 {
    let rows = actions::timeline(app).map_or(4, |t| t.blocks.iter().map(|b| b.row + 2).max().unwrap_or(1).max(t.rows));
    let lane = if v.fit.touch { 84.0 } else { 72.0 };
    rows.clamp(1, 8) as f32 * lane
}

/// The handle between the timeline and the editor.
fn split(ui: &mut Ui, v: &mut View, height: f32) {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 4.0), Sense::drag());
    let hit = ui.interact(r.expand2(vec2(0.0, 6.0)), resp.id.with("hit"), Sense::drag());
    if hit.dragged() {
        v.tl.height = Some(height + hit.drag_delta().y);
    }
    if hit.hovered() || hit.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
        ui.painter().rect_filled(r.shrink2(vec2(r.width() / 2.0 - 20.0, 1.0)), 1.0, theme::DASH_STRONG);
    }
    ui.add_space(-8.0);
}

/// The transport: back to start, play, stop, loop. Its buttons grow on touch.
fn transport(ui: &mut Ui, app: &mut App, v: &mut View) {
    let size = if v.fit.touch { 44.0 } else { 36.0 };
    ui.spacing_mut().item_spacing.x = 2.0;
    if widgets::icon_button_sized(ui, Icon::Start, "Back to start", size, theme::TEXT2).clicked() {
        app.engine.seek(0.0);
        v.start = 0.0;
    }
    let (icon, tip) = if playing(app) { (Icon::Pause, "Pause") } else { (Icon::Play, "Play") };
    if widgets::icon_button_sized(ui, icon, tip, size, theme::TEXT).clicked() {
        crate::toggle_play(app, v);
    }
    if widgets::icon_button_sized(ui, Icon::Stop, "Stop", size, theme::TEXT2).clicked() {
        app.engine.stop();
        app.engine.seek(0.0);
    }
    let color = if app.ui.looping { theme::ACCENT } else { theme::TEXT2 };
    if widgets::icon_button_sized(ui, Icon::Loop, "Loop", size, color).clicked() {
        app.ui.looping = !app.ui.looping;
        app.apply_loop();
    }
}

/// Bar, time / length, tempo and meter at the playhead. Read-only: tempo lives on tempo changes.
/// `short`: the bar alone.
fn readout(ui: &mut Ui, app: &App, height: f32, short: bool) {
    let sh = app.engine.shared();
    let map = tempo_map(app);
    let beat = sh.beat();
    let (bar, b) = map.bar_beat(beat);
    let sig = sh.sig();
    let len =
        app.ui.song.as_ref().and_then(|s| app.project.songs.get(s)).map_or(0.0, |s| s.len(app.ui.scene.as_deref()));
    let mut parts: Vec<(&str, String, String)> = vec![
        ("Bar", format!("{bar}.{}", b.floor() as i64), String::new()),
        ("", widgets::clock(map.seconds_at(beat)), format!("/ {}", widgets::clock(map.seconds_at(len)))),
        ("", format!("{:.0}", sh.bpm()), "bpm".into()),
        ("", format!("{}/{}", sig[0], sig[1]), String::new()),
    ];
    if short {
        parts.truncate(1);
    }
    let p = ui.painter().clone();
    let widths: Vec<f32> = parts
        .iter()
        .enumerate()
        .map(|(i, (pre, value, post))| {
            let pre = if pre.is_empty() { 0.0 } else { theme::galley(&p, pre, 12.0, 400.0, 99.0).size().x + 5.0 };
            let post = if post.is_empty() { 0.0 } else { theme::galley(&p, post, 12.0, 400.0, 99.0).size().x + 5.0 };
            let min = if i == 0 { 34.0 } else { 0.0 };
            pre + theme::galley(&p, value, 17.0, 600.0, 99.0).size().x.max(min) + post + 26.0
        })
        .collect();
    let (rect, _) = ui.allocate_exact_size(vec2(widths.iter().sum(), height), Sense::hover());
    p.rect_filled(rect, 9.0, theme::FIELD);
    let mut x = rect.left();
    let y = rect.center().y;
    for (i, ((pre, value, post), w)) in parts.iter().zip(&widths).enumerate() {
        if i > 0 {
            p.line_segment([pos2(x, y - 10.0), pos2(x, y + 10.0)], Stroke::new(1.0, theme::EDGE));
        }
        let mut cx = x + 13.0;
        if !pre.is_empty() {
            cx = theme::text(&p, pos2(cx, y + 1.0), Align2::LEFT_CENTER, pre, 12.0, 400.0, theme::TEXT3).right() + 5.0;
        }
        cx = theme::text(&p, pos2(cx, y), Align2::LEFT_CENTER, value, 17.0, 600.0, theme::TEXT).right() + 5.0;
        if !post.is_empty() {
            theme::text(&p, pos2(cx, y + 1.0), Align2::LEFT_CENTER, post, 12.0, 400.0, theme::TEXT3);
        }
        x += w;
    }
}

/// The song's title (double-click renames it), the transport, and what else the song can do. On
/// a phone the transport takes a row of its own.
fn header(ui: &mut Ui, app: &mut App, v: &mut View, song: &str) {
    let tall = if v.fit.touch { 48.0 } else { 44.0 };
    let phone = ui.available_width() < 640.0;
    let height = if v.fit.touch { 44.0 } else { 36.0 };
    ui.horizontal(|ui| {
        ui.set_min_height(tall);
        ui.spacing_mut().item_spacing.x = 14.0;
        title(ui, app, song);
        if !phone {
            ui.horizontal(|ui| transport(ui, app, v));
            readout(ui, app, height, false);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let more = widgets::icon_button_sized(ui, Icon::More, "More for this song", height, theme::TEXT2);
            if more.clicked() {
                v.menu = Some(Menu::new(more.rect.left_bottom() + vec2(-190.0, 4.0), 230.0, song_rows(app, song)));
            }
            if v.fit.narrow && widgets::button(ui, Look::Secondary, Some(Icon::Folder), "Files", height).clicked() {
                v.files_open = !v.files_open;
            }
        });
    });
    if phone {
        ui.horizontal(|ui| {
            transport(ui, app, v);
            ui.add_space(6.0);
            readout(ui, app, height, true);
        });
    }
}

fn title(ui: &mut Ui, app: &mut App, song: &str) {
    if widgets::renaming(ui.ctx(), "song") {
        if let Some(new) = widgets::editable_title(ui, "song", song, 22.0) {
            app.message = app.rename_song(song, &new).err();
        }
        return;
    }
    let r = ui.add(egui::Label::new(theme::tw(song, 24.0, 700.0, 92.0)).sense(Sense::click()).truncate());
    if r.double_clicked() {
        widgets::start_rename(ui.ctx(), "song", song);
    }
}

fn song_rows(app: &App, song: &str) -> Vec<Row> {
    let lists: Vec<Row> = app
        .project
        .setlists
        .keys()
        .map(|l| item(Icon::List, l, Cmd::ToSetlist(l.clone(), song.to_string())).row())
        .collect();
    let mut rows = vec![
        item(Icon::Pencil, "Rename", Cmd::RenameSong(song.to_string())).row(),
        item(Icon::Duplicate, "Duplicate", Cmd::DuplicateSong(song.to_string())).row(),
    ];
    if !lists.is_empty() {
        rows.push(menus::sub(Icon::List, "Add to setlist", lists).row());
    }
    rows.push(item(Icon::Search, "Show in Files", Cmd::ShowSong(song.to_string())).row());
    rows.push(item(Icon::Close, "Close song", Cmd::CloseSong).row());
    rows.push(Row::Sep);
    rows.push(item(Icon::Trash, "Delete", Cmd::DeleteSong(song.to_string())).danger().row());
    rows
}

fn timeline_panel(ui: &mut Ui, app: &mut App, v: &mut View, services: &Services, song: &str, height: f32) {
    Frame::new().fill(theme::PANEL).stroke(Stroke::new(1.0, theme::EDGE)).corner_radius(14).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 0.0;
        let bar = tab_bar(ui, app, v, song);
        timeline::show(ui, app, v, services, song, (height - bar - 2.0).max(60.0));
    });
}

/// Height of the tab bar.
const TABS: f32 = 52.0;

/// Scene tabs: they read as tabs of the timeline under them, the open one joined to it. Grid, zoom
/// and what else concerns the timeline sit on the same strip.
fn tab_bar(ui: &mut Ui, app: &mut App, v: &mut View, song: &str) -> f32 {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), TABS), Sense::hover());
    let round = egui::CornerRadius { nw: 14, ne: 14, sw: 0, se: 0 };
    ui.painter().rect_filled(rect, round, theme::GROUND_DEEP);
    let line_y = rect.bottom() - 0.5;
    ui.painter().line_segment([pos2(rect.left(), line_y), pos2(rect.right(), line_y)], Stroke::new(1.0, theme::EDGE));
    let inner = rect.shrink2(vec2(10.0, 0.0));
    let tools_w = tools_width(ui, app, v);
    let tools = Rect::from_min_max(pos2((inner.right() - tools_w).max(inner.left()), inner.top()), inner.max);
    let tabs = Rect::from_min_max(pos2(inner.left(), rect.top() + 8.0), pos2(tools.left() - 8.0, rect.bottom()));
    widgets::region(ui, tools, |ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.set_height(TABS);
            bar_tools(ui, app, v);
        });
    });
    widgets::region(ui, tabs, |ui| {
        egui::ScrollArea::horizontal()
            .id_salt("scene_tabs")
            .auto_shrink([false, true])
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| {
                ui.with_layout(Layout::left_to_right(Align::Max), |ui| {
                    ui.set_height(tabs.height());
                    scene_tabs(ui, app, v, song);
                });
            });
    });
    TABS
}

/// What the tools leave the tabs: the more scenes, the fewer tools.
fn tools_width(ui: &Ui, app: &App, v: &View) -> f32 {
    let w = ui.available_width();
    let scenes = app.ui.open.as_ref().and_then(|s| app.project.songs.get(s)).map_or(0, |s| s.scenes.len());
    let tabs = 150.0 + scenes as f32 * 100.0 + if app.ui.scene.is_some() { 140.0 } else { 0.0 };
    if v.fit.touch { 150.0 } else { (w - tabs).clamp(40.0, 540.0) }
}

/// The timeline's controls, right to left.
fn bar_tools(ui: &mut Ui, app: &mut App, v: &mut View) {
    ui.spacing_mut().item_spacing.x = 6.0;
    let more = widgets::icon_button(ui, Icon::More, "More for this timeline");
    if more.clicked() {
        v.menu = Some(timeline::more_menu(app, more.rect.left_bottom() + vec2(-200.0, 4.0)));
    }
    if v.fit.touch {
        let on = v.tl.select_mode;
        let look = if on { Look::Raised } else { Look::Secondary };
        if widgets::button(ui, look, None, "Select", 36.0).clicked() {
            v.tl.select_mode = !on;
        }
        return;
    }
    if ui.available_width() > 110.0 {
        if widgets::icon_button_sized(ui, Icon::Plus, "Zoom in", 28.0, theme::TEXT2).clicked() {
            v.tl.zoom = (v.tl.zoom * 1.25).min(timeline::MAX_ZOOM);
        }
        if ui.available_width() > 450.0 {
            let span = timeline::MAX_ZOOM / timeline::MIN_ZOOM;
            let mut t = ((v.tl.zoom / timeline::MIN_ZOOM).ln() / span.ln()).clamp(0.0, 1.0);
            if widgets::slider(ui, &mut t, 52.0).changed() {
                v.tl.zoom = timeline::MIN_ZOOM * span.powf(t);
            }
        }
        if widgets::icon_button_sized(ui, Icon::Minus, "Zoom out", 28.0, theme::TEXT2).clicked() {
            v.tl.zoom = (v.tl.zoom / 1.25).max(timeline::MIN_ZOOM);
        }
    }
    if ui.available_width() > 92.0 {
        let snaps = [(-1.0, "Bar"), (1.0, "Beat"), (0.5, "1/2 beat"), (0.25, "1/4 beat"), (0.0, "Off")];
        let options: Vec<(u8, String)> = snaps.iter().enumerate().map(|(i, s)| (i as u8, s.1.to_string())).collect();
        let shown = if v.tl.snap_on { v.tl.snap } else { 0.0 };
        let mut i = snaps.iter().position(|s| s.0 == shown).unwrap_or(1) as u8;
        if widgets::choose(ui, "snap", &mut i, &options, 88.0) {
            v.tl.snap = snaps.get(usize::from(i)).map_or(1.0, |s| s.0);
            v.tl.snap_on = true;
        }
        if ui.available_width() > 120.0 {
            widgets::label(ui, "Snap to");
        }
    }
    if ui.available_width() > 104.0 {
        let froms =
            [(PlayFrom::Playhead, "Playhead"), (PlayFrom::Selection, "Selection"), (PlayFrom::LastStart, "Last start")];
        let options: Vec<(PlayFrom, String)> = froms.iter().map(|(f, l)| (*f, l.to_string())).collect();
        widgets::choose(ui, "play_from", &mut v.play_from, &options, 100.0);
        if ui.available_width() > 60.0 {
            widgets::label(ui, "Play from");
        }
    }
}

/// One tab: it sits on the strip, and the open one joins the timeline under it.
fn tab(ui: &mut Ui, on: bool, icon: Option<Icon>, text: &str) -> egui::Response {
    let weight = if on { 650.0 } else { 600.0 };
    let g = theme::galley(ui.painter(), text, 13.0, weight, 200.0);
    let icon_w = if icon.is_some() { 21.0 } else { 0.0 };
    let height = if widgets::touch(ui.ctx()) { 44.0 } else { 38.0 };
    let (rect, resp) = ui.allocate_exact_size(vec2(g.size().x + icon_w + 28.0, height), Sense::click());
    let p = ui.painter();
    let round = egui::CornerRadius { nw: 9, ne: 9, sw: 0, se: 0 };
    if on {
        p.rect_filled(rect, round, theme::PANEL);
        let edge = Stroke::new(1.0, theme::EDGE);
        let (l, r, t, b) = (rect.left(), rect.right(), rect.top(), rect.bottom());
        p.line_segment([pos2(l + 0.5, t + 9.0), pos2(l + 0.5, b)], edge);
        p.line_segment([pos2(r - 0.5, t + 9.0), pos2(r - 0.5, b)], edge);
        p.line_segment([pos2(l + 9.0, t + 0.5), pos2(r - 9.0, t + 0.5)], edge);
    } else if resp.hovered() {
        p.rect_filled(rect.shrink2(vec2(2.0, 0.0)), round, theme::NAV_HOVER);
    }
    let mut x = rect.left() + 14.0;
    if let Some(icon) = icon {
        let r = Rect::from_min_size(pos2(x, rect.center().y - 7.0), Vec2::splat(14.0));
        icons::paint(p, r, icon, theme::SCENE.color);
        x += icon_w;
    }
    let color = if on || resp.hovered() { theme::TEXT } else { theme::TEXT2 };
    p.galley(pos2(x, rect.center().y - g.size().y / 2.0), g, color);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, on, text));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Main, then a tab per scene, then a new scene; right-click a scene for what else it can do.
fn scene_tabs(ui: &mut Ui, app: &mut App, v: &mut View, song: &str) {
    ui.spacing_mut().item_spacing.x = 2.0;
    if tab(ui, app.ui.scene.is_none(), None, "Main").clicked() {
        app.cue(Some(song), None);
    }
    let scenes: Vec<String> =
        app.project.songs.get(song).map(|s| s.scenes.keys().cloned().collect()).unwrap_or_default();
    for s in &scenes {
        if v.tl.rename_tab.as_deref() == Some(s) {
            rename_tab(ui, app, v, s);
            continue;
        }
        let r = tab(ui, app.ui.scene.as_ref() == Some(s), Some(Icon::Scene), s);
        if r.double_clicked() {
            v.tl.rename_tab = Some(s.clone());
        } else if r.clicked() {
            app.cue(Some(song), Some(s));
        }
        if r.secondary_clicked()
            && let Some(pos) = ui.ctx().pointer_interact_pos()
        {
            let rows = vec![
                item(Icon::Open, "Open", Cmd::OpenScene(s.clone())).row(),
                item(Icon::Pencil, "Rename", Cmd::RenameScene(s.clone())).row(),
                item(Icon::Duplicate, "Duplicate", Cmd::DuplicateScene(s.clone())).row(),
                actions::loop_scene_row(app, s),
                Row::Sep,
                item(Icon::Trash, "Delete", Cmd::DeleteScene(s.clone())).danger().row(),
            ];
            v.menu = Some(Menu::new(pos, 200.0, rows));
        }
    }
    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
        if widgets::icon_button_sized(ui, Icon::Plus, "New scene", 30.0, theme::TEXT2).clicked() {
            let name = unique_name("Scene", |n| scenes.iter().any(|s| s == n));
            if let Some(s) = app.project.songs.get_mut(song) {
                s.scenes.insert(name.clone(), Timeline::default());
            }
            app.commit("New scene");
            app.cue(Some(song), Some(&name));
            v.tl.rename_tab = Some(name);
        }
        if let Some(text) = scene_uses(app, song) {
            widgets::chip(ui, &text, theme::HOVER, theme::TEXT2);
        }
    });
}

/// A scene's name as a field on its tab.
fn rename_tab(ui: &mut Ui, app: &mut App, v: &mut View, old: &str) {
    let id = egui::Id::unique(("rename_tab", old));
    let started: bool = ui.data(|d| d.get_temp(id.with("on"))).unwrap_or(false);
    let mut buf: String = ui.data(|d| d.get_temp(id)).unwrap_or_else(|| old.to_string());
    let r = ui.add_sized(
        [120.0, 30.0],
        egui::TextEdit::singleline(&mut buf)
            .id(id.with("field"))
            .frame(
                Frame::new()
                    .fill(theme::FIELD)
                    .stroke(Stroke::new(1.0, theme::ACCENT))
                    .corner_radius(6)
                    .inner_margin(Margin::symmetric(6, 4)),
            )
            .font(egui::FontId::proportional(13.0)),
    );
    if !started {
        r.request_focus();
    }
    let done = started && !r.has_focus();
    if !done {
        ui.data_mut(|d| {
            d.insert_temp(id, buf);
            d.insert_temp(id.with("on"), true);
        });
        return;
    }
    ui.data_mut(|d| {
        d.remove::<String>(id);
        d.remove::<bool>(id.with("on"));
    });
    v.tl.rename_tab = None;
    let new = buf.trim();
    if new != old && !ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        app.message = actions::rename_scene(app, old, new).err();
    }
}

/// Where the open scene plays in the song: "Used at bars 5 and 13".
fn scene_uses(app: &App, song: &str) -> Option<String> {
    let scene = app.ui.scene.as_ref()?;
    let s = app.project.songs.get(song)?;
    let tempo = s.tempo_map(None).unwrap_or_default();
    let bars: Vec<String> = s.scene_starts(scene).iter().map(|b| tempo.bar_beat(*b).0.to_string()).collect();
    Some(match bars.as_slice() {
        [] => "Not in the song yet".into(),
        [one] => format!("Used at bar {one}"),
        many => format!("Used at bars {}", crate::list_names(many)),
    })
}

pub(crate) fn stem(file: &str) -> String {
    std::path::Path::new(file).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The block a browser item makes at `at`. Clips keep the path they were dragged from.
pub(crate) fn new_block(app: &mut App, drag: &Drag, at: f64, tempo: &TempoMap) -> Option<Block> {
    match drag {
        Drag::Preset(name) => {
            let mut pb = PresetBlock { name: name.clone(), ..Default::default() };
            blocks::fit(app, &mut pb);
            Some(Block::new(0, at, 0.0, BlockKind::Preset(pb)))
        }
        Drag::Scene(name) => Some(Block::new(0, at, 0.0, BlockKind::Scene(name.clone()))),
        Drag::Clip(path) => Some(actions::clip_block(app, path, at, tempo)),
        _ => None,
    }
}

/// Puts a browser item down. Clips from outside the project are copied in.
pub(crate) fn drop_block(app: &mut App, v: &mut View, mut block: Block) {
    if let BlockKind::Audio(backline_model::AudioBlock { file, .. }) | BlockKind::Midi(MidiBlock { file, .. }) =
        &mut block.kind
    {
        match import_clip(app, file) {
            Ok(rel) => *file = rel,
            Err(e) => {
                app.message = Some(e);
                return;
            }
        }
    }
    let map = tempo_map(app);
    actions::detect_tempo(app, &mut block, &map);
    let (at, row) = (block.at, block.row);
    let b = Block { at: 0.0, row: 0, ..block };
    if let Some(added) = actions::edit(app, v, "Add block", "added", |s, sc| s.paste(sc, &[b], at, Some(row))) {
        app.ui.blocks = added;
        v.tl.pane = Pane::Timeline;
    }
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

#[cfg(test)]
#[path = "songs_tests.rs"]
mod tests;
