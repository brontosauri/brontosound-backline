//! Settings of this computer: the audio interface, outputs, keyboards and controllers, plug-in
//! and library folders, and the AI assistant. Projects use names; settings bind them to hardware.

use crate::icons::Icon;
use crate::surfaces::{self, Draw, short_port};
use crate::widgets::{self, Look};
use crate::{Services, View, browser, theme};
use backline_app::App;
use backline_model::{AudioBus, Controller, MidiBus, MidiCtl, MidiOut, MidiSource, brand};
use egui::{Align, Align2, Frame, Layout, Margin, Rect, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tab {
    Audio,
    Plugins,
    Library,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    Sharing,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    Brontosound,
    Assistant,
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

pub fn show(ui: &mut Ui, app: &mut App, v: &mut View, services: &Services) {
    egui::Panel::left("settings_nav")
        .exact_size(228.0)
        .resizable(false)
        .show_separator_line(false)
        .frame(Frame::new().inner_margin(Margin { right: 16, ..Margin::ZERO }))
        .show(ui, |ui| nav(ui, v));
    egui::ScrollArea::vertical().id_salt("settings").show(ui, |ui| {
        let w = ui.available_width().min(980.0);
        ui.vertical(|ui| {
            ui.set_width(w);
            ui.spacing_mut().item_spacing.y = 16.0;
            match v.tab {
                Tab::Audio => audio_tab(ui, app, v),
                Tab::Plugins => plugins_tab(ui, app, v, services),
                Tab::Library => library_tab(ui, app, services),
                #[cfg(not(target_arch = "wasm32"))]
                Tab::Sharing => {
                    page_title(ui, "Sharing", "Phones and tablets show the Live page and drive it.");
                    crate::share::settings(ui, app, |ui, title, add| section(ui, title, "", |ui| add(ui)));
                }
                #[cfg(not(target_arch = "wasm32"))]
                Tab::Brontosound => {
                    page_title(ui, "Brontosound", "The band's server. Linked, remotes come in through it.");
                    crate::share::account(ui, app, |ui, title, add| section(ui, title, "", |ui| add(ui)));
                }
                #[cfg(target_arch = "wasm32")]
                Tab::Sharing | Tab::Brontosound => {}
                Tab::Assistant => assistant_tab(ui, app),
            }
            ui.add_space(8.0);
        });
    });
}

fn nav(ui: &mut Ui, v: &mut View) {
    let height = ui.available_height();
    widgets::panel().inner_margin(Margin::symmetric(10, 12)).show(ui, |ui| {
        ui.set_min_size(vec2(ui.available_width(), height - 26.0));
        ui.spacing_mut().item_spacing.y = 2.0;
        for (tab, text) in [
            (Tab::Audio, "Audio and MIDI"),
            (Tab::Plugins, "Plug-ins"),
            (Tab::Library, "Library folders"),
            (Tab::Sharing, "Sharing"),
            (Tab::Brontosound, "Brontosound"),
            (Tab::Assistant, "AI assistant"),
        ] {
            if matches!(tab, Tab::Sharing | Tab::Brontosound) && cfg!(target_arch = "wasm32") {
                continue;
            }
            let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::click());
            let on = v.tab == tab;
            let p = ui.painter();
            if on || resp.hovered() {
                p.rect_filled(rect, 9.0, if on { theme::hover() } else { theme::nav_hover() });
            }
            let color = if on || resp.hovered() { theme::text1() } else { theme::text2() };
            let weight = if on { 650.0 } else { 550.0 };
            theme::text(p, pos2(rect.left() + 12.0, rect.center().y), Align2::LEFT_CENTER, text, 14.0, weight, color);
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, on, text));
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                v.tab = tab;
            }
        }
    });
}

fn page_title(ui: &mut Ui, title: &str, sub: &str) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.add_space(6.0);
        ui.label(theme::tw(title, 24.0, 700.0, 92.0));
        ui.label(theme::t(sub, 14.0, 400.0).color(theme::text2()));
    });
}

/// A settings card: a heading, a line under it, then `add`.
fn section<R>(ui: &mut Ui, title: &str, sub: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    widgets::panel()
        .inner_margin(Margin { left: 20, right: 20, top: 18, bottom: 16 })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 12.0;
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                widgets::heading(ui, title);
                if !sub.is_empty() {
                    widgets::label(ui, sub);
                }
            });
            add(ui)
        })
        .inner
}

/// Two cards side by side when there is room: `add` draws the left one (`true`), then the right.
fn pair(ui: &mut Ui, mut add: impl FnMut(&mut Ui, bool)) {
    let w = ui.available_width();
    if w < 816.0 {
        add(ui, true);
        add(ui, false);
        return;
    }
    let half = ((w - 16.0) / 2.0).floor();
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 16.0;
        for left in [true, false] {
            ui.vertical(|ui| {
                ui.set_width(half);
                add(ui, left);
            });
        }
    });
}

fn audio_tab(ui: &mut Ui, app: &mut App, v: &mut View) {
    page_title(ui, "Audio and MIDI", "Changes apply right away.");
    interface(ui, app);
    let mut changed = false;
    pair(ui, |ui, left| changed |= if left { outputs(ui, app) } else { controllers(ui, app, v) });
    pair(ui, |ui, left| changed |= if left { audio_inputs(ui, app) } else { midi_outputs(ui, app) });
    if changed {
        app.settings_changed(false);
    }
}

type Devices = Vec<(String, Vec<String>, Vec<String>)>;

/// A select over `options` plus "Default" (`None`).
fn opt_select(ui: &mut Ui, id: &str, value: &mut Option<String>, options: &[(String, String)], width: f32) -> bool {
    let mut opts = vec![(None, "Default".to_string())];
    opts.extend(options.iter().map(|(v, l)| (Some(v.clone()), l.clone())));
    widgets::choose(ui, id, value, &opts, width)
}

fn interface(ui: &mut Ui, app: &mut App) {
    let id = egui::Id::unique("audio_devices");
    let devices = ui.ctx().data_mut(|d| d.get_temp::<Devices>(id)).unwrap_or_else(|| {
        let found = backline_engine::audio_devices();
        ui.ctx().data_mut(|d| d.insert_temp(id, found.clone()));
        found
    });
    let st = app.engine.status().clone();
    let mut new = app.settings.audio.clone();
    section(ui, "Audio interface", "", |ui| {
        ui.horizontal(|ui| {
            let ok = st.error.is_none();
            widgets::dot(ui, theme::status(ok));
            let text = match &st.error {
                None => format!("Connected, with {} outputs and {} inputs", st.outputs, st.inputs),
                Some(e) => widgets::sentence(e),
            };
            ui.label(theme::t(text, 13.0, 400.0).color(if ok { theme::text2() } else { theme::problem() }));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if widgets::button(ui, Look::Secondary, Some(Icon::Refresh), "Reconnect", 34.0).clicked() {
                    ui.ctx().data_mut(|d| d.remove::<Devices>(id));
                    app.settings_changed(true);
                }
            });
        });
        let host = devices.iter().find(|d| Some(&d.0) == new.host.as_ref()).or_else(|| devices.first());
        let w = ui.available_width();
        let unit = ((w - 28.0) / 3.6).floor();
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 14.0;
            let field = |ui: &mut Ui, label: &str, width: f32, add: &mut dyn FnMut(&mut Ui, f32)| {
                ui.vertical(|ui| {
                    ui.set_width(width);
                    ui.spacing_mut().item_spacing.y = 6.0;
                    widgets::label(ui, label);
                    add(ui, width);
                });
            };
            let outs: Vec<(String, String)> =
                host.map(|h| h.1.iter().map(|o| (o.clone(), o.clone())).collect()).unwrap_or_default();
            field(ui, "Interface", unit * 1.6, &mut |ui, w| _ = opt_select(ui, "audio_out", &mut new.output, &outs, w));
            let rates: Vec<(String, String)> = [44_100u32, 48_000, 88_200, 96_000]
                .iter()
                .map(|r| (r.to_string(), format!("{} kHz", *r as f32 / 1000.0)))
                .collect();
            field(ui, "Sample rate", unit, &mut |ui, w| {
                let mut rate = new.sample_rate.map(|r| r.to_string());
                if opt_select(ui, "rate", &mut rate, &rates, w) {
                    new.sample_rate = rate.and_then(|r| r.parse().ok());
                }
            });
            let sizes: Vec<(String, String)> =
                [64u32, 128, 256, 512, 1024].iter().map(|b| (b.to_string(), format!("{b} samples"))).collect();
            field(ui, "Buffer size", unit, &mut |ui, w| {
                let mut buf = new.buffer.map(|b| b.to_string());
                if opt_select(ui, "buffer", &mut buf, &sizes, w) {
                    new.buffer = buf.and_then(|b| b.parse().ok());
                }
            });
        });
        let rate = new.sample_rate.unwrap_or(st.sample_rate);
        if let (Some(buffer), true) = (new.buffer, rate > 0) {
            latency(ui, buffer as f32 / rate as f32 * 1000.0);
        }
        let open_id = egui::Id::unique("driver_settings");
        let open = ui.data(|d| d.get_temp(open_id)).unwrap_or(false);
        let icon = if open { Icon::Down } else { Icon::Right };
        if widgets::button(ui, Look::Ghost, Some(icon), "Driver settings", 28.0).clicked() {
            ui.data_mut(|d| d.insert_temp(open_id, !open));
        }
        if open {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 14.0;
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    widgets::label(ui, "Audio system");
                    let hosts: Vec<(String, String)> = devices.iter().map(|d| (d.0.clone(), d.0.clone())).collect();
                    opt_select(ui, "host", &mut new.host, &hosts, 220.0);
                });
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    widgets::label(ui, "Input device");
                    let ins: Vec<(String, String)> =
                        host.map(|h| h.2.iter().map(|o| (o.clone(), o.clone())).collect()).unwrap_or_default();
                    opt_select(ui, "audio_in", &mut new.input, &ins, 280.0);
                });
            });
        }
    });
    if new != app.settings.audio {
        app.settings.audio = new;
        app.settings_changed(true);
    }
}

/// How late a note sounds after a key is pressed, on a scale from instant to too late.
fn latency(ui: &mut Ui, ms: f32) {
    widgets::card().corner_radius(10).inner_margin(Margin::symmetric(16, 14)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 18.0;
            ui.vertical(|ui| {
                ui.set_width(150.0);
                ui.spacing_mut().item_spacing.y = 2.0;
                widgets::label(ui, "Delay when you play");
                ui.label(theme::t(format!("{ms:.1} ms"), 20.0, 700.0));
            });
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
            let p = ui.painter();
            let bar = Rect::from_min_size(pos2(rect.left(), rect.top() + 6.0), vec2(rect.width(), 8.0));
            let zones = [
                (0.0, 0.25, theme::pick(0x1F5A3A, 0xBBF7D0), "Feels instant"),
                (0.25, 0.5, theme::pick(0x5A4A1E, 0xFDE68A), "Noticeable"),
                (0.5, 1.0, theme::pick(0x5A2A2C, 0xFECACA), "Too late to play"),
            ];
            for (i, (a, b, color, text)) in zones.iter().enumerate() {
                let r = Rect::from_min_max(
                    pos2(bar.left() + bar.width() * a + 1.0, bar.top()),
                    pos2(bar.left() + bar.width() * b - 1.0, bar.bottom()),
                );
                p.rect_filled(r, 2.0, *color);
                let (pos, anchor) = match i {
                    0 => (pos2(r.left(), bar.bottom() + 8.0), Align2::LEFT_TOP),
                    1 => (pos2(r.center().x, bar.bottom() + 8.0), Align2::CENTER_TOP),
                    _ => (pos2(r.right(), bar.bottom() + 8.0), Align2::RIGHT_TOP),
                };
                theme::text(p, pos, anchor, text, 11.5, 400.0, theme::text3());
            }
            let x = bar.left() + (ms / 40.0).clamp(0.0, 1.0) * bar.width();
            p.rect_filled(Rect::from_center_size(pos2(x, bar.center().y), vec2(4.0, 16.0)), 2.0, theme::text1());
        });
        let advice = if ms < 10.0 {
            "Good for playing live. If notes feel late, lower the buffer size. If you hear clicks, raise it."
        } else if ms < 20.0 {
            "You may feel a delay when you play. Lower the buffer size if that doesn't cause clicks."
        } else {
            "Too late to play live. Lower the buffer size."
        };
        ui.add(egui::Label::new(theme::t(advice, 12.5, 400.0).color(theme::text2())).wrap());
    });
}

/// A numbered button that is on or off (an interface channel).
fn channel(ui: &mut Ui, on: bool, n: usize) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(34.0), Sense::click());
    let (fill, edge, fg) = if on {
        (theme::accent_fill(), theme::accent_edge(), theme::accent_text())
    } else {
        (theme::field(), if resp.hovered() { theme::field_hover() } else { theme::line() }, theme::text3())
    };
    let p = ui.painter();
    p.rect(rect, 8.0, fill, Stroke::new(1.0, edge), StrokeKind::Inside);
    theme::text(p, rect.center(), Align2::CENTER_CENTER, &n.to_string(), 13.0, 650.0, fg);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, n.to_string()));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// Named groups of interface channels (outputs or inputs). True when something changed.
fn buses(ui: &mut Ui, buses: &mut Vec<AudioBus>, count: usize, add: &str) -> bool {
    let used = buses.iter().flat_map(|b| b.channels.iter()).map(|c| usize::from(*c) + 1).max().unwrap_or(0);
    let n = count.max(used).clamp(2, 16);
    let mut changed = false;
    let mut remove = None;
    for (i, b) in buses.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            changed |= widgets::text_field(ui, &mut b.name, 140.0, "Name").changed();
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                ui.set_max_width((ui.available_width() - 40.0).max(80.0));
                for c in 0..n {
                    let ch = c as u16;
                    let on = b.channels.contains(&ch);
                    if channel(ui, on, c + 1) {
                        if on {
                            b.channels.retain(|x| *x != ch);
                        } else {
                            b.channels.push(ch);
                            b.channels.sort_unstable();
                        }
                        changed = true;
                    }
                }
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if widgets::icon_button(ui, Icon::Close, &format!("Remove {}", b.name)).clicked() {
                    remove = Some(i);
                }
            });
        });
    }
    if let Some(i) = remove {
        buses.remove(i);
        changed = true;
    }
    if widgets::ghost(ui, Some(Icon::Plus), add).clicked() {
        let base = if add.contains("output") { "Output" } else { "Input" };
        let name = backline_model::unique_name(base, |n| buses.iter().any(|b| b.name == n));
        buses.push(AudioBus { name, channels: vec![0, 1] });
        changed = true;
    }
    changed
}

fn outputs(ui: &mut Ui, app: &mut App) -> bool {
    let count = app.engine.status().outputs;
    section(ui, "Outputs", "Patches and players send sound to these.", |ui| {
        buses(ui, &mut app.settings.outputs, count, "Add output")
    })
}

fn audio_inputs(ui: &mut Ui, app: &mut App) -> bool {
    let count = app.engine.status().inputs;
    let changed = section(ui, "Audio inputs", "For patches that process a voice or an instrument.", |ui| {
        buses(ui, &mut app.settings.audio_inputs, count, "Add input")
    });
    if changed {
        app.settings_changed(true);
    }
    false
}

fn controllers(ui: &mut Ui, app: &mut App, v: &mut View) -> bool {
    let ports = app.engine.midi_inputs();
    let surfaces = app.project.surface_names();
    let mut changed = false;
    section(ui, "Keyboards and controllers", "Map each one to a surface once. Every patch then works with it.", |ui| {
        let mut remove = None;
        for i in 0..app.settings.controllers.len() {
            let Some(c) = app.settings.controllers.get(i).cloned() else { continue };
            let connected = !c.port.is_empty() && ports.iter().any(|p| p.connected && p.name.contains(&c.port));
            let open = v.mapping == Some(i);
            widgets::card().corner_radius(10).inner_margin(Margin::symmetric(12, 10)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    widgets::dot(ui, theme::status(connected));
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        let name = if c.port.is_empty() { "No port yet".to_string() } else { short_port(&c.port) };
                        ui.label(theme::t(name, 14.0, 600.0));
                        let (sub, color) = if connected {
                            (format!("Mapped to {}", c.surface), theme::text2())
                        } else {
                            (format!("Not connected. Mapped to {}", c.surface), theme::problem_text())
                        };
                        ui.label(theme::t(sub, 12.5, 400.0).color(color));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let text = if open { "Done" } else { "Edit mapping" };
                        if widgets::button(ui, Look::Raised, None, text, 30.0).clicked() {
                            v.mapping = if open { None } else { Some(i) };
                            v.learn = None;
                        }
                    });
                });
                if open {
                    ui.add_space(8.0);
                    let mut c2 = c.clone();
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        widgets::label(ui, "Port");
                        let names: Vec<String> = ports.iter().map(|p| p.name.clone()).collect();
                        widgets::combo(ui, ("ctl_port", i), &mut c2.port, &names, 200.0);
                        widgets::label(ui, "Surface");
                        widgets::combo(ui, ("ctl_surface", i), &mut c2.surface, &surfaces, 150.0);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if widgets::icon_button(ui, Icon::Trash, "Remove this controller").clicked() {
                                remove = Some(i);
                            }
                        });
                    });
                    let learning = v.learn.as_ref().filter(|l| l.0 == i).map(|l| l.1.clone());
                    let hint = match &learning {
                        Some(el) => {
                            format!("Move or press the control for {el} on your device. Click it again to cancel.")
                        }
                        None => "Click a knob, fader or pad here, then move the matching one on your device.".into(),
                    };
                    ui.label(theme::t(hint, 12.5, 400.0).color(if learning.is_some() {
                        theme::accent_text()
                    } else {
                        theme::text3()
                    }));
                    if let Some(s) = app.project.surface(&c2.surface) {
                        let hit = surfaces::draw(
                            ui,
                            &s,
                            |el| {
                                if learning.as_deref() == Some(el) {
                                    return Some(("Listening…".into(), None));
                                }
                                c2.map.get(el).map(|m| {
                                    let what = if m.note { "Note" } else { "CC" };
                                    (format!("{what} {} ch {}", m.number, m.channel), None)
                                })
                            },
                            Draw { cell: Some(44.0), ..Default::default() },
                        );
                        if let Some(el) = hit.clicked {
                            v.learn = if learning.as_deref() == Some(el.as_str()) { None } else { Some((i, el)) };
                        }
                    }
                    if c2 != c
                        && let Some(slot) = app.settings.controllers.get_mut(i)
                    {
                        *slot = c2;
                        changed = true;
                    }
                }
            });
        }
        if let Some(i) = remove {
            app.settings.controllers.remove(i);
            v.mapping = None;
            v.learn = None;
            changed = true;
        }
        let add = widgets::ghost(ui, Some(Icon::Plus), "Add controller");
        egui::Popup::menu(&add).width(260.0).show(|ui| {
            let connected: Vec<&backline_engine::PortInfo> =
                ports.iter().filter(|p| p.connected && !p.name.starts_with("Midi Through")).collect();
            for p in &connected {
                if widgets::item(ui, false, &short_port(&p.name)).clicked() {
                    app.settings.controllers.push(Controller {
                        port: short_port(&p.name),
                        surface: backline_model::GENERIC_SURFACE.into(),
                        ..Default::default()
                    });
                    v.mapping = Some(app.settings.controllers.len() - 1);
                    changed = true;
                }
            }
            if connected.is_empty() {
                widgets::hint(ui, "Plug in a keyboard or controller first.");
            }
        });
        ui.add_space(4.0);
        ui.label(theme::t("Groups songs can play from", 13.0, 600.0).color(theme::text2()));
        changed |= groups(ui, app, &ports);
        let connected: Vec<String> = ports
            .iter()
            .filter(|p| p.connected && !p.name.starts_with("Midi Through"))
            .map(|p| short_port(&p.name))
            .collect();
        let now = if connected.is_empty() {
            "Nothing is plugged in right now.".to_string()
        } else {
            format!("Plugged in now: {}.", crate::list_names(&connected))
        };
        widgets::hint(ui, &now);
    });
    changed
}

/// MIDI input groups: a name and the keyboards in it.
fn groups(ui: &mut Ui, app: &mut App, ports: &[backline_engine::PortInfo]) -> bool {
    let names: Vec<String> = ports.iter().map(|p| p.name.clone()).collect();
    let mut changed = false;
    let mut remove = None;
    for (i, bus) in app.settings.inputs.iter_mut().enumerate() {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            changed |= widgets::text_field(ui, &mut bus.name, 110.0, "Name").changed();
            let mut drop = None;
            for (k, src) in bus.sources.iter_mut().enumerate() {
                let text = match src.channel {
                    Some(c) => format!("{}, channel {c}", short_port(&src.port)),
                    None => short_port(&src.port),
                };
                let chip = widgets::chip(ui, &text, theme::hover(), theme::text1())
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                egui::Popup::menu(&chip).width(200.0).show(|ui| {
                    if widgets::item(ui, src.channel.is_none(), "Any channel").clicked() {
                        src.channel = None;
                        changed = true;
                    }
                    for c in 1..=16u8 {
                        if widgets::item(ui, src.channel == Some(c), &format!("Channel {c}")).clicked() {
                            src.channel = Some(c);
                            changed = true;
                        }
                    }
                    ui.separator();
                    if widgets::danger(ui, Icon::Trash, "Take it out").clicked() {
                        drop = Some(k);
                    }
                });
            }
            if let Some(k) = drop {
                bus.sources.remove(k);
                changed = true;
            }
            let add = widgets::icon_button_sized(ui, Icon::Plus, "Add a keyboard to this group", 26.0, theme::text2());
            egui::Popup::menu(&add).width(240.0).show(|ui| {
                for n in &names {
                    if widgets::item(ui, false, &short_port(n)).clicked() {
                        bus.sources.push(MidiSource { port: short_port(n), channel: None });
                        changed = true;
                    }
                }
                if names.is_empty() {
                    widgets::hint(ui, "Plug in a keyboard first.");
                }
            });
            if widgets::icon_button_sized(ui, Icon::Close, &format!("Remove {}", bus.name), 26.0, theme::text3())
                .clicked()
            {
                remove = Some(i);
            }
        });
    }
    if let Some(i) = remove {
        app.settings.inputs.remove(i);
        changed = true;
    }
    ui.horizontal(|ui| {
        ui.add_sized([110.0, 20.0], egui::Label::new(theme::t("Any keyboard", 14.0, 600.0)));
        widgets::label(ui, "Every connected keyboard. Built in.");
    });
    if widgets::ghost(ui, Some(Icon::Plus), "Add group").clicked() {
        let name = backline_model::unique_name("Keys", |n| app.settings.inputs.iter().any(|b| b.name == n));
        app.settings.inputs.push(MidiBus { name, sources: Vec::new() });
        changed = true;
    }
    changed
}

fn midi_outputs(ui: &mut Ui, app: &mut App) -> bool {
    let ports: Vec<String> = app.engine.midi_outputs().into_iter().map(|p| p.name).collect();
    section(ui, "MIDI outputs", "Send notes to a hardware synth or another app.", |ui| {
        let mut changed = false;
        let mut remove = None;
        for (i, out) in app.settings.midi_outputs.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                changed |= widgets::text_field(ui, &mut out.name, 130.0, "Name").changed();
                let w = (ui.available_width() - 40.0).max(100.0);
                changed |= widgets::combo(ui, ("midi_out", i), &mut out.port, &ports, w);
                if widgets::icon_button(ui, Icon::Close, &format!("Remove {}", out.name)).clicked() {
                    remove = Some(i);
                }
            });
        }
        if let Some(i) = remove {
            app.settings.midi_outputs.remove(i);
            changed = true;
        }
        let mut add = false;
        if app.settings.midi_outputs.is_empty() {
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 60.0), Sense::hover());
            widgets::dashed(ui.painter(), rect, 10.0, theme::dash());
            theme::text(
                ui.painter(),
                pos2(rect.left() + 14.0, rect.center().y),
                Align2::LEFT_CENTER,
                "No MIDI outputs yet.",
                13.0,
                400.0,
                theme::text2(),
            );
            let at =
                Rect::from_min_max(pos2(rect.right() - 170.0, rect.top()), pos2(rect.right() - 14.0, rect.bottom()));
            widgets::region(ui, at, |ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    add = widgets::secondary(ui, Some(Icon::Plus), "Add MIDI output").clicked();
                });
            });
        } else {
            add = widgets::ghost(ui, Some(Icon::Plus), "Add MIDI output").clicked();
        }
        if add {
            let name =
                backline_model::unique_name("MIDI Out", |n| app.settings.midi_outputs.iter().any(|b| b.name == n));
            app.settings.midi_outputs.push(MidiOut { name, port: ports.first().cloned().unwrap_or_default() });
            changed = true;
        }
        changed
    })
}

/// Folders with a remove button each, and a button to add one.
fn folders(ui: &mut Ui, list: &mut Vec<std::path::PathBuf>, services: &Services, title: &str) -> bool {
    let mut changed = false;
    let mut remove = None;
    for (i, f) in list.iter().enumerate() {
        ui.horizontal(|ui| {
            widgets::tile(ui, Icon::Folder, theme::hover(), theme::text2(), 26.0);
            ui.label(theme::t(f.display().to_string(), 13.5, 400.0));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if widgets::icon_button(ui, Icon::Close, "Remove this folder").clicked() {
                    remove = Some(i);
                }
            });
        });
    }
    if list.is_empty() {
        widgets::hint(ui, "None yet.");
    }
    if let Some(i) = remove {
        list.remove(i);
        changed = true;
    }
    if let Some(pick) = &services.pick_folder
        && widgets::ghost(ui, Some(Icon::Plus), "Add folder").clicked()
        && let Some(dir) = pick(title)
    {
        list.push(dir);
        changed = true;
    }
    changed
}

fn plugins_tab(ui: &mut Ui, app: &mut App, v: &mut View, services: &Services) {
    page_title(ui, "Plug-ins", "CLAP, VST3 and Audio Units plug-ins installed on this computer.");
    section(ui, "Installed plug-ins", "", |ui| {
        let n = backline_devices::external().len();
        let text = match n {
            0 => "None found yet. Scan to look for them.".to_string(),
            1 => "1 plug-in found.".to_string(),
            n => format!("{n} plug-ins found."),
        };
        ui.label(theme::t(text, 14.0, 400.0).color(theme::text2()));
        browser::scan(ui, app, v);
    });
    let changed = section(ui, "Plug-in folders", "Extra places to look. The usual folders are always scanned.", |ui| {
        folders(ui, &mut app.settings.plugin_folders, services, "Add a plug-in folder")
    });
    if changed {
        app.settings_changed(false);
    }
}

fn library_tab(ui: &mut Ui, app: &mut App, services: &Services) {
    page_title(ui, "Library folders", "Folders shown in the browser, like other projects or your samples.");
    let changed =
        section(ui, "Folders", "Drag their clips into songs and copy their patches into this project.", |ui| {
            folders(ui, &mut app.settings.library_folders, services, "Add a library folder")
        });
    if changed {
        app.settings_changed(false);
    }
}

fn assistant_tab(ui: &mut Ui, app: &mut App) {
    page_title(ui, "AI assistant", "Let an assistant read and edit the project, see what you see, and drive the app.");
    section(ui, "Connection", "Takes effect the next time the app starts.", |ui| {
        let mut on = app.settings.mcp_port.is_some();
        let mut port = app.settings.mcp_port.unwrap_or(7700);
        let mut changed = false;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            changed |= widgets::switch(ui, &mut on, "Let assistants connect").changed();
            ui.label(theme::t("Let assistants connect on this computer, port", 14.0, 400.0));
            let id = egui::Id::unique("mcp_port");
            let mut buf = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(|| port.to_string());
            let r = widgets::text_field(ui, &mut buf, 90.0, "7700");
            if r.has_focus() {
                ui.data_mut(|d| d.insert_temp(id, buf.clone()));
            } else {
                ui.data_mut(|d| d.remove::<String>(id));
            }
            if r.lost_focus()
                && let Ok(p) = buf.trim().parse::<u16>()
                && p >= 1024
            {
                port = p;
                changed = true;
            }
        });
        if changed {
            app.settings.mcp_port = on.then_some(port);
            app.settings_changed(false);
        }
        let cmd = format!("claude mcp add --transport http {} http://127.0.0.1:{port}/mcp", brand::ID);
        ui.horizontal(|ui| {
            let w = ui.available_width() - 90.0;
            let (rect, _) = ui.allocate_exact_size(vec2(w, 36.0), Sense::hover());
            ui.painter().rect(rect, 8.0, theme::field(), Stroke::new(1.0, theme::line()), StrokeKind::Inside);
            let at = pos2(rect.left() + 12.0, rect.center().y);
            let font = egui::FontId::monospace(12.5);
            ui.painter().with_clip_rect(rect.shrink(4.0)).text(at, Align2::LEFT_CENTER, &cmd, font, theme::text2());
            if widgets::secondary(ui, None, "Copy").clicked() {
                ui.ctx().copy_text(cmd.clone());
            }
        });
        let bin = brand::ID.split('-').next_back().unwrap_or("backline");
        widgets::hint(ui, &format!("Without the app open: {bin} mcp followed by the project folder."));
    });
}
