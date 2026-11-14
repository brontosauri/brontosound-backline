//! The browser (right panel): the project's songs, patches, scenes and clips, library folders,
//! and devices. Everything here is dragged onto chains, timelines and setlists. A filter keeps
//! the tree: a folder shows when something under it matches. Each section keeps its own Files.
//! Folders added to Files are read-only: what opens from them is copied into the project first.

use crate::actions::{Cmd, Spot};
use crate::icons::{self, Icon};
use crate::menus::{self, Menu, Row as MenuRow, item as row_item};
use crate::theme::Signal;
use crate::widgets::{self, Look};
use crate::{Drag, Services, View, songs, theme};
use backline_app::{App, Page};
use backline_devices::{Entry, Kind};
use backline_model::{BlockKind, Note, Preset, Project};
use egui::{Align2, Color32, Frame, Margin, Rect, Response, Sense, Stroke, Ui, Vec2, pos2, vec2};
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
    NewSong,
    /// What a click plays, and whether it plays.
    Preview,
}

/// Files as one section left it.
#[derive(Clone, Default)]
pub(crate) struct Files {
    search: String,
    devices: bool,
    filter: Filter,
    file: Option<PathBuf>,
    folder: Option<String>,
    folders: HashMap<String, bool>,
}

impl Files {
    /// As a section first shows it.
    pub(crate) fn first(page: Page) -> Self {
        let filter = match page {
            Page::Setlists => Filter::Songs,
            Page::Instruments => Filter::Patches,
            _ => Filter::All,
        };
        Self { filter, ..Default::default() }
    }

    pub(crate) fn take(v: &mut View) -> Self {
        Self {
            search: std::mem::take(&mut v.search),
            devices: v.devices,
            filter: v.filter,
            file: v.file.take(),
            folder: v.folder.take(),
            folders: std::mem::take(&mut v.folders),
        }
    }

    pub(crate) fn put(self, v: &mut View) {
        v.search = self.search;
        v.devices = self.devices;
        v.filter = self.filter;
        v.file = self.file;
        v.folder = self.folder;
        v.folders = self.folders;
    }
}

/// The panel's content.
fn panel(ui: &mut Ui, app: &mut App, v: &mut View, services: &Services, footer: &Footer, height: f32) {
    widgets::panel().inner_margin(0).show(ui, |ui| {
        ui.set_min_size(vec2(ui.available_width(), height - 2.0));
        ui.set_max_height(height - 2.0);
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
            search(ui, v, hint);
            if !v.devices {
                chips(ui, app, v, services);
            }
        });
        // The footer grows with what it lists: as tall as it was last frame.
        let foot_id = egui::Id::unique("files_foot");
        let foot = ui.data(|d| d.get_temp::<f32>(foot_id)).unwrap_or(84.0);
        let list = (ui.available_height() - foot).max(80.0);
        ui.allocate_ui(vec2(ui.available_width(), list), |ui| {
            let salt = (v.page(), "files");
            egui::ScrollArea::vertical().id_salt(salt).auto_shrink([false, false]).show(ui, |ui| {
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
        ui.painter().rect_filled(line, 0.0, theme::edge());
        let shown = Frame::new().inner_margin(Margin::symmetric(16, 10)).show(ui, |ui| match footer {
            Footer::NewSong => {
                if widgets::button(ui, Look::Ghost, Some(Icon::Plus), "New song", 28.0).clicked() {
                    songs::new_song(app, ui.ctx());
                }
            }
            Footer::Preview => preview_footer(ui, app, v),
        });
        let tall = shown.response.rect.height() + 1.0;
        if (tall - foot).abs() > 0.5 {
            ui.data_mut(|d| d.insert_temp(foot_id, tall));
            ui.ctx().request_repaint();
        }
    });
}

pub(crate) fn show(ui: &mut Ui, app: &mut App, v: &mut View, services: &Services, footer: Footer) {
    browse(ui.ctx(), app, v);
    let songs_page = app.ui.page == Page::Songs;
    if v.fit.narrow && songs_page {
        over_page(ui.ctx(), app, v, services, &footer);
    } else if !(v.files_hidden && songs_page) {
        // The panel draws its resize line in these colors, on the parent. No line: the cursor says it.
        let style = ui.style().clone();
        let widgets = &mut ui.style_mut().visuals.widgets;
        (widgets.hovered.fg_stroke, widgets.active.fg_stroke) = (Stroke::NONE, Stroke::NONE);
        egui::Panel::right("browser")
            .default_size(340.0)
            .size_range(260.0..=720.0)
            .resizable(true)
            .show_separator_line(false)
            .frame(Frame::new().inner_margin(Margin { left: 16, ..Margin::ZERO }))
            .show(ui, |ui| {
                ui.set_style(style.clone());
                let height = ui.available_height();
                panel(ui, app, v, services, &footer, height);
            });
        ui.set_style(style);
    }
    file_keys(ui.ctx(), app, v);
}

/// In a narrow window Files opens from the song bar as a panel over the page. A press outside
/// closes it.
fn over_page(ctx: &egui::Context, app: &mut App, v: &mut View, services: &Services, footer: &Footer) {
    if !v.files_open {
        return;
    }
    let screen = ctx.content_rect();
    let width = 340f32.min(screen.width() - 24.0);
    let height = screen.height() - 56.0 - 16.0;
    let shown = egui::Area::new(egui::Id::unique("files_over"))
        .order(egui::Order::Middle)
        .fixed_pos(pos2(screen.right() - width - 12.0, screen.top() + 60.0))
        .show(ctx, |ui| {
            ui.set_width(width);
            panel(ui, app, v, services, footer, height);
        });
    let rect = shown.response.rect;
    let dragging = egui::DragAndDrop::has_any_payload(ctx);
    if ctx.input(|i| i.pointer.any_pressed() && !i.pointer.interact_pos().is_some_and(|p| rect.contains(p)))
        && !dragging
    {
        v.files_open = false;
    }
    // Something dragged out of Files lands on the page under it.
    if dragging && ctx.pointer_interact_pos().is_some_and(|p| !rect.contains(p)) {
        v.files_open = false;
    }
}

/// What the preview plays, or the clip of the project selected and where it plays; then the switch
/// that turns previews on.
fn preview_footer(ui: &mut Ui, app: &mut App, v: &mut View) {
    ui.spacing_mut().item_spacing.y = 8.0;
    let root = app.project.root.clone();
    let clip = v.file.clone().filter(|f| !root.as_os_str().is_empty() && backline_app::is_clip(&f.to_string_lossy()));
    let rel = clip.as_ref().and_then(|f| f.strip_prefix(&root).ok()).map(|r| r.to_string_lossy().replace('\\', "/"));
    let playing = v.preview.as_ref().filter(|p| rel.is_none() || p.clip == clip);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        let (name, status) = match (playing, &rel) {
            (Some(p), _) => {
                let status = match p.loaded() {
                    Some(f) if p.from.is_none() => format!("Loading {:.0}%", f * 100.0),
                    _ => "Playing".into(),
                };
                (p.name.clone(), status)
            }
            (None, Some(r)) => (songs::stem(r), String::new()),
            (None, None) => ("Nothing playing".into(), String::new()),
        };
        let shown = playing.and_then(|p| p.clip.clone()).or(clip.clone().filter(|_| rel.is_some()));
        let (icon, sig) = match shown {
            Some(c) if backline_app::is_midi(&c.to_string_lossy()) => (Icon::Midi, theme::midi()),
            Some(_) => (Icon::Audio, theme::audio()),
            None => (Icon::Keyboard, theme::instrument()),
        };
        widgets::tile(ui, icon, sig.tile, sig.color, 26.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.add(egui::Label::new(theme::t(name, 13.5, 600.0)).truncate());
            if !status.is_empty() {
                widgets::label(ui, &status);
            }
        });
    });
    if let (Some(rel), Some(path)) = (rel, clip) {
        uses(ui, app, v, &rel, &path);
    }
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        let mut on = v.preview_on;
        if widgets::switch(ui, &mut on, "Preview on click").changed() {
            v.preview_on = on;
        }
        ui.label(theme::t("Preview on click", 13.0, 400.0).color(theme::text2()));
    });
}

/// Where a clip plays: a block of a song's timeline (`scene`: `None` is the main one).
struct Place {
    song: String,
    scene: Option<String>,
    block: usize,
    /// "Night Drive · VERSE · bar 4".
    text: String,
}

/// Every block of the project playing clip `rel`, song by song, the main timeline first.
fn places(app: &App, rel: &str) -> Vec<Place> {
    let mut out = Vec::new();
    for (song, s) in &app.project.songs {
        let timelines = std::iter::once((None, &s.main)).chain(s.scenes.iter().map(|(n, t)| (Some(n.clone()), t)));
        for (scene, t) in timelines {
            let map = s.tempo_map(scene.as_deref()).unwrap_or_default();
            for (block, b) in t.blocks.iter().enumerate() {
                if crate::actions::clip_file(b).as_deref() != Some(rel) {
                    continue;
                }
                let bar = map.bar_beat(b.at + 1e-9).0;
                let text = match &scene {
                    Some(sc) => format!("{song} · {sc} · bar {bar}"),
                    None => format!("{song} · bar {bar}"),
                };
                out.push(Place { song: song.clone(), scene: scene.clone(), block, text });
            }
        }
    }
    out
}

/// How many places show before "more".
const FEW: usize = 3;

/// Where clip `rel` plays, the first few, the rest behind "more". A click goes there.
fn uses(ui: &mut Ui, app: &mut App, v: &mut View, rel: &str, path: &Path) {
    let all = places(app, rel);
    if all.is_empty() {
        widgets::label(ui, "Unused");
        return;
    }
    let open = v.uses_open.as_deref() == Some(path);
    let shown = if open { all.len() } else { all.len().min(FEW) };
    let mut go = None;
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        widgets::label(ui, "Used in");
        ui.add_space(4.0);
        let mut list = |ui: &mut Ui| {
            for p in all.iter().take(shown) {
                if place_row(ui, p).clicked() {
                    go = Some(Cmd::ShowBlock(p.song.clone(), p.scene.clone(), p.block));
                }
            }
        };
        // Long lists scroll rather than push Files away.
        if shown > 8 {
            egui::ScrollArea::vertical().id_salt("uses").max_height(8.0 * 26.0).show(ui, list);
        } else {
            list(ui);
        }
        if all.len() > FEW {
            let text = if open { "Less".to_string() } else { format!("{} more", all.len() - FEW) };
            let r = ui.add(egui::Button::new(theme::t(text, 12.5, 600.0).color(theme::accent_text())).frame(false));
            if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                v.uses_open = if open { None } else { Some(path.to_path_buf()) };
            }
        }
    });
    if let Some(cmd) = go {
        crate::actions::files(ui.ctx(), app, v, cmd);
    }
}

/// One place a clip plays: its song or scene icon, where.
fn place_row(ui: &mut Ui, p: &Place) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Link, true, &p.text));
    let painter = ui.painter();
    if resp.hovered() {
        painter.rect_filled(rect, 6.0, theme::card());
    }
    let (icon, color) =
        if p.scene.is_some() { (Icon::Scene, theme::scene().color) } else { (Icon::Song, theme::tempo().text) };
    icons::paint(
        painter,
        Rect::from_min_size(pos2(rect.left() + 4.0, rect.center().y - 7.0), Vec2::splat(14.0)),
        icon,
        color,
    );
    let at = pos2(rect.left() + 26.0, rect.center().y);
    theme::text_max(painter, at, Align2::LEFT_CENTER, &p.text, 13.0, 400.0, theme::text2(), rect.right() - at.x - 4.0);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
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
/// close a folder, Left elsewhere goes to the folder around it. On Songs they belong to Files once
/// something in it was clicked.
fn browse(ctx: &egui::Context, app: &mut App, v: &mut View) {
    let songs_page = app.ui.page == Page::Songs && v.tl.pane == crate::timeline::Pane::Files;
    if !(app.ui.page == Page::Instruments || songs_page)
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
            v.folders.insert(key.clone(), !open);
            None
        }
        Row::Folder(_, _, true) if right => Some(at + 1).filter(|k| deeper(*k)),
        Row::File(path, _) if enter => {
            open(ctx, app, v, path);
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

/// Where a song lives under a project folder.
pub(crate) fn song_path(root: &Path, name: &str) -> PathBuf {
    root.join("songs").join(name).join("song.json")
}

/// The song a `song.json` path holds, and the folder it's in.
fn as_song(path: &Path) -> Option<(PathBuf, String)> {
    (path.file_name()? == "song.json").then_some(())?;
    let dir = path.parent()?;
    let root = dir.parent()?.parent()?;
    Some((root.to_path_buf(), dir.file_name()?.to_string_lossy().into_owned()))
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
    if backline_devices::sampler::is_preset(&path.file_name()?.to_string_lossy()) {
        if backline_devices::sampler::locked(path) {
            return None;
        }
        let id = backline_devices::sampler::id_of(path);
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
            let name = if backline_devices::sampler::is_id(id) {
                backline_devices::sampler::name_of(id)
            } else {
                backline_devices::info(id).map_or_else(|| id.clone(), |i| i.name.to_string())
            };
            Some((name, Preset { chain: vec![crate::chain::device_slot(id)], ..Default::default() }))
        }
        _ => None,
    }
}

/// Selects a file; a patch or sampler preset plays a few notes, a clip plays (with previews on).
fn land(ctx: &egui::Context, app: &mut App, v: &mut View, path: &Path) {
    (v.file, v.folder) = (Some(path.to_path_buf()), None);
    if as_song(path).is_some() {
        return;
    }
    if let Some(n) = show_patch(app, path) {
        let p = app.project.presets.get(&n).cloned().unwrap_or_default();
        listen(ctx, app, v, &n, Some(backline_engine::preset_key(&n)), p, phrase(), None);
    } else if backline_app::is_clip(&path.to_string_lossy()) {
        play_clip(ctx, app, v, path);
    } else if let Some(p) = as_patch(path) {
        listen(ctx, app, v, &stem(path), None, p, phrase(), None);
    }
}

/// Opens a file in the editor: a song or patch of the show itself, anything else as a copy added
/// to the show.
fn open(ctx: &egui::Context, app: &mut App, v: &mut View, path: &Path) {
    if let Some((root, song)) = as_song(path) {
        let cmd = if root == app.project.root { Cmd::OpenSong(song) } else { Cmd::ImportSong(root, song) };
        crate::actions::files(ctx, app, v, cmd);
        return;
    }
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
pub(crate) fn reveal(ctx: &egui::Context, v: &mut View, folder: &str) {
    v.folders.insert("project".into(), true);
    v.folders.insert(folder.into(), true);
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique("browser_reveal"), true));
}

/// The key of a song's row: it opens like a folder.
fn song_key(name: &str) -> String {
    format!("song:{name}")
}

/// Opens the folders down to song `name`'s row and scrolls to the selected file.
pub(crate) fn reveal_song(ctx: &egui::Context, v: &mut View, name: &str) {
    reveal(ctx, v, "songs");
    v.folders.insert(song_key(name), true);
}

/// Opens the folders down to clip `rel` (a song's, or Clips) and scrolls to the selected file.
pub(crate) fn reveal_clip(ctx: &egui::Context, v: &mut View, rel: &str) {
    match backline_model::clip_song(rel) {
        Some(song) => reveal_song(ctx, v, song),
        None => reveal(ctx, v, "clips"),
    }
}

/// Files selects what the timeline selects: one clip, scene or patch change.
pub(crate) fn follow(ctx: &egui::Context, app: &App, v: &mut View) {
    let block = match app.ui.blocks.as_slice() {
        [i] => crate::actions::timeline(app).and_then(|t| t.blocks.get(*i)),
        _ => None,
    };
    let song = app.ui.open.clone().unwrap_or_default();
    let now = block.and_then(|b| match &b.kind {
        BlockKind::Audio(a) => Some(app.project.root.join(&a.file)),
        BlockKind::Midi(m) => Some(app.project.root.join(&m.file)),
        BlockKind::Scene(s) => Some(scene_path(app, &song, s)),
        BlockKind::Preset(p) => Some(patch_path(app, &p.name)),
        BlockKind::Tempo(_) => None,
    });
    if now == v.linked {
        return;
    }
    let before = std::mem::replace(&mut v.linked, now.clone());
    let Some(path) = now else {
        if v.file == before {
            v.file = None;
        }
        return;
    };
    match block.map(|b| &b.kind) {
        Some(BlockKind::Audio(_) | BlockKind::Midi(_)) => {
            let rel = path.strip_prefix(&app.project.root).unwrap_or(&path).to_string_lossy().replace('\\', "/");
            reveal_clip(ctx, v, &rel);
        }
        Some(BlockKind::Scene(_)) => reveal_song(ctx, v, &song),
        _ => reveal(ctx, v, "patches"),
    }
    (v.file, v.folder) = (Some(path), None);
}

/// Where scene `name` of `song` lives.
fn scene_path(app: &App, song: &str, name: &str) -> PathBuf {
    app.project.root.join("songs").join(song).join(format!("{name}.scene"))
}

/// Scrolls to the selected row once the keys or a reveal moved to it.
fn reveal_row(ui: &Ui, r: &Response) {
    if ui.data_mut(|d| d.remove_temp::<bool>(egui::Id::unique("browser_reveal"))).is_some() {
        r.scroll_to_me(Some(egui::Align::Center));
    }
}

/// A search field with its icon; Ctrl+F puts the cursor in it.
fn search(ui: &mut Ui, v: &mut View, hint: &str) {
    let text = &mut v.search;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::hover());
    let id = egui::Id::unique("files_search");
    if std::mem::take(&mut v.focus_search) {
        ui.memory_mut(|m| m.request_focus(id));
    }
    let focused = ui.memory(|m| m.has_focus(id));
    let p = ui.painter();
    let border = if focused { theme::accent() } else { theme::line() };
    p.rect(rect, 8.0, theme::field(), egui::Stroke::new(1.0, border), egui::StrokeKind::Inside);
    icons::paint(
        p,
        Rect::from_min_size(pos2(rect.left() + 10.0, rect.center().y - 8.0), Vec2::splat(16.0)),
        Icon::Search,
        theme::text3(),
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
                theme::hover()
            } else if resp.hovered() {
                theme::ghost_hover()
            } else {
                Color32::TRANSPARENT
            };
            let edge = if on { theme::field_hover() } else { theme::line() };
            p.rect(rect, 14.0, fill, egui::Stroke::new(1.0, edge), egui::StrokeKind::Inside);
            p.galley(rect.center() - g.size() / 2.0, g, if on { theme::text1() } else { theme::text2() });
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, name));
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                v.filter = f;
            }
        }
        if let Some(pick) = &services.pick_folder {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if widgets::icon_button_sized(ui, Icon::Folder, "Add a folder", 30.0, theme::text2()).clicked()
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
    tag: bool,
    bold: bool,
    check: bool,
    on: bool,
) -> Response {
    // A finger's drag scrolls Files; a long-press lifts the row ([`item`]).
    let touch = widgets::touch(ui.ctx());
    let sense = if drag && !touch { Sense::click_and_drag() } else { Sense::click() };
    let height = if touch { 44.0 } else { 31.0 };
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), height), sense);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, name));
    let p = ui.painter();
    if on {
        p.rect_filled(rect, 8.0, theme::hover());
    } else if resp.hovered() {
        p.rect_filled(rect, 8.0, theme::card());
    }
    let mut x = rect.left() + 6.0 + depth as f32 * 16.0;
    let y = rect.center().y;
    if let Some(open) = open {
        let icon = if open { Icon::Down } else { Icon::Right };
        icons::paint(p, Rect::from_center_size(pos2(x + 7.0, y), Vec2::splat(14.0)), icon, theme::text3());
    }
    x += 21.0;
    match tile {
        Some(bg) => widgets::paint_tile(p, Rect::from_min_size(pos2(x, y - 11.0), Vec2::splat(22.0)), icon, bg, color),
        None => icons::paint(p, Rect::from_min_size(pos2(x, y - 9.0), Vec2::splat(18.0)), icon, color),
    }
    let label_x = x + 29.0;
    let room = rect.right() - label_x - 8.0;
    let meta_max = if meta.is_empty() { 0.0 } else { (room * 0.55).max(40.0) };
    let meta_color = if on && meta_color == theme::text3() { theme::text2() } else { meta_color };
    let meta_rect = if tag {
        // An outlined pill.
        let g = theme::galley(p, meta, 11.5, 600.0, meta_max);
        let pill = Rect::from_min_max(
            pos2(rect.right() - 6.0 - g.size().x - 16.0, y - 10.0),
            pos2(rect.right() - 6.0, y + 10.0),
        );
        p.rect_stroke(pill, 10.0, egui::Stroke::new(1.0, theme::line()), egui::StrokeKind::Inside);
        p.galley(pill.center() - g.size() / 2.0, g, meta_color);
        pill
    } else {
        theme::text_max(p, pos2(rect.right() - 8.0, y), Align2::RIGHT_CENTER, meta, 12.0, 400.0, meta_color, meta_max)
    };
    let mut right = if meta.is_empty() { rect.right() - 8.0 } else { meta_rect.left() - 8.0 };
    if check {
        icons::paint(p, Rect::from_center_size(pos2(right - 6.0, y), Vec2::splat(12.0)), Icon::Check, theme::ready());
        right -= 18.0;
    }
    let weight = if bold { 650.0 } else { 400.0 };
    theme::text_max(p, pos2(label_x, y), Align2::LEFT_CENTER, name, 14.0, weight, theme::text1(), right - label_x);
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
    let mut open = v.folders.get(key).copied().unwrap_or(default);
    v.rows.push(Row::Folder(key.to_string(), depth, open));
    let bg = ui.painter().add(egui::Shape::Noop);
    let r = row(ui, false, depth, Some(open), icon, None, color, name, meta, theme::text3(), false, bold, false, false);
    if v.folder.as_deref() == Some(key) {
        // Where the keys are: it looks as if under the pointer.
        ui.painter().set(bg, egui::epaint::RectShape::filled(r.rect, 8.0, theme::card()));
        reveal_row(ui, &r);
    }
    if r.clicked() {
        open = !open;
        v.folders.insert(key.to_string(), open);
        (v.file, v.folder) = (None, Some(key.to_string()));
        v.tl.pane = crate::timeline::Pane::Files;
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
    item_with(ui, depth, None, drag, icon, sig, name, meta, meta_color, false, check, on)
}

/// [`item`], opening like a folder when `open` says whether it is; `tag`: `meta` is a pill.
#[allow(clippy::too_many_arguments)]
fn item_with(
    ui: &mut Ui,
    depth: usize,
    open: Option<bool>,
    drag: Drag,
    icon: Icon,
    sig: (Color32, Color32),
    name: &str,
    meta: &str,
    meta_color: Color32,
    tag: bool,
    check: bool,
    on: bool,
) -> Response {
    // Click and drag on one widget: a row inside a drag source never gets its clicks.
    let r = row(ui, true, depth, open, icon, Some(sig.0), sig.1, name, meta, meta_color, tag, false, check, on);
    if on {
        reveal_row(ui, &r);
    }
    if r.long_touched() {
        egui::DragAndDrop::set_payload(ui.ctx(), drag.clone());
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
        p.rect(rect, 8.0, theme::card(), egui::Stroke::new(1.0, theme::line()), egui::StrokeKind::Inside);
        widgets::paint_tile(&p, Rect::from_min_size(rect.min + vec2(6.0, 5.0), Vec2::splat(22.0)), icon, sig.0, sig.1);
        p.galley(pos2(rect.left() + 36.0, rect.center().y - g.size().y / 2.0), g, theme::text1());
    }
}

/// Where the playhead is, where a menu's "at playhead" adds things.
fn at_playhead(app: &App) -> Spot {
    Spot { beat: app.engine.shared().beat(), row: 0 }
}

/// A folder of the project in Songs says what it can add.
fn songs_folder_menu(app: &App) -> Vec<MenuRow> {
    let reveal = Cmd::Reveal(app.project.root.join("songs"));
    vec![row_item(Icon::Song, "New song", Cmd::NewSong).row(), row_item(Icon::Reveal, "Show in folder", reveal).row()]
}

fn song_menu(app: &App, name: &str) -> Vec<MenuRow> {
    let path = song_path(&app.project.root, name);
    let lists: Vec<MenuRow> = app
        .project
        .setlists
        .keys()
        .map(|l| row_item(Icon::List, l, Cmd::ToSetlist(l.clone(), name.to_string())).row())
        .collect();
    let mut rows = vec![
        row_item(Icon::Open, "Open", Cmd::OpenSong(name.to_string())).key("Double-click").row(),
        row_item(Icon::Pencil, "Rename", Cmd::RenameFile(path.clone())).key("F2").row(),
        row_item(Icon::Duplicate, "Duplicate", Cmd::DuplicateSong(name.to_string())).key(widgets::cmd("D")).row(),
    ];
    if !lists.is_empty() {
        rows.push(menus::sub(Icon::List, "Add to setlist", lists).row());
    }
    rows.push(row_item(Icon::Reveal, "Show in folder", Cmd::Reveal(path)).row());
    rows.push(MenuRow::Sep);
    rows.push(row_item(Icon::Trash, "Delete", Cmd::DeleteSong(name.to_string())).key("Del").danger().row());
    rows
}

/// A song of the show: double-click (or Enter) opens it, its row stays lit while it's open. `kids`:
/// it opens like a folder onto them; returns whether it is open.
fn project_song(ui: &mut Ui, app: &mut App, v: &mut View, name: &str, check: bool, kids: bool, q: &str) -> bool {
    let path = song_path(&app.project.root, name);
    v.rows.push(Row::File(path.clone(), 2));
    let len = songs::seconds(app, name).map(widgets::clock).unwrap_or_default();
    let open = app.ui.page == Page::Songs && app.ui.open.as_deref() == Some(name);
    let on = open || v.file.as_ref() == Some(&path);
    let shown = if renaming(ui, &path).is_some() { "" } else { name };
    let sig = (theme::hover(), theme::tempo().text);
    let key = song_key(name);
    let unfolded = kids.then(|| v.folders.get(&key).copied().unwrap_or(false) || !q.is_empty());
    let drag = Drag::Song(name.to_string());
    let r = item_with(ui, 2, unfolded, drag, Icon::Song, sig, shown, &len, theme::text3(), false, check, on);
    if let Some((buf, started)) = renaming(ui, &path) {
        rename_field(ui, app, v, &Named::Song(name.to_string()), row_field(&r, 2), buf, started);
        return false;
    }
    let on_arrow = r.interact_pointer_pos().is_some_and(|p| p.x < r.rect.left() + 27.0 + 2.0 * 16.0);
    if r.double_clicked() && !on_arrow {
        open_file(ui.ctx(), app, v, &path);
    } else if r.clicked() {
        if let (Some(u), true) = (unfolded, on_arrow) {
            v.folders.insert(key, !u);
        }
        select_row(v, &path);
    }
    if r.secondary_clicked() {
        select_row(v, &path);
        context(ui, v, song_menu(app, name));
    }
    unfolded.unwrap_or(false)
}

/// A file is selected: the keys go to Files.
fn select_row(v: &mut View, path: &Path) {
    (v.file, v.folder) = (Some(path.to_path_buf()), None);
    v.tl.pane = crate::timeline::Pane::Files;
}

fn open_file(ctx: &egui::Context, app: &mut App, v: &mut View, path: &Path) {
    select_row(v, path);
    open(ctx, app, v, path);
}

/// Opens a menu at the pointer.
fn context(ui: &Ui, v: &mut View, rows: Vec<MenuRow>) {
    if let Some(pos) = ui.ctx().pointer_interact_pos() {
        v.menu = Some(Menu::new(pos, 220.0, rows));
    }
}

/// A scene of a song. Those of the open song drag onto its timeline and rename.
fn scene_row(ui: &mut Ui, app: &mut App, v: &mut View, song: &str, name: &str) {
    const DEPTH: usize = 3;
    let path = scene_path(app, song, name);
    v.rows.push(Row::File(path.clone(), DEPTH));
    let sig = (theme::scene().tile, theme::scene().color);
    let on = v.file.as_ref() == Some(&path);
    let here = app.ui.open.as_deref() == Some(song);
    let shown = if renaming(ui, &path).is_some() { "" } else { name };
    let r = if here {
        item(ui, DEPTH, Drag::Scene(name.to_string()), Icon::Scene, sig, shown, "", theme::text3(), false, on)
    } else {
        row(ui, false, DEPTH, None, Icon::Scene, Some(sig.0), sig.1, name, "", theme::text3(), false, false, false, on)
    };
    if let Some((buf, started)) = renaming(ui, &path).filter(|_| here) {
        rename_field(ui, app, v, &Named::Scene(name.to_string()), row_field(&r, DEPTH), buf, started);
        return;
    }
    let open = Cmd::OpenSongScene(song.to_string(), name.to_string());
    if r.double_clicked() {
        crate::actions::files(ui.ctx(), app, v, open.clone());
    } else if r.clicked() {
        select_row(v, &path);
    }
    if r.secondary_clicked() && !here {
        select_row(v, &path);
        context(ui, v, vec![row_item(Icon::Open, "Open", open).key("Double-click").row()]);
    } else if r.secondary_clicked() {
        let n = name.to_string();
        let rows = vec![
            row_item(Icon::Open, "Open", Cmd::OpenScene(n.clone())).key("Double-click").row(),
            row_item(Icon::Plus, "Add at playhead", Cmd::AddScene(n.clone(), at_playhead(app))).row(),
            row_item(Icon::Pencil, "Rename", Cmd::RenameFile(path.clone())).key("F2").row(),
            row_item(Icon::Duplicate, "Duplicate", Cmd::DuplicateScene(n.clone())).key(widgets::cmd("D")).row(),
            MenuRow::Sep,
            row_item(Icon::Trash, "Delete", Cmd::DeleteScene(n)).key("Del").danger().row(),
        ];
        select_row(v, &path);
        context(ui, v, rows);
    }
}

/// A clip of the project: one of Clips, or of a song's folder. One no block plays says so.
fn project_clip(ui: &mut Ui, app: &mut App, v: &mut View, rel: &str, depth: usize, used: bool) {
    let path = app.project.root.join(rel);
    v.rows.push(Row::File(path.clone(), depth));
    let midi = backline_app::is_midi(rel);
    let (icon, sig, kind) =
        if midi { (Icon::Midi, theme::midi(), "MIDI") } else { (Icon::Audio, theme::audio(), "Audio") };
    let name = songs::stem(rel);
    let on = v.file.as_ref() == Some(&path);
    let shown = if renaming(ui, &path).is_some() { "" } else { name.as_str() };
    let drag = Drag::Clip(rel.to_string());
    let (meta, tag) = if used { (kind, false) } else { ("Unused", true) };
    let r = item_with(ui, depth, None, drag, icon, (sig.tile, sig.color), shown, meta, theme::text3(), tag, false, on);
    if let Some((buf, started)) = renaming(ui, &path) {
        rename_field(ui, app, v, &Named::Clip(rel.to_string()), row_field(&r, depth), buf, started);
        return;
    }
    if r.clicked() {
        select_row(v, &path);
        play_clip(ui.ctx(), app, v, &path);
    }
    if r.secondary_clicked() {
        let c = rel.to_string();
        let mut rows = Vec::new();
        if app.ui.page == Page::Songs && app.ui.open.is_some() {
            rows.push(row_item(Icon::Plus, "Add at playhead", Cmd::AddClip(c.clone(), at_playhead(app))).row());
        }
        rows.push(row_item(Icon::Pencil, "Rename", Cmd::RenameFile(path.clone())).key("F2").row());
        rows.push(row_item(Icon::Duplicate, "Duplicate", Cmd::DuplicateClip(c.clone())).key(widgets::cmd("D")).row());
        if backline_model::clip_song(rel).is_some() {
            rows.push(row_item(Icon::Folder, "Move to Clips", Cmd::ShareClip(c.clone())).row());
        }
        rows.push(row_item(Icon::Reveal, "Show in folder", Cmd::Reveal(path.clone())).row());
        rows.push(MenuRow::Sep);
        rows.push(row_item(Icon::Trash, "Delete", Cmd::DeleteClip(c)).key("Del").danger().row());
        select_row(v, &path);
        context(ui, v, rows);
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
    let patches: Vec<String> = app.project.patch_order().into_iter().filter(|n| hit(n)).collect();
    let clips: Vec<String> =
        app.clips.iter().filter(|c| backline_model::clip_song(c).is_none() && hit(c)).cloned().collect();
    let used = app.used_clips();
    // A song's own scenes and clips, those that match.
    let kids = |song: &str| {
        let scenes: Vec<String> = match (app.project.songs.get(song), f) {
            (Some(s), Filter::All | Filter::Songs) => s.scenes.keys().filter(|n| hit(n)).cloned().collect(),
            _ => Vec::new(),
        };
        let clips: Vec<String> = match f {
            Filter::All | Filter::Songs | Filter::Clips => {
                app.own_clips(song).into_iter().filter(|c| hit(&songs::stem(c))).collect()
            }
            Filter::Patches => Vec::new(),
        };
        (scenes, clips)
    };
    let tree: Vec<(String, Vec<String>, Vec<String>)> = app
        .project
        .songs
        .keys()
        .map(|n| {
            let (scenes, clips) = kids(n);
            (n.clone(), scenes, clips)
        })
        .filter(|(n, scenes, clips)| (f != Filter::Clips && hit(n)) || !scenes.is_empty() || !clips.is_empty())
        .collect();
    let name = app.project.name();
    let (_, open) = folder_row(ui, v, "project", true, 0, Icon::Folder, theme::accent(), &name, "Project", true);
    if open {
        let any_songs = f == Filter::All || !tree.is_empty();
        if (shows(Filter::Songs) || f == Filter::Clips) && any_songs {
            let open_songs = app.ui.page == Page::Setlists || f != Filter::All;
            let count = tree.len().to_string();
            let (r, songs_open) =
                folder_row(ui, v, "songs", open_songs, 1, Icon::Folder, theme::text2(), "Songs", &count, false);
            if r.secondary_clicked() {
                context(ui, v, songs_folder_menu(app));
            }
            if songs_open {
                for (s, scenes, own) in &tree {
                    let has = !scenes.is_empty() || !own.is_empty();
                    if project_song(ui, app, v, s, checks && in_setlist.contains(s), has, &q) {
                        for n in scenes {
                            scene_row(ui, app, v, s, n);
                        }
                        for c in own {
                            project_clip(ui, app, v, c, 3, used.contains(c));
                        }
                    }
                }
            }
        }
        if shows(Filter::Patches) && (f == Filter::All || !patches.is_empty()) {
            let meta = format!("In the show · {}", patches.len());
            let default = app.ui.page == Page::Instruments;
            if folder_row(ui, v, "patches", default, 1, Icon::Folder, theme::text2(), "Patches", &meta, false).1 {
                for n in &patches {
                    project_patch(ui, app, v, n);
                }
            }
        }
        if shows(Filter::Clips) && (f == Filter::All || !clips.is_empty()) {
            let open_clips = f == Filter::Clips;
            let count = clips.len().to_string();
            if folder_row(ui, v, "clips", open_clips, 1, Icon::Folder, theme::text2(), "Clips", &count, false).1 {
                for c in &clips {
                    project_clip(ui, app, v, c, 2, used.contains(c));
                }
            }
        }
    }
    if open && f != Filter::Songs && f != Filter::Clips {
        project_folders(ui, app, v, &q);
    }
    for (i, dir) in app.settings.library_folders.clone().into_iter().enumerate() {
        if !has_match(&dir, f, &q, 0) {
            continue;
        }
        let name = dir.file_name().map_or_else(|| dir.display().to_string(), |n| n.to_string_lossy().into_owned());
        let meta = home_relative(&dir);
        let key = dir.display().to_string();
        let (r, open) = folder_row(ui, v, &key, f != Filter::All, 0, Icon::Folder, theme::text2(), &name, &meta, true);
        if r.secondary_clicked() {
            let rows = vec![
                row_item(Icon::Reveal, "Show in folder", Cmd::Reveal(dir.clone())).row(),
                row_item(Icon::Close, "Remove from Files", Cmd::RemoveFolder(i)).row(),
            ];
            context(ui, v, rows);
        }
        if open {
            if is_project(&dir) {
                project_tree(ui, app, v, &dir, 1, f, &q);
            } else {
                library(ui, app, v, &dir, 1, f, &q);
            }
        }
    }
}

/// A folder holding a Backline project.
fn is_project(dir: &Path) -> bool {
    dir.join("project.json").is_file() || dir.join("songs").is_dir()
}

thread_local! {
    /// Project folder → its songs and how long they play.
    static SONGS: Cache<PathBuf, Vec<(String, Option<f64>)>> = RefCell::new(HashMap::new());
}

/// The songs of a project folder, looked up again every few seconds.
fn folder_songs(dir: &Path) -> Vec<(String, Option<f64>)> {
    if let Some((songs, at)) = SONGS.with(|m| m.borrow().get(dir).cloned())
        && at.elapsed().as_secs() < 3
    {
        return songs;
    }
    let songs: Vec<(String, Option<f64>)> = Project::load(dir)
        .map(|(p, _)| {
            let time = |s: &backline_model::Song| s.tempo_map(None).ok().map(|m| m.seconds_at(s.len(None)));
            p.songs.iter().map(|(n, s)| (n.clone(), time(s).filter(|t| *t >= 0.5))).collect()
        })
        .unwrap_or_default();
    SONGS.with(|m| m.borrow_mut().insert(dir.to_path_buf(), (songs.clone(), Instant::now())));
    songs
}

/// A project folder in Files: its songs, patches and clips, read-only.
fn project_tree(ui: &mut Ui, app: &mut App, v: &mut View, dir: &Path, depth: usize, f: Filter, q: &str) {
    let hit = |s: &str| q.is_empty() || s.to_lowercase().contains(q);
    let songs: Vec<(String, Option<f64>)> = folder_songs(dir).into_iter().filter(|s| hit(&s.0)).collect();
    if matches!(f, Filter::All | Filter::Songs) && !songs.is_empty() {
        let key = format!("{}/songs", dir.display());
        let count = songs.len().to_string();
        let open = f == Filter::Songs;
        if folder_row(ui, v, &key, open, depth, Icon::Folder, theme::text2(), "Songs", &count, false).1 {
            for (name, secs) in &songs {
                folder_song(ui, app, v, dir, name, *secs, depth + 1);
            }
        }
    }
    for (sub, title, kind) in [("presets", "Patches", Filter::Patches), ("clips", "Clips", Filter::Clips)] {
        let inner = dir.join(sub);
        if inner.is_dir() && matches!(f, Filter::All) | (f == kind) && has_match(&inner, kind, q, depth) {
            let key = inner.display().to_string();
            let count = std::fs::read_dir(&inner).map_or(0, |d| d.count()).to_string();
            if folder_row(ui, v, &key, f == kind, depth, Icon::Folder, theme::text2(), title, &count, false).1 {
                library(ui, app, v, &inner, depth + 1, kind, q);
            }
        }
    }
}

/// A song in another folder: read-only. Opening it adds a copy to the project.
fn folder_song(ui: &mut Ui, app: &mut App, v: &mut View, dir: &Path, name: &str, secs: Option<f64>, depth: usize) {
    let path = song_path(dir, name);
    v.rows.push(Row::File(path.clone(), depth));
    let on = v.file.as_ref() == Some(&path);
    let len = secs.map(widgets::clock).unwrap_or_default();
    let drag = Drag::FolderSong(dir.to_path_buf(), name.to_string());
    let sig = (theme::hover(), theme::tempo().text);
    let r = item(ui, depth, drag, Icon::Song, sig, name, &len, theme::text3(), false, on);
    if r.double_clicked() {
        open_file(ui.ctx(), app, v, &path);
    } else if r.clicked() {
        select_row(v, &path);
    }
    if r.secondary_clicked() {
        let add = Cmd::ImportSong(dir.to_path_buf(), name.to_string());
        let rows = vec![
            row_item(Icon::Plus, "Add to project", add).key("Double-click").row(),
            row_item(Icon::Reveal, "Show in folder", Cmd::Reveal(path.clone())).row(),
        ];
        select_row(v, &path);
        context(ui, v, rows);
    }
}

/// Folders of the project folder that hold patch files besides the show's own: part of the
/// library, like the folders added to Files.
fn project_folders(ui: &mut Ui, app: &mut App, v: &mut View, q: &str) {
    const DOCS: [&str; 4] = ["presets", "songs", "setlists", "surfaces"];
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
        if folder_row(ui, v, &key, false, 1, Icon::Folder, theme::text2(), &name, "", false).1 {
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
    let shown = if renaming(ui, &path).is_some() { "" } else { n };
    let r = item(ui, 2, Drag::Preset(n.to_string()), icon, (sig.tile, sig.color), shown, "", theme::text3(), false, on);
    if let Some((buf, started)) = renaming(ui, &path) {
        rename_field(ui, app, v, &Named::Patch(n.to_string()), row_field(&r, 2), buf, started);
        return;
    }
    let edit = r.double_clicked();
    if r.clicked() && !edit {
        v.tl.pane = crate::timeline::Pane::Files;
        land(ui.ctx(), app, v, &path);
    }
    if r.secondary_clicked() {
        let name = n.to_string();
        let mut rows = Vec::new();
        if app.ui.page == Page::Songs && app.ui.open.is_some() {
            let add =
                row_item(Icon::Plus, "Add patch change at playhead", Cmd::AddPatch(name.clone(), at_playhead(app)));
            rows.push(add.row());
        }
        rows.push(row_item(Icon::Open, "Edit", Cmd::EditPatch(name.clone())).row());
        rows.push(row_item(Icon::Pencil, "Rename", Cmd::RenameFile(path.clone())).key("F2").row());
        rows.push(
            row_item(Icon::Duplicate, "Duplicate", Cmd::DuplicatePatch(name.clone())).key(widgets::cmd("D")).row(),
        );
        rows.push(row_item(Icon::Reveal, "Show in folder", Cmd::Reveal(path.clone())).row());
        rows.push(MenuRow::Sep);
        rows.push(row_item(Icon::Trash, "Delete", Cmd::DeletePatch(name)).key("Del").danger().row());
        select_row(v, &path);
        context(ui, v, rows);
    }
    if edit {
        open(ui.ctx(), app, v, &path);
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
        && !matches!(parent(p).as_deref(), Some("setlists" | "surfaces"))
        && p.parent().and_then(parent).as_deref() != Some("songs")
}

fn shows(f: Filter, path: &Path, name: &str) -> bool {
    match f {
        Filter::All => true,
        Filter::Patches => {
            (backline_devices::sampler::is_preset(name) && !backline_devices::sampler::hidden(path))
                || is_patch_file(path)
        }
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
    if is_project(dir) && folder_songs(dir).iter().any(|s| q.is_empty() || s.0.to_lowercase().contains(q)) {
        return matches!(f, Filter::All | Filter::Songs);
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
        if backline_devices::sampler::is_library(&name) && matches!(f, Filter::All | Filter::Patches) {
            return backline_devices::sampler::in_library(&p)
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

/// Files of a library folder: clips drag into songs; patches and sampler presets onto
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
            if folder_row(ui, v, &key, false, depth, Icon::Folder, theme::text2(), &name, "", false).1 {
                if is_project(&p) {
                    project_tree(ui, app, v, &p, depth + 1, f, q);
                } else {
                    library(ui, app, v, &p, depth + 1, f, q);
                }
            }
        } else if backline_devices::sampler::is_preset(&name) {
            if hit(&name) && shows(f, &p, &name) && !backline_devices::sampler::hidden(&p) {
                preset_row(ui, app, v, depth, &p);
            }
        } else if backline_devices::sampler::is_library(&name) && matches!(f, Filter::All | Filter::Patches) {
            let key = p.display().to_string();
            if folder_row(ui, v, &key, false, depth, Icon::Folder, theme::text2(), &name, "", false).1 {
                for preset in backline_devices::sampler::in_library(&p) {
                    let shown = preset.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    if hit(&shown) {
                        preset_row(ui, app, v, depth + 1, &preset);
                    }
                }
            }
        } else if backline_app::is_clip(&name) && hit(&name) && shows(f, &p, &name) {
            let midi = backline_app::is_midi(&name);
            let (icon, sig) = if midi { (Icon::Midi, theme::midi()) } else { (Icon::Audio, theme::audio()) };
            let on = v.file.as_ref() == Some(&p);
            let drag = Drag::Clip(p.to_string_lossy().into_owned());
            v.rows.push(Row::File(p.clone(), depth));
            let r = item(ui, depth, drag, icon, (sig.tile, sig.color), &name, "", theme::text3(), false, on);
            if r.clicked() {
                select_row(v, &p);
                play_clip(ui.ctx(), app, v, &p);
            }
            if r.secondary_clicked() {
                context(ui, v, vec![row_item(Icon::Reveal, "Show in folder", Cmd::Reveal(p.clone())).row()]);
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

/// What a row's rename holds: (file, typed name, whether the field had focus yet).
fn rename_id() -> egui::Id {
    egui::Id::unique("file_rename")
}

/// A row's name turns into a field.
pub(crate) fn start_rename(ctx: &egui::Context, path: &Path) {
    let name = match as_song(path) {
        Some((_, song)) => song,
        None if path.extension().is_some_and(|e| e != "json" && e != "scene") => {
            path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
        }
        None => stem(path),
    };
    ctx.data_mut(|d| d.insert_temp(rename_id(), (path.to_path_buf(), name, false)));
}

/// What is typed into `path`'s row, and whether the field had focus yet.
fn renaming(ui: &Ui, path: &Path) -> Option<(String, bool)> {
    ui.data(|d| d.get_temp::<(PathBuf, String, bool)>(rename_id())).filter(|r| r.0 == path).map(|r| (r.1, r.2))
}

/// Where a row's rename field goes.
fn row_field(r: &Response, depth: usize) -> Rect {
    let left = r.rect.left() + 27.0 + depth as f32 * 16.0 + 29.0;
    Rect::from_min_max(pos2(left, r.rect.top() + 3.0), r.rect.max - vec2(6.0, 3.0))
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
    let r = item(ui, depth, drag, icon, (sig.tile, sig.color), &stem(path), meta, theme::text3(), false, on);
    let copy = r.double_clicked();
    if r.clicked() && !copy {
        land(ui.ctx(), app, v, path);
    }
    if r.secondary_clicked() {
        let rows = vec![
            row_item(Icon::Plus, "Add to project", Cmd::AddPatchFile(path.to_path_buf())).key("Double-click").row(),
            row_item(Icon::Reveal, "Show in folder", Cmd::Reveal(path.to_path_buf())).row(),
        ];
        context(ui, v, rows);
    }
    if copy {
        open(ui.ctx(), app, v, path);
    }
}

/// Adds the patch in `path` to the show and opens it.
pub(crate) fn add_patch_file(ctx: &egui::Context, app: &mut App, v: &mut View, path: &Path) {
    open(ctx, app, v, path);
}

/// What a rename field renames.
enum Named {
    Patch(String),
    Song(String),
    Clip(String),
    Scene(String),
}

impl Named {
    fn old(&self, app: &App) -> String {
        match self {
            Named::Patch(n) | Named::Song(n) | Named::Scene(n) => n.clone(),
            Named::Clip(rel) => {
                let _ = app;
                songs::stem(rel)
            }
        }
    }

    fn taken(&self, app: &App, new: &str) -> bool {
        match self {
            Named::Patch(_) => app.project.presets.contains_key(new),
            Named::Song(_) => app.project.songs.contains_key(new),
            Named::Clip(rel) => app.project.root.join(rel).with_file_name(new).exists(),
            Named::Scene(_) => {
                app.ui.open.as_ref().and_then(|s| app.project.songs.get(s)).is_some_and(|s| s.scenes.contains_key(new))
            }
        }
    }

    fn path(&self, app: &App) -> PathBuf {
        match self {
            Named::Patch(n) => patch_path(app, n),
            Named::Song(n) => song_path(&app.project.root, n),
            Named::Clip(rel) => app.project.root.join(rel),
            Named::Scene(n) => scene_path(app, app.ui.open.as_deref().unwrap_or_default(), n),
        }
    }

    fn rename(&self, app: &mut App, v: &mut View, new: &str) -> Result<(), String> {
        match self {
            Named::Patch(old) => {
                app.rename_preset(old, new)?;
                v.file = Some(patch_path(app, new));
            }
            Named::Song(old) => {
                app.rename_song(old, new)?;
                v.file = Some(song_path(&app.project.root, new));
            }
            Named::Clip(rel) => {
                let path = app.rename_clip(rel, new)?;
                v.file = Some(app.project.root.join(path));
            }
            Named::Scene(old) => crate::actions::rename_scene(app, old, new)?,
        }
        Ok(())
    }
}

/// A name as a field over its row: Enter or clicking away renames it, Esc keeps the old name, a
/// taken name is outlined in red and not used.
fn rename_field(ui: &mut Ui, app: &mut App, v: &mut View, what: &Named, at: Rect, mut buf: String, started: bool) {
    let old = what.old(app);
    let new = buf.trim().to_string();
    let taken = new != old && what.taken(app, &new);
    let bad = taken || !backline_model::valid_name(&new);
    let field = egui::TextEdit::singleline(&mut buf)
        .frame(Frame::new().fill(theme::field()).corner_radius(6).inner_margin(Margin::symmetric(5, 3)))
        .font(egui::FontId::proportional(14.0));
    let r = widgets::region(ui, at, |ui| ui.add_sized(at.size(), field));
    ui.painter().rect_stroke(
        r.rect,
        6.0,
        egui::Stroke::new(1.0, if bad { theme::problem() } else { theme::accent() }),
        egui::StrokeKind::Inside,
    );
    if taken {
        r.clone().on_hover_text(format!("{new} is taken"));
    }
    if !started {
        r.request_focus();
        widgets::select_all(ui.ctx(), r.id, &buf);
    }
    let (enter, esc) = ui.input(|i| (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape)));
    let done = started && (!r.has_focus() || enter || esc);
    if !done || (enter && bad) {
        if done {
            r.request_focus();
        }
        ui.data_mut(|d| d.insert_temp(rename_id(), (what.path(app), buf, true)));
        return;
    }
    ui.data_mut(|d| d.remove::<(PathBuf, String, bool)>(rename_id()));
    if esc || bad || new == old {
        return;
    }
    if let Err(e) = what.rename(app, v, &new) {
        app.message = Some(e);
    }
}

/// F2 renames what's selected in Files, Del deletes it (after asking), Ctrl+D duplicates it.
fn file_keys(ctx: &egui::Context, app: &mut App, v: &mut View) {
    let page = app.ui.page;
    let mine = page == Page::Instruments || (page == Page::Songs && v.tl.pane == crate::timeline::Pane::Files);
    if !mine || ctx.egui_wants_keyboard_input() || v.deleting.is_some() || v.ask.is_some() || v.menu.is_some() {
        return;
    }
    let Some(path) = v.file.clone() else { return };
    let (f2, del, dup) = ctx.input(|i| {
        let m = i.modifiers;
        (
            i.key_pressed(egui::Key::F2) || (m.command && i.key_pressed(egui::Key::R)),
            !m.command && (i.key_pressed(egui::Key::Delete) || i.key_pressed(egui::Key::Backspace)),
            m.command && i.key_pressed(egui::Key::D),
        )
    });
    if !f2 && !del && !dup {
        return;
    }
    let root = app.project.root.clone();
    let cmd = if let Some(n) = show_patch(app, &path) {
        (del.then(|| Cmd::DeletePatch(n.clone()))).or(dup.then(|| Cmd::DuplicatePatch(n.clone())))
    } else if let Some((_, n)) = as_song(&path).filter(|s| s.0 == root) {
        (del.then(|| Cmd::DeleteSong(n.clone()))).or(dup.then(|| Cmd::DuplicateSong(n.clone())))
    } else if let Some(rel) = path.strip_prefix(&root).ok().map(|r| r.to_string_lossy().replace('\\', "/")) {
        if backline_app::is_clip(&rel) {
            (del.then(|| Cmd::DeleteClip(rel.clone()))).or(dup.then(|| Cmd::DuplicateClip(rel.clone())))
        } else {
            None
        }
    } else {
        return;
    };
    if f2 {
        start_rename(ctx, &path);
    }
    if let Some(c) = cmd {
        crate::actions::files(ctx, app, v, c);
    }
}

/// A sampler preset: an instrument to drag onto a chain; a click plays it. An encrypted one is
/// locked: it only says why it can't load.
fn preset_row(ui: &mut Ui, app: &mut App, v: &mut View, depth: usize, path: &Path) {
    if backline_devices::sampler::locked(path) {
        v.rows.push(Row::File(path.to_path_buf(), depth));
        let on = v.file.as_deref() == Some(path);
        let (name, sig) = (stem(path), theme::instrument());
        let r = row(
            ui,
            true,
            depth,
            None,
            Icon::Lock,
            Some(sig.tile),
            theme::text3(),
            &name,
            "Locked",
            theme::text3(),
            false,
            false,
            false,
            on,
        );
        if r.clicked() || r.double_clicked() {
            select_row(v, path);
            app.message = Some(backline_devices::sampler::sfz::locked_message());
        }
        return;
    }
    let id = backline_devices::sampler::id_of(path);
    let meta = match &v.preview {
        Some(p) if p.key.is_none() && p.waits.contains(&id) => match p.loaded() {
            Some(f) => format!("Loading {:.0}%", f * 100.0),
            None => "Ready".into(),
        },
        _ => String::new(),
    };
    external_row(ui, app, v, depth, path, Drag::Device(id), Icon::Keyboard, theme::instrument(), &meta);
}

/// What the browser plays when a file is clicked: a patch of the show through its own instance
/// (the one the keyboards play), anything else on its own. A clip plays until it ends, another
/// click on it or the transport starts.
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
    /// What it plays: (seconds, message).
    script: Vec<(f64, [u8; 3])>,
    sent: usize,
    /// The clip file, when it is a clip.
    clip: Option<PathBuf>,
    /// The engine plays it, an audio clip: there are no notes to send.
    audio: bool,
}

impl Preview {
    /// How much of its samples are in, 0..1, while some are still loading.
    fn loaded(&self) -> Option<f32> {
        let (mut total, mut loading) = (0, 0);
        for id in &self.waits {
            let s = backline_devices::sampler::samples(id);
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

/// What a patch's preview plays: (seconds, note), then holds.
const PHRASE: [(f64, u8); 5] = [(0.0, 48), (0.12, 60), (0.24, 64), (0.36, 67), (0.48, 72)];
const HOLD: f64 = 1.8;
/// Seconds left to ring before the preview instance goes.
const TAIL: f64 = 6.0;
/// Longest wait for samples.
const WAIT: f64 = 20.0;
/// Seconds the engine gets to report an audio clip as playing.
const STARTS: f64 = 0.25;

fn phrase() -> Vec<(f64, [u8; 3])> {
    let on = PHRASE.iter().map(|(at, n)| (*at, [0x90, *n, 96]));
    on.chain(PHRASE.iter().map(|(_, n)| (HOLD, [0x80, *n, 0]))).collect()
}

/// `notes` as a preview plays them, at `bpm`.
fn script(notes: &[Note], bpm: f64) -> Vec<(f64, [u8; 3])> {
    let beat = 60.0 / bpm.max(1.0);
    let mut out = Vec::with_capacity(notes.len() * 2);
    for n in notes {
        let (channel, pitch) = (n.channel & 0x0f, n.pitch & 0x7f);
        out.push((n.start * beat, [0x90 | channel, pitch, n.velocity.clamp(1, 127)]));
        out.push(((n.start + n.len) * beat, [0x80 | channel, pitch, 0]));
    }
    // A note that ends where the next starts lets go first.
    out.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    out
}

/// The patch a MIDI clip plays through: the one it has in a song, else what a new clip would get.
fn clip_patch(app: &App, rel: &str) -> Option<String> {
    let timelines = app.project.songs.values().flat_map(|s| std::iter::once(&s.main).chain(s.scenes.values()));
    let own = timelines.flat_map(|t| &t.blocks).find_map(|b| match &b.kind {
        BlockKind::Midi(m) if m.file == rel => m.patch.clone(),
        _ => None,
    });
    own.or_else(|| crate::actions::midi_patch(app))
}

/// Plays clip `path`, or stops it when it is the one playing. Never over the song.
fn play_clip(ctx: &egui::Context, app: &mut App, v: &mut View, path: &Path) {
    let again = v.preview.as_ref().is_some_and(|p| p.clip.as_deref() == Some(path));
    if !v.preview_on || crate::playing(app) {
        return;
    }
    stop(app, v);
    if again {
        return;
    }
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let clip = Some(path.to_path_buf());
    if backline_app::is_midi(&name) {
        let rel = path.strip_prefix(&app.project.root).unwrap_or(path).to_string_lossy().into_owned();
        let Some(patch) = clip_patch(app, &rel) else { return };
        let notes = app.project.notes.get(&rel).cloned();
        let notes = notes.or_else(|| backline_engine::notes::read_notes(path).ok()).unwrap_or_default();
        let bpm = songs::tempo_map(app).bpm_at(0.0);
        let p = app.project.presets.get(&patch).cloned().unwrap_or_default();
        let key = Some(backline_engine::preset_key(&patch));
        listen(ctx, app, v, &name, key, p, script(&notes, bpm), clip);
    } else if let Ok(audio) = app.engine.audio_clip(path) {
        app.engine.listen(&app.settings, Some(audio));
        let asked = ctx.input(|i| i.time);
        v.preview = Some(Preview {
            name,
            key: None,
            waits: Vec::new(),
            asked,
            from: Some(asked),
            script: Vec::new(),
            sent: 0,
            clip,
            audio: true,
        });
        ctx.request_repaint();
    }
}

/// Plays `script` through instance `through`, or `patch` on its own (when previews are on).
/// The preview before it stops.
#[allow(clippy::too_many_arguments)]
fn listen(
    ctx: &egui::Context,
    app: &mut App,
    v: &mut View,
    name: &str,
    through: Option<String>,
    patch: Preset,
    script: Vec<(f64, [u8; 3])>,
    clip: Option<PathBuf>,
) {
    if !v.preview_on {
        return;
    }
    stop(app, v);
    let mut waits = Vec::new();
    backline_model::walk(&patch.chain, &mut |s| {
        waits.extend(s.plugin().filter(|p| backline_devices::sampler::is_id(p)).map(String::from));
    });
    if through.is_none() {
        app.engine.preview(&app.project, &app.settings, Some(patch));
    }
    let asked = ctx.input(|i| i.time);
    let name = name.to_string();
    v.preview = Some(Preview { name, key: through, waits, asked, from: None, script, sent: 0, clip, audio: false });
}

fn stop(app: &mut App, v: &mut View) {
    let Some(p) = v.preview.take() else { return };
    if p.audio {
        app.engine.listen(&app.settings, None);
        return;
    }
    let mut on: Vec<[u8; 2]> = Vec::new();
    for (_, [status, note, _]) in p.script.iter().take(p.sent) {
        let key = [status & 0x0f, *note];
        if status & 0xf0 == 0x90 {
            on.push(key);
        } else {
            on.retain(|k| *k != key);
        }
    }
    for [channel, note] in on {
        p.send(app, [0x80 | channel, note, 0]);
    }
    if p.key.is_none() {
        app.engine.preview(&app.project, &app.settings, None);
    }
}

/// Plays the preview on (call once per frame).
pub(crate) fn preview(ctx: &egui::Context, app: &mut App, v: &mut View) {
    let now = ctx.input(|i| i.time);
    let Some(p) = &mut v.preview else { return };
    if p.clip.is_some() && crate::playing(app) {
        stop(app, v);
        return;
    }
    if p.audio {
        if now - p.asked > STARTS && !app.engine.shared().listening() {
            v.preview = None;
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
        return;
    }
    let end = p.script.last().map_or(0.0, |e| e.0);
    if p.from.is_none() {
        if p.loaded().is_none() {
            p.from = Some(now);
        } else if now - p.asked > WAIT {
            (p.from, p.sent) = (Some(now - end), p.script.len());
        }
    }
    if let Some(from) = p.from {
        let t = now - from;
        while let Some((at, msg)) = p.script.get(p.sent).copied()
            && at <= t
        {
            p.send(app, msg);
            p.sent += 1;
        }
        if t >= end + TAIL {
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
            ui.label(theme::t(title, 12.5, 600.0).color(theme::text3()));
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
                p.rect_filled(rect, 8.0, theme::card());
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
                theme::text3(),
            );
            let at = pos2(tile.right() + 10.0, rect.center().y);
            theme::text_max(p, at, Align2::LEFT_CENTER, &e.name, 13.5, 400.0, theme::text1(), t.left() - at.x - 8.0);
            drags(ui, &resp, Drag::Device(e.id.clone()), icon, (sig.tile, sig.color), &e.name);
            // A double-click (or the menu) makes a patch of it.
            if resp.secondary_clicked() {
                context(ui, v, vec![row_item(Icon::Plus, "Add to project", Cmd::AddDevice(e.id.clone())).row()]);
            }
            if resp.double_clicked() {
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
