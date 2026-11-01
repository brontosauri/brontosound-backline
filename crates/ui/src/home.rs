//! Home: the pre-show checklist. Inputs ➡ engine ➡ interface ➡ outputs, plugins, the setlist,
//! and everything that needs fixing before the show.

use crate::{theme, widgets};
use backline_app::{App, Page};
use egui::{Align2, FontId, RichText, Sense, Stroke, Ui, pos2, vec2};

pub fn show(ui: &mut Ui, app: &mut App) {
    let health = app.health().clone();
    egui::ScrollArea::vertical().show(ui, |ui| {
        ui.add_space(12.0);
        diagram(ui, app, &health);
        ui.add_space(12.0);
        ui.vertical_centered(|ui| {
            let (ok, total) = health.plugins;
            ui.label(
                RichText::new(format!("{ok}/{total} plugins working")).size(16.0).color(theme::status(ok == total)),
            );
            ui.add_space(8.0);
            setlist(ui, app);
            ui.add_space(12.0);
            let ready = health.ready();
            let text = RichText::new("GO LIVE").size(28.0).strong().color(theme::BG);
            let button =
                egui::Button::new(text).fill(if ready { theme::OK } else { theme::ACCENT }).min_size(vec2(220.0, 64.0));
            if ui.add(button).clicked() {
                app.set_page(Page::Stage);
            }
            ui.add_space(8.0);
            if ready {
                ui.label(
                    RichText::new("Everything is connected and loaded. You are ready to go on stage.")
                        .size(16.0)
                        .color(theme::OK),
                );
                widgets::hint(ui, "The backline is handled: focus on the music.");
            } else {
                ui.label(RichText::new("Fix these before the show:").size(16.0).color(theme::BAD));
            }
        });
        ui.add_space(8.0);
        let width = ui.available_width().min(760.0);
        ui.vertical_centered(|ui| {
            ui.set_max_width(width);
            for c in health.problems() {
                widgets::card().show(ui, |ui| {
                    ui.set_width(width - 20.0);
                    ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                        ui.horizontal(|ui| {
                            widgets::dot(ui, false);
                            ui.label(RichText::new(&c.what).color(theme::TEXT));
                        });
                        widgets::hint(ui, &c.fix);
                    });
                });
            }
            ui.collapsing("Passed checks", |ui| {
                for c in health.checks.iter().filter(|c| c.ok) {
                    ui.horizontal(|ui| {
                        widgets::dot(ui, true);
                        ui.label(&c.what);
                    });
                }
            });
        });
    });
}

fn setlist(ui: &mut Ui, app: &mut App) {
    ui.horizontal(|ui| {
        ui.add_space((ui.available_width() - 320.0).max(0.0) / 2.0);
        ui.label(RichText::new("Setlist").size(16.0));
        let names: Vec<String> = app.project.setlists.keys().cloned().collect();
        let current = app.ui.setlist.clone().unwrap_or_else(|| "—".into());
        egui::ComboBox::from_id_salt("home_setlist").width(220.0).selected_text(current).show_ui(ui, |ui| {
            for n in names {
                if ui.selectable_label(app.ui.setlist.as_ref() == Some(&n), &n).clicked() {
                    app.ui.setlist = Some(n.clone());
                    app.project.meta.default_setlist = Some(n);
                    app.commit("Pick setlist");
                    app.step_song(0);
                }
            }
        });
    });
}

/// Inputs ➡ logo ➡ interface ➡ outputs, drawn like a signal flow.
fn diagram(ui: &mut Ui, app: &mut App, h: &backline_app::Health) {
    let width = ui.available_width().min(900.0);
    let rows = h.inputs.len().max(h.outputs.len()).max(2) as f32;
    let height = (rows * 44.0).max(170.0);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let left = rect.center().x - width / 2.0;
    let p = ui.painter();
    let x_in = left + width * 0.12;
    let x_logo = left + width * 0.42;
    let x_if = left + width * 0.66;
    let x_out = left + width * 0.88;
    let cy = rect.center().y;
    let col = |n: usize, i: usize| cy + (i as f32 - (n as f32 - 1.0) / 2.0) * 44.0;
    let font = FontId::proportional(13.0);

    let inputs: Vec<(String, bool)> = if h.inputs.is_empty() {
        app.engine.midi_inputs().into_iter().map(|p| (p.name, p.connected)).collect()
    } else {
        h.inputs.clone()
    };
    for (i, (name, ok)) in inputs.iter().enumerate() {
        let y = col(inputs.len(), i);
        p.text(pos2(x_in, y - 6.0), Align2::CENTER_CENTER, widgets::short(name, 22), font.clone(), theme::TEXT);
        p.circle_filled(pos2(x_in, y + 10.0), 5.0, theme::status(*ok));
        let stroke = Stroke::new(1.5, if *ok { theme::INSTRUMENT } else { theme::LINE });
        p.line_segment([pos2(x_in + 70.0, y), pos2(x_logo - 48.0, cy)], stroke);
    }
    if inputs.is_empty() {
        p.text(pos2(x_in, cy), Align2::CENTER_CENTER, "No MIDI inputs", font.clone(), theme::MUTED);
    }
    // The logo: a circle with a waveform.
    let c = pos2(x_logo, cy);
    p.circle_stroke(c, 42.0, Stroke::new(3.0, theme::ACCENT));
    let wave: Vec<egui::Pos2> = (0..=40)
        .map(|k| {
            let t = k as f32 / 40.0;
            pos2(c.x - 28.0 + 56.0 * t, c.y - (t * 18.0).sin() * 14.0 * (1.0 - (2.0 * t - 1.0).abs()))
        })
        .collect();
    p.add(egui::Shape::line(wave, Stroke::new(2.5, theme::TEXT)));

    let st = app.engine.status().clone();
    let audio_ok = st.error.is_none();
    p.line_segment([pos2(x_logo + 46.0, cy), pos2(x_if - 50.0, cy)], Stroke::new(2.0, theme::status(audio_ok)));
    let device = if st.device.is_empty() { "No interface".to_string() } else { st.device.clone() };
    p.text(pos2(x_if, cy - 10.0), Align2::CENTER_CENTER, widgets::short(&device, 24), font.clone(), theme::TEXT);
    let detail = if audio_ok { format!("{} Hz · {} out", st.sample_rate, st.outputs) } else { "not running".into() };
    p.text(pos2(x_if, cy + 8.0), Align2::CENTER_CENTER, detail, FontId::proportional(11.0), theme::MUTED);
    p.circle_filled(pos2(x_if, cy + 24.0), 5.0, theme::status(audio_ok));

    let outputs: Vec<(String, bool)> = if h.outputs.is_empty() {
        app.settings.outputs.iter().map(|b| (b.name.clone(), audio_ok)).collect()
    } else {
        h.outputs.clone()
    };
    for (i, (name, ok)) in outputs.iter().enumerate() {
        let y = col(outputs.len(), i);
        p.line_segment([pos2(x_if + 60.0, cy), pos2(x_out - 50.0, y)], Stroke::new(1.5, theme::status(*ok)));
        let chans = app
            .settings
            .output(name)
            .map(|b| b.channels.iter().map(|c| (c + 1).to_string()).collect::<Vec<_>>().join("+"));
        p.text(pos2(x_out, y - 6.0), Align2::CENTER_CENTER, name, font.clone(), theme::TEXT);
        p.text(
            pos2(x_out, y + 9.0),
            Align2::CENTER_CENTER,
            format!("out {}", chans.unwrap_or_default()),
            FontId::proportional(11.0),
            theme::MUTED,
        );
    }
}
