//! Setlists: ordered songs for a show. The default one opens with the project.

use crate::{View, name_entry, theme, widgets};
use backline_app::App;
use backline_model::Setlist;
use egui::{RichText, Ui};

pub fn show(ui: &mut Ui, app: &mut App, v: &mut View) {
    egui::Panel::left("setlist_list").exact_size(240.0).show(ui, |ui| {
        widgets::heading(ui, "Setlists");
        let names: Vec<String> = app.project.setlists.keys().cloned().collect();
        for n in names {
            ui.horizontal(|ui| {
                let star = if app.project.meta.default_setlist.as_ref() == Some(&n) { "★" } else { "☆" };
                if ui.small_button(star).on_hover_text("Default setlist").clicked() {
                    app.project.meta.default_setlist = Some(n.clone());
                    app.commit("Default setlist");
                }
                if ui.selectable_label(app.ui.setlist.as_ref() == Some(&n), &n).clicked() {
                    app.ui.setlist = Some(n.clone());
                }
            });
        }
        if let Some(name) = name_entry(ui, &mut v.new_name, "➕ New", |n| app.project.setlists.contains_key(n)) {
            if app.project.setlists.is_empty() {
                app.project.meta.default_setlist = Some(name.clone());
            }
            app.project.setlists.insert(name.clone(), Setlist::default());
            app.ui.setlist = Some(name);
            app.commit("New setlist");
        }
    });
    let Some(name) = app.ui.setlist.clone().filter(|n| app.project.setlists.contains_key(n)) else {
        widgets::hint(ui, "Create a setlist: the songs of a show, in order.");
        return;
    };
    let songs: Vec<String> = app.project.songs.keys().cloned().collect();
    let mut changed = false;
    let mut cue = None;
    widgets::heading(ui, &name);
    if let Some(list) = app.project.setlists.get_mut(&name) {
        let n = list.songs.len();
        let mut op = None;
        for (i, s) in list.songs.iter().enumerate() {
            widgets::card().show(ui, |ui| {
                ui.set_width(ui.available_width().min(520.0));
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("{:>2}", i + 1)).monospace().color(theme::MUTED));
                    let exists = songs.contains(s);
                    if ui
                        .add(
                            egui::Button::new(RichText::new(s).size(15.0).color(if exists {
                                theme::TEXT
                            } else {
                                theme::BAD
                            }))
                            .frame(false),
                        )
                        .clicked()
                    {
                        cue = Some(s.clone());
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("✖").clicked() {
                            op = Some((i, 0));
                        }
                        if i + 1 < n && ui.small_button("⏷").clicked() {
                            op = Some((i, 1));
                        }
                        if i > 0 && ui.small_button("⏶").clicked() {
                            op = Some((i, -1));
                        }
                    });
                });
            });
        }
        match op {
            Some((i, 0)) => _ = list.songs.remove(i),
            Some((i, d)) => list.songs.swap(i, (i as i64 + d) as usize),
            None => {}
        }
        changed |= op.is_some();
        ui.menu_button("➕ Add song", |ui| {
            for s in &songs {
                if ui.button(s).clicked() {
                    list.songs.push(s.clone());
                    changed = true;
                }
            }
        });
    }
    ui.add_space(12.0);
    if ui.button("Delete setlist").clicked() {
        app.project.setlists.remove(&name);
        if app.project.meta.default_setlist.as_ref() == Some(&name) {
            app.project.meta.default_setlist = app.project.setlists.keys().next().cloned();
        }
        app.ui.setlist = app.project.meta.default_setlist.clone();
        changed = true;
    }
    if changed {
        app.commit("Edit setlist");
    }
    if let Some(s) = cue {
        app.cue(Some(&s), None);
        app.set_page(backline_app::Page::Songs);
    }
}
