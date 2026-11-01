//! The user interface. Thin: pages read `App` state and edit `app.project` + `app.commit`.

mod browser;
mod chain;
mod home;
mod instruments;
mod setlists;
mod settings;
mod songs;
mod stage;
mod surfaces;
mod theme;
mod widgets;

pub use theme::install;

use backline_app::{App, Page};
use backline_engine::Event;
use backline_model::brand;
use egui::{Key, RichText, Ui};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use web_time::Instant;

/// Asks for a folder; the argument is the dialog title.
pub type PickFolder = Box<dyn Fn(&str) -> Option<PathBuf>>;

/// Platform services the UI cannot provide itself (native file dialogs).
#[derive(Default)]
pub struct Services {
    pub pick_folder: Option<PickFolder>,
    /// Where "Open demo" writes the demo project.
    pub demo_dir: Option<PathBuf>,
}

/// Something dragged from the browser.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Drag {
    Device(String),
    Preset(String),
    /// Project-relative clip path, or an absolute path outside the project.
    Clip(String),
    Scene(String),
}

/// UI-only state (never saved, not part of what agents see).
pub(crate) struct View {
    pub(crate) octave: i32,
    pub(crate) keys_down: Vec<u8>,
    pub(crate) mouse_note: Option<u8>,
    /// MIDI port ➡ when it last sent something.
    pub(crate) activity: HashMap<usize, Instant>,
    /// (instance, control) ➡ last value from a surface.
    pub(crate) controls: HashMap<(usize, usize), f32>,
    /// Waiting for MIDI to map: (controller index, element id).
    pub(crate) learn: Option<(usize, String)>,
    pub(crate) control: Option<usize>,
    /// Timeline pixels per beat.
    pub(crate) zoom: f32,
    /// Timeline grid in beats.
    pub(crate) snap: f64,
    pub(crate) search: String,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub(crate) scanning: Option<std::sync::mpsc::Receiver<Vec<backline_devices::Entry>>>,
    pub(crate) drag: Option<songs::BlockDrag>,
    pub(crate) element: Option<usize>,
    pub(crate) peaks: HashMap<String, Vec<(f32, f32)>>,
    pub(crate) new_name: String,
}

impl Default for View {
    fn default() -> Self {
        Self {
            octave: 4,
            keys_down: Vec::new(),
            mouse_note: None,
            activity: HashMap::new(),
            controls: HashMap::new(),
            learn: None,
            control: None,
            zoom: 28.0,
            snap: 1.0,
            search: String::new(),
            scanning: None,
            drag: None,
            element: None,
            peaks: HashMap::new(),
            new_name: String::new(),
        }
    }
}

pub struct Shell {
    app: Arc<Mutex<App>>,
    view: View,
    services: Services,
}

impl Shell {
    pub fn new(app: Arc<Mutex<App>>, services: Services) -> Self {
        Self { app, view: View::default(), services }
    }

    pub fn app(&self) -> Arc<Mutex<App>> {
        Arc::clone(&self.app)
    }

    /// Draws the whole window.
    pub fn ui(&mut self, ui: &mut Ui) {
        let shared = Arc::clone(&self.app);
        let mut app = shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let events = app.tick();
        absorb(&mut app, &mut self.view, &events);
        ui.ctx().request_repaint_after(Duration::from_millis(40));
        shortcuts(ui, &mut app);
        if app.ui.page == Page::Stage {
            stage::show(ui, &mut app);
            return;
        }
        top_bar(ui, &mut app, &self.services);
        egui::Panel::left("sidebar").exact_size(170.0).show(ui, |ui| sidebar(ui, &mut app));
        if let Some(msg) = app.message.clone() {
            egui::Panel::bottom("message").show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&msg).color(theme::BAD));
                    if ui.small_button("✖").clicked() {
                        app.message = None;
                    }
                });
            });
        }
        let v = &mut self.view;
        egui::CentralPanel::default().show(ui, |ui| match app.ui.page {
            Page::Home => home::show(ui, &mut app),
            Page::Instruments => instruments::show(ui, &mut app, v),
            Page::Songs => songs::show(ui, &mut app, v),
            Page::Setlists => setlists::show(ui, &mut app, v),
            Page::Surfaces => surfaces::show(ui, &mut app, v),
            Page::Settings => settings::show(ui, &mut app, v, &self.services),
            Page::Stage => {}
        });
    }
}

/// Folds engine events into the view (activity lights, surface values, MIDI learn).
fn absorb(app: &mut App, v: &mut View, events: &[Event]) {
    for e in events {
        match *e {
            Event::Midi { port, msg } => {
                v.activity.insert(port, Instant::now());
                if let Some((c, element)) = v.learn.clone() {
                    settings::learned(app, v, port, msg, c, &element);
                }
            }
            Event::Control { inst, control, value } => _ = v.controls.insert((inst, control), value),
            _ => {}
        }
    }
}

fn shortcuts(ui: &mut Ui, app: &mut App) {
    let typing = ui.ctx().egui_wants_keyboard_input();
    let (undo, redo, space, left, right, esc) = ui.input(|i| {
        let cmd = i.modifiers.command;
        (
            cmd && !i.modifiers.shift && i.key_pressed(Key::Z),
            cmd && (i.key_pressed(Key::Y) || (i.modifiers.shift && i.key_pressed(Key::Z))),
            i.key_pressed(Key::Space),
            i.key_pressed(Key::ArrowLeft) || i.key_pressed(Key::PageUp),
            i.key_pressed(Key::ArrowRight) || i.key_pressed(Key::PageDown),
            i.key_pressed(Key::Escape),
        )
    });
    if typing {
        return;
    }
    if undo {
        app.undo();
    }
    if redo {
        app.redo();
    }
    if space {
        toggle_play(app);
    }
    if app.ui.page == Page::Stage {
        if left {
            app.step_song(-1);
        }
        if right {
            app.step_song(1);
        }
        if esc {
            app.set_page(Page::Home);
        }
    }
}

pub(crate) fn toggle_play(app: &mut App) {
    if app.engine.shared().playing.load(std::sync::atomic::Ordering::Relaxed) {
        app.engine.stop();
    } else {
        app.engine.play();
    }
}

fn top_bar(ui: &mut Ui, app: &mut App, services: &Services) {
    egui::Panel::top("top").exact_size(34.0).show(ui, |ui| {
        ui.horizontal_centered(|ui| {
            ui.menu_button("File", |ui| file_menu(ui, app, services));
            ui.menu_button("Edit", |ui| {
                if ui.add_enabled(app.can_undo(), egui::Button::new("Undo")).clicked() {
                    app.undo();
                }
                if ui.add_enabled(app.can_redo(), egui::Button::new("Redo")).clicked() {
                    app.redo();
                }
            });
            ui.separator();
            transport(ui, app);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let live = egui::Button::new(RichText::new("GO LIVE").strong().color(theme::BG)).fill(theme::ACCENT);
                if ui.add(live).on_hover_text("Stage mode: big, simple, hands-off").clicked() {
                    app.set_page(Page::Stage);
                }
                let ready = app.health().ready();
                let label = if ready { "Ready" } else { "Not ready" };
                if ui.add(egui::Button::new(RichText::new(label).color(theme::status(ready))).frame(false)).clicked() {
                    app.set_page(Page::Home);
                }
                if app.is_dirty() {
                    widgets::hint(ui, "saving…");
                }
            });
        });
    });
}

fn file_menu(ui: &mut Ui, app: &mut App, services: &Services) {
    if let Some(pick) = &services.pick_folder {
        if ui.button("New project…").clicked()
            && let Some(dir) = pick("New project: choose an empty folder")
        {
            let r = backline_app::new_project(&dir).and_then(|()| app.switch(&dir));
            app.message = r.err();
        }
        if ui.button("Open project…").clicked()
            && let Some(dir) = pick("Open project folder")
        {
            app.message = app.switch(&dir).err();
        }
    }
    if let Some(dir) = &services.demo_dir
        && ui.button("Open demo project").clicked()
    {
        let r = backline_app::demo::write(dir).and_then(|()| app.switch(dir));
        app.message = r.err();
    }
    if ui.button("Save now").clicked() {
        app.save();
    }
    ui.separator();
    ui.label(RichText::new(app.project.root.display().to_string()).small().color(theme::MUTED));
}

/// Play/stop, position and tempo of the current song.
pub(crate) fn transport(ui: &mut Ui, app: &mut App) {
    let sh = app.engine.shared();
    let playing = sh.playing.load(std::sync::atomic::Ordering::Relaxed);
    let (beat, bpm, sig) = (sh.beat(), sh.bpm(), sh.sig());
    if ui.button("⏮").on_hover_text("Back to the start").clicked() {
        app.engine.seek(0.0);
    }
    let play = if playing { "⏸" } else { "▶" };
    if ui.button(play).on_hover_text("Play / stop (Space)").clicked() {
        toggle_play(app);
    }
    if ui.button("⏹").clicked() {
        app.engine.stop();
        app.engine.seek(0.0);
    }
    let tempo = songs::tempo_map(app);
    let (bar, b) = tempo.bar_beat(beat);
    ui.label(RichText::new(format!("{bar}.{}", b.floor() as i64)).monospace().size(16.0).color(theme::TEXT));
    ui.label(RichText::new(format!("{bpm:.1} bpm  {}/{}", sig[0], sig[1])).monospace().color(theme::MUTED));
    if let Some(song) = &app.ui.song {
        ui.label(RichText::new(song).color(theme::ACCENT));
    }
}

fn sidebar(ui: &mut Ui, app: &mut App) {
    ui.add_space(8.0);
    let name = app.project.name();
    if ui
        .add(
            egui::Button::new(RichText::new(format!("🏠 {name}")).strong().size(15.0).color(theme::ACCENT))
                .frame(false),
        )
        .clicked()
    {
        app.set_page(Page::Home);
    }
    ui.separator();
    for page in Page::SIDEBAR.into_iter().skip(1) {
        let icon = match page {
            Page::Instruments => "🎹",
            Page::Songs => "🎵",
            Page::Setlists => "📋",
            Page::Surfaces => "🕹",
            _ => "⚙",
        };
        let text = RichText::new(format!("{icon}  {}", page.label())).size(15.0);
        if ui.add_sized([150.0, 32.0], egui::Button::selectable(app.ui.page == page, text)).clicked() {
            app.set_page(page);
        }
    }
    ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
        widgets::hint(ui, brand::NAME);
        let load = app.engine.shared().load();
        widgets::hint(ui, &format!("DSP {:.0}%", load * 100.0));
    });
}

/// A text field + button that returns the entered name once.
pub(crate) fn name_entry(ui: &mut Ui, buf: &mut String, button: &str, taken: impl Fn(&str) -> bool) -> Option<String> {
    let mut out = None;
    ui.horizontal(|ui| {
        let r = ui.add(egui::TextEdit::singleline(buf).hint_text("Name").desired_width(140.0));
        let valid = backline_model::valid_name(buf) && !taken(buf.trim());
        let go = ui.add_enabled(valid, egui::Button::new(button)).clicked()
            || (valid && r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)));
        if go {
            out = Some(buf.trim().to_string());
            buf.clear();
        }
    });
    out
}

#[cfg(test)]
mod tests {
    /// Every non-ASCII character in the UI sources has a glyph in the bundled fonts.
    #[test]
    fn icons_have_glyphs() {
        let sources = [
            include_str!("lib.rs"),
            include_str!("home.rs"),
            include_str!("instruments.rs"),
            include_str!("chain.rs"),
            include_str!("browser.rs"),
            include_str!("songs.rs"),
            include_str!("setlists.rs"),
            include_str!("surfaces.rs"),
            include_str!("settings.rs"),
            include_str!("stage.rs"),
            include_str!("widgets.rs"),
        ];
        let mut chars: Vec<char> = sources.iter().flat_map(|s| s.chars()).filter(|c| !c.is_ascii()).collect();
        chars.sort_unstable();
        chars.dedup();
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |_| {});
        out.textures_delta.clear();
        let missing: String = chars
            .into_iter()
            .filter(|c| !ctx.fonts_mut(|f| f.has_glyph(&egui::FontId::proportional(14.0), *c)))
            .collect();
        assert!(missing.is_empty(), "no glyph for: {missing}");
    }
}
