//! Surfaces: virtual control layouts. Built-ins are read-only; duplicate one to change it, or
//! start from scratch.

use crate::instruments::draw_surface_edit;
use crate::{View, name_entry, theme, widgets};
use backline_app::App;
use backline_model::{Element, ElementKind, Surface, builtin_surfaces, unique_name};
use egui::{RichText, Ui};

pub fn show(ui: &mut Ui, app: &mut App, v: &mut View) {
    let builtins = builtin_surfaces();
    egui::Panel::left("surface_list").exact_size(240.0).show(ui, |ui| {
        widgets::heading(ui, "Surfaces");
        for name in app.project.surface_names() {
            let locked = builtins.contains_key(&name) && !app.project.surfaces.contains_key(&name);
            let label = if locked { format!("🔒 {name}") } else { name.clone() };
            if ui.selectable_label(app.ui.surface.as_ref() == Some(&name), label).clicked() {
                app.ui.surface = Some(name);
                v.element = None;
            }
        }
        if let Some(name) = name_entry(ui, &mut v.new_name, "➕ New", |n| app.project.surface(n).is_some()) {
            app.project.surfaces.insert(name.clone(), Surface::default());
            app.ui.surface = Some(name);
            app.commit("New surface");
        }
    });
    let name = app.ui.surface.clone().unwrap_or_else(|| backline_model::GENERIC_SURFACE.into());
    widgets::hint(ui, "Presets map their controls onto a surface; Settings › Controllers maps your hardware onto it.");
    let Some(surface) = app.project.surface(&name) else { return };
    let locked = !app.project.surfaces.contains_key(&name);
    ui.horizontal(|ui| {
        widgets::heading(ui, &name);
        if ui.button("Duplicate").clicked() {
            let copy = unique_name(&format!("{name} copy"), |n| app.project.surface(n).is_some());
            app.project.surfaces.insert(copy.clone(), surface.clone());
            app.ui.surface = Some(copy);
            app.commit("Duplicate surface");
        }
        if !locked && ui.button("Delete").clicked() {
            app.project.surfaces.remove(&name);
            app.ui.surface = None;
            app.commit("Delete surface");
        }
    });
    if locked {
        widgets::hint(ui, "Built-in layout (read-only). Duplicate it to make your own.");
    } else {
        ui.horizontal(|ui| {
            ui.label("Add:");
            for kind in ElementKind::ALL {
                if ui.button(kind.label()).clicked()
                    && let Some(s) = app.project.surfaces.get_mut(&name)
                {
                    let prefix = &kind.label()[..1];
                    let id = unique_name(&format!("{prefix}{}", s.elements.len() + 1), |n| s.element(n).is_some());
                    let (_, rows) = s.size();
                    s.elements.push(Element { id, kind, x: 0.0, y: if s.elements.is_empty() { 0.0 } else { rows } });
                    v.element = Some(s.elements.len() - 1);
                    app.commit("Add element");
                }
            }
        });
    }
    let (clicked, moved) = draw_surface_edit(ui, &surface, |_| None, !locked);
    if let Some(id) = clicked {
        v.element = surface.elements.iter().position(|e| e.id == id);
    }
    if let Some((i, x, y)) = moved
        && let Some(e) = app.project.surfaces.get_mut(&name).and_then(|s| s.elements.get_mut(i))
        && (e.x, e.y) != (x, y)
    {
        (e.x, e.y) = (x, y);
        app.commit("Move element");
    }
    if locked {
        return;
    }
    let Some(i) = v.element else {
        widgets::hint(ui, "Drag elements to place them; click one to rename or delete it.");
        return;
    };
    let Some(s) = app.project.surfaces.get_mut(&name) else { return };
    let Some(e) = s.elements.get_mut(i) else { return };
    let before = e.clone();
    let mut delete = false;
    widgets::card().show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(e.kind.label()).color(theme::ACCENT));
            ui.label("id");
            ui.add(egui::TextEdit::singleline(&mut e.id).desired_width(80.0));
            ui.label("x");
            ui.add(egui::DragValue::new(&mut e.x).range(0.0..=63.0).speed(0.1));
            ui.label("y");
            ui.add(egui::DragValue::new(&mut e.y).range(0.0..=63.0).speed(0.1));
            delete = ui.button("Delete").clicked();
        });
        widgets::hint(ui, "Ids `play`, `stop`, `prev`, `next` act on the transport and the setlist.");
    });
    if delete {
        s.elements.remove(i);
        v.element = None;
        app.commit("Delete element");
    } else if s.elements.get(i) != Some(&before) {
        app.commit("Edit element");
    }
}
