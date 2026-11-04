//! Patches: what each keyboard plays. The patches in show order, the selected one's chain and
//! what is selected in it, its keyboard with the layers' key ranges, its controls, and where
//! they sit on a control surface.

use crate::browser::{self, Footer};
use crate::chain::{self, Ctl, Ctx, Op, Out};
use crate::icons::{self, Icon};
use crate::surfaces::{self, Draw};
use crate::widgets::{self, Look};
use crate::{Drag, Services, View, meters, theme};
use backline_app::App;
use backline_devices::ParamInfo;
use backline_engine::preset_key;
use backline_model::{BlockKind, Control, Curve, Preset, Slot, SlotKind, Target, path_to, unique_name, walk};
use egui::{
    Align, Align2, Color32, Key, Layout, Margin, Rect, Sense, Stroke, StrokeKind, TextEdit, Ui, Vec2, pos2, vec2,
};
use std::path::Path;
use web_time::Instant;

/// The patch editor never gets narrower than this; below it the page scrolls sideways.
const MIN_WIDTH: f32 = 820.0;
/// Below this, Controls and Surface stack.
const TWO_COLUMNS: f32 = 1000.0;
const TILE: Vec2 = vec2(156.0, 70.0);
/// How long a toast stays.
const TOAST: f32 = 6.0;

/// The patch open in the editor.
fn editing(app: &App) -> Option<String> {
    app.ui.preset.clone().filter(|n| app.project.presets.contains_key(n))
}

pub fn show(ui: &mut Ui, app: &mut App, v: &mut View, services: &Services) {
    browser::show(ui, app, v, services, Footer::Preview);
    // A click in the editor moves the selection off the browser's files.
    let work = ui.available_rect_before_wrap();
    if ui.input(|i| i.pointer.primary_clicked() && i.pointer.interact_pos().is_some_and(|p| work.contains(p))) {
        (v.file, v.folder) = (None, None);
    }
    v.hot = v.hot_next.take();
    if let Some(name) = editing(app) {
        let now = ui.input(|i| i.time);
        let key = preset_key(&name);
        let out = app.project.presets.get(&name).and_then(|p| p.chain.last()).map(|s| s.id.clone()).unwrap_or_default();
        v.meters.update(now, &key, app.engine.levels(&key), &out);
    }
    shortcuts(ui, app, v);
    let mut editor_rect = Rect::NOTHING;
    egui::ScrollArea::both().id_salt("patches").show(ui, |ui| {
        let w = ui.available_width().max(MIN_WIDTH);
        ui.set_width(w);
        ui.spacing_mut().item_spacing.y = 16.0;
        strip(ui, app, v);
        let Some(name) = editing(app) else {
            ui.add_space(60.0);
            ui.vertical_centered(|ui| ui.label(theme::tw("No patch selected", 22.0, 700.0, 92.0)));
            return;
        };
        editor_rect = editor(ui, app, v, &name);
        if w >= TWO_COLUMNS {
            let left = ((w - 16.0) / 2.2).floor();
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                ui.vertical(|ui| {
                    ui.set_width(left);
                    editor_rect = editor_rect.union(controls(ui, app, v, &name));
                });
                ui.vertical(|ui| {
                    ui.set_width(w - 16.0 - left);
                    surface(ui, app, v, &name);
                });
            });
        } else {
            editor_rect = editor_rect.union(controls(ui, app, v, &name));
            surface(ui, app, v, &name);
        }
    });
    // Picking ends with a click anywhere outside the editor and the controls.
    if v.pick.is_some()
        && ui.input(|i| i.pointer.primary_clicked())
        && ui.input(|i| i.pointer.interact_pos()).is_some_and(|p| !editor_rect.contains(p))
        && !ui.ctx().any_popup_open()
    {
        v.pick = None;
    }
    toast(ui, app, v);
    delete_dialog(ui.ctx(), app, v);
}

/// Del removes what was selected last, Esc goes up a level, F2 renames the patch, Cmd+D
/// duplicates it, left and right open the patch before or after it (with Alt: move its tile).
/// While something in Files is selected, Del, F2, left and right are theirs.
fn shortcuts(ui: &mut Ui, app: &mut App, v: &mut View) {
    if ui.ctx().egui_wants_keyboard_input() || v.deleting.is_some() || ui.ctx().any_popup_open() {
        return;
    }
    let files = v.file.is_some() || v.folder.is_some();
    let (del, esc, f2, dup, left, right, alt) = ui.input(|i| {
        let m = i.modifiers;
        (
            !m.command && (i.key_pressed(Key::Delete) || i.key_pressed(Key::Backspace)),
            i.key_pressed(Key::Escape),
            i.key_pressed(Key::F2),
            m.command && i.key_pressed(Key::D),
            !m.command && !m.shift && i.key_pressed(Key::ArrowLeft),
            !m.command && !m.shift && i.key_pressed(Key::ArrowRight),
            m.alt,
        )
    });
    let Some(name) = editing(app) else { return };
    if esc {
        if let Some(el) = &v.map {
            v.map = el.as_ref().map(|_| None);
        } else if v.pick.is_some() {
            v.pick = None;
        } else if v.layer.is_some() {
            v.layer = None;
        } else if let Some(id) = app.ui.device.clone() {
            let up =
                app.project.presets.get(&name).and_then(|p| path_to(&p.chain, &id)).and_then(|p| p.last().cloned());
            app.ui.device = up;
        }
    }
    if files {
        return;
    }
    if del {
        if let Some((rack, k)) = v.layer.clone() {
            remove_layer(app, v, &name, &rack, k);
        } else if let Some(id) = app.ui.device.clone() {
            remove_slot(app, v, &name, &id);
        } else {
            v.deleting = Some((name.clone(), None));
        }
    }
    if f2 {
        start_rename(ui.ctx(), &name);
    }
    if dup {
        app.duplicate_preset(&name);
    }
    if left || right {
        let order = app.project.patch_order();
        if let Some(i) = order.iter().position(|n| *n == name) {
            let to = if left { i.saturating_sub(1) } else { (i + 1).min(order.len() - 1) };
            if alt {
                app.project.move_patch(&name, to);
                app.commit("Move patch");
            } else if let Some(n) = order.get(to) {
                select(app, v, n);
            }
        }
    }
}

/// Puts control `ci` on surface element `el`, taking off whatever was there.
fn put(p: &mut Preset, ci: usize, el: &str) {
    for (i, c) in p.controls.iter_mut().enumerate() {
        if i == ci {
            c.element = Some(el.to_string());
        } else if c.element.as_deref() == Some(el) {
            c.element = None;
        }
    }
}

/// Puts a setting on surface element `el`. Elements take controls: the setting joins the control
/// already there, else the free control that turns just it, else a new one named after it.
/// Returns the control.
fn put_setting(p: &mut Preset, dev: &str, param: &str, el: &str) -> Option<usize> {
    let plugin = p.slot(dev).and_then(|s| s.plugin().map(String::from)).unwrap_or_default();
    let info = backline_devices::info(&plugin).and_then(|i| i.param(param))?;
    let target = Target { device: dev.into(), param: param.into(), min: info.min, max: info.max, curve: Curve::Linear };
    if let Some(ci) = p.controls.iter().position(|c| c.element.as_deref() == Some(el)) {
        let c = p.controls.get_mut(ci)?;
        if !c.targets.iter().any(|t| t.device == dev && t.param == param) {
            c.targets.push(target);
        }
        return Some(ci);
    }
    let free =
        |c: &Control| c.element.is_none() && matches!(c.targets.as_slice(), [t] if t.device == dev && t.param == param);
    let ci = match p.controls.iter().position(free) {
        Some(ci) => ci,
        None => {
            p.controls.push(Control { name: info.name.into(), element: None, targets: vec![target] });
            p.controls.len() - 1
        }
    };
    put(p, ci, el);
    Some(ci)
}

/// Where a control's travel (0..1) puts its first setting's current value.
fn travel(p: &Preset, c: &Control) -> f32 {
    let Some(t) = c.targets.first() else { return 0.5 };
    let Some(SlotKind::Device { plugin, params, .. }) = p.slot(&t.device).map(|s| &s.kind) else { return 0.5 };
    let Some(info) = backline_devices::info(plugin).and_then(|i| i.param(&t.param)) else { return 0.5 };
    if (t.max - t.min).abs() < f32::EPSILON {
        return 0.5;
    }
    let value = params.get(info.id).copied().unwrap_or(info.default);
    let want = ((value - t.min) / (t.max - t.min)).clamp(0.0, 1.0);
    // Curves rise: find the travel by halving.
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..20 {
        let mid = (lo + hi) / 2.0;
        if t.curve.apply(mid) < want {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    (lo + hi) / 2.0
}

/// Says what was just done, with Undo.
fn say(v: &mut View, text: String) {
    v.toast = Some((text, Instant::now()));
}

fn remove_slot(app: &mut App, v: &mut View, name: &str, id: &str) {
    let Some(p) = app.project.presets.get_mut(name) else { return };
    let Some(what) = p.slot(id).map(|s| chain::label(s).0) else { return };
    let up = path_to(&p.chain, id).and_then(|path| path.last().cloned());
    let from = up.as_deref().and_then(|u| p.slot(u)).map(|s| chain::label(s).0);
    if !chain::apply(&mut p.chain, id, Op::Remove) {
        return;
    }
    let ids = chain::slot_ids(&p.chain);
    for c in &mut p.controls {
        c.targets.retain(|t| ids.contains(&t.device));
    }
    app.ui.device = up;
    v.layer = None;
    app.commit("Remove device");
    say(
        v,
        match from {
            Some(f) => format!("Removed {what} from {f}"),
            None => format!("Removed {what}"),
        },
    );
}

fn remove_layer(app: &mut App, v: &mut View, name: &str, rack: &str, k: usize) {
    let Some(slot) = app.project.presets.get_mut(name).and_then(|p| p.slot_mut(rack)) else { return };
    let SlotKind::Layers { layers } = &mut slot.kind else { return };
    if k >= layers.len() {
        return;
    }
    let gone = layers.remove(k);
    v.layer = None;
    app.commit("Remove layer");
    say(v, format!("Removed the {} layer", gone.name));
}

fn toast(ui: &mut Ui, app: &mut App, v: &mut View) {
    let Some((text, at)) = v.toast.clone() else { return };
    if at.elapsed().as_secs_f32() > TOAST {
        v.toast = None;
        return;
    }
    let mut undo = false;
    egui::Area::new(egui::Id::unique("toast"))
        .anchor(Align2::CENTER_BOTTOM, vec2(0.0, -24.0))
        .order(egui::Order::Foreground)
        .show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).inner_margin(Margin { left: 14, right: 6, top: 6, bottom: 6 }).show(
                ui,
                |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 14.0;
                        ui.label(theme::t(&text, 13.5, 400.0));
                        let g = theme::galley(ui.painter(), "Undo", 13.5, 650.0, 100.0);
                        let key = widgets::cmd("Z");
                        let (rect, resp) = ui.allocate_exact_size(vec2(g.size().x + 64.0, 30.0), Sense::click());
                        let p = ui.painter();
                        if resp.hovered() {
                            p.rect_filled(rect, 7.0, theme::MENU_HOVER);
                        }
                        p.galley(pos2(rect.left() + 10.0, rect.center().y - g.size().y / 2.0), g, theme::ACCENT_TEXT);
                        widgets::kbd(p, pos2(rect.right() - 8.0, rect.center().y), Align2::RIGHT_CENTER, &key);
                        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Undo"));
                        undo = resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked();
                    });
                },
            );
        });
    if undo {
        app.undo();
        v.toast = None;
    }
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
}

/// What keeps a patch from loading, in a few words.
fn problem(app: &App, name: &str) -> Option<String> {
    let p = app.project.presets.get(name)?;
    let mut out = None;
    walk(&p.chain, &mut |s| {
        if out.is_some() {
            return;
        }
        if let Some(plugin) = s.plugin() {
            if backline_devices::kind(plugin).is_none() {
                out = Some("Device missing".to_string());
            } else if plugin.starts_with(backline_devices::decent::ID_PREFIX)
                && !backline_devices::decent::samples(plugin).failed.is_empty()
            {
                out = Some("Samples missing".to_string());
            }
        }
    });
    out.or_else(|| {
        let e = app.engine.errors().get(&preset_key(name))?;
        Some(if e.contains("itself") {
            "Holds itself".into()
        } else if e.contains("takes") || e.contains("mix") {
            "Chain doesn't connect".into()
        } else if e.contains("no preset") {
            "Patch missing".into()
        } else {
            "Can't load".into()
        })
    })
}

/// Songs that play `name`, by name.
fn songs_using(app: &App, name: &str) -> Vec<String> {
    app.project
        .songs
        .iter()
        .filter(|(_, s)| {
            std::iter::once(&s.main)
                .chain(s.scenes.values())
                .any(|t| t.blocks.iter().any(|b| matches!(&b.kind, BlockKind::Preset(p) if p.name == name)))
        })
        .map(|(n, _)| n.clone())
        .collect()
}

/// Songs, players and patches that play this patch, in words.
fn used_in(app: &App, name: &str) -> String {
    let songs = songs_using(app, name);
    let mut parents = Vec::new();
    for (n, p) in &app.project.presets {
        walk(&p.chain, &mut |s| {
            if matches!(&s.kind, SlotKind::Preset { preset } if preset == name) {
                parents.push(n.clone());
            }
        });
    }
    let players: Vec<String> = app
        .project
        .midi_players
        .iter()
        .filter(|(_, m)| m.instrument.as_deref() == Some(name))
        .map(|(n, _)| n.clone())
        .collect();
    if !songs.is_empty() {
        format!("Used in {}", crate::list_names(&songs))
    } else if !parents.is_empty() {
        format!("Part of {}", crate::list_names(&parents))
    } else if !players.is_empty() {
        format!("Plays the {} player", crate::list_names(&players))
    } else {
        "Not in a song yet".into()
    }
}

fn select(app: &mut App, v: &mut View, name: &str) {
    if app.ui.preset.as_deref() != Some(name) {
        app.ui.preset = Some(name.to_string());
        app.ui.device = None;
        app.sync();
    }
    v.layer = None;
    (v.file, v.folder) = (None, None);
    v.pick = None;
}

/// Writes `preset` as a new patch file in the first library folder.
fn save_to_library(app: &mut App, v: &mut View, name: &str, preset: &Preset) {
    let Some(dir) = app.settings.library_folders.first().cloned() else { return };
    let file = unique_name(name, |n| dir.join(format!("{n}.json")).exists());
    let path = dir.join(format!("{file}.json"));
    let result = serde_json::to_string_pretty(preset)
        .map_err(|e| e.to_string())
        .and_then(|json| backline_model::write_atomic(&path, &(json + "\n")).map_err(|e| e.to_string()));
    match result {
        Ok(()) => {
            let folder =
                dir.file_name().map_or_else(|| dir.display().to_string(), |n| n.to_string_lossy().into_owned());
            say(v, format!("Saved {file} to {folder}"));
        }
        Err(e) => app.message = Some(e),
    }
}

/// What a click in the strip asked for.
enum Act {
    Select(String),
    Rename(String),
    Duplicate(String),
    Reveal(String),
    Save(String),
    Delete(String),
    Move(String, usize),
    Add(String, usize),
}

/// Every patch of the project as a tile, in show order: select, level, mute, drag to reorder,
/// right-click for the rest. Then a button for a new one.
fn strip(ui: &mut Ui, app: &mut App, v: &mut View) {
    let order = app.project.patch_order();
    let payload = egui::DragAndDrop::payload::<Drag>(ui.ctx());
    let moving = payload.as_deref().and_then(|d| if let Drag::Tile(n) = d { Some(n.clone()) } else { None });
    let adding = payload.as_deref().and_then(|d| if let Drag::PatchFile(p) = d { Some(p.clone()) } else { None });
    let copying =
        payload.as_deref().is_some_and(|d| matches!(d, Drag::Preset(_) | Drag::PatchFile(_) | Drag::Device(_)));
    let mut act = None;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), TILE.y + 4.0), Sense::hover());
    let tiles = Rect::from_min_max(rect.min, pos2(rect.right() - 122.0, rect.bottom()));
    {
        let ui = &mut ui.new_child(egui::UiBuilder::new().max_rect(tiles).layout(Layout::left_to_right(Align::Min)));
        egui::ScrollArea::horizontal().id_salt("strip").show(ui, |ui| {
            let row = ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                ui.add_space(2.0);
                let mut slots = Vec::new();
                for name in &order {
                    let rect = tile(ui, app, v, name, moving.as_deref() == Some(name.as_str()), &mut act);
                    if moving.as_deref() != Some(name.as_str()) {
                        slots.push(rect);
                    }
                }
                ui.add_space(2.0);
                slots
            });
            let slots = row.inner;
            let area = row.response.rect.expand2(vec2(0.0, 2.0));
            let zone = ui.interact(area, ui.scope_id().with("strip_drop"), Sense::hover());
            if (moving.is_some() || adding.is_some())
                && let Some(pos) = ui.input(|i| i.pointer.hover_pos()).filter(|p| area.contains(*p))
            {
                let at = slots.iter().filter(|r| r.center().x < pos.x).count();
                let x = match (slots.get(at.wrapping_sub(1)), slots.get(at)) {
                    (_, Some(next)) => next.left() - 5.0,
                    (Some(last), None) => last.right() + 5.0,
                    (None, None) => area.left() + 2.0,
                };
                let bar = Rect::from_center_size(pos2(x, area.center().y), vec2(3.0, TILE.y));
                ui.painter().rect_filled(bar, 1.5, theme::ACCENT);
                if zone.dnd_release_payload::<Drag>().is_some() {
                    act = match (&moving, &adding) {
                        (Some(n), _) => Some(Act::Move(n.clone(), at)),
                        (_, Some(p)) => Some(Act::Add(p.clone(), at)),
                        _ => None,
                    };
                }
            }
        });
    }
    let button = Rect::from_min_size(pos2(rect.right() - 112.0, rect.top() + 2.0), vec2(112.0, TILE.y));
    let new = widgets::region(ui, button, |ui| new_button(ui, copying));
    // Dropped on it, a patch from Files (or a device) is copied in as a new patch.
    if copying
        && let Some(d) = new.dnd_release_payload::<Drag>()
        && let Some((name, p)) = browser::as_new_patch(app, &d)
    {
        let name = app.add_patch(&name, p, usize::MAX);
        select(app, v, &name);
    }
    let new = new.clicked();
    if let Some(name) = &moving
        && let Some(pos) = ui.ctx().pointer_interact_pos()
    {
        let layer = egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("tile_drag"));
        let p = ui.ctx().layer_painter(layer);
        let rect = Rect::from_min_size(pos + vec2(14.0, 10.0 - TILE.y), TILE);
        p.add(
            egui::epaint::Shadow { offset: [0, 16], blur: 36, spread: 0, color: Color32::from_black_alpha(150) }
                .as_shape(rect, 12.0),
        );
        paint_tile(&p, rect, app, name, true, theme::PANEL);
    }
    match act {
        Some(Act::Select(n)) => select(app, v, &n),
        Some(Act::Rename(n)) => start_rename(ui.ctx(), &n),
        Some(Act::Duplicate(n)) => _ = app.duplicate_preset(&n),
        Some(Act::Reveal(n)) => {
            v.devices = false;
            v.filter = browser::Filter::Patches;
            v.file = Some(browser::patch_path(app, &n));
            browser::reveal(ui.ctx());
        }
        Some(Act::Save(n)) => {
            if let Some(p) = app.project.presets.get(&n).cloned() {
                save_to_library(app, v, &n, &p);
            }
        }
        Some(Act::Delete(n)) => v.deleting = Some((n, None)),
        Some(Act::Move(n, at)) => {
            app.project.move_patch(&n, at);
            app.commit("Move patch");
        }
        Some(Act::Add(path, at)) => match chain::read_patch(&path) {
            Some(p) => {
                let name = app.add_patch(&browser::stem(Path::new(&path)), p, at);
                select(app, v, &name);
            }
            None => app.message = Some(format!("{path} isn't a patch")),
        },
        None => {}
    }
    if new {
        let name = unique_name("New patch", |n| app.project.presets.contains_key(n));
        app.project.presets.insert(name.clone(), Preset::default());
        app.project.move_patch(&name, usize::MAX);
        app.ui.preset = Some(name.clone());
        app.ui.device = None;
        app.commit("New patch");
        start_rename(ui.ctx(), &name);
    }
}

/// `takes`: what is being dragged can be dropped on it.
fn new_button(ui: &mut Ui, takes: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(112.0, TILE.y), Sense::click());
    let p = ui.painter();
    let over = takes && resp.contains_pointer();
    let hot = resp.hovered() || over;
    if over {
        p.rect_filled(rect, 12.0, theme::ACCENT.gamma_multiply(0.08));
    } else if hot {
        p.rect_filled(rect, 12.0, theme::GHOST_HOVER);
    }
    widgets::dashed(p, rect.shrink(0.75), 12.0, if over { theme::ACCENT } else { theme::DASH });
    let color = if hot { theme::TEXT2 } else { theme::TEXT3 };
    icons::paint(p, Rect::from_center_size(rect.center() - vec2(0.0, 10.0), Vec2::splat(18.0)), Icon::Plus, color);
    theme::text(p, rect.center() + vec2(0.0, 12.0), Align2::CENTER_CENTER, "New patch", 12.5, 400.0, color);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "New patch"));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The parts of a tile that don't take input: frame, kind, name, level line.
fn paint_tile(p: &egui::Painter, rect: Rect, app: &App, name: &str, selected: bool, fill: Color32) {
    let bad = problem(app, name).is_some();
    let stroke = if selected {
        Stroke::new(2.0, theme::ACCENT)
    } else if bad {
        Stroke::new(1.0, theme::PROBLEM_EDGE)
    } else {
        Stroke::new(1.0, theme::EDGE)
    };
    p.rect(rect, 12.0, fill, stroke, StrokeKind::Inside);
    let (icon, sig) = chain::patch_look(&app.project, name);
    let t = Rect::from_min_size(rect.min + vec2(12.0, 10.0), Vec2::splat(22.0));
    widgets::paint_tile(p, t, icon, sig.tile, sig.color);
    let renaming = p.ctx().data(|d| d.get_temp::<(String, String, bool)>(rename_id())).is_some_and(|r| r.0 == name);
    if !renaming {
        let at = pos2(t.right() + 8.0, t.center().y);
        theme::text_max(p, at, Align2::LEFT_CENTER, name, 14.0, 600.0, theme::TEXT, rect.right() - at.x - 30.0);
    }
}

/// What a tile's rename holds: (old name, typed text, whether the field had focus yet).
fn rename_id() -> egui::Id {
    egui::Id::unique("tile_rename")
}

/// A tile's name turns into a field (F2, a double-click, the menu).
fn start_rename(ctx: &egui::Context, name: &str) {
    ctx.data_mut(|d| d.insert_temp(rename_id(), (name.to_string(), name.to_string(), false)));
}

/// One tile; returns its rect. `lifted`: it is being dragged, so its place shows open.
fn tile(ui: &mut Ui, app: &mut App, v: &mut View, name: &str, lifted: bool, act: &mut Option<Act>) -> Rect {
    let (rect, resp) = ui.allocate_exact_size(TILE, Sense::click_and_drag());
    if lifted {
        widgets::dashed(ui.painter(), rect.shrink(0.75), 12.0, theme::DASH);
        return rect;
    }
    let selected = app.ui.preset.as_deref() == Some(name);
    // A tile just selected (a new patch, say) scrolls into view.
    if selected && v.shown_tile.as_deref() != Some(name) {
        resp.scroll_to_me(None);
        v.shown_tile = Some(name.to_string());
    }
    let fill = if resp.hovered() && !selected { theme::NAV_HOVER } else { theme::PANEL };
    paint_tile(ui.painter(), rect, app, name, selected, fill);
    let sig = chain::patch_look(&app.project, name).1;
    let level = v.meters.tile(name, app.engine.meter(&preset_key(name)));
    let line = Rect::from_min_max(pos2(rect.left() + 8.0, rect.top()), pos2(rect.right() - 8.0, rect.bottom() - 1.0));
    meters::line(
        ui.painter(),
        line,
        level,
        if sig.color == theme::MIDI.color { sig.color } else { theme::AUDIO.color },
    );
    let name_rect = Rect::from_min_max(rect.min + vec2(40.0, 6.0), pos2(rect.right() - 30.0, rect.top() + 36.0));
    if rename_field(ui, app, name, name_rect) {
        return rect;
    }
    let bad = problem(app, name);
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, name));
    if resp.drag_started() {
        egui::DragAndDrop::set_payload(ui.ctx(), Drag::Tile(name.to_string()));
    }
    if resp.clicked() {
        *act = Some(Act::Select(name.to_string()));
    }
    if resp.double_clicked() && name_rect.contains(resp.interact_pointer_pos().unwrap_or_default()) {
        *act = Some(Act::Rename(name.to_string()));
    }
    let library = !app.settings.library_folders.is_empty();
    resp.context_menu(|ui| {
        ui.set_width(240.0);
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.add_space(10.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.label(theme::t(name, 13.5, 650.0));
                widgets::label(ui, &used_in(app, name));
            });
        });
        ui.add_space(4.0);
        ui.separator();
        if widgets::action_key(ui, Icon::Pencil, "Rename", "F2", false).clicked() {
            *act = Some(Act::Rename(name.to_string()));
        }
        if widgets::action_key(ui, Icon::Plus, "Duplicate", &widgets::cmd("D"), false).clicked() {
            *act = Some(Act::Duplicate(name.to_string()));
        }
        if widgets::action(ui, Icon::Folder, "Show in Files").clicked() {
            *act = Some(Act::Reveal(name.to_string()));
        }
        ui.add_enabled_ui(library, |ui| {
            if widgets::action(ui, Icon::Star, "Save a copy to library").clicked() {
                *act = Some(Act::Save(name.to_string()));
            }
        });
        ui.separator();
        if widgets::action_key(ui, Icon::Trash, "Delete", "Del", true).clicked() {
            *act = Some(Act::Delete(name.to_string()));
        }
    });
    let mute = Rect::from_min_size(pos2(rect.right() - 32.0, rect.top() + 8.0), Vec2::splat(26.0));
    let Some(preset) = app.project.presets.get_mut(name) else { return rect };
    let mut changed = false;
    widgets::region(ui, mute, |ui| {
        let (icon, tip, color) = if preset.mute {
            (Icon::Mute, format!("{name} is muted: click to hear it"), theme::PROBLEM)
        } else {
            (Icon::Speaker, format!("Mute {name}"), theme::TEXT3)
        };
        if widgets::icon_button_sized(ui, icon, &tip, 26.0, color).clicked() {
            preset.mute = !preset.mute;
            changed = true;
        }
    });
    let low = Rect::from_min_max(
        pos2(rect.left() + 12.0, rect.bottom() - 26.0),
        pos2(rect.right() - 12.0, rect.bottom() - 12.0),
    );
    if let Some(why) = bad {
        let p = ui.painter();
        icons::paint(
            p,
            Rect::from_min_size(pos2(low.left(), low.center().y - 7.0), Vec2::splat(14.0)),
            Icon::Alert,
            theme::PROBLEM,
        );
        theme::text_max(
            p,
            pos2(low.left() + 20.0, low.center().y),
            Align2::LEFT_CENTER,
            &why,
            12.5,
            400.0,
            theme::PROBLEM,
            low.width() - 20.0,
        );
    } else {
        let level = Rect::from_min_max(low.min, pos2(low.right() - 44.0, low.max.y));
        widgets::region(ui, level, |ui| {
            let mut t = (preset.volume_db + 60.0) / 66.0;
            let r = widgets::slider(ui, &mut t, level.width());
            if r.changed() {
                preset.volume_db = (t * 66.0 - 60.0).round().clamp(-60.0, 6.0);
                changed = true;
            }
            if r.double_clicked() {
                preset.volume_db = 0.0;
                changed = true;
            }
        });
        let db = if preset.volume_db < -0.5 {
            format!("−{:.0} dB", -preset.volume_db)
        } else {
            format!("{:.0} dB", preset.volume_db)
        };
        theme::text(
            ui.painter(),
            pos2(low.right(), low.center().y),
            Align2::RIGHT_CENTER,
            &db,
            12.0,
            400.0,
            theme::TEXT3,
        );
    }
    if changed {
        app.commit("Mixer");
    }
    rect
}

/// The tile's name as a field while it is renamed: Enter or clicking away saves, Esc keeps the
/// old name, a taken name is underlined in red and not saved. True while renaming.
fn rename_field(ui: &mut Ui, app: &mut App, name: &str, rect: Rect) -> bool {
    let id = rename_id();
    let Some((of, mut buf, started)) = ui.data(|d| d.get_temp::<(String, String, bool)>(id)).filter(|r| r.0 == name)
    else {
        return false;
    };
    let new = buf.trim().to_string();
    let taken = new != of && app.project.presets.contains_key(&new);
    let bad = taken || !backline_model::valid_name(&new);
    let field = TextEdit::singleline(&mut buf)
        .frame(egui::Frame::new().fill(theme::FIELD).corner_radius(6).inner_margin(Margin::symmetric(5, 3)))
        .font(theme::semibold(14.0))
        .desired_width(rect.width() - 12.0);
    let r = widgets::region(ui, Rect::from_min_size(rect.min + vec2(-4.0, 4.0), vec2(rect.width(), 24.0)), |ui| {
        ui.add(field)
    });
    let p = ui.painter();
    let line = if bad { theme::PROBLEM } else { theme::ACCENT };
    p.rect_stroke(r.rect, 6.0, Stroke::new(1.0, line), StrokeKind::Inside);
    if taken {
        r.clone().on_hover_text(format!("{new} is taken"));
        egui::Tooltip::always_open(ui.ctx().clone(), ui.layer_id(), r.id, egui::PopupAnchor::ParentRect(r.rect))
            .show(|ui| ui.label(theme::t(format!("{new} is taken"), 12.5, 400.0).color(theme::PROBLEM_TEXT)));
    }
    if !started {
        r.request_focus();
        if let Some(mut state) = TextEdit::load_state(ui.ctx(), r.id) {
            state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                egui::text::CCursor::new(0),
                egui::text::CCursor::new(buf.chars().count()),
            )));
            state.store(ui.ctx(), r.id);
        }
    }
    let (enter, esc) = ui.input(|i| (i.key_pressed(Key::Enter), i.key_pressed(Key::Escape)));
    let done = started && (!r.has_focus() || enter || esc);
    if done && enter && bad {
        r.request_focus();
        ui.data_mut(|d| d.insert_temp(id, (of, buf, true)));
        return true;
    }
    if done {
        ui.data_mut(|d| d.remove::<(String, String, bool)>(id));
        if !esc && !bad && new != of {
            app.message = app.rename_preset(&of, &new).err();
        }
    } else {
        ui.data_mut(|d| d.insert_temp(id, (of, buf, true)));
    }
    true
}

/// Asks before deleting a patch file: which songs use it and what they play instead.
fn delete_dialog(ctx: &egui::Context, app: &mut App, v: &mut View) {
    let Some((name, mut instead)) = v.deleting.clone() else { return };
    if !app.project.presets.contains_key(&name) {
        v.deleting = None;
        return;
    }
    let songs = songs_using(app, &name);
    let others: Vec<String> = app.project.patch_order().into_iter().filter(|n| *n != name).collect();
    let mut go = None;
    let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(18);
    let modal = egui::Modal::new(egui::Id::unique("delete_patch")).frame(frame).show(ctx, |ui| {
        let keys = widgets::Confirm::read(ui, &name);
        ui.set_width(380.0);
        ui.spacing_mut().item_spacing.y = 10.0;
        ui.label(theme::t(format!("Delete {name}?"), 16.0, 650.0));
        if songs.is_empty() {
            ui.label(theme::t("No song uses it.", 13.5, 400.0).color(theme::TEXT2));
        } else {
            let text = format!(
                "{} {} it. They'll start with no sound until you pick another patch for them.",
                crate::list_names(&songs),
                if songs.len() == 1 { "uses" } else { "use" }
            );
            ui.add(egui::Label::new(theme::t(text, 13.5, 400.0).color(theme::TEXT2)).wrap());
            widgets::label(
                ui,
                if songs.len() == 1 { "In that song, use instead" } else { "In those songs, use instead" },
            );
            let shown = instead.clone().unwrap_or_else(|| "No patch".into());
            widgets::select(ui, "instead", &shown, ui.available_width(), |ui| {
                if widgets::item(ui, instead.is_none(), "No patch").clicked() {
                    instead = None;
                }
                for n in &others {
                    if widgets::item(ui, instead.as_deref() == Some(n), n).clicked() {
                        instead = Some(n.clone());
                    }
                }
            });
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            widgets::label(ui, &format!("Deletes presets/{name}.json."));
            go = keys.buttons(ui, "Delete");
        });
    });
    if modal.should_close() && go.is_none() {
        go = Some(false);
    }
    match go {
        Some(true) => {
            v.deleting = None;
            if v.file.as_ref() == Some(&browser::patch_path(app, &name)) {
                v.file = None;
            }
            delete_patch(app, &name, instead.as_deref());
            say(v, format!("Deleted {name}"));
        }
        Some(false) => v.deleting = None,
        None => v.deleting = Some((name, instead)),
    }
}

/// Deletes a patch; songs, players and patches that played it play `instead` (or nothing).
fn delete_patch(app: &mut App, name: &str, instead: Option<&str>) {
    let order = app.project.patch_order();
    let at = order.iter().position(|n| n == name).unwrap_or(0);
    let p = &mut app.project;
    if let Some(new) = instead {
        for song in p.songs.values_mut() {
            for t in std::iter::once(&mut song.main).chain(song.scenes.values_mut()) {
                for b in &mut t.blocks {
                    if let BlockKind::Preset(x) = &mut b.kind
                        && x.name == name
                    {
                        x.name = new.into();
                    }
                }
            }
        }
    }
    for m in p.midi_players.values_mut() {
        if m.instrument.as_deref() == Some(name) {
            m.instrument = instead.map(String::from);
        }
    }
    p.presets.remove(name);
    p.meta.patches.retain(|n| n != name);
    let rest: Vec<&String> = order.iter().filter(|n| *n != name).collect();
    app.ui.preset = rest.get(at.min(rest.len().saturating_sub(1))).map(|n| (*n).clone());
    app.ui.device = None;
    app.commit("Delete patch");
}

/// The patch's chain, what is selected in it, and its keyboard. Returns where it is.
fn editor(ui: &mut Ui, app: &mut App, v: &mut View, name: &str) -> Rect {
    let frame = widgets::panel().corner_radius(14).inner_margin(Margin { left: 24, right: 24, top: 22, bottom: 18 });
    frame
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 10.0;
            if let Some(e) = app.engine.errors().get(&preset_key(name)) {
                ui.horizontal(|ui| {
                    widgets::tile(ui, Icon::Alert, theme::PROBLEM_FILL, theme::PROBLEM_TEXT, 22.0);
                    ui.label(theme::t(widgets::sentence(e), 13.0, 400.0).color(theme::PROBLEM_TEXT));
                });
            }
            let drag = egui::DragAndDrop::payload::<Drag>(ui.ctx());
            let Some(preset) = app.project.presets.get(name) else { return };
            let fits = chain::Fits::new(&app.project, name, &preset.chain, drag.as_deref());
            let ctls: Vec<Ctl> = preset
                .controls
                .iter()
                .map(|c| Ctl {
                    name: c.name.clone(),
                    element: c.element.clone(),
                    params: c.targets.iter().map(|t| (t.device.clone(), t.param.clone())).collect(),
                })
                .collect();
            let output = backline_model::MASTER;
            // A control turned from the screen moves the knobs it turns.
            let live: Vec<((String, String), f32)> = v
                .trying
                .and_then(|(ci, t)| preset.controls.get(ci).map(|c| (c, t)))
                .map(|(c, t)| c.targets.iter().map(|x| ((x.device.clone(), x.param.clone()), x.value(t))).collect())
                .unwrap_or_default();
            let library = !app.settings.library_folders.is_empty();
            let mut out = Out::default();
            let Some(p) = app.project.presets.get_mut(name) else { return };
            let mut cx = Ctx {
                fits: &fits,
                controls: &ctls,
                hot: v.hot,
                pick: v.pick,
                map: v.map.clone().flatten(),
                live,
                meters: Some(&mut v.meters),
                selected: &mut app.ui.device,
                layer: &mut v.layer,
                out: &mut out,
                ids: chain::slot_ids(&p.chain),
                library,
            };
            chain::patch(ui, &mut p.chain, &mut cx, "All keyboards", output);
            if let Some((dev, param)) = out.picked.take() {
                if let Some(Some(el)) = &v.map {
                    v.reveal_control = put_setting(p, &dev, &param, el);
                    v.map = Some(None);
                } else if let Some(c) = v.pick {
                    chain::toggle_target(&mut p.chain, &mut p.controls, c, &dev, &param);
                }
                out.changed = true;
            }
            if let Some((to, target, label)) = out.to_control.take() {
                chain::add_target(&mut p.controls, to, target, &label);
                out.changed = true;
            }
            if out.changed {
                app.commit("Edit patch");
            }
            match out.op.take() {
                Some((id, Op::Remove)) => remove_slot(app, v, name, &id),
                Some((id, o)) => {
                    if let Some(p) = app.project.presets.get_mut(name)
                        && chain::apply(&mut p.chain, &id, o)
                    {
                        app.commit("Move device");
                    }
                }
                None => {}
            }
            if let Some((from, chain)) = out.save.take() {
                save_to_library(app, v, &from, &Preset { chain, ..Default::default() });
            }
            if let Some(p) = out.open_preset {
                select(app, v, &p);
            }
            if let Some(slot) = out.open_editor {
                let key = preset_key(name);
                app.message = app.engine.open_editor(&key, &key, &slot).err();
            }
            ui.add_space(4.0);
            keyboard(ui, app, v, name);
        })
        .response
        .rect
}

const KEYS: [(Key, u8); 13] = [
    (Key::A, 0),
    (Key::W, 1),
    (Key::S, 2),
    (Key::E, 3),
    (Key::D, 4),
    (Key::F, 5),
    (Key::T, 6),
    (Key::G, 7),
    (Key::Y, 8),
    (Key::H, 9),
    (Key::U, 10),
    (Key::J, 11),
    (Key::K, 12),
];

const LOW: u8 = 36;
const WHITE: usize = 36;

/// The note whose key is nearest to `x` on a keyboard drawn in `rect`.
fn note_at(rect: Rect, x: f32) -> u8 {
    let mut best = (f32::INFINITY, LOW);
    for n in LOW..=127 {
        let (a, b) = widgets::key_span(rect, LOW, WHITE, n);
        if a > rect.right() {
            break;
        }
        let d = ((a + b) / 2.0 - x).abs();
        if d < best.0 {
            best = (d, n);
        }
    }
    best.1
}

/// Which part of a key range bar is dragged.
#[derive(Clone, Copy, PartialEq)]
enum Grip {
    Low,
    High,
    /// The whole range; the note grabbed was this far above its low end.
    Both(i32),
}

/// The keys each layer of the patch's rack plays, as bars to drag: an end moves that end, the
/// middle moves the range. Returns the layer being dragged or hovered, for lighting its keys.
fn ranges(ui: &mut Ui, app: &mut App, name: &str, keys: Rect) -> Option<([u8; 2], Color32)> {
    let p = app.project.presets.get_mut(name)?;
    let layers = p.chain.iter_mut().find_map(|s| match &mut s.kind {
        SlotKind::Layers { layers } => Some(layers),
        _ => None,
    })?;
    if layers.is_empty() {
        return None;
    }
    let (rect, _) = ui.allocate_exact_size(vec2(keys.width(), layers.len() as f32 * 28.0), Sense::hover());
    let keys = Rect::from_min_size(pos2(rect.left(), keys.top()), keys.size());
    let p = ui.painter().clone();
    let high = (LOW..=127)
        .take_while(|n| widgets::key_span(keys, LOW, WHITE, *n).1 <= keys.right() + 0.5)
        .last()
        .unwrap_or(127);
    let grip_id = ui.scope_id().with("range_grip");
    let mut lit = None;
    let mut changed = false;
    for (i, l) in layers.iter_mut().enumerate() {
        let [lo, hi] = l.keys;
        let a = widgets::key_span(keys, LOW, WHITE, lo.max(LOW)).0;
        let b = widgets::key_span(keys, LOW, WHITE, hi.min(high)).1;
        if b <= a {
            continue;
        }
        let color = chain::layer_color(i);
        let bar =
            Rect::from_min_max(pos2(a, rect.top() + i as f32 * 28.0), pos2(b, rect.top() + i as f32 * 28.0 + 22.0));
        let ends = [
            Rect::from_center_size(pos2(bar.left() + 5.0, bar.center().y), vec2(14.0, 22.0)),
            Rect::from_center_size(pos2(bar.right() - 5.0, bar.center().y), vec2(14.0, 22.0)),
        ];
        let id = ui.scope_id().with(("range", i));
        let mid = ui.interact(bar, id, Sense::drag()).on_hover_cursor(egui::CursorIcon::Grab);
        let lo_r =
            ui.interact(ends[0], id.with("lo"), Sense::drag()).on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
        let hi_r =
            ui.interact(ends[1], id.with("hi"), Sense::drag()).on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
        let range = format!("{} to {}", widgets::note_name(lo), widgets::note_name(hi));
        mid.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Slider, true, format!("{} keys, {range}", l.name)));
        lo_r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Slider, true, format!("{} lowest key", l.name)));
        hi_r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Slider, true, format!("{} highest key", l.name)));
        let pointer = ui.input(|i| i.pointer.interact_pos());
        let mut tip = None;
        for (r, grip) in [(&lo_r, Grip::Low), (&hi_r, Grip::High), (&mid, Grip::Both(0))] {
            if r.drag_started()
                && let Some(pos) = pointer
            {
                let g = match grip {
                    Grip::Both(_) => Grip::Both(i32::from(note_at(keys, pos.x)) - i32::from(lo)),
                    g => g,
                };
                ui.data_mut(|d| d.insert_temp(grip_id, (i, g)));
            }
            if r.dragged()
                && let Some(pos) = pointer
                && let Some((k, g)) = ui.data(|d| d.get_temp::<(usize, Grip)>(grip_id))
                && k == i
            {
                let n = i32::from(note_at(keys, pos.x));
                let [lo0, hi0] = [i32::from(l.keys[0]), i32::from(l.keys[1])];
                let new = match g {
                    Grip::Low => [n.min(hi0), hi0],
                    Grip::High => [lo0, n.max(lo0)],
                    Grip::Both(off) => {
                        let w = hi0 - lo0;
                        let lo = (n - off).clamp(0, 127 - w);
                        [lo, lo + w]
                    }
                };
                let new = [new[0].clamp(0, 127) as u8, new[1].clamp(0, 127) as u8];
                if new != l.keys {
                    l.keys = new;
                    changed = true;
                }
                tip = Some(match g {
                    Grip::Low => widgets::note_name(l.keys[0]),
                    Grip::High => widgets::note_name(l.keys[1]),
                    Grip::Both(_) => format!("{} to {}", widgets::note_name(l.keys[0]), widgets::note_name(l.keys[1])),
                });
            }
        }
        let active = mid.dragged() || lo_r.dragged() || hi_r.dragged();
        if active || mid.hovered() || lo_r.hovered() || hi_r.hovered() {
            lit = Some((l.keys, color));
        }
        let lifted = active
            && ui.data(|d| d.get_temp::<(usize, Grip)>(grip_id)).is_some_and(|(_, g)| matches!(g, Grip::Both(_)));
        if lifted {
            p.add(
                egui::epaint::Shadow { offset: [0, 10], blur: 24, spread: 0, color: Color32::from_black_alpha(140) }
                    .as_shape(bar, 6.0),
            );
        }
        p.rect(bar, 6.0, color.gamma_multiply(0.22), Stroke::new(1.0, color.gamma_multiply(0.6)), StrokeKind::Inside);
        for (k, e) in ends.iter().enumerate() {
            let hot = if k == 0 { lo_r.hovered() || lo_r.dragged() } else { hi_r.hovered() || hi_r.dragged() };
            let size = if hot { vec2(6.0, 18.0) } else { vec2(4.0, 12.0) };
            p.rect_filled(Rect::from_center_size(e.center(), size), 2.0, if hot { theme::TEXT } else { color });
        }
        // An end past the drawn keys.
        for (cut, x, icon) in [(lo < LOW, bar.left() - 9.0, Icon::Left), (hi > high, bar.right() + 9.0, Icon::Right)] {
            if cut {
                icons::paint(&p, Rect::from_center_size(pos2(x, bar.center().y), Vec2::splat(12.0)), icon, color);
            }
        }
        let label = theme::text_max(
            &p,
            pos2(bar.left() + 16.0, bar.center().y),
            Align2::LEFT_CENTER,
            &l.name,
            12.0,
            650.0,
            theme::TEXT,
            bar.width() - 32.0,
        );
        let range = format!("{} to {}", widgets::note_name(l.keys[0]), widgets::note_name(l.keys[1]));
        theme::text_max(
            &p,
            pos2(label.right() + 8.0, bar.center().y),
            Align2::LEFT_CENTER,
            &range,
            11.5,
            400.0,
            theme::TEXT2,
            bar.right() - label.right() - 24.0,
        );
        if let Some(t) = tip {
            let g = theme::galley(&p, &t, 12.0, 650.0, 300.0);
            let x = match ui.data(|d| d.get_temp::<(usize, Grip)>(grip_id)).map(|g| g.1) {
                Some(Grip::Low) => bar.left(),
                Some(Grip::High) => bar.right(),
                _ => bar.center().x,
            };
            let chip = Rect::from_center_size(pos2(x, bar.top() - 14.0), g.size() + vec2(16.0, 8.0));
            let top = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("range_tip")));
            top.rect(chip, 7.0, theme::MENU_HOVER, Stroke::new(1.0, theme::LINE), StrokeKind::Inside);
            top.galley(chip.center() - g.size() / 2.0, g, theme::TEXT);
        }
    }
    if changed {
        app.commit("Key range");
    }
    lit
}

/// The keys the patch's layers cover, then a keyboard to play it: mouse, the computer keys
/// A to K (Z and X shift the octave), or any MIDI keyboard.
fn keyboard(ui: &mut Ui, app: &mut App, v: &mut View, name: &str) {
    let key = preset_key(name);
    let mut notes = Vec::new();
    if !ui.ctx().egui_wants_keyboard_input() {
        let low = (v.octave.clamp(0, 8) * 12) as u8;
        ui.input(|i| {
            for e in &i.events {
                if let egui::Event::Key { key: k, pressed, repeat: false, modifiers, .. } = e {
                    if modifiers.command || modifiers.alt {
                        continue;
                    }
                    match k {
                        Key::Z if *pressed => v.octave = (v.octave - 1).max(1),
                        Key::X if *pressed => v.octave = (v.octave + 1).min(8),
                        _ => {
                            if let Some((_, off)) = KEYS.iter().find(|(kk, _)| kk == k) {
                                notes.push((low + 12 + off, *pressed));
                            }
                        }
                    }
                }
            }
        });
    }
    let width = ui.available_width();
    let keys = Rect::from_min_size(ui.cursor().min, vec2(width, 84.0));
    let lit_range = ranges(ui, app, name, keys);
    let color_of =
        |n: u8| lit_range.filter(|(r, _)| (r[0]..=r[1]).contains(&n)).map_or(theme::INSTRUMENT.color, |(_, c)| c);
    let mut lit: Vec<(u8, Color32)> = Vec::new();
    if let Some(([lo, hi], c)) = lit_range {
        lit.extend((lo..=hi).map(|n| (n, c.gamma_multiply(0.55))));
    }
    lit.extend(v.keys_down.iter().map(|n| (*n, color_of(*n))));
    lit.extend(v.mouse_note.map(|n| (n, color_of(n))));
    lit.reverse();
    notes.extend(widgets::keyboard(ui, LOW, WHITE, &lit, &mut v.mouse_note, 84.0));
    for (n, on) in notes {
        if on {
            v.keys_down.push(n);
        } else {
            v.keys_down.retain(|x| *x != n);
        }
        app.engine.midi(&key, if on { [0x90, n, 100] } else { [0x80, n, 0] });
    }
    let octave = widgets::note_name((v.octave.clamp(0, 8) * 12 + 12) as u8);
    widgets::hint(
        ui,
        &format!(
            "Play with the mouse, any MIDI keyboard, or the computer keys A to K from {octave} (Z and X shift the octave)."
        ),
    );
}

/// How a control's travel bends, in words.
fn curve_tip(c: Curve) -> &'static str {
    match c {
        Curve::Linear => "Response: straight. Click to change.",
        Curve::Exponential => "Response: rises slowly, then fast. Click to change.",
        Curve::Logarithmic => "Response: rises fast, then slowly. Click to change.",
        Curve::S => "Response: slow at both ends. Click to change.",
    }
}

/// A button that shows a curve's shape; each click picks the next one.
fn curve_button(ui: &mut Ui, curve: &mut Curve) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::click());
    let p = ui.painter();
    p.rect_filled(rect, 8.0, if resp.hovered() { theme::RAISED_HOVER } else { theme::RAISED });
    let r = rect.shrink(8.0);
    let pts: Vec<egui::Pos2> = (0..=16)
        .map(|i| i as f32 / 16.0)
        .map(|t| pos2(r.left() + t * r.width(), r.bottom() - curve.apply(t) * r.height()))
        .collect();
    p.add(egui::Shape::line(pts, Stroke::new(1.75, theme::TEXT)));
    let clicked = resp.on_hover_text(curve_tip(*curve)).on_hover_cursor(egui::CursorIcon::PointingHand).clicked();
    if clicked {
        let i = Curve::ALL.iter().position(|c| c == curve).unwrap_or(0);
        *curve = Curve::ALL.get((i + 1) % Curve::ALL.len()).copied().unwrap_or(Curve::Linear);
    }
    clicked
}

/// A device setting a control can turn: where the device sits, the device, the setting.
struct Setting {
    path: String,
    device: String,
    param: &'static ParamInfo,
}

/// Every setting in a chain, nested devices by their path ("Layers › Piano › Room Reverb").
fn settings(chain: &[Slot]) -> Vec<Setting> {
    fn go(chain: &[Slot], path: &str, out: &mut Vec<Setting>) {
        for s in chain {
            let name = chain::label(s).0;
            let here = if path.is_empty() { name.clone() } else { format!("{path} › {name}") };
            match &s.kind {
                SlotKind::Device { plugin, .. } => {
                    for p in backline_devices::info(plugin).map(|i| i.params).unwrap_or_default() {
                        out.push(Setting { path: here.clone(), device: s.id.clone(), param: p });
                    }
                }
                SlotKind::Layers { layers } => {
                    for l in layers {
                        go(&l.chain, &format!("{here} › {}", l.name), out);
                    }
                }
                SlotKind::Chain { chain, .. } => go(chain, &here, out),
                SlotKind::Preset { .. } => {}
            }
        }
    }
    let mut out = Vec::new();
    go(chain, "", &mut out);
    out
}

/// "Plate Reverb · Mix".
fn setting_name(all: &[Setting], device: &str, param: &str) -> String {
    match all.iter().find(|s| s.device == device && s.param.id == param) {
        Some(s) => format!("{} · {}", s.path.rsplit(" › ").next().unwrap_or(&s.path), s.param.name),
        None => format!("{device} · {param}"),
    }
}

/// The controls: knobs the musician cares about, each turning device settings. Returns where
/// they are.
fn controls(ui: &mut Ui, app: &mut App, v: &mut View, name: &str) -> Rect {
    let surface_name = app.project.presets.get(name).map(|p| p.surface.clone()).unwrap_or_default();
    let key = preset_key(name);
    widgets::panel()
        .inner_margin(Margin { left: 20, right: 20, top: 18, bottom: 20 })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 12.0;
            let mut add = false;
            ui.horizontal(|ui| {
                ui.label(theme::t("Controls", 16.0, 650.0));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    add = widgets::button(ui, Look::Secondary, Some(Icon::Plus), "Add control", 30.0).clicked();
                });
            });
            let inst = app.engine.instance(&key);
            let starts: Vec<f32> = app
                .project
                .presets
                .get(name)
                .map(|p| p.controls.iter().map(|c| travel(p, c)).collect())
                .unwrap_or_default();
            let Some(p) = app.project.presets.get_mut(name) else { return };
            let all = settings(&p.chain);
            let mut changed = add;
            if add {
                let n = p.controls.len() + 1;
                p.controls.push(Control { name: format!("Control {n}"), ..Default::default() });
            }
            let mut remove = None;
            let mut picked = None;
            let mut mapped = None;
            for (ci, c) in p.controls.iter_mut().enumerate() {
                let open_id = egui::Id::unique(("control_open", name, ci));
                let reveal = v.reveal_control == Some(ci);
                let mut open = ui.data(|d| d.get_temp(open_id)).unwrap_or(ci == 0) || v.pick == Some(ci) || reveal;
                let mut at =
                    inst.and_then(|n| v.controls.get(&(n, ci)).copied()).or(starts.get(ci).copied()).unwrap_or(0.5);
                let hot = v.hot == Some(ci) || v.pick == Some(ci);
                let card = widgets::card()
                    .inner_margin(Margin::symmetric(14, 12))
                    .stroke(Stroke::new(1.0, if hot { theme::ACCENT_EDGE } else { theme::CARD }))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 12.0;
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 10.0;
                            let grip = ui.dnd_drag_source(
                                egui::Id::unique(("control_drag", name, ci)),
                                Drag::Control(ci),
                                |ui| {
                                    let (r, _) = ui.allocate_exact_size(vec2(14.0, 26.0), Sense::hover());
                                    icons::paint(
                                        ui.painter(),
                                        Rect::from_center_size(r.center(), Vec2::splat(14.0)),
                                        Icon::Grip,
                                        theme::TEXT3,
                                    );
                                },
                            );
                            grip.response
                                .on_hover_text("Drag onto a knob, fader or pad")
                                .on_hover_cursor(egui::CursorIcon::Grab);
                            // Try it: turns the control as its surface element would.
                            let dial = widgets::dial(ui, &mut at, 26.0, theme::ACCENT);
                            let label = format!("Try {}", c.name);
                            dial.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Slider, true, &label));
                            if dial.changed() {
                                app.engine.turn(&key, ci, at);
                                if let Some(n) = inst {
                                    v.controls.insert((n, ci), at);
                                }
                            }
                            if dial.dragged() {
                                v.trying = Some((ci, at));
                            } else if v.trying.is_some_and(|(k, _)| k == ci) {
                                v.trying = None;
                            }
                            let g = theme::galley(ui.painter(), &c.name, 14.0, 600.0, f32::INFINITY);
                            changed |= widgets::inline_field(ui, &mut c.name, (g.size().x + 12.0).clamp(60.0, 180.0))
                                .changed();
                            let summary = match c.targets.as_slice() {
                                [] => String::new(),
                                [t] => match all.iter().find(|s| s.device == t.device && s.param.id == t.param) {
                                    Some(s) => format!(
                                        "{} {}, {} to {}",
                                        s.path.rsplit(" › ").next().unwrap_or_default(),
                                        s.param.name,
                                        s.param.format(t.min),
                                        s.param.format(t.max)
                                    ),
                                    None => setting_name(&all, &t.device, &t.param),
                                },
                                many => format!("{} settings", many.len()),
                            };
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                let (icon, tip) = if open { (Icon::Up, "Collapse") } else { (Icon::Down, "Expand") };
                                if widgets::icon_button_sized(ui, icon, tip, 26.0, theme::TEXT3).clicked() {
                                    open = !open;
                                }
                                if let Some(e) = &c.element {
                                    widgets::chip(ui, e, theme::ACCENT_FILL, theme::ACCENT_TEXT)
                                        .on_hover_text(format!("On {surface_name} {e}"));
                                }
                                ui.add_space(4.0);
                                let w = ui.available_width();
                                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                    ui.add(
                                        egui::Label::new(theme::t(&summary, 12.0, 400.0).color(theme::TEXT3))
                                            .truncate(),
                                    );
                                    ui.set_max_width(w);
                                });
                            });
                        });
                        if !open {
                            return;
                        }
                        let mut drop = None;
                        for (ti, t) in c.targets.iter_mut().enumerate() {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 12.0;
                                changed |= target_pick(ui, (name, ci, ti), t, &all);
                                let info =
                                    all.iter().find(|s| s.device == t.device && s.param.id == t.param).map(|s| s.param);
                                let w = (ui.available_width() - 62.0 - 30.0 - 28.0 - 36.0).max(60.0);
                                match info {
                                    Some(info) => {
                                        let (mut lo, mut hi) = (info.to_normalized(t.min), info.to_normalized(t.max));
                                        if widgets::range(ui, &mut lo, &mut hi, w).changed() {
                                            t.min = info.from_normalized(lo);
                                            t.max = info.from_normalized(hi);
                                            changed = true;
                                        }
                                        let text = format!("{} to {}", info.format(t.min), info.format(t.max));
                                        ui.allocate_ui(vec2(62.0, 30.0), |ui| {
                                            ui.add(
                                                egui::Label::new(theme::t(text, 12.0, 400.0).color(theme::TEXT3))
                                                    .wrap(),
                                            );
                                        });
                                    }
                                    None => _ = widgets::label(ui, "Pick a setting"),
                                }
                                changed |= curve_button(ui, &mut t.curve);
                                if widgets::icon_button_sized(
                                    ui,
                                    Icon::Close,
                                    "Remove this setting",
                                    28.0,
                                    theme::TEXT3,
                                )
                                .clicked()
                                {
                                    drop = Some(ti);
                                }
                            });
                        }
                        if let Some(ti) = drop {
                            c.targets.remove(ti);
                            changed = true;
                        }
                        ui.horizontal(|ui| {
                            if v.pick == Some(ci) {
                                ui.label(
                                    theme::t("Click a knob in the editor to add it", 13.0, 500.0)
                                        .color(theme::ACCENT_TEXT),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    let resp = done_button(ui);
                                    if resp.clicked() {
                                        v.pick = None;
                                    }
                                    if let Some(s) = search(ui, (name, ci), &all, c) {
                                        picked = Some((ci, s));
                                    }
                                });
                            } else {
                                if widgets::ghost(ui, Some(Icon::Plus), "Add a setting").clicked() {
                                    v.pick = Some(ci);
                                    v.map = None;
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if widgets::button(ui, Look::Ghost, Some(Icon::Trash), "Remove control", 30.0)
                                        .clicked()
                                    {
                                        remove = Some(ci);
                                    }
                                });
                            }
                        });
                    });
                if ui.rect_contains_pointer(card.response.rect) {
                    v.hot_next = Some(ci);
                }
                if reveal {
                    card.response.scroll_to_me(Some(Align::Center));
                    v.reveal_control = None;
                }
                // Map mode: the control goes on the surface element waiting for it.
                if let Some(Some(el)) = &v.map {
                    let rect = card.response.rect;
                    let r = ui.interact(rect, ui.scope_id().with(("map_control", ci)), Sense::click());
                    if r.hovered() {
                        ui.painter().rect_stroke(rect, 12.0, Stroke::new(1.5, theme::ACCENT), StrokeKind::Inside);
                    } else {
                        widgets::dashed(ui.painter(), rect.shrink(0.75), 12.0, theme::DASH_STRONG);
                    }
                    let tip = format!("Put {} on {el}", c.name);
                    if r.on_hover_text(tip).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        mapped = Some((ci, el.clone()));
                    }
                }
                ui.data_mut(|d| d.insert_temp(open_id, open));
            }
            if let Some((ci, el)) = mapped {
                put(p, ci, &el);
                v.map = Some(None);
                changed = true;
            }
            if let Some((ci, (dev, param))) = picked {
                chain::toggle_target(&mut p.chain, &mut p.controls, ci, &dev, &param);
                changed = true;
            }
            if let Some(ci) = remove {
                p.controls.remove(ci);
                v.pick = None;
                changed = true;
            }
            if changed {
                app.commit("Edit controls");
            }
        })
        .response
        .rect
}

/// "Done" with its key, Esc: ends pick and map modes.
fn done_button(ui: &mut Ui) -> egui::Response {
    let g = theme::galley(ui.painter(), "Done", 13.5, 600.0, 100.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(g.size().x + 60.0, 30.0), Sense::click());
    let p = ui.painter();
    p.rect_filled(rect, 8.0, if resp.hovered() { theme::RAISED_HOVER } else { theme::RAISED });
    p.galley(pos2(rect.left() + 12.0, rect.center().y - g.size().y / 2.0), g, theme::TEXT);
    widgets::kbd(p, pos2(rect.right() - 8.0, rect.center().y), Align2::RIGHT_CENTER, "Esc");
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Done"));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Settings not on screen, by name: a filterable list grouped by where each device sits. Up and
/// down move, Enter adds. Returns the (device, param) picked.
fn search(ui: &mut Ui, id: (&str, usize), all: &[Setting], c: &Control) -> Option<(String, String)> {
    let resp = widgets::icon_button_sized(ui, Icon::Search, "Find a setting", 30.0, theme::TEXT2);
    let text_id = egui::Id::unique(("setting_search", id.0, id.1));
    let mut out = None;
    egui::Popup::menu(&resp).width(320.0).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
        let (mut q, mut at): (String, usize) = ui.data(|d| d.get_temp(text_id)).unwrap_or_default();
        let r = ui.add(TextEdit::singleline(&mut q).hint_text("Setting").desired_width(296.0));
        r.request_focus();
        let ql = q.to_lowercase();
        let hits: Vec<&Setting> = all
            .iter()
            .filter(|s| {
                ql.is_empty() || s.param.name.to_lowercase().contains(&ql) || s.path.to_lowercase().contains(&ql)
            })
            .filter(|s| !c.targets.iter().any(|t| t.device == s.device && t.param == s.param.id))
            .take(60)
            .collect();
        let (up, down, enter) =
            ui.input(|i| (i.key_pressed(Key::ArrowUp), i.key_pressed(Key::ArrowDown), i.key_pressed(Key::Enter)));
        if down {
            at = (at + 1).min(hits.len().saturating_sub(1));
        }
        if up {
            at = at.saturating_sub(1);
        }
        at = at.min(hits.len().saturating_sub(1));
        egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
            let mut group = "";
            for (k, s) in hits.iter().enumerate() {
                if s.path != group {
                    group = &s.path;
                    ui.add_space(4.0);
                    widgets::label(ui, group);
                }
                let value = s.param.format(s.param.default);
                let r = widgets::item_detail(ui, k == at, s.param.name, &value);
                if k == at && (up || down) {
                    r.scroll_to_me(None);
                }
                if r.clicked() || (enter && k == at) {
                    out = Some((s.device.clone(), s.param.id.to_string()));
                }
            }
        });
        ui.data_mut(|d| d.insert_temp(text_id, (q, at)));
    });
    out
}

/// Which device setting a control turns.
fn target_pick(ui: &mut Ui, id: (&str, usize, usize), t: &mut Target, all: &[Setting]) -> bool {
    let mut changed = false;
    let text = setting_name(all, &t.device, &t.param);
    widgets::select_h(ui, ("target", id.0, id.1, id.2), &text, 196.0, 34.0, |ui| {
        egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
            let mut group = "";
            for s in all {
                if s.path != group {
                    group = &s.path;
                    ui.add_space(4.0);
                    widgets::label(ui, group);
                }
                if widgets::item(ui, t.device == s.device && t.param == s.param.id, s.param.name).clicked() {
                    *t = Target {
                        device: s.device.clone(),
                        param: s.param.id.into(),
                        min: s.param.min,
                        max: s.param.max,
                        curve: t.curve,
                    };
                    changed = true;
                }
            }
        });
    });
    changed
}

/// Where the controls sit on the patch's surface, and live values from the hardware. The
/// control under the pointer lights up here; an element under the pointer lights its control.
fn surface(ui: &mut Ui, app: &mut App, v: &mut View, name: &str) {
    let Some(p) = app.project.presets.get(name) else { return };
    let current = p.surface.clone();
    let placed = p.controls.iter().filter(|c| c.element.is_some()).count();
    widgets::panel().inner_margin(Margin { left: 20, right: 20, top: 18, bottom: 20 }).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 12.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            ui.label(theme::t("Surface", 16.0, 650.0));
            let g = theme::galley(ui.painter(), &current, 13.5, 600.0, 200.0);
            let (rect, resp) = ui.allocate_exact_size(vec2(g.size().x + 64.0, 32.0), Sense::click());
            let painter = ui.painter();
            let border = if resp.hovered() { theme::FIELD_HOVER } else { theme::LINE };
            painter.rect(rect, 8.0, theme::FIELD, Stroke::new(1.0, border), StrokeKind::Inside);
            painter.galley(pos2(rect.left() + 10.0, rect.center().y - g.size().y / 2.0), g, theme::TEXT);
            let badge = Rect::from_center_size(pos2(rect.right() - 36.0, rect.center().y), vec2(18.0, 18.0));
            painter.rect_filled(badge, 6.0, theme::ACCENT_FILL);
            theme::text(
                painter,
                badge.center(),
                Align2::CENTER_CENTER,
                &placed.to_string(),
                11.0,
                650.0,
                theme::ACCENT_TEXT,
            );
            icons::paint(
                painter,
                Rect::from_center_size(pos2(rect.right() - 14.0, rect.center().y), Vec2::splat(14.0)),
                Icon::Down,
                theme::TEXT3,
            );
            let resp = resp
                .on_hover_text("The surface this patch puts its controls on")
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            let names = app.project.surface_names();
            let mut pick = None;
            egui::Popup::menu(&resp).width(240.0).show(|ui| {
                for n in &names {
                    if widgets::item(ui, *n == current, n).clicked() {
                        pick = Some(n.clone());
                    }
                }
            });
            if let Some(n) = pick
                && let Some(p) = app.project.presets.get_mut(name)
            {
                p.surface = n;
                app.commit("Pick surface");
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let Some(el) = v.map.clone() else {
                    if widgets::button(ui, Look::Secondary, Some(Icon::Surface), "Map", 30.0).clicked() {
                        v.map = Some(None);
                        v.pick = None;
                    }
                    return;
                };
                if done_button(ui).clicked() {
                    v.map = None;
                }
                let text = match el {
                    None => "Click a knob, fader or pad".to_string(),
                    Some(el) => format!("Click a control or a setting for {el}"),
                };
                ui.add(egui::Label::new(theme::t(text, 13.0, 500.0).color(theme::ACCENT_TEXT)).truncate());
            });
        });
        let Some(s) = app.project.surface(&current) else {
            ui.label(theme::t(format!("There is no surface called {current}"), 13.0, 400.0).color(theme::PROBLEM));
            return;
        };
        let inst = app.engine.instance(&preset_key(name));
        let bound: Vec<(Option<String>, String, Option<f32>)> = app
            .project
            .presets
            .get(name)
            .map(|p| {
                p.controls
                    .iter()
                    .enumerate()
                    .map(|(i, c)| {
                        (c.element.clone(), c.name.clone(), inst.and_then(|n| v.controls.get(&(n, i)).copied()))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let lit = v.hot.and_then(|c| bound.get(c)).and_then(|b| b.0.clone());
        let chosen = v.map.clone().flatten();
        // Waiting for a click on the surface: its outline says where.
        let edge = if v.map == Some(None) { Stroke::new(1.0, theme::ACCENT) } else { Stroke::NONE };
        let frame = widgets::card().fill(theme::FIELD).stroke(edge).corner_radius(20);
        let hit = frame.inner_margin(Margin::symmetric(20, 18)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let hit = surfaces::draw(
                ui,
                &s,
                |el| bound.iter().find(|b| b.0.as_deref() == Some(el)).map(|b| (b.1.clone(), b.2)),
                Draw { picking: v.map.is_some(), lit, mapping: true, chosen, ..Default::default() },
            );
            ui.add_space(4.0);
            ui.vertical_centered(|ui| {
                widgets::hint(
                    ui,
                    "Drag a control onto a knob, fader or pad. Map your controller to this surface in Settings.",
                );
            });
            hit
        });
        let hit = hit.inner;
        if let Some(el) = &hit.hovered
            && let Some(ci) = bound.iter().position(|b| b.0.as_deref() == Some(el.as_str()))
        {
            v.hot_next = Some(ci);
        }
        let target = hit.dropped.and_then(|(el, d)| match d {
            Drag::Control(ci) => Some((ci, el)),
            _ => None,
        });
        if v.map.is_some()
            && let Some(el) = &hit.clicked
        {
            v.map = Some(Some(el.clone()));
        }
        if let Some(el) = hit.map {
            v.map = Some(Some(el));
            v.pick = None;
        }
        if let Some(el) = hit.unmap
            && let Some(p) = app.project.presets.get_mut(name)
        {
            for c in p.controls.iter_mut().filter(|c| c.element.as_deref() == Some(el.as_str())) {
                c.element = None;
            }
            app.commit("Unmap control");
        }
        if let Some((ci, el)) = target
            && let Some(p) = app.project.presets.get_mut(name)
        {
            put(p, ci, &el);
            app.commit("Map control");
        }
    });
}

#[cfg(test)]
mod tests {
    use crate::{Services, Shell};
    use backline_app::{App, Page};
    use backline_engine::Engine;
    use backline_model::{Settings, SlotKind};
    use egui::{Key, Pos2, Rect, pos2, vec2};
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};
    use std::sync::{Arc, Mutex};

    /// The demo project on the Patches page, `patch` open, `device` selected.
    fn open(test: &str, patch: &str, device: Option<&str>) -> (Arc<Mutex<App>>, Harness<'static>) {
        let dir = std::env::temp_dir().join(format!("backline-ui-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        backline_app::demo::write(&dir).unwrap();
        let settings = Settings::default();
        let mut app = App::open(&dir, settings.clone(), Engine::offline(&settings)).unwrap();
        app.ui.page = Page::Instruments;
        app.ui.preset = Some(patch.into());
        app.ui.device = device.map(String::from);
        let app = Arc::new(Mutex::new(app));
        let mut shell = Shell::new(Arc::clone(&app), Services::default());
        let builder = Harness::builder().with_size([1400.0, 900.0]).with_step_dt(1.0 / 60.0);
        let mut h = builder.with_accessibility_check(false).build_ui(move |ui| {
            crate::install(ui.ctx());
            shell.ui(ui);
        });
        h.run_steps(4);
        (app, h)
    }

    /// Where the node labelled `label` is, the highest one when several are.
    fn find(h: &Harness, label: &str) -> Rect {
        let mut all: Vec<Rect> = h.query_all_by_label(label).map(|n| n.rect()).collect();
        all.sort_by(|a, b| a.top().total_cmp(&b.top()));
        *all.first().unwrap_or_else(|| panic!("no {label}"))
    }

    fn drag(h: &mut Harness, from: Pos2, to: Pos2) {
        h.hover_at(from);
        h.run_steps(1);
        h.drag_at(from);
        h.run_steps(1);
        for k in 1..=6 {
            h.hover_at(from + (to - from) * (k as f32 / 6.0));
            h.run_steps(1);
        }
        h.drop_at(to);
        h.run_steps(3);
    }

    fn chain(app: &Arc<Mutex<App>>, patch: &str) -> Vec<String> {
        let a = app.lock().unwrap();
        a.project.presets.get(patch).map(|p| p.chain.iter().map(|s| s.id.clone()).collect()).unwrap_or_default()
    }

    #[test]
    fn del_removes_the_selected_device_and_undo_brings_it_back() {
        let (app, mut h) = open("del", "Juno Pad", Some("chorus"));
        h.key_press(Key::Delete);
        h.run_steps(3);
        assert_eq!(chain(&app, "Juno Pad"), ["synth", "reverb"]);
        h.get_by_label("Undo").click();
        h.run_steps(3);
        assert_eq!(chain(&app, "Juno Pad"), ["synth", "chorus", "reverb"]);
    }

    #[test]
    fn del_on_a_patch_asks_first() {
        let (app, mut h) = open("delete", "Lead", None);
        h.key_press(Key::Delete);
        h.run_steps(3);
        assert!(app.lock().unwrap().project.presets.contains_key("Lead"), "it asks first");
        h.get_by_label("Delete").click();
        h.run_steps(3);
        let a = app.lock().unwrap();
        assert!(!a.project.presets.contains_key("Lead"));
        assert!(!a.project.patch_order().contains(&"Lead".to_string()));
    }

    #[test]
    fn deleted_patches_hand_their_songs_to_another() {
        let (app, mut h) = open("instead", "Juno Pad", None);
        h.key_press(Key::Delete);
        h.run_steps(3);
        h.get_by_label("No patch").click();
        h.run_steps(3);
        h.query_all_by_label("Stage Piano").last().unwrap().click();
        h.run_steps(3);
        h.get_by_label("Delete").click();
        h.run_steps(3);
        let a = app.lock().unwrap();
        assert!(!a.project.presets.contains_key("Juno Pad"));
        let plays: Vec<&str> = a
            .project
            .songs
            .values()
            .flat_map(|s| std::iter::once(&s.main).chain(s.scenes.values()))
            .flat_map(|t| t.blocks.iter())
            .filter_map(|b| match &b.kind {
                backline_model::BlockKind::Preset(p) => Some(p.name.as_str()),
                _ => None,
            })
            .collect();
        assert!(!plays.contains(&"Juno Pad") && plays.contains(&"Stage Piano"), "{plays:?}");
    }

    #[test]
    fn tiles_drag_to_a_new_place() {
        let (app, mut h) = open("order", "Juno Pad", None);
        let lead = find(&h, "Lead");
        let piano = find(&h, "Stage Piano");
        drag(&mut h, lead.center(), pos2(piano.left() + 20.0, piano.center().y));
        assert_eq!(
            app.lock().unwrap().project.patch_order(),
            ["Lead", "Stage Piano", "Juno Pad", "Piano + Lead", "808 Kit"]
        );
    }

    #[test]
    fn effects_drop_on_cables_and_instruments_layer() {
        let (app, mut h) = open("drop", "Juno Pad", None);
        h.get_by_label("Devices").click();
        h.run_steps(3);
        let reverb = find(&h, "Plate Reverb");
        let to = pos2(reverb.right() + 24.0, reverb.center().y);
        let eq = find(&h, "EQ 1-Band");
        drag(&mut h, eq.center(), to);
        let ids = chain(&app, "Juno Pad");
        assert_eq!(ids.len(), 4, "{ids:?}");
        assert_eq!(ids.get(..3), Some(&["synth".to_string(), "chorus".into(), "reverb".into()][..]));

        let synth = find(&h, "Subtractive Synth");
        let piano = h.query_all_by_label("Stage Piano").map(|n| n.rect()).find(|r| r.left() > 1000.0).unwrap();
        drag(&mut h, piano.center(), pos2(synth.center().x, synth.bottom() - 16.0));
        let a = app.lock().unwrap();
        let first = a.project.presets.get("Juno Pad").and_then(|p| p.chain.first()).unwrap();
        let SlotKind::Layers { layers } = &first.kind else { panic!("not layered: {first:?}") };
        let names: Vec<&str> = layers.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, ["Subtractive Synth", "Stage Piano"]);
    }

    #[test]
    fn pick_mode_adds_a_knob_to_a_control() {
        let (app, mut h) = open("pick", "Juno Pad", Some("reverb"));
        h.set_size(vec2(1400.0, 1600.0));
        h.run_steps(3);
        h.get_by_label("Add a setting").click();
        h.run_steps(3);
        h.get_by_label("Decay").click();
        h.run_steps(3);
        let a = app.lock().unwrap();
        let brightness = a.project.presets.get("Juno Pad").and_then(|p| p.controls.first()).unwrap();
        assert!(brightness.targets.iter().any(|t| t.device == "reverb" && t.param == "decay"), "{brightness:?}");
    }

    #[test]
    fn f2_renames_the_patch() {
        let (app, mut h) = open("rename", "Juno Pad", None);
        h.key_press(Key::F2);
        h.run_steps(3);
        h.event(egui::Event::Text("Warm Pad".into()));
        h.run_steps(1);
        h.key_press(Key::Enter);
        h.run_steps(3);
        let a = app.lock().unwrap();
        assert_eq!(a.project.patch_order().get(1).map(String::as_str), Some("Warm Pad"));
        assert!(!a.project.presets.contains_key("Juno Pad"));
    }

    #[test]
    fn key_range_ends_drag() {
        let (app, mut h) = open("keys", "Piano + Lead", None);
        let end = find(&h, "Piano highest key");
        let lead = find(&h, "Lead lowest key");
        drag(&mut h, end.center(), pos2(end.center().x + 60.0, end.center().y));
        let a = app.lock().unwrap();
        let rack = a.project.presets.get("Piano + Lead").and_then(|p| p.chain.first()).unwrap();
        let SlotKind::Layers { layers } = &rack.kind else { panic!("no rack") };
        let keys: Vec<[u8; 2]> = layers.iter().map(|l| l.keys).collect();
        assert!(keys[0][1] > 59 && keys[0][0] == 0, "{keys:?}");
        assert_eq!(keys[1], [60, 127], "the other layer stays");
        assert!(lead.width() > 0.0);
    }

    #[test]
    fn library_patches_drag_into_the_show() {
        let lib = std::env::temp_dir().join(format!("backline-ui-lib-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&lib);
        std::fs::create_dir_all(lib.join("Keys")).unwrap();
        let rhodes = r#"{"chain": [{"id": "piano", "plugin": "stage_piano"}]}"#;
        std::fs::write(lib.join("Keys/Warm Rhodes.json"), rhodes).unwrap();
        let (app, mut h) = open("library", "Juno Pad", None);
        app.lock().unwrap().settings.library_folders.push(lib.clone());
        h.run_steps(3);
        h.get_by_label("Keys").click();
        h.run_steps(3);
        let row = find(&h, "Warm Rhodes");
        let juno = find(&h, "Juno Pad");
        drag(&mut h, row.center(), pos2(juno.left() + 10.0, juno.center().y));
        let a = app.lock().unwrap();
        assert_eq!(a.project.patch_order().get(1).map(String::as_str), Some("Warm Rhodes"));
        assert!(lib.join("Keys/Warm Rhodes.json").exists(), "the library file stays");
        assert_eq!(a.ui.preset.as_deref(), Some("Warm Rhodes"));
    }

    /// A library folder with `Keys/Warm Rhodes.json`, added to Files.
    fn library(test: &str, app: &Arc<Mutex<App>>, h: &mut Harness) -> std::path::PathBuf {
        let lib = std::env::temp_dir().join(format!("backline-ui-lib-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&lib);
        std::fs::create_dir_all(lib.join("Keys")).unwrap();
        let rhodes =
            r#"{"chain": [{"id": "piano", "plugin": "stage_piano"}, {"id": "verb", "plugin": "plate_reverb"}]}"#;
        std::fs::write(lib.join("Keys/Warm Rhodes.json"), rhodes).unwrap();
        app.lock().unwrap().settings.library_folders.push(lib.clone());
        h.run_steps(3);
        h.get_by_label("Keys").click();
        h.run_steps(3);
        lib
    }

    #[test]
    fn library_patches_play_on_click_and_copy_on_double_click() {
        let (app, mut h) = open("lib-copy", "Juno Pad", None);
        let lib = library("lib-copy", &app, &mut h);
        let row = file_row(&h, "Warm Rhodes");
        click_at(&mut h, row.center());
        h.query_all_by_label("Playing").next().expect("a click plays it");
        assert_eq!(app.lock().unwrap().ui.preset.as_deref(), Some("Juno Pad"), "and opens nothing");
        menu_at(&mut h, row.center());
        h.query_all_by_label("Copy to project").next().expect("its menu copies it");
        for other in ["Rename", "Duplicate", "Delete"] {
            assert!(h.query_all_by_label(other).next().is_none(), "no {other}");
        }
        h.key_press(Key::Escape);
        h.run_steps(2);
        double_click_at(&mut h, row.center());
        let a = app.lock().unwrap();
        assert_eq!(a.ui.preset.as_deref(), Some("Warm Rhodes"), "a double-click opens a copy");
        assert_eq!(a.project.patch_order().last().map(String::as_str), Some("Warm Rhodes"));
        assert!(lib.join("Keys/Warm Rhodes.json").exists(), "the library file stays");
    }

    #[test]
    fn files_dropped_on_new_patch_are_copied_in() {
        let (app, mut h) = open("drop-new", "Juno Pad", None);
        let lib = library("drop-new", &app, &mut h);
        let new =
            |h: &Harness| h.query_all_by_label("New patch").map(|n| n.rect()).find(|r| r.width() < 130.0).unwrap();
        for (row, copy) in [("Lead", "Lead 2"), ("Warm Rhodes", "Warm Rhodes")] {
            let from = file_row(&h, row).center();
            let to = new(&h).center();
            drag(&mut h, from, to);
            let a = app.lock().unwrap();
            assert_eq!(a.project.patch_order().last().map(String::as_str), Some(copy));
            assert_eq!(a.ui.preset.as_deref(), Some(copy), "the copy opens");
        }
        let a = app.lock().unwrap();
        assert_eq!(a.project.presets.get("Lead 2"), a.project.presets.get("Lead"));
        assert!(lib.join("Keys/Warm Rhodes.json").exists());
    }

    #[test]
    fn devices_double_click_into_patches() {
        let (app, mut h) = open("device-patch", "Juno Pad", None);
        h.get_by_label("Devices").click();
        h.run_steps(3);
        let row = file_row(&h, "Mono Synth");
        double_click_at(&mut h, row.center());
        let a = app.lock().unwrap();
        assert_eq!(a.ui.preset.as_deref(), Some("Mono Synth"));
        let p = a.project.presets.get("Mono Synth").unwrap();
        assert_eq!(p.chain.first().and_then(|s| s.plugin()), Some("mono_synth"));
    }

    #[test]
    fn a_new_patch_scrolls_into_view() {
        let (app, mut h) = open("scroll", "Juno Pad", None);
        for _ in 0..6 {
            h.query_all_by_label("New patch").find(|n| n.rect().width() < 130.0).unwrap().click();
            h.run_steps(2);
            h.key_press(Key::Escape);
            h.run_steps(2);
        }
        let name = app.lock().unwrap().ui.preset.clone().unwrap();
        let tile = h.query_all_by_label(&name).map(|n| n.rect()).find(|r| r.top() < 200.0).unwrap();
        let button = h.query_all_by_label("New patch").map(|n| n.rect()).find(|r| r.width() < 130.0).unwrap();
        assert!(tile.right() <= button.left() && tile.left() >= 200.0, "{name} at {tile:?}");
    }

    #[test]
    fn device_knobs_wrap_inside_the_editor() {
        let (_, h) = open("wrap", "Lead", Some("mono"));
        let edge = find(&h, "Remove").right();
        let info = backline_devices::info("mono_synth").unwrap();
        let right = info
            .params
            .iter()
            .flat_map(|p| h.query_all_by_label(p.name).map(|n| n.rect().right()).collect::<Vec<_>>())
            .fold(0.0f32, f32::max);
        assert!(right > 0.0 && right <= edge + 1.0, "knobs end at {right}, the editor at {edge}");
    }

    /// The row of patch `name` in Files.
    fn file_row(h: &Harness, name: &str) -> Rect {
        h.query_all_by_label(name).map(|n| n.rect()).find(|r| row_like(*r)).unwrap_or_else(|| panic!("no row {name}"))
    }

    /// Where Files' rows are (not the preview's name below them).
    fn row_like(r: Rect) -> bool {
        r.left() > 1000.0 && r.width() > 200.0
    }

    fn click_at(h: &mut Harness, pos: Pos2) {
        h.hover_at(pos);
        h.run_steps(1);
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            });
        }
        h.run_steps(3);
    }

    fn double_click_at(h: &mut Harness, pos: Pos2) {
        h.hover_at(pos);
        // Clicks closer to the last ones would make a triple click.
        h.run_steps(20);
        for _ in 0..2 {
            for pressed in [true, false] {
                h.event(egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                });
            }
            h.run_steps(1);
        }
        h.run_steps(3);
    }

    fn menu_at(h: &mut Harness, pos: Pos2) {
        h.hover_at(pos);
        h.run_steps(1);
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Secondary,
                pressed,
                modifiers: Default::default(),
            });
        }
        h.run_steps(3);
    }

    fn press(h: &mut Harness, key: Key) {
        h.key_press(key);
        h.run_steps(3);
    }

    #[test]
    fn files_play_on_click_and_open_on_double_click() {
        let (app, mut h) = open("files-open", "Juno Pad", None);
        let preset = |app: &Arc<Mutex<App>>| app.lock().unwrap().ui.preset.clone().unwrap_or_default();
        let row = file_row(&h, "Lead");
        click_at(&mut h, row.center());
        h.query_all_by_label("Playing").next().expect("the preview plays");
        assert_eq!(preset(&app), "Juno Pad", "a click only plays");
        // Up and Down move along the rows, Enter opens.
        press(&mut h, Key::ArrowDown);
        press(&mut h, Key::Enter);
        assert_eq!(preset(&app), "808 Kit");
        press(&mut h, Key::ArrowUp);
        press(&mut h, Key::ArrowUp);
        press(&mut h, Key::Enter);
        assert_eq!(preset(&app), "Piano + Lead");
        let row = file_row(&h, "Stage Piano");
        double_click_at(&mut h, row.center());
        assert_eq!(preset(&app), "Stage Piano");
        assert!(
            h.query_all_by_label("Stage Piano")
                .any(|n| n.rect().top() < 200.0 && n.accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)),
            "its tile is the selected one"
        );
    }

    #[test]
    fn left_and_right_walk_the_strip() {
        let (app, mut h) = open("strip-keys", "Juno Pad", None);
        let preset = |app: &Arc<Mutex<App>>| app.lock().unwrap().ui.preset.clone().unwrap_or_default();
        press(&mut h, Key::ArrowRight);
        assert_eq!(preset(&app), "Piano + Lead");
        press(&mut h, Key::ArrowLeft);
        press(&mut h, Key::ArrowLeft);
        press(&mut h, Key::ArrowLeft);
        assert_eq!(preset(&app), "Stage Piano", "the first stays");
        assert_eq!(app.lock().unwrap().project.patch_order().first().map(String::as_str), Some("Stage Piano"));
    }

    #[test]
    fn folders_open_and_close_from_the_keys() {
        let (app, mut h) = open("folder-keys", "Juno Pad", None);
        let shown = |h: &Harness| h.query_all_by_label("Lead").any(|n| row_like(n.rect()));
        let row = file_row(&h, "Lead");
        click_at(&mut h, row.center());
        press(&mut h, Key::ArrowLeft);
        assert_eq!(app.lock().unwrap().ui.preset.as_deref(), Some("Juno Pad"), "Files has the keys");
        press(&mut h, Key::ArrowLeft);
        assert!(!shown(&h), "Left went to Patches, then closed it");
        press(&mut h, Key::ArrowRight);
        assert!(shown(&h), "Right opens it");
        press(&mut h, Key::Enter);
        assert!(!shown(&h), "Enter closes it");
        press(&mut h, Key::Enter);
        assert!(shown(&h), "and opens it");
        press(&mut h, Key::ArrowRight);
        press(&mut h, Key::Enter);
        assert_eq!(app.lock().unwrap().ui.preset.as_deref(), Some("Stage Piano"), "Right went into it");
    }

    #[test]
    fn file_rows_offer_edit_rename_duplicate_delete() {
        let (_, mut h) = open("files-menu", "Juno Pad", None);
        let row = file_row(&h, "Lead");
        h.hover_at(row.center());
        h.run_steps(1);
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton {
                pos: row.center(),
                button: egui::PointerButton::Secondary,
                pressed,
                modifiers: Default::default(),
            });
        }
        h.run_steps(3);
        for action in ["Edit", "Rename", "Duplicate", "Delete"] {
            h.query_all_by_label(action).next().unwrap_or_else(|| panic!("no {action}"));
        }
    }

    #[test]
    fn delete_dialogs_answer_to_the_keyboard() {
        let (app, mut h) = open("dialog-keys", "Lead", None);
        h.key_press(Key::Delete);
        h.run_steps(3);
        h.key_press(Key::ArrowLeft);
        h.run_steps(1);
        h.key_press(Key::Enter);
        h.run_steps(3);
        assert!(app.lock().unwrap().project.presets.contains_key("Lead"), "Cancel had the focus");
        h.key_press(Key::Delete);
        h.run_steps(3);
        h.key_press(Key::Tab);
        h.run_steps(1);
        h.key_press_modifiers(egui::Modifiers::SHIFT, Key::Tab);
        h.run_steps(1);
        h.key_press(Key::Enter);
        h.run_steps(3);
        assert!(!app.lock().unwrap().project.presets.contains_key("Lead"), "Delete had the focus");
    }

    #[test]
    fn map_mode_puts_controls_and_settings_on_the_surface() {
        let (app, mut h) = open("map", "Juno Pad", Some("reverb"));
        h.set_size(vec2(1400.0, 1700.0));
        h.run_steps(3);
        h.get_by_label("Map").click();
        h.run_steps(2);
        h.get_by_label("K5").click();
        h.run_steps(2);
        let space = h.query_all_by_label_contains("Plate Reverb Mix").next().unwrap().rect();
        click_at(&mut h, space.center());
        h.get_by_label("K6").click();
        h.run_steps(2);
        let decay = find(&h, "Decay").center();
        click_at(&mut h, decay);
        let a = app.lock().unwrap();
        let controls = &a.project.presets.get("Juno Pad").unwrap().controls;
        let on = |el: &str| controls.iter().find(|c| c.element.as_deref() == Some(el)).map(|c| c.name.as_str());
        assert_eq!((on("K5"), on("K6"), on("K2")), (Some("Space"), Some("Decay"), None), "{controls:?}");
        let decay = controls.iter().find(|c| c.name == "Decay").unwrap();
        assert_eq!((decay.targets.len(), decay.targets[0].param.as_str()), (1, "decay"));
    }

    #[test]
    fn a_setting_mapped_onto_a_mapped_knob_joins_its_control() {
        let (app, mut h) = open("map-join", "Juno Pad", Some("reverb"));
        h.set_size(vec2(1400.0, 1700.0));
        h.run_steps(3);
        let before = app.lock().unwrap().project.presets.get("Juno Pad").unwrap().controls.len();
        h.get_by_label("Map").click();
        h.run_steps(2);
        h.get_by_label("K2").click();
        h.run_steps(2);
        let decay = find(&h, "Decay").center();
        click_at(&mut h, decay);
        {
            let a = app.lock().unwrap();
            let controls = &a.project.presets.get("Juno Pad").unwrap().controls;
            assert_eq!(controls.len(), before, "no new control");
            let space = controls.iter().find(|c| c.name == "Space").unwrap();
            assert!(space.targets.iter().any(|t| t.param == "decay") && space.element.as_deref() == Some("K2"));
        }
        h.query_all_by_label("Plate Reverb · Decay").next().expect("Space opens to show it");
    }

    #[test]
    fn knobs_unmap_from_their_menu_and_the_trash() {
        let (app, mut h) = open("unmap", "Juno Pad", None);
        h.set_size(vec2(1400.0, 1500.0));
        h.run_steps(3);
        let k2 = find(&h, "K2").center();
        h.hover_at(k2);
        h.run_steps(1);
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton {
                pos: k2,
                button: egui::PointerButton::Secondary,
                pressed,
                modifiers: Default::default(),
            });
        }
        h.run_steps(3);
        h.get_by_label("Unmap").click();
        h.run_steps(3);
        h.get_by_label("Map").click();
        h.run_steps(2);
        h.get_by_label("K1").click();
        h.run_steps(2);
        h.get_by_label("Unmap K1").click();
        h.run_steps(3);
        let a = app.lock().unwrap();
        let controls = &a.project.presets.get("Juno Pad").unwrap().controls;
        assert!(controls.iter().all(|c| c.element.is_none()), "{controls:?}");
    }

    #[test]
    fn trying_a_control_leaves_the_patch_as_it_is() {
        let (app, mut h) = open("try", "Juno Pad", None);
        h.set_size(vec2(1400.0, 1500.0));
        h.run_steps(3);
        let before = app.lock().unwrap().project.clone();
        let dial = find(&h, "Try Brightness").center();
        drag(&mut h, dial, dial - vec2(0.0, 60.0));
        assert_eq!(app.lock().unwrap().project, before);
    }

    #[test]
    fn narrow_windows_scroll_sideways() {
        let (_, mut h) = open("narrow", "Juno Pad", None);
        h.set_size(vec2(1000.0, 800.0));
        h.run_steps(3);
        let new = find(&h, "New patch");
        let files = find(&h, "Files");
        assert!(new.right() > files.left(), "the editor keeps its width and scrolls: {new:?}");
    }
}
