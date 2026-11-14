//! The timeline: a ruler (bars, then the song's tempo), plain lanes, flags for what happens at an
//! instant, blocks for what takes time. One state machine serves mouse and fingers: a press turns
//! into a gesture once it moves or holds.

use crate::actions::{self, Clipboard, Cmd, Spot};
use crate::icons::{self, Icon};
use crate::menus::{Menu, item};
use crate::{Drag, Services, View, blocks, songs, theme, widgets};
use backline_app::App;
use backline_model::{
    AudioBlock, Block, BlockKind, BlockRef, Overlap, Song, TempoBlock, TempoMap, TempoUse, Timeline, bar_len,
};
use egui::{
    Align2, Color32, CursorIcon, Event, Painter, PointerButton, Pos2, Rect, Sense, Shape, Stroke, StrokeKind,
    TouchPhase, Ui, Vec2, pos2, vec2,
};
use std::collections::HashMap;

pub(crate) const MIN_ZOOM: f32 = 3.0;
pub(crate) const MAX_ZOOM: f32 = 160.0;
/// Pixels per beat of a timeline seen for the first time.
const ZOOM: f32 = 12.0;
/// The ruler: bar numbers, then the tempo row.
const RULER: f32 = 40.0;
const NUMBERS: f32 = 22.0;
/// Space before bar 1.
const PAD: f32 = 14.0;
/// Seconds a finger stays down to mean a right-click.
const HOLD: f64 = 0.5;
/// How close to a block's end a press trims it.
const EDGE: f32 = 8.0;
/// Room for the Overlaps badge.
const BADGE: f32 = 86.0;

/// What the view scrolls to show next frame.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Reveal {
    /// The blocks selected.
    Selection,
    /// A beat: where the playhead went.
    Beat(f64),
}

/// A timeline: a song and one of its scenes (`None`: the main one).
type Which = (String, Option<String>);

/// Where the keys go: the last pane clicked.
#[derive(Clone, Copy, PartialEq, Default)]
pub(crate) enum Pane {
    #[default]
    Timeline,
    Editor,
    Files,
}

pub(crate) struct Tl {
    /// Pixels per beat.
    pub(crate) zoom: f32,
    /// Grid in beats; negative: a bar.
    pub(crate) snap: f64,
    pub(crate) snap_on: bool,
    pub(crate) triplet: bool,
    /// Scroll, in pixels.
    pub(crate) x: f32,
    pub(crate) y: f32,
    /// How wide the lanes were drawn.
    pub(crate) width: f32,
    pub(crate) pane: Pane,
    gesture: Option<Gesture>,
    /// Where Shift+click starts from.
    anchor: Option<usize>,
    /// Touch: taps add and remove, a drag draws a rectangle.
    pub(crate) select_mode: bool,
    /// Touch: the quick actions of the selection are showing.
    quick: bool,
    pub(crate) clip: Option<Clipboard>,
    /// A scene's tab being renamed.
    pub(crate) rename_tab: Option<String>,
    /// A menu row is showing what it would do.
    pub(crate) previewing: bool,
    /// Zoom and scroll to go back to.
    back: Option<(f32, f32)>,
    /// Height of the timeline, once the split was dragged.
    pub(crate) height: Option<f32>,
    pub(crate) editor_hidden: bool,
    /// The block whose overlap message is open, and the frames it lingers.
    overlap: Option<(usize, u32)>,
    /// The other change the block being dragged ran into.
    stopped: Option<TempoUse>,
    /// Where the pointer last was: a lifted finger is nowhere on its last frame.
    last: Option<Pos2>,
    /// Where the open menu would add a block.
    pub(crate) spot: Option<Spot>,
    pub(crate) reveal: Option<Reveal>,
    /// ← → move the playhead: the ruler was pressed last, not a block or a lane.
    pub(crate) arrows_playhead: bool,
    /// The timeline zoom and scroll are of, and those of the others: each keeps its own.
    shown: Option<Which>,
    views: HashMap<Which, (f32, f32, f32)>,
}

impl Default for Tl {
    fn default() -> Self {
        Self {
            zoom: ZOOM,
            snap: 1.0,
            snap_on: true,
            triplet: false,
            x: 0.0,
            y: 0.0,
            width: 800.0,
            pane: Pane::Timeline,
            gesture: None,
            anchor: None,
            select_mode: false,
            quick: false,
            clip: None,
            rename_tab: None,
            previewing: false,
            back: None,
            height: None,
            editor_hidden: false,
            overlap: None,
            stopped: None,
            last: None,
            spot: None,
            reveal: None,
            arrows_playhead: false,
            shown: None,
            views: HashMap::new(),
        }
    }
}

/// Zoom and scroll go to those `which` was left with: each timeline keeps its own.
fn look_at(tl: &mut Tl, which: Which) {
    if tl.shown.as_ref() == Some(&which) {
        return;
    }
    if let Some(old) = tl.shown.take() {
        tl.views.insert(old, (tl.zoom, tl.x, tl.y));
    }
    (tl.zoom, tl.x, tl.y) = tl.views.get(&which).copied().unwrap_or((ZOOM, 0.0, 0.0));
    tl.back = None;
    tl.gesture = None;
    tl.shown = Some(which);
}

/// The grid line `dir` steps from `beat`: the next one after it, or the one before.
pub(crate) fn step(tl: &Tl, tempo: &TempoMap, beat: f64, dir: f64) -> f64 {
    let g = grid(tl, tempo, beat);
    let g = if g > 0.0 { g } else { 0.25 };
    let n = if dir > 0.0 { (beat / g + 1e-6).floor() + 1.0 } else { (beat / g - 1e-6).ceil() - 1.0 };
    (n * g).max(0.0)
}

/// The grid at `beat` in beats; 0: off.
pub(crate) fn grid(tl: &Tl, tempo: &TempoMap, beat: f64) -> f64 {
    if !tl.snap_on {
        return 0.0;
    }
    let g = if tl.snap < 0.0 { bar_len(tempo.sig_at(beat)) } else { tl.snap };
    if tl.triplet { g * 2.0 / 3.0 } else { g }
}

fn snap_by(g: f64, beat: f64, round: fn(f64) -> f64) -> f64 {
    if g <= 0.0 { beat.max(0.0) } else { (round(beat / g) * g).max(0.0) }
}

/// `beat` on the nearest grid line.
fn snap(tl: &Tl, tempo: &TempoMap, beat: f64) -> f64 {
    snap_by(grid(tl, tempo, beat), beat, f64::round)
}

/// `beat` on the grid line at or before it.
pub(crate) fn floor(tl: &Tl, tempo: &TempoMap, beat: f64) -> f64 {
    snap_by(grid(tl, tempo, beat), beat, |x| (x + 1e-9).floor())
}

const GRIDS: [f64; 5] = [-1.0, 1.0, 0.5, 0.25, 0.125];

pub(crate) fn finer(tl: &mut Tl) {
    let i = GRIDS.iter().position(|g| *g == tl.snap).unwrap_or(1);
    tl.snap = GRIDS.get(i + 1).copied().unwrap_or(tl.snap);
}

pub(crate) fn coarser(tl: &mut Tl) {
    let i = GRIDS.iter().position(|g| *g == tl.snap).unwrap_or(1);
    tl.snap = GRIDS.get(i.saturating_sub(1)).copied().unwrap_or(tl.snap);
}

pub(crate) fn zoom_to_selection(app: &App, v: &mut View) {
    let Some(t) = actions::timeline(app) else { return };
    let Some(song) = app.ui.open.as_ref().and_then(|s| app.project.songs.get(s)) else { return };
    let span = app.ui.range.or_else(|| {
        let picked = || app.ui.blocks.iter().filter_map(|i| t.blocks.get(*i));
        let a = picked().map(|b| b.at).reduce(f64::min)?;
        let z = picked().map(|b| b.at + song.block_len(b).max(1.0)).reduce(f64::max)?;
        Some((a, z))
    });
    let Some((a, z)) = span else { return };
    v.tl.back = Some((v.tl.zoom, v.tl.x));
    v.tl.zoom = ((v.tl.width - 2.0 * PAD) / (z - a).max(0.25) as f32).clamp(MIN_ZOOM, MAX_ZOOM);
    v.tl.x = a as f32 * v.tl.zoom;
}

pub(crate) fn zoom_back(tl: &mut Tl) {
    if let Some((zoom, x)) = tl.back.take() {
        (tl.zoom, tl.x) = (zoom, x);
    }
}

/// The lanes' measurements this frame.
#[derive(Clone, Copy)]
struct Geo {
    rect: Rect,
    px: f32,
    lane: f32,
    x: f32,
    y: f32,
}

impl Geo {
    fn at(&self, beat: f64) -> f32 {
        self.rect.left() + PAD + beat as f32 * self.px - self.x
    }

    fn beat(&self, x: f32) -> f64 {
        f64::from((x - self.rect.left() - PAD + self.x) / self.px).max(0.0)
    }

    fn top(&self, row: u32) -> f32 {
        self.rect.top() + RULER + row as f32 * self.lane - self.y
    }

    fn row(&self, y: f32) -> u32 {
        (((y - self.rect.top() - RULER + self.y) / self.lane).floor().max(0.0) as u32).min(63)
    }

    fn lanes(&self) -> Rect {
        Rect::from_min_max(pos2(self.rect.left(), self.rect.top() + RULER), self.rect.max)
    }
}

/// What is under a point.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Hit {
    Ruler(f64),
    /// A tempo change in the ruler's row.
    Mark(usize),
    /// A round handle of the time selection.
    Knob(bool),
    Block(usize, Part),
    Lane(Spot),
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Part {
    Body,
    Left,
    Right,
    FadeIn,
    FadeOut,
}

/// What the pointer is doing.
enum Gesture {
    /// Down, nothing decided yet.
    Press {
        hit: Hit,
        origin: Pos2,
        at: f64,
        held: bool,
        was_selected: bool,
    },
    Move {
        held: usize,
        start: Vec<(usize, f64, u32)>,
        origin: Pos2,
        copy: bool,
    },
    Trim {
        i: usize,
        left: bool,
        block: Block,
        origin: Pos2,
    },
    Fade {
        i: usize,
        out: bool,
        block: Block,
    },
    Marquee {
        origin: Pos2,
        base: Vec<usize>,
    },
    Range {
        from: f64,
    },
    Scroll {
        last: Pos2,
    },
}

fn is_flag(kind: &BlockKind) -> bool {
    match kind {
        BlockKind::Preset(_) => true,
        BlockKind::Tempo(t) => !t.is_curve(),
        _ => false,
    }
}

/// Lanes to show: at least `t.rows`, and always an empty one at the bottom.
fn shown_rows(t: &Timeline) -> u32 {
    t.blocks.iter().map(|b| b.row + 2).max().unwrap_or(1).max(t.rows).clamp(1, 64)
}

/// A flag's or block's height of its lane.
fn lane_height(touch: bool) -> f32 {
    if touch { 84.0 } else { 72.0 }
}

/// What a flag says.
fn flag_text(kind: &BlockKind) -> String {
    match kind {
        BlockKind::Preset(p) => p.name.clone(),
        BlockKind::Tempo(t) => t.label(),
        _ => String::new(),
    }
}

/// Where a block draws. `bad`: a flag makes room for its Overlaps badge.
fn block_rect(p: &Painter, g: &Geo, song: &Song, b: &Block, top: f32, touch: bool, bad: bool) -> Rect {
    let x = g.at(b.at);
    if is_flag(&b.kind) {
        let (h, font) = if touch { (32.0, 13.0) } else { (26.0, 12.0) };
        let w = theme::galley(p, &flag_text(&b.kind), font, 600.0, 240.0).size().x + 39.0;
        Rect::from_min_size(pos2(x - 1.0, top + 7.0), vec2(if bad { w + BADGE } else { w }, h))
    } else {
        let w = (song.block_len(b) as f32 * g.px - 2.0).max(14.0);
        Rect::from_min_size(pos2(x + 1.0, top + 7.0), vec2(w, g.lane - 14.0))
    }
}

/// Grab handles of a selected block on touch: at both ends, 44 tall.
fn handle_rects(r: Rect) -> [Rect; 2] {
    let (y, h) = (r.center().y, vec2(16.0, 44.0));
    [Rect::from_center_size(pos2(r.left(), y), h), Rect::from_center_size(pos2(r.right(), y), h)]
}

/// A fade's round handle on a selected audio block: at the top, where the fade ends.
fn fade_handle(r: Rect, a: &AudioBlock, px: f32, out: bool) -> Pos2 {
    if out {
        pos2((r.right() - a.fade_out.len as f32 * px).max(r.left()), r.top() + 8.0)
    } else {
        pos2((r.left() + a.fade_in.len as f32 * px).min(r.right()), r.top() + 8.0)
    }
}

/// The tempo marks of the ruler: where each sits and its text.
fn marks(uses: &[TempoUse]) -> Vec<(f64, Option<f64>, String)> {
    let mut sig = None;
    uses.iter()
        .map(|u| {
            let first = u.tempo.points.first().cloned().unwrap_or_default();
            let last = u.tempo.points.last().cloned().unwrap_or_default();
            let text = if u.tempo.is_curve() {
                String::new()
            } else if sig != Some(first.sig) {
                format!("{:.0} · {}/{}", first.bpm, first.sig[0], first.sig[1])
            } else {
                format!("{:.0}", first.bpm)
            };
            sig = Some(last.sig);
            (u.start, u.tempo.is_curve().then_some(u.start + u.tempo.len()), text)
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn hit_at(
    pos: Pos2,
    g: &Geo,
    t: &[Block],
    rects: &[Rect],
    selected: &[usize],
    uses: &[TempoUse],
    range: Option<(f64, f64)>,
    touch: bool,
    p: &Painter,
) -> Hit {
    if pos.y < g.rect.top() + RULER {
        if let Some((a, z)) = range.filter(|_| touch) {
            for (edge, left) in [(a, true), (z, false)] {
                if (pos - pos2(g.at(edge), g.rect.top() + 20.0)).length() < 24.0 {
                    return Hit::Knob(left);
                }
            }
        }
        if pos.y >= g.rect.top() + NUMBERS {
            for (k, (at, end, text)) in marks(uses).iter().enumerate().rev() {
                let w = theme::galley(p, text, 11.0, 600.0, 200.0).size().x + 8.0;
                let right = end.map_or(g.at(*at) + w, |e| g.at(e));
                if pos.x >= g.at(*at) - 3.0 && pos.x <= right {
                    return Hit::Mark(k);
                }
            }
        }
        return Hit::Ruler(g.beat(pos.x));
    }
    // Later blocks draw on top, and flags over blocks.
    let order: Vec<usize> = (0..t.len()).rev().collect();
    for flags in [true, false] {
        for &i in &order {
            let (Some(b), Some(r)) = (t.get(i), rects.get(i)) else { continue };
            if is_flag(&b.kind) != flags {
                continue;
            }
            let on = selected.contains(&i);
            if !is_flag(&b.kind) && touch && on {
                let [l, right] = handle_rects(*r);
                if l.contains(pos) {
                    return Hit::Block(i, Part::Left);
                }
                if right.contains(pos) {
                    return Hit::Block(i, Part::Right);
                }
            }
            if let (BlockKind::Audio(a), true) = (&b.kind, on) {
                let near = if touch { 22.0 } else { 9.0 };
                if (pos - fade_handle(*r, a, g.px, false)).length() < near {
                    return Hit::Block(i, Part::FadeIn);
                }
                if (pos - fade_handle(*r, a, g.px, true)).length() < near {
                    return Hit::Block(i, Part::FadeOut);
                }
            }
            if !r.contains(pos) {
                continue;
            }
            if !is_flag(&b.kind) && !touch {
                let edge = EDGE.min(r.width() / 3.0);
                if pos.x < r.left() + edge {
                    return Hit::Block(i, Part::Left);
                }
                if pos.x > r.right() - edge {
                    return Hit::Block(i, Part::Right);
                }
            }
            return Hit::Block(i, Part::Body);
        }
    }
    Hit::Lane(Spot { beat: g.beat(pos.x), row: g.row(pos.y) })
}

/// Rows of `spans` once the blocks `moved` landed: what they overlap moves to the lane below,
/// pushing what it overlaps there in turn.
fn make_room(spans: &[(u32, f64, f64)], moved: &[usize]) -> Vec<u32> {
    let mut rows: Vec<u32> = spans.iter().map(|s| s.0).collect();
    let mut queue: Vec<(usize, (u32, f64, f64))> =
        moved.iter().filter_map(|i| spans.get(*i).map(|s| (*i, *s))).collect();
    while let Some((pusher, (row, a, b))) = queue.pop() {
        for (i, (r, s)) in rows.iter_mut().zip(spans).enumerate() {
            if i != pusher && !moved.contains(&i) && *r == row && s.1 < b && a < s.2 {
                *r = row + 1;
                queue.push((i, (row + 1, s.1, s.2)));
            }
        }
    }
    rows
}

/// How far the blocks `moved` may go, wanting `want` beats: where they would overlap another tempo
/// change they stop against it, and past it they jump free. Scenes count, seen or not.
fn stop(song: &Song, scene: Option<&str>, moved: &[usize], want: f64) -> (f64, Option<TempoUse>) {
    let mut uses = song.tempo_uses(None);
    if let Some(s) = scene.filter(|s| !song.uses_scene(None, s)) {
        uses.extend(song.tempo_uses(Some(s)));
    }
    let moves = |u: &TempoUse| moved.iter().any(|i| u.path.contains(&(scene.map(String::from), *i)));
    let (moving, fixed): (Vec<&TempoUse>, Vec<&TempoUse>) = uses.iter().partition(|u| moves(u));
    // Each pair forbids an open stretch of distances.
    let mut bad: Vec<(f64, f64, &TempoUse)> = Vec::new();
    for m in &moving {
        for f in &fixed {
            bad.push((f.start - m.end, f.end - m.start, f));
        }
    }
    bad.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut merged: Vec<(f64, f64, &TempoUse)> = Vec::new();
    for (a, z, u) in bad {
        match merged.last_mut() {
            Some(last) if a < last.1 => last.1 = last.1.max(z),
            _ => merged.push((a, z, u)),
        }
    }
    for (a, z, u) in merged {
        if want > a && want < z {
            if a >= 0.0 {
                return (a, Some(u.clone()));
            }
            if z <= 0.0 {
                return (z, Some(u.clone()));
            }
        }
    }
    (want, None)
}

/// `b` trimmed so that its `left` or right end is at `to`. `file`: an audio clip's seconds.
fn trimmed(song: &Song, map: &TempoMap, b: &Block, left: bool, to: f64, file: Option<f64>) -> Block {
    const LEAST: f64 = 0.25;
    let len = song.block_len(b);
    let end = b.at + len;
    let mut n = b.clone();
    let inner_left = |offset: f64| (to.min(end - LEAST)).max(b.at - offset).max(0.0);
    match &b.kind {
        BlockKind::Preset(_) => {}
        BlockKind::Tempo(t) => {
            if left {
                let at = to.min(end - LEAST).max(0.0);
                let d = at - b.at;
                n.at = at;
                n.kind = BlockKind::Tempo(if d >= 0.0 {
                    t.slice(d, f64::INFINITY)
                } else {
                    let mut x = t.clone();
                    x.points.iter_mut().skip(1).for_each(|p| p.at -= d);
                    x
                });
            } else {
                let e = (to - b.at).max(LEAST);
                n.kind = BlockKind::Tempo(if e <= t.len() {
                    t.slice(0.0, e)
                } else {
                    let mut x = t.clone();
                    if let Some(p) = x.points.last_mut() {
                        p.at = e;
                    }
                    x
                });
            }
        }
        BlockKind::Audio(a) => {
            if left {
                let back = a.beats_for(map, 0.0, (b.at - 1.0).max(0.0), b.offset);
                let at = to.min(end - LEAST).max(b.at - back).max(0.0);
                let secs = a.file_seconds(map, b.offset, b.at, at);
                (n.at, n.len, n.offset) = (at, end - at, (b.offset + secs).max(0.0));
            } else {
                let most =
                    file.filter(|_| !a.looped).map(|f| a.beats_for(map, b.offset, b.at, (f - b.offset).max(0.0)));
                n.len = (to - b.at).max(LEAST).min(most.unwrap_or(f64::INFINITY));
            }
        }
        BlockKind::Midi(_) => {
            if left {
                let at = inner_left(b.offset);
                (n.at, n.len, n.offset) = (at, end - at, b.offset + at - b.at);
            } else {
                n.len = (to - b.at).max(LEAST);
            }
        }
        BlockKind::Scene(name) => {
            let looped = song.scenes.get(name).is_some_and(|t| t.looped);
            let most = if looped { f64::INFINITY } else { song.len(Some(name)) - b.offset };
            if left {
                let at = inner_left(b.offset);
                (n.at, n.len, n.offset) = (at, end - at, b.offset + at - b.at);
            } else {
                n.len = (to - b.at).max(LEAST).min(most.max(LEAST));
            }
        }
    }
    n
}

/// A press on a block: selects it as Ableton does.
fn press_block(app: &mut App, v: &mut View, i: usize, ctrl: bool, shift: bool, t: &Timeline, song: &Song) {
    app.ui.range = None;
    let sel = &mut app.ui.blocks;
    if ctrl {
        match sel.iter().position(|s| *s == i) {
            Some(k) => _ = sel.remove(k),
            None => sel.push(i),
        }
    } else if shift && let Some(a) = v.tl.anchor {
        // First to last, on every lane between.
        let (Some(x), Some(y)) = (t.blocks.get(a), t.blocks.get(i)) else { return };
        let start = x.at.min(y.at);
        let end = (x.at + song.block_len(x)).max(y.at + song.block_len(y));
        let (top, bottom) = (x.row.min(y.row), x.row.max(y.row));
        *sel = (0..t.blocks.len())
            .filter(|k| {
                t.blocks.get(*k).is_some_and(|b| b.row >= top && b.row <= bottom && b.at >= start && b.at < end)
            })
            .collect();
        return;
    } else if !sel.contains(&i) {
        *sel = vec![i];
    }
    v.tl.anchor = Some(i);
}

/// The timeline, `height` tall, right under the tab bar.
pub(crate) fn show(ui: &mut Ui, app: &mut App, v: &mut View, services: &Services, name: &str, height: f32) {
    let Some(song) = app.project.songs.get(name).cloned() else { return };
    let scene = app.ui.scene.clone();
    let Some(tl) = song.timeline(scene.as_deref()).cloned() else { return };
    let tempo = songs::tempo_map(app);
    let touch = v.fit.touch;
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let id = ui.scope_id().with("timeline");
    let resp = ui.interact(rect, id, Sense::click_and_drag());
    v.tl.width = width;
    look_at(&mut v.tl, (name.to_string(), scene.clone()));
    let mut g = Geo { rect, px: v.tl.zoom, lane: lane_height(touch), x: v.tl.x, y: v.tl.y };
    if let Some(r) = v.tl.reveal.take() {
        reveal(&mut v.tl, &g, r, &tl, &song, &app.ui.blocks);
    }

    wheel_and_pinch(ui, v, &resp, &mut g, &tl);

    let (pos, primary_pressed, middle_pressed, released, mods, time) = ui.input(|i| {
        let middle = i.pointer.button_pressed(PointerButton::Middle);
        (i.pointer.interact_pos(), i.pointer.primary_pressed(), middle, i.pointer.any_released(), i.modifiers, i.time)
    });
    let pos = pos.or(v.tl.last.filter(|_| v.tl.gesture.is_some()));
    v.tl.last = pos;
    let ctrl = mods.command;
    let copy_mod = mods.shift || if cfg!(target_os = "macos") { mods.alt } else { mods.ctrl };
    let free_mod = if cfg!(target_os = "macos") { mods.mac_cmd } else { mods.alt };
    let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));

    // What the pointer is doing shows on a copy of the timeline; release makes it real.
    let mut shown = tl.clone();
    let mut held: Vec<usize> = Vec::new();
    v.tl.stopped = None;
    if let (Some(gesture), Some(at)) = (&v.tl.gesture, pos) {
        match gesture {
            Gesture::Move { held: h, start, origin, copy } => {
                let dx = f64::from((at.x - origin.x) / g.px);
                let hold_at = start.iter().find(|s| s.0 == *h).map_or(0.0, |s| s.1);
                let want = if free_mod { hold_at + dx } else { snap(&v.tl, &tempo, hold_at + dx) };
                let lowest = start.iter().map(|s| s.1).fold(f64::INFINITY, f64::min);
                let mut d = (want - hold_at).max(-lowest);
                let ids: Vec<usize> = start.iter().map(|s| s.0).collect();
                if !copy {
                    let (allowed, hit) = stop(&song, scene.as_deref(), &ids, d);
                    d = allowed;
                    v.tl.stopped = hit;
                }
                let top = start.iter().map(|s| s.2).min().unwrap_or(0);
                let dr = i64::from(g.row(at.y)) - i64::from(g.row(origin.y));
                let dr = dr.max(-i64::from(top));
                if *copy {
                    let mut moved = Vec::new();
                    for (i, at0, row) in start {
                        if let Some(b) = tl.blocks.get(*i) {
                            moved.push(shown.blocks.len());
                            let row = (i64::from(*row) + dr) as u32;
                            shown.blocks.push(Block { at: at0 + d, row, ..b.clone() });
                        }
                    }
                    held = moved;
                } else {
                    for (i, at0, row) in start {
                        if let Some(b) = shown.blocks.get_mut(*i) {
                            b.at = at0 + d;
                            b.row = (i64::from(*row) + dr) as u32;
                        }
                    }
                    held = ids;
                }
                let spans: Vec<(u32, f64, f64)> = shown
                    .blocks
                    .iter()
                    .map(|b| (b.row, b.at, b.at + song.block_len(b).max(4.0 * (40.0 / g.px).min(1.0) as f64)))
                    .collect();
                for (b, row) in shown.blocks.iter_mut().zip(make_room(&spans, &held)) {
                    b.row = row;
                }
            }
            Gesture::Trim { i, left, block, origin } => {
                let edge = if *left { block.at } else { block.at + song.block_len(block) };
                let want = edge + f64::from((at.x - origin.x) / g.px);
                let want = if free_mod { want } else { snap(&v.tl, &tempo, want) };
                let file = clip_secs(app, block);
                let mut n = trimmed(&song, &tempo, block, *left, want, file);
                if matches!(n.kind, BlockKind::Tempo(_) | BlockKind::Scene(_)) {
                    let mut test = song.clone();
                    let mut clash = |x: &Block| {
                        if let Some(s) = test.timeline_mut(scene.as_deref()).and_then(|t| t.blocks.get_mut(*i)) {
                            s.clone_from(x);
                        }
                        test.overlaps_more_than(&song)
                    };
                    if let Some(o) = clash(&n) {
                        v.tl.stopped = Some(if *left { o.early } else { o.late });
                        // Right before the point where it would start to overlap.
                        let (mut fits, mut not) = (edge, want);
                        for _ in 0..24 {
                            let mid = (fits + not) / 2.0;
                            if clash(&trimmed(&song, &tempo, block, *left, mid, file)).is_none() {
                                fits = mid;
                            } else {
                                not = mid;
                            }
                        }
                        n = trimmed(&song, &tempo, block, *left, fits, file);
                        let tidy = trimmed(&song, &tempo, block, *left, snap(&v.tl, &tempo, fits), file);
                        if !free_mod && clash(&tidy).is_none() {
                            n = tidy;
                        }
                    }
                }
                if let Some(s) = shown.blocks.get_mut(*i) {
                    *s = n;
                }
                held = vec![*i];
            }
            Gesture::Fade { i, out, block } => {
                if let (BlockKind::Audio(a), Some(b)) = (&block.kind, shown.blocks.get_mut(*i)) {
                    let left = g.at(block.at) + 1.0;
                    let len = song.block_len(block);
                    let right = left + (len as f32 * g.px - 2.0).max(14.0);
                    let mut x = a.clone();
                    if *out {
                        x.fade_out.len = (f64::from((right - at.x) / g.px)).clamp(0.0, len - x.fade_in.len);
                    } else {
                        x.fade_in.len = (f64::from((at.x - left) / g.px)).clamp(0.0, len - x.fade_out.len);
                    }
                    b.kind = BlockKind::Audio(x);
                }
            }
            _ => {}
        }
    }
    let ghost = drop_preview(ui, app, v, &g, &resp, &tempo, &mut shown);

    let rows = shown_rows(&shown);
    let selected = app.ui.blocks.clone();
    // Blocks glide to a new lane; the ones held follow the pointer.
    let tops: Vec<f32> = shown
        .blocks
        .iter()
        .enumerate()
        .map(|(i, b)| {
            let aid = id.with(("block_y", &scene, i));
            let time = if held.contains(&i) { 0.0 } else { 0.15 };
            let y = ui.ctx().animate_value_with_time(aid, b.row as f32 * g.lane, time);
            rect.top() + RULER + y - g.y
        })
        .collect();
    let uses = song.tempo_uses(scene.as_deref());
    let overlaps = song.overlaps();
    let is_bad = |i: usize| overlaps.iter().any(|o| o.touches(&(scene.clone(), i)));
    let rects: Vec<Rect> = shown
        .blocks
        .iter()
        .zip(&tops)
        .enumerate()
        .map(|(i, (b, top))| block_rect(&p, &g, &song, b, *top, touch, is_bad(i)))
        .collect();

    // A press.
    let over = resp.contains_pointer() && v.menu.is_none();
    if primary_pressed
        && over
        && let Some(at) = pos
    {
        v.tl.pane = Pane::Timeline;
        let hit = hit_at(at, &g, &tl.blocks, &rects, &selected, &uses, app.ui.range, touch, &p);
        let was_selected = matches!(hit, Hit::Block(i, _) if selected.contains(&i));
        v.tl.arrows_playhead = matches!(hit, Hit::Ruler(_) | Hit::Knob(_));
        // Shift picks on release: a Shift drag copies what it holds.
        if let Hit::Block(i, _) = hit
            && !touch
            && !mods.shift
        {
            press_block(app, v, i, ctrl, false, &tl, &song);
        }
        v.tl.gesture = Some(Gesture::Press { hit, origin: at, at: time, held: false, was_selected });
    }
    if middle_pressed
        && over
        && let Some(at) = pos
    {
        v.tl.gesture = Some(Gesture::Scroll { last: at });
    }

    // A press turns into something.
    if let (Some(Gesture::Press { hit, origin, at, held: was_held, was_selected }), Some(now)) = (&v.tl.gesture, pos) {
        let (hit, origin, at0, was_held, was_selected) = (*hit, *origin, *at, *was_held, *was_selected);
        let moved = (now - origin).length() > if touch { 10.0 } else { 4.0 };
        if moved {
            if was_held {
                v.menu = None;
            }
            v.tl.quick = false;
            let ruler = snap(&v.tl, &tempo, g.beat(origin.x));
            v.tl.gesture =
                begin(app, v, &tl, hit, origin, ruler, was_selected || was_held, touch, copy_mod, mods.any());
        } else if touch && !was_held && time - at0 > HOLD && ui.input(|i| i.pointer.primary_down()) {
            // A long-press is a right-click.
            if let Some(Gesture::Press { held, .. }) = &mut v.tl.gesture {
                *held = true;
            }
            context(app, v, services, hit, origin, &g, &tempo);
        }
        ui.ctx().request_repaint();
    }

    // Other fingers, while one holds a block, add to the selection.
    if touch && matches!(v.tl.gesture, Some(Gesture::Press { hit: Hit::Block(..), .. })) {
        let tapped: Vec<Pos2> = ui.input(|i| {
            i.events
                .iter()
                .filter_map(|e| match e {
                    Event::Touch { phase: TouchPhase::Start, pos, .. } => Some(*pos),
                    _ => None,
                })
                .collect()
        });
        for at in tapped.into_iter().filter(|p| Some(*p) != pos) {
            if let Hit::Block(i, _) = hit_at(at, &g, &tl.blocks, &rects, &selected, &uses, None, touch, &p) {
                if let Some(Gesture::Press { hit: Hit::Block(first, _), .. }) = v.tl.gesture
                    && !app.ui.blocks.contains(&first)
                {
                    app.ui.blocks.push(first);
                }
                if !app.ui.blocks.contains(&i) {
                    app.ui.blocks.push(i);
                }
            }
        }
    }

    // A gesture goes on.
    let grid_now = pos.map(|at| snap(&v.tl, &tempo, g.beat(at.x)));
    match &mut v.tl.gesture {
        Some(Gesture::Marquee { origin, base }) => {
            if let Some(at) = pos {
                let m = Rect::from_two_pos(*origin, at);
                let mut sel = base.clone();
                sel.extend((0..rects.len()).filter(|i| rects.get(*i).is_some_and(|r| r.intersects(m))));
                sel.sort_unstable();
                sel.dedup();
                app.ui.blocks = sel;
            }
        }
        Some(Gesture::Range { from }) => {
            if let Some(to) = grid_now {
                let (a, z) = (from.min(to), from.max(to));
                app.ui.range = (z > *from || a < *from).then_some((a, z));
            }
        }
        Some(Gesture::Scroll { last }) => {
            if let Some(at) = pos {
                v.tl.x = (v.tl.x + last.x - at.x).max(0.0);
                v.tl.y = (v.tl.y + last.y - at.y).max(0.0);
                *last = at;
            }
        }
        _ => {}
    }

    // Release.
    let mut enter = None;
    if released && v.tl.gesture.is_some() {
        let gesture = v.tl.gesture.take();
        finish(app, v, gesture, &tl, &shown, &tempo, touch, ctrl, mods.shift, &song, &uses, &mut enter);
    }

    // Right-click. On touch the hold did it.
    if resp.clicked_by(PointerButton::Secondary)
        && !touch
        && let Some(at) = resp.interact_pointer_pos()
    {
        v.tl.pane = Pane::Timeline;
        let hit = hit_at(at, &g, &tl.blocks, &rects, &selected, &uses, app.ui.range, touch, &p);
        context(app, v, services, hit, at, &g, &tempo);
    }
    if resp.double_clicked()
        && let Some(at) = resp.interact_pointer_pos()
        && let Hit::Block(i, Part::Body) = hit_at(at, &g, &tl.blocks, &rects, &selected, &uses, None, touch, &p)
        && let Some(BlockKind::Scene(s)) = tl.blocks.get(i).map(|b| &b.kind)
    {
        enter = Some(s.clone());
    }

    // Cursors.
    if resp.hovered()
        && v.tl.gesture.is_none()
        && let Some(at) = ui.input(|i| i.pointer.hover_pos())
    {
        match hit_at(at, &g, &tl.blocks, &rects, &selected, &uses, app.ui.range, touch, &p) {
            Hit::Block(_, Part::Left | Part::Right) => ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal),
            Hit::Block(_, Part::FadeIn | Part::FadeOut) | Hit::Mark(_) => {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand)
            }
            Hit::Ruler(_) => ui.ctx().set_cursor_icon(CursorIcon::Crosshair),
            _ => {}
        }
    }
    match &v.tl.gesture {
        Some(Gesture::Trim { .. } | Gesture::Press { hit: Hit::Block(_, Part::Left | Part::Right), .. }) => {
            ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal)
        }
        Some(Gesture::Scroll { .. }) if !touch => ui.ctx().set_cursor_icon(CursorIcon::Grabbing),
        Some(_) if v.tl.stopped.is_some() => ui.ctx().set_cursor_icon(CursorIcon::NotAllowed),
        _ => {}
    }

    // Paint.
    let beats = (song.len(scene.as_deref()) + 16.0).max(f64::from((rect.width() + g.x) / g.px));
    paint_grid(&p, &g, &tempo, rows, beats);
    paint_range_under(&p, &g, app.ui.range);
    if v.menu.is_none() {
        v.tl.spot = None;
    }
    for (i, b) in shown.blocks.iter().enumerate() {
        let (Some(r), Some(top)) = (rects.get(i), tops.get(i)) else { continue };
        if r.right() < rect.left() || r.left() > rect.right() {
            continue;
        }
        let on = selected.contains(&i) || (held.contains(&i) && matches!(v.tl.gesture, Some(Gesture::Move { .. })));
        let bad = is_bad(i);
        let dragging = held.contains(&i) && matches!(v.tl.gesture, Some(Gesture::Move { .. }));
        let mut q = p.clone();
        if b.off {
            q.multiply_opacity(0.45);
        } else if dragging {
            q.multiply_opacity(0.62);
        }
        if is_flag(&b.kind) {
            let (icon, sig) = look(app, &b.kind);
            paint_flag(&q, *r, top + g.lane - 7.0, &b.kind, icon, sig, on, bad, touch);
        } else {
            paint_block(&q, *r, b, on, bad, app, v, &song, &tempo, &g);
        }
        if on && touch && !is_flag(&b.kind) {
            for h in handle_rects(*r) {
                p.rect_filled(h, 6.0, theme::accent());
                for dx in [-2.0, 2.0] {
                    let x = h.center().x + dx;
                    let c = h.center().y;
                    let line = Stroke::new(2.0, theme::on_accent().gamma_multiply(0.7));
                    p.line_segment([pos2(x, c - 8.0), pos2(x, c + 8.0)], line);
                }
            }
        }
    }
    if let Some(u) = &v.tl.stopped
        && let Some(block) = u.block().filter(|b| b.0 == scene)
        && let Some(r) = rects.get(block.1)
    {
        p.rect_stroke(r.expand(2.0), 7.0, Stroke::new(1.5, theme::problem()), StrokeKind::Outside);
    }
    if let Some(gh) = &ghost {
        let mut q = p.clone();
        q.multiply_opacity(0.5);
        let top = g.top(gh.row);
        let r = block_rect(&q, &g, &song, gh, top, touch, false);
        if is_flag(&gh.kind) {
            let (icon, sig) = look(app, &gh.kind);
            paint_flag(&q, r, top + g.lane - 7.0, &gh.kind, icon, sig, false, false, touch);
        } else {
            paint_block(&q, r, gh, false, false, app, v, &song, &tempo, &g);
        }
    }
    paint_range_over(&p, &g, app.ui.range, &shown, &song, &rects, v.tl.previewing, app);
    if let Some(s) = v.tl.spot {
        paint_spot(&p, &g, s);
    }
    if let Some(Gesture::Marquee { origin, .. }) = &v.tl.gesture
        && let Some(at) = pos
    {
        let m = Rect::from_two_pos(*origin, at);
        p.rect(m, 0.0, theme::accent().gamma_multiply(0.1), Stroke::new(1.0, theme::accent()), StrokeKind::Inside);
    }
    let looped = app.ui.looping.then(|| app.ui.range.unwrap_or((0.0, song.len(scene.as_deref()))));
    paint_ruler(&p, &g, &tempo, beats, &uses, &overlaps, app.ui.range, looped, v.tl.stopped.as_ref(), touch);
    paint_playhead(&p, &g, app, v);
    if !touch
        && resp.hovered()
        && v.tl.gesture.is_none()
        && let Some(at) = ui.input(|i| i.pointer.hover_pos()).filter(|a| a.y < rect.top() + NUMBERS)
    {
        let beat = snap(&v.tl, &tempo, g.beat(at.x));
        widgets::cursor(
            &p,
            g.at(beat),
            rect.top(),
            rect.bottom(),
            &position(&tempo, beat, grid(&v.tl, &tempo, beat)),
            rect,
        );
    }
    if let (Some(u), Some(at)) = (&v.tl.stopped, pos) {
        paint_stop_tip(&p, at, u, &tempo, rect);
    }
    overlap_message(ui, app, v, &g, &resp, &rects, &overlaps, &scene, &tempo, pos);
    quick_actions(ui, app, v, services, &g, &rects);
    if let Some(s) = enter {
        app.cue(Some(name), Some(&s));
    }
    follow(app, v, &g);
}

/// Scrolling by wheel, trackpad and two fingers; Ctrl+wheel and pinches zoom around the pointer.
fn wheel_and_pinch(ui: &Ui, v: &mut View, resp: &egui::Response, g: &mut Geo, t: &Timeline) {
    let rows = shown_rows(t) as f32;
    let room = (RULER + rows * g.lane - g.rect.height()).max(0.0);
    let fingers = ui.ctx().multi_touch().is_some_and(|m| g.rect.contains(m.start_pos));
    if let Some(p) = widgets::pinch(ui, g.rect, resp.contains_pointer()) {
        if (p.zoom - 1.0).abs() > 1e-3 {
            let beat = g.beat(p.at.x);
            let px = (g.px * p.zoom).clamp(MIN_ZOOM, MAX_ZOOM);
            v.tl.zoom = px;
            v.tl.x = (PAD + beat as f32 * px - (p.at.x - g.rect.left())).max(0.0);
            if fingers {
                v.tl.gesture = None;
            }
        }
        v.tl.x -= p.pan.x;
        v.tl.y -= p.pan.y;
    }
    if resp.contains_pointer() && !fingers {
        let d = ui.input(|i| i.smooth_scroll_delta);
        if d != Vec2::ZERO {
            if d.x.abs() > d.y.abs() || room <= 0.0 {
                v.tl.x -= if d.x.abs() > d.y.abs() { d.x } else { d.y };
            } else {
                v.tl.y -= d.y;
            }
        }
    }
    v.tl.x = v.tl.x.max(0.0);
    v.tl.y = v.tl.y.clamp(0.0, room);
    (g.px, g.x, g.y) = (v.tl.zoom, v.tl.x, v.tl.y);
}

/// Scrolls the least that shows `r`: the selection's first block to last, or a beat.
fn reveal(tl: &mut Tl, g: &Geo, r: Reveal, t: &Timeline, song: &Song, selected: &[usize]) {
    let picked = || selected.iter().filter_map(|i| t.blocks.get(*i));
    let (a, z, rows) = match r {
        Reveal::Beat(b) => (b, b, None),
        Reveal::Selection => {
            let Some(a) = picked().map(|b| b.at).reduce(f64::min) else { return };
            let z = picked().map(|b| b.at + song.block_len(b)).fold(a, f64::max);
            let top = picked().map(|b| b.row).min().unwrap_or(0);
            let bottom = picked().map(|b| b.row).max().unwrap_or(0);
            (a, z, Some((top, bottom)))
        }
    };
    let (w, margin) = (g.rect.width(), 40.0);
    let left = PAD + a as f32 * g.px - tl.x;
    let right = PAD + z as f32 * g.px - tl.x;
    let dx = if left < margin {
        left - margin
    } else if right > w - margin {
        (right - (w - margin)).min(left - margin)
    } else {
        0.0
    };
    tl.x = (tl.x + dx).max(0.0);
    if let Some((top, bottom)) = rows {
        let h = g.rect.height() - RULER;
        let (y0, y1) = (top as f32 * g.lane - tl.y, (bottom + 1) as f32 * g.lane - tl.y);
        let dy = if y0 < 0.0 {
            y0
        } else if y1 > h {
            (y1 - h).min(y0)
        } else {
            0.0
        };
        tl.y = (tl.y + dy).max(0.0);
    }
}

/// While playing, the view turns the page when the playhead leaves it.
fn follow(app: &App, v: &mut View, g: &Geo) {
    if crate::playing(app) && v.tl.gesture.is_none() {
        let x = g.at(app.engine.shared().beat());
        if x > g.rect.right() - 20.0 || x < g.rect.left() {
            v.tl.x = (app.engine.shared().beat() as f32 * g.px - 40.0).max(0.0);
        }
    }
}

fn clip_secs(app: &mut App, b: &Block) -> Option<f64> {
    match &b.kind {
        BlockKind::Audio(a) => app.engine.audio_clip(&app.project.root.join(&a.file)).ok().map(|c| c.seconds()),
        _ => None,
    }
}

/// What a press that moved becomes.
#[allow(clippy::too_many_arguments)]
fn begin(
    app: &mut App,
    v: &View,
    t: &Timeline,
    hit: Hit,
    origin: Pos2,
    ruler: f64,
    selected: bool,
    touch: bool,
    copy: bool,
    adding: bool,
) -> Option<Gesture> {
    let geo_from = v.tl.select_mode;
    match hit {
        Hit::Block(i, Part::Body) => {
            if touch && !selected && !geo_from {
                return Some(Gesture::Scroll { last: origin });
            }
            if !app.ui.blocks.contains(&i) {
                app.ui.blocks = vec![i];
                app.ui.range = None;
            }
            let start = app.ui.blocks.iter().filter_map(|k| t.blocks.get(*k).map(|b| (*k, b.at, b.row))).collect();
            Some(Gesture::Move { held: i, start, origin, copy })
        }
        Hit::Block(i, part @ (Part::Left | Part::Right)) => {
            let block = t.blocks.get(i)?.clone();
            Some(Gesture::Trim { i, left: part == Part::Left, block, origin })
        }
        Hit::Block(i, part @ (Part::FadeIn | Part::FadeOut)) => {
            let block = t.blocks.get(i)?.clone();
            Some(Gesture::Fade { i, out: part == Part::FadeOut, block })
        }
        Hit::Lane(_) => {
            if touch && !geo_from {
                return Some(Gesture::Scroll { last: origin });
            }
            let base = if adding || geo_from { app.ui.blocks.clone() } else { Vec::new() };
            app.ui.range = None;
            Some(Gesture::Marquee { origin, base })
        }
        Hit::Ruler(_) => {
            app.ui.blocks.clear();
            Some(Gesture::Range { from: ruler })
        }
        Hit::Knob(left) => {
            let (a, z) = app.ui.range?;
            Some(Gesture::Range { from: if left { z } else { a } })
        }
        Hit::Mark(_) => None,
    }
}

/// What a release does.
#[allow(clippy::too_many_arguments)]
fn finish(
    app: &mut App,
    v: &mut View,
    gesture: Option<Gesture>,
    tl: &Timeline,
    shown: &Timeline,
    tempo: &TempoMap,
    touch: bool,
    ctrl: bool,
    shift: bool,
    song: &Song,
    uses: &[TempoUse],
    enter: &mut Option<String>,
) {
    match gesture {
        Some(Gesture::Press { hit, was_selected, held, .. }) if !held => match hit {
            Hit::Ruler(beat) => {
                let beat = snap(&v.tl, tempo, beat);
                if shift {
                    let from = app.ui.range.map_or(v.start, |r| r.0);
                    let until = app.ui.range.map_or(v.start, |r| r.1);
                    app.ui.range = Some((from.min(beat), until.max(beat)));
                    app.ui.blocks.clear();
                } else if touch && app.ui.range.is_some_and(|(a, z)| beat >= a && beat <= z) {
                    v.tl.quick = true;
                } else {
                    app.ui.range = None;
                    app.engine.seek(beat);
                    v.start = beat;
                }
            }
            Hit::Mark(k) => {
                if let Some(block) = uses.get(k).and_then(TempoUse::block).cloned() {
                    select_elsewhere(app, block);
                }
            }
            Hit::Block(i, _) if touch => {
                app.ui.range = None;
                if v.tl.select_mode {
                    match app.ui.blocks.iter().position(|s| *s == i) {
                        Some(k) => _ = app.ui.blocks.remove(k),
                        None => app.ui.blocks.push(i),
                    }
                } else if was_selected {
                    v.tl.quick = !v.tl.quick;
                } else {
                    app.ui.blocks = vec![i];
                    v.tl.quick = false;
                }
            }
            Hit::Block(i, _) => {
                if shift {
                    press_block(app, v, i, false, true, tl, song);
                } else if !ctrl {
                    app.ui.blocks = vec![i];
                }
            }
            Hit::Lane(_) => {
                if !v.tl.select_mode {
                    app.ui.blocks.clear();
                    app.ui.range = None;
                }
                v.tl.quick = false;
            }
            Hit::Knob(_) => {}
        },
        Some(Gesture::Move { start, copy, .. }) => {
            if shown.blocks != tl.blocks {
                let blocks = shown.blocks.clone();
                let n = tl.blocks.len();
                let verb = if copy { "copied" } else { "moved" };
                let done = actions::edit(app, v, "Move block", verb, |s, sc| {
                    if let Some(t) = s.timeline_mut(sc) {
                        t.blocks = blocks;
                    }
                });
                if done.is_some() && copy {
                    app.ui.blocks = (n..n + start.len()).collect();
                }
            }
        }
        Some(Gesture::Trim { i, .. } | Gesture::Fade { i, .. }) => {
            if let Some(b) = shown.blocks.get(i).cloned().filter(|b| tl.blocks.get(i) != Some(b)) {
                actions::edit(app, v, "Trim block", "changed", |s, sc| {
                    if let Some(x) = s.timeline_mut(sc).and_then(|t| t.blocks.get_mut(i)) {
                        *x = b;
                    }
                });
            }
        }
        Some(Gesture::Range { .. }) => {
            // The playhead goes to its start: Space plays it, Loop loops it.
            if let Some((a, _)) = app.ui.range {
                app.engine.seek(a);
                v.start = a;
                app.apply_loop();
            }
        }
        _ => {}
    }
    let _ = enter;
}

/// Selects a block of any timeline, opening its scene if needed.
fn select_elsewhere(app: &mut App, block: BlockRef) {
    let (scene, i) = block;
    if scene != app.ui.scene {
        let song = app.ui.open.clone();
        app.cue(song.as_deref(), scene.as_deref());
    }
    app.ui.blocks = vec![i];
}

/// Opens the menu of what a right-click hit.
fn context(app: &mut App, v: &mut View, services: &Services, hit: Hit, at: Pos2, g: &Geo, tempo: &TempoMap) {
    let beat = g.beat(at.x);
    if let Some((a, z)) = app.ui.range.filter(|(a, z)| beat >= *a && beat <= *z) {
        v.menu = Some(actions::range_menu(app, v, at, (a, z)));
        return;
    }
    match hit {
        Hit::Block(i, _) => {
            if !app.ui.blocks.contains(&i) {
                app.ui.blocks = vec![i];
                app.ui.range = None;
                v.tl.anchor = Some(i);
            }
            v.menu = actions::block_menu(app, at);
        }
        Hit::Lane(spot) => {
            app.ui.blocks.clear();
            app.ui.range = None;
            let spot = Spot { beat: snap(&v.tl, tempo, spot.beat), row: spot.row };
            v.tl.spot = Some(spot);
            v.menu = Some(actions::empty_menu(app, v, at, spot, services));
        }
        _ => {}
    }
}

/// A browser item over the lanes shows where it would land; what it overlaps there moves down a
/// lane. Release does what the preview shows.
fn drop_preview(
    ui: &Ui,
    app: &mut App,
    v: &mut View,
    g: &Geo,
    resp: &egui::Response,
    tempo: &TempoMap,
    shown: &mut Timeline,
) -> Option<Block> {
    let drag = egui::DragAndDrop::payload::<Drag>(ui.ctx())?;
    let pos = ui.ctx().pointer_interact_pos().filter(|p| g.lanes().contains(*p) && resp.contains_pointer())?;
    let at = snap(&v.tl, tempo, g.beat(pos.x));
    let mut b = songs::new_block(app, &drag, at, tempo)?;
    b.row = g.row(pos.y);
    if ui.input(|i| i.pointer.any_released()) && egui::DragAndDrop::take_payload::<Drag>(ui.ctx()).is_some() {
        songs::drop_block(app, v, b);
        return None;
    }
    let song = app.ui.open.as_ref().and_then(|s| app.project.songs.get(s))?;
    let mut spans: Vec<(u32, f64, f64)> =
        shown.blocks.iter().map(|x| (x.row, x.at, x.at + song.block_len(x).max(1.0))).collect();
    spans.push((b.row, b.at, b.at + song.block_len(&b).max(1.0)));
    let moved = [spans.len() - 1];
    for (x, row) in shown.blocks.iter_mut().zip(make_room(&spans, &moved)) {
        x.row = row;
    }
    Some(b)
}

/// Bars in the ruler and down the lanes; beats when there is room.
fn paint_grid(p: &Painter, g: &Geo, tempo: &TempoMap, rows: u32, beats: f64) {
    let rect = g.rect;
    let top = rect.top() + RULER;
    for r in 1..=rows {
        let y = g.top(r);
        if y > top && y < rect.bottom() {
            p.line_segment([pos2(rect.left(), y), pos2(rect.right(), y)], Stroke::new(1.0, theme::edge()));
        }
    }
    let first = (f64::from(g.x / g.px).floor() - 1.0).max(0.0);
    let mut beat = first;
    while beat < beats {
        let x = g.at(beat);
        if x > rect.right() {
            break;
        }
        let (_, b) = tempo.bar_beat(beat);
        if (b - 1.0).abs() < 1e-6 {
            p.line_segment([pos2(x, top), pos2(x, rect.bottom())], Stroke::new(1.0, theme::grid_bar()));
        } else if g.px >= 8.0 {
            p.line_segment([pos2(x, top), pos2(x, rect.bottom())], Stroke::new(1.0, theme::grid_beat()));
        }
        beat += 1.0;
    }
}

/// Bar numbers, then the tempo row: every change of the song, wherever it lives.
#[allow(clippy::too_many_arguments)]
fn paint_ruler(
    p: &Painter,
    g: &Geo,
    tempo: &TempoMap,
    beats: f64,
    uses: &[TempoUse],
    overlaps: &[Overlap],
    range: Option<(f64, f64)>,
    looped: Option<(f64, f64)>,
    stopped: Option<&TempoUse>,
    touch: bool,
) {
    let rect = g.rect;
    let ruler = Rect::from_min_size(rect.min, vec2(rect.width(), RULER));
    p.rect_filled(ruler, 0.0, theme::panel());
    if let Some((a, z)) = range {
        let r = Rect::from_min_max(pos2(g.at(a), rect.top()), pos2(g.at(z), rect.top() + RULER));
        p.rect_filled(r, 0.0, theme::accent().gamma_multiply(0.24));
    }
    let bar_px = g.px * bar_len(tempo.sig_at(0.0)) as f32;
    let every = [1, 2, 4, 8, 16, 32].into_iter().find(|n| *n as f32 * bar_px >= 28.0).unwrap_or(64);
    let mut beat = (f64::from(g.x / g.px).floor() - 1.0).max(0.0);
    while beat < beats {
        let x = g.at(beat);
        if x > rect.right() {
            break;
        }
        let (bar, b) = tempo.bar_beat(beat);
        if (b - 1.0).abs() < 1e-6 {
            p.line_segment([pos2(x, rect.top()), pos2(x, rect.top() + RULER)], Stroke::new(1.0, theme::grid_bar()));
            if (bar - 1) % every == 0 {
                let at = pos2(x + 4.0, rect.top() + 4.0);
                theme::text(p, at, Align2::LEFT_TOP, &bar.to_string(), 11.0, 500.0, theme::text3());
            }
        }
        beat += 1.0;
    }
    if let Some((a, z)) = looped {
        let r = Rect::from_min_max(pos2(g.at(a), rect.top()), pos2(g.at(z), rect.top() + 5.0));
        p.rect_filled(r, egui::CornerRadius { nw: 0, ne: 0, sw: 3, se: 3 }, theme::text2());
    }
    let row_top = rect.top() + NUMBERS;
    let late = |u: &TempoUse| overlaps.iter().any(|o| o.late.start == u.start && o.late.tempo == u.tempo);
    for (u, (at, end, text)) in uses.iter().zip(marks(uses)) {
        let hit = stopped.is_some_and(|s| s.start == u.start && s.tempo == u.tempo);
        let bad = late(u);
        let color = if bad { theme::problem_text() } else { theme::tempo().text };
        let line = if bad { theme::problem() } else { theme::tempo().edge };
        let x = g.at(at);
        p.line_segment([pos2(x, row_top), pos2(x, row_top + 16.0)], Stroke::new(1.0, line));
        if let Some(e) = end {
            let xe = g.at(e);
            let last = u.tempo.points.last().map_or(0.0, |q| q.bpm);
            let first = u.tempo.points.first().map_or(0.0, |q| q.bpm);
            let (y0, y1) = if last < first { (row_top + 2.0, row_top + 14.0) } else { (row_top + 14.0, row_top + 2.0) };
            p.line_segment([pos2(x, y0), pos2(xe, y1)], Stroke::new(1.5, theme::tempo().text));
            p.line_segment([pos2(xe, row_top), pos2(xe, row_top + 16.0)], Stroke::new(1.0, line));
            theme::text(
                p,
                pos2(xe + 4.0, row_top + 8.0),
                Align2::LEFT_CENTER,
                &format!("{last:.0}"),
                11.0,
                600.0,
                color,
            );
        } else {
            let label = match (hit, u.scene()) {
                (true, Some(s)) => format!("{text} · in {s}"),
                _ => text,
            };
            let at = pos2(x + 4.0, row_top + 8.0);
            let g = theme::galley(p, &label, 11.0, 600.0, 200.0);
            let r = Align2::LEFT_CENTER.anchor_size(at, g.size());
            if hit {
                p.rect(
                    r.expand2(vec2(3.0, 1.0)),
                    4.0,
                    theme::problem_fill(),
                    Stroke::new(1.5, theme::problem()),
                    StrokeKind::Outside,
                );
            }
            p.galley(r.min, g, if hit { theme::problem_light() } else { color });
        }
    }
    p.line_segment(
        [pos2(rect.left(), rect.top() + RULER), pos2(rect.right(), rect.top() + RULER)],
        Stroke::new(1.0, theme::edge()),
    );
    if let (Some((a, z)), true) = (range, touch) {
        for x in [g.at(a), g.at(z)] {
            let c = pos2(x, rect.top() + 20.0);
            p.circle(c, 10.0, theme::accent(), Stroke::new(3.0, theme::panel()));
        }
    }
}

fn paint_range_under(p: &Painter, g: &Geo, range: Option<(f64, f64)>) {
    if let Some((a, z)) = range {
        let r = Rect::from_min_max(pos2(g.at(a), g.rect.top() + RULER), pos2(g.at(z), g.rect.bottom()));
        p.rect_filled(r, 0.0, theme::accent().gamma_multiply(0.07));
    }
}

/// Where a block would be added: a faint line down the lanes, clearer in its own.
fn paint_spot(p: &Painter, g: &Geo, s: Spot) {
    let x = g.at(s.beat);
    let line = |a: f32, b: f32, w: f32, fade: f32| {
        p.line_segment([pos2(x, a), pos2(x, b)], Stroke::new(w, theme::accent().gamma_multiply(fade)));
    };
    line(g.rect.top() + RULER, g.rect.bottom(), 1.0, 0.25);
    line(g.top(s.row).max(g.rect.top() + RULER), g.top(s.row + 1).min(g.rect.bottom()), 2.0, 0.7);
}

/// A dashed line down a block: where it would be cut.
fn cut_line(p: &Painter, x: f32, r: Rect) {
    let pts = [pos2(x, r.top() + 2.0), pos2(x, r.bottom() - 2.0)];
    p.extend(Shape::dashed_line(&pts, Stroke::new(2.0, theme::accent()), 4.0, 3.0));
}

/// The time selection's edges, the cuts it would make, and what a menu is about to split.
#[allow(clippy::too_many_arguments)]
fn paint_range_over(
    p: &Painter,
    g: &Geo,
    range: Option<(f64, f64)>,
    t: &Timeline,
    song: &Song,
    rects: &[Rect],
    previewing: bool,
    app: &App,
) {
    if let Some((a, z)) = range {
        for x in [g.at(a), g.at(z)] {
            p.line_segment(
                [pos2(x, g.rect.top() + RULER), pos2(x, g.rect.bottom())],
                Stroke::new(1.0, theme::accent()),
            );
        }
        for (b, r) in t.blocks.iter().zip(rects) {
            let len = song.block_len(b);
            for e in [a, z] {
                if e > b.at + 0.01 && e < b.at + len - 0.01 {
                    cut_line(p, g.at(e), *r);
                }
            }
        }
    }
    if previewing {
        let beat = app.engine.shared().beat();
        for i in &app.ui.blocks {
            if song.can_split(app.ui.scene.as_deref(), *i, beat)
                && let Some(r) = rects.get(*i)
            {
                cut_line(p, g.at(beat), *r);
            }
        }
    }
}

fn paint_playhead(p: &Painter, g: &Geo, app: &App, v: &View) {
    let rect = g.rect;
    let start = match v.play_from {
        songs::PlayFrom::Playhead => None,
        songs::PlayFrom::Selection => Some(v.picked.unwrap_or(0.0)),
        songs::PlayFrom::LastStart => Some(v.start),
    };
    if let Some(s) = start {
        let x = g.at(s);
        if x >= rect.left() {
            let tri = vec![pos2(x - 5.0, rect.top() + 1.0), pos2(x + 5.0, rect.top() + 1.0), pos2(x, rect.top() + 9.0)];
            p.add(Shape::closed_line(tri, Stroke::new(1.5, theme::accent())));
        }
    }
    let x = g.at(app.engine.shared().beat());
    if x >= rect.left() - 6.0 {
        p.rect_filled(
            Rect::from_min_max(pos2(x - 1.5, rect.top()), pos2(x + 1.5, rect.bottom())),
            2.0,
            theme::accent(),
        );
        let tri = vec![pos2(x - 6.0, rect.top()), pos2(x + 6.0, rect.top()), pos2(x, rect.top() + 10.0)];
        p.add(Shape::convex_polygon(tri, theme::accent(), Stroke::NONE));
    }
}

/// Why a block being dragged stopped.
fn paint_stop_tip(p: &Painter, at: Pos2, other: &TempoUse, tempo: &TempoMap, within: Rect) {
    let text = match other.scene() {
        Some(s) => format!("Overlaps the change in {s} at bar {}", tempo.bar_beat(other.start + 1e-9).0),
        None => format!("Overlaps {}", other.tempo.name()),
    };
    let g = theme::galley(p, &text, 12.5, 600.0, 320.0);
    let size = g.size() + vec2(32.0, 12.0);
    let mut r = Rect::from_min_size(at + vec2(16.0, 12.0), size);
    if r.right() > within.right() {
        r = r.translate(vec2(-size.x - 32.0, 0.0));
    }
    let r = r.translate(vec2(0.0, (within.bottom() - r.bottom()).min(0.0)));
    p.rect(r, 7.0, theme::problem_fill(), Stroke::new(1.0, theme::problem_edge()), StrokeKind::Inside);
    let icon = Rect::from_center_size(pos2(r.left() + 16.0, r.center().y), Vec2::splat(13.0));
    icons::paint(p, icon, Icon::Warn, theme::problem_light());
    p.galley(pos2(r.left() + 28.0, r.center().y - g.size().y / 2.0), g, theme::problem_light());
}

/// A block's icon and colors; a patch change takes its patch's.
fn look(app: &App, kind: &BlockKind) -> (Icon, theme::Signal) {
    match kind {
        BlockKind::Preset(p) => crate::chain::patch_look(&app.project, &p.name),
        kind => (Icon::Tempo, theme::block(kind)),
    }
}

/// The "Overlaps" badge; returns its width.
fn badge(p: &Painter, x: f32, y: f32) -> f32 {
    let g = theme::galley(p, "Overlaps", 11.0, 700.0, 100.0);
    let r = Rect::from_min_size(pos2(x, y - 9.0), vec2(g.size().x + 27.0, 18.0));
    p.rect_filled(r, 9.0, theme::problem_fill());
    let icon = Rect::from_center_size(pos2(r.left() + 12.0, y), Vec2::splat(11.0));
    icons::paint(p, icon, Icon::Warn, theme::problem_light());
    p.galley(pos2(r.left() + 21.0, y - g.size().y / 2.0), g, theme::problem_light());
    r.width()
}

/// A patch change or an instant tempo change: a flag on a pole.
#[allow(clippy::too_many_arguments)]
fn paint_flag(
    p: &Painter,
    r: Rect,
    bottom: f32,
    kind: &BlockKind,
    icon: Icon,
    sig: theme::Signal,
    selected: bool,
    bad: bool,
    touch: bool,
) {
    let pole = if bad { theme::problem() } else { sig.color };
    p.rect_filled(Rect::from_min_max(r.min, pos2(r.left() + 2.0, bottom)), 1.0, pole);
    p.rect_filled(r, 6.0, sig.fill);
    if bad {
        p.rect_stroke(r, 6.0, Stroke::new(1.5, theme::problem()), StrokeKind::Inside);
    }
    if selected {
        p.rect_stroke(r.expand(1.0), 7.0, Stroke::new(2.0, theme::accent()), StrokeKind::Outside);
    }
    let i = Rect::from_center_size(pos2(r.left() + 16.5, r.center().y), Vec2::splat(13.0));
    icons::paint(p, i, icon, sig.text);
    let font = if touch { 13.0 } else { 12.0 };
    let t = theme::text_max(
        p,
        pos2(r.left() + 29.0, r.center().y),
        Align2::LEFT_CENTER,
        &flag_text(kind),
        font,
        600.0,
        sig.text,
        240.0,
    );
    if bad {
        badge(p, t.right() + 6.0, r.center().y);
    }
}

/// The shape of a fade on a block.
fn paint_fade(p: &Painter, body: Rect, w: f32, out: bool) {
    let (x0, x1) = if out { (body.right(), body.right() - w) } else { (body.left(), body.left() + w) };
    let tri = vec![pos2(x0, body.top()), pos2(x1, body.top()), pos2(x0, body.bottom())];
    p.add(Shape::convex_polygon(tri, theme::field().gamma_multiply(0.72), Stroke::NONE));
    p.line_segment([pos2(x0, body.bottom()), pos2(x1, body.top())], Stroke::new(1.5, theme::text1()));
}

/// A clip, a scene or a tempo curve: a box as long as it plays.
#[allow(clippy::too_many_arguments)]
fn paint_block(
    p: &Painter,
    r: Rect,
    b: &Block,
    selected: bool,
    bad: bool,
    app: &mut App,
    v: &mut View,
    song: &Song,
    tempo: &TempoMap,
    g: &Geo,
) {
    let sig = theme::block(&b.kind);
    p.rect(r, 7.0, sig.fill, Stroke::new(1.0, if bad { theme::problem() } else { sig.edge }), StrokeKind::Inside);
    if bad {
        p.rect_stroke(r.shrink(1.0), 6.0, Stroke::new(1.0, theme::problem()), StrokeKind::Inside);
    }
    if selected {
        p.rect_stroke(r.expand(1.0), 8.0, Stroke::new(2.0, theme::accent()), StrokeKind::Outside);
    }
    let q = p.with_clip_rect(r.shrink(1.0).intersect(p.clip_rect()));
    let (icon, name) = match &b.kind {
        BlockKind::Audio(a) => (Icon::Audio, songs::stem(&a.file)),
        BlockKind::Midi(m) => (Icon::Midi, songs::stem(&m.file)),
        BlockKind::Scene(s) => (Icon::Scene, s.clone()),
        BlockKind::Tempo(t) => (Icon::Tempo, t.label()),
        BlockKind::Preset(_) => (Icon::Keyboard, String::new()),
    };
    icons::paint(&q, Rect::from_min_size(pos2(r.left() + 8.0, r.top() + 6.0), Vec2::splat(13.0)), icon, sig.color);
    // Where there isn't room for both, the badge says more than the name.
    let room = (r.width() - if bad { 33.0 + BADGE } else { 33.0 }).max(1.0);
    let at = pos2(r.left() + 27.0, r.top() + 12.5);
    let name = if bad && room < 30.0 { "" } else { name.as_str() };
    let label = theme::text_max(&q, at, Align2::LEFT_CENTER, name, 12.0, 600.0, sig.text, room);
    let looped = match &b.kind {
        BlockKind::Midi(m) => m.looped,
        BlockKind::Audio(a) => a.looped,
        BlockKind::Scene(s) => song.scenes.get(s).is_some_and(|t| t.looped),
        _ => false,
    };
    let mut right = label.right() + 6.0;
    if looped {
        icons::paint(&q, Rect::from_min_size(pos2(right, r.top() + 6.0), Vec2::splat(12.0)), Icon::Loop, sig.text);
        right += 18.0;
    }
    if bad {
        badge(&q, right, r.top() + 12.5);
    }
    let body = Rect::from_min_max(pos2(r.left(), r.top() + 21.0), pos2(r.right(), r.bottom() - 4.0));
    match &b.kind {
        BlockKind::Audio(a) => {
            let len = song.block_len(b);
            let secs = blocks::clip_seconds(app, &a.file).max(0.01);
            let span = a.file_seconds(tempo, b.offset, b.at, b.at + len);
            let reverse = a.reverse;
            let (offset, looped) = (b.offset, a.looped);
            if let Some(peaks) = blocks::peaks(app, v, &a.file) {
                blocks::wave(
                    &q,
                    body,
                    peaks,
                    blocks::Span { secs, from: offset, span, looped, reverse },
                    sig.color.gamma_multiply(0.75),
                );
            }
            let px = g.px;
            if a.fade_in.len > 0.0 {
                paint_fade(&q, body, a.fade_in.len as f32 * px, false);
            }
            if a.fade_out.len > 0.0 {
                paint_fade(&q, body, a.fade_out.len as f32 * px, true);
            }
            if selected {
                for out in [false, true] {
                    let c = fade_handle(r, a, px, out);
                    p.circle(c, 7.0, theme::text1(), Stroke::new(2.0, theme::field()));
                }
            }
        }
        BlockKind::Midi(m) => {
            let notes = crate::midi::notes_of(app, &m.file);
            let len = song.block_len(b);
            let bar = bar_len(tempo.sig_at(b.at));
            let beats = notes.iter().map(|n| n.start + n.len).fold(0.0, f64::max);
            let own = (beats / bar).ceil().max(1.0) * bar;
            let period = if m.looped { Some(if m.loop_len > 0.0 { m.loop_len } else { own }) } else { None };
            blocks::notes(&q, body.shrink2(vec2(0.0, 2.0)), &notes, len, b.offset, period, sig.text);
        }
        BlockKind::Scene(s) => {
            if let Some(t) = song.scenes.get(s) {
                let period = t.looped.then(|| song.len(Some(s)));
                preview(&q, r, t, song, g.px, b.offset, period);
            }
        }
        BlockKind::Tempo(t) => paint_curve(&q, r, t),
        BlockKind::Preset(_) => {}
    }
}

/// What a scene holds, in miniature: ticks for what is instant, a strip per clip. `period`: it
/// loops, pass after pass with a line between them.
pub(crate) fn preview(p: &Painter, r: Rect, t: &Timeline, song: &Song, px: f32, offset: f64, period: Option<f64>) {
    let (first, last, each) = match period.filter(|l| *l > 0.0) {
        Some(l) => {
            let end = (offset + f64::from(r.width() / px)) / l;
            ((offset / l).floor() as u32, end.ceil().min(1024.0) as u32, l)
        }
        None => (0, 1, f64::INFINITY),
    };
    for pass in first..last {
        let start = if period.is_some() { f64::from(pass) * each } else { 0.0 };
        if pass > first {
            let x = r.left() + 3.0 + (start - offset) as f32 * px;
            let line = Stroke::new(1.0, Color32::from_white_alpha(70));
            p.line_segment([pos2(x, r.top() + 22.0), pos2(x, r.bottom() - 4.0)], line);
        }
        for b in &t.blocks {
            let at = start + b.at - offset;
            let len = song.block_len(b).min(each - b.at) as f32;
            let x = r.left() + 3.0 + at as f32 * px;
            match &b.kind {
                BlockKind::Preset(_) => {
                    _ = p.rect_filled(
                        Rect::from_min_size(pos2(x, r.top() + 26.0), vec2(3.0, 12.0)),
                        1.0,
                        theme::instrument().color,
                    )
                }
                BlockKind::Tempo(_) => {
                    let c = theme::tempo().text;
                    p.rect_filled(Rect::from_min_size(pos2(x + 4.0, r.top() + 26.0), vec2(3.0, 12.0)), 1.0, c);
                }
                BlockKind::Audio(_) | BlockKind::Midi(_) | BlockKind::Scene(_) => {
                    let y = if matches!(b.kind, BlockKind::Audio(_)) { 40.0 } else { 32.0 };
                    let sig = theme::block(&b.kind);
                    let w = (len * px - 6.0).max(4.0);
                    p.rect_filled(Rect::from_min_size(pos2(x, r.top() + y), vec2(w, 4.0)), 2.0, sig.color);
                }
            }
        }
    }
}

/// A tempo curve inside its block.
fn paint_curve(p: &Painter, r: Rect, t: &TempoBlock) {
    let lo = t.points.iter().map(|x| x.bpm).fold(f64::MAX, f64::min);
    let hi = t.points.iter().map(|x| x.bpm).fold(f64::MIN, f64::max);
    let len = t.len().max(0.01);
    let h = r.height();
    let y = |bpm: f64| {
        if hi > lo {
            r.top() + 24.0 + ((hi - bpm) / (hi - lo)) as f32 * (h - 32.0)
        } else {
            r.top() + 24.0 + (h - 30.0) / 2.0
        }
    };
    let x = |at: f64| (r.left() + (at / len) as f32 * r.width()).clamp(r.left() + 5.0, r.right() - 5.0);
    let steps = 40;
    let line: Vec<Pos2> = (0..=steps)
        .map(|k| {
            let at = len * f64::from(k) / f64::from(steps);
            pos2(x(at), y(t.bpm_at(at)))
        })
        .collect();
    p.add(Shape::line(line, Stroke::new(1.75, theme::tempo().text)));
    for q in &t.points {
        p.circle_filled(pos2(x(q.at), y(q.bpm)), 3.0, theme::tempo().text);
    }
}

/// "Bar 5", "Bar 5.3" or "Bar 5.3.2" (sixteenths), as fine as `grid`; with the time when off.
fn position(tempo: &TempoMap, beat: f64, grid: f64) -> String {
    let (bar, b) = tempo.bar_beat(beat + 1e-9);
    let n = b.floor() as i64;
    if grid >= bar_len(tempo.sig_at(beat)) {
        format!("Bar {bar}")
    } else if grid >= 1.0 {
        format!("Bar {bar}.{n}")
    } else if grid > 0.0 {
        format!("Bar {bar}.{n}.{}", (b.fract() * 4.0 + 1e-6).floor() as i64 + 1)
    } else {
        format!("Bar {bar}.{n} · {}", widgets::clock(tempo.seconds_at(beat)))
    }
}

/// An overlap explains itself: on hover, or on tap, two lines and two ways out.
#[allow(clippy::too_many_arguments)]
fn overlap_message(
    ui: &Ui,
    app: &mut App,
    v: &mut View,
    g: &Geo,
    resp: &egui::Response,
    rects: &[Rect],
    overlaps: &[Overlap],
    scene: &Option<String>,
    tempo: &TempoMap,
    pos: Option<Pos2>,
) {
    let under = pos.filter(|_| resp.contains_pointer()).and_then(|at| {
        (0..rects.len()).find(|i| {
            rects.get(*i).is_some_and(|r| r.contains(at)) && overlaps.iter().any(|o| o.touches(&(scene.clone(), *i)))
        })
    });
    if v.tl.gesture.is_some() {
        v.tl.overlap = None;
        return;
    }
    // No hover on touch: a tap opens it, the next press elsewhere closes it.
    let touch = v.fit.touch;
    let pressed = ui.input(|i| i.pointer.primary_pressed());
    match (under, v.tl.overlap) {
        (Some(i), _) => v.tl.overlap = Some((i, 30)),
        (None, Some(_)) if touch && !pressed => {}
        (None, Some((i, n))) if n > 0 && !touch => v.tl.overlap = Some((i, n - 1)),
        _ => v.tl.overlap = None,
    }
    let Some((i, _)) = v.tl.overlap else { return };
    let Some(o) = overlaps.iter().find(|o| o.touches(&(scene.clone(), i))) else { return };
    let Some(r) = rects.get(i) else { return };
    let mine = o.early.block() == Some(&(scene.clone(), i));
    let other = if mine { &o.late } else { &o.early };
    let bar = |b: f64| tempo.bar_beat(b + 1e-9).0;
    let title = if other.tempo.is_curve() {
        format!("Overlaps {} (bars {} to {})", other.tempo.name(), bar(other.start), bar(other.end))
    } else {
        format!("Overlaps {} (bar {})", other.tempo.name(), bar(other.start))
    };
    let detail = format!("From bar {}, {} plays.", bar(o.late.start), o.late.tempo.name());
    let (mut pick, mut shift) = (false, false);
    let shown = egui::Area::new(egui::Id::unique("overlap"))
        .order(egui::Order::Foreground)
        .fixed_pos(pos2(r.left().max(g.rect.left() + 8.0), r.bottom() + 6.0))
        .constrain(true)
        .show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).inner_margin(egui::Margin::symmetric(14, 12)).show(ui, |ui| {
                ui.set_width(312.0);
                ui.spacing_mut().item_spacing.y = 10.0;
                ui.horizontal_top(|ui| {
                    widgets::tile(ui, Icon::Warn, theme::problem_fill(), theme::problem_text(), 22.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 3.0;
                        ui.label(theme::t(&title, 14.0, 600.0));
                        ui.label(theme::t(&detail, 13.0, 400.0).color(theme::text2()));
                    });
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    shift = widgets::button(ui, widgets::Look::Raised, None, "Move after it", 30.0).clicked();
                    pick = widgets::button(ui, widgets::Look::Raised, None, "Select the other", 30.0).clicked();
                });
            });
        });
    if shown.response.contains_pointer() {
        v.tl.overlap = Some((i, 30));
    }
    if pick && let Some(block) = other.block().cloned() {
        select_elsewhere(app, block);
        v.tl.overlap = None;
    }
    if shift {
        let to = other.end - if mine { o.early.start } else { o.late.start };
        actions::edit(app, v, "Move block", "moved", |s, sc| {
            if let Some(b) = s.timeline_mut(sc).and_then(|t| t.blocks.get_mut(i)) {
                b.at += to;
            }
        });
        v.tl.overlap = None;
    }
}

/// Touch: the actions of what's selected, in a pill next to it.
fn quick_actions(ui: &Ui, app: &mut App, v: &mut View, services: &Services, g: &Geo, rects: &[Rect]) {
    if !v.fit.touch || !v.tl.quick {
        return;
    }
    let (rows, anchor) = match app.ui.range {
        Some((a, z)) => (actions::quick_range(), pos2((g.at(a) + g.at(z)) / 2.0, g.rect.top() + RULER + 8.0)),
        None => {
            let picked = app.ui.blocks.iter().filter_map(|i| rects.get(*i)).copied().reduce(|a, b| a.union(b));
            let Some(r) = picked else {
                v.tl.quick = false;
                return;
            };
            (actions::quick_blocks(app), pos2(r.center().x, r.center().y))
        }
    };
    let mut picked = None;
    let mut more = None;
    let shown = egui::Area::new(egui::Id::unique("quick"))
        .order(egui::Order::Foreground)
        .pivot(Align2::CENTER_TOP)
        .fixed_pos(anchor.clamp(g.rect.min + vec2(170.0, 0.0), g.rect.max - vec2(170.0, 60.0)))
        .constrain(true)
        .show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).inner_margin(4).corner_radius(12).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    for (text, icon, cmd, on) in rows {
                        let r = ui
                            .add_enabled_ui(on, |ui| widgets::button(ui, widgets::Look::Ghost, icon, text, 40.0))
                            .inner;
                        if r.clicked() {
                            picked = Some(cmd);
                        }
                    }
                    if widgets::icon_button_sized(ui, Icon::More, "More actions", 40.0, theme::text1()).clicked() {
                        more = ui.ctx().pointer_interact_pos();
                    }
                });
            });
        });
    let _ = shown;
    if let Some(cmd) = picked {
        v.tl.quick = false;
        actions::run(ui.ctx(), app, v, services, cmd);
    }
    if let Some(at) = more {
        v.tl.quick = false;
        v.menu = match app.ui.range {
            Some(r) => Some(actions::range_menu(app, v, at, r)),
            None => actions::block_menu(app, at),
        };
    }
}

/// The tab bar's menu: Add a row and what else is the whole timeline's.
pub(crate) fn more_menu(app: &App, pos: Pos2) -> Menu {
    let beat = app.engine.shared().beat();
    let spot = Spot { beat, row: 0 };
    let mut rows = vec![
        item(Icon::Tempo, "Add tempo change", Cmd::AddTempo(spot)).row(),
        item(Icon::Midi, "Add MIDI clip", Cmd::AddMidi(spot)).row(),
        item(Icon::Silence, "Insert silence…", Cmd::InsertSilence(beat)).key(widgets::cmd("I")).row(),
        item(Icon::All, "Select all", Cmd::SelectAll).key(widgets::cmd("A")).row(),
    ];
    if let Some(name) = &app.ui.scene {
        rows.push(actions::loop_scene_row(app, name));
    }
    Menu::new(pos, 244.0, rows)
}
