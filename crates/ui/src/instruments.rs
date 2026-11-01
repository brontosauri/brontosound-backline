//! Instruments: the preset mixer, the chain, parameters, the keyboard, and the controls the
//! musician maps onto a surface.

use crate::{View, browser, chain, theme, widgets};
use backline_app::App;
use backline_engine::preset_key;
use backline_model::{Control, Curve, ElementKind, Preset, Surface, unique_name};
use egui::{Align2, FontId, Key, RichText, Sense, Stroke, Ui, pos2, vec2};

pub fn show(ui: &mut Ui, app: &mut App, v: &mut View) {
    browser::show(ui, app, v, false);
    browser::import_pending(ui, app);
    mixer(ui, app);
    ui.separator();
    let Some(name) = app.ui.preset.clone().filter(|n| app.project.presets.contains_key(n)) else {
        widgets::hint(ui, "Create a preset with ➕ in the mixer above.");
        return;
    };
    egui::ScrollArea::vertical().id_salt("preset_page").show(ui, |ui| {
        header(ui, app, &name);
        let mut out = chain::Out::default();
        let mut open_editor = None;
        if let Some(p) = app.project.presets.get_mut(&name) {
            let mut ids: Vec<String> = p.slot_ids().into_iter().map(String::from).collect();
            egui::ScrollArea::horizontal().id_salt("chain").show(ui, |ui| {
                ui.horizontal(|ui| chain::chain(ui, &mut p.chain, &mut ids, &mut app.ui.device, &mut out));
            });
            ui.add_space(6.0);
            if let Some(id) = app.ui.device.clone() {
                let Preset { chain, controls, .. } = p;
                if let Some(slot) = backline_model::find_mut(chain, &id) {
                    widgets::card().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let (changed, open) = chain::params(ui, slot, Some(controls));
                        out.changed |= changed;
                        if open {
                            open_editor = Some(id.clone());
                        }
                    });
                }
            }
        }
        if out.changed {
            app.commit("Edit preset");
        }
        if let Some(p) = out.open_preset {
            app.ui.preset = Some(p);
            app.ui.device = None;
            app.sync();
        }
        if let Some(slot) = open_editor {
            let key = preset_key(&name);
            app.message = app.engine.open_editor(&key, &key, &slot).err();
        }
        ui.add_space(6.0);
        keyboard(ui, app, v, &name);
        ui.add_space(6.0);
        ui.columns(2, |cols| {
            if let [left, right] = cols {
                controls(left, app, v, &name);
                surface(right, app, v, &name);
            }
        });
    });
}

/// One strip per preset: select, level, meter, mute. ➕ adds a preset.
fn mixer(ui: &mut Ui, app: &mut App) {
    egui::ScrollArea::horizontal().id_salt("mixer").show(ui, |ui| {
        ui.horizontal(|ui| {
            let names: Vec<String> = app.project.presets.keys().cloned().collect();
            let mut changed = false;
            for name in names {
                let level = app.engine.meter(&preset_key(&name));
                let selected = app.ui.preset.as_ref() == Some(&name);
                let frame =
                    widgets::card().fill(if selected { theme::ACCENT.gamma_multiply(0.25) } else { theme::CARD });
                frame.show(ui, |ui| {
                    ui.set_width(84.0);
                    ui.vertical_centered(|ui| {
                        if ui
                            .add(egui::Button::new(RichText::new(widgets::short(&name, 11)).strong()).frame(false))
                            .clicked()
                        {
                            app.ui.preset = Some(name.clone());
                            app.ui.device = None;
                            app.sync();
                        }
                        let Some(p) = app.project.presets.get_mut(&name) else { return };
                        ui.horizontal(|ui| {
                            ui.add_space(14.0);
                            changed |= widgets::fader(ui, &mut p.volume_db, level, 70.0).changed();
                        });
                        changed |= ui.toggle_value(&mut p.mute, "M").on_hover_text("Mute").changed();
                    });
                });
            }
            if changed {
                app.commit("Mixer");
            }
            if ui
                .add_sized([48.0, 120.0], egui::Button::new(RichText::new("➕").size(24.0)))
                .on_hover_text("New preset")
                .clicked()
            {
                let name = unique_name("New preset", |n| app.project.presets.contains_key(n));
                app.project.presets.insert(name.clone(), Preset::default());
                app.ui.preset = Some(name);
                app.commit("New preset");
            }
        });
    });
}

fn header(ui: &mut Ui, app: &mut App, name: &str) {
    ui.horizontal(|ui| {
        if let Some(new) = rename(ui, "preset", name)
            && let Err(e) = app.rename_preset(name, &new)
        {
            app.message = Some(e);
        }
        let surfaces = app.project.surface_names();
        let mut outputs: Vec<String> = app.settings.outputs.iter().map(|b| b.name.clone()).collect();
        outputs.extend(app.settings.midi_outputs.iter().map(|b| b.name.clone()));
        let Some(p) = app.project.presets.get_mut(name) else { return };
        let mut changed = false;
        ui.label("Output");
        changed |= combo(ui, "preset_out", &mut p.output, &outputs);
        ui.label("Surface");
        changed |= combo(ui, "preset_surface", &mut p.surface, &surfaces);
        if ui.button("Duplicate").clicked() {
            let copy = p.clone();
            let new = unique_name(name, |n| app.project.presets.contains_key(n));
            app.project.presets.insert(new.clone(), copy);
            app.ui.preset = Some(new);
            changed = true;
        }
        if ui.button("Delete").clicked() {
            app.project.presets.remove(name);
            app.ui.preset = app.project.presets.keys().next().cloned();
            changed = true;
        }
        if ui.button("Add rack").on_hover_text("Layers that play in parallel, e.g. a keyboard split").clicked()
            && let Some(p) = app.project.presets.get_mut(name)
        {
            let id = p.new_slot_id("rack");
            p.chain.push(backline_model::Slot {
                id,
                bypass: false,
                kind: backline_model::SlotKind::Layers {
                    layers: vec![
                        backline_model::Layer { name: "Low".into(), keys: [0, 59], ..Default::default() },
                        backline_model::Layer { name: "High".into(), keys: [60, 127], ..Default::default() },
                    ],
                },
            });
            changed = true;
        }
        if changed {
            app.commit("Edit preset");
        }
    });
    if let Some(e) = app.engine.errors().get(&preset_key(name)) {
        ui.label(RichText::new(format!("⚠ {e}")).color(theme::BAD));
    }
}

/// An editable name; returns the new name when the user commits a change.
pub(crate) fn rename(ui: &mut Ui, what: &str, name: &str) -> Option<String> {
    let id = egui::Id::unique(("rename", what, name));
    let mut buf = ui.ctx().data_mut(|d| d.get_temp::<String>(id)).unwrap_or_else(|| name.to_string());
    let r = ui.add(egui::TextEdit::singleline(&mut buf).font(egui::TextStyle::Heading).desired_width(220.0));
    let done = r.lost_focus();
    if r.has_focus() {
        ui.ctx().data_mut(|d| d.insert_temp(id, buf.clone()));
    } else {
        ui.ctx().data_mut(|d| d.remove::<String>(id));
    }
    (done && buf.trim() != name && backline_model::valid_name(&buf)).then(|| buf.trim().to_string())
}

pub(crate) fn combo(ui: &mut Ui, id: &str, value: &mut String, options: &[String]) -> bool {
    let mut changed = false;
    egui::ComboBox::from_id_salt(id).selected_text(value.as_str()).show_ui(ui, |ui| {
        for o in options {
            changed |= ui.selectable_value(value, o.clone(), o).changed();
        }
    });
    changed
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

/// On-screen keyboard; the computer keys A–K play too (Z/X change octave).
fn keyboard(ui: &mut Ui, app: &mut App, v: &mut View, name: &str) {
    let key = preset_key(name);
    let low = (v.octave.clamp(0, 8) * 12) as u8;
    let mut notes = Vec::new();
    if !ui.ctx().egui_wants_keyboard_input() {
        ui.input(|i| {
            for e in &i.events {
                if let egui::Event::Key { key: k, pressed, repeat: false, .. } = e {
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
    ui.horizontal(|ui| {
        if ui.small_button("◀").clicked() {
            v.octave = (v.octave - 1).max(1);
        }
        widgets::hint(ui, &format!("C{}", v.octave - 2));
        if ui.small_button("▶").clicked() {
            v.octave = (v.octave + 1).min(8);
        }
        widgets::hint(ui, "Play with the mouse, the computer keys A–K (Z/X: octave) or any MIDI keyboard.");
    });
    let mut lit = v.keys_down.clone();
    lit.extend(v.mouse_note);
    notes.extend(widgets::keyboard(ui, low, 28, &lit, &mut v.mouse_note, 64.0));
    for (n, on) in notes {
        if on {
            v.keys_down.push(n);
        } else {
            v.keys_down.retain(|x| *x != n);
        }
        app.engine.midi(&key, if on { [0x90, n, 100] } else { [0x80, n, 0] });
    }
}

/// The controls: musician-facing knobs, each driving device parameters.
fn controls(ui: &mut Ui, app: &mut App, v: &mut View, name: &str) {
    widgets::heading(ui, "Controls");
    widgets::hint(ui, "A control drives one or more parameters. Right-click a knob above to add it to one.");
    let surface = app.project.presets.get(name).and_then(|p| app.project.surface(&p.surface)).unwrap_or_default();
    let elements: Vec<String> = surface.elements.iter().map(|e| e.id.clone()).collect();
    let Some(p) = app.project.presets.get_mut(name) else { return };
    let devices: Vec<(String, String)> =
        p.slot_ids().iter().filter_map(|id| Some((id.to_string(), p.slot(id)?.plugin()?.to_string()))).collect();
    let mut changed = false;
    let mut remove = None;
    for (ci, c) in p.controls.iter_mut().enumerate() {
        let selected = v.control == Some(ci);
        let frame = widgets::card().stroke(Stroke::new(1.0, if selected { theme::ACCENT } else { theme::LINE }));
        frame.show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                changed |= ui.add(egui::TextEdit::singleline(&mut c.name).desired_width(120.0)).changed();
                let label = c.element.clone().unwrap_or_else(|| "unmapped".into());
                egui::ComboBox::from_id_salt(("element", ci)).width(80.0).selected_text(label).show_ui(ui, |ui| {
                    changed |= ui.selectable_value(&mut c.element, None, "unmapped").changed();
                    for e in &elements {
                        changed |= ui.selectable_value(&mut c.element, Some(e.clone()), e).changed();
                    }
                });
                if ui
                    .selectable_label(selected, "◎ map")
                    .on_hover_text("Then click an element on the surface")
                    .clicked()
                {
                    v.control = if selected { None } else { Some(ci) };
                }
                if ui.small_button("✖").clicked() {
                    remove = Some(ci);
                }
            });
            let mut drop = None;
            for (ti, t) in c.targets.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    let ids: Vec<String> = devices.iter().map(|d| d.0.clone()).collect();
                    changed |= combo(ui, &format!("t_dev_{ci}_{ti}"), &mut t.device, &ids);
                    let plugin = devices.iter().find(|d| d.0 == t.device).map(|d| d.1.as_str()).unwrap_or_default();
                    let info = backline_devices::info(plugin);
                    let params: Vec<String> =
                        info.map(|i| i.params.iter().map(|p| p.id.to_string()).collect()).unwrap_or_default();
                    changed |= combo(ui, &format!("t_param_{ci}_{ti}"), &mut t.param, &params);
                    let range = info.and_then(|i| i.param(&t.param)).map_or(0.0..=1.0, |p| p.min..=p.max);
                    let speed = (range.end() - range.start()) / 200.0;
                    changed |= ui
                        .add(egui::DragValue::new(&mut t.min).range(range.clone()).speed(speed))
                        .on_hover_text("Value at 0")
                        .changed();
                    changed |= ui
                        .add(egui::DragValue::new(&mut t.max).range(range).speed(speed))
                        .on_hover_text("Value at full")
                        .changed();
                    egui::ComboBox::from_id_salt(("curve", ci, ti)).width(90.0).selected_text(t.curve.label()).show_ui(
                        ui,
                        |ui| {
                            for curve in Curve::ALL {
                                changed |= ui.selectable_value(&mut t.curve, curve, curve.label()).changed();
                            }
                        },
                    );
                    if ui.small_button("✖").clicked() {
                        drop = Some(ti);
                    }
                });
            }
            if let Some(ti) = drop {
                c.targets.remove(ti);
                changed = true;
            }
        });
    }
    if let Some(ci) = remove {
        p.controls.remove(ci);
        v.control = None;
        changed = true;
    }
    if ui.button("➕ Control").clicked() {
        let n = p.controls.len() + 1;
        p.controls.push(Control { name: format!("Control {n}"), ..Default::default() });
        changed = true;
    }
    if changed {
        app.commit("Edit controls");
    }
}

/// The preset's virtual surface: where each control sits, and live values from hardware.
fn surface(ui: &mut Ui, app: &mut App, v: &mut View, name: &str) {
    let Some(p) = app.project.presets.get(name) else { return };
    widgets::heading(ui, &format!("Surface: {}", p.surface));
    widgets::hint(
        ui,
        "Pick ◎ map on a control, then click an element. Map your hardware once in Settings › Controllers.",
    );
    let Some(surface) = app.project.surface(&p.surface) else {
        ui.label(RichText::new("Unknown surface").color(theme::BAD));
        return;
    };
    let inst = app.engine.instance(&preset_key(name));
    let bound: Vec<(Option<String>, String, Option<f32>)> = p
        .controls
        .iter()
        .enumerate()
        .map(|(i, c)| (c.element.clone(), c.name.clone(), inst.and_then(|n| v.controls.get(&(n, i)).copied())))
        .collect();
    if let Some(id) =
        draw_surface(ui, &surface, |el| bound.iter().find(|b| b.0.as_deref() == Some(el)).map(|b| (b.1.clone(), b.2)))
        && let Some(ci) = v.control
        && let Some(p) = app.project.presets.get_mut(name)
    {
        for (i, c) in p.controls.iter_mut().enumerate() {
            if i == ci {
                c.element = Some(id.clone());
            } else if c.element.as_deref() == Some(&id) {
                c.element = None;
            }
        }
        v.control = None;
        app.commit("Map control");
    }
}

/// Draws a surface; `label(element)` gives the bound name and live value. Returns the clicked
/// element id.
pub(crate) fn draw_surface(
    ui: &mut Ui,
    s: &Surface,
    label: impl Fn(&str) -> Option<(String, Option<f32>)>,
) -> Option<String> {
    draw_surface_edit(ui, s, label, false).0
}

/// Like [`draw_surface`]; with `movable`, also returns an element dragged and its new cell.
pub(crate) fn draw_surface_edit(
    ui: &mut Ui,
    s: &Surface,
    label: impl Fn(&str) -> Option<(String, Option<f32>)>,
    movable: bool,
) -> (Option<String>, Option<(usize, f32, f32)>) {
    let (cols, rows) = s.size();
    // Room to drag elements past the current edge.
    let (cols, rows) = if movable { (cols + 2.0, rows + 2.0) } else { (cols, rows) };
    let cell = (ui.available_width() / cols).clamp(28.0, 56.0);
    let (rect, _) = ui.allocate_exact_size(vec2(cols * cell, rows * cell + 14.0), Sense::hover());
    let p = ui.painter().clone();
    p.rect_filled(rect, 8.0, theme::BG);
    let mut clicked = None;
    let mut moved = None;
    for (i, e) in s.elements.iter().enumerate() {
        let (w, h) = e.kind.size();
        let r =
            egui::Rect::from_min_size(rect.min + vec2(e.x * cell, e.y * cell), vec2(w * cell, h * cell)).shrink(4.0);
        let sense = if movable { Sense::click_and_drag() } else { Sense::click() };
        let resp = ui.interact(r, ui.scope_id().with(("el", i)), sense);
        if resp.dragged()
            && let Some(pos) = resp.interact_pointer_pos()
        {
            let at = (pos - rect.min) / cell - vec2(w, h) / 2.0;
            moved = Some((i, at.x.round().max(0.0), at.y.round().max(0.0)));
        }
        let info = label(&e.id);
        let color = if info.is_some() { theme::ACCENT } else { theme::MUTED };
        let value = info.as_ref().and_then(|x| x.1);
        let hover = resp.hovered();
        let stroke = Stroke::new(if hover { 2.0 } else { 1.0 }, color);
        match e.kind {
            ElementKind::Knob => {
                p.circle_stroke(r.center(), r.width().min(r.height()) * 0.4, stroke);
                if let Some(t) = value {
                    let a = std::f32::consts::PI * (0.75 + 1.5 * t);
                    p.line_segment(
                        [r.center(), r.center() + vec2(a.cos(), a.sin()) * r.width() * 0.4],
                        Stroke::new(2.0, theme::TEXT),
                    );
                }
            }
            ElementKind::Fader => {
                p.rect_stroke(r.shrink2(vec2(r.width() * 0.3, 0.0)), 3.0, stroke, egui::StrokeKind::Inside);
                let t = value.unwrap_or(0.0);
                let y = r.bottom() - t * r.height();
                p.rect_filled(
                    egui::Rect::from_center_size(pos2(r.center().x, y), vec2(r.width() * 0.7, 6.0)),
                    2.0,
                    color,
                );
            }
            ElementKind::Button => _ = p.rect_stroke(r.shrink(4.0), 8.0, stroke, egui::StrokeKind::Inside),
            ElementKind::Pad => {
                p.rect_filled(r, 4.0, if value.is_some_and(|v| v > 0.0) { color } else { theme::CARD });
                p.rect_stroke(r, 4.0, stroke, egui::StrokeKind::Inside);
            }
        }
        p.text(r.center_top() + vec2(0.0, 2.0), Align2::CENTER_TOP, &e.id, FontId::proportional(9.0), theme::MUTED);
        if let Some((name, _)) = info {
            p.text(
                r.center_bottom(),
                Align2::CENTER_BOTTOM,
                widgets::short(&name, 9),
                FontId::proportional(10.0),
                theme::TEXT,
            );
        }
        if resp.clicked() || resp.drag_started() {
            clicked = Some(e.id.clone());
        }
    }
    (clicked, moved)
}
