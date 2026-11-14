//! Sharing the Live page with phones and tablets: turning it on, where remotes find it (an
//! address, as a QR code too), the PIN, who is connected.

use crate::icons::Icon;
use crate::widgets::{self, Look};
use crate::{icons, theme};
use backline_app::App;
use backline_app::share::{LinkState, Linking, new_pin};
use backline_model::Link;
use egui::{Align, Color32, Layout, Rect, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};
use std::sync::Arc;

/// The squares of a QR code, row by row, and how many make a side.
type Squares = Arc<(Vec<bool>, usize)>;

/// A QR code of `text`, black on white: phone cameras read that best.
fn qr(ui: &mut Ui, text: &str, size: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let id = egui::Id::unique("share_qr");
    let cached = ui.data(|d| d.get_temp::<(String, Squares)>(id)).filter(|c| c.0 == text);
    let squares = cached.map(|c| c.1).or_else(|| {
        let code = qrcode::QrCode::new(text.as_bytes()).ok()?;
        let dark = code.to_colors().iter().map(|c| *c == qrcode::Color::Dark).collect();
        let squares: Squares = Arc::new((dark, code.width()));
        ui.data_mut(|d| d.insert_temp(id, (text.to_string(), Arc::clone(&squares))));
        Some(squares)
    });
    let p = ui.painter();
    p.rect_filled(rect, 10.0, Color32::WHITE);
    let Some(squares) = squares else { return };
    let (dark, side) = (&squares.0, squares.1.max(1));
    let cell = ((size - 20.0) / side as f32).floor().max(1.0);
    let origin = rect.center() - Vec2::splat(cell * side as f32 / 2.0);
    for (i, _) in dark.iter().enumerate().filter(|(_, d)| **d) {
        let at = origin + vec2((i % side) as f32, (i / side) as f32) * cell;
        p.rect_filled(Rect::from_min_size(at, Vec2::splat(cell)), 0.0, Color32::BLACK);
    }
}

/// "123 456"
fn spaced(pin: &str) -> String {
    let (a, b) = pin.split_at(pin.len().div_ceil(2).min(pin.len()));
    format!("{a} {b}")
}

/// The switch and, when on, everything a band member needs to connect.
pub(crate) fn panel(ui: &mut Ui, app: &mut App) {
    ui.spacing_mut().item_spacing.y = 14.0;
    let mut share = app.settings.share.clone();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        widgets::switch(ui, &mut share.on, "Share the Live page");
        ui.label(theme::t("Share the Live page", 14.0, 500.0));
    });
    if share.on {
        let status = app.share.clone();
        // Where remotes go: Brontosound when linked, else (or when picked) this network.
        let linked = share.link.as_ref().map(Link::host).map(String::from);
        let id = egui::Id::unique("share_here");
        let mut here = linked.is_none() || ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
        if let Some(host) = &linked {
            let before = here;
            widgets::segmented(ui, &mut here, &[(false, host.as_str()), (true, "This network")], 300.0);
            if here != before {
                ui.data_mut(|d| d.insert_temp(id, here));
            }
        }
        let pick = egui::Id::unique("share_address");
        let picked = ui.data(|d| d.get_temp::<usize>(pick)).unwrap_or(0).min(status.lan.len().saturating_sub(1));
        let address = match (&share.link, here) {
            (Some(link), false) => Some(format!("{}/backline", link.url)),
            _ => status.lan.get(picked).cloned(),
        };
        let needs_pin = here || share.public;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 18.0;
            // What the QR code says, and what a click on the address copies.
            let whole = address.as_ref().map(|a| match needs_pin {
                true => format!("{a}/#{}", share.pin).replace("/backline/#", "/backline#"),
                false => a.clone(),
            });
            match &whole {
                Some(w) => qr(ui, w, 168.0),
                None => _ = ui.allocate_exact_size(Vec2::splat(168.0), Sense::hover()),
            }
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                if here {
                    for (i, a) in status.lan.iter().enumerate() {
                        let text = a.trim_start_matches("http://");
                        if i != picked {
                            let other = theme::t(text, 16.0, 600.0).color(theme::text3());
                            if ui.add(egui::Label::new(other).sense(Sense::click())).clicked() {
                                ui.data_mut(|d| d.insert_temp(pick, i));
                            }
                        } else if let Some(w) = &whole {
                            address_line(ui, text, w);
                        }
                    }
                    if let Some(e) = &status.lan_error {
                        ui.label(theme::t(e, 13.5, 400.0).color(theme::problem_text()));
                    }
                    ui.label(theme::t("For devices on this network", 13.5, 400.0).color(theme::text3()));
                } else if let (Some(a), Some(w)) = (&address, &whole) {
                    address_line(ui, a.trim_start_matches("https://").trim_start_matches("http://"), w);
                    let host = linked.as_deref().unwrap_or_default();
                    ui.label(theme::t(format!("For devices that can open {host}"), 13.5, 400.0).color(theme::text3()));
                }
                if needs_pin {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 12.0;
                        ui.label(theme::tw(spaced(&share.pin), 34.0, 700.0, 90.0));
                        if widgets::button(ui, Look::Ghost, Some(Icon::Refresh), "New PIN", 30.0).clicked() {
                            share.pin = new_pin();
                        }
                    });
                }
                if linked.is_some() && !here {
                    widgets::segmented(
                        ui,
                        &mut share.public,
                        &[(false, "Band members"), (true, "Anyone with the PIN")],
                        300.0,
                    );
                }
            });
        });
        // Brontosound itself, apart from the people: it is a way in, not a remote.
        if let Some(host) = &linked {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                widgets::label(ui, "Brontosound");
                link_line(ui, app, host, &status.link);
            });
        }
        // Who is connected, by the way they came in.
        let through = linked.as_deref().map(|host| format!("Remotes through {host}"));
        for (here, title) in [(true, Some("Remotes on this network".to_string())), (false, through)] {
            let list: Vec<_> = status.remotes.iter().filter(|r| r.here == here).collect();
            let Some(title) = title.filter(|_| !list.is_empty()) else { continue };
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                widgets::label(ui, &format!("{title} · {}", list.len()));
                // One row per name: the same person in two tabs is one row, "2 pages".
                let mut names: Vec<&str> = list.iter().map(|r| r.name.as_str()).collect();
                names.dedup();
                for name in names {
                    let pages: Vec<_> = list.iter().filter(|r| r.name == name).collect();
                    let direct = pages.iter().filter(|r| r.direct).count();
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        widgets::dot(ui, if direct == pages.len() { theme::ready() } else { theme::accent() });
                        ui.label(theme::t(name, 14.0, 500.0));
                        let mut how = Vec::new();
                        if pages.len() > 1 {
                            how.push(format!("{} pages", pages.len()));
                        }
                        if !here {
                            how.push(match direct {
                                0 => "relayed by Brontosound".to_string(),
                                d if d == pages.len() => "direct".to_string(),
                                d => format!("{d} direct, {} relayed", pages.len() - d),
                            });
                        }
                        ui.label(theme::t(how.join(" · "), 14.0, 400.0).color(theme::text3()));
                    });
                }
            });
        }
    }
    if share != app.settings.share {
        app.settings.share = share;
        app.save_settings();
    }
}

/// The address remotes open. A click copies `whole` (the address with the PIN), and says so.
fn address_line(ui: &mut Ui, text: &str, whole: &str) {
    let id = egui::Id::unique("share_copied");
    let copied = ui.data(|d| d.get_temp::<f64>(id)).is_some_and(|at| ui.input(|i| i.time) - at < 1.5);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let line = ui
            .add(egui::Label::new(theme::t(text, 16.0, 600.0)).sense(Sense::click()))
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let icon = widgets::icon_button_sized(ui, Icon::Copy, "Copy", 26.0, theme::text3());
        if line.clicked() || icon.clicked() {
            ui.ctx().copy_text(whole.to_string());
            // Read the clock first: asking egui for it while it hands out its data locks up.
            let now = ui.input(|i| i.time);
            ui.data_mut(|d| d.insert_temp(id, now));
        }
        if copied {
            ui.label(theme::t("Copied", 13.5, 500.0).color(theme::ready()));
        }
    });
}

/// How the connection to Brontosound is going.
fn link_line(ui: &mut Ui, app: &mut App, host: &str, state: &LinkState) {
    let (color, text) = match state {
        LinkState::On => (theme::ready(), "connected"),
        LinkState::Off | LinkState::Connecting => (theme::text3(), "connecting"),
        LinkState::Retrying => (theme::accent(), "out of reach, trying again"),
        LinkState::Taken => (theme::problem(), "another Backline took over"),
        LinkState::Refused => (theme::problem(), "no longer linked"),
    };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        widgets::dot(ui, color);
        ui.label(theme::t(host, 14.0, 500.0));
        ui.label(theme::t(text, 14.0, 400.0).color(theme::text3()));
        if *state == LinkState::Taken && widgets::button(ui, Look::Secondary, None, "Take back", 28.0).clicked() {
            app.share.take = true;
        }
    });
}

/// The Live page's Share button: lit while sharing, with the number of remotes; opens the panel.
pub(crate) fn button(ui: &mut Ui, app: &mut App) {
    let on = app.settings.share.on;
    let count = app.share.remotes.len();
    let text = if on && count > 0 { format!("Share  {count}") } else { "Share".to_string() };
    let g = theme::galley(ui.painter(), &text, 14.0, 650.0, f32::INFINITY);
    let (rect, resp) = ui.allocate_exact_size(vec2(14.0 + 18.0 + 10.0 + g.size().x + 14.0, 40.0), Sense::click());
    let p = ui.painter();
    let fill = if resp.hovered() { theme::raised_hover() } else { theme::edge() };
    p.rect(rect, 10.0, fill, Stroke::new(1.0, if on { theme::accent_edge() } else { fill }), StrokeKind::Inside);
    let icon = Rect::from_min_size(pos2(rect.left() + 14.0, rect.center().y - 9.0), Vec2::splat(18.0));
    icons::paint(p, icon, Icon::Share, if on { theme::accent() } else { theme::text2() });
    p.galley(pos2(icon.right() + 10.0, rect.center().y - g.size().y / 2.0), g, theme::text1());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Share"));
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    egui::Popup::from_toggle_button_response(&resp)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .gap(8.0)
        .show(|ui| {
            egui::Frame::new().inner_margin(8).show(ui, |ui| {
                ui.set_width(440.0);
                ui.with_layout(Layout::top_down(Align::Min), |ui| panel(ui, app));
            });
        });
}

/// Settings → Sharing: the panel and the port.
pub(crate) fn settings(ui: &mut Ui, app: &mut App, section: impl Fn(&mut Ui, &str, &mut dyn FnMut(&mut Ui))) {
    section(ui, "Live page", &mut |ui| {
        panel(ui, app);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            ui.label(theme::t("Port", 14.0, 400.0).color(theme::text2()));
            let id = egui::Id::unique("share_port");
            let mut buf = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(|| app.settings.share.port.to_string());
            let r = widgets::text_field(ui, &mut buf, 90.0, "7707");
            if r.has_focus() {
                ui.data_mut(|d| d.insert_temp(id, buf.clone()));
            } else {
                ui.data_mut(|d| d.remove::<String>(id));
            }
            if r.lost_focus()
                && let Ok(port) = buf.trim().parse::<u16>()
                && port >= 1024
                && port != app.settings.share.port
            {
                app.settings.share.port = port;
                app.save_settings();
            }
        });
    });
}

/// Settings → Brontosound: this computer's link to the band's server.
pub(crate) fn account(ui: &mut Ui, app: &mut App, section: impl Fn(&mut Ui, &str, &mut dyn FnMut(&mut Ui))) {
    section(ui, "Account", &mut |ui| match app.settings.share.link.clone() {
        Some(link) => {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                ui.label(theme::t(link.host(), 14.0, 500.0));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if widgets::secondary(ui, None, "Unlink").clicked() {
                        app.settings.share.link = None;
                        app.save_settings();
                    }
                });
            });
        }
        None => match app.share.linking.clone() {
            // Waiting for the musician to confirm on Brontosound's page.
            Some(linking) => {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    ui.label(theme::t("Confirm in the browser", 14.0, 500.0));
                    ui.label(theme::tw(linking.code(), 20.0, 700.0, 90.0));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if widgets::button(ui, Look::Ghost, None, "Cancel", 32.0).clicked() {
                            app.share.linking = None;
                        }
                        if widgets::secondary(ui, None, "Open again").clicked() {
                            ui.ctx().open_url(egui::OpenUrl::new_tab(linking.page()));
                        }
                    });
                });
            }
            None => {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    let id = egui::Id::unique("share_link");
                    let mut buf = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_default();
                    let w = (ui.available_width() - 80.0).min(420.0);
                    let field = widgets::text_field(ui, &mut buf, w, "band.example");
                    let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    let linking = Linking::new(&buf);
                    let go = ui.add_enabled_ui(linking.is_some(), |ui| widgets::primary(ui, None, "Link")).inner;
                    if let Some(linking) = linking.filter(|_| go.clicked() || enter) {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(linking.page()));
                        app.share.linking = Some(linking);
                        buf.clear();
                    }
                    ui.data_mut(|d| d.insert_temp(id, buf));
                });
            }
        },
    });
}

#[cfg(test)]
mod tests {
    use crate::{Services, Shell};
    use backline_app::share::Remote;
    use backline_app::{App, Page};
    use backline_engine::Engine;
    use backline_model::Settings;
    use egui_kittest::kittest::Queryable as _;
    use std::sync::{Arc, Mutex};

    /// Every control of the panel is clicked once: none may lock up the window.
    #[test]
    fn the_share_panel_survives_its_own_buttons() {
        let settings = Settings::default();
        let project = backline_app::demo::project(std::path::Path::new(""));
        let mut app = App::in_memory(project, settings.clone(), Engine::offline(&settings));
        app.ui.page = Page::Stage;
        app.settings.share.on = true;
        app.settings.share.pin = "482913".into();
        app.share.lan = vec!["http://192.168.1.20:7707".into()];
        app.share.remotes = vec![Remote { name: "Anna".into(), direct: true, here: true }];
        let app = Arc::new(Mutex::new(app));
        let mut shell = Shell::new(Arc::clone(&app), Services::default());
        let mut harness = egui_kittest::Harness::builder().with_size([1440.0, 960.0]).build_ui(move |ui| {
            crate::install(ui.ctx());
            shell.ui(ui);
        });
        harness.run_steps(4);
        for label in ["Share", "Copy", "New PIN", "Share the Live page"] {
            // The switch and the words next to it share a label: the switch comes first.
            if let Some(node) = harness.get_all_by_label(label).next() {
                node.click();
            }
            harness.run_steps(4);
        }
        let app = app.lock().unwrap();
        assert_ne!(app.settings.share.pin, "482913");
        assert!(!app.settings.share.on);
    }
}
