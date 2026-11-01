//! Stage mode: big, readable, hard to misclick. Space plays/stops, ⬅/➡ (or a surface's
//! prev/next buttons, or a foot switch sending PageUp/PageDown) change song, Esc leaves.

use crate::{theme, toggle_play, widgets};
use backline_app::{App, Page};
use backline_model::{BlockKind, brand};
use egui::{Align2, FontId, RichText, Sense, Stroke, Ui, pos2, vec2};

pub fn show(ui: &mut Ui, app: &mut App) {
    egui::CentralPanel::default().frame(egui::Frame::new().fill(theme::BG).inner_margin(24.0)).show(ui, |ui| {
        let songs = app.setlist_songs();
        let current = app.ui.song.clone().unwrap_or_default();
        let index = songs.iter().position(|s| *s == current);
        let ready = app.health().ready();
        ui.horizontal(|ui| {
            ui.label(RichText::new(brand::SHORT).color(theme::ACCENT).size(18.0));
            ui.label(RichText::new(app.ui.setlist.clone().unwrap_or_default()).color(theme::MUTED).size(18.0));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(RichText::new("Exit stage mode (Esc)").size(14.0)).clicked() {
                    app.set_page(Page::Home);
                }
                let (text, color) = if ready { ("✔ ready", theme::OK) } else { ("⚠ check setup", theme::BAD) };
                ui.label(RichText::new(text).color(color).size(16.0));
                ui.label(RichText::new(format!("DSP {:.0}%", app.engine.shared().load() * 100.0)).color(theme::MUTED));
            });
        });
        ui.add_space(24.0);
        ui.vertical_centered(|ui| {
            let pos = index.map_or("–".into(), |i| format!("{} / {}", i + 1, songs.len()));
            ui.label(RichText::new(pos).size(20.0).color(theme::MUTED));
            ui.label(RichText::new(&current).size(64.0).strong().color(theme::TEXT));
            let sh = app.engine.shared();
            let playing = sh.playing.load(std::sync::atomic::Ordering::Relaxed);
            let tempo = crate::songs::tempo_map(app);
            let (bar, beat) = tempo.bar_beat(sh.beat());
            let sig = sh.sig();
            ui.label(RichText::new(format!("{bar} . {}", beat.floor())).size(56.0).monospace().color(if playing {
                theme::OK
            } else {
                theme::MUTED
            }));
            ui.label(
                RichText::new(format!("{:.0} bpm   {}/{}", sh.bpm(), sig[0], sig[1])).size(24.0).color(theme::MUTED),
            );
        });
        ui.add_space(16.0);
        progress(ui, app, &current);
        ui.add_space(16.0);
        ui.vertical_centered(|ui| {
            for (bus, key) in app.engine.live() {
                let preset = key.strip_prefix("preset/").unwrap_or(&key).to_string();
                ui.label(RichText::new(format!("{bus}  ➡  {preset}")).size(26.0).color(theme::ACCENT));
            }
        });
        ui.add_space(24.0);
        ui.horizontal(|ui| {
            let w = (ui.available_width() - 32.0) / 3.0;
            let big = |t: &str| egui::Button::new(RichText::new(t).size(28.0)).min_size(vec2(w, 90.0));
            if ui.add(big("◀  Previous")).clicked() {
                app.step_song(-1);
            }
            let playing = app.engine.shared().playing.load(std::sync::atomic::Ordering::Relaxed);
            if ui
                .add(big(if playing { "■  Stop" } else { "▶  Play" }).fill(if playing {
                    theme::CARD
                } else {
                    theme::OK.gamma_multiply(0.35)
                }))
                .clicked()
            {
                toggle_play(app);
            }
            if ui.add(big("Next  ▶")).clicked() {
                app.step_song(1);
            }
        });
        ui.add_space(16.0);
        if let Some(next) = index.and_then(|i| songs.get(i + 1)) {
            ui.vertical_centered(|ui| ui.label(RichText::new(format!("Next: {next}")).size(22.0).color(theme::MUTED)));
        }
        widgets::hint(ui, "Space: play/stop · ⬅/➡ or PageUp/PageDown: previous/next song · Esc: exit");
    });
}

/// The song as a bar of scenes with the playhead.
fn progress(ui: &mut Ui, app: &App, song: &str) {
    let Some(s) = app.project.songs.get(song) else { return };
    let len = s.len(None);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 6.0, theme::PANEL);
    if len <= 0.0 {
        return;
    }
    let x = |beat: f64| rect.left() + (beat / len) as f32 * rect.width();
    for b in &s.main.blocks {
        if let BlockKind::Scene(name) = &b.kind {
            let r = egui::Rect::from_min_max(pos2(x(b.at), rect.top()), pos2(x(b.at + s.block_len(b)), rect.bottom()))
                .shrink(2.0);
            p.rect_stroke(r, 4.0, Stroke::new(1.0, theme::INSTRUMENT), egui::StrokeKind::Inside);
            p.with_clip_rect(r).text(r.center(), Align2::CENTER_CENTER, name, FontId::proportional(13.0), theme::TEXT);
        }
    }
    let px = x(app.engine.shared().beat().min(len));
    p.line_segment([pos2(px, rect.top()), pos2(px, rect.bottom())], Stroke::new(3.0, theme::ACCENT));
}
