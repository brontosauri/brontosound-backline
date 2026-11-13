//! Reads SFZ text the way ARIA does: comments, `#include`, `#define`, headers, and opcodes
//! with ARIA's aliases, units and ranges (`notes/opcode-table.tsv` in the reverse-engineering
//! folder lists what Sforzando's parser registers). The file is hostile input: unknown opcodes
//! are ignored, numbers are clamped, nothing panics.

use super::fx::{Effect, Kind};
use super::region::*;
use crate::sampler::resolve_in;
use std::path::{Path, PathBuf};

/// Biggest SFZ file (and include) read, deepest `#include` nesting, most regions and effects.
pub(crate) const MAX_FILE: u64 = 32 << 20;
const MAX_DEPTH: usize = 16;
const MAX_REGIONS: usize = 1 << 16;
const MAX_EFFECTS: usize = 16;

/// Text with comments removed and `#include`s and `#define`s resolved.
fn preprocess(text: &str, root: &Path, defines: &mut Vec<(String, String)>, depth: usize, out: &mut String) {
    let text = text.trim_start_matches('\u{feff}');
    let mut block = false;
    for raw in text.lines() {
        // Comments: `//` to the end of the line, `/* ... */` across lines.
        let mut line = String::new();
        let mut rest = raw;
        loop {
            if block {
                match rest.find("*/") {
                    Some(i) => {
                        block = false;
                        rest = rest.get(i + 2..).unwrap_or_default();
                    }
                    None => break,
                }
            }
            let (a, b) = (rest.find("//"), rest.find("/*"));
            match (a, b) {
                (Some(a), Some(b)) if b < a => {
                    line.push_str(rest.get(..b).unwrap_or_default());
                    block = true;
                    rest = rest.get(b + 2..).unwrap_or_default();
                }
                (Some(a), _) => {
                    line.push_str(rest.get(..a).unwrap_or_default());
                    break;
                }
                (None, Some(b)) => {
                    line.push_str(rest.get(..b).unwrap_or_default());
                    block = true;
                    rest = rest.get(b + 2..).unwrap_or_default();
                }
                (None, None) => {
                    line.push_str(rest);
                    break;
                }
            }
        }
        // `$NAME` → its value, longest names first.
        if line.contains('$') && !line.trim_start().starts_with("#define") {
            for (name, value) in defines.iter() {
                if line.contains(name.as_str()) {
                    line = line.replace(name.as_str(), value);
                }
            }
        }
        let t = line.trim();
        if let Some(r) = t.strip_prefix("#define") {
            let mut parts = r.split_whitespace();
            if let (Some(name), Some(value)) = (parts.next(), parts.next())
                && name.starts_with('$')
                && defines.len() < 4096
            {
                defines.retain(|d| d.0 != name);
                defines.push((name.to_string(), value.to_string()));
                defines.sort_by_key(|d| std::cmp::Reverse(d.0.len()));
            }
        } else if let Some(r) = t.strip_prefix("#include") {
            let path = r.trim().trim_matches('"');
            if depth < MAX_DEPTH && !path.is_empty() {
                let file = resolve_in(root, path);
                let small = std::fs::metadata(&file).is_ok_and(|m| m.len() <= MAX_FILE);
                if let Some(text) = small.then(|| std::fs::read(&file).ok()).flatten() {
                    preprocess(&String::from_utf8_lossy(&text), root, defines, depth + 1, out);
                }
            }
        } else {
            out.push_str(&line);
        }
        out.push('\n');
    }
}

/// `<Define name="$x" value="y"/>` entries of an ARIA bank file next to (or above) the SFZ:
/// libraries packaged for Sforzando keep their sample folder there.
fn bank_defines(dir: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for folder in dir.ancestors().take(3) {
        let banks = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path());
        for bank in banks.filter(|p| p.to_string_lossy().to_lowercase().ends_with(".bank.xml")) {
            let Ok(xml) = std::fs::read_to_string(&bank) else { continue };
            for tag in xml.split("<Define").skip(1) {
                let attr = |name: &str| {
                    let at = tag.find(&format!("{name}=\""))? + name.len() + 2;
                    let rest = tag.get(at..)?;
                    rest.get(..rest.find('"')?).map(str::to_string)
                };
                if let (Some(n), Some(v)) = (attr("name"), attr("value"))
                    && n.starts_with('$')
                {
                    out.push((n, v));
                }
            }
        }
        if !out.is_empty() {
            break;
        }
    }
    out
}

/// Splits preprocessed text into `(header, opcodes)`; each opcode is `(name, value)`.
fn sections(text: &str) -> Vec<(String, Vec<(String, String)>)> {
    let mut out: Vec<(String, Vec<(String, String)>)> = Vec::new();
    for line in text.lines() {
        let mut rest = line;
        while !rest.trim().is_empty() {
            let t = rest.trim_start();
            if let Some(r) = t.strip_prefix('<') {
                let Some(end) = r.find('>') else { break };
                out.push((r.get(..end).unwrap_or_default().trim().to_lowercase(), Vec::new()));
                rest = r.get(end + 1..).unwrap_or_default();
                continue;
            }
            // An opcode: a name, `=`, and a value running to the next ` name=` or `<`.
            let Some(eq) = t.find('=') else { break };
            let name = t.get(..eq).unwrap_or_default().trim().to_lowercase();
            let after = t.get(eq + 1..).unwrap_or_default();
            let mut end = after.len();
            if let Some(h) = after.find('<') {
                end = end.min(h);
            }
            let mut search = 0;
            while let Some(e) = after.get(search..).and_then(|x| x.find('=')).map(|e| e + search) {
                if e >= end {
                    break;
                }
                // The name before this `=` starts after the last space.
                let head = after.get(..e).unwrap_or_default();
                match head.rfind(char::is_whitespace) {
                    Some(sp) if head.get(sp + 1..).is_some_and(|n| !n.is_empty() && is_name(n)) => {
                        end = sp;
                        break;
                    }
                    _ => search = e + 1,
                }
            }
            let value = after.get(..end).unwrap_or_default().trim().to_string();
            if !name.is_empty()
                && is_name(&name)
                && let Some((_, ops)) = out.last_mut()
            {
                ops.push((name, value));
            }
            rest = after.get(end..).unwrap_or_default();
        }
    }
    out
}

fn is_name(s: &str) -> bool {
    s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '#' || c == '&')
}

/// Leading number, like `strtod`: "12.5db" is 12.5.
fn num(s: &str) -> Option<f32> {
    let s = s.trim();
    let b = s.as_bytes();
    let mut end = usize::from(matches!(b.first(), Some(b'+' | b'-')));
    let mut digits = 0;
    while b.get(end).is_some_and(u8::is_ascii_digit) {
        end += 1;
        digits += 1;
    }
    if b.get(end) == Some(&b'.') {
        end += 1;
        while b.get(end).is_some_and(u8::is_ascii_digit) {
            end += 1;
            digits += 1;
        }
    }
    if digits == 0 {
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

/// A key: a number, or a note name with middle C as c4 ("c4" is 60, "a#-1" is 10).
fn note(s: &str) -> Option<i32> {
    let t = s.trim();
    if let Some(n) = num(t) {
        return Some(n as i32);
    }
    let mut c = t.chars();
    let base = match c.next()?.to_ascii_lowercase() {
        'c' => 0,
        'd' => 2,
        'e' => 4,
        'f' => 5,
        'g' => 7,
        'a' => 9,
        'b' => 11,
        _ => return None,
    };
    let rest = c.as_str();
    let (accidental, rest) = match rest.chars().next() {
        Some('#') => (1, rest.get(1..)?),
        Some('b') => (-1, rest.get(1..)?),
        _ => (0, rest),
    };
    let octave: i32 = rest.trim().parse().ok()?;
    Some((octave + 1) * 12 + base + accidental)
}

/// Splits a trailing number off a name: "amplitude_oncc36" → ("amplitude_oncc", 36).
fn tail(name: &str) -> Option<(&str, u32)> {
    let digits = name.bytes().rev().take_while(u8::is_ascii_digit).count();
    if digits == 0 || digits > 5 {
        return None;
    }
    let (head, n) = name.split_at(name.len() - digits);
    Some((head, n.parse().ok()?))
}

fn eg_stage(s: &str) -> Option<Stage> {
    Some(match s {
        "delay" => Stage::Delay,
        "start" => Stage::Start,
        "attack" => Stage::Attack,
        "hold" => Stage::Hold,
        "decay" => Stage::Decay,
        "sustain" => Stage::Sustain,
        "release" => Stage::Release,
        "depth" => Stage::Depth,
        _ => return None,
    })
}

fn eg_kind(s: &str) -> Option<(EgKind, &str)> {
    [("ampeg_", EgKind::Amp), ("fileg_", EgKind::Fil), ("pitcheg_", EgKind::Pitch)]
        .into_iter()
        .find_map(|(p, k)| s.strip_prefix(p).map(|r| (k, r)))
}

fn lfo_kind(s: &str) -> Option<(EgKind, &str)> {
    [("amplfo_", EgKind::Amp), ("fillfo_", EgKind::Fil), ("pitchlfo_", EgKind::Pitch)]
        .into_iter()
        .find_map(|(p, k)| s.strip_prefix(p).map(|r| (k, r)))
}

/// A value in an opcode's unit times the target's scale, worked out in double as ARIA's
/// converting parsers do (80 × 0.01 is 0.8, not 0.79999998).
fn scaled(v: f32, scale: f64) -> f32 {
    (f64::from(v) * scale) as f32
}

/// What a modulation's name targets, and what its depth is multiplied by.
fn target(name: &str) -> Option<(Target, f64)> {
    Some(match name {
        "volume" | "gain" => (Target::Volume, 1.0),
        "amplitude" => (Target::Amplitude, 0.01),
        "pan" | "position" => (Target::Pan, 1.0),
        "width" => (Target::Width, 0.01),
        "tune" | "pitch" => (Target::Tune, 1.0),
        "cutoff" | "cutoff1" => (Target::Cutoff(0), 1.0),
        "cutoff2" => (Target::Cutoff(1), 1.0),
        "resonance" | "resonance1" => (Target::Resonance(0), 1.0),
        "resonance2" => (Target::Resonance(1), 1.0),
        "delay" => (Target::Delay, 1.0),
        "offset" => (Target::Offset, 1.0),
        "amp_veltrack" => (Target::VelTrack, 0.01),
        "eq1_gain" => (Target::EqGain(0), 1.0),
        "eq2_gain" => (Target::EqGain(1), 1.0),
        "eq3_gain" => (Target::EqGain(2), 1.0),
        "bitred" => (Target::Bitred, 0.01),
        "decim" => (Target::Decim, 0.01),
        "eq1_freq" => (Target::EqFreq(0), 1.0),
        "eq2_freq" => (Target::EqFreq(1), 1.0),
        "eq3_freq" => (Target::EqFreq(2), 1.0),
        _ => {
            if let Some((k, r)) = eg_kind(name) {
                (Target::Eg(k, eg_stage(r)?), 1.0)
            } else {
                let (k, r) = lfo_kind(name)?;
                match r {
                    "depth" => (Target::LfoDepth(k), 1.0),
                    "freq" => (Target::LfoFreq(k), 1.0),
                    _ => return None,
                }
            }
        }
    })
}

/// What an SFZ 2 LFO or flex envelope can modulate (`lfoN_pitch`, `egN_eq1gain`...), and what
/// its depth is multiplied by. ARIA leaves `width` alone.
fn link_target(name: &str) -> Option<(Target, f64)> {
    Some(match name {
        "volume" => (Target::Volume, 1.0),
        "amplitude" => (Target::Amplitude, 0.01),
        "pan" => (Target::Pan, 1.0),
        "pitch" => (Target::Tune, 1.0),
        "cutoff" => (Target::Cutoff(0), 1.0),
        "cutoff2" => (Target::Cutoff(1), 1.0),
        "resonance" => (Target::Resonance(0), 1.0),
        "resonance2" => (Target::Resonance(1), 1.0),
        "eq1gain" => (Target::EqGain(0), 1.0),
        "eq2gain" => (Target::EqGain(1), 1.0),
        "eq3gain" => (Target::EqGain(2), 1.0),
        "eq1freq" => (Target::EqFreq(0), 1.0),
        "eq2freq" => (Target::EqFreq(1), 1.0),
        "eq3freq" => (Target::EqFreq(2), 1.0),
        _ => return None,
    })
}

/// `lfoN_*` and `egN_*` (SFZ 2): an LFO's or flex envelope's own settings, its controllers, or
/// its hold on a target with that hold's controllers. False when `name` is not one.
fn flex(r: &mut Region, name: &str, v: f32) -> bool {
    let (lfo, rest) = match (name.strip_prefix("lfo"), name.strip_prefix("eg")) {
        (Some(rest), _) => (true, rest),
        (_, Some(rest)) => (false, rest),
        _ => return false,
    };
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    let (Some(n), Some(rest)) =
        (rest.get(..digits).and_then(|d| d.parse::<u16>().ok()), rest.get(digits..).and_then(|x| x.strip_prefix('_')))
    else {
        return false;
    };
    let index = if lfo {
        r.lfos.iter().position(|l| l.n == n).or_else(|| {
            (r.lfos.len() < MAX_LFOS).then(|| {
                r.lfos.push(LfoN::new(n));
                r.lfos.len() - 1
            })
        })
    } else {
        r.egs.iter().position(|e| e.n == n).or_else(|| {
            (r.egs.len() < MAX_EGS).then(|| {
                r.egs.push(EgN { n, points: Vec::new(), sustain: 0, dynamic: false, ampeg: false });
                r.egs.len() - 1
            })
        })
    };
    let Some(index) = index else { return true };
    let i = index as u8;
    // A controller's hold on one of the generator's settings or links: `..._onccN` and the like.
    let modulated = |r: &mut Region, head: &str, cc: u32| -> bool {
        let cc = cc.min(255) as u16;
        for (suffix, what) in [("_oncc", 0), ("_curvecc", 1), ("_smoothcc", 2), ("_stepcc", 3)] {
            let Some(param) = head.strip_suffix(suffix) else { continue };
            let (target, scale) = if lfo {
                let p = match param {
                    "freq" => LfoParam::Freq,
                    "delay" => LfoParam::Delay,
                    "fade" => LfoParam::Fade,
                    "phase" => LfoParam::Phase,
                    "wave" => LfoParam::Wave,
                    other => return link(r, Gen::Lfo(i), other, Some((cc, what)), v),
                };
                (Target::LfoN(i, p), 1.0)
            } else {
                let p = match tail(param) {
                    Some(("level", k)) if (k as usize) < MAX_POINTS => EgParam::Level(k as u8),
                    Some(("time", k)) if (k as usize) < MAX_POINTS => EgParam::Time(k as u8),
                    _ => return link(r, Gen::Eg(i), param, Some((cc, what)), v),
                };
                (Target::EgN(i, p), 1.0)
            };
            r.modulate(target, cc, |m| set_mod(m, what, scaled(v, scale)));
            return true;
        }
        false
    };
    if let Some((head, cc)) = tail(rest)
        && modulated(r, head, cc)
    {
        return true;
    }
    if lfo {
        let Some(l) = r.lfos.get_mut(index) else { return true };
        // `lfoN_wave2` and the like: the second wave (1 is the main one).
        let (param, k) = match tail(rest) {
            Some((p, k)) if (1..=8).contains(&k) => (p, k as usize - 1),
            _ => (rest, 0),
        };
        let w = l.waves.get_mut(k);
        match (param, w) {
            ("wave", Some(w)) if (-1.0..=12.0).contains(&v) => {
                w.wave = v as i32;
                l.count = l.count.max(k as u8 + 1);
            }
            ("ratio", Some(w)) => w.ratio = v.clamp(-1000.0, 1000.0),
            ("scale", Some(w)) => w.scale = v.clamp(-1000.0, 1000.0),
            ("offset", Some(w)) => w.offset = v.clamp(-1000.0, 1000.0),
            ("freq", _) => l.freq = v.clamp(0.0, 1000.0),
            ("delay", _) => l.delay = v.clamp(0.0, 100.0),
            ("fade", _) => l.fade = v.clamp(0.0, 100.0),
            ("phase", _) => l.phase = v.clamp(0.0, 1.0),
            // `count` and `smooth` change nothing in ARIA.
            ("count" | "smooth" | "wave", _) => {}
            _ => return link(r, Gen::Lfo(i), rest, None, v),
        }
        return true;
    }
    let Some(e) = r.egs.get_mut(index) else { return true };
    let point = |e: &mut EgN, k: u32| -> Option<usize> {
        let k = k as usize;
        if k >= MAX_POINTS {
            return None;
        }
        if e.points.len() <= k {
            e.points.resize(k + 1, EgPoint::default());
        }
        Some(k)
    };
    match tail(rest) {
        Some(("level", k)) => {
            if let Some(p) = point(e, k).and_then(|k| e.points.get_mut(k)) {
                p.level = v.clamp(-1000.0, 1000.0);
            }
        }
        Some(("time", k)) => {
            if let Some(p) = point(e, k).and_then(|k| e.points.get_mut(k)) {
                p.time = v.clamp(0.0, 100.0);
            }
        }
        Some(("shape", k)) => {
            if let Some(p) = point(e, k).and_then(|k| e.points.get_mut(k)) {
                p.shape = v.clamp(-100.0, 100.0);
            }
        }
        // `curveN` changed nothing measurable; `points`, `loop`, `loop_count` change nothing in ARIA.
        Some(("curve", _)) => {}
        _ => match rest {
            "sustain" => e.sustain = v.clamp(0.0, (MAX_POINTS - 1) as f32) as u8,
            "dynamic" => e.dynamic = v != 0.0,
            "ampeg" => e.ampeg = v != 0.0,
            "points" | "loop" | "loop_count" => {}
            _ => return link(r, Gen::Eg(i), rest, None, v),
        },
    }
    true
}

/// Sets the part of a modulation an opcode names: 0 depth, 1 curve, 2 smoothing, 3 step.
fn set_mod(m: &mut Mod, what: u8, v: f32) {
    match what {
        0 => m.depth = v,
        1 => m.curve = v.clamp(0.0, 255.0) as u16,
        2 => m.smooth = v.clamp(0.0, 10_000.0),
        _ => m.step = v.abs(),
    }
}

/// A generator's hold on target `name`: its depth, or with `by` a controller's part in it.
fn link(r: &mut Region, from: Gen, name: &str, by: Option<(u16, u8)>, v: f32) -> bool {
    let Some((target, scale)) = link_target(name) else { return name == "width" || name.starts_with("width_") };
    let at = r.links.iter().position(|l| l.from == from && l.target == target).or_else(|| {
        (r.links.len() < MAX_LINKS).then(|| {
            // An amplitude link a controller scales starts at full depth.
            let depth = if target == Target::Amplitude { 1.0 } else { 0.0 };
            r.links.push(Link { from, target, depth });
            r.links.len() - 1
        })
    });
    let Some(at) = at else { return true };
    match by {
        None => {
            if let Some(l) = r.links.get_mut(at) {
                l.depth = scaled(v, scale);
            }
        }
        Some((cc, what)) => {
            r.modulate(Target::Link(at as u8), cc, |m| set_mod(m, what, if what == 0 { scaled(v, scale) } else { v }))
        }
    }
    true
}

fn filter_type(v: &str) -> FilterType {
    match v.trim().to_lowercase().as_str() {
        "lpf_1p" => FilterType::Lpf1,
        "hpf_1p" => FilterType::Hpf1,
        "lpf_4p" => FilterType::Lpf(2),
        "lpf_6p" => FilterType::Lpf(3),
        "hpf_2p" => FilterType::Hpf(1),
        "hpf_4p" => FilterType::Hpf(2),
        "hpf_6p" => FilterType::Hpf(3),
        "bpf_1p" | "bpf_2p" => FilterType::Bpf,
        "brf_1p" | "brf_2p" => FilterType::Brf,
        "apf_1p" => FilterType::Apf,
        "peq" => FilterType::Peq,
        "lsh" => FilterType::Lsh,
        "hsh" => FilterType::Hsh,
        "spl_2p" | "comb" | "pink" => FilterType::Skirt,
        // `lpf_2p`, and what ARIA does not know.
        _ => FilterType::Lpf(1),
    }
}

/// `<control>` state while reading: it shapes the regions that follow.
#[derive(Default)]
struct Control_ {
    default_path: String,
    note_offset: i32,
    octave_offset: i32,
}

struct Reader<'a> {
    dir: &'a Path,
    control: Control_,
    program: Program,
    labels: Vec<(u8, String)>,
    sets: Vec<(u8, f32)>,
    curve_points: Vec<(usize, Vec<(usize, f32)>)>,
}

impl Reader<'_> {
    fn key(&self, v: &str) -> Option<u8> {
        let n = note(v)? + self.control.note_offset + 12 * self.control.octave_offset;
        Some(n.clamp(0, 127) as u8)
    }

    fn file(&mut self, value: &str) -> Source {
        let v = value.trim();
        if let Some(generator) = v.strip_prefix('*') {
            return match generator.to_lowercase().as_str() {
                "sine" => Source::Sine,
                "noise" => Source::Noise,
                "saw" => Source::Saw,
                "square" => Source::Square,
                "triangle" => Source::Triangle,
                _ => Source::Silence,
            };
        }
        let path = resolve_in(self.dir, &format!("{}{v}", self.control.default_path));
        let files = &mut self.program.files;
        let i = files.iter().position(|f| f.path == path).unwrap_or_else(|| {
            files.push(SampleFile { path, max_offset: 0, loops: false });
            files.len() - 1
        });
        Source::File(i as u32)
    }

    /// Applies one opcode to a region. Unknown opcodes do nothing.
    fn apply(&mut self, r: &mut Region, name: &str, value: &str) {
        let f = num(value);
        let v = f.unwrap_or(0.0);
        let unit = |x: f32| (x / 127.0).clamp(0.0, 1.0);
        let pct = (v * 0.01).clamp(-100.0, 100.0);
        match name {
            "sample" => r.source = self.file(value),
            "key" => {
                if let Some(k) = self.key(value) {
                    r.keys = (k, k);
                    r.keycenter = Some(k);
                }
            }
            "lokey" => r.keys.0 = self.key(value).unwrap_or(r.keys.0),
            "hikey" => r.keys.1 = self.key(value).unwrap_or(r.keys.1),
            "pitch_keycenter" => {
                r.keycenter = if value.trim().eq_ignore_ascii_case("sample") { None } else { self.key(value) }
            }
            "lovel" => r.vels.0 = unit(v),
            "hivel" => r.vels.1 = unit(v),
            "lobend" => r.bend.0 = (v / 8192.0).clamp(-1.0, 1.0),
            "hibend" => r.bend.1 = (v / 8192.0).clamp(-1.0, 1.0),
            "lochanaft" => r.chanaft.0 = unit(v),
            "hichanaft" => r.chanaft.1 = unit(v),
            "lorand" => r.rand.0 = v.clamp(0.0, 1.0),
            "hirand" => r.rand.1 = v.clamp(0.0, 1.0),
            "lobpm" => r.bpm.0 = v.max(0.0),
            "hibpm" => r.bpm.1 = v.max(0.0),
            "trigger" => {
                r.trigger = match value.trim().to_lowercase().as_str() {
                    "release" => Trigger::Release,
                    "release_key" => Trigger::ReleaseKey,
                    "first" => Trigger::First,
                    "legato" => Trigger::Legato,
                    _ => Trigger::Attack,
                }
            }
            "sw_lokey" | "sw_hikey" => {
                if let Some(k) = self.key(value) {
                    let (lo, hi) = self.program.sw_range.unwrap_or((k, k));
                    self.program.sw_range = Some(if name == "sw_lokey" { (k, hi.max(k)) } else { (lo.min(k), k) });
                }
            }
            "sw_default" => self.program.sw_default = self.key(value).or(self.program.sw_default),
            "sw_last" => r.sw_last = self.key(value).map(|k| (k, k)),
            "sw_lolast" => r.sw_last = self.key(value).map(|k| (k, r.sw_last.map_or(k, |x| x.1.max(k)))),
            "sw_hilast" => r.sw_last = self.key(value).map(|k| (r.sw_last.map_or(k, |x| x.0.min(k)), k)),
            "sw_down" => r.sw_down = self.key(value),
            "sw_up" => r.sw_up = self.key(value),
            "sw_previous" => r.sw_previous = self.key(value),
            "seq_length" => r.seq_length = v.clamp(1.0, 1024.0) as u32,
            "seq_position" => r.seq_position = v.clamp(1.0, 1024.0) as u32,
            "group" | "groupidx" | "polyphony_group" => r.group = v.max(0.0) as u32,
            "off_by" | "offby" => r.off_by = f.filter(|x| *x >= 0.0).map(|x| x as u32),
            "off_mode" | "offmode" => {
                r.off_mode = match value.trim().to_lowercase().as_str() {
                    "normal" => OffMode::Normal,
                    "time" => OffMode::Fast,
                    _ => {
                        r.off_time = Region::default().off_time;
                        OffMode::Fast
                    }
                }
            }
            "off_time" => r.off_time = v.clamp(0.0, 100.0),
            "off_shape" => r.off_shape = v.clamp(-100.0, 100.0),
            "polyphony" => r.polyphony = f.filter(|x| *x >= 0.0).map(|x| x as u32),
            "note_polyphony" => r.note_polyphony = f.filter(|x| *x >= 1.0).map(|x| x as u32),
            "note_selfmask" => r.note_selfmask = !value.trim().eq_ignore_ascii_case("off"),
            "rt_dead" => r.rt_dead = value.trim().eq_ignore_ascii_case("on"),
            "rt_decay" | "rtdecay" => r.rt_decay = v.clamp(0.0, 200.0),
            "delay" => r.delay = v.clamp(0.0, 100.0),
            "delay_random" => r.delay_random = v.clamp(0.0, 100.0),
            "offset" => r.offset = f64::from(v.max(0.0)),
            "offset_mode" => r.offset_percent = value.trim().eq_ignore_ascii_case("percent"),
            "delay_beats" => r.delay_beats = v.clamp(0.0, 1000.0),
            "sw_vel" => r.sw_vel_previous = value.trim().eq_ignore_ascii_case("previous"),
            "offset_random" => r.offset_random = v.max(0.0) as u64,
            "end" => r.end = f.map(|x| x as i64),
            "count" => r.count = v.max(0.0) as u32,
            "bitred" | "decim" => r.crush = true,
            "loop_mode" | "loopmode" => {
                r.loop_mode = match value.trim().to_lowercase().as_str() {
                    "no_loop" => LoopMode::NoLoop,
                    "one_shot" => LoopMode::OneShot,
                    "loop_continuous" => LoopMode::Continuous,
                    "loop_sustain" => LoopMode::Sustain,
                    _ => r.loop_mode,
                }
            }
            "loop_start" | "loopstart" => r.loop_start = f.map(|x| x.max(0.0) as u64),
            "loop_end" | "loopend" => r.loop_end = f.map(|x| x.max(0.0) as u64),
            "loop_crossfade" => r.loop_crossfade = v.clamp(0.0, 10.0),
            "direction" => r.reverse = value.trim().eq_ignore_ascii_case("reverse"),
            "transpose" => r.transpose = v.clamp(-127.0, 127.0),
            "tune" | "pitch" => r.tune = v.clamp(-9600.0, 9600.0),
            "group_tune" => r.tune_levels[0] = v.clamp(-9600.0, 9600.0),
            "master_tune" => r.tune_levels[1] = v.clamp(-9600.0, 9600.0),
            "global_tune" => r.tune_levels[2] = v.clamp(-9600.0, 9600.0),
            "pitch_keytrack" | "tune_keytrack" => r.keytrack = v.clamp(-1200.0, 1200.0),
            "pitch_veltrack" | "tune_veltrack" => r.pitch_veltrack = v.clamp(-9600.0, 9600.0),
            "pitch_random" | "tune_random" => r.pitch_random = v.clamp(0.0, 9600.0),
            "bend_up" | "bendup" => r.bend_up = v.clamp(-9600.0, 9600.0),
            "bend_down" | "benddown" => r.bend_down = v.clamp(-9600.0, 9600.0),
            "bend_step" | "bendstep" => r.bend_step = v.clamp(1.0, 1200.0),
            "volume" => r.volume = v.clamp(-144.0, 48.0),
            "group_volume" | "volume_group" => r.volume_levels[0] = v.clamp(-144.0, 48.0),
            "master_volume" => r.volume_levels[1] = v.clamp(-144.0, 48.0),
            "global_volume" => r.volume_levels[2] = v.clamp(-144.0, 48.0),
            "amplitude" => r.amplitude = pct,
            "group_amplitude" => r.amplitude_levels[0] = pct,
            "master_amplitude" => r.amplitude_levels[1] = pct,
            "global_amplitude" => r.amplitude_levels[2] = pct,
            "pan" | "position" => r.pan = v.clamp(-100.0, 100.0),
            "group_pan" | "pan_group" => r.pan_levels[0] = v.clamp(-100.0, 100.0),
            "master_pan" => r.pan_levels[1] = v.clamp(-100.0, 100.0),
            "global_pan" => r.pan_levels[2] = v.clamp(-100.0, 100.0),
            "pan_law" => {
                r.pan_law = match value.trim().to_lowercase().as_str() {
                    "balance" | "no_law" => PanLaw::Balance,
                    _ => PanLaw::Mma,
                }
            }
            "pan_keytrack" | "position_keytrack" => r.pan_keytrack = v.clamp(-100.0, 100.0),
            "pan_keycenter" | "position_keycenter" => r.pan_keycenter = self.key(value).unwrap_or(60),
            "pan_veltrack" | "position_veltrack" => r.pan_veltrack = v.clamp(-200.0, 200.0),
            "width" => r.width = pct,
            "amp_keytrack" => r.amp_keytrack = v.clamp(-96.0, 12.0),
            "amp_keycenter" => r.amp_keycenter = self.key(value).unwrap_or(60),
            "amp_veltrack" => r.amp_veltrack = pct.clamp(-1.0, 1.0),
            "amp_random" => r.amp_random = v.clamp(0.0, 24.0),
            "xfin_lokey" | "xfin_hikey" | "xfout_lokey" | "xfout_hikey" => {
                let Some(k) = self.key(value) else { return };
                let fade = if name.starts_with("xfin") { &mut r.xfin_key } else { &mut r.xfout_key };
                let d = fade.get_or_insert(Fade { lo: f32::from(k), hi: f32::from(k) });
                if name.ends_with("lokey") { d.lo = f32::from(k) } else { d.hi = f32::from(k) }
            }
            "xfin_lovel" | "xfin_hivel" | "xfout_lovel" | "xfout_hivel" => {
                let fade = if name.starts_with("xfin") { &mut r.xfin_vel } else { &mut r.xfout_vel };
                let d = fade.get_or_insert(Fade { lo: unit(v), hi: unit(v) });
                if name.ends_with("lovel") { d.lo = unit(v) } else { d.hi = unit(v) }
            }
            "xf_keycurve" => r.xf_key_power = !value.trim().eq_ignore_ascii_case("gain"),
            "xf_velcurve" => r.xf_vel_power = !value.trim().eq_ignore_ascii_case("gain"),
            "xf_cccurve" => r.xf_cc_power = !value.trim().eq_ignore_ascii_case("gain"),
            "ampeg_dynamic" => r.ampeg_dynamic = v != 0.0,
            "fil_type" | "filtype" | "fil1_type" => r.filters[0].kind = filter_type(value),
            "fil2_type" => r.filters[1].kind = filter_type(value),
            "cutoff" | "cutoff1" => r.filters[0].cutoff = f.map(|x| x.clamp(0.0, 384_000.0)),
            "cutoff2" => r.filters[1].cutoff = f.map(|x| x.clamp(0.0, 384_000.0)),
            "resonance" | "resonance1" => r.filters[0].resonance = v.clamp(0.0, 96.0),
            "resonance2" => r.filters[1].resonance = v.clamp(0.0, 96.0),
            "fil_gain" | "fil1_gain" => r.filters[0].gain = v.clamp(-96.0, 96.0),
            "fil2_gain" => r.filters[1].gain = v.clamp(-96.0, 96.0),
            "fil_keytrack" | "fil1_keytrack" => r.filters[0].keytrack = v.clamp(-1200.0, 1200.0),
            "fil2_keytrack" => r.filters[1].keytrack = v.clamp(-1200.0, 1200.0),
            "fil_keycenter" | "fil1_keycenter" => r.filters[0].keycenter = self.key(value).unwrap_or(60),
            "fil2_keycenter" => r.filters[1].keycenter = self.key(value).unwrap_or(60),
            "fil_veltrack" | "fil1_veltrack" => r.filters[0].veltrack = v.clamp(-9600.0, 9600.0),
            "fil2_veltrack" => r.filters[1].veltrack = v.clamp(-9600.0, 9600.0),
            "fil_random" | "cutoff_random" => r.filters[0].random = v.clamp(0.0, 9600.0),
            "fil2_random" | "cutoff2_random" => r.filters[1].random = v.clamp(0.0, 9600.0),
            _ => self.apply_numbered(r, name, value, v),
        }
    }

    /// Opcodes with numbers in their names, envelopes, LFOs and modulations.
    fn apply_numbered(&mut self, r: &mut Region, name: &str, value: &str, v: f32) {
        let unit = |x: f32| (x / 127.0).clamp(0.0, 1.0);
        if flex(r, name, v) {
            return;
        }
        if let Some((k, rest)) = eg_kind(name) {
            let eg = match k {
                EgKind::Amp => &mut r.ampeg,
                EgKind::Fil => &mut r.fileg,
                EgKind::Pitch => &mut r.pitcheg,
            };
            let secs = v.clamp(0.0, 100.0);
            let field = match rest {
                "delay" => Some((&mut eg.delay, secs)),
                "start" => Some((&mut eg.start, v.clamp(0.0, 100.0))),
                "attack" => Some((&mut eg.attack, secs)),
                "hold" => Some((&mut eg.hold, secs)),
                "decay" => Some((&mut eg.decay, secs)),
                "sustain" => Some((&mut eg.sustain, v.clamp(0.0, 100.0))),
                "release" => Some((&mut eg.release, secs)),
                "depth" => Some((&mut eg.depth, v.clamp(-12_000.0, 12_000.0))),
                "vel2delay" => Some((&mut eg.vel2delay, v.clamp(-100.0, 100.0))),
                "vel2attack" => Some((&mut eg.vel2attack, v.clamp(-100.0, 100.0))),
                "vel2hold" => Some((&mut eg.vel2hold, v.clamp(-100.0, 100.0))),
                "vel2decay" => Some((&mut eg.vel2decay, v.clamp(-100.0, 100.0))),
                "vel2sustain" => Some((&mut eg.vel2sustain, v.clamp(-100.0, 100.0))),
                "vel2release" => Some((&mut eg.vel2release, v.clamp(-100.0, 100.0))),
                "vel2depth" => Some((&mut eg.vel2depth, v.clamp(-12_000.0, 12_000.0))),
                "attack_shape" => Some((&mut eg.attack_shape, v.clamp(-100.0, 100.0))),
                "decay_shape" => Some((&mut eg.decay_shape, v.clamp(-100.0, 100.0))),
                "release_shape" => Some((&mut eg.release_shape, v.clamp(-100.0, 100.0))),
                _ => None,
            };
            if let Some((slot, x)) = field {
                *slot = x;
                eg.used = true;
                return;
            }
        }
        if let Some((k, rest)) = lfo_kind(name) {
            let lfo = match k {
                EgKind::Amp => &mut r.amplfo,
                EgKind::Fil => &mut r.fillfo,
                EgKind::Pitch => &mut r.pitchlfo,
            };
            match rest {
                "delay" => return lfo.delay = v.clamp(0.0, 100.0),
                "fade" => return lfo.fade = v.clamp(0.0, 100.0),
                "freq" => return lfo.freq = v.clamp(0.0, 100.0),
                "depth" => return lfo.depth = v.clamp(-12_000.0, 12_000.0),
                _ => {}
            }
        }
        if let Some(rest) = name.strip_prefix("eq") {
            let band = match rest.as_bytes().first() {
                Some(b'1') => 0,
                Some(b'2') => 1,
                Some(b'3') => 2,
                _ => usize::MAX,
            };
            if let Some(eq) = r.eqs.get_mut(band) {
                match rest.get(1..).unwrap_or_default() {
                    "_freq" => return eq.freq = v.clamp(0.0, 30_000.0),
                    "_bw" => return eq.bw = v.clamp(0.001, 4.0),
                    "_gain" => return eq.gain = v.clamp(-96.0, 24.0),
                    "_vel2gain" => return eq.vel2gain = v.clamp(-96.0, 24.0),
                    "_vel2freq" => return eq.vel2freq = v.clamp(-30_000.0, 30_000.0),
                    _ => {}
                }
            }
        }
        // Random, aftertouch: ARIA's extended controllers 135, 129 and 130.
        for (suffix, cc) in
            [("_random", 135u16), ("_chanaft", 129), ("_polyaft", 130), ("chanaft", 129), ("polyaft", 130)]
        {
            if let Some((t, scale)) = name.strip_suffix(suffix).and_then(target) {
                return r.modulate(t, cc, |m| m.depth = scaled(v, scale));
            }
        }
        let Some((head, n)) = tail(name) else { return };
        match head {
            "locc" | "hicc" | "lohdcc" | "hihdcc" => {
                let x = if head.contains("hd") { v.clamp(0.0, 1.0) } else { unit(v) };
                let cc = n.min(255) as u16;
                let at = r.ccs.iter().position(|c| c.0 == cc).unwrap_or_else(|| {
                    r.ccs.push((cc, 0.0, 1.0));
                    r.ccs.len() - 1
                });
                if let Some(c) = r.ccs.get_mut(at) {
                    if head.starts_with("lo") { c.1 = x } else { c.2 = x }
                }
            }
            "on_locc" | "on_hicc" | "start_locc" | "start_hicc" => {
                let cc = n.min(255) as u16;
                let at = r.on_ccs.iter().position(|c| c.0 == cc).unwrap_or_else(|| {
                    r.on_ccs.push((cc, 0.0, 1.0));
                    r.on_ccs.len() - 1
                });
                if let Some(c) = r.on_ccs.get_mut(at) {
                    if head.ends_with("locc") { c.1 = unit(v) } else { c.2 = unit(v) }
                }
            }
            "xfin_locc" | "xfin_hicc" | "xfout_locc" | "xfout_hicc" => {
                let cc = n.min(255) as u16;
                let list = if head.starts_with("xfin") { &mut r.xfin_cc } else { &mut r.xfout_cc };
                let at = list.iter().position(|c| c.0 == cc).unwrap_or_else(|| {
                    list.push((cc, Fade { lo: unit(v), hi: unit(v) }));
                    list.len() - 1
                });
                if let Some((_, d)) = list.get_mut(at) {
                    if head.ends_with("locc") { d.lo = unit(v) } else { d.hi = unit(v) }
                }
            }
            "amp_velcurve_" => {
                let vel = n.min(127) as u8;
                r.velcurve.retain(|p| p.0 != vel);
                r.velcurve.push((vel, v.clamp(0.0, 1.0)));
                r.velcurve.sort_by_key(|p| p.0);
            }
            _ => {
                // target_onccN, target_ccN, target_curveccN, target_smoothccN, target_stepccN,
                // and the SFZ 1 spelling without the underscore (ampeg_attackccN).
                let cc = n.min(255) as u16;
                for (suffix, what) in
                    [("_oncc", 0), ("_curvecc", 1), ("_smoothcc", 2), ("_stepcc", 3), ("_cc", 0), ("cc", 0)]
                {
                    let Some((t, scale)) = head.strip_suffix(suffix).and_then(target) else { continue };
                    return r.modulate(t, cc, |m| match what {
                        0 => m.depth = scaled(v, scale),
                        1 => m.curve = v.clamp(0.0, 255.0) as u16,
                        2 => m.smooth = v.clamp(0.0, 10_000.0),
                        _ => m.step = scaled(v, scale).abs(),
                    });
                }
            }
        }
        let _ = value;
    }

    fn control(&mut self, name: &str, value: &str) {
        let v = num(value).unwrap_or(0.0);
        match name {
            "default_path" => self.control.default_path = value.trim().replace('\\', "/"),
            "hint_ram_based" => self.program.ram_based = v != 0.0,
            "note_offset" => self.control.note_offset = v.clamp(-127.0, 127.0) as i32,
            "octave_offset" => self.control.octave_offset = v.clamp(-10.0, 10.0) as i32,
            _ => {
                let Some((head, n)) = tail(name) else { return };
                let cc = n.min(127) as u8;
                match head {
                    "set_cc" => self.set(cc, (v / 127.0).clamp(0.0, 1.0)),
                    "set_hdcc" | "set_realcc" => self.set(cc, v.clamp(0.0, 1.0)),
                    "label_cc" if n < 128 => {
                        self.labels.retain(|l| l.0 != cc);
                        self.labels.push((cc, value.trim().to_string()));
                    }
                    _ => {}
                }
            }
        }
    }

    fn set(&mut self, cc: u8, value: f32) {
        self.sets.retain(|s| s.0 != cc);
        self.sets.push((cc, value));
    }

    fn curve(&mut self, ops: &[(String, String)]) {
        let mut index = None;
        let mut points = Vec::new();
        for (name, value) in ops {
            let v = num(value).unwrap_or(0.0);
            if name == "curve_index" {
                index = Some(v.clamp(0.0, 255.0) as usize);
            } else if let Some(("v", n)) = tail(name)
                && n < 128
            {
                points.push((n as usize, v.clamp(-1.0e6, 1.0e6)));
            }
        }
        // Without an index, curves number themselves after the built-ins.
        let index = index.unwrap_or(7 + self.curve_points.len());
        self.curve_points.retain(|c| c.0 != index);
        self.curve_points.push((index, points));
    }
}

/// Parses SFZ `text`; sample paths and includes are relative to `dir`.
pub(crate) fn parse(text: &str, dir: &Path) -> Result<Program, String> {
    let mut defines = bank_defines(dir);
    defines.sort_by_key(|d| std::cmp::Reverse(d.0.len()));
    let mut clean = String::with_capacity(text.len());
    preprocess(text, dir, &mut defines, 0, &mut clean);
    let mut reader = Reader {
        dir,
        control: Control_::default(),
        program: Program {
            sustain_cc: 64,
            sostenuto_cc: 66,
            sustain_lo: 1.0 / 127.0,
            sostenuto_lo: 1.0 / 127.0,
            ..Default::default()
        },
        labels: Vec::new(),
        sets: Vec::new(),
        curve_points: Vec::new(),
    };
    // What <global>, <master> and <group> have set so far: each region starts from its group.
    let mut levels = [Region::default(), Region::default(), Region::default()];
    let mut any = false;
    for (header, ops) in sections(&clean) {
        any = true;
        let start = |levels: &[Region; 3], i: usize| levels.get(i).cloned().unwrap_or_default();
        let depth = match header.as_str() {
            "control" => {
                ops.iter().for_each(|(n, v)| reader.control(n, v));
                continue;
            }
            "curve" => {
                reader.curve(&ops);
                continue;
            }
            "effect" => {
                // Plug-ins ARIA has not got are skipped, as ARIA skips them.
                let opcode = |n: &str| ops.iter().rev().find(|o| o.0 == n).map(|o| o.1.as_str());
                if let Some(kind) = opcode("type").and_then(Kind::of)
                    && reader.program.effects.len() < MAX_EFFECTS
                {
                    let param_offset = opcode("param_offset").and_then(num).map_or(0, |v| v.clamp(0.0, 255.0) as u16);
                    reader.program.effects.push(EffectDef { kind, param_offset });
                }
                continue;
            }
            "global" => 3,
            "master" => 2,
            "group" => 1,
            "region" => 0,
            // <midi>, <sample>: not played.
            _ => continue,
        };
        // A header starts from the one above it and resets the ones below.
        let mut r = match depth {
            3 => Region::default(),
            2 => start(&levels, 0),
            1 => start(&levels, 1),
            _ => start(&levels, 2),
        };
        // Of two `sample=` in one header Sforzando plays the first.
        let mut sampled = false;
        for (name, value) in &ops {
            match name.as_str() {
                "sample" if std::mem::replace(&mut sampled, true) => {}
                "sustain_cc" => reader.program.sustain_cc = num(value).map_or(64, |v| v.clamp(0.0, 127.0) as u8),
                "sostenuto_cc" => reader.program.sostenuto_cc = num(value).map_or(66, |v| v.clamp(0.0, 127.0) as u8),
                "sustain_lo" => reader.program.sustain_lo = num(value).map_or(1.0, |v| v.clamp(0.0, 127.0)) / 127.0,
                "sostenuto_lo" => reader.program.sostenuto_lo = num(value).map_or(1.0, |v| v.clamp(0.0, 127.0)) / 127.0,
                _ => reader.apply(&mut r, name, value),
            }
        }
        match depth {
            3 => levels = [r.clone(), r.clone(), r],
            2 => {
                levels[1] = r.clone();
                levels[2] = r;
            }
            1 => levels[2] = r,
            _ => {
                if reader.program.regions.len() < MAX_REGIONS && r.source != Source::None {
                    reader.program.regions.push(r);
                }
            }
        }
    }
    if !any {
        return Err("not an SFZ instrument".into());
    }
    Ok(finish(reader))
}

fn finish(reader: Reader) -> Program {
    let Reader { mut program, labels, sets, curve_points, .. } = reader;
    program.curves = Curve::builtins();
    for (index, points) in curve_points {
        // Points left out lie on the line between their neighbours; the ends default to 0 and 1.
        let mut known: Vec<(usize, f32)> = vec![(0, 0.0), (127, 1.0)];
        for (i, v) in points {
            known.retain(|k| k.0 != i);
            known.push((i, v));
        }
        known.sort_by_key(|k| k.0);
        let mut table = vec![0.0; 128];
        for w in known.windows(2) {
            if let [(a, va), (b, vb)] = w {
                for i in *a..=*b {
                    let t = if b > a { (i - a) as f32 / (b - a) as f32 } else { 0.0 };
                    if let Some(slot) = table.get_mut(i) {
                        *slot = va + (vb - va) * t;
                    }
                }
            }
        }
        if program.curves.len() <= index {
            program.curves.resize(index + 1, Curve(Curve::builtins().swap_remove(0).0));
        }
        if let Some(slot) = program.curves.get_mut(index) {
            *slot = Curve(table);
        }
    }
    // Files: how far in regions start, and whether one may loop.
    let mut used: Vec<u16> = Vec::new();
    for r in &mut program.regions {
        if let Source::File(i) = r.source
            && let Some(f) = program.files.get_mut(i as usize)
        {
            f.max_offset = f.max_offset.max((r.offset as u64).saturating_add(r.offset_random));
            // Loops, reversed or repeated plays and offsets in percent read the whole file.
            f.loops |= !matches!(r.loop_mode, LoopMode::NoLoop | LoopMode::OneShot)
                || r.reverse
                || r.count > 1
                || r.offset_percent;
        }
        used.extend(r.mods.iter().map(|m| m.cc));
        r.crush |= r.mods.iter().any(|m| matches!(m.target, Target::Bitred | Target::Decim));
        used.extend(r.ccs.iter().chain(&r.on_ccs).map(|c| c.0));
        used.extend(r.xfin_cc.iter().chain(&r.xfout_cc).map(|c| c.0));
    }
    program.uses_cc7 = used.contains(&7);
    program.uses_cc10 = used.contains(&10);
    // Parameters: every controller the file names, sets or listens to.
    let mut ccs: Vec<u8> = used.iter().filter(|c| **c < 128).map(|c| *c as u8).collect();
    ccs.extend(labels.iter().map(|l| l.0));
    ccs.extend(sets.iter().map(|s| s.0));
    for def in &program.effects {
        let first = usize::from(def.param_offset);
        let n = Effect::new(def).params();
        ccs.extend((first..first + n).filter_map(|c| u8::try_from(c).ok()).filter(|c| *c < 128));
    }
    ccs.sort_unstable();
    ccs.dedup();
    program.controls = ccs
        .into_iter()
        .map(|cc| Control {
            cc,
            label: labels.iter().find(|l| l.0 == cc).map_or_else(|| format!("CC {cc}"), |l| l.1.clone()),
            default: sets.iter().find(|s| s.0 == cc).map_or(0.0, |s| s.1),
            set: sets.iter().any(|s| s.0 == cc),
        })
        .collect();
    program
}

/// Whether text is an SFZ instrument we can read: plain text with at least one header.
/// Encrypted ARIA libraries keep the `.sfz` name over bytes that are not text.
pub(crate) fn readable(bytes: &[u8]) -> bool {
    let head = bytes.get(..bytes.len().min(1 << 16)).unwrap_or_default();
    let binary = head.iter().filter(|b| **b < 9 || (**b > 13 && **b < 32)).count();
    binary * 50 <= head.len() && String::from_utf8_lossy(head).contains('<')
}

/// Sample extensions only ARIA's own players can open.
pub(crate) fn encrypted_sample(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("audio"))
}

pub(crate) fn dir_of(path: &Path) -> PathBuf {
    path.parent().unwrap_or(Path::new(".")).to_path_buf()
}
