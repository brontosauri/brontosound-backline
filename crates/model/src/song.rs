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
    /// Fixed length in beats; `None` ends at the last block.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub length: Option<f64>,
    pub blocks: Vec<Block>,
}

impl Default for Timeline {
    fn default() -> Self {
        Self { rows: 4, length: None, blocks: Vec::new() }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Block {
    pub row: u32,
    /// Start, in beats.
    pub at: f64,
    /// Length in beats (audio and MIDI clips; other blocks compute theirs).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub len: f64,
    #[serde(flatten)]
    pub kind: BlockKind,
}

fn is_zero(v: &f64) -> bool {
    *v == 0.0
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioBlock {
    /// Project-relative path.
    pub file: String,
    pub player: String,
    pub gain_db: f32,
    #[serde(rename = "loop")]
    pub looped: bool,
}

impl Default for AudioBlock {
    fn default() -> Self {
        Self { file: String::new(), player: crate::DEFAULT.into(), gain_db: 0.0, looped: false }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MidiBlock {
    /// Project-relative path to a Standard MIDI File.
    pub file: String,
    pub player: String,
    pub transpose: i8,
    #[serde(rename = "loop")]
    pub looped: bool,
}

impl Default for MidiBlock {
    fn default() -> Self {
        Self { file: String::new(), player: crate::DEFAULT.into(), transpose: 0, looped: false }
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
            BlockKind::Scene(name) => self.scenes.get(name).map_or(0.0, |s| self.timeline_len(s, depth + 1)),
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

    fn timeline_len(&self, t: &Timeline, depth: usize) -> f64 {
        if let Some(l) = t.length {
            return l.max(0.0);
        }
        if depth > MAX_DEPTH {
            return 0.0;
        }
        t.blocks.iter().map(|b| b.at + self.len_at_depth(b, depth)).fold(0.0, f64::max)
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

/// A block placed on the absolute timeline, with scenes expanded.
#[derive(Debug, Clone, PartialEq)]
pub struct Flat {
    pub at: f64,
    pub len: f64,
    pub kind: BlockKind,
}

/// Expands scenes recursively. Fails on a missing scene or a cycle.
pub fn flatten(song: &Song, scene: Option<&str>) -> Result<Vec<Flat>, String> {
    let t = song.timeline(scene).ok_or_else(|| format!("no scene `{}`", scene.unwrap_or_default()))?;
    let mut out = Vec::new();
    let mut stack: Vec<String> = scene.map(String::from).into_iter().collect();
    expand(song, t, 0.0, f64::INFINITY, &mut stack, &mut out)?;
    out.sort_by(|a, b| a.at.total_cmp(&b.at));
    Ok(out)
}

fn expand(
    song: &Song,
    t: &Timeline,
    offset: f64,
    end: f64,
    stack: &mut Vec<String>,
    out: &mut Vec<Flat>,
) -> Result<(), String> {
    for b in &t.blocks {
        let at = offset + b.at.max(0.0);
        if at >= end {
            continue;
        }
        let len = song.block_len(b).min(end - at);
        match &b.kind {
            BlockKind::Scene(name) => {
                if stack.contains(name) {
                    return Err(format!("scene `{name}` contains itself"));
                }
                let inner = song.scenes.get(name).ok_or_else(|| format!("no scene `{name}`"))?;
                stack.push(name.clone());
                expand(song, inner, at, at + len, stack, out)?;
                stack.pop();
            }
            kind => out.push(Flat { at, len, kind: kind.clone() }),
        }
    }
    Ok(())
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
    /// Ramps to the next point (same tempo block).
    ramp: Option<Curve>,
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

    /// Like [`TempoMap::new`] with another tempo before the first block.
    pub fn starting(bpm: f64, sig: [u8; 2], flat: &[Flat]) -> Self {
        let mut points = vec![AbsPoint { at: 0.0, bpm: sane_bpm(bpm), sig: sane_sig(sig), ramp: None }];
        for f in flat {
            if let BlockKind::Tempo(t) = &f.kind {
                let mut pts: Vec<&TempoPoint> = t.points.iter().collect();
                pts.sort_by(|a, b| a.at.total_cmp(&b.at));
                for (i, p) in pts.iter().enumerate() {
                    let ramp = (i + 1 < pts.len()).then_some(p.curve);
                    points.push(AbsPoint {
                        at: f.at + p.at.max(0.0),
                        bpm: sane_bpm(p.bpm),
                        sig: sane_sig(p.sig),
                        ramp,
                    });
                }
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
        match (p.ramp, self.points.get(i + 1)) {
            (Some(curve), Some(q)) if q.at > p.at => {
                let t = ((beat - p.at) / (q.at - p.at)) as f32;
                p.bpm + (q.bpm - p.bpm) * f64::from(curve.apply(t))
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
        Block { row: 0, at, len: 4.0, kind }
    }

    #[test]
    fn scenes_flatten_with_offsets_and_reject_cycles() {
        let mut song = Song::default();
        let verse = Timeline { blocks: vec![block(0.0, BlockKind::Midi(MidiBlock::default()))], ..Default::default() };
        song.scenes.insert("VERSE".into(), verse);
        song.main.blocks =
            vec![block(0.0, BlockKind::Scene("VERSE".into())), block(8.0, BlockKind::Scene("VERSE".into()))];
        let flat = flatten(&song, None).unwrap();
        assert_eq!(flat.iter().map(|f| f.at).collect::<Vec<_>>(), vec![0.0, 8.0]);
        assert_eq!(song.len(None), 12.0);

        song.scenes.get_mut("VERSE").unwrap().blocks.push(block(4.0, BlockKind::Scene("VERSE".into())));
        assert!(flatten(&song, None).is_err());
        assert!(song.uses_scene(Some("VERSE"), "VERSE"));
    }

    #[test]
    fn block_json_is_flat() {
        let b = Block {
            row: 1,
            at: 0.0,
            len: 0.0,
            kind: BlockKind::Preset(PresetBlock { name: "Pad".into(), ..Default::default() }),
        };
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
        let flat = vec![Flat { at: 8.0, len: 4.0, kind: BlockKind::Tempo(ramp) }];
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
        let map = TempoMap::new(&[Flat { at: 8.0, len: 0.0, kind: BlockKind::Tempo(three) }]);
        assert_eq!(map.bar_beat(8.0), (3, 1.0));
        assert_eq!(map.bar_beat(11.0), (4, 1.0));
    }
}
