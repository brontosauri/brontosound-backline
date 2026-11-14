//! The user interface. Thin: pages read `App` state and edit `app.project` + `app.commit`.

mod actions;
mod audio;
mod blocks;
mod browser;
mod chain;
mod home;
mod icons;
mod instruments;
mod menus;
mod meters;
mod midi;
mod setlists;
mod settings;
#[cfg(not(target_arch = "wasm32"))]
mod share;
mod songs;
mod stage;
mod surfaces;
mod tempo;
mod theme;
mod timeline;
mod widgets;
mod window;

pub use theme::install;

use backline_app::{App, Page};
use backline_engine::Event;
use backline_model::brand;
use egui::{Align, Align2, CornerRadius, Frame, Key, Layout, Margin, Rect, Sense, Ui, Vec2, pos2, vec2};
use icons::Icon;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use web_time::Instant;

/// Asks for a folder or file; the argument is the dialog title.
pub type PickFolder = Box<dyn Fn(&str) -> Option<PathBuf>>;
/// Shows a file in the system's file manager.
pub type Reveal = Box<dyn Fn(&Path)>;

/// Platform services the UI cannot provide itself (native file dialogs).
#[derive(Default)]
pub struct Services {
    pub pick_folder: Option<PickFolder>,
    /// Asks for an audio or MIDI file; the argument is the dialog title.
    pub pick_file: Option<PickFolder>,
    pub reveal: Option<Reveal>,
    /// Where "Open demo" writes the demo project.
    pub demo_dir: Option<PathBuf>,
    /// Lays out for touch even without a touch screen (previews).
    pub touch: bool,
    /// No system title bar: the window draws its own frame and buttons (desktop).
    pub frameless: bool,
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
    /// A song in a folder added to Files: the folder, its name.
    FolderSong(PathBuf, String),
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
    /// The timeline: zoom, grid, scroll and what the pointer is doing.
    pub(crate) tl: timeline::Tl,
    /// The MIDI clip editor.
    pub(crate) midi: midi::MidiView,
    /// The audio clip editor.
    pub(crate) audio: audio::AudioView,
    /// The menu that is open.
    pub(crate) menu: Option<menus::Menu>,
    /// Tap tempo.
    pub(crate) taps: tempo::Taps,
    /// "Edit patch" was pressed in a clip's settings.
    pub(crate) edit_patch: Option<String>,
    /// What a dialog is asking.
    pub(crate) ask: Option<actions::Ask>,
    pub(crate) search: String,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub(crate) scanning: Option<std::sync::mpsc::Receiver<Vec<backline_devices::Entry>>>,
    pub(crate) element: Option<usize>,
    pub(crate) peaks: HashMap<String, Vec<(f32, f32)>>,
    /// The browser shows devices (else files).
    pub(crate) devices: bool,
    pub(crate) filter: browser::Filter,
    /// Folders open or closed by hand.
    pub(crate) folders: HashMap<String, bool>,
    /// Ctrl+F: the search field wants the keys.
    pub(crate) focus_search: bool,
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
    /// The page drawn last frame.
    page: Option<Page>,
    /// Files as each section left it: sections behave like tabs.
    sections: HashMap<Page, browser::Files>,
    /// Songs or Patches, whichever was used last: where Tab goes from elsewhere.
    last_tab: Page,
    /// Tab switched sections last frame.
    tabbed: bool,
    songs_left: Option<SongsLeft>,
    /// How the window lays out.
    pub(crate) fit: Fit,
    /// Files is showing as a panel over the page (narrow windows).
    pub(crate) files_open: bool,
    /// Files is hidden (Ctrl+Alt+B).
    pub(crate) files_hidden: bool,
    /// What the browser is playing.
    pub(crate) preview: Option<browser::Preview>,
    /// A click on a file plays it.
    pub(crate) preview_on: bool,
    /// The file selected in the browser: the keys act on it.
    pub(crate) file: Option<PathBuf>,
    /// The folder selected in the browser (by its key), instead of a file.
    pub(crate) folder: Option<String>,
    /// The file of the block selected on the timeline, which Files selected too.
    pub(crate) linked: Option<PathBuf>,
    /// The clip whose places Files lists in full.
    pub(crate) uses_open: Option<PathBuf>,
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
    pub(crate) toast: Option<Toast>,
    /// The patch whose deletion is being confirmed, and what plays instead.
    pub(crate) deleting: Option<(String, Option<String>)>,
    /// The tile the strip last scrolled to: a newly selected one is scrolled into view.
    pub(crate) shown_tile: Option<String>,
}

/// The scene, selection and time selection the Songs section was left with.
type SongsLeft = (Option<String>, Vec<usize>, Option<(f64, f64)>);

/// How the window lays out.
#[derive(Clone, Copy, PartialEq, Default)]
pub(crate) struct Fit {
    /// Too narrow for the sidebar and Files side by side with the page: an icon rail, and Files
    /// over the page.
    pub(crate) narrow: bool,
    /// Fingers: bigger targets, no hover.
    pub(crate) touch: bool,
    /// How round the window's corners are: 0 unless it draws its own frame and isn't maximized.
    pub(crate) round: u8,
}

/// A line at the bottom of the window.
#[derive(Clone)]
pub(crate) struct Toast {
    pub(crate) text: String,
    pub(crate) at: Instant,
    /// It offers Undo.
    pub(crate) undo: bool,
}

/// How long a toast stays, in seconds.
const TOAST: f32 = 8.0;
/// Below this width the sidebar turns into a rail and Files goes over the page.
const NARROW: f32 = 1240.0;

/// Says what was just done, with Undo.
pub(crate) fn say(v: &mut View, text: String) {
    v.toast = Some(Toast { text, at: Instant::now(), undo: true });
}

/// Says why something didn't happen.
pub(crate) fn note(v: &mut View, text: String) {
    v.toast = Some(Toast { text, at: Instant::now(), undo: false });
}

impl View {
    pub(crate) fn page(&self) -> Option<Page> {
        self.page
    }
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
            tl: timeline::Tl::default(),
            midi: midi::MidiView::default(),
            audio: audio::AudioView::default(),
            menu: None,
            taps: tempo::Taps::default(),
            edit_patch: None,
            ask: None,
            search: String::new(),
            scanning: None,
            element: None,
            peaks: HashMap::new(),
            devices: false,
            filter: browser::Filter::All,
            folders: HashMap::new(),
            focus_search: false,
            point: None,
            mapping: None,
            tab: settings::Tab::Audio,
            setlist: None,
            since: None,
            play_from: songs::PlayFrom::default(),
            start: 0.0,
            picked: None,
            timeline: (None, None),
            page: None,
            sections: HashMap::new(),
            last_tab: Page::Songs,
            tabbed: false,
            songs_left: None,
            fit: Fit::default(),
            files_open: false,
            files_hidden: false,
            preview: None,
            preview_on: true,
            file: None,
            folder: None,
            linked: None,
            uses_open: None,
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
        let ctx = ui.ctx().clone();
        self.view.fit = Fit {
            narrow: ctx.content_rect().width() < NARROW,
            touch: self.services.touch || ctx.input(|i| i.has_touch_screen()),
            round: window::radius(&ctx, self.services.frameless),
        };
        theme::apply(&ctx, app.settings.light);
        widgets::set_touch(&ctx, self.view.fit.touch);
        shortcuts(ui, &mut app, &mut self.view);
        browser::preview(ui.ctx(), &mut app, &mut self.view);
        midi::tick(ui.ctx(), &app, &mut self.view);
        let page = app.ui.page;
        if self.view.page != Some(page) {
            enter(&mut app, &mut self.view, page);
        }
        let frameless = self.services.frameless;
        if page == Page::Stage {
            stage::show(ui, &mut app, &self.view, frameless);
            window::border(&ctx, frameless);
            return;
        }
        top_bar(ui, &mut app, self.view.fit.round, frameless);
        let round = self.view.fit.round;
        let v = &mut self.view;
        let s = &self.services;
        let (width, margin) = if v.fit.narrow {
            (64.0, Margin { left: 8, right: 8, top: 14, bottom: 12 })
        } else {
            (208.0, Margin { left: 12, right: 12, top: 16, bottom: 12 })
        };
        egui::Panel::left("sidebar")
            .exact_size(width)
            .resizable(false)
            .show_separator_line(false)
            .frame(
                Frame::new()
                    .fill(theme::ground())
                    .inner_margin(margin)
                    .corner_radius(CornerRadius { sw: round, ..Default::default() }),
            )
            .show(ui, |ui| {
                if v.fit.narrow {
                    rail(ui, &mut app);
                } else {
                    sidebar(ui, &mut app, s);
                }
            });
        if let Some(msg) = app.message.clone() {
            egui::Panel::bottom("message")
                .frame(
                    Frame::new()
                        .fill(theme::problem_fill())
                        .inner_margin(Margin::symmetric(16, 8))
                        .corner_radius(CornerRadius { se: round, ..Default::default() }),
                )
                .show_separator_line(false)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        widgets::tile(ui, Icon::Alert, theme::problem_fill(), theme::problem_text(), 22.0);
                        ui.label(theme::t(&msg, 14.0, 500.0).color(theme::problem_light()));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if widgets::icon_button(ui, Icon::Close, "Dismiss").clicked() {
                                app.message = None;
                            }
                        });
                    });
                });
        }
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(theme::ground())
                    .inner_margin(Margin { left: 4, right: 16, top: 16, bottom: 16 })
                    .corner_radius(CornerRadius { se: round, ..Default::default() }),
            )
            .show(ui, |ui| match page {
                Page::Home => home::show(ui, &mut app),
                Page::Instruments => instruments::show(ui, &mut app, v, s),
                Page::Songs => songs::show(ui, &mut app, v, s),
                Page::Setlists => setlists::show(ui, &mut app, v, s),
                Page::Surfaces => surfaces::show(ui, &mut app, v),
                Page::Settings => settings::show(ui, &mut app, v, s),
                Page::Stage => {}
            });
        let shown = menus::show(&ctx, &mut v.menu, v.fit.touch);
        v.tl.previewing = shown.preview;
        if let Some(cmd) = shown.picked {
            actions::run(&ctx, &mut app, v, s, cmd);
        }
        if let Some(name) = v.edit_patch.take() {
            actions::run(&ctx, &mut app, v, s, actions::Cmd::EditPatch(name));
        }
        actions::dialogs(&ctx, &mut app, v);
        toast(&ctx, &mut app, v);
        window::border(&ctx, frameless);
    }
}

/// A section opens as it was left; Files too. Only the first visit starts fresh.
fn enter(app: &mut App, v: &mut View, page: Page) {
    if let Some(old) = v.page {
        let files = browser::Files::take(v);
        v.sections.insert(old, files);
        if old == Page::Songs {
            v.songs_left = Some((app.ui.scene.clone(), app.ui.blocks.clone(), app.ui.range));
        }
    }
    v.page = Some(page);
    let files = v.sections.remove(&page).unwrap_or_else(|| browser::Files::first(page));
    files.put(v);
    v.since = (page == Page::Stage).then(Instant::now);
    if matches!(page, Page::Songs | Page::Instruments) {
        v.last_tab = page;
    }
    // Stage mode moves the transport along the setlist: coming back, the open song is cued again.
    if page == Page::Songs
        && let Some(open) = app.ui.open.clone().filter(|o| app.ui.song.as_ref() != Some(o))
    {
        let (scene, blocks, range) = v.songs_left.take().unwrap_or_default();
        app.cue(Some(&open), scene.as_deref());
        app.ui.blocks = blocks;
        app.ui.range = range;
    }
}

/// The line at the bottom of the window.
fn toast(ctx: &egui::Context, app: &mut App, v: &mut View) {
    let Some(t) = v.toast.clone() else { return };
    if t.at.elapsed().as_secs_f32() > TOAST {
        v.toast = None;
        return;
    }
    let mut undo = false;
    egui::Area::new(egui::Id::unique("toast"))
        .anchor(Align2::CENTER_BOTTOM, vec2(0.0, -24.0))
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style()).inner_margin(Margin { left: 14, right: 6, top: 6, bottom: 6 }).show(
                ui,
                |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 14.0;
                        ui.label(theme::t(&t.text, 13.5, 400.0));
                        if !t.undo {
                            ui.add_space(6.0);
                            return;
                        }
                        let g = theme::galley(ui.painter(), "Undo", 13.5, 650.0, 100.0);
                        let key = widgets::cmd("Z");
                        let (rect, resp) = ui.allocate_exact_size(vec2(g.size().x + 64.0, 30.0), Sense::click());
                        let p = ui.painter();
                        if resp.hovered() {
                            p.rect_filled(rect, 7.0, theme::menu_hover());
                        }
                        p.galley(pos2(rect.left() + 10.0, rect.center().y - g.size().y / 2.0), g, theme::accent_text());
                        widgets::kbd(p, pos2(rect.right() - 8.0, rect.center().y), Align2::RIGHT_CENTER, &key);
                        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Undo"));
                        undo = resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked();
                    });
                },
            );
        });
    if undo {
        app.undo();
        v.toast = None;
    }
    ctx.request_repaint_after(Duration::from_millis(250));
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

/// Keys every section shares. Single keys never fire while typing in a field; Tab there moves to
/// the next field, as usual.
fn shortcuts(ui: &mut Ui, app: &mut App, v: &mut View) {
    // egui moved its focus on the Tab that switched sections: nothing keeps it.
    if std::mem::take(&mut v.tabbed)
        && let Some(f) = ui.memory(|m| m.focused())
    {
        ui.memory_mut(|m| m.surrender_focus(f));
    }
    let typing = ui.ctx().egui_wants_keyboard_input();
    let (undo, redo, space, shift_space, left, right, esc, home) = ui.input(|i| {
        let cmd = i.modifiers.command;
        (
            cmd && !i.modifiers.shift && i.key_pressed(Key::Z),
            cmd && (i.key_pressed(Key::Y) || (i.modifiers.shift && i.key_pressed(Key::Z))),
            !i.modifiers.shift && i.key_pressed(Key::Space),
            i.modifiers.shift && i.key_pressed(Key::Space),
            i.key_pressed(Key::ArrowLeft) || i.key_pressed(Key::PageUp),
            i.key_pressed(Key::ArrowRight) || i.key_pressed(Key::PageDown),
            i.key_pressed(Key::Escape),
            i.key_pressed(Key::Home),
        )
    });
    if typing {
        return;
    }
    if v.ask.is_none() && v.deleting.is_none() {
        let page = app.ui.page;
        let tab = page != Page::Stage && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Tab));
        if tab {
            let to = match page {
                Page::Songs => Page::Instruments,
                Page::Instruments => Page::Songs,
                _ => v.last_tab,
            };
            app.set_page(to);
            v.tabbed = true;
        }
    }
    let (files, search) = ui.input(|i| {
        let m = i.modifiers;
        (m.command && m.alt && i.key_pressed(Key::B), m.command && !m.alt && i.key_pressed(Key::F))
    });
    if files {
        if v.fit.narrow {
            v.files_open = !v.files_open;
        } else {
            v.files_hidden = !v.files_hidden;
        }
    }
    if search {
        (v.files_hidden, v.files_open) = (false, true);
        v.focus_search = true;
    }
    if undo {
        app.undo();
    }
    if redo {
        app.redo();
    }
    if space && (app.ui.page != Page::Songs || app.ui.open.is_some()) {
        toggle_play(app, v);
    }
    if shift_space && app.ui.page != Page::Stage {
        app.engine.play();
    }
    if home && app.ui.page != Page::Stage {
        app.engine.seek(0.0);
        v.start = 0.0;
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
        stop(app, v);
        return;
    }
    if app.ui.page != Page::Stage {
        let from = match v.play_from {
            songs::PlayFrom::Playhead => timeline::floor(&v.tl, &songs::tempo_map(app), app.engine.shared().beat()),
            songs::PlayFrom::Selection => v.picked.unwrap_or(0.0),
            songs::PlayFrom::LastStart => v.start,
        };
        app.engine.seek(from);
    }
    app.engine.play();
}

/// Stops; playing from the last start, the playhead goes back there.
pub(crate) fn stop(app: &mut App, v: &View) {
    app.engine.stop();
    if app.ui.page != Page::Stage && v.play_from == songs::PlayFrom::LastStart {
        app.engine.seek(v.start);
    }
}

/// What keeps a song from playing as written, if anything.
pub(crate) fn song_problem(app: &App, name: &str) -> Option<&'static str> {
    app.song_problem(name)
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

fn top_bar(ui: &mut Ui, app: &mut App, round: u8, frameless: bool) {
    let frame = Frame::new().fill(theme::header()).corner_radius(window::top(round));
    egui::Panel::top("top").exact_size(56.0).resizable(false).show_separator_line(false).frame(frame).show(ui, |ui| {
        let full = ui.max_rect();
        if frameless {
            let bar = ui.interact(full, ui.scope_id().with("move"), Sense::click_and_drag());
            window::drag(ui, &bar);
        }
        let p = ui.painter();
        // In dark mode the bar and the page share a color: a rule between them.
        if !theme::light() {
            p.hline(full.x_range(), full.bottom() - 0.5, egui::Stroke::new(1.0, theme::edge()));
        }
        let logo = Rect::from_min_size(pos2(full.left() + 18.0, full.center().y - 14.0), Vec2::splat(28.0));
        icons::logo(p, logo);
        let (y, name) = (full.center().y, brand::SHORT);
        theme::text(p, pos2(logo.right() + 10.0, y), Align2::LEFT_CENTER, name, 16.0, 700.0, theme::on_header());
        let rest = Rect::from_min_max(pos2(full.left() + 160.0, full.top()), pos2(full.right() - 10.0, full.bottom()));
        widgets::region(ui, rest, |ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if frameless {
                    window::controls(ui);
                }
                ui.spacing_mut().item_spacing.x = 10.0;
                if widgets::primary(ui, None, "Go live").on_hover_text("Stage mode: big, simple, hands-off").clicked() {
                    app.set_page(Page::Stage);
                }
                let problems = app.health().problems().count();
                if status_link(ui, problems).clicked() {
                    app.set_page(Page::Home);
                }
                light_switch(ui, app, true);
                if app.is_dirty() {
                    ui.label(theme::t("Saving…", 12.5, 400.0).color(theme::on_header_muted()));
                }
            });
        });
    });
}

/// The moon in light mode, the sun in dark mode: switches between them. `header`: it sits on the
/// top bar, charcoal in both modes.
pub(crate) fn light_switch(ui: &mut Ui, app: &mut App, header: bool) {
    let light = app.settings.light;
    let size = if header { 36.0 } else { 40.0 };
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let p = ui.painter();
    let (hover, rest, lit) = if header {
        (theme::header_hover(), theme::on_header_muted(), theme::on_header())
    } else {
        (theme::nav_hover(), theme::text2(), theme::text1())
    };
    if resp.hovered() {
        p.circle_filled(rect.center(), size / 2.0, hover);
    }
    let icon = if light { Icon::Moon } else { Icon::Sun };
    let color = if resp.hovered() { lit } else { rest };
    icons::paint(p, Rect::from_center_size(rect.center(), Vec2::splat(18.0)), icon, color);
    let label = if light { "Dark mode" } else { "Light mode" };
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
        app.settings.light = !light;
        app.save_settings();
    }
}

/// "2 to fix" with a red light, or "Ready" with a green one.
fn status_link(ui: &mut Ui, problems: usize) -> egui::Response {
    let text = if problems == 0 { "Ready".to_string() } else { format!("{problems} to fix") };
    let g = theme::galley(ui.painter(), &text, 13.5, 500.0, 200.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(g.size().x + 40.0, 36.0), Sense::click());
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(rect, 8.0, theme::header_hover());
    }
    // Brighter than `ready` and `problem`: the bar is charcoal in light mode too.
    let dot = if problems == 0 { theme::pick(0x61DA92, 0x4ADE80) } else { theme::pick(0xF66C6D, 0xF05252) };
    p.circle_filled(pos2(rect.left() + 16.0, rect.center().y), 4.0, dot);
    p.galley(pos2(rect.left() + 28.0, rect.center().y - g.size().y / 2.0), g, theme::on_header());
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Open the soundcheck")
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

/// The sections as icons: what the sidebar becomes in a narrow window.
fn rail(ui: &mut Ui, app: &mut App) {
    ui.spacing_mut().item_spacing.y = 6.0;
    let problems = app.health().problems().count();
    let mut item = |ui: &mut Ui, page: Page, icon: Icon| {
        let (rect, resp) = ui.allocate_exact_size(Vec2::splat(48.0), Sense::click());
        let on = app.ui.page == page;
        let p = ui.painter();
        if on || resp.hovered() {
            p.rect_filled(rect, 12.0, if on { theme::hover() } else { theme::nav_hover() });
        }
        let r = Rect::from_center_size(rect.center(), Vec2::splat(22.0));
        icons::paint(p, r, icon, if on { theme::accent() } else { theme::text2() });
        if page == Page::Home && problems > 0 {
            p.circle_filled(rect.right_top() + vec2(-11.0, 11.0), 4.0, theme::problem());
        }
        if page == Page::Songs && !on && playing(app) {
            let r = Rect::from_center_size(rect.right_bottom() + vec2(-11.0, -11.0), Vec2::splat(11.0));
            icons::paint(p, r, Icon::Play, theme::accent());
        }
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Link, true, on, page.label()));
        if resp.clicked() {
            app.set_page(page);
        }
    };
    for (page, icon) in [
        (Page::Home, Icon::Soundcheck),
        (Page::Instruments, Icon::Keyboard),
        (Page::Songs, Icon::Song),
        (Page::Setlists, Icon::List),
        (Page::Surfaces, Icon::Surface),
    ] {
        item(ui, page, icon);
    }
    ui.with_layout(Layout::bottom_up(Align::Min), |ui| item(ui, Page::Settings, Icon::Settings));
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
        p.rect_filled(rect, 10.0, if on { theme::card() } else { theme::nav_hover() });
    }
    let fg = if on || hot { theme::text1() } else { theme::text2() };
    let icon_rect = Rect::from_min_size(pos2(rect.left() + 12.0, rect.center().y - 10.0), Vec2::splat(20.0));
    icons::paint(p, icon_rect, icon, if on { theme::accent() } else { fg });
    let weight = if on { 600.0 } else { 550.0 };
    theme::text(p, pos2(rect.left() + 44.0, rect.center().y), Align2::LEFT_CENTER, page.label(), 14.0, weight, fg);
    // A song keeps playing while you're elsewhere: Songs says so instead of its count.
    if problems > 0 {
        widgets::badge(p, pos2(rect.right() - 22.0, rect.center().y), problems);
    } else if page == Page::Songs && !on && playing(app) {
        let r = Rect::from_center_size(pos2(rect.right() - 18.0, rect.center().y), Vec2::splat(12.0));
        icons::paint(p, r, Icon::Play, theme::accent());
    } else if let Some(n) = count {
        let pos = pos2(rect.right() - 12.0, rect.center().y);
        theme::text(p, pos, Align2::RIGHT_CENTER, &n.to_string(), 12.0, 400.0, theme::text3());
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
    let label = theme::text(p, pos2(rect.left() + 12.0, y), Align2::LEFT_CENTER, "CPU", 12.0, 400.0, theme::text3());
    let pct = format!("{:.0}%", load * 100.0);
    let value = theme::text(p, pos2(rect.right() - 12.0, y), Align2::RIGHT_CENTER, &pct, 12.0, 400.0, theme::text3());
    let bar = Rect::from_min_max(pos2(label.right() + 10.0, y - 2.0), pos2(value.left() - 10.0, y + 2.0));
    p.rect_filled(bar, 2.0, theme::card());
    let color = if load > 0.85 {
        theme::problem()
    } else if load > 0.6 {
        theme::accent()
    } else {
        theme::ready()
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
            include_str!("actions.rs"),
            include_str!("audio.rs"),
            include_str!("blocks.rs"),
            include_str!("browser.rs"),
            include_str!("chain.rs"),
            include_str!("home.rs"),
            include_str!("icons.rs"),
            include_str!("instruments.rs"),
            include_str!("menus.rs"),
            include_str!("meters.rs"),
            include_str!("midi.rs"),
            include_str!("setlists.rs"),
            include_str!("settings.rs"),
            include_str!("songs.rs"),
            include_str!("stage.rs"),
            include_str!("surfaces.rs"),
            include_str!("tempo.rs"),
            include_str!("theme.rs"),
            include_str!("timeline.rs"),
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
