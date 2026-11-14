//! Setlists: songs in show order. The one marked "used when you go live" plays in stage mode
//! and opens with the project.

use crate::browser::{self, Footer};
use crate::icons::{self, Icon};
use crate::widgets::{self, Look};
use crate::{Drag, Services, View, songs, theme};
use backline_app::{App, Page};
use backline_model::{Setlist, unique_name};
use egui::{Align, Align2, Frame, Layout, Margin, Rect, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};

/// "6 songs, 23 min".
pub(crate) fn summary(songs: usize, secs: f64) -> String {
    let mins = (secs / 60.0).round() as i64;
    match songs {
        0 => "No songs yet".into(),
        1 => format!("1 song, {mins} min"),
        n => format!("{n} songs, {mins} min"),
    }
}

fn length(app: &App, songs: &[String]) -> f64 {
    songs.iter().filter_map(|s| songs::seconds(app, s)).sum()
}

pub fn show(ui: &mut Ui, app: &mut App, v: &mut View, services: &Services) {
    browser::show(ui, app, v, services, Footer::NewSong);
    let names: Vec<String> = app.project.setlists.keys().cloned().collect();
    let editing = v
        .setlist
        .clone()
        .filter(|n| app.project.setlists.contains_key(n))
        .or_else(|| app.ui.setlist.clone().filter(|n| app.project.setlists.contains_key(n)))
        .or_else(|| names.first().cloned());
    v.setlist = editing.clone();
    egui::Panel::left("setlist_list")
        .exact_size(276.0)
        .resizable(false)
        .show_separator_line(false)
        .frame(Frame::new().inner_margin(Margin { right: 16, ..Margin::ZERO }))
        .show(ui, |ui| list(ui, app, v, &names));
    let height = ui.available_height();
    widgets::panel().inner_margin(0).show(ui, |ui| {
        ui.set_min_size(vec2(ui.available_width(), height - 2.0));
        let Some(name) = editing else {
            ui.add_space(80.0);
            ui.vertical_centered(|ui| {
                ui.label(theme::tw("No setlists yet", 22.0, 700.0, 92.0));
                widgets::hint(ui, "A setlist is the songs of a show, in order.");
            });
            return;
        };
        Frame::new()
            .inner_margin(Margin { left: 24, right: 20, top: 18, bottom: 14 })
            .show(ui, |ui| header(ui, app, v, &name));
        egui::ScrollArea::vertical().id_salt("setlist_rows").show(ui, |ui| {
            Frame::new()
                .inner_margin(Margin { left: 20, right: 20, top: 0, bottom: 20 })
                .show(ui, |ui| rows(ui, app, &name));
        });
    });
}

fn list(ui: &mut Ui, app: &mut App, v: &mut View, names: &[String]) {
    let height = ui.available_height();
    widgets::panel().inner_margin(Margin::symmetric(12, 14)).show(ui, |ui| {
        ui.set_min_size(vec2(ui.available_width(), height - 30.0));
        ui.spacing_mut().item_spacing.y = 8.0;
        let mut new = false;
        ui.horizontal(|ui| {
            ui.add_space(4.0);
            ui.label(theme::t("Setlists", 15.0, 650.0));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                new = widgets::button(ui, Look::Secondary, Some(Icon::Plus), "New", 30.0).clicked();
            });
        });
        if new {
            let name = unique_name("New setlist", |n| app.project.setlists.contains_key(n));
            if app.project.setlists.is_empty() {
                app.project.meta.default_setlist = Some(name.clone());
                app.ui.setlist = Some(name.clone());
            }
            app.project.setlists.insert(name.clone(), Setlist::default());
            v.setlist = Some(name.clone());
            app.commit("New setlist");
            widgets::start_rename(ui.ctx(), "setlist", &name);
        }
        for n in names {
            let songs = app.project.setlists.get(n).map(|s| s.songs.clone()).unwrap_or_default();
            let live = app.ui.setlist.as_ref() == Some(n);
            let on = v.setlist.as_ref() == Some(n);
            let (rect, resp) =
                ui.allocate_exact_size(vec2(ui.available_width(), if live { 82.0 } else { 62.0 }), Sense::click());
            let p = ui.painter();
            if on {
                p.rect(rect, 12.0, theme::card(), Stroke::new(1.5, theme::accent()), StrokeKind::Inside);
            } else if resp.hovered() {
                p.rect_filled(rect, 12.0, theme::ghost_hover());
            }
            let x = rect.left() + 14.0;
            let weight = if on { 650.0 } else { 600.0 };
            theme::text_max(
                p,
                pos2(x, rect.top() + 21.0),
                Align2::LEFT_CENTER,
                n,
                15.0,
                weight,
                theme::text1(),
                rect.width() - 28.0,
            );
            let sub = summary(songs.len(), length(app, &songs));
            theme::text(
                p,
                pos2(x, rect.top() + 42.0),
                Align2::LEFT_CENTER,
                &sub,
                12.5,
                400.0,
                if on { theme::text2() } else { theme::text3() },
            );
            if live {
                icons::paint(
                    p,
                    Rect::from_min_size(pos2(x, rect.top() + 55.0), Vec2::splat(13.0)),
                    Icon::Star,
                    theme::accent(),
                );
                theme::text(
                    p,
                    pos2(x + 19.0, rect.top() + 61.5),
                    Align2::LEFT_CENTER,
                    "Used when you go live",
                    12.0,
                    400.0,
                    theme::accent_text(),
                );
            }
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                v.setlist = Some(n.clone());
            }
        }
    });
}

fn header(ui: &mut Ui, app: &mut App, v: &mut View, name: &str) {
    let songs = app.project.setlists.get(name).map(|s| s.songs.clone()).unwrap_or_default();
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.horizontal(|ui| {
                if let Some(new) = widgets::editable_title(ui, "setlist", name, 24.0) {
                    rename(app, v, name, &new);
                }
            });
            widgets::label(ui, &summary(songs.len(), length(app, &songs)));
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let mut delete = false;
            widgets::more(ui, "More setlist actions", |ui| {
                delete = widgets::danger(ui, Icon::Trash, "Delete setlist").clicked()
            });
            if delete {
                app.project.setlists.remove(name);
                if app.project.meta.default_setlist.as_deref() == Some(name) {
                    app.project.meta.default_setlist = app.project.setlists.keys().next().cloned();
                }
                if app.ui.setlist.as_deref() == Some(name) {
                    app.ui.setlist = app.project.meta.default_setlist.clone();
                }
                v.setlist = None;
                app.commit("Delete setlist");
                return;
            }
            let mut live = app.ui.setlist.as_deref() == Some(name);
            if widgets::switch(ui, &mut live, "Use this setlist when going live").changed() && live {
                app.ui.setlist = Some(name.to_string());
                app.project.meta.default_setlist = Some(name.to_string());
                app.commit("Pick setlist");
                app.step_song(0);
            }
            ui.label(theme::t("Use when going live", 13.5, 400.0).color(theme::text2()));
        });
    });
}

fn rename(app: &mut App, v: &mut View, old: &str, new: &str) {
    if app.project.setlists.contains_key(new) {
        app.message = Some(format!("There is already a setlist called {new}"));
        return;
    }
    let Some(list) = app.project.setlists.remove(old) else { return };
    app.project.setlists.insert(new.to_string(), list);
    for slot in [&mut app.project.meta.default_setlist, &mut app.ui.setlist, &mut v.setlist] {
        if slot.as_deref() == Some(old) {
            *slot = Some(new.to_string());
        }
    }
    app.commit("Rename setlist");
}

/// Column lefts: handle, number, song, starts with, tempo, length, remove.
fn columns(rect: Rect) -> [f32; 7] {
    let x = rect.left() + 10.0;
    let remove = rect.right() - 10.0 - 30.0;
    let len = remove - 10.0 - 48.0;
    let tempo = len - 10.0 - 70.0;
    let starts = tempo - 10.0 - 132.0;
    [x, x + 30.0, x + 64.0, starts, tempo, len, remove]
}

fn rows(ui: &mut Ui, app: &mut App, name: &str) {
    let songs = app.project.setlists.get(name).map(|s| s.songs.clone()).unwrap_or_default();
    ui.spacing_mut().item_spacing.y = 6.0;
    let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
    let c = columns(head);
    for (x, text) in [(c[2], "Song"), (c[3], "Starts with"), (c[4], "Tempo"), (c[5], "Length")] {
        theme::text(ui.painter(), pos2(x, head.center().y), Align2::LEFT_CENTER, text, 12.0, 400.0, theme::text3());
    }
    let payload = egui::DragAndDrop::payload::<Drag>(ui.ctx()).filter(|d| matches!(**d, Drag::Row(_) | Drag::Song(_)));
    let pointer = ui.ctx().pointer_hover_pos();
    let released = ui.input(|i| i.pointer.any_released());
    let top = ui.cursor().top();
    let mut cue = None;
    let mut remove = None;
    let mut rects = Vec::new();
    for (i, s) in songs.iter().enumerate() {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::hover());
        rects.push(rect);
        let c = columns(rect);
        let p = ui.painter().clone();
        p.rect_filled(rect, 10.0, theme::card());
        let y = rect.center().y;
        let grip = Rect::from_min_max(pos2(c[0], rect.top()), pos2(c[0] + 28.0, rect.bottom()));
        widgets::region(ui, grip, |ui| {
            ui.dnd_drag_source(egui::Id::unique(("setlist_row", name, i)), Drag::Row(i), |ui| {
                let (r, _) = ui.allocate_exact_size(grip.size(), Sense::hover());
                icons::paint(
                    ui.painter(),
                    Rect::from_center_size(r.center(), Vec2::splat(16.0)),
                    Icon::Grip,
                    theme::faint(),
                );
            })
            .response
            .on_hover_cursor(egui::CursorIcon::Grab)
            .on_hover_text("Drag to reorder");
        });
        theme::text(&p, pos2(c[1] + 14.0, y), Align2::CENTER_CENTER, &(i + 1).to_string(), 14.0, 400.0, theme::text3());
        let song = app.project.songs.get(s);
        let title_w = c[3] - c[2] - 12.0;
        let problem = crate::song_problem(app, s);
        let t = theme::text_max(
            &p,
            pos2(c[2], y),
            Align2::LEFT_CENTER,
            s,
            15.0,
            600.0,
            theme::text1(),
            title_w - if problem.is_some() { 110.0 } else { 0.0 },
        );
        let title = ui.interact(t, egui::Id::unique(("setlist_title", name, i)), Sense::click());
        if title.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Open this song").clicked() {
            cue = Some(s.clone());
        }
        if let Some(problem) = problem {
            let x = t.right() + 10.0;
            icons::paint(&p, Rect::from_min_size(pos2(x, y - 7.0), Vec2::splat(14.0)), Icon::Alert, theme::problem());
            theme::text(&p, pos2(x + 19.0, y), Align2::LEFT_CENTER, problem, 12.5, 400.0, theme::problem());
        }
        if let Some(first) = song.and_then(songs::first_patch) {
            let sig = theme::instrument();
            let g = theme::galley(&p, &first, 12.5, 600.0, 132.0 - 34.0);
            let chip = Rect::from_min_size(pos2(c[3], y - 13.0), vec2(g.size().x + 34.0, 26.0));
            p.rect_filled(chip, 6.0, sig.tile);
            icons::paint(
                &p,
                Rect::from_min_size(pos2(chip.left() + 9.0, y - 6.0), Vec2::splat(12.0)),
                Icon::Keyboard,
                sig.color,
            );
            p.galley(pos2(chip.left() + 27.0, y - g.size().y / 2.0), g, sig.text);
        }
        if let Some(t) = song.and_then(|s| s.tempo_map(None).ok()) {
            theme::text(
                &p,
                pos2(c[4], y),
                Align2::LEFT_CENTER,
                &format!("{:.0} bpm", t.bpm_at(0.0)),
                13.5,
                400.0,
                theme::text2(),
            );
        }
        let len = songs::seconds(app, s).map(widgets::clock).unwrap_or_default();
        theme::text(&p, pos2(c[5], y), Align2::LEFT_CENTER, &len, 13.5, 400.0, theme::text2());
        let x = Rect::from_min_size(pos2(c[6], y - 15.0), Vec2::splat(30.0));
        widgets::region(ui, x, |ui| {
            if widgets::icon_button_sized(
                ui,
                Icon::Close,
                &format!("Take {s} out of the setlist"),
                30.0,
                theme::text3(),
            )
            .clicked()
            {
                remove = Some(i);
            }
        });
    }
    // Where a dragged song would land: before the first row whose middle is below the pointer.
    let mut moved = None;
    if let (Some(d), Some(pos)) = (&payload, pointer) {
        let bottom = rects.last().map_or(top, |r| r.bottom()) + 70.0;
        let area = Rect::from_min_max(pos2(ui.min_rect().left(), top - 10.0), pos2(ui.min_rect().right(), bottom));
        if area.contains(pos) {
            let at = rects.iter().position(|r| pos.y < r.center().y).unwrap_or(rects.len());
            let y = rects.get(at).map_or_else(|| rects.last().map_or(top, |r| r.bottom() + 3.0), |r| r.top() - 3.0);
            let p = ui.painter();
            p.rect_filled(
                Rect::from_min_max(pos2(area.left(), y - 1.0), pos2(area.right(), y + 1.0)),
                1.0,
                theme::accent(),
            );
            p.circle(pos2(area.left(), y), 5.0, theme::panel(), Stroke::new(2.0, theme::accent()));
            if released {
                moved = Some(((**d).clone(), at));
            }
        }
    }
    ui.add_space(4.0);
    let zone = widgets::drop_zone(ui, vec2(ui.available_width(), 52.0), "Drag songs here from the right");
    if moved.is_none()
        && let Some(d) = zone.dnd_release_payload::<Drag>()
    {
        moved = Some(((*d).clone(), songs.len()));
    }
    let dropped = moved.is_some();
    let Some(list) = app.project.setlists.get_mut(name) else { return };
    let mut changed = false;
    if let Some(i) = remove
        && i < list.songs.len()
    {
        list.songs.remove(i);
        changed = true;
    }
    match moved {
        Some((Drag::Row(from), to)) if from < list.songs.len() => {
            let s = list.songs.remove(from);
            let to = if to > from { to - 1 } else { to };
            list.songs.insert(to.min(list.songs.len()), s);
            changed = true;
        }
        Some((Drag::Song(s), to)) => {
            list.songs.insert(to.min(list.songs.len()), s);
            changed = true;
        }
        _ => {}
    }
    if dropped {
        egui::DragAndDrop::clear_payload(ui.ctx());
    }
    if changed {
        app.commit("Edit setlist");
    }
    if let Some(s) = cue {
        app.cue(Some(&s), None);
        app.set_page(Page::Songs);
    }
}
