//! Soundcheck: keyboards ➡ Backline ➡ audio interface ➡ outputs, what to fix before the show,
//! and the setlist that plays when you go live.

use crate::icons::{self, Icon};
use crate::widgets::{self, Look};
use crate::{songs, theme};
use backline_app::{App, Check, Health, Page};
use egui::{
    Align, Align2, Layout, Margin, Painter, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui, Vec2, pos2, vec2,
};

pub fn show(ui: &mut Ui, app: &mut App) {
    let health = app.health().clone();
    egui::ScrollArea::vertical().id_salt("soundcheck").show(ui, |ui| {
        let full = ui.available_width();
        let width = full.min(1120.0);
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            ui.add_space(((full - width) / 2.0).max(0.0));
            ui.vertical(|ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing.y = 20.0;
                header(ui, app, &health);
                signal_path(ui, app, &health);
                let id = ui.make_persistent_id("soundcheck_cards");
                let height: f32 = ui.data(|d| d.get_temp(id)).unwrap_or(0.0);
                let mut tallest = 0.0f32;
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 16.0;
                    let left = ((width - 16.0) * 2.0 / 3.0).floor();
                    ui.vertical(|ui| {
                        ui.set_width(left);
                        tallest = tallest.max(fixes(ui, app, &health, height));
                    });
                    ui.vertical(|ui| {
                        ui.set_width(width - 16.0 - left);
                        tallest = tallest.max(show_card(ui, app, &health, height));
                    });
                });
                ui.data_mut(|d| d.insert_temp(id, tallest));
            });
        });
        ui.add_space(12.0);
    });
}

fn header(ui: &mut Ui, app: &mut App, health: &Health) {
    let open = health.problems().count();
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            let title = match open {
                0 => "Ready for the show".to_string(),
                1 => "1 thing to fix before the show".to_string(),
                n => format!("{n} things to fix before the show"),
            };
            ui.label(theme::tw(title, 30.0, 750.0, 88.0));
            let sub = if open == 0 {
                "Everything is connected and working."
            } else if health.checks.iter().any(|c| c.ok) {
                "Everything else is connected and working."
            } else {
                "Nothing is working yet."
            };
            ui.label(theme::t(sub, 15.0, 400.0).color(theme::text2()));
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if widgets::button(ui, Look::Secondary, Some(Icon::Refresh), "Check again", 36.0).clicked() {
                app.engine.refresh_ports();
                app.sync();
            }
        });
    });
}

/// "Outputs 1 and 2".
pub(crate) fn channels(app: &App, bus: &str) -> String {
    let Some(b) = app.settings.output(bus) else { return "Not set up".into() };
    let names: Vec<String> = b.channels.iter().map(|c| (c + 1).to_string()).collect();
    match names.as_slice() {
        [] => "No channels".into(),
        [one] => format!("Output {one}"),
        _ => format!("Outputs {}", crate::list_names(&names)),
    }
}

fn signal_path(ui: &mut Ui, app: &mut App, health: &Health) {
    let st = app.engine.status().clone();
    let audio_ok = st.error.is_none();
    let mut inputs: Vec<(String, bool)> = health
        .inputs
        .iter()
        .map(|(bus, ok)| {
            let name = if bus == backline_model::ALL_INPUTS { "Any keyboard".to_string() } else { bus.clone() };
            (name, *ok)
        })
        .collect();
    if inputs.is_empty() {
        inputs = app
            .engine
            .midi_inputs()
            .into_iter()
            .filter(|p| p.connected && !p.name.starts_with("Midi Through"))
            .map(|p| (p.name, true))
            .collect();
    }
    let outputs: Vec<(String, bool)> = if health.outputs.is_empty() {
        app.settings.outputs.iter().map(|b| (b.name.clone(), audio_ok)).collect()
    } else {
        health.outputs.clone()
    };
    let rows = inputs.len().max(outputs.len()).max(1) as f32;
    let column = rows * 72.0 + (rows - 1.0) * 16.0;
    let body = column.max(160.0);
    widgets::panel().inner_margin(Margin { left: 28, right: 28, top: 22, bottom: 26 }).show(ui, |ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0 + 14.0 + body), Sense::hover());
        let p = ui.painter();
        let fr = ((rect.width() - 64.0 * 3.0 - 96.0) / 3.0).max(60.0);
        let x_in = rect.left();
        let x_core = x_in + fr + 64.0;
        let x_if = x_core + 96.0 + 64.0;
        let x_out = x_if + fr + 64.0;
        for (x, w, label) in
            [(x_in, fr, "Keyboards"), (x_core, 96.0, "Backline"), (x_if, fr, "Audio interface"), (x_out, fr, "Outputs")]
        {
            let (pos, anchor) = if w < 100.0 {
                (pos2(x + w / 2.0, rect.top()), Align2::CENTER_TOP)
            } else {
                (pos2(x, rect.top()), Align2::LEFT_TOP)
            };
            theme::text(p, pos, anchor, label, 13.0, 400.0, theme::text3());
        }
        let top = rect.top() + 32.0;
        let cy = top + body / 2.0;
        let stack = |n: usize, i: usize| {
            let h = n as f32 * 72.0 + (n.max(1) - 1) as f32 * 16.0;
            top + (body - h) / 2.0 + i as f32 * 88.0
        };
        // Keyboards.
        if inputs.is_empty() {
            let r = Rect::from_min_size(pos2(x_in, cy - 36.0), vec2(fr, 72.0));
            device(p, r, Icon::Keyboard, "No keyboard needed", "Nothing plays live", None);
        }
        for (i, (name, ok)) in inputs.iter().enumerate() {
            let r = Rect::from_min_size(pos2(x_in, stack(inputs.len(), i)), vec2(fr, 72.0));
            let status = if *ok { "Connected" } else { "Not connected" };
            device(p, r, Icon::Keyboard, name, status, Some(*ok));
            curve(p, r.right_center(), pos2(x_core, cy), *ok);
        }
        // Backline.
        let core = pos2(x_core + 48.0, cy);
        p.circle(core, 47.0, theme::card(), Stroke::new(2.0, theme::accent()));
        icons::paint(p, Rect::from_center_size(core, Vec2::splat(44.0)), Icon::Pulse, theme::accent());
        let (ok, total) = health.plugins;
        let plugins = format!("{ok} of {total} plug-ins");
        let color = if ok == total { theme::text2() } else { theme::problem() };
        theme::text(p, pos2(core.x, cy + 56.0), Align2::CENTER_TOP, &plugins, 12.5, 400.0, color);
        // Interface.
        let line = Stroke::new(2.0, theme::status(audio_ok));
        p.line_segment([pos2(x_core + 96.0, cy), pos2(x_if, cy)], line);
        let r = Rect::from_min_size(pos2(x_if, cy - 36.0), vec2(fr, 72.0));
        let name = if st.device.is_empty() { "No audio interface".to_string() } else { st.device.clone() };
        let status =
            if audio_ok { format!("Running at {} kHz", st.sample_rate as f32 / 1000.0) } else { "Not running".into() };
        device(p, r, Icon::Interface, &name, &status, Some(audio_ok));
        // Outputs.
        for (i, (bus, ok)) in outputs.iter().enumerate() {
            let r = Rect::from_min_size(pos2(x_out, stack(outputs.len(), i)), vec2(fr, 72.0));
            let lower = bus.to_lowercase();
            let icon = if ["ear", "phone", "monitor"].iter().any(|w| lower.contains(w)) {
                Icon::Headphones
            } else {
                Icon::Speaker
            };
            device(p, r, icon, bus, &channels(app, bus), (!ok).then_some(false));
            curve(p, pos2(x_if + fr, cy), r.left_center(), *ok);
        }
    });
}

/// A card in the signal path; `ok` `None` shows no light.
fn device(p: &Painter, r: Rect, icon: Icon, name: &str, status: &str, ok: Option<bool>) {
    let bad = ok == Some(false);
    let edge = if bad { theme::problem_edge() } else { theme::card() };
    p.rect(r, 12.0, theme::card(), Stroke::new(1.0, edge), StrokeKind::Inside);
    let tile = Rect::from_min_size(pos2(r.left() + 14.0, r.center().y - 20.0), Vec2::splat(40.0));
    let (bg, fg) = if bad { (theme::problem_fill(), theme::problem_text()) } else { (theme::hover(), theme::text1()) };
    widgets::paint_tile(p, tile, icon, bg, fg);
    let x = tile.right() + 12.0;
    let max = r.right() - x - 10.0;
    theme::text_max(p, pos2(x, r.center().y - 2.0), Align2::LEFT_BOTTOM, name, 14.0, 600.0, theme::text1(), max);
    let mut sx = x;
    if let Some(ok) = ok {
        p.circle_filled(pos2(x + 3.5, r.center().y + 10.0), 3.5, theme::status(ok));
        sx += 13.0;
    }
    let color = if bad { theme::problem() } else { theme::text2() };
    theme::text_max(p, pos2(sx, r.center().y + 10.0), Align2::LEFT_CENTER, status, 12.5, 400.0, color, max - 13.0);
}

/// A cable that bends from `a` to `b`: solid green when it works, dashed red when not.
fn curve(p: &Painter, a: Pos2, b: Pos2, ok: bool) {
    let dx = b.x - a.x;
    let (c1, c2) = (a + vec2(dx * 0.53, 0.0), b - vec2(dx * 0.47, 0.0));
    let pts: Vec<Pos2> = (0..=24)
        .map(|i| {
            let t = i as f32 / 24.0;
            let u = 1.0 - t;
            let v = a.to_vec2() * (u * u * u)
                + c1.to_vec2() * (3.0 * u * u * t)
                + c2.to_vec2() * (3.0 * u * t * t)
                + b.to_vec2() * (t * t * t);
            v.to_pos2()
        })
        .collect();
    if ok {
        p.add(Shape::line(pts, Stroke::new(2.0, theme::ready())));
    } else {
        p.extend(Shape::dashed_line(&pts, Stroke::new(2.0, theme::problem()), 4.0, 5.0));
    }
}

/// Inner height of a card whose outer height is `height` (margins and border).
const CARD_Y: f32 = 44.0;

/// Adds space so the content from `top` reaches `target`; returns the space added. Cards
/// report their height without it, so they line up without growing each frame.
fn fill_to(ui: &mut Ui, top: f32, target: f32) -> f32 {
    let gap = target - (ui.min_rect().bottom() - top);
    if gap > 0.0 {
        ui.add_space(gap);
        gap
    } else {
        0.0
    }
}

fn fixes(ui: &mut Ui, app: &mut App, health: &Health, height: f32) -> f32 {
    let problems: Vec<&Check> = health.problems().collect();
    let passed: Vec<&Check> = health.checks.iter().filter(|c| c.ok).collect();
    let mut added = 0.0;
    let r = widgets::panel().inner_margin(Margin { left: 22, right: 22, top: 20, bottom: 22 }).show(ui, |ui| {
        let top = ui.min_rect().top();
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 12.0;
        ui.horizontal(|ui| {
            widgets::heading(ui, "Fix before the show");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                widgets::label(ui, &format!("{} open", problems.len()));
            });
        });
        let mut go = None;
        for c in &problems {
            go = go.or(problem(ui, c));
        }
        if problems.is_empty() {
            widgets::card().inner_margin(Margin::symmetric(16, 14)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    widgets::tile(ui, Icon::Check, theme::ready_fill(), theme::ready(), 36.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 3.0;
                        ui.label(theme::t("Nothing to fix", 14.5, 600.0));
                        widgets::hint(ui, "Everything the setlist needs is connected and loads.");
                    });
                });
            });
        }
        for c in health.warnings() {
            go = go.or(problem(ui, c));
        }
        if let Some((page, song)) = go {
            app.set_page(page);
            if let Some(s) = song {
                app.open_song(&s);
            }
        }
        if !passed.is_empty() {
            let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
            ui.painter().rect_filled(line, 0.0, theme::edge());
            ui.horizontal(|ui| {
                ui.label(theme::t("Ready", 14.0, 600.0).color(theme::text2()));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let n = passed.len();
                    widgets::label(ui, &if n == 1 { "1 check passed".into() } else { format!("{n} checks passed") });
                });
            });
            ui.columns(2, |cols| {
                for (i, c) in passed.iter().enumerate() {
                    if let Some(col) = cols.get_mut(i % 2) {
                        col.horizontal(|ui| {
                            let (r, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
                            icons::paint(ui.painter(), r, Icon::Check, theme::ready());
                            ui.add(egui::Label::new(theme::t(&c.what, 13.5, 400.0)).wrap());
                        });
                    }
                }
            });
        }
        added = fill_to(ui, top, height - CARD_Y);
    });
    r.response.rect.height() - added
}

/// One problem with its fix; returns the page to open when its button is pressed.
fn problem(ui: &mut Ui, c: &Check) -> Option<(Page, Option<String>)> {
    let mut go = None;
    widgets::card().inner_margin(Margin::symmetric(16, 14)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let (fill, color) = if c.warn {
                (theme::accent_fill(), theme::accent_text())
            } else {
                (theme::problem_fill(), theme::problem_text())
            };
            widgets::tile(ui, Icon::Alert, fill, color, 36.0);
            ui.add_space(4.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let Some(page) = c.page {
                    let label = match page {
                        _ if c.song.is_some() => "Show",
                        Page::Settings => "Open settings",
                        Page::Songs => "Open songs",
                        Page::Instruments => "Open patches",
                        Page::Setlists => "Open setlists",
                        _ => "Open",
                    };
                    if widgets::button(ui, Look::Raised, None, label, 34.0).clicked() {
                        go = Some((page, c.song.clone()));
                    }
                }
                ui.with_layout(Layout::top_down(Align::Min), |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.add(egui::Label::new(theme::t(&c.what, 14.5, 600.0)).wrap());
                    ui.add(egui::Label::new(theme::t(&c.fix, 13.0, 400.0).color(theme::text2())).wrap());
                });
            });
        });
    });
    go
}

fn show_card(ui: &mut Ui, app: &mut App, health: &Health, height: f32) -> f32 {
    let songs = app.setlist_songs();
    let total: f64 = songs.iter().filter_map(|s| songs::seconds(app, s)).sum();
    let open = health.problems().count();
    let note = match open {
        0 => "Everything is ready.".to_string(),
        1 => "1 problem is still open. You can go live anyway.".to_string(),
        n => format!("{n} problems are still open. You can go live anyway."),
    };
    let mut added = 0.0;
    let r = widgets::panel().inner_margin(Margin { left: 22, right: 22, top: 20, bottom: 22 }).show(ui, |ui| {
        let top = ui.min_rect().top();
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 12.0;
        ui.horizontal(|ui| {
            widgets::heading(ui, "Tonight's show");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                widgets::label(ui, &crate::setlists::summary(songs.len(), total));
            });
        });
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            widgets::label(ui, "Setlist");
            let names: Vec<String> = app.project.setlists.keys().cloned().collect();
            let current = app.ui.setlist.clone().unwrap_or_else(|| "None".into());
            let mut pick = None;
            widgets::select(ui, "show_setlist", &current, ui.available_width(), |ui| {
                for n in &names {
                    if widgets::item(ui, app.ui.setlist.as_ref() == Some(n), n).clicked() {
                        pick = Some(n.clone());
                    }
                }
            });
            if let Some(n) = pick {
                app.ui.setlist = Some(n.clone());
                app.project.meta.default_setlist = Some(n);
                app.commit("Pick setlist");
                app.step_song(0);
            }
        });
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for (i, s) in songs.iter().enumerate() {
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
                let p = ui.painter();
                let y = r.center().y;
                theme::text(
                    p,
                    pos2(r.left(), y),
                    Align2::LEFT_CENTER,
                    &(i + 1).to_string(),
                    13.0,
                    400.0,
                    theme::text3(),
                );
                let name = theme::text_max(
                    p,
                    pos2(r.left() + 28.0, y),
                    Align2::LEFT_CENTER,
                    s,
                    14.0,
                    400.0,
                    theme::text1(),
                    r.width() - 90.0,
                );
                if crate::song_problem(app, s).is_some() {
                    let warn = Rect::from_center_size(pos2(name.right() + 14.0, y), Vec2::splat(15.0));
                    icons::paint(p, warn, Icon::Alert, theme::problem());
                }
                let len = songs::seconds(app, s).map(widgets::clock).unwrap_or_default();
                theme::text(p, pos2(r.right(), y), Align2::RIGHT_CENTER, &len, 13.0, 400.0, theme::text3());
            }
            if songs.is_empty() {
                widgets::hint(ui, "This setlist has no songs yet. Add them on the Setlists page.");
            }
        });
        // The button sits at the bottom: space above it lines the card up with its neighbor.
        let note_h = theme::galley(ui.painter(), &note, 12.5, 400.0, f32::INFINITY).size().y;
        added = fill_to(ui, top, height - CARD_Y - (60.0 + 12.0 + note_h));
        if go_live(ui).clicked() {
            app.set_page(Page::Stage);
        }
        ui.vertical_centered(|ui| widgets::hint(ui, &note));
    });
    r.response.rect.height() - added
}

fn go_live(ui: &mut Ui) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 60.0), Sense::click());
    let p = ui.painter();
    p.rect_filled(rect, 12.0, if resp.hovered() { theme::accent_hover() } else { theme::accent() });
    let g = theme::galley_w(p, "Go live", 21.0, 750.0, 90.0, f32::INFINITY);
    let w = 20.0 + 12.0 + g.size().x;
    let left = rect.center().x - w / 2.0;
    icons::paint(
        p,
        Rect::from_min_size(pos2(left, rect.center().y - 10.0), Vec2::splat(20.0)),
        Icon::Live,
        theme::on_accent(),
    );
    p.galley(pos2(left + 32.0, rect.center().y - g.size().y / 2.0), g, theme::on_accent());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Go live"));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}
