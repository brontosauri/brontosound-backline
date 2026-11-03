//! Building blocks shared by the built-in devices.

use soundcraft_dsp::{ParamInfo, Taper, Unit};

pub(crate) const fn lin(
    id: &'static str,
    name: &'static str,
    min: f32,
    max: f32,
    default: f32,
    unit: Unit,
) -> ParamInfo {
    ParamInfo { id, name, min, max, default, unit, taper: Taper::Linear, choices: &[] }
}

pub(crate) const fn log(
    id: &'static str,
    name: &'static str,
    min: f32,
    max: f32,
    default: f32,
    unit: Unit,
) -> ParamInfo {
    ParamInfo { id, name, min, max, default, unit, taper: Taper::Log, choices: &[] }
}

pub(crate) const fn choice(
    id: &'static str,
    name: &'static str,
    choices: &'static [&'static str],
    default: usize,
) -> ParamInfo {
    let max = if choices.is_empty() { 0.0 } else { (choices.len() - 1) as f32 };
    ParamInfo { id, name, min: 0.0, max, default: default as f32, unit: Unit::Choice, taper: Taper::Linear, choices }
}

/// Current parameter values, indexed like the static table.
pub(crate) struct Params {
    pub(crate) info: &'static [ParamInfo],
    values: Vec<f32>,
}

impl Params {
    pub(crate) fn new(info: &'static [ParamInfo]) -> Self {
        Self { info, values: info.iter().map(|p| p.default).collect() }
    }

    pub(crate) fn set(&mut self, id: &str, value: f32) -> bool {
        let Some(i) = self.info.iter().position(|p| p.id == id) else { return false };
        match (self.values.get_mut(i), self.info.get(i)) {
            (Some(v), Some(p)) => *v = p.clamp(value),
            _ => return false,
        }
        true
    }

    pub(crate) fn get(&self, id: &str) -> Option<f32> {
        let i = self.info.iter().position(|p| p.id == id)?;
        self.values.get(i).copied()
    }

    /// Value by index; 0 if out of range.
    pub(crate) fn v(&self, i: usize) -> f32 {
        self.values.get(i).copied().unwrap_or(0.0)
    }
}

/// A MIDI message at a frame offset within a block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MidiEvent {
    pub offset: u32,
    pub msg: [u8; 3],
}

impl MidiEvent {
    pub fn note_on(offset: u32, ch: u8, note: u8, vel: u8) -> Self {
        Self { offset, msg: [0x90 | (ch & 15), note & 127, vel & 127] }
    }
    pub fn note_off(offset: u32, ch: u8, note: u8) -> Self {
        Self { offset, msg: [0x80 | (ch & 15), note & 127, 0] }
    }
    /// Note-on with velocity > 0.
    pub fn is_on(&self) -> bool {
        self.msg[0] & 0xF0 == 0x90 && self.msg[2] > 0
    }
    /// Note-off, or note-on with velocity 0.
    pub fn is_off(&self) -> bool {
        self.msg[0] & 0xF0 == 0x80 || (self.msg[0] & 0xF0 == 0x90 && self.msg[2] == 0)
    }
    pub fn channel(&self) -> u8 {
        self.msg[0] & 15
    }
}

/// Fixed-capacity event list for instruments: `note_on`/`midi` push, `process` drains in
/// offset order. Never allocates after construction.
pub(crate) struct Events {
    ev: Vec<MidiEvent>,
}

const MAX_EVENTS: usize = 512;

impl Events {
    pub(crate) fn new() -> Self {
        Self { ev: Vec::with_capacity(MAX_EVENTS) }
    }
    pub(crate) fn push(&mut self, offset: usize, msg: [u8; 3]) {
        if self.ev.len() < MAX_EVENTS {
            self.ev.push(MidiEvent { offset: offset.min(u32::MAX as usize) as u32, msg });
        }
    }
}

/// Stable sort by offset without allocating (insertion sort: lists are short and nearly sorted).
pub fn sort_events(ev: &mut [MidiEvent]) {
    for i in 1..ev.len() {
        let mut j = i;
        while j > 0 && ev.get(j - 1).map(|e| e.offset) > ev.get(j).map(|e| e.offset) {
            ev.swap(j - 1, j);
            j -= 1;
        }
    }
}

/// An instrument driven by [`run`]: events are applied at their frame offsets between
/// rendered spans.
pub(crate) trait Synth {
    fn events(&mut self) -> &mut Events;
    fn handle(&mut self, msg: [u8; 3]);
    /// Writes frames `from..to` of every channel in `io`.
    fn render(&mut self, io: &mut [Vec<f32>], from: usize, to: usize);
}

pub(crate) fn run(s: &mut impl Synth, io: &mut [Vec<f32>], frames: usize) {
    let frames = io.iter().map(Vec::len).min().unwrap_or(0).min(frames);
    sort_events(&mut s.events().ev);
    let mut pos = 0;
    for i in 0..s.events().ev.len() {
        let Some(e) = s.events().ev.get(i).copied() else { break };
        let at = (e.offset as usize).min(frames);
        if at > pos {
            s.render(io, pos, at);
            pos = at;
        }
        s.handle(e.msg);
    }
    if pos < frames {
        s.render(io, pos, frames);
    }
    s.events().ev.clear();
}

/// ADSR envelope: linear attack, exponential decay and release (times to -60 dB).
#[derive(Clone, Copy, Default)]
pub(crate) struct Adsr {
    pub(crate) level: f32,
    stage: u8, // 0 idle, 1 attack, 2 decay/sustain, 3 release
    attack: f32,
    decay: f32,
    sustain: f32,
    release: f32,
}

pub(crate) fn exp_coef(ms: f32, sr: f32) -> f32 {
    let n = (ms.max(0.1) * 0.001 * sr).max(1.0);
    (0.001f32.ln() / n).exp()
}

impl Adsr {
    pub(crate) fn set(&mut self, a_ms: f32, d_ms: f32, sustain: f32, r_ms: f32, sr: f32) {
        self.attack = 1.0 / (a_ms.max(0.1) * 0.001 * sr).max(1.0);
        self.decay = exp_coef(d_ms, sr);
        self.sustain = sustain.clamp(0.0, 1.0);
        self.release = exp_coef(r_ms, sr);
    }
    pub(crate) fn gate_on(&mut self) {
        self.stage = 1;
    }
    pub(crate) fn gate_off(&mut self) {
        if self.stage != 0 {
            self.stage = 3;
        }
    }
    pub(crate) fn active(&self) -> bool {
        self.stage != 0
    }
    pub(crate) fn reset(&mut self) {
        self.stage = 0;
        self.level = 0.0;
    }
    pub(crate) fn next(&mut self) -> f32 {
        match self.stage {
            1 => {
                self.level += self.attack;
                if self.level >= 1.0 {
                    self.level = 1.0;
                    self.stage = 2;
                }
            }
            2 => self.level = self.sustain + (self.level - self.sustain) * self.decay,
            3 => {
                self.level *= self.release;
                if self.level < 1.0e-5 {
                    self.reset();
                }
            }
            _ => {}
        }
        self.level
    }
}

/// Small fast PRNG for noise (xorshift32).
pub(crate) struct Rng(u32);

impl Rng {
    pub(crate) fn new(seed: u32) -> Self {
        Self(seed.max(1))
    }
    pub(crate) fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }
    /// White noise in -1..1.
    pub(crate) fn noise(&mut self) -> f32 {
        (self.next() as f32 / u32::MAX as f32) * 2.0 - 1.0
    }
}

/// PolyBLEP residual for band-limited steps; `t` phase 0..1, `dt` phase increment.
pub(crate) fn poly_blep(t: f32, dt: f32) -> f32 {
    if t < dt {
        let x = t / dt;
        x + x - x * x - 1.0
    } else if t > 1.0 - dt {
        let x = (t - 1.0) / dt;
        x * x + x + x + 1.0
    } else {
        0.0
    }
}

pub(crate) fn note_hz(note: f32) -> f32 {
    440.0 * 2f32.powf((note - 69.0) / 12.0)
}

pub(crate) fn sane_rate(sr: f32) -> f32 {
    if sr.is_finite() && sr >= 8000.0 { sr.min(384_000.0) } else { 48_000.0 }
}

/// Copies channel 0 into the other channels of `io` for frames `from..to`.
pub(crate) fn copy_first(io: &mut [Vec<f32>], from: usize, to: usize) {
    if let Some((first, rest)) = io.split_first_mut()
        && let Some(src) = first.get(from..to)
    {
        for ch in rest {
            if let Some(dst) = ch.get_mut(from..to) {
                dst.copy_from_slice(src);
            }
        }
    }
}
