//! The `.dspreset` format: Decent Sampler's XML, read into a [`Program`].
//!
//! Semantics follow Decent Sampler 1.40 as measured against the plug-in
//! (`docs/decent-sampler.md`). The file is hostile input: unknown elements and attributes are
//! ignored, numbers are clamped, nothing panics.

use super::fx::{Kind as FxKind, Param as FxParam};
use super::osc::Wave;
use roxmltree::{Document, Node, ParsingOptions};
use std::cell::RefCell;
use std::path::{Path, PathBuf};

/// Biggest preset file we read.
pub(crate) const MAX_FILE: u64 = 32 << 20;
const MAX_ZONES: usize = 1 << 16;
const MAX_GROUPS: usize = 4096;
const MAX_CONTROLS: usize = 256;

/// A parsed instrument.
#[derive(Debug, Default)]
pub(crate) struct Program {
    /// `<groups volume>`, linear.
    pub volume: f32,
    pub groups: Vec<Group>,
    pub zones: Vec<Zone>,
    /// Distinct sample files; zones index into it.
    pub files: Vec<SampleFile>,
    pub tags: Vec<Tag>,
    pub controls: Vec<Control>,
    /// MIDI controller number → bindings.
    pub cc: Vec<(u8, Vec<Binding>)>,
    /// Key (key switch) → bindings.
    pub keys: Vec<(u8, Vec<Binding>)>,
    /// Round-robin length for zones without `seqLength`: the highest `seqPosition` of any
    /// round-robin zone in the instrument.
    pub seq_len: u32,
    /// The instrument's effects, in order.
    pub effects: Vec<Effect>,
    /// Impulse response files: effects' `irFile` and the ones bindings switch to.
    pub irs: Vec<PathBuf>,
    pub lfos: Vec<Lfo>,
}

/// An effect as the preset sets it.
#[derive(Debug, Clone)]
pub(crate) struct Effect {
    /// `None`: a type we don't play; it passes the sound through and keeps its place.
    pub kind: Option<FxKind>,
    pub params: Vec<(FxParam, f32)>,
    pub enabled: bool,
    pub tags: Vec<String>,
    /// Index in [`Program::irs`].
    pub ir: Option<u32>,
}

/// An oscillator playing over its group's keys instead of a sample.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Osc {
    pub wave: Wave,
    pub pluck_type: f32,
    pub damping: f32,
}

/// A global LFO setting its bindings' targets.
#[derive(Debug, Clone)]
pub(crate) struct Lfo {
    pub wave: Wave,
    pub rate: f32,
    pub amount: f32,
    /// Driven by the LFO's value, -1..1.
    pub bindings: Vec<Binding>,
}

/// An effect: in a group's chain, or the instrument's (`group` `None`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FxRef {
    pub group: Option<u32>,
    pub index: u16,
}

#[derive(Debug, Clone)]
pub(crate) struct SampleFile {
    pub path: PathBuf,
    /// Latest frame a zone starts at.
    pub max_start: u64,
    /// A zone loops it with explicit points.
    pub loops: bool,
    /// A zone loops it if the file has loop points.
    pub maybe_loops: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct Group {
    /// `volume` times `modVolume`, linear.
    pub volume: f32,
    pub mod_volume: f32,
    pub enabled: bool,
    pub tags: Vec<u32>,
    pub effects: Vec<Effect>,
}

#[derive(Debug, Clone)]
pub(crate) struct Tag {
    pub volume: f32,
    /// Most voices with this tag at once.
    pub polyphony: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Trigger {
    Attack,
    Release,
    /// Only when no other key is down.
    First,
    /// Only when another key is down.
    Legato,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SeqMode {
    /// Every zone plays; positions are ignored.
    Always,
    RoundRobin,
    /// Random, never the same position twice in a row.
    Random,
    TrueRandom,
}

/// ADSR in seconds (sustain 0..1) with curves -100..100.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Env {
    pub attack: f32,
    pub decay: f32,
    pub sustain: f32,
    pub release: f32,
    pub attack_curve: f32,
    pub decay_curve: f32,
    pub release_curve: f32,
}

pub(crate) const DEFAULT_ENV: Env = Env {
    attack: 0.0,
    decay: 0.0,
    sustain: 1.0,
    release: 0.5,
    attack_curve: -100.0,
    decay_curve: 100.0,
    release_curve: 100.0,
};

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Loop {
    /// `loopEnabled`; unset loops whenever loop points are known.
    pub enabled: Option<bool>,
    pub start: Option<u64>,
    /// Inclusive.
    pub end: Option<u64>,
    /// Frames before the loop end that fade into the frames before the loop start.
    pub crossfade: u64,
    pub equal_power: bool,
}

/// One sample mapped onto keys and velocities.
#[derive(Debug, Clone)]
pub(crate) struct Zone {
    pub group: u32,
    pub file: u32,
    pub root: f32,
    pub keys: (u8, u8),
    pub vels: (u8, u8),
    /// (controller, lowest, highest): plays only while the controller is in range.
    pub ccs: Vec<(u8, u8, u8)>,
    pub start: u64,
    /// Last frame played (inclusive); the file's end when unset.
    pub end: Option<u64>,
    /// Semitones.
    pub tuning: f32,
    pub volume: f32,
    /// -100 (left) .. 100 (right).
    pub pan: f32,
    pub key_track: f32,
    pub vel_track: f32,
    /// Pitch bend range in semitones.
    pub bend: f32,
    pub trigger: Trigger,
    pub seq_mode: SeqMode,
    pub seq_len: Option<u32>,
    pub seq_pos: u32,
    pub env: Env,
    pub looping: Loop,
    pub tags: Vec<u32>,
    pub silenced_by: Vec<u32>,
    /// `silencingMode="fast"` (the default): cut at once instead of releasing.
    pub fast_choke: bool,
    /// Plays this oscillator instead of `file`.
    pub osc: Option<Osc>,
}

/// What a binding drives.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Target {
    /// The instrument's volume (`<groups volume>`).
    Volume,
    GroupVolume(Vec<u32>),
    TagVolume(u32),
    /// Added to every zone's tuning, semitones.
    Tuning,
    GroupTuning(Vec<u32>),
    GroupPan(Vec<u32>),
    VelTrack(Vec<u32>),
    Env(Vec<u32>, Stage),
    GroupEnabled(Vec<u32>),
    TagEnabled(u32),
    /// The instrument's pan, -1..1.
    Pan,
    Fx(Vec<FxRef>, FxParam),
    /// Oscillators' pluck type and damping, for notes to come.
    PluckType(Vec<u32>),
    Damping(Vec<u32>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stage {
    Attack,
    Decay,
    Sustain,
    Release,
    AttackCurve,
    DecayCurve,
    ReleaseCurve,
}

/// How a source value (control or MIDI) becomes a target value.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Translation {
    /// The value as it is.
    Raw,
    /// The value's travel (0..1) onto `lo..hi`.
    Linear {
        lo: f32,
        hi: f32,
    },
    /// Points (travel, value), interpolated.
    Table(Vec<(f32, f32)>),
    Fixed(f32),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Binding {
    pub target: Target,
    pub translation: Translation,
    pub reversed: bool,
}

impl Binding {
    /// The target value for source `value` within `lo..hi`.
    pub(crate) fn value(&self, value: f32, lo: f32, hi: f32) -> f32 {
        let span = hi - lo;
        let mut t = if span.abs() > f32::EPSILON { (value - lo) / span } else { 0.0 };
        t = if t.is_finite() { t.clamp(0.0, 1.0) } else { 0.0 };
        if self.reversed {
            t = 1.0 - t;
        }
        match &self.translation {
            Translation::Raw if self.reversed => hi - (value - lo),
            Translation::Raw => value,
            Translation::Linear { lo, hi } => lo + (hi - lo) * t,
            Translation::Fixed(v) => *v,
            Translation::Table(points) => table(points, t),
        }
    }
}

fn table(points: &[(f32, f32)], t: f32) -> f32 {
    let Some(first) = points.first() else { return t };
    if t <= first.0 {
        return first.1;
    }
    for w in points.windows(2) {
        if let [(x0, y0), (x1, y1)] = w
            && t <= *x1
        {
            let f = if x1 > x0 { (t - x0) / (x1 - x0) } else { 1.0 };
            return y0 + (y1 - y0) * f;
        }
    }
    points.last().map_or(t, |p| p.1)
}

/// A UI control: a knob (`choices` empty) or a menu/button (value = choice index).
#[derive(Debug, Clone)]
pub(crate) struct Control {
    pub id: String,
    pub name: String,
    pub min: f32,
    pub max: f32,
    pub default: f32,
    pub bindings: Vec<Binding>,
    /// Name and bindings of each choice.
    pub choices: Vec<(String, Vec<Binding>)>,
    /// What the value means, from the first direct binding.
    pub unit: Unit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unit {
    None,
    Seconds,
    Semitones,
    Hertz,
}

/// Leading number, like Decent Sampler reads it ("0.5dB" is 0.5).
pub(crate) fn number(s: &str) -> Option<f32> {
    let s = s.trim();
    let b = s.as_bytes();
    let mut end = usize::from(matches!(b.first(), Some(b'+' | b'-')));
    let digits = end;
    while b.get(end).is_some_and(u8::is_ascii_digit) {
        end += 1;
    }
    let int_digits = end - digits;
    let mut frac_digits = 0;
    if b.get(end) == Some(&b'.') {
        end += 1;
        while b.get(end).is_some_and(u8::is_ascii_digit) {
            end += 1;
            frac_digits += 1;
        }
    }
    if int_digits + frac_digits == 0 {
        return None;
    }
    if matches!(b.get(end), Some(b'e' | b'E')) {
        let mut e = end + 1;
        if matches!(b.get(e), Some(b'+' | b'-')) {
            e += 1;
        }
        if b.get(e).is_some_and(u8::is_ascii_digit) {
            while b.get(e).is_some_and(u8::is_ascii_digit) {
                e += 1;
            }
            end = e;
        }
    }
    s.get(..end)?.parse::<f32>().ok().filter(|v| v.is_finite())
}

/// A volume: "0.5" is linear, "-6dB" is decibels. Clamped to 0..16.
pub(crate) fn volume(s: &str) -> Option<f32> {
    let t = s.trim();
    let v = number(t)?;
    let gain = if t.to_ascii_lowercase().ends_with("db") { 10f32.powf(v.clamp(-200.0, 24.1) / 20.0) } else { v };
    Some(gain.clamp(0.0, 16.0))
}

/// A note number, or a name with middle C as C3 ("C3" is 60, "F#-1" is 6).
fn note_name(s: &str) -> Option<f32> {
    let t = s.trim();
    if let Some(n) = number(t) {
        return Some(n.clamp(0.0, 127.0));
    }
    let mut c = t.chars();
    let base = match c.next()?.to_ascii_uppercase() {
        'C' => 0,
        'D' => 2,
        'E' => 4,
        'F' => 5,
        'G' => 7,
        'A' => 9,
        'B' => 11,
        _ => return None,
    };
    let rest = c.as_str();
    let (accidental, rest) = match rest.chars().next() {
        Some('#') => (1, rest.get(1..)?),
        Some('b') => (-1, rest.get(1..)?),
        _ => (0, rest),
    };
    let octave: i32 = rest.trim().parse().ok()?;
    let n = (octave + 2) * 12 + base + accidental;
    (0..=127).contains(&n).then_some(n as f32)
}

fn whole(s: &str) -> Option<u8> {
    number(s).map(|v| v.clamp(0.0, 127.0) as u8)
}

fn frames(s: &str) -> Option<u64> {
    number(s).map(|v| v.clamp(0.0, 1.0e12) as u64)
}

fn boolean(s: &str) -> Option<bool> {
    match s.trim().to_ascii_lowercase().as_str() {
        "true" | "yes" | "on" | "1" => Some(true),
        "false" | "no" | "off" | "0" => Some(false),
        other => number(other).map(|v| v != 0.0),
    }
}

fn clamp(v: Option<f32>, lo: f32, hi: f32, default: f32) -> f32 {
    v.map_or(default, |v| v.clamp(lo, hi))
}

/// Attributes of a sample, looked up through its group and `<groups>`: the innermost wins.
#[derive(Clone, Copy)]
struct Scope<'a, 'i> {
    levels: [Option<Node<'a, 'i>>; 3],
}

impl<'a> Scope<'a, '_> {
    fn get(&self, name: &str) -> Option<&'a str> {
        self.levels.iter().flatten().find_map(|n| n.attribute(name))
    }
    fn num(&self, name: &str) -> Option<f32> {
        self.get(name).and_then(number)
    }
}

fn elements<'a, 'i>(n: Node<'a, 'i>, tag: &'a str) -> impl Iterator<Item = Node<'a, 'i>> + 'a
where
    'i: 'a,
{
    n.children().filter(move |c| c.is_element() && c.tag_name().name() == tag)
}

/// A bare `&` that starts no entity would make the XML invalid; Decent Sampler reads it as text.
fn escape_ampersands(xml: &str) -> std::borrow::Cow<'_, str> {
    let bad = |rest: &str| {
        let end = rest.find(';').filter(|i| *i <= 12);
        !end.and_then(|i| rest.get(1..i)).is_some_and(|name| {
            matches!(name, "amp" | "lt" | "gt" | "quot" | "apos")
                || name.strip_prefix('#').is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric()))
        })
    };
    if !xml.match_indices('&').any(|(i, _)| xml.get(i..).is_some_and(bad)) {
        return std::borrow::Cow::Borrowed(xml);
    }
    let mut out = String::with_capacity(xml.len() + 64);
    for (i, ch) in xml.char_indices() {
        if ch == '&' && xml.get(i..).is_some_and(bad) {
            out.push_str("&amp;");
        } else {
            out.push(ch);
        }
    }
    std::borrow::Cow::Owned(out)
}

/// `path` from the preset's folder, with `\` as a separator and letter case forgiven, so
/// presets made on Windows and macOS play here.
pub(crate) fn resolve(dir: &Path, path: &str) -> PathBuf {
    let rel = path.trim().replace('\\', "/");
    let joined = if Path::new(&rel).is_absolute() { PathBuf::from(&rel) } else { dir.join(&rel) };
    if joined.exists() {
        return joined;
    }
    let mut at = if Path::new(&rel).is_absolute() { PathBuf::from("/") } else { dir.to_path_buf() };
    for part in rel.split('/').filter(|p| !p.is_empty() && *p != ".") {
        let exact = at.join(part);
        if exact.exists() || part == ".." {
            at = exact;
            continue;
        }
        let lower = part.to_lowercase();
        let found = std::fs::read_dir(&at)
            .into_iter()
            .flatten()
            .flatten()
            .find(|e| e.file_name().to_string_lossy().to_lowercase() == lower)
            .map(|e| e.path());
        match found {
            Some(p) => at = p,
            None => return joined,
        }
    }
    at
}

/// Parses a preset whose sample paths are relative to `dir`.
pub(crate) fn parse(xml: &str, dir: &Path) -> Result<Program, String> {
    let xml = escape_ampersands(xml.trim_start_matches('\u{feff}'));
    let opts = ParsingOptions { allow_dtd: true, nodes_limit: 4_000_000, ..ParsingOptions::default() };
    let doc = Document::parse_with_options(&xml, opts).map_err(|e| format!("not a Decent Sampler preset: {e}"))?;
    let root = doc.root_element();
    if root.tag_name().name() != "DecentSampler" {
        return Err("not a Decent Sampler preset".into());
    }
    let mut p = Program { volume: 1.0, ..Default::default() };
    let irs = RefCell::new(Vec::new());
    let mut tag_names: Vec<String> = Vec::new();
    for tags in elements(root, "tags") {
        for t in elements(tags, "tag") {
            let name = t.attribute("name").unwrap_or_default().trim().to_string();
            if name.is_empty() || tag_names.contains(&name) {
                continue;
            }
            tag_names.push(name);
            p.tags.push(Tag {
                volume: t.attribute("volume").and_then(volume).unwrap_or(1.0),
                polyphony: t.attribute("polyphony").and_then(number).map(|v| v.clamp(1.0, 256.0) as u32),
            });
        }
    }
    let mut tag = |p: &mut Program, s: Option<&str>| -> Vec<u32> {
        let mut out = Vec::new();
        for name in s.unwrap_or_default().split(',').map(str::trim).filter(|n| !n.is_empty()) {
            let i = match tag_names.iter().position(|t| t == name) {
                Some(i) => i,
                None => {
                    tag_names.push(name.to_string());
                    p.tags.push(Tag { volume: 1.0, polyphony: None });
                    tag_names.len() - 1
                }
            };
            if !out.contains(&(i as u32)) {
                out.push(i as u32);
            }
        }
        out
    };
    for groups in elements(root, "groups") {
        if let Some(v) = groups.attribute("volume").and_then(volume) {
            p.volume *= v;
        }
        for group in elements(groups, "group") {
            if p.groups.len() >= MAX_GROUPS {
                break;
            }
            let g = p.groups.len() as u32;
            let at = |name: &str| group.attribute(name).or_else(|| groups.attribute(name));
            let volume_of = |n: Node| n.attribute("volume").and_then(volume).unwrap_or(1.0);
            let mod_volume = group.attribute("modVolume").and_then(volume).unwrap_or(1.0);
            let group_tags = tag(&mut p, at("tags"));
            p.groups.push(Group {
                volume: (volume_of(group) * mod_volume).clamp(0.0, 16.0),
                mod_volume,
                enabled: at("enabled").and_then(boolean).unwrap_or(true),
                tags: group_tags,
                effects: effects(group, dir, &irs),
            });
            for o in elements(group, "oscillator") {
                if p.zones.len() >= MAX_ZONES {
                    break;
                }
                let Some(wave) = o.attribute("waveform").and_then(Wave::parse) else { continue };
                let s = Scope { levels: [Some(o), Some(group), Some(groups)] };
                let mut zone = zone(&s, g, u32::MAX, &mut |n| tag(&mut p, n));
                // Oscillators stop at once unless told to release.
                if s.get("release").is_none() {
                    zone.env.release = 0.0;
                }
                zone.osc = Some(Osc {
                    wave,
                    pluck_type: clamp(s.num("pluckType"), 0.0, 1.0, 0.5),
                    damping: clamp(s.num("damping"), 0.0, 1.0, 0.5),
                });
                p.zones.push(zone);
            }
            for sample in elements(group, "sample") {
                if p.zones.len() >= MAX_ZONES {
                    break;
                }
                let s = Scope { levels: [Some(sample), Some(group), Some(groups)] };
                let Some(path) = sample.attribute("path").filter(|x| !x.trim().is_empty()) else { continue };
                let file = resolve(dir, path);
                let fi = match p.files.iter().position(|f| f.path == file) {
                    Some(i) => i,
                    None => {
                        p.files.push(SampleFile { path: file, max_start: 0, loops: false, maybe_loops: false });
                        p.files.len() - 1
                    }
                };
                let zone = zone(&s, g, fi as u32, &mut |n| tag(&mut p, n));
                if let Some(f) = p.files.get_mut(fi) {
                    f.max_start = f.max_start.max(zone.start);
                    let explicit = zone.looping.start.is_some() || zone.looping.end.is_some();
                    match zone.looping.enabled {
                        Some(false) => {}
                        Some(true) | None if explicit => f.loops = true,
                        _ => f.maybe_loops = true,
                    }
                }
                p.zones.push(zone);
            }
        }
    }
    p.seq_len = p.zones.iter().filter(|z| z.seq_mode != SeqMode::Always).map(|z| z.seq_pos).max().unwrap_or(1).max(1);
    let tag_index = |name: &str| tag_names.iter().position(|t| t == name.trim()).map(|i| i as u32);
    let mut sounding = vec![false; p.groups.len()];
    for z in &p.zones {
        if let Some(s) = sounding.get_mut(z.group as usize) {
            *s = true;
        }
    }
    p.effects = effects(root, dir, &irs);
    let ctx = Ctx { groups: &p.groups, effects: &p.effects, sounding, tag: &tag_index, irs: &irs, dir };
    let mut controls = Vec::new();
    for ui in elements(root, "ui") {
        for tab in elements(ui, "tab") {
            controls.extend(tab_controls(tab, &ctx));
        }
    }
    let mut cc = Vec::new();
    let mut keys = Vec::new();
    for midi in elements(root, "midi") {
        for c in elements(midi, "cc") {
            if let Some(n) = c.attribute("number").and_then(whole) {
                let b = bindings(c, &ctx);
                if !b.is_empty() {
                    cc.push((n, b));
                }
            }
        }
        for n in elements(midi, "note") {
            if let Some(k) = n.attribute("note").and_then(note_name) {
                let b = bindings(n, &ctx);
                if !b.is_empty() {
                    keys.push((k as u8, b));
                }
            }
        }
    }
    let lfos: Vec<Lfo> = elements(root, "modulators")
        .flat_map(|m| elements(m, "lfo"))
        .take(64)
        .map(|l| Lfo {
            wave: l.attribute("shape").and_then(Wave::parse).filter(|w| *w != Wave::Pluck).unwrap_or(Wave::Sine),
            rate: l.attribute("frequency").and_then(number).map_or(1.0, |v| v.clamp(0.0, 1000.0)),
            amount: l.attribute("modAmount").and_then(number).map_or(1.0, |v| v.clamp(0.0, 1.0)),
            bindings: bindings(l, &ctx),
        })
        .filter(|l| !l.bindings.is_empty())
        .collect();
    p.controls = controls;
    p.cc = cc;
    p.keys = keys;
    p.lfos = lfos;
    p.irs = irs.into_inner();
    name_controls(&mut p.controls);
    Ok(p)
}

/// Most effects in a chain.
const MAX_EFFECTS: usize = 64;

/// The effects in `n`'s `<effects>`.
fn effects(n: Node, dir: &Path, irs: &RefCell<Vec<PathBuf>>) -> Vec<Effect> {
    elements(n, "effects")
        .flat_map(|e| elements(e, "effect"))
        .take(MAX_EFFECTS)
        .map(|fx| Effect {
            kind: fx.attribute("type").and_then(FxKind::parse),
            // A value the plug-in can't read counts as 0.
            params: fx
                .attributes()
                .filter_map(|a| Some((FxParam::attribute(a.name())?, number(a.value()).unwrap_or(0.0))))
                .collect(),
            enabled: fx.attribute("enabled").and_then(boolean).unwrap_or(true),
            tags: fx
                .attribute("tags")
                .unwrap_or_default()
                .split(',')
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .map(str::to_string)
                .collect(),
            ir: fx.attribute("irFile").filter(|f| !f.trim().is_empty()).map(|f| ir_index(irs, resolve(dir, f))),
        })
        .collect()
}

/// The index of impulse response `path`, added when new.
fn ir_index(irs: &RefCell<Vec<PathBuf>>, path: PathBuf) -> u32 {
    let mut v = irs.borrow_mut();
    match v.iter().position(|p| *p == path) {
        Some(i) => i as u32,
        None => {
            v.push(path);
            v.len() as u32 - 1
        }
    }
}

fn zone(s: &Scope, group: u32, file: u32, tag: &mut dyn FnMut(Option<&str>) -> Vec<u32>) -> Zone {
    let note = |name: &str, default: u8| {
        s.get(name).and_then(|v| number(v).map(|n| n.clamp(0.0, 127.0) as u8)).unwrap_or(default)
    };
    let keys = (note("loNote", 0), note("hiNote", 127));
    let vels = (note("loVel", 0), note("hiVel", 127));
    // loCCn / hiCCn, the innermost level winning per attribute.
    let mut ranges: Vec<(u8, Option<u8>, Option<u8>)> = Vec::new();
    for node in s.levels.iter().flatten() {
        for a in node.attributes() {
            let (lo, n) = match (a.name().strip_prefix("loCC"), a.name().strip_prefix("hiCC")) {
                (Some(n), _) => (true, n),
                (_, Some(n)) => (false, n),
                _ => continue,
            };
            let (Ok(c), Some(v)) = (n.parse::<u8>(), whole(a.value())) else { continue };
            if c > 127 {
                continue;
            }
            let i = match ranges.iter().position(|r| r.0 == c) {
                Some(i) => i,
                None => {
                    ranges.push((c, None, None));
                    ranges.len() - 1
                }
            };
            if let Some(r) = ranges.get_mut(i) {
                let slot = if lo { &mut r.1 } else { &mut r.2 };
                slot.get_or_insert(v);
            }
        }
    }
    let ccs = ranges.into_iter().map(|(c, lo, hi)| (c, lo.unwrap_or(0), hi.unwrap_or(127))).collect();
    let seq_mode = match s.get("seqMode").map(|m| m.trim().to_ascii_lowercase()) {
        Some(m) if m == "round_robin" => SeqMode::RoundRobin,
        Some(m) if m == "random" => SeqMode::Random,
        Some(m) if m == "true_random" => SeqMode::TrueRandom,
        _ => SeqMode::Always,
    };
    let trigger = match s.get("trigger").map(|m| m.trim().to_ascii_lowercase()) {
        Some(m) if m == "release" => Trigger::Release,
        Some(m) if m == "first" => Trigger::First,
        Some(m) if m == "legato" => Trigger::Legato,
        _ => Trigger::Attack,
    };
    let d = DEFAULT_ENV;
    let secs = |name: &str, default: f32| clamp(s.num(name), 0.0, 3600.0, default);
    let curve = |name: &str, default: f32| clamp(s.num(name), -100.0, 100.0, default);
    // Volume multiplies across levels: here only the sample's own.
    let volume = s.levels.first().copied().flatten().and_then(|n| n.attribute("volume")).and_then(volume);
    Zone {
        group,
        file,
        root: s.get("rootNote").and_then(note_name).unwrap_or(48.0),
        keys: (keys.0.min(keys.1), keys.0.max(keys.1)),
        vels: (vels.0.min(vels.1), vels.0.max(vels.1)),
        ccs,
        start: s.get("start").and_then(frames).unwrap_or(0),
        end: s.get("end").and_then(frames),
        tuning: clamp(s.num("tuning"), -96.0, 96.0, 0.0),
        volume: volume.unwrap_or(1.0),
        pan: clamp(s.num("pan"), -100.0, 100.0, 0.0),
        key_track: clamp(s.num("pitchKeyTrack"), -4.0, 4.0, 1.0),
        vel_track: clamp(s.num("ampVelTrack"), 0.0, 1.0, 1.0),
        bend: clamp(s.num("pitchBendRange"), 0.0, 96.0, 2.0),
        trigger,
        seq_mode,
        seq_len: s.num("seqLength").map(|v| v.clamp(1.0, 1024.0) as u32),
        seq_pos: clamp(s.num("seqPosition"), 1.0, 1024.0, 1.0) as u32,
        env: Env {
            attack: secs("attack", d.attack),
            decay: secs("decay", d.decay),
            sustain: clamp(s.num("sustain"), 0.0, 1.0, d.sustain),
            release: secs("release", d.release),
            attack_curve: curve("attackCurve", d.attack_curve),
            decay_curve: curve("decayCurve", d.decay_curve),
            release_curve: curve("releaseCurve", d.release_curve),
        },
        looping: Loop {
            enabled: s.get("loopEnabled").and_then(boolean),
            start: s.get("loopStart").and_then(frames),
            end: s.get("loopEnd").and_then(frames),
            crossfade: s.get("loopCrossfade").and_then(frames).unwrap_or(0),
            equal_power: s.get("loopCrossfadeMode").is_none_or(|m| !m.trim().eq_ignore_ascii_case("linear")),
        },
        tags: tag(s.get("tags")),
        silenced_by: tag(s.get("silencedByTags")),
        fast_choke: s.get("silencingMode").is_none_or(|m| !m.trim().eq_ignore_ascii_case("normal")),
        osc: None,
    }
}

struct Ctx<'a> {
    groups: &'a [Group],
    /// The instrument's effects.
    effects: &'a [Effect],
    /// Groups that have samples or oscillators: bindings to the others would do nothing.
    sounding: Vec<bool>,
    tag: &'a dyn Fn(&str) -> Option<u32>,
    irs: &'a RefCell<Vec<PathBuf>>,
    dir: &'a Path,
}

/// The groups a group-level binding means: `groupIndex`/`position`, or every group with one of
/// its `tags`.
fn binding_groups(b: Node, ctx: &Ctx) -> Vec<u32> {
    let sounding = |g: &u32| ctx.sounding.get(*g as usize).copied().unwrap_or(false);
    if let Some(tags) = b.attribute("tags") {
        let wanted: Vec<u32> = tags.split(',').filter_map(|t| (ctx.tag)(t)).collect();
        return (0..ctx.groups.len() as u32)
            .filter(|g| ctx.groups.get(*g as usize).is_some_and(|x| x.tags.iter().any(|t| wanted.contains(t))))
            .filter(sounding)
            .collect();
    }
    let g = b.attribute("groupIndex").or_else(|| b.attribute("position")).and_then(number);
    match g {
        Some(g) if g >= 0.0 => Some(g as u32).filter(sounding).into_iter().collect(),
        _ => Vec::new(),
    }
}

/// The effects an effect binding drives: by `effectIndex` (or `position`) in the instrument's
/// chain or group `groupIndex`'s, or every effect there with one of its `tags`.
fn fx_target(b: Node, ctx: &Ctx, level: &str, param: &str) -> Option<Target> {
    let param = FxParam::binding(param)?;
    let index = b.attribute("effectIndex").or_else(|| b.attribute("position")).and_then(number);
    let wanted: Vec<&str> =
        b.attribute("tags").unwrap_or_default().split(',').map(str::trim).filter(|t| !t.is_empty()).collect();
    let pick = |group: Option<u32>, chain: &[Effect]| -> Vec<FxRef> {
        chain
            .iter()
            .enumerate()
            .filter(|(i, e)| match wanted.is_empty() {
                true => index == Some(*i as f32),
                false => e.tags.iter().any(|t| wanted.contains(&t.as_str())),
            })
            .map(|(i, _)| FxRef { group, index: i as u16 })
            .collect()
    };
    let refs: Vec<FxRef> = if level == "group" {
        let groups: Vec<u32> = match b.attribute("groupIndex").and_then(number) {
            Some(g) if g >= 0.0 => vec![g as u32],
            _ => (0..ctx.groups.len() as u32).collect(),
        };
        groups
            .into_iter()
            .flat_map(|g| ctx.groups.get(g as usize).map(|x| pick(Some(g), &x.effects)).unwrap_or_default())
            .collect()
    } else {
        pick(None, ctx.effects)
    };
    (!refs.is_empty()).then_some(Target::Fx(refs, param))
}

/// How a binding turns its source's value into its target's.
fn translation(b: Node) -> Option<Translation> {
    Some(match b.attribute("translation").map(|t| t.trim().to_ascii_lowercase()) {
        Some(t) if t == "linear" => Translation::Linear {
            lo: b.attribute("translationOutputMin").and_then(number).unwrap_or(0.0),
            hi: b.attribute("translationOutputMax").and_then(number).unwrap_or(1.0),
        },
        Some(t) if t == "table" => {
            let mut points: Vec<(f32, f32)> = b
                .attribute("translationTable")
                .unwrap_or_default()
                .split(';')
                .filter_map(|pair| {
                    let (x, y) = pair.split_once(',')?;
                    Some((number(x)?, number(y)?))
                })
                .take(1024)
                .collect();
            points.sort_by(|a, b| a.0.total_cmp(&b.0));
            if points.is_empty() { Translation::Raw } else { Translation::Table(points) }
        }
        Some(t) if t == "fixed_value" => {
            Translation::Fixed(fixed(b.attribute("translationValue").unwrap_or_default())?)
        }
        // Presets also write a fixed value as `value="true"`.
        None if b.attribute("value").is_some() => Translation::Fixed(fixed(b.attribute("value").unwrap_or_default())?),
        _ => Translation::Raw,
    })
}

fn binding(b: Node, ctx: &Ctx) -> Option<Binding> {
    let kind = b.attribute("type").unwrap_or("amp").trim().to_ascii_lowercase();
    let level = b.attribute("level").unwrap_or("instrument").trim().to_ascii_lowercase();
    let param = b.attribute("parameter")?.trim();
    if kind == "effect" {
        let target = fx_target(b, ctx, &level, param)?;
        let translation = match target {
            // A file to switch to: its index among the instrument's impulse responses.
            Target::Fx(_, FxParam::Ir) => {
                let path = b.attribute("translationValue").or_else(|| b.attribute("value"))?;
                Translation::Fixed(ir_index(ctx.irs, resolve(ctx.dir, path)) as f32)
            }
            _ => translation(b)?,
        };
        let reversed = b.attribute("translationReversed").and_then(boolean).unwrap_or(false);
        return Some(Binding { target, translation, reversed });
    }
    // Other kinds (UI controls driving each other, MIDI out...) are not played.
    if !matches!(kind.as_str(), "amp" | "general") {
        return None;
    }
    let all: Vec<u32> =
        (0..ctx.groups.len() as u32).filter(|g| ctx.sounding.get(*g as usize).copied().unwrap_or(false)).collect();
    let groups = || if level == "group" { binding_groups(b, ctx) } else { all.clone() };
    let tag = || b.attribute("identifier").or_else(|| b.attribute("tags")).and_then(|t| (ctx.tag)(t));
    let env = |stage| Some(Target::Env(groups(), stage));
    let target = match param.to_ascii_uppercase().as_str() {
        "AMP_VOLUME" | "GROUP_VOLUME" | "GLOBAL_VOLUME" => match level.as_str() {
            "group" => Target::GroupVolume(groups()),
            "tag" => Target::TagVolume(tag()?),
            _ => Target::Volume,
        },
        "TAG_VOLUME" => Target::TagVolume(tag()?),
        "TAG_ENABLED" => Target::TagEnabled(tag()?),
        "ENABLED" if level == "tag" => Target::TagEnabled(tag()?),
        "ENABLED" => Target::GroupEnabled(groups()),
        "GLOBAL_TUNING" => Target::Tuning,
        "GROUP_TUNING" => Target::GroupTuning(groups()),
        "AMP_PAN" | "GROUP_PAN" | "PAN" if level == "group" => Target::GroupPan(groups()),
        "AMP_PAN" | "GLOBAL_PAN" | "PAN" => Target::Pan,
        "OSCILLATOR_PLUCK_TYPE" => Target::PluckType(groups()),
        "OSCILLATOR_DAMPING" => Target::Damping(groups()),
        "AMP_VEL_TRACK" | "AMPVELTRACK" => Target::VelTrack(groups()),
        "ENV_ATTACK" => env(Stage::Attack)?,
        "ENV_DECAY" => env(Stage::Decay)?,
        "ENV_SUSTAIN" => env(Stage::Sustain)?,
        "ENV_RELEASE" => env(Stage::Release)?,
        "ENV_ATTACK_CURVE" => env(Stage::AttackCurve)?,
        "ENV_DECAY_CURVE" => env(Stage::DecayCurve)?,
        "ENV_RELEASE_CURVE" => env(Stage::ReleaseCurve)?,
        _ => return None,
    };
    let translation = translation(b)?;
    if let Target::GroupVolume(g)
    | Target::GroupTuning(g)
    | Target::GroupPan(g)
    | Target::VelTrack(g)
    | Target::Env(g, _)
    | Target::GroupEnabled(g)
    | Target::PluckType(g)
    | Target::Damping(g) = &target
        && g.is_empty()
    {
        return None;
    }
    let reversed = b.attribute("translationReversed").and_then(boolean).unwrap_or(false);
    Some(Binding { target, translation, reversed })
}

/// A fixed binding value: a number, or true/false.
fn fixed(v: &str) -> Option<f32> {
    number(v).or_else(|| boolean(v).map(|x| if x { 1.0 } else { 0.0 }))
}

fn bindings(n: Node, ctx: &Ctx) -> Vec<Binding> {
    elements(n, "binding").filter_map(|b| binding(b, ctx)).collect()
}

/// A box on the UI, to find the label that names a control.
#[derive(Clone, Copy)]
struct Bounds {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

fn bounds(n: Node) -> Bounds {
    let v = |name: &str| n.attribute(name).and_then(number).unwrap_or(0.0);
    Bounds { x: v("x"), y: v("y"), w: v("width"), h: v("height") }
}

fn tab_controls(tab: Node, ctx: &Ctx) -> Vec<Control> {
    let labels: Vec<(Bounds, String)> = tab
        .children()
        .filter(|c| c.is_element() && c.tag_name().name() == "label")
        .filter_map(|l| Some((bounds(l), l.attribute("text")?.trim().to_string())))
        .filter(|(_, t)| !t.is_empty())
        .collect();
    // The label just above the control and across it, else the nearest to its left.
    let label_for = |b: Bounds| -> String {
        let above = labels
            .iter()
            .filter(|(l, _)| l.x < b.x + b.w && l.x + l.w > b.x && l.y < b.y + 8.0 && b.y - (l.y + l.h) < 40.0)
            .min_by(|a, c| (b.y - a.0.y).abs().total_cmp(&(b.y - c.0.y).abs()));
        let left = labels
            .iter()
            .filter(|(l, _)| {
                l.x + l.w <= b.x + 4.0
                    && b.x - (l.x + l.w) < 40.0
                    && (l.y + l.h / 2.0 - b.y - b.h / 2.0).abs() < b.h.max(16.0)
            })
            .min_by(|a, c| (b.x - a.0.x).total_cmp(&(b.x - c.0.x)));
        above.or(left).map(|(_, t)| t.clone()).unwrap_or_default()
    };
    let mut out = Vec::new();
    for c in tab.children().filter(Node::is_element) {
        if out.len() >= MAX_CONTROLS {
            break;
        }
        let kind = c.tag_name().name();
        let named = |c: Node| {
            [c.attribute("parameterName"), c.attribute("label"), c.attribute("text"), c.attribute("name")]
                .into_iter()
                .flatten()
                .map(str::trim)
                .find(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| label_for(bounds(c)))
        };
        match kind {
            "labeled-knob" | "labeledKnob" | "control" | "knob" | "slider" => {
                let lo = c.attribute("minValue").and_then(number).unwrap_or(0.0);
                let hi = c.attribute("maxValue").and_then(number).unwrap_or(1.0);
                let (lo, hi) = (lo.min(hi), lo.max(hi));
                let b = bindings(c, ctx);
                if b.is_empty() {
                    continue;
                }
                // The value means the target's unit when it passes through unchanged.
                let direct = |t: &Translation| match t {
                    Translation::Raw => true,
                    Translation::Linear { lo: a, hi: b } => *a == lo && *b == hi,
                    _ => false,
                };
                let unit =
                    b.iter().find(|x| direct(&x.translation) && !x.reversed).map_or(Unit::None, |x| unit_of(&x.target));
                let default = c.attribute("value").and_then(number).unwrap_or(lo).clamp(lo, hi);
                out.push(Control {
                    id: String::new(),
                    name: named(c),
                    min: lo,
                    max: hi,
                    default,
                    bindings: b,
                    choices: Vec::new(),
                    unit,
                });
            }
            "button" | "menu" => {
                let child = if kind == "menu" { "option" } else { "state" };
                let choices: Vec<(String, Vec<Binding>)> = elements(c, child)
                    .take(256)
                    .map(|o| (o.attribute("name").unwrap_or_default().trim().to_string(), bindings(o, ctx)))
                    .collect();
                if choices.is_empty() || choices.iter().all(|(_, b)| b.is_empty()) {
                    continue;
                }
                let n = choices.len() as f32;
                // Menus count from 1; buttons from 0.
                let v = c.attribute("value").and_then(number).unwrap_or(if kind == "menu" { 1.0 } else { 0.0 });
                let default = if kind == "menu" { v - 1.0 } else { v }.clamp(0.0, n - 1.0).round();
                out.push(Control {
                    id: String::new(),
                    name: named(c),
                    min: 0.0,
                    max: n - 1.0,
                    default,
                    bindings: Vec::new(),
                    choices,
                    unit: Unit::None,
                });
            }
            _ => {}
        }
    }
    out
}

fn unit_of(t: &Target) -> Unit {
    match t {
        Target::Env(_, Stage::Attack | Stage::Decay | Stage::Release) => Unit::Seconds,
        Target::Tuning | Target::GroupTuning(_) => Unit::Semitones,
        Target::Fx(_, FxParam::Frequency) => Unit::Hertz,
        _ => Unit::None,
    }
}

/// Gives every control a name ("Control 3" when the preset has none) and a unique id derived
/// from it ("LP FILTER" → `lp_filter`).
fn name_controls(controls: &mut [Control]) {
    let mut ids: Vec<String> = Vec::new();
    for (i, c) in controls.iter_mut().enumerate() {
        if c.name.is_empty() {
            c.name = format!("Control {}", i + 1);
        }
        let mut base: String = c
            .name
            .to_lowercase()
            .chars()
            .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '_' })
            .collect::<String>()
            .split('_')
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("_");
        if base.is_empty() {
            base = format!("control_{}", i + 1);
        }
        let mut id = base.clone();
        let mut n = 2;
        while ids.contains(&id) {
            id = format!("{base}_{n}");
            n += 1;
        }
        ids.push(id.clone());
        c.id = id;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_read_like_decent_sampler() {
        assert_eq!(number(" 0.5dB"), Some(0.5));
        assert_eq!(number("-3"), Some(-3.0));
        assert_eq!(number("1e3x"), Some(1000.0));
        assert_eq!(number(".25"), Some(0.25));
        assert_eq!(number("abc"), None);
        assert_eq!(number("-"), None);
        assert_eq!(volume("0.5"), Some(0.5));
        assert!((volume("-6dB").unwrap_or(0.0) - 0.501_187).abs() < 1e-5);
        assert_eq!(volume("-6"), Some(0.0));
        assert_eq!(note_name("C3"), Some(60.0));
        assert_eq!(note_name("A4"), Some(81.0));
        assert_eq!(note_name("F#-1"), Some(18.0));
        assert_eq!(note_name("64"), Some(64.0));
        assert_eq!(note_name("H2"), None);
    }

    #[test]
    fn stray_ampersands_are_text() {
        let p =
            parse(r#"<DecentSampler><ui><tab><label text="Bass & Drums"/></tab></ui></DecentSampler>"#, Path::new("/"));
        assert!(p.is_ok());
        assert_eq!(escape_ampersands("a &amp; b &#8212; c & d"), "a &amp; b &#8212; c &amp; d");
    }

    #[test]
    fn attributes_inherit_and_volumes_multiply() {
        let xml = r#"<DecentSampler>
          <groups volume="0.5" attack="0.2" tuning="1" seqMode="round_robin">
            <group volume="-6dB" modVolume="2" tags="pad" release="2">
              <sample path="a.wav" rootNote="C3" loNote="40" hiNote="20" volume="0.5" seqPosition="3" release="1"/>
              <sample path="a.wav" start="100" loopStart="10" loopEnd="20"/>
            </group>
          </groups>
        </DecentSampler>"#;
        let p = parse(xml, Path::new("/lib")).unwrap();
        assert_eq!(p.volume, 0.5);
        let g = &p.groups[0];
        assert!((g.volume - 2.0 * 0.501_187).abs() < 1e-4);
        assert_eq!(p.files.len(), 1);
        assert_eq!(p.files[0].path, Path::new("/lib/a.wav"));
        assert_eq!(p.files[0].max_start, 100);
        assert!(p.files[0].loops);
        let z = &p.zones[0];
        assert_eq!((z.root, z.keys, z.volume, z.tuning), (60.0, (20, 40), 0.5, 1.0));
        assert_eq!((z.env.attack, z.env.release), (0.2, 1.0));
        assert_eq!((z.seq_mode, z.seq_pos), (SeqMode::RoundRobin, 3));
        assert_eq!(p.zones[1].env.release, 2.0);
        assert_eq!(p.zones[1].root, 48.0);
        assert_eq!(p.seq_len, 3);
        assert_eq!((p.tags.len(), z.tags.clone()), (1, vec![0]));
    }

    #[test]
    fn controls_get_names_and_bindings() {
        let xml = r#"<DecentSampler>
          <ui><tab name="main">
            <label x="4" y="20" width="65" height="16" text="PCM ATTACK"/>
            <labeled-knob x="12" y="34" width="45" height="45" label="" minValue="0" maxValue="10" value="0">
              <binding type="amp" level="group" position="0" parameter="ENV_ATTACK"/>
            </labeled-knob>
            <labeled-knob x="200" y="34" width="45" height="45" label="Release" minValue="0" maxValue="1" value="0.5">
              <binding type="amp" level="group" position="0" parameter="ENV_RELEASE" translation="linear" translationOutputMin="0" translationOutputMax="10"/>
              <binding type="amp" level="group" position="9" parameter="ENV_RELEASE"/>
            </labeled-knob>
            <labeled-knob x="300" y="34" width="45" height="45" label="Reverb" minValue="0" maxValue="1">
              <binding type="effect" level="instrument" position="0" parameter="FX_REVERB_WET_LEVEL"/>
            </labeled-knob>
            <button value="0">
              <state name="OFF"><binding type="effect" level="instrument" effectIndex="0" parameter="ENABLED" value="false"/></state>
              <state name="ON"><binding type="effect" level="instrument" effectIndex="0" parameter="ENABLED" value="true"/></state>
            </button>
            <menu x="0" y="100" width="80" height="20" value="2">
              <option name="Soft"><binding type="general" level="group" position="0" parameter="ENABLED" translation="fixed_value" translationValue="false"/></option>
              <option name="Hard"><binding type="general" level="group" position="0" parameter="ENABLED" translation="fixed_value" translationValue="true"/></option>
            </menu>
          </tab></ui>
          <groups><group><sample path="a.wav"/></group></groups>
          <effects><effect type="reverb" wetLevel="0.5"/></effects>
          <midi><cc number="1"><binding type="amp" level="instrument" parameter="AMP_VOLUME" translation="table" translationTable="1,2; 0,0"/></cc></midi>
        </DecentSampler>"#;
        let p = parse(xml, Path::new("/")).unwrap();
        let ids: Vec<&str> = p.controls.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, ["pcm_attack", "release", "reverb", "control_4", "control_5"]);
        let attack = &p.controls[0];
        assert_eq!((attack.unit, attack.max), (Unit::Seconds, 10.0));
        // The binding to a group that does not exist is dropped.
        assert_eq!(p.controls[1].bindings.len(), 1);
        assert_eq!(p.controls[1].bindings[0].value(0.5, 0.0, 1.0), 5.0);
        let fx = vec![FxRef { group: None, index: 0 }];
        assert_eq!(p.controls[2].bindings[0].target, Target::Fx(fx.clone(), FxParam::Wet));
        assert_eq!(p.controls[3].choices[0].1[0].target, Target::Fx(fx, FxParam::Enabled));
        assert_eq!((p.controls[4].default, p.controls[4].max), (1.0, 1.0));
        assert_eq!(p.controls[4].choices[0].1[0].value(0.0, 0.0, 1.0), 0.0);
        let (n, b) = &p.cc[0];
        assert_eq!(*n, 1);
        assert_eq!(b[0].value(63.5, 0.0, 127.0), 1.0);
    }

    #[test]
    fn hostile_input_does_not_panic() {
        for xml in [
            "",
            "<DecentSampler",
            "<Other/>",
            r#"<DecentSampler><groups><group><sample path="" /><sample path="x" loNote="-5" hiNote="999" start="-1" end="nan" tuning="1e40" seqPosition="-3"/></group></groups></DecentSampler>"#,
            r#"<DecentSampler><ui><tab><menu/><button><state/></button><control minValue="5" maxValue="-5"><binding parameter="AMP_VOLUME" translation="table" translationTable=";;,;1"/></control></tab></ui></DecentSampler>"#,
        ] {
            let _ = parse(xml, Path::new("/"));
        }
    }
}
