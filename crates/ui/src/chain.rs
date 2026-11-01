//! The chain editor, shared by presets and players: device cards, racks, drop targets, and the
//! parameter panel of the selected device.

use crate::{Drag, theme, widgets};
use backline_model::{Control, Curve, Layer, Slot, SlotKind, Target, unique_name};
use egui::{RichText, Stroke, Ui, vec2};

/// What the user asked for besides editing the chain.
#[derive(Default)]
pub(crate) struct Out {
    pub(crate) changed: bool,
    /// Open a referenced preset.
    pub(crate) open_preset: Option<String>,
}

fn device_name(plugin: &str) -> String {
    backline_devices::info(plugin).map_or_else(|| plugin.to_string(), |i| i.name.to_string())
}

fn slot_for(drag: &Drag, ids: &mut Vec<String>) -> Option<Slot> {
    let (base, kind) = match drag {
        Drag::Device(id) => (
            backline_devices::info(id).map_or(id.as_str(), |i| i.short_name).to_lowercase(),
            SlotKind::Device { plugin: id.clone(), params: Default::default(), state: None },
        ),
        Drag::Preset(name) => (name.to_lowercase(), SlotKind::Preset { preset: name.clone() }),
        _ => return None,
    };
    let base: String = base.chars().map(|c| if c.is_alphanumeric() { c } else { '_' }).collect();
    let id = unique_name(&base, |n| ids.iter().any(|i| i == n));
    ids.push(id.clone());
    Some(Slot { id, bypass: false, kind })
}

/// Draws `chain` left to right. `ids` are all slot ids of the owner (kept unique).
pub(crate) fn chain(
    ui: &mut Ui,
    chain: &mut Vec<Slot>,
    ids: &mut Vec<String>,
    selected: &mut Option<String>,
    out: &mut Out,
) {
    let mut remove = None;
    let mut swap = None;
    let n = chain.len();
    for (i, slot) in chain.iter_mut().enumerate() {
        if i > 0 {
            ui.label(RichText::new("➡").size(18.0).color(theme::MUTED));
        }
        let is_sel = selected.as_deref() == Some(slot.id.as_str());
        let color = match &slot.kind {
            SlotKind::Device { plugin, .. } => theme::kind(backline_devices::kind(plugin)),
            SlotKind::Layers { .. } => theme::TEXT,
            SlotKind::Preset { .. } => theme::ACCENT,
        };
        let frame = widgets::card()
            .stroke(Stroke::new(if is_sel { 2.0 } else { 1.0 }, if is_sel { theme::ACCENT } else { color }));
        let r = frame.show(ui, |ui| {
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    let title = match &slot.kind {
                        SlotKind::Device { plugin, .. } => device_name(plugin),
                        SlotKind::Layers { .. } => "Rack".into(),
                        SlotKind::Preset { preset } => format!("▣ {preset}"),
                    };
                    ui.label(RichText::new(widgets::short(&title, 18)).strong().color(color));
                    if ui.small_button("✖").on_hover_text("Remove").clicked() {
                        remove = Some(i);
                    }
                });
                ui.horizontal(|ui| {
                    widgets::hint(ui, &slot.id);
                    if i > 0 && ui.small_button("◀").clicked() {
                        swap = Some((i - 1, i));
                    }
                    if i + 1 < n && ui.small_button("▶").clicked() {
                        swap = Some((i, i + 1));
                    }
                    let mut on = !slot.bypass;
                    if ui.checkbox(&mut on, "").on_hover_text("On / bypass").changed() {
                        slot.bypass = !on;
                        out.changed = true;
                    }
                });
                match &mut slot.kind {
                    SlotKind::Layers { layers } => rack(ui, layers, ids, selected, out),
                    SlotKind::Preset { preset } => {
                        if ui.small_button("Open").clicked() {
                            out.open_preset = Some(preset.clone());
                        }
                    }
                    SlotKind::Device { .. } => {}
                }
            });
        });
        if r.response.interact(egui::Sense::click()).clicked() {
            *selected = Some(slot.id.clone());
        }
    }
    let (_, dropped) = ui.dnd_drop_zone::<Drag, ()>(widgets::card(), |ui| {
        ui.set_min_size(vec2(90.0, 40.0));
        ui.label(RichText::new("➕ drop a device\n or preset").small().color(theme::MUTED));
    });
    if let Some(slot) = dropped.and_then(|d| slot_for(&d, ids)) {
        *selected = Some(slot.id.clone());
        chain.push(slot);
        out.changed = true;
    }
    if let Some(i) = remove {
        chain.remove(i);
        out.changed = true;
    }
    if let Some((a, b)) = swap {
        chain.swap(a, b);
        out.changed = true;
    }
}

fn rack(ui: &mut Ui, layers: &mut Vec<Layer>, ids: &mut Vec<String>, selected: &mut Option<String>, out: &mut Out) {
    let mut remove = None;
    for (i, l) in layers.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            out.changed |=
                ui.add(egui::TextEdit::singleline(&mut l.name).desired_width(70.0).hint_text("Layer")).changed();
            ui.label("keys");
            out.changed |=
                ui.add(egui::DragValue::new(&mut l.keys[0]).range(0..=127)).on_hover_text("Lowest note").changed();
            out.changed |=
                ui.add(egui::DragValue::new(&mut l.keys[1]).range(0..=127)).on_hover_text("Highest note").changed();
            out.changed |=
                ui.add(egui::DragValue::new(&mut l.volume_db).range(-60.0..=12.0).suffix(" dB").speed(0.2)).changed();
            out.changed |= ui.toggle_value(&mut l.mute, "M").changed();
            if ui.small_button("✖").clicked() {
                remove = Some(i);
            }
        });
        ui.horizontal(|ui| {
            ui.add_space(12.0);
            chain(ui, &mut l.chain, ids, selected, out);
        });
    }
    if let Some(i) = remove {
        layers.remove(i);
        out.changed = true;
    }
    if ui.small_button("➕ layer").clicked() {
        layers.push(Layer { name: format!("Layer {}", layers.len() + 1), ..Default::default() });
        out.changed = true;
    }
}

/// Parameters of the selected slot. Right-click a knob to drive it from a control.
/// Returns `(changed, open_editor)`.
pub(crate) fn params(ui: &mut Ui, slot: &mut Slot, mut controls: Option<&mut Vec<Control>>) -> (bool, bool) {
    let (mut changed, mut open) = (false, false);
    let id = slot.id.clone();
    match &mut slot.kind {
        SlotKind::Device { plugin, params, .. } => {
            let Some(info) = backline_devices::info(plugin) else {
                ui.label(RichText::new(format!("`{plugin}` is not installed on this machine.")).color(theme::BAD));
                return (false, false);
            };
            ui.horizontal(|ui| {
                widgets::heading(ui, info.name);
                widgets::hint(ui, &format!("{id} · {plugin}"));
                if backline_devices::is_external(plugin) && ui.button("Open plugin window").clicked() {
                    open = true;
                }
            });
            if info.params.is_empty() {
                widgets::hint(ui, "No parameters.");
            }
            ui.horizontal_wrapped(|ui| {
                for p in info.params.iter().take(256) {
                    let mut v = params.get(p.id).copied().unwrap_or(p.default);
                    let r = widgets::knob(ui, &mut v, p);
                    if r.changed() {
                        if (v - p.default).abs() < f32::EPSILON {
                            params.remove(p.id);
                        } else {
                            params.insert(p.id.to_string(), v);
                        }
                        changed = true;
                    }
                    if let Some(controls) = controls.as_deref_mut() {
                        r.context_menu(|ui| {
                            ui.label("Drive from control");
                            let target = Target {
                                device: id.clone(),
                                param: p.id.into(),
                                min: p.min,
                                max: p.max,
                                curve: Curve::Linear,
                            };
                            for c in controls.iter_mut() {
                                if ui.button(&c.name).clicked() {
                                    c.targets.push(target.clone());
                                    changed = true;
                                }
                            }
                            if ui.button("➕ New control").clicked() {
                                controls.push(Control { name: p.name.into(), element: None, targets: vec![target] });
                                changed = true;
                            }
                        });
                    }
                }
            });
        }
        SlotKind::Layers { .. } => {
            widgets::hint(ui, "A rack plays its layers in parallel. Select a device inside it to edit.")
        }
        SlotKind::Preset { preset } => {
            widgets::hint(ui, &format!("Plays the chain of preset `{preset}`. Edit it there."))
        }
    }
    (changed, open)
}
