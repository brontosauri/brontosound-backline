//! The browser (right panel): the project's songs, patches, scenes and clips, library folders,
//! and devices. Everything here is dragged onto chains, timelines and setlists. A filter keeps
//! the tree: a folder shows when something under it matches.

use crate::icons::{self, Icon};
use crate::theme::Signal;
use crate::widgets::{self, Look};
use crate::{Drag, Services, View, songs, theme};
use backline_app::{App, Page};
use backline_devices::{Entry, Kind};
use backline_model::Preset;
use egui::{Align2, Color32, Frame, Margin, Rect, Response, Sense, Ui, Vec2, pos2, vec2};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use web_time::Instant;

#[derive(Clone, Copy, PartialEq, Eq, Default, Hash)]
pub(crate) enum Filter {
    #[default]
    All,
    Songs,
    Patches,
    Clips,
}

/// What the browser says at the bottom.
pub(crate) enum Footer {
    Hint(&'static str),
    NewSong,
    /// What a click plays, and whether it plays.
    Preview,
}

pub(crate) fn show(ui: &mut Ui, app: &mut App, v: &mut View, services: &Services, footer: Footer) {
    browse(ui.ctx(), app, v);
    egui::Panel::right("browser")
        .default_size(340.0)
        .size_range(260.0..=720.0)
        .resizable(true)
        .show_separator_line(false)
        .frame(Frame::new().inner_margin(Margin { left: 16, ..Margin::ZERO }))
        .show(ui, |ui| {
            let height = ui.available_height();
            widgets::panel().inner_margin(0).show(ui, |ui| {
                ui.set_min_size(vec2(ui.available_width(), height - 2.0));
                ui.spacing_mut().item_spacing.y = 0.0;
                Frame::new().inner_margin(Margin { left: 16, right: 16, top: 16, bottom: 10 }).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 12.0;
                    let mut devices = v.devices;
                    widgets::segmented(ui, &mut devices, &[(false, "Files"), (true, "Devices")], ui.available_width());
                    v.devices = devices;
                    let hint = match (v.devices, v.filter) {
                        (true, _) => "Search devices",
                        (false, Filter::Patches) => "Search patches",
                        (false, Filter::Songs) => "Search songs",
                        (false, Filter::Clips) => "Search clips",
                        (false, Filter::All) => "Search files",
                    };
                    search(ui, &mut v.search, hint);
                    if !v.devices {
                        chips(ui, app, v, services);
                    }
                });
                let foot = if matches!(footer, Footer::Preview) { 84.0 } else { 44.0 };
                let list = (ui.available_height() - foot).max(80.0);
                ui.allocate_ui(vec2(ui.available_width(), list), |ui| {
                    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                        Frame::new().inner_margin(Margin { left: 10, right: 10, top: 2, bottom: 10 }).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.spacing_mut().item_spacing.y = 1.0;
                            if v.devices {
                                devices(ui, app, v);
                            } else {
                                files(ui, app, v);
                            }
                        });
                    });
                });
                let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
                ui.painter().rect_filled(line, 0.0, theme::EDGE);
                Frame::new().inner_margin(Margin::symmetric(16, 10)).show(ui, |ui| match footer {
                    Footer::Hint(text) => _ = widgets::label(ui, text),
                    Footer::NewSong => {
                        if widgets::button(ui, Look::Ghost, Some(Icon::Plus), "New song", 28.0).clicked() {
                            songs::new_song(app, ui.ctx());
                        }
                    }
                    Footer::Preview => preview_footer(ui, v),
                });
            });
        });
    file_keys(ui.ctx(), app, v);
}

/// What the preview plays, then the switch that turns previews on.
fn preview_footer(ui: &mut Ui, v: &mut View) {
    ui.spacing_mut().item_spacing.y = 8.0;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        let (name, status) = match &v.preview {
            Some(p) => {
                let status = match p.loaded() {
                    Some(f) if p.from.is_none() => format!("Loading {:.0}%", f * 100.0),
                    _ => "Playing".into(),
                };
                (p.name.clone(), status)
            }
            None => ("Nothing playing".into(), String::new()),
        };
        let sig = theme::INSTRUMENT;
        widgets::tile(ui, Icon::Keyboard, sig.tile, sig.color, 26.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.add(egui::Label::new(theme::t(name, 13.5, 600.0)).truncate());
            if !status.is_empty() {
                widgets::label(ui, &status);
            }
        });
    });
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        let mut on = v.preview_on;
        if widgets::switch(ui, &mut on, "Preview on click").changed() {
            v.preview_on = on;
        }
        ui.label(theme::t("Preview on click", 13.0, 400.0).color(theme::TEXT2));
    });
}

/// A row of the files as last drawn, top to bottom: the keys move along them.
#[derive(Clone)]
pub(crate) enum Row {
    /// A file: its path and depth.
    File(PathBuf, usize),
    /// A folder: its key, depth, and whether it is open.
    Folder(String, usize, bool),
}

impl Row {
    fn depth(&self) -> usize {
        match self {
            Self::File(_, d) | Self::Folder(_, d, _) => *d,
        }
    }
}

/// The keys move along the files: Up and Down to the row above or below (a patch plays, with
/// previews on), Enter opens a file or opens and closes a folder, Right and Left open and
/// close a folder, Left elsewhere goes to the folder around it.
fn browse(ctx: &egui::Context, app: &mut App, v: &mut View) {
    if app.ui.page != Page::Instruments
        || v.devices
        || ctx.egui_wants_keyboard_input()
        || ctx.any_popup_open()
        || v.deleting.is_some()
    {
        return;
    }
    // Left, Right and Enter are the strip's until something here is selected.
    let mine = v.file.is_some() || v.folder.is_some();
    let file = v.file.clone().or_else(|| if mine { None } else { app.ui.preset.as_ref().map(|n| patch_path(app, n)) });
    let Some(at) = v.rows.iter().position(|r| match r {
        Row::File(p, _) => file.as_ref() == Some(p),
        Row::Folder(k, ..) => v.folder.as_ref() == Some(k),
    }) else {
        return;
    };
    let [up, down, left, right, enter] = ctx.input_mut(|i| {
        let mut key = |k, ours: bool| ours && i.consume_key(egui::Modifiers::NONE, k);
        [
            key(egui::Key::ArrowUp, true),
            key(egui::Key::ArrowDown, true),
            key(egui::Key::ArrowLeft, mine),
            key(egui::Key::ArrowRight, mine),
            key(egui::Key::Enter, mine),
        ]
    });
    let Some(row) = v.rows.get(at).cloned() else { return };
    let deeper = |k: usize| v.rows.get(k).is_some_and(|r| r.depth() > row.depth());
    let to = match &row {
        _ if up => at.checked_sub(1),
        _ if down => Some(at + 1),
        Row::Folder(key, _, open) if enter || (right && !open) || (left && *open) => {
            ctx.data_mut(|d| d.insert_temp(open_id(key), !open));
            None
        }
        Row::Folder(_, _, true) if right => Some(at + 1).filter(|k| deeper(*k)),
        Row::File(path, _) if enter => {
            open(app, v, path);
            None
        }
        _ if left => v.rows.get(..at).and_then(|above| above.iter().rposition(|r| r.depth() < row.depth())),
        _ => None,
    };
    match to.and_then(|k| v.rows.get(k)).cloned() {
        Some(Row::File(p, _)) => land(ctx, app, v, &p),
        Some(Row::Folder(k, ..)) => (v.file, v.folder) = (None, Some(k)),
        None => return,
    }
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique("browser_reveal"), true));
}

/// Where a patch of the show lives.
pub(crate) fn patch_path(app: &App, name: &str) -> PathBuf {
    app.project.root.join("presets").join(format!("{name}.json"))
}

/// The patch of the show a file is, if it is one.
fn show_patch(app: &App, path: &Path) -> Option<String> {
    let name = stem(path);
    (path.parent() == Some(app.project.root.join("presets").as_path()) && app.project.presets.contains_key(&name))
        .then_some(name)
}

pub(crate) fn stem(path: &Path) -> String {
    path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// What a file outside the show adds to it: a patch file's patch, or a sampler preset in a
/// patch of its own.
fn as_patch(path: &Path) -> Option<Preset> {
    if backline_devices::decent::is_preset(&path.file_name()?.to_string_lossy()) {
        let id = backline_devices::decent::id_of(path);
        return Some(Preset { chain: vec![crate::chain::device_slot(&id)], ..Default::default() });
    }
    crate::chain::read_patch(&path.to_string_lossy())
}

/// What a drag out of Files adds to the show as a patch of its own, and its name: a copy of a
/// show patch or a patch file, or a device on its own.
pub(crate) fn as_new_patch(app: &App, d: &Drag) -> Option<(String, Preset)> {
    match d {
        Drag::Preset(n) => Some((n.clone(), app.project.presets.get(n)?.clone())),
        Drag::PatchFile(p) => Some((stem(Path::new(p)), crate::chain::read_patch(p)?)),
        Drag::Device(id) => {
            let name = match id.strip_prefix(backline_devices::decent::ID_PREFIX) {
                Some(path) => stem(Path::new(path)),
                None => backline_devices::info(id).map_or_else(|| id.clone(), |i| i.name.to_string()),
            };
            Some((name, Preset { chain: vec![crate::chain::device_slot(id)], ..Default::default() }))
        }
        _ => None,
    }
}

/// Selects a file; a patch or sampler preset plays a few notes (with previews on).
fn land(ctx: &egui::Context, app: &mut App, v: &mut View, path: &Path) {
    (v.file, v.folder) = (Some(path.to_path_buf()), None);
    if let Some(n) = show_patch(app, path) {
        let p = app.project.presets.get(&n).cloned().unwrap_or_default();
        listen(ctx, app, v, &n, Some(backline_engine::preset_key(&n)), p);
    } else if let Some(p) = as_patch(path) {
        listen(ctx, app, v, &stem(path), None, p);
    }
}

/// Opens a file in the editor: a patch of the show itself, anything else as a copy added to
/// the show.
fn open(app: &mut App, v: &mut View, path: &Path) {
    let name = match show_patch(app, path) {
        Some(n) => n,
        None => match as_patch(path) {
            Some(p) => app.add_patch(&stem(path), p, usize::MAX),
            None => return,
        },
    };
    if app.ui.preset.as_deref() != Some(&name) {
        app.ui.preset = Some(name);
        app.ui.device = None;
        app.sync();
    }
    (v.file, v.folder) = (Some(path.to_path_buf()), None);
    v.layer = None;
    v.pick = None;
}

/// Opens the folders holding the browser's selected file and scrolls to it.
pub(crate) fn reveal(ctx: &egui::Context) {
    ctx.data_mut(|d| {
        d.insert_temp(open_id("project"), true);
        d.insert_temp(open_id("patches"), true);
        d.insert_temp(egui::Id::unique("browser_reveal"), true);
    });
}

/// Whether folder `key` is open.
fn open_id(key: &str) -> egui::Id {
    egui::Id::unique(("browser_open", key))
}

/// Scrolls to the selected row once the keys or a reveal moved to it.
fn reveal_row(ui: &Ui, r: &Response) {
    if ui.data_mut(|d| d.remove_temp::<bool>(egui::Id::unique("browser_reveal"))).is_some() {
        r.scroll_to_me(Some(egui::Align::Center));
    }
}

/// A search field with its icon.
fn search(ui: &mut Ui, text: &mut String, hint: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::hover());
    let id = ui.next_auto_id();
    let focused = ui.memory(|m| m.has_focus(id));
    let p = ui.painter();
    let border = if focused { theme::ACCENT } else { theme::LINE };
    p.rect(rect, 8.0, theme::FIELD, egui::Stroke::new(1.0, border), egui::StrokeKind::Inside);
    icons::paint(
        p,
        Rect::from_min_size(pos2(rect.left() + 10.0, rect.center().y - 8.0), Vec2::splat(16.0)),
        Icon::Search,
        theme::TEXT3,
    );
    let inner = Rect::from_min_max(pos2(rect.left() + 34.0, rect.top()), pos2(rect.right() - 8.0, rect.bottom()));
    ui.put(
        inner,
        egui::TextEdit::singleline(text)
            .id(id)
            .frame(Frame::NONE)
            .hint_text(hint)
            .font(egui::FontId::proportional(13.5))
            .align(egui::Align2::LEFT_CENTER)
            .margin(Margin::ZERO),
    );
}

/// What the files show, then a button that adds a folder.
fn chips(ui: &mut Ui, app: &mut App, v: &mut View, services: &Services) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        for (f, name) in
            [(Filter::All, "All"), (Filter::Patches, "Patches"), (Filter::Songs, "Songs"), (Filter::Clips, "Clips")]
        {
            let on = v.filter == f;
            let g = theme::galley(ui.painter(), name, 13.0, 600.0, 100.0);
            let (rect, resp) = ui.allocate_exact_size(vec2(g.size().x + 22.0, 28.0), Sense::click());
            let p = ui.painter();
            let fill = if on {
                theme::HOVER
            } else if resp.hovered() {
                theme::GHOST_HOVER
            } else {
                Color32::TRANSPARENT
            };
            let edge = if on { theme::FIELD_HOVER } else { theme::LINE };
            p.rect(rect, 14.0, fill, egui::Stroke::new(1.0, edge), egui::StrokeKind::Inside);
            p.galley(rect.center() - g.size() / 2.0, g, if on { theme::TEXT } else { theme::TEXT2 });
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, name));
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                v.filter = f;
            }
        }
        if let Some(pick) = &services.pick_folder {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if widgets::icon_button_sized(ui, Icon::Folder, "Add a folder to Files", 30.0, theme::TEXT2).clicked()
                    && let Some(dir) = pick("Add a folder to Files")
                {
                    app.settings.library_folders.push(dir);
                    app.settings_changed(false);
                }
            });
        }
    });
}

/// One line of the browser. `drag`: it can also be dragged.
#[allow(clippy::too_many_arguments)]
fn row(
    ui: &mut Ui,
    drag: bool,
    depth: usize,
    open: Option<bool>,
    icon: Icon,
    tile: Option<Color32>,
    color: Color32,
    name: &str,
    meta: &str,
    meta_color: Color32,
    bold: bool,
    check: bool,
    on: bool,
) -> Response {
    let sense = if drag { Sense::click_and_drag() } else { Sense::click() };
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 31.0), sense);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, name));
    let p = ui.painter();
    if on {
        p.rect_filled(rect, 8.0, theme::HOVER);
    } else if resp.hovered() {
        p.rect_filled(rect, 8.0, theme::CARD);
    }
    let mut x = rect.left() + 6.0 + depth as f32 * 16.0;
    let y = rect.center().y;
    if let Some(open) = open {
        let icon = if open { Icon::Down } else { Icon::Right };
        icons::paint(p, Rect::from_center_size(pos2(x + 7.0, y), Vec2::splat(14.0)), icon, theme::TEXT3);
    }
    x += 21.0;
    match tile {
        Some(bg) => widgets::paint_tile(p, Rect::from_min_size(pos2(x, y - 11.0), Vec2::splat(22.0)), icon, bg, color),
        None => icons::paint(p, Rect::from_min_size(pos2(x, y - 9.0), Vec2::splat(18.0)), icon, color),
    }
    let label_x = x + 29.0;
    let room = rect.right() - label_x - 8.0;
    let meta_max = if meta.is_empty() { 0.0 } else { (room * 0.55).max(40.0) };
    let meta_color = if on && meta_color == theme::TEXT3 { theme::TEXT2 } else { meta_color };
    let meta_rect =
        theme::text_max(p, pos2(rect.right() - 8.0, y), Align2::RIGHT_CENTER, meta, 12.0, 400.0, meta_color, meta_max);
    let mut right = if meta.is_empty() { rect.right() - 8.0 } else { meta_rect.left() - 8.0 };
    if check {
        icons::paint(p, Rect::from_center_size(pos2(right - 6.0, y), Vec2::splat(12.0)), Icon::Check, theme::READY);
        right -= 18.0;
    }
    let weight = if bold { 650.0 } else { 400.0 };
    theme::text_max(p, pos2(label_x, y), Align2::LEFT_CENTER, name, 14.0, weight, theme::TEXT, right - label_x);
    resp
}

/// A folder row that opens and closes; returns its row and whether it is open.
#[allow(clippy::too_many_arguments)]
fn folder_row(
    ui: &mut Ui,
    v: &mut View,
    key: &str,
    default: bool,
    depth: usize,
    icon: Icon,
    color: Color32,
    name: &str,
    meta: &str,
    bold: bool,
) -> (Response, bool) {
    let id = open_id(key);
    let mut open = ui.data(|d| d.get_temp(id)).unwrap_or(default);
    v.rows.push(Row::Folder(key.to_string(), depth, open));
    let bg = ui.painter().add(egui::Shape::Noop);
    let r = row(ui, false, depth, Some(open), icon, None, color, name, meta, theme::TEXT3, bold, false, false);
    if v.folder.as_deref() == Some(key) {
        // Where the keys are: it looks as if under the pointer.
        ui.painter().set(bg, egui::epaint::RectShape::filled(r.rect, 8.0, theme::CARD));
        reveal_row(ui, &r);
    }
    if r.clicked() {
        open = !open;
        ui.data_mut(|d| d.insert_temp(id, open));
        (v.file, v.folder) = (None, Some(key.to_string()));
    }
    (r, open)
}

/// A row that drags `drag` onto the page. `on`: the selected one.
#[allow(clippy::too_many_arguments)]
fn item(
    ui: &mut Ui,
    depth: usize,
    drag: Drag,
    icon: Icon,
    sig: (Color32, Color32),
    name: &str,
    meta: &str,
    meta_color: Color32,
    check: bool,
    on: bool,
) -> Response {
    // Click and drag on one widget: a row inside a drag source never gets its clicks.
    let r = row(ui, true, depth, None, icon, Some(sig.0), sig.1, name, meta, meta_color, false, check, on);
    if on {
        reveal_row(ui, &r);
    }
    drags(ui, &r, drag, icon, sig, name);
    r
}

/// Dragging `r` drags `drag`; what is dragged follows the pointer.
fn drags(ui: &Ui, r: &Response, drag: Drag, icon: Icon, sig: (Color32, Color32), name: &str) {
    if r.drag_started() {
        egui::DragAndDrop::set_payload(ui.ctx(), drag);
    }
    if r.dragged()
        && let Some(pos) = ui.ctx().pointer_interact_pos()
    {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        let p = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("browser_drag")));
        let g = theme::galley(&p, name, 13.5, 600.0, 260.0);
        let rect = Rect::from_min_size(pos + vec2(12.0, -16.0), vec2(g.size().x + 46.0, 32.0));
        let shadow =
            egui::epaint::Shadow { offset: [0, 10], blur: 24, spread: 0, color: Color32::from_black_alpha(140) };
        p.add(shadow.as_shape(rect, 8.0));
        p.rect(rect, 8.0, theme::CARD, egui::Stroke::new(1.0, theme::LINE), egui::StrokeKind::Inside);
        widgets::paint_tile(&p, Rect::from_min_size(rect.min + vec2(6.0, 5.0), Vec2::splat(22.0)), icon, sig.0, sig.1);
        p.galley(pos2(rect.left() + 36.0, rect.center().y - g.size().y / 2.0), g, theme::TEXT);
    }
}

fn files(ui: &mut Ui, app: &mut App, v: &mut View) {
    v.rows.clear();
    let q = v.search.to_lowercase();
    let hit = |s: &str| q.is_empty() || s.to_lowercase().contains(&q);
    let f = v.filter;
    let shows = |k: Filter| f == Filter::All || f == k;
    let in_setlist: Vec<String> = app.setlist_songs();
    let checks = app.ui.page == Page::Setlists;
    let song_names: Vec<String> = app.project.songs.keys().filter(|n| hit(n)).cloned().collect();
    let patches: Vec<String> = app.project.patch_order().into_iter().filter(|n| hit(n)).collect();
    let clips: Vec<String> = app.clips.iter().filter(|c| hit(c)).cloned().collect();
    let scenes: Vec<String> = if app.ui.page == Page::Songs {
        app.ui
            .song
            .as_ref()
            .and_then(|s| app.project.songs.get(s))
            .map(|s| s.scenes.keys().filter(|n| hit(n)).cloned().collect())
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let name = app.project.name();
    let (_, open) = folder_row(ui, v, "project", true, 0, Icon::Folder, theme::ACCENT, &name, "Project", true);
    if open {
        if shows(Filter::Songs) && (f == Filter::All || !song_names.is_empty()) {
            let open_songs = app.ui.page == Page::Setlists || f == Filter::Songs;
            let count = song_names.len().to_string();
            if folder_row(ui, v, "songs", open_songs, 1, Icon::Folder, theme::TEXT2, "Songs", &count, false).1 {
                for s in &song_names {
                    let len = songs::seconds(app, s).map(widgets::clock).unwrap_or_default();
                    let check = checks && in_setlist.contains(s);
                    let sig = (theme::HOVER, theme::TEMPO.text);
                    item(ui, 2, Drag::Song(s.clone()), Icon::Song, sig, s, &len, theme::TEXT3, check, false);
                }
            }
            if !scenes.is_empty() {
                let count = scenes.len().to_string();
                if folder_row(ui, v, "scenes", true, 1, Icon::Folder, theme::TEXT2, "Scenes", &count, false).1 {
                    for s in &scenes {
                        let sig = (theme::SCENE.tile, theme::SCENE.color);
                        item(ui, 2, Drag::Scene(s.clone()), Icon::Scene, sig, s, "", theme::TEXT3, false, false);
                    }
                }
            }
        }
        if shows(Filter::Patches) && (f == Filter::All || !patches.is_empty()) {
            let meta = format!("In the show · {}", patches.len());
            let default = app.ui.page == Page::Instruments;
            if folder_row(ui, v, "patches", default, 1, Icon::Folder, theme::TEXT2, "Patches", &meta, false).1 {
                for n in &patches {
                    project_patch(ui, app, v, n);
                }
            }
        }
        if shows(Filter::Clips) && (f == Filter::All || !clips.is_empty()) {
            let open_clips = app.ui.page == Page::Songs || f == Filter::Clips;
            let count = clips.len().to_string();
            if folder_row(ui, v, "clips", open_clips, 1, Icon::Folder, theme::TEXT2, "Clips", &count, false).1 {
                for c in &clips {
                    let midi = backline_app::is_midi(c);
                    let (icon, sig, kind) =
                        if midi { (Icon::Midi, theme::MIDI, "MIDI") } else { (Icon::Audio, theme::AUDIO, "Audio") };
                    let name = songs::stem(c);
                    item(
                        ui,
                        2,
                        Drag::Clip(c.clone()),
                        icon,
                        (sig.tile, sig.color),
                        &name,
                        kind,
                        theme::TEXT3,
                        false,
                        false,
                    );
                }
            }
        }
    }
    if open && f != Filter::Songs && f != Filter::Clips {
        project_folders(ui, app, v, &q);
    }
    let mut remove = None;
    for (i, dir) in app.settings.library_folders.clone().into_iter().enumerate() {
        if !has_match(&dir, f, &q, 0) {
            continue;
        }
        let name = dir.file_name().map_or_else(|| dir.display().to_string(), |n| n.to_string_lossy().into_owned());
        let meta = home_relative(&dir);
        let key = dir.display().to_string();
        let (r, open) = folder_row(ui, v, &key, f != Filter::All, 0, Icon::Folder, theme::TEXT2, &name, &meta, true);
        r.context_menu(|ui| {
            ui.set_width(220.0);
            if widgets::action(ui, Icon::Close, "Remove from Files").clicked() {
                remove = Some(i);
            }
        });
        if open {
            library(ui, app, v, &dir, 1, f, &q);
        }
    }
    if let Some(i) = remove
        && i < app.settings.library_folders.len()
    {
        app.settings.library_folders.remove(i);
        app.settings_changed(false);
    }
}

/// Folders of the project folder that hold patch files besides the show's own: part of the
/// library, like the folders added to Files.
fn project_folders(ui: &mut Ui, app: &mut App, v: &mut View, q: &str) {
    const DOCS: [&str; 6] = ["presets", "songs", "audio-players", "midi-players", "setlists", "surfaces"];
    let root = app.project.root.clone();
    if root.as_os_str().is_empty() {
        return;
    }
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(&root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .filter(|p| {
            p.file_name()
                .is_some_and(|n| !n.to_string_lossy().starts_with('.') && !DOCS.contains(&&*n.to_string_lossy()))
        })
        .collect();
    dirs.sort();
    for dir in dirs {
        if !has_match(&dir, Filter::Patches, q, 1) {
            continue;
        }
        let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let key = dir.display().to_string();
        if folder_row(ui, v, &key, false, 1, Icon::Folder, theme::TEXT2, &name, "", false).1 {
            library(ui, app, v, &dir, 2, Filter::Patches, q);
        }
    }
}

/// A patch of the show: a click plays it, a double-click (or Edit) opens it, its menu renames,
/// duplicates or deletes it, drag adds a copy to a chain.
fn project_patch(ui: &mut Ui, app: &mut App, v: &mut View, n: &str) {
    let path = patch_path(app, n);
    v.rows.push(Row::File(path.clone(), 2));
    let (icon, sig) = crate::chain::patch_look(&app.project, n);
    // With nothing selected here, the patch being edited is: its row and its tile are one.
    let editing = v.file.is_none() && v.folder.is_none() && app.ui.preset.as_deref() == Some(n);
    let on = editing || v.file.as_ref() == Some(&path);
    let renaming = ui.data(|d| d.get_temp::<(PathBuf, String, bool)>(rename_id())).filter(|r| r.0 == path);
    let shown = if renaming.is_some() { "" } else { n };
    let r = item(ui, 2, Drag::Preset(n.to_string()), icon, (sig.tile, sig.color), shown, "", theme::TEXT3, false, on);
    if let Some((_, buf, started)) = renaming {
        let at = Rect::from_min_max(pos2(r.rect.left() + 83.0, r.rect.top() + 3.0), r.rect.max - vec2(6.0, 3.0));
        rename_field(ui, app, v, n, at, buf, started);
        return;
    }
    let mut edit = r.double_clicked();
    if r.clicked() && !edit {
        land(ui.ctx(), app, v, &path);
    }
    r.context_menu(|ui| {
        ui.set_width(220.0);
        if widgets::action(ui, Icon::Pencil, "Edit").clicked() {
            edit = true;
        }
        if widgets::action_key(ui, Icon::Pencil, "Rename", "F2", false).clicked() {
            start_rename(ui.ctx(), &path);
        }
        if widgets::action(ui, Icon::Plus, "Duplicate").clicked()
            && let Some(new) = app.duplicate_preset(n)
        {
            v.file = Some(patch_path(app, &new));
        }
        ui.separator();
        if widgets::action_key(ui, Icon::Trash, "Delete", "Del", true).clicked() {
            v.deleting = Some((n.to_string(), None));
        }
    });
    if edit {
        open(app, v, &path);
    }
}

/// "~/Music" for a folder in the home folder.
fn home_relative(dir: &Path) -> String {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    match home.and_then(|h| dir.strip_prefix(&h).ok().map(Path::to_path_buf)) {
        Some(rel) => format!("~/{}", rel.display()),
        None => dir.display().to_string(),
    }
}

/// A patch file in a library folder: JSON outside a project's other document folders.
fn is_patch_file(p: &Path) -> bool {
    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let parent = |p: &Path| p.parent().and_then(|d| d.file_name()).map(|d| d.to_string_lossy().into_owned());
    name.ends_with(".json")
        && name != "project.json"
        && !name.ends_with(".scene.json")
        && !matches!(parent(p).as_deref(), Some("audio-players" | "midi-players" | "setlists" | "surfaces"))
        && p.parent().and_then(parent).as_deref() != Some("songs")
}

fn shows(f: Filter, path: &Path, name: &str) -> bool {
    match f {
        Filter::All => true,
        Filter::Patches => backline_devices::decent::is_preset(name) || is_patch_file(path),
        Filter::Clips => backline_app::is_clip(name),
        Filter::Songs => false,
    }
}

/// Something worked out from the disk, and when.
type Cache<K, V> = RefCell<HashMap<K, (V, Instant)>>;

thread_local! {
    /// (folder, filter, search) → whether something under it shows.
    static MATCHES: Cache<(PathBuf, Filter, String), bool> = RefCell::new(HashMap::new());
    /// Patch file → its look.
    static LOOKS: Cache<PathBuf, Option<(Icon, Signal)>> = RefCell::new(HashMap::new());
}

/// Whether anything under `dir` shows with filter `f` and search `q`. Looked up again every few
/// seconds.
fn has_match(dir: &Path, f: Filter, q: &str, depth: usize) -> bool {
    if f == Filter::All && q.is_empty() {
        return true;
    }
    if f == Filter::Songs || depth > 5 {
        return false;
    }
    let key = (dir.to_path_buf(), f, q.to_string());
    if let Some((found, at)) = MATCHES.with(|m| m.borrow().get(&key).copied())
        && at.elapsed().as_secs() < 3
    {
        return found;
    }
    let found = std::fs::read_dir(dir).into_iter().flatten().flatten().any(|e| {
        let p = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            return false;
        }
        if p.is_dir() {
            return has_match(&p, f, q, depth + 1);
        }
        if backline_devices::decent::is_library(&name) && matches!(f, Filter::All | Filter::Patches) {
            return backline_devices::decent::in_library(&p)
                .iter()
                .any(|x| q.is_empty() || x.to_string_lossy().to_lowercase().contains(q));
        }
        shows(f, &p, &name) && (q.is_empty() || name.to_lowercase().contains(q))
    });
    MATCHES.with(|m| m.borrow_mut().insert(key, (found, Instant::now())));
    found
}

/// A patch file's icon and colors; `None` when it isn't a patch.
fn file_look(path: &Path) -> Option<(Icon, Signal)> {
    if let Some((look, at)) = LOOKS.with(|m| m.borrow().get(path).copied())
        && at.elapsed().as_secs() < 3
    {
        return look;
    }
    let look = crate::chain::read_patch(&path.to_string_lossy()).map(|p| crate::chain::preset_look(&p));
    LOOKS.with(|m| m.borrow_mut().insert(path.to_path_buf(), (look, Instant::now())));
    look
}

/// Files of a library folder: clips drag into songs; patches and Decent Sampler presets onto
/// chains and the patch strip.
fn library(ui: &mut Ui, app: &mut App, v: &mut View, dir: &Path, depth: usize, f: Filter, q: &str) {
    let hit = |s: &str| q.is_empty() || s.to_lowercase().contains(q);
    let mut entries: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if name.starts_with('.') {
            continue;
        }
        if p.is_dir() && depth < 5 {
            if !has_match(&p, f, q, depth) {
                continue;
            }
            let key = p.display().to_string();
            if folder_row(ui, v, &key, false, depth, Icon::Folder, theme::TEXT2, &name, "", false).1 {
                library(ui, app, v, &p, depth + 1, f, q);
            }
        } else if backline_devices::decent::is_preset(&name) && hit(&name) && shows(f, &p, &name) {
            preset_row(ui, app, v, depth, &p);
        } else if backline_devices::decent::is_library(&name) && matches!(f, Filter::All | Filter::Patches) {
            let key = p.display().to_string();
            if folder_row(ui, v, &key, false, depth, Icon::Folder, theme::TEXT2, &name, "", false).1 {
                for preset in backline_devices::decent::in_library(&p) {
                    let shown = preset.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    if hit(&shown) {
                        preset_row(ui, app, v, depth + 1, &preset);
                    }
                }
            }
        } else if backline_app::is_clip(&name) && hit(&name) && shows(f, &p, &name) {
            let midi = backline_app::is_midi(&name);
            let (icon, sig) = if midi { (Icon::Midi, theme::MIDI) } else { (Icon::Audio, theme::AUDIO) };
            let on = v.file.as_ref() == Some(&p);
            let drag = Drag::Clip(p.to_string_lossy().into_owned());
            v.rows.push(Row::File(p.clone(), depth));
            if item(ui, depth, drag, icon, (sig.tile, sig.color), &name, "", theme::TEXT3, false, on).clicked() {
                (v.file, v.folder) = (Some(p.clone()), None);
            }
        } else if is_patch_file(&p)
            && hit(&name)
            && let Some((icon, sig)) = file_look(&p)
        {
            let drag = Drag::PatchFile(p.to_string_lossy().into_owned());
            external_row(ui, app, v, depth, &p, drag, icon, sig, "");
        }
    }
}

/// What a patch row's rename holds: (file, typed name, whether the field had focus yet).
fn rename_id() -> egui::Id {
    egui::Id::unique("file_rename")
}

/// A patch row's name turns into a field.
fn start_rename(ctx: &egui::Context, path: &Path) {
    ctx.data_mut(|d| d.insert_temp(rename_id(), (path.to_path_buf(), stem(path), false)));
}

/// A file outside the show: a click plays it, a double-click (or its menu) copies it into the
/// show and opens the copy, drag adds a copy to the show or a chain.
#[allow(clippy::too_many_arguments)]
fn external_row(
    ui: &mut Ui,
    app: &mut App,
    v: &mut View,
    depth: usize,
    path: &Path,
    drag: Drag,
    icon: Icon,
    sig: Signal,
    meta: &str,
) {
    v.rows.push(Row::File(path.to_path_buf(), depth));
    let on = v.file.as_deref() == Some(path);
    let r = item(ui, depth, drag, icon, (sig.tile, sig.color), &stem(path), meta, theme::TEXT3, false, on);
    let mut copy = r.double_clicked();
    if r.clicked() && !copy {
        land(ui.ctx(), app, v, path);
    }
    r.context_menu(|ui| {
        ui.set_width(220.0);
        if widgets::action(ui, Icon::Plus, "Copy to project").clicked() {
            copy = true;
        }
    });
    if copy {
        open(app, v, path);
    }
}

/// A show patch's name as a field over its row: Enter or clicking away renames it, Esc keeps
/// the old name, a taken name is outlined in red and not used.
fn rename_field(ui: &mut Ui, app: &mut App, v: &mut View, old: &str, at: Rect, mut buf: String, started: bool) {
    let new = buf.trim().to_string();
    let taken = new != old && app.project.presets.contains_key(&new);
    let bad = taken || !backline_model::valid_name(&new);
    let field = egui::TextEdit::singleline(&mut buf)
        .frame(Frame::new().fill(theme::FIELD).corner_radius(6).inner_margin(Margin::symmetric(5, 3)))
        .font(egui::FontId::proportional(14.0));
    let r = widgets::region(ui, at, |ui| ui.add_sized(at.size(), field));
    ui.painter().rect_stroke(
        r.rect,
        6.0,
        egui::Stroke::new(1.0, if bad { theme::PROBLEM } else { theme::ACCENT }),
        egui::StrokeKind::Inside,
    );
    if taken {
        r.clone().on_hover_text(format!("{new} is taken"));
    }
    if !started {
        r.request_focus();
        if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), r.id) {
            let all = egui::text::CCursorRange::two(
                egui::text::CCursor::new(0),
                egui::text::CCursor::new(buf.chars().count()),
            );
            state.cursor.set_char_range(Some(all));
            state.store(ui.ctx(), r.id);
        }
    }
    let (enter, esc) = ui.input(|i| (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape)));
    let done = started && (!r.has_focus() || enter || esc);
    if !done || (enter && bad) {
        if done {
            r.request_focus();
        }
        ui.data_mut(|d| d.insert_temp(rename_id(), (patch_path(app, old), buf, true)));
        return;
    }
    ui.data_mut(|d| d.remove::<(PathBuf, String, bool)>(rename_id()));
    if esc || bad || new == old {
        return;
    }
    match app.rename_preset(old, &new) {
        Ok(()) => v.file = Some(patch_path(app, &new)),
        Err(e) => app.message = Some(e),
    }
}

/// F2 renames the show patch selected in Files, Del deletes it (after asking).
fn file_keys(ctx: &egui::Context, app: &mut App, v: &mut View) {
    if app.ui.page != Page::Instruments || ctx.egui_wants_keyboard_input() || v.deleting.is_some() {
        return;
    }
    let Some((path, name)) = v.file.clone().and_then(|f| show_patch(app, &f).map(|n| (f, n))) else { return };
    let (f2, del) = ctx.input(|i| {
        (i.key_pressed(egui::Key::F2), i.key_pressed(egui::Key::Delete) || i.key_pressed(egui::Key::Backspace))
    });
    if f2 {
        start_rename(ctx, &path);
    }
    if del {
        v.deleting = Some((name, None));
    }
}

/// A Decent Sampler preset: an instrument to drag onto a chain; a click plays it.
fn preset_row(ui: &mut Ui, app: &mut App, v: &mut View, depth: usize, path: &Path) {
    let id = backline_devices::decent::id_of(path);
    let meta = match &v.preview {
        Some(p) if p.key.is_none() && p.waits.contains(&id) => match p.loaded() {
            Some(f) => format!("Loading {:.0}%", f * 100.0),
            None => "Ready".into(),
        },
        _ => String::new(),
    };
    external_row(ui, app, v, depth, path, Drag::Device(id), Icon::Keyboard, theme::INSTRUMENT, &meta);
}

/// What the browser plays when a file is clicked: a patch of the show through its own instance
/// (the one the keyboards play), anything else on its own.
pub(crate) struct Preview {
    /// Shown in the footer.
    name: String,
    /// The show patch's instance; `None`: the browser's own.
    key: Option<String>,
    /// Sampler presets to wait for.
    waits: Vec<String>,
    asked: f64,
    /// When its notes began: once its samples were in.
    from: Option<f64>,
    sent: usize,
    released: bool,
}

impl Preview {
    /// How much of its samples are in, 0..1, while some are still loading.
    fn loaded(&self) -> Option<f32> {
        let (mut total, mut loading) = (0, 0);
        for id in &self.waits {
            let s = backline_devices::decent::samples(id);
            (total, loading) = (total + s.total, loading + s.loading);
        }
        (loading > 0).then(|| (total - loading) as f32 / total.max(1) as f32)
    }

    fn send(&self, app: &App, msg: [u8; 3]) {
        match &self.key {
            Some(k) => app.engine.midi(k, msg),
            None => app.engine.preview_midi(msg),
        }
    }
}

/// What a preview plays: (seconds, note), then holds.
const PHRASE: [(f64, u8); 5] = [(0.0, 48), (0.12, 60), (0.24, 64), (0.36, 67), (0.48, 72)];
const HOLD: f64 = 1.8;
/// Seconds left to ring before the preview instance goes.
const TAIL: f64 = 6.0;
/// Longest wait for samples.
const WAIT: f64 = 20.0;

/// Plays the phrase through instance `through`, or `patch` on its own (when previews are on).
/// The preview before it stops.
fn listen(ctx: &egui::Context, app: &mut App, v: &mut View, name: &str, through: Option<String>, patch: Preset) {
    if !v.preview_on {
        return;
    }
    stop(app, v);
    let mut waits = Vec::new();
    backline_model::walk(&patch.chain, &mut |s| {
        waits.extend(s.plugin().filter(|p| p.starts_with(backline_devices::decent::ID_PREFIX)).map(String::from));
    });
    if through.is_none() {
        app.engine.preview(&app.project, &app.settings, Some(patch));
    }
    let asked = ctx.input(|i| i.time);
    v.preview = Some(Preview { name: name.into(), key: through, waits, asked, from: None, sent: 0, released: false });
}

fn stop(app: &mut App, v: &mut View) {
    let Some(p) = v.preview.take() else { return };
    if !p.released {
        for (_, note) in PHRASE.iter().take(p.sent) {
            p.send(app, [0x80, *note, 0]);
        }
    }
    if p.key.is_none() {
        app.engine.preview(&app.project, &app.settings, None);
    }
}

/// Plays the preview on (call once per frame).
pub(crate) fn preview(ctx: &egui::Context, app: &mut App, v: &mut View) {
    let now = ctx.input(|i| i.time);
    let Some(p) = &mut v.preview else { return };
    if p.from.is_none() {
        if p.loaded().is_none() {
            p.from = Some(now);
        } else if now - p.asked > WAIT {
            (p.from, p.sent, p.released) = (Some(now - HOLD), PHRASE.len(), true);
        }
    }
    if let Some(from) = p.from {
        let t = now - from;
        while let Some((at, note)) = PHRASE.get(p.sent)
            && *at <= t
        {
            p.send(app, [0x90, *note, 96]);
            p.sent += 1;
        }
        if !p.released && t >= HOLD {
            for (_, note) in PHRASE {
                p.send(app, [0x80, note, 0]);
            }
            p.released = true;
        }
        if t >= HOLD + TAIL {
            if p.key.is_none() {
                app.engine.preview(&app.project, &app.settings, None);
            }
            v.preview = None;
            return;
        }
    }
    ctx.request_repaint_after(std::time::Duration::from_millis(15));
}

fn devices(ui: &mut Ui, app: &mut App, v: &mut View) {
    let q = v.search.to_lowercase();
    let hit = |s: &str| q.is_empty() || s.to_lowercase().contains(&q);
    let mut all = backline_devices::builtins();
    all.extend(backline_devices::external());
    for (kind, title) in
        [(Kind::Instrument, "Instruments"), (Kind::MidiEffect, "MIDI effects"), (Kind::AudioEffect, "Audio effects")]
    {
        let entries: Vec<&Entry> = all.iter().filter(|e| e.kind == kind && hit(&e.name)).collect();
        if entries.is_empty() {
            continue;
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            ui.label(theme::t(title, 12.5, 600.0).color(theme::TEXT3));
        });
        ui.add_space(4.0);
        let sig = theme::kind(Some(kind));
        let icon = match kind {
            Kind::Instrument => Icon::Keyboard,
            Kind::MidiEffect => Icon::Midi,
            Kind::AudioEffect => Icon::Audio,
        };
        for e in entries {
            let tag = if e.format == "Built-in" { "" } else { e.format };
            let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click_and_drag());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &e.name));
            let p = ui.painter();
            if resp.hovered() {
                p.rect_filled(rect, 8.0, theme::CARD);
            }
            let tile = Rect::from_min_size(pos2(rect.left() + 8.0, rect.center().y - 13.0), Vec2::splat(26.0));
            widgets::paint_tile(p, tile, icon, sig.tile, sig.color);
            let t = theme::text(
                p,
                pos2(rect.right() - 8.0, rect.center().y),
                Align2::RIGHT_CENTER,
                tag,
                11.5,
                400.0,
                theme::TEXT3,
            );
            let at = pos2(tile.right() + 10.0, rect.center().y);
            theme::text_max(p, at, Align2::LEFT_CENTER, &e.name, 13.5, 400.0, theme::TEXT, t.left() - at.x - 8.0);
            drags(ui, &resp, Drag::Device(e.id.clone()), icon, (sig.tile, sig.color), &e.name);
            // A double-click (or the menu) makes a patch of it.
            let mut add = resp.double_clicked();
            resp.context_menu(|ui| {
                ui.set_width(220.0);
                if widgets::action(ui, Icon::Plus, "Add to project").clicked() {
                    add = true;
                }
            });
            if add {
                let p = Preset { chain: vec![crate::chain::device_slot(&e.id)], ..Default::default() };
                app.add_patch(&e.name, p, usize::MAX);
                (v.layer, v.pick) = (None, None);
            }
        }
    }
    scan(ui, app, v);
}

/// Looks for installed plug-ins on a background thread.
pub(crate) fn scan(ui: &mut Ui, app: &mut App, v: &mut View) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        ui.add_space(10.0);
        let scanning = v.scanning.is_some();
        let text = if scanning { "Scanning…" } else { "Scan for plug-ins" };
        if ui.add_enabled_ui(!scanning, |ui| widgets::ghost(ui, Some(Icon::Refresh), text)).inner.clicked() {
            let (tx, rx) = std::sync::mpsc::channel();
            let folders = app.settings.plugin_folders.clone();
            let _ = std::thread::Builder::new().name("plugin-scan".into()).spawn(move || {
                let _ = tx.send(backline_devices::scan(&folders));
            });
            v.scanning = Some(rx);
        }
        if let Some(rx) = &v.scanning
            && rx.try_recv().is_ok()
        {
            v.scanning = None;
            app.sync();
        }
    }
    #[cfg(target_arch = "wasm32")]
    let _ = (ui, app, v);
}
