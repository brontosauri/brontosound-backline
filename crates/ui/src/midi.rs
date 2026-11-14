//! The MIDI clip editor, like Ableton's clip view: settings on the left, notes on the right,
//! velocities under the notes. Drum patches show a named row per drum, others piano keys.

use crate::actions::{self, Cmd};
use crate::blocks::{self, setting, signed};
use crate::icons::Icon;
use crate::menus::{Menu, Row, item};
use crate::timeline::Pane;
use crate::widgets::{self, Look};
use crate::{View, songs, theme};
use backline_app::App;
use backline_engine::notes::{self, Quantize};
use backline_model::{Block, BlockKind, MidiBlock, Note, TempoMap, bar_len};
use egui::{
    Align, Align2, Color32, CursorIcon, Key, Layout, Modifiers, Painter, PointerButton, Pos2, Rect, Sense, Stroke,
    StrokeKind, Ui, pos2, vec2,
};

const KEYS: f32 = 44.0;
const NAMES: f32 = 96.0;
const VELOCITY: f32 = 64.0;
const RULER: f32 = 24.0;
const TOOLS: f32 = 48.0;
/// The settings column.
const SIDE: f32 = 236.0;
/// Seconds a note clicked rings on.
const HEARD: f64 = 0.25;
/// The least height the editor needs: tools, ruler, a few rows of notes, velocities.
pub(crate) const LEAST: f32 = TOOLS + RULER + 2.0 + 96.0 + VELOCITY;
/// Zoom over the whole clip across.
const MAX_ZOOM: f32 = 64.0;

/// A drag in the note grid.
enum Drag {
    Move {
        origin: Pos2,
        base: Vec<Note>,
        moved: Vec<usize>,
        /// The note the pointer holds, as it was.
        held: Option<Note>,
    },
    Length {
        origin: Pos2,
        base: Vec<Note>,
    },
    Velocity {
        origin: Pos2,
        base: Vec<Note>,
    },
    Rect {
        origin: Pos2,
        base: Vec<usize>,
    },
    Paint {
        pitch: u8,
        last: f64,
    },
    Stem {
        origin: Pos2,
        base: Vec<Note>,
    },
    /// Draw: dragging across the stems draws a line of velocities.
    Line,
    /// The middle button scrolls.
    Pan {
        last: Pos2,
    },
    /// Across the ruler: a time selection from `from`.
    Ruler {
        from: f64,
    },
}

/// What the editor does to the notes or the time selected, from keys or its menu.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Edit {
    Cut,
    Copy,
    Paste,
    Delete,
    /// The block, at the time selection's edges, else at the playhead.
    Split,
    SelectAll,
}

/// The clip being edited and where the song plays it.
struct Clip {
    /// The block's index in its timeline.
    i: usize,
    file: String,
    at: f64,
    offset: f64,
    /// Beats the block lasts.
    len: f64,
    /// Beats a pass lasts, when it loops.
    period: Option<f64>,
    /// Beats the editor shows: what plays and every note.
    view: f64,
}

impl Clip {
    fn new(app: &mut App, i: usize, m: &MidiBlock, at: f64, len: f64, offset: f64, map: &TempoMap) -> Self {
        let period = m.looped.then(|| period(app, m, map, at));
        let bar = bar_len(map.sig_at(at));
        let own = (app.midi_beats(&m.file) / bar).ceil().max(1.0) * bar;
        let mut c = Clip { i, file: m.file.clone(), at, offset, len: len.max(0.25), period, view: 0.0 };
        c.view = own.max(c.active().1);
        c
    }

    /// What of the clip plays: the loop, or from the offset as long as the block lasts.
    fn active(&self) -> (f64, f64) {
        match self.period {
            Some(p) => (0.0, p.max(0.25)),
            None => (self.offset, self.offset + self.len),
        }
    }

    /// The song's beat where beat `c` of the clip first plays.
    fn song_beat(&self, c: f64) -> f64 {
        let d = c - self.offset;
        (self.at + self.period.filter(|p| *p > 0.0).map_or(d, |p| d.rem_euclid(p))).max(0.0)
    }

    /// The beat of the clip playing at the song's `beat`, while the block plays.
    fn clip_beat(&self, beat: f64) -> Option<f64> {
        let c = self.offset + beat - self.at;
        (beat >= self.at && beat < self.at + self.len)
            .then(|| self.period.filter(|p| *p > 0.0).map_or(c, |p| c.rem_euclid(p)))
    }
}

/// Where a clip's notes go to be heard.
struct Voice {
    key: String,
    transpose: i8,
}

/// A note the editor is sounding. It ends `tail` seconds after the pointer lifts.
struct Heard {
    key: String,
    channel: u8,
    /// Sent, with the clip's transpose.
    pitch: u8,
    /// As written.
    note: u8,
    tail: f64,
    until: f64,
}

pub(crate) struct MidiView {
    /// The clip the rest belongs to.
    file: String,
    sel: Vec<usize>,
    draw: bool,
    grid: f64,
    fold: bool,
    quantize: Quantize,
    /// Which small panel is open over the notes.
    pop: Option<Pop>,
    humanize: f32,
    /// Velocity Tools sets.
    velocity: u8,
    /// Scroll: pixels down the rows; pixels along the clip; zoom over fit-to-width.
    y: f32,
    x: f32,
    zoom: f32,
    drag: Option<Drag>,
    /// Where the pointer last was: a lifted finger is nowhere on its last frame.
    last: Option<Pos2>,
    /// Notes copied, from where the copy starts. They stay as other clips open.
    copied: Vec<Note>,
    /// The time selection, in beats of the clip.
    range: Option<(f64, f64)>,
    /// The block the view was last fitted to: one picked anew shows what of its clip plays.
    fitted: Option<(Option<String>, usize)>,
    /// Makes each Humanize different.
    seed: u64,
    /// Clicking, adding or moving a note plays it.
    audition: bool,
    heard: Option<Heard>,
}

#[derive(Clone, Copy, PartialEq)]
enum Pop {
    Quantize,
    Humanize,
}

impl Default for MidiView {
    fn default() -> Self {
        Self {
            file: String::new(),
            sel: Vec::new(),
            draw: false,
            grid: 0.25,
            fold: true,
            quantize: Quantize::default(),
            pop: None,
            humanize: 0.3,
            velocity: 100,
            y: 0.0,
            x: 0.0,
            zoom: 1.0,
            drag: None,
            last: None,
            copied: Vec::new(),
            range: None,
            fitted: None,
            seed: 1,
            audition: true,
            heard: None,
        }
    }
}

impl MidiView {
    /// The pitch the editor is sounding, as written.
    #[cfg(test)]
    pub(crate) fn heard(&self) -> Option<u8> {
        self.heard.as_ref().map(|h| h.note)
    }

    #[cfg(test)]
    pub(crate) fn range(&self) -> Option<(f64, f64)> {
        self.range
    }

    /// Zoom and scroll along the clip.
    #[cfg(test)]
    pub(crate) fn view(&self) -> (f32, f32) {
        (self.zoom, self.x)
    }
}

/// Plays `n` through the clip's patch, in place of the note before it.
fn hear(ui: &Ui, app: &App, v: &mut View, voice: &Voice, n: &Note, tail: f64) {
    release(app, v);
    let pitch = (i32::from(n.pitch) + i32::from(voice.transpose)).clamp(0, 127) as u8;
    let channel = n.channel & 0x0f;
    app.engine.midi(&voice.key, [0x90 | channel, pitch, n.velocity.clamp(1, 127)]);
    let until = ui.input(|i| i.time) + tail;
    v.midi.heard = Some(Heard { key: voice.key.clone(), channel, pitch, note: n.pitch, tail, until });
}

fn release(app: &App, v: &mut View) {
    if let Some(h) = v.midi.heard.take() {
        app.engine.midi(&h.key, [0x80 | h.channel, h.pitch, 0]);
    }
}

/// Ends the note the editor is sounding once the pointer lifted, whatever is on screen by then
/// (call once per frame).
pub(crate) fn tick(ctx: &egui::Context, app: &App, v: &mut View) {
    let Some(h) = &mut v.midi.heard else { return };
    let (now, down) = ctx.input(|i| (i.time, i.pointer.any_down()));
    if down {
        h.until = now + h.tail;
    } else if now >= h.until {
        release(app, v);
    } else {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(h.until - now));
    }
}

/// The notes of a clip, in the document from here on.
pub(crate) fn notes_of(app: &mut App, rel: &str) -> Vec<Note> {
    app.open_notes(rel)
}

/// How long a loop of `m` is.
pub(crate) fn period(app: &mut App, m: &MidiBlock, map: &TempoMap, at: f64) -> f64 {
    if m.loop_len > 0.0 {
        return m.loop_len;
    }
    let bar = bar_len(map.sig_at(at));
    (app.midi_beats(&m.file) / bar).ceil().max(1.0) * bar
}

/// How the note area is laid out.
struct Grid {
    rect: Rect,
    px: f32,
    x: f32,
    y: f32,
    row: f32,
    /// One row per pitch, top first. Empty: piano, a row for every note.
    rows: Vec<u8>,
}

impl Grid {
    fn at(&self, beat: f64) -> f32 {
        self.rect.left() + beat as f32 * self.px - self.x
    }

    fn beat(&self, x: f32) -> f64 {
        f64::from((x - self.rect.left() + self.x) / self.px).max(0.0)
    }

    fn top(&self, pitch: u8) -> Option<f32> {
        let k = if self.rows.is_empty() {
            127usize.saturating_sub(usize::from(pitch))
        } else {
            self.rows.iter().position(|p| *p == pitch)?
        };
        Some(self.rect.top() + k as f32 * self.row - self.y)
    }

    fn pitch(&self, y: f32) -> u8 {
        let k = ((y - self.rect.top() + self.y) / self.row).floor().max(0.0) as usize;
        if self.rows.is_empty() {
            127usize.saturating_sub(k) as u8
        } else {
            self.rows.get(k).or(self.rows.last()).copied().unwrap_or(60)
        }
    }

    fn note_rect(&self, n: &Note) -> Option<Rect> {
        let top = self.top(n.pitch)?;
        let (px, py) = if self.rows.is_empty() { (1.0, 1.0) } else { (3.0, 4.0) };
        let x = self.at(n.start);
        let size = vec2((n.len as f32 * self.px - 2.0 * px).max(4.0), self.row - 2.0 * py);
        Some(Rect::from_min_size(pos2(x + px, top + py), size))
    }
}

/// General MIDI drum names, short.
fn drum(n: u8) -> Option<&'static str> {
    Some(match n {
        35 | 36 => "Kick",
        37 => "Side stick",
        38 | 40 => "Snare",
        39 => "Clap",
        42 => "Closed hat",
        44 => "Pedal hat",
        46 => "Open hat",
        41 | 43 | 45 => "Low tom",
        47 | 48 | 50 => "High tom",
        49 | 57 => "Crash",
        51 | 59 => "Ride",
        56 => "Cowbell",
        _ => return None,
    })
}

fn is_drums(app: &App, m: &MidiBlock) -> bool {
    m.patch.as_ref().and_then(|p| app.project.presets.get(p)).is_some_and(|p| p.drums)
}

/// Sets `file`'s notes.
fn set(app: &mut App, file: &str, list: Vec<Note>) {
    set_as(app, file, list, "Edit notes");
}

/// `label`: the undo step; edits with another one don't merge into it.
fn set_as(app: &mut App, file: &str, list: Vec<Note>, label: &'static str) {
    app.project.notes.insert(file.to_string(), list);
    app.commit(label);
}

/// The notes an edit applies to: what's selected, else all.
fn targets(v: &View, n: usize) -> Vec<usize> {
    if v.midi.sel.is_empty() { (0..n).collect() } else { v.midi.sel.clone() }
}

/// Runs `f` on the targets alone.
fn on_targets(app: &mut App, v: &View, file: &str, list: &[Note], f: impl FnOnce(&mut [Note])) {
    let which = targets(v, list.len());
    let mut part: Vec<Note> = which.iter().filter_map(|i| list.get(*i).copied()).collect();
    f(&mut part);
    let mut out = list.to_vec();
    for (i, n) in which.iter().zip(part) {
        if let Some(x) = out.get_mut(*i) {
            *x = n;
        }
    }
    set(app, file, out);
}

/// Clip settings on the left, notes on the right. In a low panel, just the settings in a row.
pub(crate) fn editor(ui: &mut Ui, app: &mut App, v: &mut View, b: &mut Block, i: usize, height: f32) {
    let map = songs::tempo_map(app);
    let at = b.at;
    let len = b.len;
    let BlockKind::Midi(m) = &mut b.kind else { return };
    if v.midi.file != m.file {
        release(app, v);
        let copied = std::mem::take(&mut v.midi.copied);
        let keep = &v.midi;
        let (quantize, grid, draw, audition) = (keep.quantize, keep.grid, keep.draw, keep.audition);
        v.midi = MidiView { quantize, grid, draw, audition, copied, ..Default::default() };
        v.midi.file.clone_from(&m.file);
        let list = notes_of(app, &m.file);
        let middle = list.iter().map(|n| f32::from(n.pitch)).sum::<f32>() / list.len().max(1) as f32;
        v.midi.y = (127.0 - if list.is_empty() { 60.0 } else { middle }) * 12.0 - 90.0;
    }
    if ui.available_width() < 560.0 {
        egui::ScrollArea::horizontal().id_salt("midi_row").show(ui, |ui| {
            egui::Frame::new().inner_margin(egui::Margin::symmetric(16, 12)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    widgets::label(ui, "Plays through");
                    blocks::patch_pick(ui, app, true, &mut m.patch, 170.0);
                    ui.add_space(12.0);
                    widgets::label(ui, "Loop");
                    widgets::switch(ui, &mut m.looped, "Loop");
                    ui.add_space(12.0);
                    widgets::label(ui, "Transpose");
                    let text = signed(i32::from(m.transpose), "");
                    m.transpose = widgets::whole(ui, m.transpose.into(), 1, -48..=48, &text, 112.0) as i8;
                });
            });
        });
        return;
    }
    let area = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), height));
    ui.allocate_rect(area, Sense::hover());
    let side = Rect::from_min_size(area.min, vec2(SIDE, area.height()));
    let main = Rect::from_min_max(pos2(side.right() + 1.0, area.top()), area.max);
    ui.painter().rect_filled(
        Rect::from_min_size(pos2(side.right(), area.top()), vec2(1.0, area.height())),
        0.0,
        theme::edge(),
    );
    widgets::region(ui, side.shrink2(vec2(16.0, 14.0)), |ui| {
        ui.spacing_mut().item_spacing.y = 12.0;
        egui::ScrollArea::vertical().id_salt("midi_side").auto_shrink([false, false]).show(ui, |ui| {
            blocks::plays_through(ui, app, v, true, &mut m.patch, &mut m.output, SIDE - 32.0);
            let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
            ui.painter().rect_filled(line, 0.0, theme::edge());
            settings(ui, app, m, &map, at);
        });
    });
    let clip = Clip::new(app, i, m, at, len, b.offset, &map);
    widgets::region(ui, main, |ui| panel(ui, app, v, m, main, &map, &clip));
}

/// Loop, its length, Transpose.
fn settings(ui: &mut Ui, app: &mut App, m: &mut MidiBlock, map: &TempoMap, at: f64) {
    ui.vertical(|ui| {
        setting(ui, "Loop", |ui| _ = widgets::switch(ui, &mut m.looped, "Loop"));
        if m.looped {
            let bar = bar_len(map.sig_at(at));
            let bars = (period(app, m, map, at) / bar).round().max(1.0);
            setting(ui, "Loop length", |ui| {
                let text = if bars == 1.0 { "1 bar".to_string() } else { format!("{bars:.0} bars") };
                let d = widgets::whole(ui, bars as i32, 1, 1..=9999, &text, 112.0) - bars as i32;
                if d != 0 {
                    m.loop_len = (bars + f64::from(d)).max(1.0) * bar;
                }
            });
        }
        setting(ui, "Transpose", |ui| {
            let text = signed(i32::from(m.transpose), "");
            m.transpose = widgets::whole(ui, m.transpose.into(), 1, -48..=48, &text, 112.0) as i8;
        });
    });
}

fn tools(ui: &mut Ui, app: &mut App, v: &mut View, file: &str, list: &[Note], drums: bool) {
    ui.spacing_mut().item_spacing.x = 8.0;
    let look = if v.midi.draw { Look::Raised } else { Look::Ghost };
    if widgets::button(ui, look, Some(Icon::Draw), "Draw", 30.0).clicked() {
        v.midi.draw = !v.midi.draw;
    }
    let color = if v.midi.audition { theme::accent() } else { theme::text3() };
    if widgets::icon_button_sized(ui, Icon::Headphones, "Preview", 30.0, color).clicked() {
        v.midi.audition = !v.midi.audition;
    }
    widgets::label(ui, "Grid");
    let grids = [(1.0, "1/4"), (0.5, "1/8"), (0.25, "1/16"), (0.125, "1/32")];
    let options: Vec<(u8, String)> = grids.iter().enumerate().map(|(i, g)| (i as u8, g.1.to_string())).collect();
    let mut i = grids.iter().position(|g| g.0 == v.midi.grid).unwrap_or(2) as u8;
    if widgets::choose(ui, "note_grid", &mut i, &options, 84.0) {
        v.midi.grid = grids.get(usize::from(i)).map_or(0.25, |g| g.0);
    }
    if widgets::button(ui, Look::Secondary, None, "Quantize", 30.0).clicked() {
        quantize(app, v, file, list);
    }
    ui.add_space(-7.0);
    if widgets::icon_button_sized(ui, Icon::Down, "Quantize settings", 30.0, theme::text2()).clicked() {
        v.midi.pop = if v.midi.pop == Some(Pop::Quantize) { None } else { Some(Pop::Quantize) };
    }
    if widgets::button(ui, Look::Secondary, None, "Humanize", 30.0).clicked() {
        v.midi.pop = if v.midi.pop == Some(Pop::Humanize) { None } else { Some(Pop::Humanize) };
    }
    let r = widgets::button(ui, Look::Secondary, None, "Tools", 30.0);
    // It stays open for its number box, so its actions close it.
    let stays = egui::PopupCloseBehavior::CloseOnClickOutside;
    egui::Popup::menu(&r).width(200.0).close_behavior(stays).show(|ui| {
        if widgets::action(ui, Icon::Right, "Legato").clicked() {
            on_targets(app, v, file, list, notes::legato);
            ui.close();
        }
        if widgets::action(ui, Icon::Left, "Reverse").clicked() {
            on_targets(app, v, file, list, notes::reverse);
            ui.close();
        }
        if widgets::action(ui, Icon::Up, "Invert").clicked() {
            on_targets(app, v, file, list, notes::invert);
            ui.close();
        }
        ui.separator();
        let (text, width) = (v.midi.velocity.to_string(), ui.available_width());
        v.midi.velocity = widgets::whole(ui, v.midi.velocity.into(), 1, 1..=127, &text, width) as u8;
        if widgets::action(ui, Icon::Check, "Set velocity").clicked() {
            let velocity = v.midi.velocity;
            on_targets(app, v, file, list, |n| notes::set_velocity(n, velocity));
            ui.close();
        }
        if widgets::action(ui, Icon::Refresh, "Randomize velocity").clicked() {
            v.midi.seed += 1;
            let seed = v.midi.seed;
            on_targets(app, v, file, list, |n| notes::randomize_velocity(n, 24, seed));
            ui.close();
        }
    });
    if drums {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let look = if v.midi.fold { Look::Raised } else { Look::Secondary };
            if widgets::button(ui, look, None, "Fold", 30.0).clicked() {
                v.midi.fold = !v.midi.fold;
            }
        });
    }
}

fn quantize(app: &mut App, v: &View, file: &str, list: &[Note]) {
    let q = v.midi.quantize;
    on_targets(app, v, file, list, |n| notes::quantize(n, &q));
}

/// A number box of an amount 0..1, as a percentage.
fn percent(ui: &mut Ui, amount: f32) -> f32 {
    let mut x = f64::from(amount) * 100.0;
    let text = format!("{x:.0}%");
    if widgets::number(ui, &mut x, 5.0, 0.0..=100.0, &text, 110.0) { x as f32 / 100.0 } else { amount }
}

/// The settings of Quantize or Humanize, over the notes.
fn pop(ui: &Ui, app: &mut App, v: &mut View, file: &str, list: &[Note], at: Pos2) {
    let Some(which) = v.midi.pop else { return };
    let count = targets(v, list.len()).len();
    let unit = if count == 1 { "note" } else { "notes" };
    let mut go = false;
    let shown = egui::Area::new(egui::Id::unique("midi_pop"))
        .order(egui::Order::Foreground)
        .fixed_pos(at)
        .constrain(true)
        .show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).inner_margin(egui::Margin::symmetric(14, 12)).show(ui, |ui| {
                ui.set_width(242.0);
                ui.spacing_mut().item_spacing.y = 8.0;
                match which {
                    Pop::Quantize => {
                        ui.label(theme::t("Quantize", 14.0, 600.0));
                        let grids = [(1.0, "1/4"), (0.5, "1/8"), (0.25, "1/16"), (0.125, "1/32")];
                        let options: Vec<(u8, String)> =
                            grids.iter().enumerate().map(|(i, g)| (i as u8, g.1.to_string())).collect();
                        let mut i = grids.iter().position(|g| g.0 == v.midi.quantize.grid).unwrap_or(2) as u8;
                        setting(ui, "Grid", |ui| {
                            if widgets::choose(ui, "quantize_grid", &mut i, &options, 110.0) {
                                v.midi.quantize.grid = grids.get(usize::from(i)).map_or(0.25, |g| g.0);
                            }
                        });
                        let q = &mut v.midi.quantize;
                        setting(ui, "Amount", |ui| {
                            q.amount = percent(ui, q.amount);
                        });
                        setting(ui, "Note starts", |ui| _ = widgets::switch(ui, &mut q.starts, "Note starts"));
                        setting(ui, "Note ends", |ui| _ = widgets::switch(ui, &mut q.ends, "Note ends"));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            go = widgets::button(ui, Look::Raised, None, &format!("Quantize {count} {unit}"), 30.0)
                                .clicked();
                        });
                    }
                    Pop::Humanize => {
                        ui.label(theme::t("Humanize", 14.0, 600.0));
                        setting(ui, "Amount", |ui| {
                            v.midi.humanize = percent(ui, v.midi.humanize);
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            go = widgets::button(ui, Look::Raised, None, &format!("Humanize {count} {unit}"), 30.0)
                                .clicked();
                        });
                    }
                }
            });
        });
    if go {
        v.midi.pop = None;
        match which {
            Pop::Quantize => quantize(app, v, file, list),
            Pop::Humanize => {
                v.midi.seed += 1;
                let (amount, seed) = (v.midi.humanize, v.midi.seed);
                on_targets(app, v, file, list, |n| notes::humanize(n, amount, seed));
            }
        }
    } else if ui.input(|i| i.pointer.any_pressed())
        && !shown.response.contains_pointer()
        && !ui.rect_contains_pointer(Rect::NOTHING)
    {
        let top = shown.response.rect;
        if !ui.input(|i| i.pointer.interact_pos()).is_some_and(|p| top.contains(p) || p.y < top.top() - 40.0) {
            v.midi.pop = None;
        }
    }
}

/// Tools, the ruler, the notes and the velocities. What of the clip doesn't play is dimmed.
fn panel(ui: &mut Ui, app: &mut App, v: &mut View, m: &MidiBlock, rect: Rect, map: &TempoMap, c: &Clip) {
    let (at, view) = (c.at, c.view);
    let file = m.file.clone();
    let list = notes_of(app, &file);
    v.midi.sel.retain(|i| *i < list.len());
    let drums = is_drums(app, m);
    let bar = rect.top() + TOOLS;
    let tool_rect = Rect::from_min_max(pos2(rect.left() + 12.0, rect.top()), pos2(rect.right() - 12.0, bar));
    widgets::region(ui, tool_rect, |ui| {
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ui.set_height(TOOLS);
            tools(ui, app, v, &file, &list, drums);
        });
    });
    let line = |ui: &Ui, y: f32| {
        ui.painter().rect_filled(Rect::from_min_size(pos2(rect.left(), y), vec2(rect.width(), 1.0)), 0.0, theme::edge())
    };
    line(ui, bar);
    let side = if drums { NAMES } else { KEYS };
    let ruler = Rect::from_min_max(pos2(rect.left() + side, bar + 1.0), pos2(rect.right(), bar + 1.0 + RULER));
    line(ui, ruler.bottom());
    let body =
        Rect::from_min_max(pos2(ruler.left(), ruler.bottom() + 1.0), pos2(rect.right(), rect.bottom() - VELOCITY));
    let vel = Rect::from_min_max(pos2(rect.left(), body.bottom()), rect.max);
    let mut rows: Vec<u8> = Vec::new();
    if drums {
        if v.midi.fold {
            rows = list.iter().map(|n| n.pitch).collect();
            rows.sort_unstable_by(|a, b| b.cmp(a));
            rows.dedup();
            if rows.is_empty() {
                rows = vec![42, 38, 36];
            }
        } else {
            rows = (35..=81).rev().collect();
        }
    }
    let row = if drums { 28.0 } else { 12.0 };
    let total = if drums { rows.len() as f32 * row } else { 128.0 * row };
    v.midi.y = v.midi.y.clamp(0.0, (total - body.height()).max(0.0));
    let width = body.width();
    let active = c.active();
    // A block picked anew: what of its clip plays fills the width.
    let me = (app.ui.scene.clone(), c.i);
    if v.midi.fitted.as_ref() != Some(&me) {
        v.midi.fitted = Some(me);
        v.midi.range = None;
        v.midi.zoom = (view / (active.1 - active.0).max(0.25)).clamp(1.0, f64::from(MAX_ZOOM)) as f32;
        v.midi.x = active.0 as f32 * width / view.max(0.25) as f32 * v.midi.zoom;
    }
    let px = width / view.max(0.25) as f32 * v.midi.zoom;
    v.midi.x = v.midi.x.clamp(0.0, (px * view as f32 - width).max(0.0));
    let g = Grid { rect: body, px, x: v.midi.x, y: v.midi.y, row, rows };
    let id = ui.scope_id().with("notes");
    let resp = ui.interact(body, id, Sense::click_and_drag());
    let stems = ui.interact(vel, id.with("vel"), Sense::click_and_drag());
    let names = Rect::from_min_max(pos2(rect.left(), body.top()), pos2(body.left(), body.bottom()));
    let keyboard = ui.interact(names, id.with("keys"), Sense::click_and_drag());
    let head = ui.interact(ruler, id.with("ruler"), Sense::click_and_drag());
    let all = Rect::from_min_max(pos2(rect.left(), ruler.top()), rect.max);
    let over = [&resp, &stems, &keyboard, &head].iter().any(|r| r.contains_pointer());
    scroll(ui, v, &g, all, over);
    time_ruler(ui, app, v, &head, &g, c);
    if head.is_pointer_button_down_on() {
        v.tl.pane = Pane::Editor;
    }
    paint_ruler(ui.painter(), ruler, &g, map, at, view);
    let voice = Voice { key: backline_engine::clip_key(true, m.patch.as_deref(), &m.output), transpose: m.transpose };
    if keyboard.is_pointer_button_down_on()
        && let Some(y) = ui.input(|i| i.pointer.interact_pos()).map(|at| at.y)
        && v.midi.heard.as_ref().map(|h| h.note) != Some(g.pitch(y))
    {
        let channel = list.first().map_or(0, |n| n.channel);
        hear(ui, app, v, &voice, &Note { start: 0.0, len: 0.0, pitch: g.pitch(y), velocity: 100, channel }, 0.0);
    }
    if resp.is_pointer_button_down_on() || stems.is_pointer_button_down_on() {
        v.tl.pane = Pane::Editor;
    }
    let mut shown = list.clone();
    pointer(ui, app, v, &voice, &resp, &stems, &g, &mut shown, &list, &file, view);
    keys(ui, app, v, c, &list);
    if (resp.secondary_clicked() || head.secondary_clicked())
        && let Some(pos) = ui.ctx().pointer_interact_pos()
    {
        v.tl.pane = Pane::Editor;
        v.menu = Some(menu(v, pos));
    }
    let p = ui.painter().with_clip_rect(body.intersect(ui.clip_rect()));
    paint_rows(&p, &g, view);
    if let Some((a, z)) = v.midi.range {
        let r = Rect::from_x_y_ranges(g.at(a)..=g.at(z), body.y_range());
        p.rect_filled(r, 0.0, theme::accent().gamma_multiply(0.07));
    }
    for (i, n) in shown.iter().enumerate() {
        if let Some(r) = g.note_rect(n) {
            let on = v.midi.sel.contains(&i);
            let c = velocity_color(n.velocity);
            p.rect_filled(r, if drums { 3.0 } else { 2.0 }, c);
            if on {
                p.rect_stroke(r, 3.0, Stroke::new(2.0, theme::accent()), StrokeKind::Outside);
            } else if !drums {
                p.rect_stroke(r, 2.0, Stroke::new(1.0, Color32::from_black_alpha(90)), StrokeKind::Inside);
            }
        }
    }
    if let (Some(Drag::Rect { origin, .. }), Some(at)) = (&v.midi.drag, ui.input(|i| i.pointer.interact_pos())) {
        let r = Rect::from_two_pos(*origin, at);
        p.rect(r, 0.0, theme::accent().gamma_multiply(0.1), Stroke::new(1.0, theme::accent()), StrokeKind::Inside);
    }
    paint_side(ui.painter(), names, &g, drums);
    let lane = Rect::from_min_max(pos2(vel.left() + side, vel.top()), vel.max);
    paint_velocity(&ui.painter().with_clip_rect(vel.intersect(ui.clip_rect())), vel, side, &g, &shown, &v.midi.sel);
    // What doesn't play, dimmed; the time selection's edges over it.
    let q = ui.painter().with_clip_rect(Rect::from_min_max(ruler.min, lane.max).intersect(ui.clip_rect()));
    let dim = theme::field().gamma_multiply(0.67);
    for (a, z) in [(0.0, active.0), (active.1, view.max(active.1) + 1e3)] {
        if z > a {
            for r in [ruler, body, lane] {
                q.rect_filled(Rect::from_x_y_ranges(g.at(a)..=g.at(z), r.y_range()), 0.0, dim);
            }
        }
    }
    if let Some((a, z)) = v.midi.range {
        q.rect_filled(
            Rect::from_x_y_ranges(g.at(a)..=g.at(z), ruler.y_range()),
            0.0,
            theme::accent().gamma_multiply(0.24),
        );
        for x in [g.at(a), g.at(z)] {
            q.line_segment([pos2(x, ruler.top()), pos2(x, body.bottom())], Stroke::new(1.0, theme::accent()));
        }
    }
    // The playhead, when it is inside this clip.
    if let Some(pos) = c.clip_beat(app.engine.shared().beat()) {
        let x = g.at(pos);
        q.rect_filled(
            Rect::from_min_max(pos2(x - 1.0, ruler.top()), pos2(x + 1.0, body.bottom())),
            1.0,
            theme::accent(),
        );
    }
    pop(ui, app, v, &file, &list, pos2(rect.left() + 300.0, bar + 8.0));
}

/// A note's color: paler when softer. Most playing lies between 60 and 110, so that's where it moves.
fn velocity_color(velocity: u8) -> Color32 {
    let t = ((f32::from(velocity) - 60.0) / 50.0).clamp(0.0, 1.0);
    theme::midi().fill.lerp_to_gamma(theme::midi().color, 0.45 + 0.55 * t)
}

/// Wheel: rows; Shift or sideways: along the clip. Ctrl+wheel and pinches zoom around the pointer;
/// two fingers scroll. `over`: the pointer is on the editor, `area`.
fn scroll(ui: &Ui, v: &mut View, g: &Grid, area: Rect, over: bool) {
    let fingers = ui.ctx().multi_touch().is_some_and(|m| area.contains(m.start_pos));
    if let Some(p) = widgets::pinch(ui, area, over) {
        let beat = g.beat(p.at.x);
        let zoom = (v.midi.zoom * p.zoom).clamp(1.0, MAX_ZOOM);
        let px = g.px / v.midi.zoom * zoom;
        v.midi.zoom = zoom;
        v.midi.x = beat as f32 * px - (p.at.x - g.rect.left()) - p.pan.x;
        v.midi.y -= p.pan.y;
        if fingers {
            v.midi.drag = None;
        }
    }
    if !over || fingers {
        return;
    }
    // Ours alone: the panel around doesn't scroll too.
    let d = ui.ctx().input_mut(|i| std::mem::take(&mut i.smooth_scroll_delta));
    if d.x.abs() > d.y.abs() {
        v.midi.x -= d.x;
    } else {
        v.midi.y -= d.y;
    }
}

/// The ruler: a click puts the song's playhead there, a drag selects time.
fn time_ruler(ui: &Ui, app: &mut App, v: &mut View, head: &egui::Response, g: &Grid, c: &Clip) {
    let step = v.midi.grid;
    let snap = |x: f32| ((g.beat(x) / step).round() * step).clamp(0.0, c.view);
    if head.drag_started()
        && let Some(o) = ui.input(|i| i.pointer.press_origin())
    {
        v.midi.drag = Some(Drag::Ruler { from: snap(o.x) });
        v.midi.sel.clear();
    }
    if let (Some(Drag::Ruler { from }), Some(at)) = (&v.midi.drag, ui.input(|i| i.pointer.interact_pos())) {
        let to = snap(at.x);
        v.midi.range = (to != *from).then(|| (from.min(to), from.max(to)));
    }
    if head.clicked()
        && let Some(at) = head.interact_pointer_pos()
    {
        v.midi.range = None;
        let beat = c.song_beat(snap(at.x));
        app.engine.seek(beat);
        v.start = beat;
    }
    if head.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
    }
}

/// The menu of the notes: of the time selection, the notes selected, or the clip.
fn menu(v: &View, pos: Pos2) -> Menu {
    let key = widgets::cmd;
    let paste = item(Icon::Paste, "Paste", Cmd::Notes(Edit::Paste)).key(key("V"));
    let paste = if v.midi.copied.is_empty() { paste.off("Nothing copied yet").row() } else { paste.row() };
    let mut rows = Vec::new();
    if v.midi.range.is_some() || !v.midi.sel.is_empty() {
        rows.push(item(Icon::Cut, "Cut", Cmd::Notes(Edit::Cut)).key(key("X")).row());
        rows.push(item(Icon::Copy, "Copy", Cmd::Notes(Edit::Copy)).key(key("C")).row());
        rows.push(paste);
        rows.push(item(Icon::Trash, "Delete", Cmd::Notes(Edit::Delete)).key("Del").row());
    } else {
        rows.push(paste);
    }
    rows.push(Row::Sep);
    let split = if v.midi.range.is_some() { "Split at edges" } else { "Split at playhead" };
    rows.push(item(Icon::Split, split, Cmd::Notes(Edit::Split)).key(key("E")).row());
    rows.push(item(Icon::All, "Select all", Cmd::Notes(Edit::SelectAll)).key(key("A")).row());
    Menu::new(pos, 230.0, rows)
}

/// Runs `e` on the clip of the block selected.
pub(crate) fn run(app: &mut App, v: &mut View, e: Edit) {
    let Some(i) = app.ui.blocks.first().copied().filter(|_| app.ui.blocks.len() == 1) else { return };
    let Some(b) = actions::timeline(app).and_then(|t| t.blocks.get(i)).cloned() else { return };
    let BlockKind::Midi(m) = &b.kind else { return };
    let map = songs::tempo_map(app);
    let c = Clip::new(app, i, m, b.at, b.len, b.offset, &map);
    let list = notes_of(app, &c.file);
    apply(app, v, &c, &list, e);
}

fn apply(app: &mut App, v: &mut View, c: &Clip, list: &[Note], e: Edit) {
    let range = v.midi.range;
    match e {
        Edit::SelectAll => {
            v.midi.range = None;
            v.midi.sel = (0..list.len()).collect();
        }
        Edit::Copy | Edit::Cut => {
            v.midi.copied = match range {
                Some((a, z)) => notes::slice(list, a, z),
                None => {
                    let picked: Vec<Note> = v.midi.sel.iter().filter_map(|i| list.get(*i).copied()).collect();
                    let from = picked.iter().map(|n| n.start).fold(f64::INFINITY, f64::min);
                    picked.into_iter().map(|n| Note { start: n.start - from, ..n }).collect()
                }
            };
            if e == Edit::Cut {
                clear(app, v, &c.file, list);
            }
        }
        Edit::Delete => clear(app, v, &c.file, list),
        Edit::Paste => {
            if v.midi.copied.is_empty() {
                return;
            }
            // At the time selection, else the playhead in this clip, else after the last note.
            let step = v.midi.grid;
            let playhead = c.clip_beat(app.engine.shared().beat()).map(|b| (b / step + 1e-6).floor() * step);
            let last = list.iter().map(|n| n.start + n.len).fold(0.0, f64::max).min(c.view);
            let at = range.map(|r| r.0).or(playhead).unwrap_or(last);
            let n = list.len();
            let mut out = list.to_vec();
            out.extend(v.midi.copied.iter().map(|x| Note { start: x.start + at, ..*x }));
            v.midi.sel = (n..out.len()).collect();
            v.midi.range = None;
            set_as(app, &c.file, out, "Paste notes");
        }
        Edit::Split => {
            let i = c.i;
            let cuts: Vec<f64> = match range {
                Some((a, z)) => vec![c.song_beat(a), c.song_beat(z)],
                None => vec![app.engine.shared().beat()],
            };
            actions::edit(app, v, "Split", "split", |s, sc| {
                let mut which = vec![i];
                for beat in cuts {
                    let added = s.split(sc, &which, beat);
                    which.extend(added);
                }
            });
            v.midi.range = None;
        }
    }
}

/// Deletes the time selection's notes, cutting those across its edges, else the notes selected.
fn clear(app: &mut App, v: &mut View, file: &str, list: &[Note]) {
    match v.midi.range {
        Some((a, z)) => set_as(app, file, notes::clear(list, a, z), "Delete note"),
        None => remove(app, v, file, list),
    }
}

/// A new note one grid step long, or the note under the pointer gone.
#[allow(clippy::too_many_arguments)]
fn toggle_at(ui: &Ui, app: &mut App, v: &mut View, voice: &Voice, g: &Grid, list: &[Note], file: &str, at: Pos2) {
    let hit = list.iter().position(|n| g.note_rect(n).is_some_and(|r| r.contains(at)));
    let mut out = list.to_vec();
    let label = match hit {
        Some(i) => {
            out.remove(i);
            v.midi.sel.clear();
            "Delete note"
        }
        None => {
            let step = v.midi.grid;
            let start = (g.beat(at.x) / step).floor() * step;
            let channel = list.first().map_or(0, |n| n.channel);
            let note = Note { start, len: step, pitch: g.pitch(at.y), velocity: 100, channel };
            out.push(note);
            v.midi.sel = vec![out.len() - 1];
            if v.midi.audition {
                hear(ui, app, v, voice, &note, HEARD);
            }
            "Add note"
        }
    };
    set_as(app, file, out, label);
}

/// Whether `at` is on the end of note `r` that sets its length. A short note is mostly for moving.
fn on_end(r: Rect, at: Pos2) -> bool {
    at.x > r.right() - (r.width() / 3.0).min(6.0)
}

/// Mouse and fingers on the notes and the stems.
#[allow(clippy::too_many_arguments)]
fn pointer(
    ui: &Ui,
    app: &mut App,
    v: &mut View,
    voice: &Voice,
    resp: &egui::Response,
    stems: &egui::Response,
    g: &Grid,
    shown: &mut Vec<Note>,
    list: &[Note],
    file: &str,
    view: f64,
) {
    let (pos, pressed, released, mods) =
        ui.input(|i| (i.pointer.interact_pos(), i.pointer.primary_pressed(), i.pointer.any_released(), i.modifiers));
    if ui.input(|i| i.pointer.button_pressed(PointerButton::Middle))
        && (resp.contains_pointer() || stems.contains_pointer())
        && let Some(at) = pos
    {
        v.midi.drag = Some(Drag::Pan { last: at });
    }
    let pos = pos.or(v.midi.last.filter(|_| v.midi.drag.is_some()));
    v.midi.last = pos;
    let vel_mod = if cfg!(target_os = "macos") { mods.mac_cmd } else { mods.alt };
    let copy_mod = if cfg!(target_os = "macos") { mods.alt } else { mods.ctrl };
    let hit = |at: Pos2| {
        (0..list.len()).rev().find(|i| list.get(*i).and_then(|n| g.note_rect(n)).is_some_and(|r| r.contains(at)))
    };
    if resp.double_clicked()
        && !v.midi.draw
        && let Some(at) = resp.interact_pointer_pos()
    {
        toggle_at(ui, app, v, voice, g, list, file, at);
        v.midi.drag = None;
        return;
    }
    if pressed
        && resp.contains_pointer()
        && let Some(at) = pos
    {
        v.midi.range = None;
        if v.midi.draw {
            if hit(at).is_none() {
                v.midi.drag = Some(Drag::Paint { pitch: g.pitch(at.y), last: -1.0 });
            } else {
                toggle_at(ui, app, v, voice, g, list, file, at);
            }
        } else if let Some(i) = hit(at) {
            if mods.command && !vel_mod {
                match v.midi.sel.iter().position(|s| *s == i) {
                    Some(k) => _ = v.midi.sel.remove(k),
                    None => v.midi.sel.push(i),
                }
            } else if mods.shift {
                if !v.midi.sel.contains(&i) {
                    v.midi.sel.push(i);
                }
            } else if !v.midi.sel.contains(&i) {
                v.midi.sel = vec![i];
            }
            let at_end = list.get(i).and_then(|n| g.note_rect(n)).is_some_and(|r| on_end(r, at));
            let held = list.get(i).copied();
            if let Some(n) = held.filter(|_| v.midi.audition) {
                hear(ui, app, v, voice, &n, HEARD);
            }
            v.midi.drag = Some(if vel_mod {
                Drag::Velocity { origin: at, base: list.to_vec() }
            } else if at_end {
                Drag::Length { origin: at, base: list.to_vec() }
            } else if copy_mod {
                let mut base = list.to_vec();
                let added: Vec<usize> = (base.len()..base.len() + v.midi.sel.len()).collect();
                base.extend(v.midi.sel.iter().filter_map(|k| list.get(*k).copied()));
                v.midi.sel.clone_from(&added);
                Drag::Move { origin: at, base, moved: added, held }
            } else {
                Drag::Move { origin: at, base: list.to_vec(), moved: v.midi.sel.clone(), held }
            });
        } else {
            let base = if mods.command || mods.shift { v.midi.sel.clone() } else { Vec::new() };
            if base.is_empty() {
                v.midi.sel.clear();
            }
            v.midi.drag = Some(Drag::Rect { origin: at, base });
        }
    }
    if pressed && stems.contains_pointer() && v.midi.draw {
        v.midi.drag = Some(Drag::Line);
    } else if pressed
        && stems.contains_pointer()
        && let Some(at) = pos
    {
        let near = list
            .iter()
            .enumerate()
            .map(|(i, n)| (i, (g.at(n.start) - at.x).abs()))
            .filter(|(_, d)| *d < 10.0)
            .min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((i, _)) = near {
            if !v.midi.sel.contains(&i) {
                v.midi.sel = vec![i];
            }
            v.midi.drag = Some(Drag::Stem { origin: at, base: list.to_vec() });
        }
    }
    let step = v.midi.grid;
    let mut sounds = None;
    match (&mut v.midi.drag, pos) {
        (Some(Drag::Move { origin, base, moved, held }), Some(at)) => {
            let d = f64::from((at.x - origin.x) / g.px);
            let d = (d / step).round() * step;
            let semis = (g.pitch(at.y) as i32) - (g.pitch(origin.y) as i32);
            shown.clone_from(base);
            for i in moved.iter() {
                if let Some(n) = shown.get_mut(*i) {
                    n.start = (n.start + d).max(0.0);
                    n.pitch = (i32::from(n.pitch) + semis).clamp(0, 127) as u8;
                }
            }
            let pitch = |n: Note| (i32::from(n.pitch) + semis).clamp(0, 127) as u8;
            let playing = v.midi.heard.as_ref().map(|h| h.note);
            sounds = held.filter(|n| playing != Some(pitch(*n))).map(|n| Note { pitch: pitch(n), ..n });
        }
        (Some(Drag::Length { origin, base }), Some(at)) => {
            let d = f64::from((at.x - origin.x) / g.px);
            let d = (d / step).round() * step;
            shown.clone_from(base);
            for i in &v.midi.sel {
                if let Some(n) = shown.get_mut(*i) {
                    n.len = (n.len + d).max(step / 2.0);
                }
            }
        }
        (Some(Drag::Velocity { origin, base }), Some(at)) | (Some(Drag::Stem { origin, base }), Some(at)) => {
            let d = ((origin.y - at.y) * 1.2) as i32;
            shown.clone_from(base);
            for i in &v.midi.sel {
                if let Some(n) = shown.get_mut(*i) {
                    n.velocity = (i32::from(n.velocity) + d).clamp(1, 127) as u8;
                }
            }
        }
        (Some(Drag::Rect { origin, base }), Some(at)) => {
            let m = Rect::from_two_pos(*origin, at);
            let mut sel = base.clone();
            sel.extend(
                (0..list.len()).filter(|i| list.get(*i).and_then(|n| g.note_rect(n)).is_some_and(|r| r.intersects(m))),
            );
            sel.sort_unstable();
            sel.dedup();
            v.midi.sel = sel;
        }
        (Some(Drag::Line), Some(at)) => {
            let top = stems.rect.bottom() - 50.0;
            let velocity =
                ((stems.rect.bottom() - 6.0 - at.y) / (stems.rect.bottom() - 6.0 - top) * 127.0).clamp(1.0, 127.0);
            let mut out = list.to_vec();
            let mut changed = false;
            for n in &mut out {
                if (g.at(n.start) - at.x).abs() < 6.0 && n.velocity != velocity as u8 {
                    n.velocity = velocity as u8;
                    changed = true;
                }
            }
            if changed {
                set(app, file, out);
            }
        }
        (Some(Drag::Paint { pitch, last }), Some(at)) => {
            let start = (g.beat(at.x) / step).floor() * step;
            if start != *last && start < view.max(step) {
                *last = start;
                let channel = list.first().map_or(0, |n| n.channel);
                let exists = list.iter().any(|n| n.pitch == *pitch && (n.start - start).abs() < 1e-6);
                if !exists {
                    let note = Note { start, len: step, pitch: *pitch, velocity: 100, channel };
                    let mut out = list.to_vec();
                    out.push(note);
                    set(app, file, out);
                    sounds = Some(note);
                }
            }
        }
        (Some(Drag::Pan { last }), Some(at)) => {
            v.midi.x += last.x - at.x;
            v.midi.y += last.y - at.y;
            *last = at;
        }
        _ => {}
    }
    if let Some(n) = sounds.filter(|_| v.midi.audition) {
        hear(ui, app, v, voice, &n, HEARD);
    }
    if released && let Some(d) = v.midi.drag.take() {
        match d {
            Drag::Rect { .. } | Drag::Paint { .. } | Drag::Line | Drag::Pan { .. } | Drag::Ruler { .. } => {}
            _ => {
                if shown.as_slice() != list {
                    set(app, file, shown.clone());
                }
            }
        }
    }
    let end_under =
        |at: Pos2| hit(at).and_then(|i| list.get(i)).and_then(|n| g.note_rect(n)).is_some_and(|r| on_end(r, at));
    match &v.midi.drag {
        Some(Drag::Length { .. }) => ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal),
        Some(Drag::Pan { .. }) => ui.ctx().set_cursor_icon(CursorIcon::Grabbing),
        None if v.midi.draw && resp.hovered() => ui.ctx().set_cursor_icon(CursorIcon::Crosshair),
        None if resp.hover_pos().is_some_and(end_under) => ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal),
        _ => {}
    }
}

/// The keys of the note editor.
fn keys(ui: &Ui, app: &mut App, v: &mut View, c: &Clip, list: &[Note]) {
    if v.tl.pane != Pane::Editor || ui.ctx().egui_wants_keyboard_input() || v.menu.is_some() {
        return;
    }
    let file = c.file.as_str();
    let press = |m: Modifiers, k: Key| ui.input_mut(|i| i.consume_key(m, k));
    let (copy, cut, paste) = ui.input(|i| {
        i.events.iter().fold((false, false, false), |o, e| match e {
            egui::Event::Copy => (true, o.1, o.2),
            egui::Event::Cut => (o.0, true, o.2),
            egui::Event::Paste(_) => (o.0, o.1, true),
            _ => o,
        })
    });
    let ctrl = Modifiers::COMMAND;
    let both = Modifiers::COMMAND | Modifiers::SHIFT;
    let step = v.midi.grid;
    let shift_sel = |app: &mut App, v: &View, dt: f64, dp: i32, dl: f64| {
        if v.midi.sel.is_empty() {
            return;
        }
        let mut out = list.to_vec();
        for i in &v.midi.sel {
            if let Some(n) = out.get_mut(*i) {
                n.start = (n.start + dt).max(0.0);
                n.pitch = (i32::from(n.pitch) + dp).clamp(0, 127) as u8;
                n.len = (n.len + dl).max(step / 2.0);
            }
        }
        set(app, file, out);
    };
    if press(Modifiers::NONE, Key::B) {
        v.midi.draw = !v.midi.draw;
    } else if press(both, Key::U) {
        v.midi.pop = Some(Pop::Quantize);
    } else if press(ctrl, Key::U) {
        quantize(app, v, file, list);
    } else if press(ctrl, Key::A) {
        apply(app, v, c, list, Edit::SelectAll);
    } else if press(ctrl, Key::E) {
        apply(app, v, c, list, Edit::Split);
    } else if press(Modifiers::NONE, Key::Escape) {
        v.midi.sel.clear();
        v.midi.range = None;
    } else if press(Modifiers::NONE, Key::ArrowLeft) {
        shift_sel(app, v, -step, 0, 0.0);
    } else if press(Modifiers::NONE, Key::ArrowRight) {
        shift_sel(app, v, step, 0, 0.0);
    } else if press(Modifiers::NONE, Key::ArrowUp) {
        shift_sel(app, v, 0.0, 1, 0.0);
    } else if press(Modifiers::NONE, Key::ArrowDown) {
        shift_sel(app, v, 0.0, -1, 0.0);
    } else if press(Modifiers::SHIFT, Key::ArrowUp) {
        shift_sel(app, v, 0.0, 12, 0.0);
    } else if press(Modifiers::SHIFT, Key::ArrowDown) {
        shift_sel(app, v, 0.0, -12, 0.0);
    } else if press(Modifiers::SHIFT, Key::ArrowLeft) {
        shift_sel(app, v, 0.0, 0, -step);
    } else if press(Modifiers::SHIFT, Key::ArrowRight) {
        shift_sel(app, v, 0.0, 0, step);
    } else if press(ctrl, Key::D) {
        // A copy right after the selection.
        let picked: Vec<Note> = v.midi.sel.iter().filter_map(|i| list.get(*i).copied()).collect();
        let start = picked.iter().map(|n| n.start).fold(f64::INFINITY, f64::min);
        let end = picked.iter().map(|n| n.start + n.len).fold(0.0, f64::max);
        let n = list.len();
        let mut out = list.to_vec();
        out.extend(picked.iter().map(|x| Note { start: x.start + end - start, ..*x }));
        v.midi.sel = (n..out.len()).collect();
        set(app, file, out);
    } else if press(Modifiers::NONE, Key::Delete) || press(Modifiers::NONE, Key::Backspace) {
        apply(app, v, c, list, Edit::Delete);
    } else if cut || press(ctrl, Key::X) {
        apply(app, v, c, list, Edit::Cut);
    } else if copy || press(ctrl, Key::C) {
        apply(app, v, c, list, Edit::Copy);
    } else if paste || press(ctrl, Key::V) {
        apply(app, v, c, list, Edit::Paste);
    }
}

fn remove(app: &mut App, v: &mut View, file: &str, list: &[Note]) {
    let mut out = Vec::with_capacity(list.len());
    for (i, n) in list.iter().enumerate() {
        if !v.midi.sel.contains(&i) {
            out.push(*n);
        }
    }
    v.midi.sel.clear();
    set_as(app, file, out, "Delete note");
}

/// Bars and beats over the notes.
fn paint_ruler(p: &Painter, r: Rect, g: &Grid, map: &TempoMap, at: f64, view: f64) {
    let bar = bar_len(map.sig_at(at));
    let beats = view.ceil() as i64;
    for b in 0..=beats {
        let x = g.at(b as f64);
        if x < r.left() - 1.0 || x > r.right() {
            continue;
        }
        let whole = (b as f64 / bar).floor();
        let inside = b as f64 - whole * bar;
        let label = if inside.abs() < 1e-6 {
            format!("{}", whole as i64 + 1)
        } else {
            format!("{}.{}", whole as i64 + 1, inside as i64 + 1)
        };
        if g.px >= 28.0 || inside.abs() < 1e-6 {
            theme::text(p, pos2(x + 3.0, r.top() + 5.0), Align2::LEFT_TOP, &label, 11.0, 500.0, theme::text3());
        }
    }
}

/// Rows and grid lines.
fn paint_rows(p: &Painter, g: &Grid, view: f64) {
    let r = g.rect;
    if g.rows.is_empty() {
        let first = (g.y / g.row).floor() as i32;
        let last = ((g.y + r.height()) / g.row).ceil() as i32;
        for k in first..=last {
            let pitch = 127 - k;
            let y = r.top() + k as f32 * g.row - g.y;
            if matches!(pitch.rem_euclid(12), 1 | 3 | 6 | 8 | 10) {
                let row = Rect::from_min_size(pos2(r.left(), y), vec2(r.width(), g.row));
                p.rect_filled(
                    row,
                    0.0,
                    if theme::light() {
                        Color32::from_black_alpha(10)
                    } else {
                        Color32::from_rgba_unmultiplied(5, 5, 12, 56)
                    },
                );
            }
            p.line_segment([pos2(r.left(), y + g.row), pos2(r.right(), y + g.row)], Stroke::new(1.0, theme::edge()));
        }
    } else {
        for k in 0..=g.rows.len() {
            let y = r.top() + k as f32 * g.row - g.y;
            p.line_segment([pos2(r.left(), y), pos2(r.right(), y)], Stroke::new(1.0, theme::edge()));
        }
    }
    let step = if g.px >= 60.0 {
        0.25
    } else if g.px >= 24.0 {
        0.5
    } else {
        1.0
    };
    let mut beat = 0.0;
    while beat <= view + 1e-9 {
        let x = g.at(beat);
        let color = if (beat % 4.0).abs() < 1e-9 {
            theme::ruler_major()
        } else if (beat % 1.0).abs() < 1e-9 {
            theme::grid_bar()
        } else {
            theme::grid_beat()
        };
        p.line_segment([pos2(x, r.top()), pos2(x, r.bottom())], Stroke::new(1.0, color));
        beat += step;
    }
}

/// Drum names or piano keys.
fn paint_side(p: &Painter, r: Rect, g: &Grid, drums: bool) {
    let q = p.with_clip_rect(r.intersect(p.clip_rect()));
    if drums {
        for (k, pitch) in g.rows.iter().enumerate() {
            let y = r.top() + k as f32 * g.row - g.y;
            let name = drum(*pitch).map_or_else(|| widgets::note_name(*pitch), String::from);
            theme::text_max(
                &q,
                pos2(r.left() + 10.0, y + g.row / 2.0),
                Align2::LEFT_CENTER,
                &name,
                12.5,
                600.0,
                theme::text2(),
                r.width() - 14.0,
            );
            let line = [pos2(r.left(), y + g.row), pos2(r.right(), y + g.row)];
            q.line_segment(line, Stroke::new(1.0, theme::edge()));
        }
        q.line_segment([r.right_top(), r.right_bottom()], Stroke::new(1.0, theme::edge()));
        return;
    }
    q.rect_filled(r, 0.0, theme::key_white());
    let first = (g.y / g.row).floor() as i32;
    let last = ((g.y + r.height()) / g.row).ceil() as i32;
    for k in first..=last {
        let pitch = 127 - k;
        let y = r.top() + k as f32 * g.row - g.y;
        match pitch.rem_euclid(12) {
            1 | 3 | 6 | 8 | 10 => {
                let key = Rect::from_min_size(pos2(r.left(), y), vec2(28.0, g.row));
                q.rect_filled(key, egui::CornerRadius { nw: 0, sw: 0, ne: 2, se: 2 }, theme::key_black());
            }
            0 => {
                let at = pos2(r.right() - 3.0, y + g.row / 2.0);
                let name = widgets::note_name(pitch.clamp(0, 127) as u8);
                theme::text(&q, at, Align2::RIGHT_CENTER, &name, 9.0, 600.0, theme::key_label());
                let line = [pos2(r.left(), y + g.row), pos2(r.right(), y + g.row)];
                q.line_segment(line, Stroke::new(1.0, theme::key_edge()));
            }
            _ => {}
        }
    }
}

/// One stem per note; softer notes are paler.
fn paint_velocity(p: &Painter, r: Rect, side: f32, g: &Grid, list: &[Note], sel: &[usize]) {
    p.rect_filled(r, 0.0, theme::field());
    p.rect_filled(Rect::from_min_size(r.min, vec2(r.width(), 1.0)), 0.0, theme::edge());
    let text = if side > 60.0 { "Velocity" } else { "Vel" };
    theme::text(p, pos2(r.left() + 8.0, r.top() + 8.0), Align2::LEFT_TOP, text, 12.5, 400.0, theme::text3());
    for (i, n) in list.iter().enumerate() {
        let x = g.note_rect(n).map_or(g.at(n.start), |b| if g.rows.is_empty() { b.left() + 2.0 } else { b.center().x });
        if x < r.left() + side {
            continue;
        }
        let h = f32::from(n.velocity) / 127.0 * 44.0;
        let c = if sel.contains(&i) { theme::accent() } else { theme::midi().color };
        let y = r.bottom() - 6.0 - h;
        p.line_segment([pos2(x, r.bottom() - 6.0), pos2(x, y)], Stroke::new(2.0, c));
        p.circle_filled(pos2(x, y), 3.0, c);
    }
}
