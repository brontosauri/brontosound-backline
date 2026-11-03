//! The browser (right panel): the project's songs, patches, scenes and clips, library folders,
//! and devices. Everything here is dragged onto chains, timelines and setlists.

use crate::icons::{self, Icon};
use crate::widgets::{self, Look};
use crate::{Drag, Services, View, songs, theme};
use backline_app::{App, Page};
use backline_devices::{Entry, Kind};
use egui::{Align2, Color32, Frame, Margin, Rect, Response, Sense, Ui, Vec2, pos2, vec2};
use std::path::Path;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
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
}

pub(crate) fn show(ui: &mut Ui, app: &mut App, v: &mut View, services: &Services, footer: Footer) {
    egui::Panel::right("browser")
        .default_size(304.0)
        .size_range(260.0..=720.0)
        .resizable(true)
        .show_separator_line(false)
        .frame(Frame::new().inner_margin(Margin { left: 16, ..Margin::ZERO }))
        .show(ui, |ui| {
            let height = ui.available_height();
            widgets::panel().inner_margin(0).show(ui, |ui| {
                ui.set_min_size(vec2(ui.available_width(), height - 2.0));
                ui.spacing_mut().item_spacing.y = 0.0;
                Frame::new().inner_margin(Margin { left: 14, right: 14, top: 14, bottom: 10 }).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 10.0;
                    let mut devices = v.devices;
                    widgets::segmented(ui, &mut devices, &[(false, "Files"), (true, "Devices")], ui.available_width());
                    v.devices = devices;
                    let hint = if v.devices { "Search devices" } else { "Search files" };
                    search(ui, &mut v.search, hint);
                    if !v.devices {
                        chips(ui, &mut v.filter);
                    }
                });
                let list = (ui.available_height() - 44.0).max(80.0);
                ui.allocate_ui(vec2(ui.available_width(), list), |ui| {
                    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                        Frame::new().inner_margin(Margin { left: 8, right: 8, top: 2, bottom: 10 }).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.spacing_mut().item_spacing.y = 1.0;
                            if v.devices {
                                devices(ui, app, v);
                            } else {
                                files(ui, app, v, services);
                            }
                        });
                    });
                });
                let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
                ui.painter().rect_filled(line, 0.0, theme::EDGE);
                Frame::new().inner_margin(Margin::symmetric(14, 10)).show(ui, |ui| match footer {
                    Footer::Hint(text) => _ = widgets::label(ui, text),
                    Footer::NewSong => {
                        if widgets::button(ui, Look::Ghost, Some(Icon::Plus), "New song", 28.0).clicked() {
                            songs::new_song(app, ui.ctx());
                        }
                    }
                });
            });
        });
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

fn chips(ui: &mut Ui, filter: &mut Filter) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        for (f, name) in
            [(Filter::All, "All"), (Filter::Songs, "Songs"), (Filter::Patches, "Patches"), (Filter::Clips, "Clips")]
        {
            let on = *filter == f;
            let g = theme::galley(ui.painter(), name, 12.0, 600.0, 100.0);
            let (rect, resp) = ui.allocate_exact_size(vec2(g.size().x + 22.0, 26.0), Sense::click());
            let p = ui.painter();
            let fill = if on {
                theme::HOVER
            } else if resp.hovered() {
                theme::GHOST_HOVER
            } else {
                Color32::TRANSPARENT
            };
            let edge = if on { Color32::from_rgb(0x55, 0x56, 0x6C) } else { theme::LINE };
            p.rect(rect, 13.0, fill, egui::Stroke::new(1.0, edge), egui::StrokeKind::Inside);
            p.galley(rect.center() - g.size() / 2.0, g, if on { theme::TEXT } else { theme::TEXT2 });
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, name));
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                *filter = f;
            }
        }
    });
}

/// One line of the browser.
#[allow(clippy::too_many_arguments)]
fn row(
    ui: &mut Ui,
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
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click());
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(rect, 7.0, theme::CARD);
    }
    let mut x = rect.left() + 4.0 + depth as f32 * 14.0;
    let y = rect.center().y;
    if let Some(open) = open {
        let icon = if open { Icon::Down } else { Icon::Right };
        icons::paint(p, Rect::from_center_size(pos2(x + 6.0, y), Vec2::splat(12.0)), icon, theme::TEXT3);
    }
    x += 18.0;
    let r = Rect::from_min_size(pos2(x, y - 10.0), Vec2::splat(20.0));
    match tile {
        Some(bg) => {
            p.rect_filled(r, 5.0, bg);
            icons::paint(p, r.shrink(3.0), icon, color);
        }
        None => icons::paint(p, r.shrink(1.0), icon, color),
    }
    let meta_rect = theme::text(p, pos2(rect.right() - 8.0, y), Align2::RIGHT_CENTER, meta, 11.5, 400.0, meta_color);
    let mut right = meta_rect.left() - 8.0;
    if check {
        icons::paint(p, Rect::from_center_size(pos2(right - 6.0, y), Vec2::splat(12.0)), Icon::Check, theme::READY);
        right -= 18.0;
    }
    let weight = if bold { 650.0 } else { 400.0 };
    theme::text_max(p, pos2(x + 28.0, y), Align2::LEFT_CENTER, name, 13.0, weight, theme::TEXT, right - x - 28.0);
    resp
}

/// A folder row that opens and closes; returns whether it is open.
#[allow(clippy::too_many_arguments)]
fn folder_row(
    ui: &mut Ui,
    key: &str,
    default: bool,
    depth: usize,
    icon: Icon,
    color: Color32,
    name: &str,
    meta: &str,
    bold: bool,
) -> bool {
    let id = egui::Id::unique(("browser_open", key));
    let mut open = ui.data(|d| d.get_temp(id)).unwrap_or(default);
    if row(ui, depth, Some(open), icon, None, color, name, meta, theme::TEXT3, bold, false).clicked() {
        open = !open;
        ui.data_mut(|d| d.insert_temp(id, open));
    }
    open
}

/// A row that drags `drag` onto the page; true when clicked.
#[allow(clippy::too_many_arguments)]
fn item(
    ui: &mut Ui,
    depth: usize,
    drag: Drag,
    icon: Icon,
    sig: (Color32, Color32),
    name: &str,
    meta: &str,
    check: bool,
) -> bool {
    let id = egui::Id::unique(("browser_item", name, meta, depth));
    let r = ui.dnd_drag_source(id, drag, |ui| {
        row(ui, depth, None, icon, Some(sig.0), sig.1, name, meta, theme::TEXT3, false, check).clicked()
    });
    r.response.on_hover_cursor(egui::CursorIcon::Grab);
    r.inner
}

fn files(ui: &mut Ui, app: &mut App, v: &mut View, services: &Services) {
    let q = v.search.to_lowercase();
    let hit = |s: &str| q.is_empty() || s.to_lowercase().contains(&q);
    let in_setlist: Vec<String> = app.setlist_songs();
    let checks = app.ui.page == Page::Setlists;
    let song_names: Vec<String> = app.project.songs.keys().filter(|n| hit(n)).cloned().collect();
    let patches: Vec<String> = app.project.presets.keys().filter(|n| hit(n)).cloned().collect();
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
    let song_rows = |ui: &mut Ui, depth: usize| {
        for s in &song_names {
            let len = songs::seconds(app, s).map(widgets::clock).unwrap_or_default();
            let check = checks && in_setlist.contains(s);
            item(ui, depth, Drag::Song(s.clone()), Icon::Song, (theme::HOVER, theme::TEMPO.text), s, &len, check);
        }
    };
    let patch_rows = |ui: &mut Ui, depth: usize| {
        for n in &patches {
            let (icon, sig) = crate::chain::patch_look(&app.project, n);
            item(ui, depth, Drag::Preset(n.clone()), icon, (sig.tile, sig.color), n, "", false);
        }
    };
    let clip_rows = |ui: &mut Ui, depth: usize| {
        for c in &clips {
            let midi = backline_app::is_midi(c);
            let (icon, sig, kind) =
                if midi { (Icon::Midi, theme::MIDI, "MIDI") } else { (Icon::Audio, theme::AUDIO, "Audio") };
            let name = songs::stem(c);
            item(ui, depth, Drag::Clip(c.clone()), icon, (sig.tile, sig.color), &name, kind, false);
        }
    };
    match v.filter {
        Filter::Songs => song_rows(ui, 0),
        Filter::Patches => patch_rows(ui, 0),
        Filter::Clips => clip_rows(ui, 0),
        Filter::All => {
            let name = app.project.name();
            if folder_row(ui, "project", true, 0, Icon::Folder, theme::ACCENT, &name, "Project", true) {
                let open_songs = app.ui.page == Page::Setlists;
                if folder_row(
                    ui,
                    "songs",
                    open_songs,
                    1,
                    Icon::Folder,
                    theme::TEXT2,
                    "Songs",
                    &song_names.len().to_string(),
                    false,
                ) {
                    song_rows(ui, 2);
                }
                if !scenes.is_empty()
                    && folder_row(
                        ui,
                        "scenes",
                        true,
                        1,
                        Icon::Folder,
                        theme::TEXT2,
                        "Scenes",
                        &scenes.len().to_string(),
                        false,
                    )
                {
                    for s in &scenes {
                        item(
                            ui,
                            2,
                            Drag::Scene(s.clone()),
                            Icon::Scene,
                            (theme::SCENE.tile, theme::SCENE.color),
                            s,
                            "",
                            false,
                        );
                    }
                }
                if folder_row(
                    ui,
                    "patches",
                    false,
                    1,
                    Icon::Folder,
                    theme::TEXT2,
                    "Patches",
                    &patches.len().to_string(),
                    false,
                ) {
                    patch_rows(ui, 2);
                }
                let open_clips = app.ui.page == Page::Songs;
                if folder_row(
                    ui,
                    "clips",
                    open_clips,
                    1,
                    Icon::Folder,
                    theme::TEXT2,
                    "Clips",
                    &clips.len().to_string(),
                    false,
                ) {
                    clip_rows(ui, 2);
                    if app.clips.is_empty() {
                        ui.horizontal(|ui| {
                            ui.add_space(48.0);
                            widgets::hint(ui, "Put WAV or MIDI files in the project folder.");
                        });
                    }
                }
            }
            for dir in app.settings.library_folders.clone() {
                let name =
                    dir.file_name().map_or_else(|| dir.display().to_string(), |n| n.to_string_lossy().into_owned());
                let meta = home_relative(&dir);
                let key = dir.display().to_string();
                if folder_row(ui, &key, false, 0, Icon::Folder, theme::TEXT2, &name, &meta, false) {
                    library(ui, &dir, 1, &hit);
                }
            }
            if let Some(pick) = &services.pick_folder {
                ui.add_space(6.0);
                if widgets::ghost(ui, Some(Icon::Plus), "Add folder")
                    .on_hover_text("Show a folder here, like another project or your samples")
                    .clicked()
                    && let Some(dir) = pick("Add a folder to the browser")
                {
                    app.settings.library_folders.push(dir);
                    app.settings_changed(false);
                }
            }
        }
    }
}

/// "~/Music" for a folder in the home folder.
fn home_relative(dir: &Path) -> String {
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    match home.and_then(|h| dir.strip_prefix(&h).ok().map(Path::to_path_buf)) {
        Some(rel) => format!("~/{}", rel.display()),
        None => dir.display().to_string(),
    }
}

/// Files of a library folder: clips drag into songs, Decent Sampler presets onto chains; other
/// projects' patches import on click.
fn library(ui: &mut Ui, dir: &Path, depth: usize, hit: &dyn Fn(&str) -> bool) {
    let mut entries: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if name.starts_with('.') {
            continue;
        }
        if p.is_dir() && depth < 5 {
            let key = p.display().to_string();
            if folder_row(ui, &key, false, depth, Icon::Folder, theme::TEXT2, &name, "", false) {
                library(ui, &p, depth + 1, hit);
            }
        } else if backline_devices::decent::is_preset(&name) && hit(&name) {
            preset_row(ui, depth, &p);
        } else if backline_devices::decent::is_library(&name) {
            let key = p.display().to_string();
            if folder_row(ui, &key, false, depth, Icon::Folder, theme::TEXT2, &name, "", false) {
                for preset in backline_devices::decent::in_library(&p) {
                    let shown = preset.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    if hit(&shown) {
                        preset_row(ui, depth + 1, &preset);
                    }
                }
            }
        } else if backline_app::is_clip(&name) && hit(&name) {
            let midi = backline_app::is_midi(&name);
            let (icon, sig) = if midi { (Icon::Midi, theme::MIDI) } else { (Icon::Audio, theme::AUDIO) };
            item(
                ui,
                depth,
                Drag::Clip(p.to_string_lossy().into_owned()),
                icon,
                (sig.tile, sig.color),
                &name,
                "",
                false,
            );
        } else if name.ends_with(".json")
            && p.parent().and_then(|d| d.file_name()).is_some_and(|d| d == "presets")
            && hit(&name)
        {
            let patch = name.trim_end_matches(".json").to_string();
            let sig = theme::INSTRUMENT;
            if row(
                ui,
                depth,
                None,
                Icon::Keyboard,
                Some(sig.tile),
                sig.color,
                &patch,
                "Import",
                theme::ACCENT_TEXT,
                false,
                false,
            )
            .on_hover_text("Copy this patch into the project")
            .clicked()
            {
                ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique("import_preset"), p.clone()));
            }
        }
    }
}

/// A Decent Sampler preset: an instrument to drag onto a chain; a click plays it.
fn preset_row(ui: &mut Ui, depth: usize, path: &Path) {
    let sig = theme::INSTRUMENT;
    let name = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let id = backline_devices::decent::id_of(path);
    if item(ui, depth, Drag::Device(id.clone()), Icon::Keyboard, (sig.tile, sig.color), &name, "", false) {
        ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique("preview"), id));
    }
}

/// Where the browser is in playing an instrument.
pub(crate) struct Preview {
    asked: f64,
    /// When its notes began: once its samples were in.
    from: Option<f64>,
    sent: usize,
    released: bool,
}

/// What a preview plays: (seconds, note), then holds.
const PHRASE: [(f64, u8); 5] = [(0.0, 48), (0.12, 60), (0.24, 64), (0.36, 67), (0.48, 72)];
const HOLD: f64 = 1.8;
/// Seconds left to ring before the preview instance goes.
const TAIL: f64 = 6.0;
/// Longest wait for samples.
const WAIT: f64 = 20.0;

/// Starts the preview a click asked for and plays it on (call once per frame).
pub(crate) fn preview(ctx: &egui::Context, app: &mut App, v: &mut View) {
    let now = ctx.input(|i| i.time);
    if let Some(id) = ctx.data_mut(|d| d.remove_temp::<String>(egui::Id::unique("preview"))) {
        app.engine.preview(&app.settings, Some(&id));
        v.preview = Some((id, Preview { asked: now, from: None, sent: 0, released: false }));
    }
    let Some((id, p)) = &mut v.preview else { return };
    if p.from.is_none() {
        let loading =
            id.starts_with(backline_devices::decent::ID_PREFIX) && backline_devices::decent::samples(id).loading > 0;
        if !loading {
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
            app.engine.preview_midi([0x90, *note, 96]);
            p.sent += 1;
        }
        if !p.released && t >= HOLD {
            for (_, note) in PHRASE {
                app.engine.preview_midi([0x80, note, 0]);
            }
            p.released = true;
        }
        if t >= HOLD + TAIL {
            app.engine.preview(&app.settings, None);
            v.preview = None;
            return;
        }
    }
    ctx.request_repaint_after(std::time::Duration::from_millis(15));
}

/// Copies a patch picked in a library folder into the project (call once per frame).
pub(crate) fn import_pending(ui: &mut Ui, app: &mut App) {
    let Some(path) = ui.ctx().data_mut(|d| d.remove_temp::<std::path::PathBuf>(egui::Id::unique("import_preset")))
    else {
        return;
    };
    let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let name = backline_model::unique_name(&name, |n| app.project.presets.contains_key(n));
    let result = std::fs::read_to_string(&path)
        .map_err(|e| e.to_string())
        .and_then(|t| app.write_doc(&format!("presets/{name}.json"), &t));
    app.message = result.err();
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
            let id = egui::Id::unique(("device", &e.id));
            ui.dnd_drag_source(id, Drag::Device(e.id.clone()), |ui| {
                let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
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
            })
            .response
            .on_hover_cursor(egui::CursorIcon::Grab);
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
