//! Settings of this machine: the audio interface, buses, controllers, plugin and library
//! folders, and the MCP endpoint. Projects use the names; settings bind them to hardware.

use crate::instruments::{combo, draw_surface};
use crate::{Services, View, theme, widgets};
use backline_app::App;
use backline_model::{AudioBus, Controller, MidiBus, MidiCtl, MidiOut, MidiSource, brand};
use egui::{RichText, Ui};

pub fn show(ui: &mut Ui, app: &mut App, v: &mut View, services: &Services) {
    egui::ScrollArea::vertical().show(ui, |ui| {
        ui.set_max_width(900.0);
        audio(ui, app);
        outputs(ui, app);
        inputs(ui, app);
        midi_outputs(ui, app);
        controllers(ui, app, v);
        folders(ui, app, services);
        mcp(ui, app);
    });
}

/// MIDI learn: binds `element` of controller `c` to the message just received.
pub(crate) fn learned(app: &mut App, v: &mut View, port: usize, msg: [u8; 3], c: usize, element: &str) {
    let kind = msg[0] & 0xF0;
    if kind != 0xB0 && !(kind == 0x90 && msg[2] > 0) {
        return;
    }
    let Some(name) = app.engine.midi_inputs().get(port).map(|p| p.name.clone()) else { return };
    let Some(ctrl) = app.settings.controllers.get_mut(c) else { return };
    if ctrl.port.is_empty() {
        ctrl.port = name.clone();
    }
    if !name.contains(&ctrl.port) {
        return;
    }
    ctrl.map.insert(element.to_string(), MidiCtl { channel: (msg[0] & 15) + 1, number: msg[1], note: kind == 0x90 });
    v.learn = None;
    app.settings_changed(false);
}

fn section(ui: &mut Ui, title: &str, hint: &str) {
    ui.add_space(14.0);
    widgets::heading(ui, title);
    widgets::hint(ui, hint);
}

fn audio(ui: &mut Ui, app: &mut App) {
    section(ui, "Audio interface", "The device that plays everything. Changes reopen it.");
    let id = egui::Id::unique("audio_devices");
    let devices =
        ui.ctx().data_mut(|d| d.get_temp::<Vec<(String, Vec<String>, Vec<String>)>>(id)).unwrap_or_else(|| {
            let found = backline_engine::audio_devices();
            ui.ctx().data_mut(|d| d.insert_temp(id, found.clone()));
            found
        });
    let a = app.settings.audio.clone();
    let mut new = a.clone();
    egui::Grid::new("audio").num_columns(2).show(ui, |ui| {
        ui.label("System");
        opt_combo(ui, "host", &mut new.host, &devices.iter().map(|d| d.0.clone()).collect::<Vec<_>>());
        ui.end_row();
        let host = devices.iter().find(|d| Some(&d.0) == new.host.as_ref()).or_else(|| devices.first());
        ui.label("Output");
        opt_combo(ui, "out", &mut new.output, &host.map(|h| h.1.clone()).unwrap_or_default());
        ui.end_row();
        ui.label("Input");
        opt_combo(ui, "in", &mut new.input, &host.map(|h| h.2.clone()).unwrap_or_default());
        ui.end_row();
        ui.label("Sample rate");
        let rates: Vec<String> = ["44100", "48000", "88200", "96000"].map(String::from).to_vec();
        let mut rate = new.sample_rate.map(|r| r.to_string());
        opt_combo(ui, "rate", &mut rate, &rates);
        new.sample_rate = rate.and_then(|r| r.parse().ok());
        ui.end_row();
        ui.label("Buffer");
        let sizes: Vec<String> = ["64", "128", "256", "512", "1024"].map(String::from).to_vec();
        let mut buf = new.buffer.map(|b| b.to_string());
        opt_combo(ui, "buffer", &mut buf, &sizes);
        new.buffer = buf.and_then(|b| b.parse().ok());
        ui.end_row();
    });
    let st = app.engine.status().clone();
    ui.horizontal(|ui| {
        widgets::dot(ui, st.error.is_none());
        match &st.error {
            None => ui.label(format!(
                "{} · {} · {} Hz · {} outputs · {} inputs",
                st.host, st.device, st.sample_rate, st.outputs, st.inputs
            )),
            Some(e) => ui.label(RichText::new(e).color(theme::BAD)),
        };
        if ui.button("Reconnect").clicked() {
            ui.ctx().data_mut(|d| d.remove::<Vec<(String, Vec<String>, Vec<String>)>>(id));
            app.settings_changed(true);
        }
    });
    if new != a {
        app.settings.audio = new;
        app.settings_changed(true);
    }
}

/// A combo over `options` plus "Default" (`None`).
fn opt_combo(ui: &mut Ui, id: &str, value: &mut Option<String>, options: &[String]) {
    egui::ComboBox::from_id_salt(id)
        .width(280.0)
        .selected_text(value.clone().unwrap_or_else(|| "Default".into()))
        .show_ui(ui, |ui| {
            ui.selectable_value(value, None, "Default");
            for o in options {
                ui.selectable_value(value, Some(o.clone()), o);
            }
        });
}

fn channels_text(chans: &[u16]) -> String {
    chans.iter().map(|c| (c + 1).to_string()).collect::<Vec<_>>().join(", ")
}

fn parse_channels(s: &str) -> Vec<u16> {
    s.split([',', ' ', '+'])
        .filter_map(|x| x.trim().parse::<u16>().ok())
        .filter(|c| (1..=256).contains(c))
        .map(|c| c - 1)
        .collect()
}

/// Rows of buses with a name and channel list.
fn bus_list(ui: &mut Ui, id: &str, buses: &mut Vec<AudioBus>, new: &str) -> bool {
    let mut changed = false;
    let mut remove = None;
    for (i, b) in buses.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            changed |= ui.add(egui::TextEdit::singleline(&mut b.name).desired_width(140.0)).changed();
            ui.label("channels");
            let key = egui::Id::unique((id, i));
            let mut text =
                ui.ctx().data_mut(|d| d.get_temp::<String>(key)).unwrap_or_else(|| channels_text(&b.channels));
            let r = ui.add(egui::TextEdit::singleline(&mut text).desired_width(90.0).hint_text("1, 2"));
            if r.has_focus() {
                ui.ctx().data_mut(|d| d.insert_temp(key, text.clone()));
            } else {
                ui.ctx().data_mut(|d| d.remove::<String>(key));
            }
            if r.lost_focus() {
                b.channels = parse_channels(&text);
                changed = true;
            }
            if ui.small_button("✖").clicked() {
                remove = Some(i);
            }
        });
    }
    if let Some(i) = remove {
        buses.remove(i);
        changed = true;
    }
    if ui.button(format!("➕ {new}")).clicked() {
        let name = backline_model::unique_name(new, |n| buses.iter().any(|b| b.name == n));
        buses.push(AudioBus { name, channels: vec![0, 1] });
        changed = true;
    }
    changed
}

fn outputs(ui: &mut Ui, app: &mut App) {
    section(
        ui,
        "Outputs",
        "Name groups of interface outputs (e.g. Master = 1, 2; In-ear = 3). Presets and players pick these names.",
    );
    if bus_list(ui, "out_bus", &mut app.settings.outputs, "Output") {
        app.settings_changed(false);
    }
}

fn inputs(ui: &mut Ui, app: &mut App) {
    section(
        ui,
        "MIDI inputs",
        "Name the controllers a preset block can listen to. `All` always means every MIDI input.",
    );
    let ports: Vec<String> = app.engine.midi_inputs().into_iter().map(|p| p.name).collect();
    let mut changed = false;
    let mut remove = None;
    for (i, bus) in app.settings.inputs.iter_mut().enumerate() {
        widgets::card().show(ui, |ui| {
            ui.horizontal(|ui| {
                changed |= ui.add(egui::TextEdit::singleline(&mut bus.name).desired_width(140.0)).changed();
                if ui.small_button("✖").clicked() {
                    remove = Some(i);
                }
            });
            let mut drop = None;
            for (k, src) in bus.sources.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    changed |= combo(ui, &format!("src_{i}_{k}"), &mut src.port, &ports);
                    let ch = src.channel.map_or("any channel".into(), |c| format!("channel {c}"));
                    egui::ComboBox::from_id_salt(("src_ch", i, k)).selected_text(ch).show_ui(ui, |ui| {
                        changed |= ui.selectable_value(&mut src.channel, None, "any channel").changed();
                        for c in 1..=16 {
                            changed |= ui.selectable_value(&mut src.channel, Some(c), format!("channel {c}")).changed();
                        }
                    });
                    if ui.small_button("✖").clicked() {
                        drop = Some(k);
                    }
                });
            }
            if let Some(k) = drop {
                bus.sources.remove(k);
                changed = true;
            }
            if ui.small_button("➕ source").clicked() {
                bus.sources.push(MidiSource { port: ports.first().cloned().unwrap_or_default(), channel: None });
                changed = true;
            }
        });
    }
    if let Some(i) = remove {
        app.settings.inputs.remove(i);
        changed = true;
    }
    if ui.button("➕ MIDI input").clicked() {
        let name = backline_model::unique_name("Keys", |n| app.settings.inputs.iter().any(|b| b.name == n));
        app.settings.inputs.push(MidiBus { name, sources: Vec::new() });
        changed = true;
    }
    ui.horizontal_wrapped(|ui| {
        ui.label("Connected:");
        for p in app.engine.midi_inputs() {
            widgets::dot(ui, p.connected);
            ui.label(p.name);
        }
    });
    if changed {
        app.settings_changed(false);
    }
    section(ui, "Audio inputs", "Name interface inputs for presets that process audio (e.g. a vocal chain): Mic = 1.");
    if bus_list(ui, "in_bus", &mut app.settings.audio_inputs, "Audio input") {
        app.settings_changed(true);
    }
}

fn midi_outputs(ui: &mut Ui, app: &mut App) {
    section(ui, "MIDI outputs", "Where MIDI players without an instrument send their notes.");
    let ports: Vec<String> = app.engine.midi_outputs().into_iter().map(|p| p.name).collect();
    let mut changed = false;
    let mut remove = None;
    for (i, out) in app.settings.midi_outputs.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            changed |= ui.add(egui::TextEdit::singleline(&mut out.name).desired_width(140.0)).changed();
            changed |= combo(ui, &format!("mo_{i}"), &mut out.port, &ports);
            if ui.small_button("✖").clicked() {
                remove = Some(i);
            }
        });
    }
    if let Some(i) = remove {
        app.settings.midi_outputs.remove(i);
        changed = true;
    }
    if ui.button("➕ MIDI output").clicked() {
        app.settings
            .midi_outputs
            .push(MidiOut { name: "MIDI Out".into(), port: ports.first().cloned().unwrap_or_default() });
        changed = true;
    }
    if changed {
        app.settings_changed(false);
    }
}

fn controllers(ui: &mut Ui, app: &mut App, v: &mut View) {
    section(
        ui,
        "Controllers",
        "Map each physical controller onto a virtual surface once: every preset mapped on that surface then works with it.",
    );
    let ports: Vec<String> = app.engine.midi_inputs().into_iter().map(|p| p.name).collect();
    let surfaces = app.project.surface_names();
    let mut changed = false;
    let mut remove = None;
    for i in 0..app.settings.controllers.len() {
        let Some(c) = app.settings.controllers.get(i).cloned() else { continue };
        let mut c2 = c.clone();
        widgets::card().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label("Port");
                combo(ui, &format!("cport_{i}"), &mut c2.port, &ports);
                ui.label("as");
                combo(ui, &format!("csurf_{i}"), &mut c2.surface, &surfaces);
                if ui.small_button("✖").clicked() {
                    remove = Some(i);
                }
            });
            let learning = v.learn.as_ref().filter(|l| l.0 == i).map(|l| l.1.clone());
            match &learning {
                Some(el) => ui.label(
                    RichText::new(format!(
                        "Move or press the control for `{el}` on your device… (click it again to cancel)"
                    ))
                    .color(theme::ACCENT),
                ),
                None => ui.label(
                    RichText::new("Click an element, then move the matching knob, fader or pad.")
                        .small()
                        .color(theme::MUTED),
                ),
            };
            if let Some(s) = app.project.surface(&c2.surface) {
                let clicked = draw_surface(ui, &s, |el| {
                    let mapped = c2.map.get(el).map(|m| {
                        if m.note {
                            format!("N{} ch{}", m.number, m.channel)
                        } else {
                            format!("CC{} ch{}", m.number, m.channel)
                        }
                    });
                    if learning.as_deref() == Some(el) { Some(("…".into(), None)) } else { mapped.map(|m| (m, None)) }
                });
                if let Some(el) = clicked {
                    v.learn = if learning.as_deref() == Some(el.as_str()) { None } else { Some((i, el)) };
                }
            }
        });
        if c2 != c
            && let Some(slot) = app.settings.controllers.get_mut(i)
        {
            *slot = c2;
            changed = true;
        }
    }
    if let Some(i) = remove {
        app.settings.controllers.remove(i);
        v.learn = None;
        changed = true;
    }
    if ui.button("➕ Controller").clicked() {
        app.settings.controllers.push(Controller {
            port: ports.first().cloned().unwrap_or_default(),
            surface: backline_model::GENERIC_SURFACE.into(),
            ..Default::default()
        });
        changed = true;
    }
    if changed {
        app.settings_changed(false);
    }
}

fn folders(ui: &mut Ui, app: &mut App, services: &Services) {
    for (title, hint, plugins) in [
        (
            "Plug-in folders",
            "Extra folders to scan for CLAP and VST3 plug-ins (the standard ones are always scanned).",
            true,
        ),
        (
            "Library",
            "Folders shown in the browser, e.g. other projects: drag their clips, import their presets.",
            false,
        ),
    ] {
        section(ui, title, hint);
        let list = if plugins { &mut app.settings.plugin_folders } else { &mut app.settings.library_folders };
        let mut remove = None;
        for (i, f) in list.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.label(f.display().to_string());
                if ui.small_button("✖").clicked() {
                    remove = Some(i);
                }
            });
        }
        let mut changed = false;
        if let Some(i) = remove {
            list.remove(i);
            changed = true;
        }
        if let Some(pick) = &services.pick_folder
            && ui.button("➕ Add folder").clicked()
            && let Some(dir) = pick(title)
        {
            list.push(dir);
            changed = true;
        }
        if changed {
            app.settings_changed(false);
        }
    }
}

fn mcp(ui: &mut Ui, app: &mut App) {
    section(
        ui,
        "AI assistants (MCP)",
        "Let an assistant read and edit the project, see what you see, and drive the app.",
    );
    let mut on = app.settings.mcp_port.is_some();
    let mut port = app.settings.mcp_port.unwrap_or(7700);
    let mut changed = false;
    ui.horizontal(|ui| {
        changed |= ui.checkbox(&mut on, "Serve MCP on 127.0.0.1, port").changed();
        changed |= ui.add(egui::DragValue::new(&mut port).range(1024..=65535)).changed();
        widgets::hint(ui, "(takes effect at next start)");
    });
    if changed {
        app.settings.mcp_port = on.then_some(port);
        app.settings_changed(false);
    }
    let cmd = format!("claude mcp add --transport http {} http://127.0.0.1:{port}/mcp", brand::ID);
    ui.horizontal(|ui| {
        ui.label(RichText::new(&cmd).monospace());
        if ui.small_button("Copy").clicked() {
            ui.ctx().copy_text(cmd.clone());
        }
    });
    widgets::hint(
        ui,
        &format!(
            "Headless, without the app: {} mcp <project folder>",
            brand::ID.split('-').next_back().unwrap_or("backline")
        ),
    );
}
