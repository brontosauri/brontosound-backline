//! Surfaces: virtual control layouts. Patches put their controls on one; Settings maps a real
//! controller onto it. Built-ins are read-only: duplicate one to change it.

use crate::icons::{self, Icon};
use crate::widgets::{self, Look};
use crate::{Drag, View, theme};
use backline_app::{App, Page};
use backline_model::{Element, ElementKind, Surface, builtin_surfaces, unique_name};
use egui::{
    Align, Align2, Color32, Frame, Layout, Margin, Rect, Sense, Shadow, Stroke, StrokeKind, Ui, Vec2, pos2, vec2,
};

fn knob_ring() -> Color32 {
    theme::pick(0x52586A, 0xC4C9D1)
}
fn raised_part() -> Color32 {
    theme::pick(0x373D4B, 0xFFFFFF)
}
fn body_edge() -> Color32 {
    theme::pick(0x373D4B, 0xD1D5DB)
}

/// How to draw a surface.
#[derive(Default)]
pub(crate) struct Draw {
    /// Elements can be dragged to new cells.
    pub(crate) movable: bool,
    /// The element shown selected.
    pub(crate) selected: Option<usize>,
    /// A control is waiting for an element to be clicked.
    pub(crate) picking: bool,
    /// Largest cell, in points.
    pub(crate) cell: Option<f32>,
    /// The element of the control under the pointer: lit.
    pub(crate) lit: Option<String>,
    /// A patch's controls on it: elements have Map and Unmap menus, and `chosen` (the element
    /// being mapped, highlighted) shows a trash button while something is on it.
    pub(crate) mapping: bool,
    pub(crate) chosen: Option<String>,
}

/// What happened on a surface.
#[derive(Default)]
pub(crate) struct Hit {
    pub(crate) clicked: Option<String>,
    pub(crate) hovered: Option<String>,
    /// An element's menu asked to map it, or to take its control off.
    pub(crate) map: Option<String>,
    pub(crate) unmap: Option<String>,
    /// Something dropped on an element.
    pub(crate) dropped: Option<(String, Drag)>,
    /// An element dragged to a new cell: (index, x, y).
    pub(crate) moved: Option<(usize, f32, f32)>,
}

/// Draws a surface; `label(element)` gives what is mapped there and its live value (0..1).
pub(crate) fn draw(ui: &mut Ui, s: &Surface, label: impl Fn(&str) -> Option<(String, Option<f32>)>, opts: Draw) -> Hit {
    let (cols, rows) = s.size();
    let (cols, rows) = if opts.movable { (cols + 2.0, rows + 1.0) } else { (cols, rows) };
    let cell = (ui.available_width() / cols).clamp(30.0, opts.cell.unwrap_or(56.0));
    let (rect, _) = ui.allocate_exact_size(vec2(cols * cell, rows * cell), Sense::hover());
    let p = ui.painter().clone();
    let dragging = egui::DragAndDrop::has_payload_of_type::<Drag>(ui.ctx());
    let mut hit = Hit::default();
    let mut trash = None;
    for (i, e) in s.elements.iter().enumerate() {
        let (w, h) = e.kind.size();
        let r = Rect::from_min_size(rect.min + vec2(e.x * cell, e.y * cell), vec2(w * cell, h * cell));
        let sense = if opts.movable { Sense::click_and_drag() } else { Sense::click() };
        let resp = ui.interact(r, ui.scope_id().with(("element", i)), sense);
        if resp.dragged()
            && let Some(pos) = resp.interact_pointer_pos()
        {
            let at = (pos - rect.min) / cell - vec2(w, h) / 2.0;
            hit.moved = Some((i, at.x.round().max(0.0), at.y.round().max(0.0)));
        }
        if resp.clicked() || resp.drag_started() {
            hit.clicked = Some(e.id.clone());
        }
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &e.id));
        if resp.hovered() {
            hit.hovered = Some(e.id.clone());
        }
        if opts.chosen.as_deref() == Some(e.id.as_str()) {
            p.rect(r.shrink(1.0), 10.0, theme::accent_fill(), Stroke::new(1.5, theme::accent()), StrokeKind::Inside);
        } else if opts.lit.as_deref() == Some(e.id.as_str()) {
            p.rect(
                r.shrink(1.0),
                10.0,
                theme::accent_fill(),
                Stroke::new(1.5, theme::accent_edge()),
                StrokeKind::Inside,
            );
        }
        if let Some(d) = resp.dnd_release_payload::<Drag>() {
            hit.dropped = Some((e.id.clone(), (*d).clone()));
        }
        let info = label(&e.id);
        if opts.mapping {
            let mapped = info.is_some();
            resp.context_menu(|ui| {
                ui.set_width(180.0);
                if widgets::action(ui, Icon::Surface, "Map").clicked() {
                    hit.map = Some(e.id.clone());
                }
                ui.add_enabled_ui(mapped, |ui| {
                    if widgets::action(ui, Icon::Close, "Unmap").clicked() {
                        hit.unmap = Some(e.id.clone());
                    }
                });
            });
            if mapped && opts.chosen.as_deref() == Some(e.id.as_str()) {
                trash = Some((e.id.clone(), r));
            }
        }
        let target = (dragging || opts.picking) && resp.contains_pointer();
        let lit = info.is_some() || target;
        let ring = if lit {
            theme::accent()
        } else if resp.hovered() {
            theme::value()
        } else {
            knob_ring()
        };
        let value = info.as_ref().and_then(|x| x.1);
        let body = Rect::from_min_max(r.min, pos2(r.right(), r.bottom() - 13.0)).shrink(2.0);
        match e.kind {
            ElementKind::Knob => {
                let c = body.center();
                let rad = (body.width().min(body.height()) * 0.48).min(20.0);
                p.circle(c, rad, theme::panel(), Stroke::new(2.0, ring));
                let a = std::f32::consts::PI * (0.75 + 1.5 * value.unwrap_or(0.5));
                let dir = vec2(a.cos(), a.sin());
                let pointer = if info.is_some() { theme::accent() } else { theme::text2() };
                p.line_segment([c + dir * (rad * 0.45), c + dir * (rad - 3.0)], Stroke::new(2.0, pointer));
            }
            ElementKind::Fader => {
                let track = Rect::from_center_size(body.center(), vec2(4.0, body.height() - 6.0));
                p.rect_filled(track, 2.0, theme::field());
                let y = track.bottom() - value.unwrap_or(0.5) * track.height();
                let cap =
                    Rect::from_center_size(pos2(track.center().x, y), vec2((body.width() * 0.62).min(24.0), 10.0));
                p.rect_filled(cap, 3.0, if lit { theme::accent() } else { theme::field_hover() });
            }
            ElementKind::Button => {
                let b =
                    Rect::from_center_size(body.center(), vec2(body.width() * 0.8, (body.height() * 0.55).min(22.0)));
                p.rect(
                    b,
                    7.0,
                    raised_part(),
                    Stroke::new(1.0, if lit { theme::accent() } else { raised_part() }),
                    StrokeKind::Inside,
                );
            }
            ElementKind::Pad => {
                let on = value.is_some_and(|v| v > 0.0);
                let side = body.width().min(body.height()) * 0.92;
                let b = Rect::from_center_size(body.center(), Vec2::splat(side));
                p.rect(
                    b,
                    8.0,
                    if on { theme::accent() } else { raised_part() },
                    Stroke::new(1.0, if lit { theme::accent() } else { raised_part() }),
                    StrokeKind::Inside,
                );
            }
        }
        let (text, color, weight) = match &info {
            Some((name, _)) => (name.as_str(), theme::accent_text(), 650.0),
            None => (e.id.as_str(), theme::text3(), 500.0),
        };
        let at = pos2(r.center().x, r.bottom() - 6.0);
        theme::text_max(&p, at, Align2::CENTER_CENTER, text, 10.5, weight, color, r.width() - 2.0);
        if opts.selected == Some(i) {
            let sel = r.shrink(1.0);
            p.rect_stroke(sel, 6.0, Stroke::new(1.5, theme::accent()), StrokeKind::Inside);
            for c in [sel.left_top(), sel.right_top(), sel.left_bottom(), sel.right_bottom()] {
                p.rect_filled(Rect::from_center_size(c, Vec2::splat(7.0)), 1.0, theme::accent());
            }
            let tag = format!("{} {}", e.kind.label(), e.id);
            let g = theme::galley(&p, &tag, 11.5, 700.0, 200.0);
            let chip = Rect::from_min_size(pos2(sel.left(), sel.top() - 26.0), g.size() + vec2(16.0, 6.0));
            p.rect_filled(chip, 6.0, theme::accent());
            p.galley(chip.min + vec2(8.0, 3.0), g, theme::on_accent());
        }
        resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    }
    // Over the elements around it: a trash under the element being mapped takes its control off.
    if let Some((id, r)) = trash {
        let b = Rect::from_center_size(pos2(r.center().x, r.bottom() + 11.0), Vec2::splat(22.0));
        let resp = ui.interact(b, ui.scope_id().with(("unmap", &id)), Sense::click());
        let hot = resp.hovered();
        p.rect(
            b,
            6.0,
            if hot { theme::problem_fill() } else { theme::card() },
            Stroke::new(1.0, theme::line()),
            StrokeKind::Inside,
        );
        icons::paint(&p, b.shrink(4.0), Icon::Trash, if hot { theme::problem_light() } else { theme::text2() });
        let label = format!("Unmap {id}");
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
        if resp.on_hover_text(&label).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            hit.unmap = Some(id);
        }
    }
    hit
}

pub fn show(ui: &mut Ui, app: &mut App, v: &mut View) {
    let name = app
        .ui
        .surface
        .clone()
        .filter(|n| app.project.surface(n).is_some())
        .unwrap_or_else(|| backline_model::GENERIC_SURFACE.into());
    let locked = !app.project.surfaces.contains_key(&name);
    egui::Panel::left("surface_list")
        .exact_size(256.0)
        .resizable(false)
        .show_separator_line(false)
        .frame(Frame::new().inner_margin(Margin { right: 16, ..Margin::ZERO }))
        .show(ui, |ui| list(ui, app, v, &name));
    egui::Panel::right("surface_tools")
        .exact_size(304.0)
        .resizable(false)
        .show_separator_line(false)
        .frame(Frame::new().inner_margin(Margin { left: 16, ..Margin::ZERO }))
        .show(ui, |ui| tools(ui, app, v, &name, locked));
    let height = ui.available_height();
    widgets::panel().inner_margin(0).show(ui, |ui| {
        ui.set_min_size(vec2(ui.available_width(), height - 2.0));
        ui.spacing_mut().item_spacing.y = 0.0;
        Frame::new()
            .inner_margin(Margin { left: 20, right: 16, top: 14, bottom: 12 })
            .show(ui, |ui| header(ui, app, &name, locked));
        canvas(ui, app, v, &name, locked);
    });
}

fn list(ui: &mut Ui, app: &mut App, v: &mut View, current: &str) {
    let height = ui.available_height();
    widgets::panel().inner_margin(Margin::symmetric(10, 14)).show(ui, |ui| {
        ui.set_min_size(vec2(ui.available_width(), height - 30.0));
        ui.spacing_mut().item_spacing.y = 4.0;
        let mut new = false;
        ui.horizontal(|ui| {
            ui.add_space(6.0);
            ui.label(theme::t("Surfaces", 15.0, 650.0));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                new = widgets::button(ui, Look::Secondary, Some(Icon::Plus), "New", 30.0).clicked();
            });
        });
        if new {
            let name = unique_name("My surface", |n| app.project.surface(n).is_some());
            app.project.surfaces.insert(name.clone(), Surface::default());
            app.ui.surface = Some(name.clone());
            v.element = None;
            app.commit("New surface");
            widgets::start_rename(ui.ctx(), "surface", &name);
        }
        ui.add_space(6.0);
        group(ui, "Yours");
        let yours: Vec<String> = app.project.surfaces.keys().cloned().collect();
        for n in &yours {
            let mapped: Vec<String> =
                app.settings.controllers.iter().filter(|c| c.surface == *n).map(|c| short_port(&c.port)).collect();
            let sub = if mapped.is_empty() {
                "No controller mapped yet".to_string()
            } else {
                format!("{} {} mapped to it", crate::list_names(&mapped), if mapped.len() == 1 { "is" } else { "are" })
            };
            if card(ui, n == current, n, &sub).clicked() {
                app.ui.surface = Some(n.clone());
                v.element = None;
            }
        }
        if yours.is_empty() {
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                widgets::hint(ui, "Duplicate a built-in one, or make a new one.");
            });
        }
        ui.add_space(14.0);
        group(ui, "Built in");
        for n in builtin_surfaces().keys().filter(|n| !app.project.surfaces.contains_key(*n)) {
            let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
            let p = ui.painter();
            let on = n == current;
            if on || resp.hovered() {
                p.rect(
                    rect,
                    8.0,
                    if on { theme::card() } else { theme::ghost_hover() },
                    Stroke::new(if on { 1.5 } else { 0.0 }, theme::accent()),
                    StrokeKind::Inside,
                );
            }
            let at = pos2(rect.left() + 10.0, rect.center().y);
            theme::text_max(
                p,
                at,
                Align2::LEFT_CENTER,
                n,
                13.5,
                if on { 650.0 } else { 400.0 },
                theme::tempo().text,
                rect.width() - 44.0,
            );
            let lock = Rect::from_center_size(pos2(rect.right() - 16.0, rect.center().y), Vec2::splat(14.0));
            icons::paint(p, lock, Icon::Lock, theme::faint());
            if resp.on_hover_text("Built in: read-only").clicked() {
                app.ui.surface = Some(n.clone());
                v.element = None;
            }
        }
    });
}

fn group(ui: &mut Ui, text: &str) {
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        ui.label(theme::t(text, 12.5, 600.0).color(theme::text3()));
    });
}

/// "Alesis V61" from "Alesis V61:Alesis V61 MIDI 1 20:0".
pub(crate) fn short_port(port: &str) -> String {
    port.split(':').next().unwrap_or(port).trim().to_string()
}

/// A list card: a name and a line under it; amber when selected.
fn card(ui: &mut Ui, on: bool, name: &str, sub: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 54.0), Sense::click());
    let p = ui.painter();
    if on {
        p.rect(rect, 10.0, theme::card(), Stroke::new(1.5, theme::accent()), StrokeKind::Inside);
    } else if resp.hovered() {
        p.rect_filled(rect, 10.0, theme::ghost_hover());
    }
    let x = rect.left() + 10.0;
    theme::text_max(
        p,
        pos2(x, rect.top() + 18.0),
        Align2::LEFT_CENTER,
        name,
        14.0,
        650.0,
        theme::text1(),
        rect.width() - 20.0,
    );
    theme::text_max(
        p,
        pos2(x, rect.top() + 37.0),
        Align2::LEFT_CENTER,
        sub,
        12.0,
        400.0,
        theme::text2(),
        rect.width() - 20.0,
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn header(ui: &mut Ui, app: &mut App, name: &str, locked: bool) {
    let users = app.project.presets.values().filter(|p| p.surface == name).count();
    let mapped: Vec<String> =
        app.settings.controllers.iter().filter(|c| c.surface == name).map(|c| short_port(&c.port)).collect();
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.horizontal(|ui| {
                if locked {
                    widgets::title(ui, name);
                } else if let Some(new) = widgets::editable_title(ui, "surface", name, 21.0) {
                    rename(app, name, &new);
                }
            });
            let mut sub = match users {
                0 => "No patch puts its controls here yet".to_string(),
                1 => "1 patch puts its controls on this surface".to_string(),
                n => format!("{n} patches put their controls on this surface"),
            };
            if !mapped.is_empty() {
                sub = format!("{sub}. {} is mapped to it.", crate::list_names(&mapped));
            }
            widgets::label(ui, &sub);
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if !locked {
                let mut delete = false;
                widgets::more(ui, "More surface actions", |ui| {
                    delete = widgets::danger(ui, Icon::Trash, "Delete surface").clicked()
                });
                if delete {
                    app.project.surfaces.remove(name);
                    app.ui.surface = None;
                    app.commit("Delete surface");
                }
            }
            if widgets::secondary(ui, None, "Duplicate").clicked()
                && let Some(s) = app.project.surface(name)
            {
                let copy = unique_name(&format!("{name} copy"), |n| app.project.surface(n).is_some());
                app.project.surfaces.insert(copy.clone(), s);
                app.ui.surface = Some(copy);
                app.commit("Duplicate surface");
            }
            let map = widgets::button(ui, Look::Secondary, None, "Map hardware", 32.0);
            if map.on_hover_text("Map a real controller onto this surface, in Settings").clicked() {
                app.set_page(Page::Settings);
            }
        });
    });
}

fn rename(app: &mut App, old: &str, new: &str) {
    if app.project.surface(new).is_some() {
        app.message = Some(format!("There is already a surface called {new}"));
        return;
    }
    let Some(s) = app.project.surfaces.remove(old) else { return };
    app.project.surfaces.insert(new.to_string(), s);
    for p in app.project.presets.values_mut() {
        if p.surface == old {
            p.surface = new.to_string();
        }
    }
    app.ui.surface = Some(new.to_string());
    app.commit("Rename surface");
    let mut moved = false;
    for c in &mut app.settings.controllers {
        if c.surface == old {
            c.surface = new.to_string();
            moved = true;
        }
    }
    if moved {
        app.settings_changed(false);
    }
}

/// The surface on a dotted mat, like a device on a desk.
fn canvas(ui: &mut Ui, app: &mut App, v: &mut View, name: &str, locked: bool) {
    let Some(surface) = app.project.surface(name) else { return };
    let avail = ui.available_rect_before_wrap();
    let mat =
        Rect::from_min_max(pos2(avail.left() + 12.0, avail.top()), pos2(avail.right() - 12.0, avail.bottom() - 12.0));
    ui.allocate_rect(mat, Sense::hover());
    let p = ui.painter().clone();
    p.rect_filled(mat, 12.0, theme::field());
    let dots = p.with_clip_rect(mat.shrink(4.0));
    let mut y = mat.top() + 8.0;
    while y < mat.bottom() {
        let mut x = mat.left() + 8.0;
        while x < mat.right() {
            dots.circle_filled(pos2(x, y), 1.2, theme::pick(0x272C39, 0xDDE1E6));
            x += 16.0;
        }
        y += 16.0;
    }
    let (cols, rows) = surface.size();
    let (cols, rows) = if locked { (cols, rows) } else { (cols + 2.0, rows + 1.0) };
    let cell = ((mat.width() - 80.0) / cols).min((mat.height() - 110.0) / rows).clamp(30.0, 60.0);
    let size = vec2(cols * cell + 40.0, rows * cell + 40.0);
    let body = Rect::from_center_size(mat.center() - vec2(0.0, 10.0), size);
    let shadow = Shadow {
        offset: [0, 20],
        blur: 50,
        spread: 0,
        color: Color32::from_black_alpha(if theme::light() { 30 } else { 115 }),
    };
    p.add(shadow.as_shape(body, 20.0));
    p.rect(body, 20.0, theme::card(), Stroke::new(1.0, body_edge()), StrokeKind::Inside);
    let hit = widgets::region(ui, body.shrink(20.0), |ui| {
        draw(
            ui,
            &surface,
            |_| None,
            Draw { movable: !locked, selected: v.element, cell: Some(cell), ..Default::default() },
        )
    });
    if let Some(id) = hit.clicked {
        v.element = surface.elements.iter().position(|e| e.id == id);
    }
    if let Some((i, x, y)) = hit.moved
        && let Some(e) = app.project.surfaces.get_mut(name).and_then(|s| s.elements.get_mut(i))
        && (e.x, e.y) != (x, y)
    {
        (e.x, e.y) = (x, y);
        app.commit("Move element");
    }
    let hint = if locked {
        "Built-in surfaces can't change. Duplicate this one to make it yours."
    } else {
        "Drag elements to move them; they snap to the grid. Add more from the right."
    };
    theme::text(
        &p,
        pos2(mat.left() + 16.0, mat.bottom() - 14.0),
        Align2::LEFT_BOTTOM,
        hint,
        12.5,
        400.0,
        theme::text3(),
    );
}

/// A tile that adds an element.
fn add_tile(ui: &mut Ui, kind: ElementKind, w: f32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 80.0), Sense::click());
    let p = ui.painter();
    let enabled = ui.is_enabled();
    let fill = if resp.hovered() { theme::hover() } else { theme::card() };
    p.rect(rect, 10.0, fill, Stroke::new(1.0, theme::line()), StrokeKind::Inside);
    let c = pos2(rect.center().x, rect.top() + 30.0);
    match kind {
        ElementKind::Knob => {
            p.circle(c, 12.0, theme::panel(), Stroke::new(2.0, theme::value()));
            p.line_segment([c - vec2(0.0, 4.0), c - vec2(0.0, 10.0)], Stroke::new(2.0, theme::tempo().text));
        }
        ElementKind::Fader => {
            p.rect_filled(Rect::from_center_size(c, vec2(4.0, 26.0)), 2.0, theme::field());
            p.rect_filled(Rect::from_center_size(c, vec2(18.0, 7.0)), 2.0, theme::value());
        }
        ElementKind::Button => {
            _ = p.rect(
                Rect::from_center_size(c, vec2(20.0, 12.0)),
                4.0,
                raised_part(),
                Stroke::new(1.5, theme::value()),
                StrokeKind::Inside,
            )
        }
        ElementKind::Pad => {
            _ = p.rect(
                Rect::from_center_size(c, Vec2::splat(22.0)),
                5.0,
                raised_part(),
                Stroke::new(1.5, theme::value()),
                StrokeKind::Inside,
            )
        }
    }
    let color = if enabled { theme::text1() } else { theme::text3() };
    theme::text(
        p,
        pos2(rect.center().x, rect.bottom() - 16.0),
        Align2::CENTER_CENTER,
        kind.label(),
        12.5,
        600.0,
        color,
    );
    resp.on_hover_text(format!("Add a {}", kind.label().to_lowercase()))
}

fn tools(ui: &mut Ui, app: &mut App, v: &mut View, name: &str, locked: bool) {
    let height = ui.available_height();
    widgets::panel().inner_margin(16).show(ui, |ui| {
        ui.set_min_size(vec2(ui.available_width(), height - 34.0));
        ui.spacing_mut().item_spacing.y = 12.0;
        ui.label(theme::t("Add to surface", 15.0, 650.0));
        let w = ((ui.available_width() - 16.0) / 3.0).floor();
        let mut add = None;
        ui.add_enabled_ui(!locked, |ui| {
            for row in ElementKind::ALL.chunks(3) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    for kind in row {
                        if add_tile(ui, *kind, w).clicked() {
                            add = Some(*kind);
                        }
                    }
                });
            }
        });
        if let Some(kind) = add
            && let Some(s) = app.project.surfaces.get_mut(name)
        {
            let prefix = kind.label().chars().next().unwrap_or('E');
            let id = unique_name(&format!("{prefix}{}", s.elements.len() + 1), |n| s.element(n).is_some());
            let (_, rows) = s.size();
            s.elements.push(Element { id, kind, x: 0.0, y: if s.elements.is_empty() { 0.0 } else { rows } });
            v.element = Some(s.elements.len() - 1);
            app.commit("Add element");
        }
        let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
        ui.painter().rect_filled(line, 0.0, theme::edge());
        let Some(i) = v.element else {
            widgets::hint(
                ui,
                if locked { "Duplicate this surface to change it." } else { "Click an element to change it." },
            );
            return;
        };
        let Some(e) = app.project.surface(name).and_then(|s| s.elements.get(i).cloned()) else {
            v.element = None;
            return;
        };
        ui.horizontal(|ui| {
            ui.label(theme::t(format!("{} {}", e.kind.label(), e.id), 15.0, 650.0));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| widgets::label(ui, "Selected"));
        });
        if locked {
            return;
        }
        let mut rename_to = None;
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            widgets::label(ui, "Label");
            let buf_id = egui::Id::unique(("element_label", name, i));
            let mut buf = ui.data(|d| d.get_temp::<String>(buf_id)).unwrap_or_else(|| e.id.clone());
            let r = widgets::text_field(ui, &mut buf, ui.available_width(), "K1");
            if r.has_focus() {
                ui.data_mut(|d| d.insert_temp(buf_id, buf.clone()));
            } else {
                ui.data_mut(|d| d.remove::<String>(buf_id));
            }
            if r.lost_focus() {
                rename_to = Some(buf.trim().to_string());
            }
            widgets::hint(ui, "Call it play, stop, prev or next to run the transport and the setlist.");
        });
        if let Some(id) = rename_to.filter(|id| !id.is_empty() && *id != e.id)
            && let Some(s) = app.project.surfaces.get_mut(name)
        {
            if s.elements.iter().any(|x| x.id == id) {
                app.message = Some(format!("There is already an element called {id}"));
            } else if let Some(el) = s.elements.get_mut(i) {
                el.id = id;
                app.commit("Rename element");
            }
        }
        let mut act = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if widgets::secondary(ui, None, "Duplicate").clicked() {
                act = Some(true);
            }
            if widgets::button(ui, Look::Secondary, Some(Icon::Trash), "Delete", 32.0).clicked() {
                act = Some(false);
            }
        });
        let Some(s) = app.project.surfaces.get_mut(name) else { return };
        match act {
            Some(true) => {
                let id = unique_name(&e.id, |n| s.element(n).is_some());
                s.elements.push(Element { id, x: e.x + e.kind.size().0, ..e });
                v.element = Some(s.elements.len() - 1);
                app.commit("Duplicate element");
            }
            Some(false) => {
                s.elements.remove(i);
                v.element = None;
                app.commit("Delete element");
            }
            None => {}
        }
    });
}
