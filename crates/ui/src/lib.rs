//! The user interface. Thin: pages read `App` state and edit `app.project` + `app.commit`.

mod blocks;
mod browser;
mod chain;
mod home;
mod icons;
mod instruments;
mod meters;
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
use backline_model::{BlockKind, brand};
use egui::{Align, Align2, Frame, Key, Layout, Margin, Rect, Sense, Ui, Vec2, pos2, vec2};
use icons::Icon;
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

/// Something dragged.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Drag {
    Device(String),
    Preset(String),
    /// A patch file in a library folder, by absolute path.
    PatchFile(String),
    /// A patch tile, to another place in the strip.
    Tile(String),
    /// Project-relative clip path, or an absolute path outside the project.
    Clip(String),
    Scene(String),
    Song(String),
    /// A control of the patch being edited, onto a surface element.
    Control(usize),
    /// A song of the setlist, to another place in it.
    Row(usize),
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
    /// A control Map just changed: Controls opens it and scrolls to it.
    pub(crate) reveal_control: Option<usize>,
    /// A control being turned from the screen, and where: the knobs it turns show it.
    pub(crate) trying: Option<(usize, f32)>,
    /// Timeline pixels per beat.
    pub(crate) zoom: f32,
    /// Timeline grid in beats; negative: a bar.
    pub(crate) snap: f64,
    pub(crate) search: String,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub(crate) scanning: Option<std::sync::mpsc::Receiver<Vec<backline_devices::Entry>>>,
    pub(crate) drag: Option<songs::BlockDrag>,
    pub(crate) element: Option<usize>,
    pub(crate) peaks: HashMap<String, Vec<(f32, f32)>>,
    /// The browser shows devices (else files).
    pub(crate) devices: bool,
    pub(crate) filter: browser::Filter,
    /// Selected point of the tempo block being edited.
    pub(crate) point: Option<usize>,
    /// Controller whose mapping is open in Settings.
    pub(crate) mapping: Option<usize>,
    pub(crate) tab: settings::Tab,
    /// The setlist open on the Setlists page (the one for going live is `app.ui.setlist`).
    pub(crate) setlist: Option<String>,
    /// When stage mode started.
    pub(crate) since: Option<Instant>,
    pub(crate) play_from: songs::PlayFrom,
    /// Where the timeline was last clicked, and the start of the last selected block, in…
    pub(crate) start: f64,
    pub(crate) picked: Option<f64>,
    /// …this song and scene.
    timeline: (Option<String>, Option<String>),
    /// Timeline scroll, in pixels.
    pub(crate) scroll: f32,
    /// The page drawn last frame.
    page: Option<Page>,
    /// What the browser is playing.
    pub(crate) preview: Option<browser::Preview>,
    /// A click on a file plays it.
    pub(crate) preview_on: bool,
    /// The file selected in the browser: the keys act on it.
    pub(crate) file: Option<PathBuf>,
    /// The folder selected in the browser (by its key), instead of a file.
    pub(crate) folder: Option<String>,
    pub(crate) rows: Vec<browser::Row>,
    /// Map mode: `Some(None)` waits for a surface element, `Some(Some(element))` for the
    /// control or setting to put on it.
    pub(crate) map: Option<Option<String>>,
    /// Signal levels of the patch being edited and the strip.
    pub(crate) meters: meters::Meters,
    /// The control under the pointer (in Controls or on the surface), this frame and the last.
    pub(crate) hot: Option<usize>,
    pub(crate) hot_next: Option<usize>,
    /// The control picking settings by clicking knobs.
    pub(crate) pick: Option<usize>,
    /// The selected layer of a rack: (rack id, index).
    pub(crate) layer: Option<(String, usize)>,
    /// What was just done, with Undo, until it times out.
    pub(crate) toast: Option<(String, Instant)>,
    /// The patch whose deletion is being confirmed, and what plays instead.
    pub(crate) deleting: Option<(String, Option<String>)>,
    /// The tile the strip last scrolled to: a newly selected one is scrolled into view.
    pub(crate) shown_tile: Option<String>,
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
            reveal_control: None,
            trying: None,
            zoom: 12.0,
            snap: 1.0,
            search: String::new(),
            scanning: None,
            drag: None,
            element: None,
            peaks: HashMap::new(),
            devices: false,
            filter: browser::Filter::All,
            point: None,
            mapping: None,
            tab: settings::Tab::Audio,
            setlist: None,
            since: None,
            play_from: songs::PlayFrom::default(),
            start: 0.0,
            picked: None,
            timeline: (None, None),
            scroll: 0.0,
            page: None,
            preview: None,
            preview_on: true,
            file: None,
            folder: None,
            rows: Vec::new(),
            map: None,
            meters: meters::Meters::default(),
            hot: None,
            hot_next: None,
            pick: None,
            layer: None,
            toast: None,
            deleting: None,
            shown_tile: None,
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
        let timeline = (app.ui.song.clone(), app.ui.scene.clone());
        if self.view.timeline != timeline {
            self.view.timeline = timeline;
            self.view.start = 0.0;
            self.view.picked = None;
        }
        shortcuts(ui, &mut app, &self.view);
        browser::preview(ui.ctx(), &mut app, &mut self.view);
        let page = app.ui.page;
        if self.view.page != Some(page) {
            self.view.page = Some(page);
            self.view.devices = false;
            self.view.filter = match page {
                Page::Setlists => browser::Filter::Songs,
                Page::Instruments => browser::Filter::Patches,
                _ => browser::Filter::All,
            };
            self.view.since = (page == Page::Stage).then(Instant::now);
        }
        if page == Page::Stage {
            stage::show(ui, &mut app, &self.view);
            return;
        }
        top_bar(ui, &mut app, &mut self.view);
        egui::Panel::left("sidebar")
            .exact_size(208.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(Frame::new().fill(theme::GROUND).inner_margin(Margin { left: 12, right: 12, top: 16, bottom: 12 }))
            .show(ui, |ui| sidebar(ui, &mut app, &self.services));
        if let Some(msg) = app.message.clone() {
            egui::Panel::bottom("message")
                .frame(Frame::new().fill(theme::PROBLEM_FILL).inner_margin(Margin::symmetric(16, 8)))
                .show_separator_line(false)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        widgets::tile(ui, Icon::Alert, theme::PROBLEM_FILL, theme::PROBLEM_TEXT, 22.0);
                        ui.label(theme::t(&msg, 14.0, 500.0).color(theme::PROBLEM_LIGHT));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if widgets::icon_button(ui, Icon::Close, "Dismiss").clicked() {
                                app.message = None;
                            }
                        });
                    });
                });
        }
        let v = &mut self.view;
        let s = &self.services;
        egui::CentralPanel::default()
            .frame(Frame::new().fill(theme::GROUND).inner_margin(Margin { left: 4, right: 16, top: 16, bottom: 16 }))
            .show(ui, |ui| match page {
                Page::Home => home::show(ui, &mut app),
                Page::Instruments => instruments::show(ui, &mut app, v, s),
                Page::Songs => songs::show(ui, &mut app, v, s),
                Page::Setlists => setlists::show(ui, &mut app, v, s),
                Page::Surfaces => surfaces::show(ui, &mut app, v),
                Page::Settings => settings::show(ui, &mut app, v, s),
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

fn shortcuts(ui: &mut Ui, app: &mut App, v: &View) {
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
        toggle_play(app, v);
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

pub(crate) fn playing(app: &App) -> bool {
    app.engine.shared().playing.load(std::sync::atomic::Ordering::Relaxed)
}

/// Pauses, or plays from where Play from says (the Live page goes on from the playhead).
pub(crate) fn toggle_play(app: &mut App, v: &View) {
    if playing(app) {
        app.engine.stop();
        return;
    }
    if app.ui.page != Page::Stage {
        let from = match v.play_from {
            songs::PlayFrom::Playhead => songs::snap_down(v.snap, &songs::tempo_map(app), app.engine.shared().beat()),
            songs::PlayFrom::Selection => v.picked.unwrap_or(0.0),
            songs::PlayFrom::LastStart => v.start,
        };
        app.engine.seek(from);
    }
    app.engine.play();
}

/// What keeps a song from playing as written, if anything.
pub(crate) fn song_problem(app: &App, name: &str) -> Option<&'static str> {
    let Some(song) = app.project.songs.get(name) else { return Some("Missing song") };
    let Ok(flat) = backline_model::flatten(song, None) else { return Some("Scenes loop") };
    let missing = |file: &str| !app.clips.iter().any(|c| c == file);
    flat.iter()
        .any(|f| match &f.kind {
            BlockKind::Audio(a) => missing(&a.file),
            BlockKind::Midi(m) => missing(&m.file),
            _ => false,
        })
        .then_some("Missing clip")
}

/// "Opening", "Opening and Ballad", "Opening, Ballad and 3 more".
pub(crate) fn list_names(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [a] => a.clone(),
        [a, b] => format!("{a} and {b}"),
        [a, b, c] => format!("{a}, {b} and {c}"),
        [a, b, rest @ ..] => format!("{a}, {b} and {} more", rest.len()),
    }
}

fn top_bar(ui: &mut Ui, app: &mut App, v: &mut View) {
    egui::Panel::top("top").exact_size(56.0).resizable(false).frame(Frame::new().fill(theme::GROUND)).show(ui, |ui| {
        let full = ui.max_rect();
        let p = ui.painter();
        let logo = Rect::from_min_size(pos2(full.left() + 20.0, full.center().y - 13.0), Vec2::splat(26.0));
        icons::logo(p, logo);
        theme::text(
            p,
            pos2(logo.right() + 10.0, full.center().y),
            Align2::LEFT_CENTER,
            brand::SHORT,
            16.0,
            700.0,
            theme::TEXT,
        );
        let rest = Rect::from_min_max(pos2(full.left() + 208.0, full.top()), pos2(full.right() - 16.0, full.bottom()));
        widgets::region(ui, rest, |ui| {
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                transport(ui, app, v);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    if widgets::primary(ui, None, "Go live")
                        .on_hover_text("Stage mode: big, simple, hands-off")
                        .clicked()
                    {
                        app.set_page(Page::Stage);
                    }
                    let problems = app.health().problems().count();
                    if status_link(ui, problems).clicked() {
                        app.set_page(Page::Home);
                    }
                    if app.is_dirty() {
                        widgets::label(ui, "Saving…");
                    }
                });
            });
        });
    });
}

/// "2 to fix" with a red light, or "Ready" with a green one.
fn status_link(ui: &mut Ui, problems: usize) -> egui::Response {
    let text = if problems == 0 { "Ready".to_string() } else { format!("{problems} to fix") };
    let g = theme::galley(ui.painter(), &text, 13.5, 500.0, 200.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(g.size().x + 40.0, 36.0), Sense::click());
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(rect, 8.0, theme::CARD);
    }
    p.circle_filled(pos2(rect.left() + 16.0, rect.center().y), 4.0, theme::status(problems == 0));
    p.galley(pos2(rect.left() + 28.0, rect.center().y - g.size().y / 2.0), g, theme::TEXT);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Open the soundcheck")
}

/// Back to start, play, stop, and where the song is.
fn transport(ui: &mut Ui, app: &mut App, v: &mut View) {
    let play = playing(app);
    if widgets::icon_button_sized(ui, Icon::Start, "Back to the start", 36.0, theme::TEXT2).clicked() {
        app.engine.seek(0.0);
        v.start = 0.0;
    }
    let (icon, tip) = if play { (Icon::Pause, "Pause (Space)") } else { (Icon::Play, "Play (Space)") };
    if widgets::icon_button_sized(ui, icon, tip, 36.0, theme::TEXT).clicked() {
        toggle_play(app, v);
    }
    if widgets::icon_button_sized(ui, Icon::Stop, "Stop", 36.0, theme::TEXT2).clicked() {
        app.engine.stop();
        app.engine.seek(0.0);
    }
    ui.add_space(14.0);
    let sh = app.engine.shared();
    let (bar, beat) = songs::tempo_map(app).bar_beat(sh.beat());
    let sig = sh.sig();
    let song = app.ui.song.clone().unwrap_or_default();
    let parts: [(&str, String, &str); 4] = [
        ("Bar", format!("{bar}.{}", beat.floor() as i64), ""),
        ("", format!("{:.0}", sh.bpm()), "bpm"),
        ("", format!("{}/{}", sig[0], sig[1]), ""),
        ("", String::new(), ""),
    ];
    let p = ui.painter().clone();
    let mut widths = Vec::new();
    for (i, (pre, value, post)) in parts.iter().enumerate() {
        let w = if i == 3 {
            theme::galley(&p, &song, 13.0, 400.0, 220.0).size().x
        } else {
            let pre = if pre.is_empty() { 0.0 } else { theme::galley(&p, pre, 12.0, 400.0, 99.0).size().x + 6.0 };
            let post = if post.is_empty() { 0.0 } else { theme::galley(&p, post, 12.0, 400.0, 99.0).size().x + 5.0 };
            let min = if i == 0 { 34.0 } else { 0.0 };
            pre + theme::galley(&p, value, 17.0, 600.0, 99.0).size().x.max(min) + post
        };
        widths.push(w + 28.0);
    }
    let (rect, _) = ui.allocate_exact_size(vec2(widths.iter().sum(), 38.0), Sense::hover());
    p.rect_filled(rect, 9.0, theme::FIELD);
    let mut x = rect.left();
    let y = rect.center().y;
    for (i, ((pre, value, post), w)) in parts.iter().zip(&widths).enumerate() {
        if i > 0 {
            p.line_segment([pos2(x, y - 10.0), pos2(x, y + 10.0)], egui::Stroke::new(1.0, theme::EDGE));
        }
        let mut cx = x + 14.0;
        if i == 3 {
            theme::text_max(&p, pos2(cx, y), Align2::LEFT_CENTER, &song, 13.0, 400.0, theme::TEXT2, 220.0);
        } else {
            if !pre.is_empty() {
                cx = theme::text(&p, pos2(cx, y + 1.0), Align2::LEFT_CENTER, pre, 12.0, 400.0, theme::TEXT3).right()
                    + 6.0;
            }
            cx = theme::text(&p, pos2(cx, y), Align2::LEFT_CENTER, value, 17.0, 600.0, theme::TEXT).right() + 5.0;
            if !post.is_empty() {
                theme::text(&p, pos2(cx, y + 1.0), Align2::LEFT_CENTER, post, 12.0, 400.0, theme::TEXT3);
            }
        }
        x += w;
    }
}

fn sidebar(ui: &mut Ui, app: &mut App, services: &Services) {
    ui.spacing_mut().item_spacing.y = 2.0;
    ui.add_space(0.0);
    ui.horizontal(|ui| {
        ui.add_space(4.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            widgets::label(ui, "Project");
            let name = app.project.name();
            widgets::select(ui, "project", &name, ui.available_width() - 4.0, |ui| project_menu(ui, app, services));
        });
    });
    ui.add_space(16.0);
    let problems = app.health().problems().count();
    let counts = [
        (Page::Home, Icon::Soundcheck, None),
        (Page::Instruments, Icon::Keyboard, Some(app.project.presets.len())),
        (Page::Songs, Icon::Song, Some(app.project.songs.len())),
        (Page::Setlists, Icon::List, Some(app.project.setlists.len())),
        (Page::Surfaces, Icon::Surface, None),
    ];
    for (page, icon, count) in counts {
        let badge = if page == Page::Home { problems } else { 0 };
        nav(ui, app, page, icon, count, badge);
    }
    ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
        cpu(ui, app.engine.shared().load());
        ui.add_space(8.0);
        nav(ui, app, Page::Settings, Icon::Settings, None, 0);
    });
}

fn project_menu(ui: &mut Ui, app: &mut App, services: &Services) {
    if let Some(pick) = &services.pick_folder {
        if widgets::action(ui, Icon::Plus, "New project…").clicked()
            && let Some(dir) = pick("New project: choose an empty folder")
        {
            let r = backline_app::new_project(&dir).and_then(|()| app.switch(&dir));
            app.message = r.err();
        }
        if widgets::action(ui, Icon::Folder, "Open project…").clicked()
            && let Some(dir) = pick("Open project folder")
        {
            app.message = app.switch(&dir).err();
        }
    }
    if let Some(dir) = &services.demo_dir
        && widgets::action(ui, Icon::Song, "Open the demo project").clicked()
    {
        let r = backline_app::demo::write(dir).and_then(|()| app.switch(dir));
        app.message = r.err();
    }
    if widgets::action(ui, Icon::Check, "Save now").clicked() {
        app.save();
    }
    ui.separator();
    ui.add_enabled_ui(app.can_undo(), |ui| {
        if widgets::action(ui, Icon::Left, "Undo").clicked() {
            app.undo();
        }
    });
    ui.add_enabled_ui(app.can_redo(), |ui| {
        if widgets::action(ui, Icon::Right, "Redo").clicked() {
            app.redo();
        }
    });
    ui.separator();
    widgets::hint(ui, &app.project.root.display().to_string());
}

fn nav(ui: &mut Ui, app: &mut App, page: Page, icon: Icon, count: Option<usize>, problems: usize) {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::click());
    let on = app.ui.page == page;
    let hot = resp.hovered();
    let p = ui.painter();
    if on || hot {
        p.rect_filled(rect, 10.0, if on { theme::CARD } else { theme::NAV_HOVER });
    }
    let fg = if on || hot { theme::TEXT } else { theme::TEXT2 };
    let icon_rect = Rect::from_min_size(pos2(rect.left() + 12.0, rect.center().y - 10.0), Vec2::splat(20.0));
    icons::paint(p, icon_rect, icon, if on { theme::ACCENT } else { fg });
    let weight = if on { 600.0 } else { 550.0 };
    theme::text(p, pos2(rect.left() + 44.0, rect.center().y), Align2::LEFT_CENTER, page.label(), 14.0, weight, fg);
    if problems > 0 {
        widgets::badge(p, pos2(rect.right() - 22.0, rect.center().y), problems);
    } else if let Some(n) = count {
        let pos = pos2(rect.right() - 12.0, rect.center().y);
        theme::text(p, pos, Align2::RIGHT_CENTER, &n.to_string(), 12.0, 400.0, theme::TEXT3);
    }
    if resp.clicked() {
        app.set_page(page);
    }
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Link, true, on, page.label()));
}

/// The audio thread's load as a thin bar.
fn cpu(ui: &mut Ui, load: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
    let p = ui.painter();
    let y = rect.center().y;
    let label = theme::text(p, pos2(rect.left() + 12.0, y), Align2::LEFT_CENTER, "CPU", 12.0, 400.0, theme::TEXT3);
    let pct = format!("{:.0}%", load * 100.0);
    let value = theme::text(p, pos2(rect.right() - 12.0, y), Align2::RIGHT_CENTER, &pct, 12.0, 400.0, theme::TEXT3);
    let bar = Rect::from_min_max(pos2(label.right() + 10.0, y - 2.0), pos2(value.left() - 10.0, y + 2.0));
    p.rect_filled(bar, 2.0, theme::CARD);
    let color = if load > 0.85 {
        theme::PROBLEM
    } else if load > 0.6 {
        theme::ACCENT
    } else {
        theme::READY
    };
    let fill = Rect::from_min_size(bar.min, vec2(bar.width() * load.clamp(0.0, 1.0), bar.height()));
    p.rect_filled(fill, 2.0, color);
}

#[cfg(test)]
mod tests {
    /// Every non-ASCII character in the UI sources has a glyph in the bundled fonts.
    #[test]
    fn text_has_glyphs() {
        let sources = [
            include_str!("lib.rs"),
            include_str!("blocks.rs"),
            include_str!("browser.rs"),
            include_str!("chain.rs"),
            include_str!("home.rs"),
            include_str!("icons.rs"),
            include_str!("instruments.rs"),
            include_str!("meters.rs"),
            include_str!("setlists.rs"),
            include_str!("settings.rs"),
            include_str!("songs.rs"),
            include_str!("stage.rs"),
            include_str!("surfaces.rs"),
            include_str!("theme.rs"),
            include_str!("widgets.rs"),
        ];
        let mut chars: Vec<char> = sources.iter().flat_map(|s| s.chars()).filter(|c| !c.is_ascii()).collect();
        chars.sort_unstable();
        chars.dedup();
        let ctx = egui::Context::default();
        crate::install(&ctx);
        let mut out = ctx.run_ui(egui::RawInput::default(), |_| {});
        out.textures_delta.clear();
        let missing: String = chars
            .into_iter()
            .filter(|c| !ctx.fonts_mut(|f| f.has_glyph(&egui::FontId::proportional(14.0), *c)))
            .collect();
        assert!(missing.is_empty(), "no glyph for: {missing}");
    }
}
