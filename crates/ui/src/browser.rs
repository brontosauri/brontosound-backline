//! The resource browser (right panel): devices, plugins, presets, scenes, clips and library
//! folders. Everything is dragged onto chains and timelines.

use crate::{Drag, View, theme, widgets};
use backline_app::App;
use backline_devices::{Entry, Kind};
use egui::{RichText, Ui};
use std::path::Path;

pub fn show(ui: &mut Ui, app: &mut App, v: &mut View, songs: bool) {
    egui::Panel::right("browser").default_size(230.0).resizable(true).show(ui, |ui| {
        ui.add_space(6.0);
        ui.add(egui::TextEdit::singleline(&mut v.search).hint_text("🔍 Search").desired_width(f32::INFINITY));
        let q = v.search.to_lowercase();
        let hit = |s: &str| q.is_empty() || s.to_lowercase().contains(&q);
        egui::ScrollArea::vertical().show(ui, |ui| {
            let builtins = backline_devices::builtins();
            ui.collapsing(RichText::new("Library").strong(), |ui| {
                for (kind, title) in [
                    (Kind::Instrument, "Instruments"),
                    (Kind::MidiEffect, "MIDI effects"),
                    (Kind::AudioEffect, "Audio effects"),
                ] {
                    ui.collapsing(title, |ui| devices(ui, builtins.iter().filter(|e| e.kind == kind && hit(&e.name))));
                }
            });
            ui.collapsing(RichText::new(app.project.name()).strong().color(theme::ACCENT), |ui| {
                ui.collapsing("Presets", |ui| {
                    for name in app.project.presets.keys().filter(|n| hit(n)) {
                        item(ui, &format!("▣ {name}"), Drag::Preset(name.clone()), theme::ACCENT);
                    }
                });
                if songs {
                    ui.collapsing("Scenes", |ui| {
                        if let Some(song) = app.ui.song.as_ref().and_then(|s| app.project.songs.get(s)) {
                            for name in song.scenes.keys().filter(|n| hit(n)) {
                                item(ui, &format!("🔳 {name}"), Drag::Scene(name.clone()), theme::INSTRUMENT);
                            }
                        }
                    });
                }
                ui.collapsing("Clips", |ui| {
                    for c in app.clips.iter().filter(|c| hit(c)) {
                        let icon = if backline_app::is_midi(c) { "🎼" } else { "🔊" };
                        item(ui, &format!("{icon} {c}"), Drag::Clip(c.clone()), theme::TEXT);
                    }
                    if app.clips.is_empty() {
                        widgets::hint(ui, "Put WAV or MIDI files in the project folder.");
                    }
                });
            });
            #[cfg(not(target_arch = "wasm32"))]
            ui.collapsing(RichText::new("Plug-ins").strong(), |ui| {
                let external = backline_devices::external();
                let scanning = v.scanning.is_some();
                if ui
                    .add_enabled(!scanning, egui::Button::new(if scanning { "Scanning…" } else { "Scan for plug-ins" }))
                    .clicked()
                {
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
                let mut vendors: Vec<&str> = external.iter().map(|e| e.vendor.as_str()).collect();
                vendors.sort_unstable();
                vendors.dedup();
                for vendor in vendors {
                    ui.collapsing(if vendor.is_empty() { "Unknown" } else { vendor }, |ui| {
                        devices(ui, external.iter().filter(|e| e.vendor == vendor && hit(&e.name)));
                    });
                }
                if external.is_empty() && !scanning {
                    widgets::hint(ui, "No plug-ins scanned yet (CLAP, VST3, AU).");
                }
            });
            for dir in app.settings.library_folders.clone() {
                let name =
                    dir.file_name().map_or_else(|| dir.display().to_string(), |n| n.to_string_lossy().into_owned());
                ui.collapsing(RichText::new(format!("📁 {name}")).strong(), |ui| folder(ui, &dir, 0, &hit));
            }
            widgets::hint(ui, "Add folders in Settings › Library.");
        });
    });
}

fn devices<'a>(ui: &mut Ui, entries: impl Iterator<Item = &'a Entry>) {
    for e in entries {
        let label = if e.format == "Built-in" { e.name.clone() } else { format!("{} ({})", e.name, e.format) };
        item(ui, &label, Drag::Device(e.id.clone()), theme::kind(Some(e.kind)));
    }
}

fn item(ui: &mut Ui, label: &str, drag: Drag, color: egui::Color32) {
    let id = egui::Id::unique(("browser", label));
    ui.dnd_drag_source(id, drag, |ui| {
        ui.label(RichText::new(label).color(color));
    });
}

/// Files of a library folder: clips drag into songs; other projects' presets import on click.
fn folder(ui: &mut Ui, dir: &Path, depth: usize, hit: &dyn Fn(&str) -> bool) {
    let mut entries: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if name.starts_with('.') {
            continue;
        }
        if p.is_dir() && depth < 4 {
            ui.collapsing(format!("📁 {name}"), |ui| folder(ui, &p, depth + 1, hit));
        } else if backline_app::is_clip(&name) && hit(&name) {
            item(ui, &name, Drag::Clip(p.to_string_lossy().into_owned()), theme::TEXT);
        } else if name.ends_with(".json")
            && p.parent().and_then(|d| d.file_name()).is_some_and(|d| d == "presets")
            && hit(&name)
        {
            let preset = name.trim_end_matches(".json").to_string();
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("▣ {preset}")).color(theme::ACCENT));
                if ui.small_button("Import").on_hover_text("Copy into this project").clicked() {
                    ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique("import_preset"), p.clone()));
                }
            });
        }
    }
}

/// Copies a preset file picked in a library folder into the project (call once per frame).
pub fn import_pending(ui: &mut Ui, app: &mut App) {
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
