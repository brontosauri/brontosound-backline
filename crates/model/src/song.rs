//! Songs, scenes, timeline blocks, and the tempo map.
//!
//! Time is in beats (quarter notes) from the start of the timeline.

use crate::Curve;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A song: its main scene plus named scenes that blocks can reuse.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Song {
    pub main: Timeline,
    pub scenes: BTreeMap<String, Timeline>,
}

/// Blocks laid out on rows. Rows carry no meaning: they only let blocks run in parallel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Timeline {
    pub rows: u32,
    /// Length in beats: the least it lasts, or the length of its loop. `None` ends at the last block.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub length: Option<f64>,
    /// A scene that loops: a use longer than the scene plays it over and over.
    #[serde(rename = "loop", skip_serializing_if = "std::ops::Not::not")]
    pub looped: bool,
    /// A song copied from another folder: a hash of the version it was copied from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    pub blocks: Vec<Block>,
}

impl Default for Timeline {
    fn default() -> Self {
        Self { rows: 4, length: None, looped: false, source: None, blocks: Vec::new() }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Block {
    pub row: u32,
    /// Start, in beats.
    pub at: f64,
    /// Length in beats: clips, and a scene use trimmed to part of its scene. Other blocks compute
    /// theirs.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub len: f64,
    /// Where it starts inside what it plays: beats of a scene or MIDI clip, seconds of an audio
    /// file (from its end when reversed).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub offset: f64,
    /// Deactivated: it stays on the timeline and doesn't play.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub off: bool,
    #[serde(flatten)]
    pub kind: BlockKind,
}

impl Block {
    pub fn new(row: u32, at: f64, len: f64, kind: BlockKind) -> Self {
        Self { row, at, len, offset: 0.0, off: false, kind }
    }
}

fn is_zero(v: &f64) -> bool {
    *v == 0.0
}

fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockKind {
    /// Instant: switches what an input plays.
    Preset(PresetBlock),
    Audio(AudioBlock),
    Midi(MidiBlock),
    Tempo(TempoBlock),
    /// Plays a scene of the same song.
    Scene(String),
}

impl BlockKind {
    pub fn label(&self) -> &'static str {
        match self {
            BlockKind::Preset(_) => "Preset",
            BlockKind::Audio(_) => "Audio clip",
            BlockKind::Midi(_) => "MIDI clip",
            BlockKind::Tempo(_) => "Tempo",
            BlockKind::Scene(_) => "Scene",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PresetBlock {
    pub name: String,
    /// Input bus (settings) or [`crate::ALL_INPUTS`].
    pub input: String,
    /// Only this MIDI channel (1-16).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channel: Option<u8>,
    /// Audio output bus, or MIDI output bus for a preset that ends in MIDI.
    pub output: String,
}

impl Default for PresetBlock {
    fn default() -> Self {
        Self { name: String::new(), input: crate::ALL_INPUTS.into(), channel: None, output: crate::MASTER.into() }
    }
}

/// How an audio clip follows the song's tempo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WarpMode {
    /// Drums.
    Beats,
    /// One voice or instrument.
    Tones,
    /// Full mixes.
    #[default]
    Complex,
    /// Speed and pitch together, like tape.
    Repitch,
}

/// Pins a moment of the file to a beat.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WarpMarker {
    /// Seconds into the file.
    pub at: f64,
    /// Beats from the file's start.
    pub beat: f64,
}

/// Warp off: the file plays at its own speed. On: it follows the song's tempo.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Warp {
    pub on: bool,
    pub mode: WarpMode,
    /// The file's own tempo.
    pub bpm: f64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub markers: Vec<WarpMarker>,
}

impl Warp {
    /// Seconds into the file at `beat` beats from its start.
    pub fn seconds_at(&self, beat: f64) -> f64 {
        let spb = 60.0 / self.bpm.max(1.0);
        let mut prev = (0.0, 0.0);
        for m in &self.markers {
            if beat < m.beat {
                let span = (m.beat - prev.1).max(1e-9);
                return prev.0 + (beat - prev.1) / span * (m.at - prev.0);
            }
            prev = (m.at, m.beat);
        }
        prev.0 + (beat - prev.1) * spb
    }

    /// Beats from the file's start at `secs` seconds into it.
    pub fn beat_at(&self, secs: f64) -> f64 {
        let spb = 60.0 / self.bpm.max(1.0);
        let mut prev = (0.0, 0.0);
        for m in &self.markers {
            if secs < m.at {
                let span = (m.at - prev.0).max(1e-9);
                return prev.1 + (secs - prev.0) / span * (m.beat - prev.1);
            }
            prev = (m.at, m.beat);
        }
        prev.1 + (secs - prev.0) / spb
    }

    /// Keeps the markers in file order, each later in both file and beats.
    pub fn tidy(&mut self) {
        self.markers.sort_by(|a, b| a.at.total_cmp(&b.at));
        let mut last = f64::NEG_INFINITY;
        self.markers.retain(|m| {
            let keep = m.at.is_finite() && m.beat.is_finite() && m.beat > last;
            if keep {
                last = m.beat;
            }
            keep
        });
    }
}

/// A fade at one end of an audio clip.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Fade {
    /// Length in beats.
    pub len: f64,
    /// −1 fast start, 0 straight, 1 slow start.
    #[serde(skip_serializing_if = "is_default")]
    pub bend: f32,
}

impl Fade {
    /// Gain `t` of the way through a fade in (0 silent, 1 full).
    pub fn gain(self, t: f32) -> f32 {
        let t = if t.is_nan() { 0.0 } else { t.clamp(0.0, 1.0) };
        t.powf(4f32.powf(self.bend.clamp(-1.0, 1.0)))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioBlock {
    /// Project-relative path.
    pub file: String,
    /// The effect patch it plays through; `None`: straight to the output.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub patch: Option<String>,
    /// Output bus.
    pub output: String,
    pub gain_db: f32,
    #[serde(rename = "loop")]
    pub looped: bool,
    /// Semitones. With warp off it changes speed too.
    #[serde(skip_serializing_if = "is_default")]
    pub transpose: i8,
    /// Cents.
    #[serde(skip_serializing_if = "is_default")]
    pub detune: i8,
    #[serde(skip_serializing_if = "is_default")]
    pub reverse: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub fade_in: Fade,
    #[serde(skip_serializing_if = "is_default")]
    pub fade_out: Fade,
    #[serde(skip_serializing_if = "is_default")]
    pub warp: Warp,
}

impl Default for AudioBlock {
    fn default() -> Self {
        Self {
            file: String::new(),
            patch: None,
            output: crate::MASTER.into(),
            gain_db: 0.0,
            looped: false,
            transpose: 0,
            detune: 0,
            reverse: false,
            fade_in: Fade::default(),
            fade_out: Fade::default(),
            warp: Warp::default(),
        }
    }
}

impl AudioBlock {
    /// How fast the file plays with warp off.
    pub fn speed(&self) -> f64 {
        2f64.powf((f64::from(self.transpose) + f64::from(self.detune) / 100.0) / 12.0)
    }

    /// Seconds of the file a block starting at `at` plays by `beat`, from `offset` on.
    pub fn file_seconds(&self, map: &TempoMap, offset: f64, at: f64, beat: f64) -> f64 {
        if self.warp.on {
            let start = self.warp.beat_at(offset);
            self.warp.seconds_at(start + (beat - at)) - offset
        } else {
            (map.seconds_at(beat) - map.seconds_at(at)) * self.speed()
        }
    }

    /// Beats a block starting at `at` needs to play `secs` seconds of the file, from `offset` on.
    pub fn beats_for(&self, map: &TempoMap, offset: f64, at: f64, secs: f64) -> f64 {
        if self.warp.on {
            return self.warp.beat_at(offset + secs) - self.warp.beat_at(offset);
        }
        let want = secs / self.speed().max(1e-6);
        let start = map.seconds_at(at);
        // Seconds grow with beats: bisect, the tempo may change along the way.
        let (mut lo, mut hi) = (0.0, (want * map.bpm_at(at) / 60.0 * 2.0).max(1.0));
        while map.seconds_at(at + hi) - start < want && hi < 1e7 {
            hi *= 2.0;
        }
        for _ in 0..48 {
            let mid = (lo + hi) / 2.0;
            if map.seconds_at(at + mid) - start < want {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        hi
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MidiBlock {
    /// Project-relative path to a Standard MIDI File.
    pub file: String,
    /// The patch that plays the notes; `None`: straight to the MIDI output.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub patch: Option<String>,
    /// Output bus: audio with an instrument patch, a MIDI output otherwise.
    pub output: String,
    pub transpose: i8,
    #[serde(rename = "loop")]
    pub looped: bool,
    /// Loop length in beats; 0: the clip's own length, in whole bars.
    #[serde(skip_serializing_if = "is_zero")]
    pub loop_len: f64,
}

impl Default for MidiBlock {
    fn default() -> Self {
        Self {
            file: String::new(),
            patch: None,
            output: crate::MASTER.into(),
            transpose: 0,
            looped: false,
            loop_len: 0.0,
        }
    }
}

/// Tempo and time signature. One point is an instant change; with more, the tempo moves
/// from each point to the next along the point's curve.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TempoBlock {
    pub points: Vec<TempoPoint>,
}

impl Default for TempoBlock {
    fn default() -> Self {
        Self { points: vec![TempoPoint::default()] }
    }
}

impl TempoBlock {
    pub fn len(&self) -> f64 {
        self.points.iter().map(|p| p.at).fold(0.0, f64::max)
    }

    pub fn is_curve(&self) -> bool {
        self.points.len() > 1
    }

    /// How much time it claims: a curve from its first to its last point, an instant change one
    /// beat.
    pub fn span(&self) -> f64 {
        if self.is_curve() { self.len().max(INSTANT) } else { INSTANT }
    }

    fn sorted(&self) -> Vec<&TempoPoint> {
        let mut pts: Vec<&TempoPoint> = self.points.iter().collect();
        pts.sort_by(|a, b| a.at.total_cmp(&b.at));
        pts
    }

    /// Tempo `beat` beats into the block.
    pub fn bpm_at(&self, beat: f64) -> f64 {
        let pts = self.sorted();
        let Some(first) = pts.first() else { return 120.0 };
        if beat <= first.at {
            return first.bpm;
        }
        for w in pts.windows(2) {
            if let [a, b] = w
                && beat < b.at
            {
                let t = ((beat - a.at) / (b.at - a.at).max(1e-9)) as f32;
                return a.bpm + (b.bpm - a.bpm) * f64::from(a.curve.apply(t));
            }
        }
        pts.last().map_or(first.bpm, |p| p.bpm)
    }

    /// The point at or before `beat`.
    fn before(&self, beat: f64) -> Option<&TempoPoint> {
        let pts = self.sorted();
        pts.iter().rev().find(|p| p.at <= beat + EPS).or(pts.first()).copied()
    }

    /// The part from `from` to `to` (beats into the block), cut at the tempo it has there, so
    /// nothing jumps.
    pub fn slice(&self, from: f64, to: f64) -> TempoBlock {
        let base = self.before(from).cloned().unwrap_or_default();
        let mut points = vec![TempoPoint { at: 0.0, bpm: self.bpm_at(from), ..base }];
        let end = to.min(self.len());
        for p in self.sorted() {
            if p.at > from + EPS && p.at < end - EPS {
                points.push(TempoPoint { at: p.at - from, ..p.clone() });
            }
        }
        if self.is_curve() && end > from + EPS {
            let last = self.before(end).cloned().unwrap_or_default();
            points.push(TempoPoint { at: end - from, bpm: self.bpm_at(end), curve: Curve::Linear, ..last });
        }
        TempoBlock { points }
    }

    /// "96 bpm" or "96 → 76 bpm".
    pub fn name(&self) -> String {
        match self.points.first() {
            Some(a) if !self.is_curve() => format!("{:.0} bpm", a.bpm),
            _ => self.label(),
        }
    }

    /// "96 bpm · 4/4" or "96 → 76 bpm".
    pub fn label(&self) -> String {
        let pts = self.sorted();
        match (pts.first(), pts.last()) {
            (Some(a), Some(b)) if pts.len() > 1 => format!("{:.0} → {:.0} bpm", a.bpm, b.bpm),
            (Some(a), _) => format!("{:.0} bpm · {}/{}", a.bpm, a.sig[0], a.sig[1]),
            _ => "Tempo".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TempoPoint {
    /// Beats from the block start.
    pub at: f64,
    pub bpm: f64,
    /// Time signature: beats per bar, beat unit.
    pub sig: [u8; 2],
    /// Shape of the change towards the next point.
    pub curve: Curve,
}

impl Default for TempoPoint {
    fn default() -> Self {
        Self { at: 0.0, bpm: 120.0, sig: [4, 4], curve: Curve::Linear }
    }
}

const MAX_DEPTH: usize = 16;
/// Most times one use of a looping scene repeats.
const MAX_CYCLES: usize = 4096;
/// Beats closer than this are the same point.
pub(crate) const EPS: f64 = 1e-6;
/// What an instant tempo change claims, in beats.
const INSTANT: f64 = 1.0;

impl Song {
    pub fn timeline(&self, scene: Option<&str>) -> Option<&Timeline> {
        match scene {
            None => Some(&self.main),
            Some(s) => self.scenes.get(s),
        }
    }

    pub fn timeline_mut(&mut self, scene: Option<&str>) -> Option<&mut Timeline> {
        match scene {
            None => Some(&mut self.main),
            Some(s) => self.scenes.get_mut(s),
        }
    }

    /// Length of a block in beats.
    pub fn block_len(&self, b: &Block) -> f64 {
        self.len_at_depth(b, 0)
    }

    fn len_at_depth(&self, b: &Block, depth: usize) -> f64 {
        match &b.kind {
            BlockKind::Preset(_) => 0.0,
            BlockKind::Tempo(t) => t.len(),
            BlockKind::Scene(_) if b.len > 0.0 => b.len,
            BlockKind::Scene(name) => {
                self.scenes.get(name).map_or(0.0, |s| (self.timeline_len(s, depth + 1) - b.offset).max(0.0))
            }
            BlockKind::Audio(_) | BlockKind::Midi(_) => b.len.max(0.0),
        }
    }

    /// The main scene's scene blocks in time order: (scene, start, length).
    pub fn scene_blocks(&self) -> Vec<(String, f64, f64)> {
        let mut out: Vec<(String, f64, f64)> = self
            .main
            .blocks
            .iter()
            .filter_map(|b| match &b.kind {
                BlockKind::Scene(s) => Some((s.clone(), b.at, self.block_len(b))),
                _ => None,
            })
            .collect();
        out.sort_by(|a, b| a.1.total_cmp(&b.1));
        out
    }

    /// Length of a timeline in beats.
    pub fn len(&self, scene: Option<&str>) -> f64 {
        self.timeline(scene).map_or(0.0, |t| self.timeline_len(t, 0))
    }

    /// How long a timeline is: to its last block, at least `length`. A loop is exactly `length`.
    fn timeline_len(&self, t: &Timeline, depth: usize) -> f64 {
        let fixed = t.length.map_or(0.0, |l| l.max(0.0));
        if (t.looped && t.length.is_some()) || depth > MAX_DEPTH {
            return fixed;
        }
        t.blocks.iter().map(|b| b.at + self.len_at_depth(b, depth)).fold(fixed, f64::max)
    }

    /// Tempo map of a timeline. A scene played alone starts at the tempo and meter the main
    /// scene has where it first plays that scene.
    pub fn tempo_map(&self, scene: Option<&str>) -> Result<TempoMap, String> {
        let flat = flatten(self, scene)?;
        let Some(name) = scene else { return Ok(TempoMap::new(&flat)) };
        let main = TempoMap::new(&flatten(self, None)?);
        let first = self
            .main
            .blocks
            .iter()
            .filter(|b| b.kind == BlockKind::Scene(name.into()))
            .map(|b| b.at)
            .fold(f64::INFINITY, f64::min);
        let at = if first.is_finite() { first } else { 0.0 };
        Ok(TempoMap::starting(main.bpm_at(at), main.sig_at(at), &flat))
    }

    /// Scenes `scene` uses, directly or through other scenes.
    pub fn uses_scene(&self, scene: Option<&str>, target: &str) -> bool {
        let mut stack = Vec::new();
        self.uses(scene, target, &mut stack)
    }

    fn uses(&self, scene: Option<&str>, target: &str, stack: &mut Vec<String>) -> bool {
        let Some(t) = self.timeline(scene) else { return false };
        if stack.len() > MAX_DEPTH {
            return true;
        }
        t.blocks.iter().any(|b| match &b.kind {
            BlockKind::Scene(s) if s == target => true,
            BlockKind::Scene(s) if !stack.contains(s) => {
                stack.push(s.clone());
                let r = self.uses(Some(s), target, stack);
                stack.pop();
                r
            }
            _ => false,
        })
    }
}

/// Which block of which timeline: `None` is the main scene.
pub type BlockRef = (Option<String>, usize);

/// A block placed on the absolute timeline, with scenes expanded. It plays from `at + skip` to
/// `at + len`; `at` is where it would start uncut.
#[derive(Debug, Clone, PartialEq)]
pub struct Flat {
    pub at: f64,
    pub len: f64,
    /// Beats cut off its start by a trimmed scene.
    pub skip: f64,
    /// [`Block::offset`].
    pub offset: f64,
    pub kind: BlockKind,
    /// The blocks it comes through, outermost first.
    pub path: Vec<BlockRef>,
}

/// Expands scenes recursively. Deactivated blocks don't play. Fails on a missing scene or a cycle.
pub fn flatten(song: &Song, scene: Option<&str>) -> Result<Vec<Flat>, String> {
    let t = song.timeline(scene).ok_or_else(|| format!("no scene `{}`", scene.unwrap_or_default()))?;
    let mut out = Vec::new();
    let mut stack: Vec<String> = scene.map(String::from).into_iter().collect();
    expand(song, t, scene, 0.0, (0.0, f64::INFINITY), &mut stack, &mut Vec::new(), &mut out)?;
    out.sort_by(|a, b| (a.at + a.skip).total_cmp(&(b.at + b.skip)));
    Ok(out)
}

/// `origin`: where beat 0 of `t` falls. `window`: the part that plays. An instant before a trimmed
/// scene's start still counts: it happens at the start, so the scene sounds as it does there.
#[allow(clippy::too_many_arguments)]
fn expand(
    song: &Song,
    t: &Timeline,
    scene: Option<&str>,
    origin: f64,
    window: (f64, f64),
    stack: &mut Vec<String>,
    path: &mut Vec<BlockRef>,
    out: &mut Vec<Flat>,
) -> Result<(), String> {
    let (from, end) = window;
    let mut blocks: Vec<(usize, &Block)> = t.blocks.iter().enumerate().collect();
    blocks.sort_by(|a, b| a.1.at.total_cmp(&b.1.at));
    for (i, b) in blocks {
        let at = origin + b.at.max(0.0);
        if at >= end || b.off {
            continue;
        }
        let len = song.block_len(b);
        path.push((scene.map(String::from), i));
        match &b.kind {
            BlockKind::Scene(name) => {
                if stack.contains(name) {
                    return Err(format!("scene `{name}` contains itself"));
                }
                let inner = song.scenes.get(name).ok_or_else(|| format!("no scene `{name}`"))?;
                let (w0, w1) = (at.max(from), (at + len).min(end));
                if w1 > w0 {
                    stack.push(name.clone());
                    let period = song.timeline_len(inner, stack.len());
                    if inner.looped && period > 0.0 {
                        // A pass at a time, from the one it starts in.
                        let first = at - b.offset + (b.offset / period).floor() * period;
                        for k in 0..MAX_CYCLES {
                            let origin = first + k as f64 * period;
                            if origin >= w1 {
                                break;
                            }
                            let pass = (w0.max(origin), w1.min(origin + period));
                            expand(song, inner, Some(name), origin, pass, stack, path, out)?;
                        }
                    } else {
                        expand(song, inner, Some(name), at - b.offset, (w0, w1), stack, path, out)?;
                    }
                    stack.pop();
                }
            }
            BlockKind::Tempo(tempo) => {
                let (start, kind) = if at < from || at + tempo.len() > end {
                    let cut = tempo.slice((from - at).max(0.0), end - at);
                    (at.max(from), BlockKind::Tempo(cut))
                } else {
                    (at, b.kind.clone())
                };
                out.push(Flat { at: start, len: 0.0, skip: 0.0, offset: 0.0, kind, path: path.clone() });
            }
            BlockKind::Preset(_) => {
                let start = at.max(from);
                out.push(Flat {
                    at: start,
                    len: 0.0,
                    skip: 0.0,
                    offset: 0.0,
                    kind: b.kind.clone(),
                    path: path.clone(),
                });
            }
            kind => {
                let len = len.min(end - at);
                let skip = (from - at).max(0.0);
                if len > skip {
                    out.push(Flat { at, len, skip, offset: b.offset, kind: kind.clone(), path: path.clone() });
                }
            }
        }
        path.pop();
    }
    Ok(())
}

/// One tempo change as it plays.
#[derive(Debug, Clone, PartialEq)]
pub struct TempoUse {
    pub start: f64,
    /// Where the time it claims ends.
    pub end: f64,
    pub tempo: TempoBlock,
    pub path: Vec<BlockRef>,
}

impl TempoUse {
    /// The block it is, deepest: where to go to edit it.
    pub fn block(&self) -> Option<&BlockRef> {
        self.path.last()
    }

    /// The scene it lives in.
    pub fn scene(&self) -> Option<&str> {
        self.block().and_then(|b| b.0.as_deref())
    }
}

/// Two tempo changes that share time: `late` starts inside `early`.
#[derive(Debug, Clone, PartialEq)]
pub struct Overlap {
    pub early: TempoUse,
    pub late: TempoUse,
}

impl Overlap {
    pub fn touches(&self, block: &BlockRef) -> bool {
        self.early.block() == Some(block) || self.late.block() == Some(block)
    }
}

impl Song {
    /// Every tempo change of `scene`, scenes expanded, in time order.
    pub fn tempo_uses(&self, scene: Option<&str>) -> Vec<TempoUse> {
        let flat = flatten(self, scene).unwrap_or_default();
        flat.into_iter()
            .filter_map(|f| match f.kind {
                BlockKind::Tempo(t) => Some(TempoUse { start: f.at, end: f.at + t.span(), tempo: t, path: f.path }),
                _ => None,
            })
            .collect()
    }

    /// Tempo changes that share time: in the song, and in scenes it doesn't use.
    pub fn overlaps(&self) -> Vec<Overlap> {
        let mut out = overlaps_in(self.tempo_uses(None));
        for name in self.scenes.keys().filter(|n| !self.uses_scene(None, n)) {
            out.extend(overlaps_in(self.tempo_uses(Some(name))));
        }
        out
    }

    /// Whether this song has overlaps `before` didn't.
    pub fn overlaps_more_than(&self, before: &Song) -> Option<Overlap> {
        let old = before.overlaps();
        let same = |a: &Overlap, b: &Overlap| {
            a.early.tempo == b.early.tempo && a.late.tempo == b.late.tempo && a.early.path == b.early.path
        };
        self.overlaps().into_iter().find(|o| !old.iter().any(|x| same(x, o)))
    }
}

fn overlaps_in(uses: Vec<TempoUse>) -> Vec<Overlap> {
    let mut out = Vec::new();
    for (i, a) in uses.iter().enumerate() {
        for b in uses.iter().skip(i + 1) {
            if b.start >= a.end - EPS {
                break;
            }
            out.push(Overlap { early: a.clone(), late: b.clone() });
        }
    }
    out
}

/// Tempo and meter over the absolute timeline.
#[derive(Debug, Clone, PartialEq)]
pub struct TempoMap {
    points: Vec<AbsPoint>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct AbsPoint {
    at: f64,
    bpm: f64,
    sig: [u8; 2],
    /// Ramps towards a later point of its block: shape, where, what tempo.
    ramp: Option<(Curve, f64, f64)>,
}

impl Default for TempoMap {
    fn default() -> Self {
        Self::new(&[])
    }
}

fn sane_bpm(bpm: f64) -> f64 {
    if bpm.is_finite() { bpm.clamp(20.0, 400.0) } else { 120.0 }
}

fn sane_sig(sig: [u8; 2]) -> [u8; 2] {
    let den = if matches!(sig[1], 1 | 2 | 4 | 8 | 16 | 32) { sig[1] } else { 4 };
    [sig[0].clamp(1, 32), den]
}

impl TempoMap {
    /// From the tempo blocks in `flat`; 120 bpm 4/4 before the first one.
    pub fn new(flat: &[Flat]) -> Self {
        Self::starting(120.0, [4, 4], flat)
    }

    /// Like [`TempoMap::new`] with another tempo before the first block. Where two changes
    /// overlap, the one that starts later takes over where it starts.
    pub fn starting(bpm: f64, sig: [u8; 2], flat: &[Flat]) -> Self {
        let mut points = vec![AbsPoint { at: 0.0, bpm: sane_bpm(bpm), sig: sane_sig(sig), ramp: None }];
        let mut changes: Vec<(f64, &TempoBlock)> = flat
            .iter()
            .filter_map(|f| match &f.kind {
                BlockKind::Tempo(t) => Some((f.at, t)),
                _ => None,
            })
            .collect();
        changes.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (k, (at, t)) in changes.iter().enumerate() {
            let next = changes.get(k + 1).map_or(f64::INFINITY, |c| c.0);
            let pts = t.sorted();
            for (i, p) in pts.iter().enumerate() {
                let start = at + p.at.max(0.0);
                if start >= next && start > *at {
                    break;
                }
                let ramp = pts.get(i + 1).map(|q| (p.curve, at + q.at.max(0.0), sane_bpm(q.bpm)));
                points.push(AbsPoint { at: start, bpm: sane_bpm(p.bpm), sig: sane_sig(p.sig), ramp });
            }
        }
        // Stable sort keeps a block's own order; a later point at the same beat wins.
        points.sort_by(|a, b| a.at.total_cmp(&b.at));
        Self { points }
    }

    fn index_at(&self, beat: f64) -> usize {
        self.points.iter().rposition(|p| p.at <= beat).unwrap_or(0)
    }

    pub fn bpm_at(&self, beat: f64) -> f64 {
        let i = self.index_at(beat);
        let Some(p) = self.points.get(i) else { return 120.0 };
        match p.ramp {
            Some((curve, at, bpm)) if at > p.at => {
                let t = ((beat - p.at) / (at - p.at)) as f32;
                p.bpm + (bpm - p.bpm) * f64::from(curve.apply(t))
            }
            _ => p.bpm,
        }
    }

    pub fn sig_at(&self, beat: f64) -> [u8; 2] {
        self.points.get(self.index_at(beat)).map_or([4, 4], |p| p.sig)
    }

    /// Seconds from beat 0 to `beat`.
    pub fn seconds_at(&self, beat: f64) -> f64 {
        let beat = beat.max(0.0);
        let mut secs = 0.0;
        for (i, p) in self.points.iter().enumerate() {
            if p.at >= beat {
                break;
            }
            let end = self.points.get(i + 1).map_or(beat, |q| q.at.min(beat));
            secs += match p.ramp {
                None => (end - p.at) * 60.0 / p.bpm,
                Some(_) => {
                    const STEPS: usize = 32;
                    let h = (end - p.at) / STEPS as f64;
                    (0..STEPS).map(|k| h * 60.0 / self.bpm_at(p.at + h * (k as f64 + 0.5))).sum()
                }
            };
        }
        secs
    }

    /// 1-based bar and beat (in the bar's beat unit) at `beat`.
    pub fn bar_beat(&self, beat: f64) -> (i64, f64) {
        let mut bar = 1i64;
        let mut start = 0.0;
        let mut sig = [4u8, 4];
        for p in &self.points {
            if p.at > beat {
                break;
            }
            if p.sig != sig {
                let bars = ((p.at - start) / bar_len(sig)).ceil();
                bar += bars as i64;
                start = p.at;
                sig = p.sig;
            }
        }
        let bl = bar_len(sig);
        let in_bars = (beat - start) / bl;
        let whole = in_bars.floor();
        let unit = 4.0 / f64::from(sig[1]);
        (bar + whole as i64, (beat - start - whole * bl) / unit + 1.0)
    }
}

/// Length of a bar in quarter notes.
pub fn bar_len(sig: [u8; 2]) -> f64 {
    f64::from(sig[0]) * 4.0 / f64::from(sig[1].max(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(at: f64, kind: BlockKind) -> Block {
        Block::new(0, at, 4.0, kind)
    }

    fn flat_at(at: f64, t: TempoBlock) -> Flat {
        Flat { at, len: 0.0, skip: 0.0, offset: 0.0, kind: BlockKind::Tempo(t), path: Vec::new() }
    }

    fn curve(points: &[(f64, f64)]) -> TempoBlock {
        TempoBlock { points: points.iter().map(|&(at, bpm)| TempoPoint { at, bpm, ..Default::default() }).collect() }
    }

    #[test]
    fn scenes_flatten_with_offsets_and_reject_cycles() {
        let mut song = Song::default();
        let verse = Timeline { blocks: vec![block(0.0, BlockKind::Midi(MidiBlock::default()))], ..Default::default() };
        song.scenes.insert("VERSE".into(), verse);
        let scene = |at| Block::new(0, at, 0.0, BlockKind::Scene("VERSE".into()));
        song.main.blocks = vec![scene(0.0), scene(8.0)];
        let flat = flatten(&song, None).unwrap();
        assert_eq!(flat.iter().map(|f| f.at).collect::<Vec<_>>(), vec![0.0, 8.0]);
        assert_eq!(song.len(None), 12.0);

        song.scenes.get_mut("VERSE").unwrap().blocks.push(scene(2.0));
        assert!(flatten(&song, None).is_err());
        assert!(song.uses_scene(Some("VERSE"), "VERSE"));
    }

    #[test]
    fn block_json_is_flat() {
        let b = Block::new(1, 0.0, 0.0, BlockKind::Preset(PresetBlock { name: "Pad".into(), ..Default::default() }));
        let j = serde_json::to_string(&b).unwrap();
        assert_eq!(j, r#"{"row":1,"at":0.0,"preset":{"name":"Pad","input":"All","output":"Master"}}"#);
        assert_eq!(serde_json::from_str::<Block>(&j).unwrap(), b);
        let s: Block = serde_json::from_str(r#"{"row":0,"at":16,"scene":"VERSE"}"#).unwrap();
        assert_eq!(s.kind, BlockKind::Scene("VERSE".into()));
    }

    #[test]
    fn tempo_ramps_and_bars() {
        let ramp = TempoBlock {
            points: vec![
                TempoPoint { at: 0.0, bpm: 60.0, ..Default::default() },
                TempoPoint { at: 4.0, bpm: 120.0, ..Default::default() },
            ],
        };
        let flat = vec![flat_at(8.0, ramp)];
        let map = TempoMap::new(&flat);
        assert_eq!(map.bpm_at(4.0), 120.0);
        assert_eq!(map.bpm_at(8.0), 60.0);
        assert!((map.bpm_at(10.0) - 90.0).abs() < 1e-9);
        assert_eq!(map.bpm_at(20.0), 120.0);
        // 8 beats at 120 = 4 s, then a 60→120 ramp over 4 beats = 4·ln2 s.
        assert!((map.seconds_at(12.0) - (4.0 + 4.0 * 2f64.ln())).abs() < 1e-3);
        assert_eq!(map.bar_beat(0.0), (1, 1.0));
        assert_eq!(map.bar_beat(5.0), (2, 2.0));
    }

    #[test]
    fn scenes_alone_keep_the_song_tempo() {
        let mut song = Song::default();
        song.scenes.insert("VERSE".into(), Timeline::default());
        let tempo = TempoBlock { points: vec![TempoPoint { bpm: 96.0, sig: [3, 4], ..Default::default() }] };
        song.main.blocks = vec![block(0.0, BlockKind::Tempo(tempo)), block(8.0, BlockKind::Scene("VERSE".into()))];
        let map = song.tempo_map(Some("VERSE")).unwrap();
        assert_eq!((map.bpm_at(0.0), map.sig_at(0.0)), (96.0, [3, 4]));
    }

    #[test]
    fn meter_changes_restart_bars() {
        let three = TempoBlock { points: vec![TempoPoint { sig: [3, 4], ..Default::default() }] };
        let map = TempoMap::new(&[flat_at(8.0, three)]);
        assert_eq!(map.bar_beat(8.0), (3, 1.0));
        assert_eq!(map.bar_beat(11.0), (4, 1.0));
    }

    #[test]
    fn the_later_tempo_change_takes_over() {
        let ramp = flat_at(0.0, curve(&[(0.0, 100.0), (8.0, 60.0)]));
        let flag = flat_at(4.0, curve(&[(0.0, 120.0)]));
        let map = TempoMap::new(&[ramp, flag]);
        assert_eq!(map.bpm_at(2.0), 90.0);
        assert_eq!(map.bpm_at(4.0), 120.0);
        assert_eq!(map.bpm_at(7.0), 120.0);
    }

    #[test]
    fn overlaps_count_changes_inside_scenes() {
        let mut song = Song::default();
        let flag = BlockKind::Tempo(TempoBlock::default());
        let inner = Timeline { blocks: vec![Block::new(0, 2.0, 0.0, flag.clone())], ..Default::default() };
        song.scenes.insert("V".into(), Timeline { length: Some(8.0), ..inner });
        song.main.blocks = vec![Block::new(0, 8.0, 0.0, BlockKind::Scene("V".into()))];
        assert!(song.overlaps().is_empty());
        // Touching is fine: an instant change claims one beat.
        song.main.blocks.push(Block::new(1, 9.0, 0.0, flag.clone()));
        assert!(song.overlaps().is_empty());
        song.main.blocks.push(Block::new(1, 10.5, 0.0, flag));
        let overlaps = song.overlaps();
        assert_eq!(overlaps.len(), 1);
        assert_eq!(overlaps.first().and_then(|o| o.early.scene()), Some("V"));
        assert!(overlaps.first().unwrap().touches(&(None, 2)));
    }

    #[test]
    fn a_trimmed_scene_plays_its_part_and_keeps_what_came_before() {
        let mut song = Song::default();
        let verse = Timeline {
            length: Some(16.0),
            blocks: vec![
                Block::new(0, 0.0, 0.0, BlockKind::Preset(PresetBlock { name: "Pad".into(), ..Default::default() })),
                Block::new(1, 0.0, 16.0, BlockKind::Midi(MidiBlock::default())),
                Block::new(2, 12.0, 4.0, BlockKind::Midi(MidiBlock::default())),
            ],
            ..Default::default()
        };
        song.scenes.insert("V".into(), verse);
        let mut b = Block::new(0, 100.0, 4.0, BlockKind::Scene("V".into()));
        b.offset = 8.0;
        song.main.blocks = vec![b];
        assert_eq!(song.len(None), 104.0);
        let flat = flatten(&song, None).unwrap();
        assert_eq!(flat.len(), 2, "{flat:?}");
        let patch = flat.first().unwrap();
        assert!(matches!(patch.kind, BlockKind::Preset(_)));
        assert_eq!(patch.at, 100.0);
        let clip = flat.get(1).unwrap();
        assert_eq!((clip.at, clip.skip, clip.len), (92.0, 8.0, 12.0));
    }

    #[test]
    fn what_lies_past_a_scene_length_plays_unless_it_loops() {
        let mut song = Song::default();
        let late = Block::new(0, 12.0, 4.0, BlockKind::Midi(MidiBlock::default()));
        song.scenes.insert("V".into(), Timeline { length: Some(8.0), blocks: vec![late], ..Default::default() });
        assert_eq!(song.len(Some("V")), 16.0);
        song.scenes.get_mut("V").unwrap().looped = true;
        assert_eq!(song.len(Some("V")), 8.0);
    }

    #[test]
    fn a_looping_scene_repeats_when_a_use_is_longer() {
        let mut song = Song::default();
        let verse = Timeline {
            length: Some(4.0),
            looped: true,
            blocks: vec![Block::new(0, 0.0, 2.0, BlockKind::Midi(MidiBlock::default()))],
            ..Default::default()
        };
        song.scenes.insert("V".into(), verse);
        song.main.blocks = vec![Block::new(0, 8.0, 10.0, BlockKind::Scene("V".into()))];
        let flat = flatten(&song, None).unwrap();
        assert_eq!(flat.iter().map(|f| f.at).collect::<Vec<_>>(), [8.0, 12.0, 16.0]);
        // Cut by the end of the use.
        assert_eq!(flat.get(2).unwrap().at + flat.get(2).unwrap().len, 18.0);
        assert_eq!(song.block_len(song.main.blocks.first().unwrap()), 10.0);
        // A use that starts inside a later pass.
        song.main.blocks.first_mut().unwrap().offset = 5.0;
        let flat = flatten(&song, None).unwrap();
        assert_eq!(flat.first().map(|f| (f.at, f.skip)), Some((7.0, 1.0)));
        // Without the flag it plays once.
        song.main.blocks.first_mut().unwrap().offset = 0.0;
        song.scenes.get_mut("V").unwrap().looped = false;
        assert_eq!(flatten(&song, None).unwrap().len(), 1);
    }

    #[test]
    fn slicing_a_curve_keeps_the_tempo_at_the_cut() {
        let t = curve(&[(0.0, 100.0), (8.0, 60.0)]);
        let left = t.slice(0.0, 4.0);
        let right = t.slice(4.0, f64::INFINITY);
        assert_eq!(left.points.iter().map(|p| (p.at, p.bpm)).collect::<Vec<_>>(), [(0.0, 100.0), (4.0, 80.0)]);
        assert_eq!(right.points.iter().map(|p| (p.at, p.bpm)).collect::<Vec<_>>(), [(0.0, 80.0), (4.0, 60.0)]);
        assert_eq!(t.label(), "100 → 60 bpm");
    }

    #[test]
    fn warp_markers_pin_the_file_to_beats() {
        let w = Warp { on: true, bpm: 120.0, markers: vec![WarpMarker { at: 4.0, beat: 4.0 }], ..Default::default() };
        assert_eq!(w.seconds_at(2.0), 2.0);
        assert_eq!(w.seconds_at(4.0), 4.0);
        assert_eq!(w.seconds_at(6.0), 5.0);
        assert_eq!(w.beat_at(5.0), 6.0);
    }

    #[test]
    fn audio_seconds_and_beats_agree() {
        let map = TempoMap::new(&[flat_at(0.0, curve(&[(0.0, 120.0), (8.0, 60.0)]))]);
        let a = AudioBlock::default();
        let secs = a.file_seconds(&map, 0.0, 1.0, 5.0);
        assert!((a.beats_for(&map, 0.0, 1.0, secs) - 4.0).abs() < 1e-6);
    }
}
