//! ARIA's envelope, filters and LFO, as read from Sforzando 1.982 (`libAria.so`: the envelope
//! at 0x442b50 / 0x449a30 / 0x44a130, the filter design at 0x4442f0 / 0x450ac0) and checked
//! against its output.

use super::region::{Eg, Filter, FilterType, Lfo};
use std::f32::consts::{LN_2, TAU};

/// How an envelope segment moves.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Shape {
    Line,
    Hold,
    /// y = offset + x, x multiplied by `r` each frame.
    Exp,
}

/// One envelope segment as the file gives it.
#[derive(Clone, Copy, Debug)]
struct Seg {
    level: f32,
    time: f32,
    shape: f32,
    /// A plain wait (delay, hold) however far the level has to go.
    hold: bool,
    /// The time is for a full-scale move: a shorter move takes proportionally less.
    proportional: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum State {
    Running,
    Sustain,
    Done,
}

/// A segment envelope: delay, attack, hold, decay, then sustain until released.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Envelope {
    segs: [Seg; 5],
    /// The segment playing; 4 is the release.
    at: usize,
    state: State,
    pub level: f64,
    shape: Shape,
    left: u32,
    x: f64,
    r: f64,
    offset: f64,
    slope: f64,
    sr: f32,
}

impl Envelope {
    pub(crate) const OFF: Envelope = Envelope {
        segs: [Seg { level: 0.0, time: 0.0, shape: 0.0, hold: false, proportional: false }; 5],
        at: 0,
        state: State::Done,
        level: 0.0,
        shape: Shape::Hold,
        left: 0,
        x: 0.0,
        r: 1.0,
        offset: 0.0,
        slope: 0.0,
        sr: 48_000.0,
    };

    /// Starts `eg` (times already carry velocity and controllers). `start` matters for the
    /// pitch and filter envelopes only: ARIA's amplitude envelope always starts at zero.
    pub(crate) fn start(eg: &Eg, start: f32, sr: f32) -> Envelope {
        let seg = |level: f32, time: f32, shape: f32, hold: bool, proportional: bool| Seg {
            level,
            time: if time.is_finite() { time.clamp(0.0, 1000.0) } else { 0.0 },
            shape,
            hold,
            proportional,
        };
        let mut e = Envelope {
            segs: [
                seg(start, eg.delay, 0.0, true, false),
                seg(1.0, eg.attack, eg.attack_shape, false, false),
                seg(1.0, eg.hold, 0.0, true, false),
                seg((eg.sustain * 0.01).clamp(0.0, 1.0), eg.decay, eg.decay_shape, false, true),
                seg(0.0, eg.release, eg.release_shape, false, false),
            ],
            state: State::Running,
            level: f64::from(start),
            sr,
            ..Envelope::OFF
        };
        e.enter(0);
        e
    }

    /// Sets up segment `at` from the current level, skipping the ones without length.
    fn enter(&mut self, mut at: usize) {
        loop {
            let Some(seg) = self.segs.get(at).copied() else {
                self.state = State::Done;
                return;
            };
            self.at = at;
            let cur = self.level;
            let target = f64::from(seg.level.clamp(-1.0, 1.0));
            let mut time = f64::from(seg.time);
            if seg.proportional {
                time *= cur - target;
            }
            // ARIA rounds lengths to whole groups of four frames.
            let len = ((time.max(0.0) * f64::from(self.sr) + 0.5).floor() as u32).saturating_add(2) & !3;
            if len == 0 {
                self.level = target;
                if at == 3 {
                    self.state = State::Sustain;
                    return;
                }
                if at >= 4 {
                    self.state = State::Done;
                    return;
                }
                at += 1;
                continue;
            }
            let d = target - cur;
            self.left = len;
            self.shape = if seg.hold || d.abs() < 0.001 {
                Shape::Hold
            } else if seg.shape.abs() < 0.0001 {
                self.slope = d / f64::from(len);
                Shape::Line
            } else {
                let s = f64::from(seg.shape);
                self.x = d / (s.exp() - 1.0);
                self.r = (s / f64::from(len)).exp();
                self.offset = cur - self.x;
                Shape::Exp
            };
            return;
        }
    }

    /// The key is up: release from wherever the envelope is.
    pub(crate) fn release(&mut self) {
        if self.state != State::Done && self.at != 4 {
            self.state = State::Running;
            self.enter(4);
        }
    }

    /// Releases over `time` seconds: from now, also when it is releasing already.
    pub(crate) fn release_in(&mut self, time: f32) {
        if self.state == State::Done {
            return;
        }
        if let Some(s) = self.segs.get_mut(4) {
            s.time = if time.is_finite() { time.clamp(0.0, 1000.0) } else { 0.0 };
        }
        self.state = State::Running;
        self.enter(4);
    }

    /// Releases in `time` seconds with `shape` instead (voices cut by `off_by` or stolen).
    pub(crate) fn cut(&mut self, time: f32, shape: f32) {
        if self.state == State::Done {
            return;
        }
        if let Some(s) = self.segs.get_mut(4) {
            s.time = time.clamp(0.0, 1000.0);
            s.shape = shape;
        }
        self.state = State::Running;
        self.enter(4);
    }

    #[cfg(test)]
    pub(crate) fn done(&self) -> bool {
        self.state == State::Done
    }

    pub(crate) fn releasing(&self) -> bool {
        self.at == 4 || self.state == State::Done
    }

    /// The next frame's level.
    #[inline]
    pub(crate) fn next(&mut self) -> f32 {
        match self.state {
            State::Done => return 0.0,
            State::Sustain => return self.level as f32,
            State::Running => {}
        }
        let out = match self.shape {
            Shape::Hold => self.level,
            Shape::Line => {
                let y = self.level;
                self.level += self.slope;
                y
            }
            Shape::Exp => {
                let y = self.offset + self.x;
                self.x *= self.r;
                self.level = y;
                y
            }
        };
        self.left -= 1;
        if self.left == 0 {
            match self.at {
                3 => self.state = State::Sustain,
                4 => {
                    self.state = State::Done;
                    self.level = 0.0;
                }
                at => self.enter(at + 1),
            }
        }
        out as f32
    }

    /// Moves on `frames` and returns the level it has reached (envelopes that modulate once
    /// per engine segment).
    pub(crate) fn advance(&mut self, frames: usize) -> f32 {
        for _ in 0..frames {
            self.next();
        }
        match (self.state, self.shape) {
            (State::Done, _) => 0.0,
            (State::Running, Shape::Exp) => (self.offset + self.x) as f32,
            _ => self.level as f32,
        }
    }

    /// ARIA ends a voice whose envelope, in its release, is under −90 dB after a segment.
    pub(crate) fn faded(&self) -> bool {
        self.state == State::Done || (self.at == 4 && self.level.abs() < 3.2e-5)
    }
}

/// An SFZ 1 LFO: a sine that waits `delay`, then fades in over `fade`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LfoState {
    /// Frames since the note began.
    t: f64,
    phase: f32,
}

impl LfoState {
    pub(crate) const START: LfoState = LfoState { t: 0.0, phase: 0.0 };

    /// Moves on `frames` at `freq` Hz and returns the LFO's value (−1..1, faded) there: ARIA
    /// aims each segment at where its modulators will be when it ends.
    pub(crate) fn step(&mut self, lfo: &Lfo, freq: f32, frames: usize, sr: f32) -> f32 {
        let before = (self.t / f64::from(sr)) as f32;
        self.t += frames as f64;
        let secs = (self.t / f64::from(sr)) as f32;
        if secs < lfo.delay {
            return 0.0;
        }
        // The wave starts when the delay is over.
        let run = (secs - before.max(lfo.delay)).max(0.0);
        self.phase = (self.phase + freq.max(0.0) * run).fract();
        let fade = if lfo.fade > 0.0 { ((secs - lfo.delay) / lfo.fade).min(1.0) } else { 1.0 };
        (TAU * self.phase).sin() * fade
    }
}

/// Biquad coefficients, normalized: b0, b1, b2, a1, a2.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Coefs([f32; 5]);

impl Coefs {
    const THROUGH: Coefs = Coefs([1.0, 0.0, 0.0, 0.0, 0.0]);

    /// As ARIA runs them, a direct form II with the gain up front: −a1, −a2, b0, b1/b0, b2/b0.
    fn aria(self) -> [f32; 5] {
        let [b0, b1, b2, a1, a2] = self.0;
        if b0.abs() < 1.0e-20 { [-a1, -a2, 0.0, 0.0, 0.0] } else { [-a1, -a2, b0, b1 / b0, b2 / b0] }
    }
}

/// One frame through ARIA's biquad: `z` holds the two last inner values.
#[inline]
fn biquad(c: &[f32; 5], z: &mut [f32; 2], x: f32) -> f32 {
    let [fa, fb, gain, za, zb] = *c;
    let w = fa * z[0] + fb * z[1] + gain * x;
    let y = w + za * z[0] + zb * z[1];
    (z[0], z[1]) = (if w.is_finite() { w } else { 0.0 }, z[0]);
    y
}

/// The RBJ cookbook biquad ARIA designs for `kind` at `f` (cutoff / sample rate), with the
/// file's `resonance` and `gain`.
fn design(kind: FilterType, f: f32, resonance: f32, gain: f32) -> Coefs {
    let w = TAU * f;
    let (sin, cos) = w.sin_cos();
    // Bandwidth in octaves → alpha.
    let band = |bw: f32| sin * (LN_2 / 2.0 * bw * w / sin).sinh();
    // Resonance in dB → alpha; ARIA never goes under 0.5 dB.
    let q = 10f32.powf(resonance.max(0.5) / 20.0);
    let reso = band(1.0 / (0.707 * q));
    let a = 10f32.powf(gain / 40.0);
    let (b, den) = match kind {
        FilterType::Lpf(_) => ([(1.0 - cos) / 2.0, 1.0 - cos, (1.0 - cos) / 2.0], [1.0 + reso, -2.0 * cos, 1.0 - reso]),
        FilterType::Hpf(_) => {
            ([(1.0 + cos) / 2.0, -(1.0 + cos), (1.0 + cos) / 2.0], [1.0 + reso, -2.0 * cos, 1.0 - reso])
        }
        FilterType::Bpf => ([reso, 0.0, -reso], [1.0 + reso, -2.0 * cos, 1.0 - reso]),
        FilterType::Brf => ([1.0, -2.0 * cos, 1.0], [1.0 + reso, -2.0 * cos, 1.0 - reso]),
        FilterType::Apf => {
            let al = band(resonance);
            ([1.0 - al, -2.0 * cos, 1.0 + al], [1.0 + al, -2.0 * cos, 1.0 - al])
        }
        FilterType::Peq => {
            let al = band(resonance);
            ([1.0 + al * a, -2.0 * cos, 1.0 - al * a], [1.0 + al / a, -2.0 * cos, 1.0 - al / a])
        }
        FilterType::Lsh | FilterType::Hsh => {
            // Shelf slope S = resonance.
            let slope = if resonance >= 0.001 { 1.0 / resonance - 1.0 } else { 998.999_94 };
            let al = sin / 2.0 * ((a + 1.0 / a) * slope + 2.0).max(0.0).sqrt();
            let k = 2.0 * a.sqrt() * al;
            if kind == FilterType::Lsh {
                (
                    [
                        a * ((a + 1.0) - (a - 1.0) * cos + k),
                        2.0 * a * ((a - 1.0) - (a + 1.0) * cos),
                        a * ((a + 1.0) - (a - 1.0) * cos - k),
                    ],
                    [
                        (a + 1.0) + (a - 1.0) * cos + k,
                        -2.0 * ((a - 1.0) + (a + 1.0) * cos),
                        (a + 1.0) + (a - 1.0) * cos - k,
                    ],
                )
            } else {
                (
                    [
                        a * ((a + 1.0) + (a - 1.0) * cos + k),
                        -2.0 * a * ((a - 1.0) + (a + 1.0) * cos),
                        a * ((a + 1.0) + (a - 1.0) * cos - k),
                    ],
                    [
                        (a + 1.0) - (a - 1.0) * cos + k,
                        2.0 * ((a - 1.0) - (a + 1.0) * cos),
                        (a + 1.0) - (a - 1.0) * cos - k,
                    ],
                )
            }
        }
        FilterType::Lpf1 | FilterType::Hpf1 => return Coefs::THROUGH,
    };
    let [b0, b1, b2] = b;
    let [a0, a1, a2] = den;
    let c = [b0 / a0, b1 / a0, b2 / a0, a1 / a0, a2 / a0];
    if c.iter().all(|x| x.is_finite()) { Coefs(c) } else { Coefs::THROUGH }
}

/// A filter's moving settings: cutoff offset (cents), resonance, gain.
type Settings = [f32; 3];

/// One of a voice's filters: up to three equal biquad stages, or a one-pole, on two channels.
#[derive(Clone, Copy, Debug)]
pub(crate) struct FilterState {
    kind: FilterType,
    stages: usize,
    /// The file's cutoff, Hz.
    base: f32,
    sr: f32,
    /// Settings in use, where they head, their step every four frames and the steps left.
    cur: Settings,
    to: Settings,
    inc: Settings,
    left: u32,
    /// The biquad as ARIA runs it.
    coefs: [f32; 5],
    /// One-pole coefficient, and each channel's state.
    pole: f32,
    lp: [f32; 2],
    /// Per stage and channel: the two last inner values of the direct form II.
    z: [[[f32; 2]; 2]; 3],
    fresh: bool,
}

impl FilterState {
    /// Seconds a biquad takes to follow its cutoff: fitted to Sforzando's response to a
    /// controller step (the cutoff moves in a straight line in cents; 15 to 16 ms).
    const GLIDE: f32 = 0.0155;

    pub(crate) fn new(f: &Filter, sr: f32) -> FilterState {
        let stages = match f.kind {
            FilterType::Lpf(n) | FilterType::Hpf(n) => usize::from(n.clamp(1, 3)),
            FilterType::Lpf1 | FilterType::Hpf1 => 0,
            _ => 1,
        };
        FilterState {
            kind: f.kind,
            stages,
            base: f.cutoff.unwrap_or(0.0),
            sr,
            cur: [0.0; 3],
            to: [0.0; 3],
            inc: [0.0; 3],
            left: 0,
            coefs: Coefs::THROUGH.aria(),
            pole: 0.0,
            lp: [0.0; 2],
            z: [[[0.0; 2]; 2]; 3],
            fresh: true,
        }
    }

    /// Cutoff / sample rate for a cutoff offset, within ARIA's limits (20 Hz to 0.39·sr).
    fn frequency(&self, cents: f32) -> f32 {
        let hz = self.base * (cents / 1200.0).exp2();
        if hz.is_finite() { (hz.max(20.0) / self.sr).min(0.39) } else { 0.39 }
    }

    fn set(&mut self) {
        let [cents, resonance, gain] = self.cur;
        self.coefs = design(self.kind, self.frequency(cents), resonance, gain).aria();
    }

    /// Aims the filter at a cutoff offset (cents), a resonance and a gain. A biquad glides
    /// there; the one-pole jumps.
    pub(crate) fn aim(&mut self, cents: f32, resonance: f32, gain: f32) {
        let to = [cents, resonance, gain];
        let p = 1.0 - 2.0 * self.frequency(cents);
        self.pole = p * p;
        if self.fresh {
            (self.cur, self.to, self.left, self.fresh) = (to, to, 0, false);
            self.set();
        } else if to != self.to {
            self.to = to;
            let steps = (((self.sr * Self::GLIDE) as u32) >> 2).max(1);
            for ((inc, cur), t) in self.inc.iter_mut().zip(self.cur).zip(to) {
                *inc = (t - cur) / steps as f32;
            }
            self.left = steps;
        }
    }

    /// Filters `l` and `r` in place.
    pub(crate) fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        if matches!(self.kind, FilterType::Lpf1 | FilterType::Hpf1) {
            let p = self.pole;
            let high = self.kind == FilterType::Hpf1;
            for (a, b) in l.iter_mut().zip(r.iter_mut()) {
                for (x, state) in [a, b].into_iter().zip(self.lp.iter_mut()) {
                    *state = *state * p + *x * (1.0 - p);
                    *x = if high { *x - *state } else { *state };
                }
            }
            return;
        }
        for (a, b) in l.chunks_mut(4).zip(r.chunks_mut(4)) {
            if self.left > 0 {
                self.left -= 1;
                if self.left == 0 {
                    self.cur = self.to;
                } else {
                    self.cur.iter_mut().zip(self.inc).for_each(|(c, i)| *c += i);
                }
                self.set();
            }
            let c = self.coefs;
            for stage in self.z.iter_mut().take(self.stages) {
                let [zl, zr] = stage;
                a.iter_mut().for_each(|x| *x = biquad(&c, zl, *x));
                b.iter_mut().for_each(|x| *x = biquad(&c, zr, *x));
            }
        }
    }
}

/// An equalizer band: a peaking biquad set once when the note starts.
#[derive(Clone, Copy, Debug)]
pub(crate) struct EqState {
    c: Coefs,
    z: [[f32; 2]; 2],
    pub on: bool,
}

impl EqState {
    pub(crate) const OFF: EqState = EqState { c: Coefs::THROUGH, z: [[0.0; 2]; 2], on: false };

    pub(crate) fn new(freq: f32, bw: f32, gain: f32, sr: f32) -> EqState {
        if gain.abs() < 1.0e-4 || freq.is_nan() || freq <= 0.0 {
            return EqState::OFF;
        }
        EqState { c: design(FilterType::Peq, (freq / sr).min(0.39), bw, gain), z: [[0.0; 2]; 2], on: true }
    }

    pub(crate) fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        let c = self.c.aria();
        let [zl, zr] = &mut self.z;
        l.iter_mut().for_each(|x| *x = biquad(&c, zl, *x));
        r.iter_mut().for_each(|x| *x = biquad(&c, zr, *x));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sampler::sfz::region::Eg;

    #[test]
    fn envelope_matches_sforzando() {
        // Measured from Sforzando 1.982 at 48 kHz (tests/t020_ampeg in the notes).
        let eg = Eg { attack: 0.1, decay: 0.2, sustain: 25.0, release: 0.2, ..Eg::AMP };
        let mut e = Envelope::start(&eg, 0.0, 48_000.0);
        let attack: Vec<f32> = (0..4801).map(|_| e.next()).collect();
        assert!((attack[1] - 1.0 / 4800.0).abs() < 1e-7 && (attack[2400] - 0.5).abs() < 1e-6);
        assert_eq!(attack[4800], 1.0);
        // Decay: frame 1 after the peak is 0.998921; 1200 frames in, 0.383352; sustain by 7200.
        let decay: Vec<f32> = (0..7300).map(|_| e.next()).collect();
        assert!((decay[0] - 0.998_921).abs() < 2e-6, "{}", decay[0]);
        assert!((decay[1199] - 0.383_352).abs() < 2e-5, "{}", decay[1199]);
        assert!((decay[7250] - 0.25).abs() < 1e-5);
        e.release();
        let release: Vec<f32> = (0..9700).map(|_| e.next()).collect();
        // Release from 0.25 over 0.2 s: 0.25 × 0.998921 after one frame, silent at 9600.
        assert!((release[1] / release[0] - 0.998_921).abs() < 3e-6);
        assert!(release[9590] < 1e-5 && release[9601] == 0.0 && e.done());
        // The default release is 30 ms: 0.992830 per frame.
        let mut e = Envelope::start(&Eg::AMP, 0.0, 48_000.0);
        assert_eq!(e.next(), 1.0);
        e.release();
        e.next();
        assert!((e.next() - 0.992_830).abs() < 2e-6);
    }

    #[test]
    fn filters_match_sforzando() {
        // Coefficients fitted to Sforzando's impulse responses at 48 kHz, cutoff 1000 Hz.
        let near = |c: Coefs, want: [f32; 5]| c.0.iter().zip(want).all(|(a, b)| (a - b).abs() < 2e-5);
        assert!(near(
            design(FilterType::Lpf(1), 1000.0 / 48_000.0, 0.0, 0.0),
            [0.004_024_89, 0.008_049_78, 0.004_024_89, -1.865_764_1, 0.881_863_66]
        ));
        assert!(near(
            design(FilterType::Lpf(1), 1000.0 / 48_000.0, 12.0, 0.0),
            [0.004_209_53, 0.008_419_07, 0.004_209_54, -1.951_357_4, 0.968_195_7]
        ));
        assert!(near(
            design(FilterType::Hpf(1), 1000.0 / 48_000.0, 0.0, 0.0),
            [0.936_907, -1.873_811_2, 0.936_904, -1.865_761_2, 0.881_861_14]
        ));
        assert!(near(
            design(FilterType::Bpf, 1000.0 / 48_000.0, 12.0, 0.0),
            [0.015_902_16, 0.0, -0.015_902_15, -1.951_357_4, 0.968_195_6]
        ));
        assert!(near(
            design(FilterType::Peq, 1000.0 / 48_000.0, 6.0, 6.0),
            [1.266_712_3, -1.451_510_8, 0.197_323_92, -1.451_510_8, 0.464_036_08]
        ));
        // One pole: (1 − 2·fc/sr)².
        let mut f =
            FilterState::new(&Filter { kind: FilterType::Lpf1, cutoff: Some(1000.0), ..Filter::default() }, 48_000.0);
        f.aim(0.0, 0.0, 0.0);
        assert!((f.pole - 0.918_402_8).abs() < 1e-6);
    }
}
