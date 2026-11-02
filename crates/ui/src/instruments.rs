//! Patches: what each keyboard plays. The patches side by side, the selected one's sound chain,
//! its keyboard and layers, its controls, and where they sit on a control surface.

use crate::browser::{self, Footer};
use crate::chain::{self, Out};
use crate::icons::{self, Icon};
use crate::surfaces::{self, Draw};
use crate::widgets::{self, Look};
use crate::{Drag, Services, View, theme};
use backline_app::App;
use backline_engine::preset_key;
use backline_model::{BlockKind, Control, Curve, Preset, SlotKind, Target, find_mut, unique_name, walk};
use egui::{Align, Align2, Color32, Key, Layout, Margin, Rect, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};

pub fn show(ui: &mut Ui, app: &mut App, v: &mut View, services: &Services) {
    browser::show(ui, app, v, services, Footer::Hint("Drag onto the chain to add it."));
    browser::import_pending(ui, app);
    egui::ScrollArea::vertical().id_salt("patches").show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 12.0;
        strip(ui, app);
        let Some(name) = app.ui.preset.clone().filter(|n| app.project.presets.contains_key(n)) else {
            ui.add_space(60.0);
            ui.vertical_centered(|ui| {
                ui.label(theme::tw("No patch selected", 22.0, 700.0, 92.0));
                widgets::hint(ui, "A patch is what a keyboard plays: instruments, effects, layers and splits.");
            });
            return;
        };
        editor(ui, app, v, &name);
        let w = ui.available_width();
        let left = ((w - 12.0) / 2.15).floor();
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            ui.vertical(|ui| {
                ui.set_width(left);
                controls(ui, app, v, &name);
            });
            ui.vertical(|ui| {
                ui.set_width(w - 12.0 - left);
                surface(ui, app, v, &name);
            });
        });
    });
}

/// Every patch as a card: select, level, mute. Then a button for a new one.
fn strip(ui: &mut Ui, app: &mut App) {
    let names: Vec<String> = app.project.presets.keys().cloned().collect();
    let n = names.len().max(1) as f32;
    let w = ((ui.available_width() - 104.0 - 10.0 * n) / n).max(128.0);
    let mut changed = false;
    let mut new = false;
    egui::ScrollArea::horizontal().id_salt("strip").show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            for name in &names {
                changed |= patch_card(ui, app, name, w);
            }
            new = widgets::drop_zone(ui, vec2(104.0, 76.0), "New patch")
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked();
        });
    });
    if changed {
        app.commit("Mixer");
    }
    if new {
        let name = unique_name("New patch", |n| app.project.presets.contains_key(n));
        app.project.presets.insert(name.clone(), Preset::default());
        app.ui.preset = Some(name.clone());
        app.ui.device = None;
        app.commit("New patch");
        widgets::start_rename(ui.ctx(), "patch", &name);
    }
}

fn patch_card(ui: &mut Ui, app: &mut App, name: &str, w: f32) -> bool {
    let selected = app.ui.preset.as_deref() == Some(name);
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 76.0), Sense::click());
    let p = ui.painter();
    let (fill, stroke) = if selected {
        (theme::CARD, Stroke::new(1.5, theme::ACCENT))
    } else {
        (if resp.hovered() { theme::GHOST_HOVER } else { theme::PANEL }, Stroke::new(1.0, theme::EDGE))
    };
    p.rect(rect, 12.0, fill, stroke, StrokeKind::Inside);
    let at = pos2(rect.left() + 12.0, rect.top() + 21.0);
    theme::text_max(p, at, Align2::LEFT_CENTER, name, 14.0, 600.0, theme::TEXT, w - 54.0);
    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && !selected {
        app.ui.preset = Some(name.to_string());
        app.ui.device = None;
        app.sync();
    }
    let Some(preset) = app.project.presets.get_mut(name) else { return false };
    let mut changed = false;
    let mute = Rect::from_min_size(pos2(rect.right() - 36.0, rect.top() + 8.0), Vec2::splat(26.0));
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
    let level = Rect::from_min_size(pos2(rect.left() + 12.0, rect.bottom() - 26.0), vec2(w - 70.0, 16.0));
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
    let at = pos2(rect.right() - 12.0, level.center().y);
    theme::text(ui.painter(), at, Align2::RIGHT_CENTER, &db, 12.0, 400.0, theme::TEXT3);
    changed
}

/// Songs, players and patches that play this patch, in words.
fn used_in(app: &App, name: &str) -> String {
    let songs: Vec<String> = app
        .project
        .songs
        .iter()
        .filter(|(_, s)| {
            std::iter::once(&s.main)
                .chain(s.scenes.values())
                .any(|t| t.blocks.iter().any(|b| matches!(&b.kind, BlockKind::Preset(p) if p.name == name)))
        })
        .map(|(n, _)| n.clone())
        .collect();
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

fn editor(ui: &mut Ui, app: &mut App, v: &mut View, name: &str) {
    let frame = widgets::panel().corner_radius(14).inner_margin(Margin { left: 18, right: 16, top: 14, bottom: 16 });
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 10.0;
        header(ui, app, name);
        if let Some(e) = app.engine.errors().get(&preset_key(name)) {
            ui.horizontal(|ui| {
                widgets::tile(ui, Icon::Alert, theme::PROBLEM_FILL, theme::PROBLEM_TEXT, 22.0);
                ui.label(theme::t(e, 13.0, 400.0).color(theme::PROBLEM_TEXT));
            });
        }
        let mut out = Out::default();
        if let Some(p) = app.project.presets.get_mut(name) {
            let featured: Vec<(String, String)> =
                p.controls.iter().flat_map(|c| c.targets.iter().map(|t| (t.device.clone(), t.param.clone()))).collect();
            let output = p.output.clone();
            chain::row(ui, &mut p.chain, &mut app.ui.device, &mut out, &output, &featured);
            if let Some(id) = app.ui.device.clone() {
                let Preset { chain, controls, .. } = p;
                let mut ids = chain::slot_ids(chain);
                let mut op = None;
                if let Some(slot) = find_mut(chain, &id) {
                    let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
                    ui.painter().rect_filled(line, 0.0, theme::EDGE);
                    op = chain::params(ui, slot, Some(controls), &mut app.ui.device, &mut out, &mut ids);
                } else {
                    app.ui.device = None;
                }
                if let Some(op) = op {
                    out.changed |= chain::apply(chain, &id, op);
                    if op == chain::Op::Remove {
                        app.ui.device = None;
                    }
                }
            }
        }
        if out.changed {
            app.commit("Edit patch");
        }
        if let Some(p) = out.open_preset {
            app.ui.preset = Some(p);
            app.ui.device = None;
            app.sync();
        }
        if let Some(slot) = out.open_editor {
            let key = preset_key(name);
            app.message = app.engine.open_editor(&key, &key, &slot).err();
        }
        ui.add_space(4.0);
        keyboard(ui, app, v, name);
    });
}

fn header(ui: &mut Ui, app: &mut App, name: &str) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.horizontal(|ui| {
                if let Some(new) = widgets::editable_title(ui, "patch", name, 21.0) {
                    app.message = app.rename_preset(name, &new).err();
                }
            });
            widgets::label(ui, &used_in(app, name));
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let mut act = None;
            widgets::more(ui, "More patch actions", |ui| {
                if widgets::action(ui, Icon::Keyboard, "Add layers (a keyboard split)").clicked() {
                    act = Some(0);
                }
                if widgets::action(ui, Icon::Plus, "Duplicate patch").clicked() {
                    act = Some(1);
                }
                if widgets::danger(ui, Icon::Trash, "Delete patch").clicked() {
                    act = Some(2);
                }
            });
            let mut outputs: Vec<String> = app.settings.outputs.iter().map(|b| b.name.clone()).collect();
            outputs.extend(app.settings.midi_outputs.iter().map(|b| b.name.clone()));
            let Some(p) = app.project.presets.get_mut(name) else { return };
            let mut changed = widgets::combo(ui, "patch_output", &mut p.output, &outputs, 128.0);
            widgets::label(ui, "Output");
            match act {
                Some(0) => {
                    let id = p.new_slot_id("layers");
                    p.chain.insert(
                        0,
                        backline_model::Slot {
                            id: id.clone(),
                            bypass: false,
                            kind: SlotKind::Layers {
                                layers: vec![
                                    backline_model::Layer { name: "Low".into(), keys: [0, 59], ..Default::default() },
                                    backline_model::Layer {
                                        name: "High".into(),
                                        keys: [60, 127],
                                        ..Default::default()
                                    },
                                ],
                            },
                        },
                    );
                    app.ui.device = Some(id);
                    changed = true;
                }
                Some(1) => {
                    let copy = p.clone();
                    let new = unique_name(name, |n| app.project.presets.contains_key(n));
                    app.project.presets.insert(new.clone(), copy);
                    app.ui.preset = Some(new);
                    changed = true;
                }
                Some(2) => {
                    app.project.presets.remove(name);
                    app.ui.preset = app.project.presets.keys().next().cloned();
                    app.ui.device = None;
                    changed = true;
                }
                _ => {}
            }
            if changed {
                app.commit("Edit patch");
            }
        });
    });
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

/// The keys the patch's layers cover, then a keyboard to play it: mouse, the computer keys
/// A to K (Z and X shift the octave), or any MIDI keyboard.
fn keyboard(ui: &mut Ui, app: &mut App, v: &mut View, name: &str) {
    const LOW: u8 = 36;
    const WHITE: usize = 36;
    let key = preset_key(name);
    let mut notes = Vec::new();
    if !ui.ctx().egui_wants_keyboard_input() {
        let low = (v.octave.clamp(0, 8) * 12) as u8;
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
    let layers: Vec<(String, [u8; 2])> = app
        .project
        .presets
        .get(name)
        .and_then(|p| {
            p.chain.iter().find_map(|s| match &s.kind {
                SlotKind::Layers { layers } => Some(layers.iter().map(|l| (l.name.clone(), l.keys)).collect()),
                _ => None,
            })
        })
        .unwrap_or_default();
    let width = ui.available_width();
    if !layers.is_empty() {
        let (rect, _) = ui.allocate_exact_size(vec2(width, layers.len() as f32 * 22.0), Sense::hover());
        let keys = Rect::from_min_size(rect.min, vec2(width, 62.0));
        let p = ui.painter();
        for (i, (lname, [lo, hi])) in layers.iter().enumerate() {
            let a = widgets::key_span(keys, LOW, WHITE, (*lo).max(LOW)).0;
            let b = widgets::key_span(keys, LOW, WHITE, *hi).1.min(rect.right());
            if b <= a {
                continue;
            }
            let color = chain::layer_color(i);
            let r =
                Rect::from_min_max(pos2(a, rect.top() + i as f32 * 22.0), pos2(b, rect.top() + i as f32 * 22.0 + 19.0));
            p.rect(r, 6.0, color.gamma_multiply(0.18), Stroke::new(1.0, color.gamma_multiply(0.5)), StrokeKind::Inside);
            for x in [r.left() + 6.0, r.right() - 6.0] {
                p.rect_filled(Rect::from_center_size(pos2(x, r.center().y), vec2(4.0, 11.0)), 2.0, color);
            }
            let label = theme::text_max(
                p,
                pos2(r.left() + 14.0, r.center().y),
                Align2::LEFT_CENTER,
                lname,
                11.5,
                650.0,
                theme::TEXT,
                r.width() - 28.0,
            );
            let range = format!("{} to {}", widgets::note_name(*lo), widgets::note_name(*hi));
            let max = r.right() - label.right() - 22.0;
            theme::text_max(
                p,
                pos2(label.right() + 8.0, r.center().y),
                Align2::LEFT_CENTER,
                &range,
                11.0,
                400.0,
                theme::TEXT2,
                max,
            );
        }
    }
    let color_of = |n: u8| {
        layers.iter().position(|(_, [lo, hi])| (*lo..=*hi).contains(&n)).map_or(theme::ACCENT, chain::layer_color)
    };
    let mut lit: Vec<(u8, Color32)> = v.keys_down.iter().map(|n| (*n, color_of(*n))).collect();
    lit.extend(v.mouse_note.map(|n| (n, color_of(n))));
    notes.extend(widgets::keyboard(ui, LOW, WHITE, &lit, &mut v.mouse_note, 62.0));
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
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::click());
    let p = ui.painter();
    let border = if resp.hovered() { theme::FIELD_HOVER } else { theme::LINE };
    p.rect(rect, 8.0, theme::FIELD, Stroke::new(1.0, border), StrokeKind::Inside);
    let r = rect.shrink(8.0);
    let pts: Vec<egui::Pos2> = (0..=16)
        .map(|i| i as f32 / 16.0)
        .map(|t| pos2(r.left() + t * r.width(), r.bottom() - curve.apply(t) * r.height()))
        .collect();
    p.add(egui::Shape::line(pts, Stroke::new(2.0, theme::TEXT)));
    let clicked = resp.on_hover_text(curve_tip(*curve)).on_hover_cursor(egui::CursorIcon::PointingHand).clicked();
    if clicked {
        let i = Curve::ALL.iter().position(|c| c == curve).unwrap_or(0);
        *curve = Curve::ALL.get((i + 1) % Curve::ALL.len()).copied().unwrap_or(Curve::Linear);
    }
    clicked
}

/// The controls: knobs the musician cares about, each turning device settings.
fn controls(ui: &mut Ui, app: &mut App, v: &mut View, name: &str) {
    let surface_name = app.project.presets.get(name).map(|p| p.surface.clone()).unwrap_or_default();
    widgets::panel().inner_margin(Margin { left: 16, right: 14, top: 14, bottom: 14 }).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 10.0;
        let mut add = false;
        ui.horizontal(|ui| {
            ui.label(theme::t("Controls", 15.0, 650.0));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                add = widgets::button(ui, Look::Secondary, Some(Icon::Plus), "Add control", 30.0).clicked();
            });
        });
        let Some(p) = app.project.presets.get_mut(name) else { return };
        let devices: Vec<(String, String)> = p
            .slot_ids()
            .iter()
            .filter_map(|id| Some((id.to_string(), p.slot(id)?.plugin()?.to_string())))
            .collect();
        let mut changed = add;
        if add {
            let n = p.controls.len() + 1;
            p.controls.push(Control { name: format!("Control {n}"), ..Default::default() });
        }
        let mut remove = None;
        for (ci, c) in p.controls.iter_mut().enumerate() {
            let open_id = egui::Id::unique(("control_open", name, ci));
            let mut open = ui.data(|d| d.get_temp(open_id)).unwrap_or(ci == 0);
            widgets::card().inner_margin(Margin::symmetric(12, 10)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let grip = ui.dnd_drag_source(egui::Id::unique(("control_drag", name, ci)), Drag::Control(ci), |ui| {
                        let (r, _) = ui.allocate_exact_size(vec2(14.0, 26.0), Sense::hover());
                        icons::paint(ui.painter(), Rect::from_center_size(r.center(), Vec2::splat(14.0)), Icon::Grip, theme::FAINT);
                    });
                    grip.response.on_hover_text("Drag onto a knob, fader or pad").on_hover_cursor(egui::CursorIcon::Grab);
                    let w = (ui.available_width() - 150.0).max(80.0);
                    changed |= widgets::inline_field(ui, &mut c.name, w).changed();
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let (icon, tip) = if open { (Icon::Up, "Collapse") } else { (Icon::Down, "Expand") };
                        if widgets::icon_button_sized(ui, icon, tip, 26.0, theme::TEXT2).clicked() {
                            open = !open;
                        }
                        let picking = v.control == Some(ci);
                        let chip = match (&c.element, picking) {
                            (_, true) => widgets::chip(ui, "Click an element", theme::ACCENT, theme::ON_ACCENT),
                            (Some(e), _) => widgets::chip(ui, e, theme::ACCENT_FILL, theme::ACCENT_TEXT),
                            (None, _) => widgets::chip_dashed(ui, &format!("Not on {surface_name}")),
                        };
                        let tip = "Where it sits on the surface: click, then click a knob, fader or pad";
                        if chip.on_hover_text(tip).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                            v.control = if picking { None } else { Some(ci) };
                        }
                    });
                });
                if !open {
                    let what: Vec<String> = c
                        .targets
                        .iter()
                        .map(|t| param_name(&devices, &t.device, &t.param))
                        .collect();
                    if !what.is_empty() {
                        widgets::label(ui, &what.join(", "));
                    }
                    return;
                }
                let mut drop = None;
                for (ti, t) in c.targets.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        changed |= target_pick(ui, (name, ci, ti), t, &devices);
                        let plugin = devices.iter().find(|d| d.0 == t.device).map(|d| d.1.as_str()).unwrap_or_default();
                        let info = backline_devices::info(plugin).and_then(|i| i.param(&t.param));
                        let w = (ui.available_width() - 32.0 - 26.0 - 20.0).max(60.0);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.add_space(4.0);
                            match info {
                                Some(info) => {
                                    let (mut lo, mut hi) = (info.to_normalized(t.min), info.to_normalized(t.max));
                                    if widgets::range(ui, &mut lo, &mut hi, w).changed() {
                                        t.min = info.from_normalized(lo);
                                        t.max = info.from_normalized(hi);
                                        changed = true;
                                    }
                                    widgets::label(ui, &format!("{} to {}", info.format(t.min), info.format(t.max)));
                                }
                                None => _ = widgets::label(ui, "Pick a setting"),
                            }
                        });
                        changed |= curve_button(ui, &mut t.curve);
                        if widgets::icon_button_sized(ui, Icon::Close, "Remove this setting", 26.0, theme::TEXT3).clicked() {
                            drop = Some(ti);
                        }
                    });
                }
                if let Some(ti) = drop {
                    c.targets.remove(ti);
                    changed = true;
                }
                ui.horizontal(|ui| {
                    if widgets::ghost(ui, Some(Icon::Plus), "Add a setting").clicked()
                        && let Some((device, plugin)) = devices.first()
                        && let Some(p) = backline_devices::info(plugin).and_then(|i| i.params.first())
                    {
                        c.targets.push(Target { device: device.clone(), param: p.id.into(), min: p.min, max: p.max, curve: Curve::Linear });
                        changed = true;
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if widgets::button(ui, Look::Ghost, Some(Icon::Trash), "Remove control", 28.0).clicked() {
                            remove = Some(ci);
                        }
                    });
                });
            });
            ui.data_mut(|d| d.insert_temp(open_id, open));
        }
        if p.controls.is_empty() {
            widgets::hint(ui, "A control is a knob you care about, like Brightness. One control can turn several settings at once. Right-click a knob above to start one.");
        }
        if let Some(ci) = remove {
            p.controls.remove(ci);
            v.control = None;
            changed = true;
        }
        if changed {
            app.commit("Edit controls");
        }
    });
}

/// "Synth Cutoff".
fn param_name(devices: &[(String, String)], device: &str, param: &str) -> String {
    let plugin = devices.iter().find(|d| d.0 == device).map(|d| d.1.as_str()).unwrap_or_default();
    let p = backline_devices::info(plugin).and_then(|i| i.param(param)).map_or(param, |p| p.name);
    format!("{} {p}", widgets::short(device, 12))
}

/// Which device setting a control turns.
fn target_pick(ui: &mut Ui, id: (&str, usize, usize), t: &mut Target, devices: &[(String, String)]) -> bool {
    let mut changed = false;
    let text = param_name(devices, &t.device, &t.param);
    widgets::select_h(ui, ("target", id.0, id.1, id.2), &text, 150.0, 32.0, |ui| {
        egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
            for (device, plugin) in devices {
                let Some(info) = backline_devices::info(plugin) else { continue };
                ui.add_space(4.0);
                widgets::label(ui, &format!("{device}: {}", info.name));
                for p in info.params {
                    if widgets::item(ui, t.device == *device && t.param == p.id, p.name).clicked() {
                        *t = Target {
                            device: device.clone(),
                            param: p.id.into(),
                            min: p.min,
                            max: p.max,
                            curve: t.curve,
                        };
                        changed = true;
                    }
                }
            }
        });
    });
    changed
}

/// Where the controls sit on the patch's surface, and live values from the hardware.
fn surface(ui: &mut Ui, app: &mut App, v: &mut View, name: &str) {
    let Some(p) = app.project.presets.get(name) else { return };
    let current = p.surface.clone();
    let placed = p.controls.iter().filter(|c| c.element.is_some()).count();
    widgets::panel().inner_margin(Margin { left: 16, right: 16, top: 14, bottom: 16 }).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 12.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            ui.label(theme::t("Surface", 15.0, 650.0));
            let g = theme::galley(ui.painter(), &current, 13.0, 650.0, 200.0);
            let (rect, resp) = ui.allocate_exact_size(vec2(g.size().x + 60.0, 30.0), Sense::click());
            let painter = ui.painter();
            painter.rect_filled(rect, 8.0, if resp.hovered() { theme::RAISED_HOVER } else { theme::HOVER });
            painter.galley(pos2(rect.left() + 10.0, rect.center().y - g.size().y / 2.0), g, theme::TEXT);
            let badge = Rect::from_center_size(pos2(rect.right() - 36.0, rect.center().y), vec2(18.0, 18.0));
            painter.rect_filled(badge, 9.0, theme::ACCENT_FILL);
            theme::text(
                painter,
                badge.center(),
                Align2::CENTER_CENTER,
                &placed.to_string(),
                11.0,
                700.0,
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
        let hit = widgets::card().corner_radius(14).inner_margin(Margin::symmetric(18, 16)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let hit = surfaces::draw(
                ui,
                &s,
                |el| bound.iter().find(|b| b.0.as_deref() == Some(el)).map(|b| (b.1.clone(), b.2)),
                Draw { picking: v.control.is_some(), ..Default::default() },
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
        let target = hit.dropped.and_then(|(el, d)| match d {
            Drag::Control(ci) => Some((ci, el)),
            _ => None,
        });
        let target = target.or_else(|| v.control.zip(hit.clicked));
        if let Some((ci, el)) = target
            && let Some(p) = app.project.presets.get_mut(name)
        {
            for (i, c) in p.controls.iter_mut().enumerate() {
                if i == ci {
                    c.element = Some(el.clone());
                } else if c.element.as_deref() == Some(el.as_str()) {
                    c.element = None;
                }
            }
            v.control = None;
            app.commit("Map control");
        }
    });
}
