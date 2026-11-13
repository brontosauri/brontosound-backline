//! ARIA's envelopes, filters and LFOs, as read from Sforzando 1.982 (`libAria.so`: the envelope
//! at 0x442b50 / 0x449a30 / 0x449d00 / 0x44a130, the SFZ 2 LFO at 0x444c50 / 0x445020, the filter
//! design at 0x4442f0 / 0x450ac0) and checked against its output.

use super::region::{Eg, EgN, Filter, FilterType, Lfo, LfoN, MAX_POINTS, Source};
use crate::common::Rng;
use std::f32::consts::{LN_2, TAU};
use std::sync::OnceLock;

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

/// A segment envelope: segments up to `sustain`, held there until released, then the rest.
/// The amplitude, filter and pitch envelopes are delay, attack, hold, decay (sustain) and
/// release; a flex envelope is its points.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Envelope {
    segs: [Seg; MAX_POINTS],
    count: usize,
    sustain: usize,
    /// The segment playing.
    at: usize,
    state: State,
    pub level: f64,
    shape: Shape,
    left: u32,
    /// The segment's time (seconds), length and move, as [`Envelope::retime`] needs them.
    time: f32,
    total: f64,
    delta: f32,
    /// Cut short (`off_by`, stolen): no stage follows its controllers any more.
    cut: bool,
    x: f64,
    r: f64,
    offset: f64,
    slope: f64,
    sr: f32,
}

impl Envelope {
    pub(crate) const OFF: Envelope = Envelope {
        segs: [Seg { level: 0.0, time: 0.0, shape: 0.0, hold: false, proportional: false }; MAX_POINTS],
        count: 0,
        sustain: 0,
        at: 0,
        state: State::Done,
        level: 0.0,
        shape: Shape::Hold,
        left: 0,
        time: 0.0,
        total: 0.0,
        delta: 0.0,
        cut: false,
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
        let mut e =
            Envelope { count: 5, sustain: 3, state: State::Running, level: f64::from(start), sr, ..Envelope::OFF };
        e.segs[..5].copy_from_slice(&[
            seg(start, eg.delay, 0.0, true, false),
            seg(1.0, eg.attack, eg.attack_shape, false, false),
            seg(1.0, eg.hold, 0.0, true, false),
            seg((eg.sustain * 0.01).clamp(0.0, 1.0), eg.decay, eg.decay_shape, false, true),
            seg(0.0, eg.release, eg.release_shape, false, false),
        ]);
        e.enter(0);
        e
    }

    /// Starts a flex envelope from its `(level, time)` points (levels and times already carry
    /// their controllers): it begins at the first level, holds it for the first time, then
    /// moves from point to point. Sustained at its last point, it releases to 0 in `off`
    /// (time, shape).
    pub(crate) fn flex(eg: &EgN, points: &[(f32, f32)], off: (f32, f32), sr: f32) -> Envelope {
        let mut count = points.len().min(MAX_POINTS - 1);
        let sustain = usize::from(eg.sustain);
        let start = points.first().map_or(0.0, |p| p.0.clamp(-1.0, 1.0));
        let mut e = Envelope { count, sustain, state: State::Running, level: f64::from(start), sr, ..Envelope::OFF };
        for (i, (s, (level, time))) in e.segs.iter_mut().zip(points).enumerate() {
            let shape = eg.points.get(i).map_or(0.0, |p| p.shape);
            let time = if time.is_finite() { time.clamp(0.0, 1000.0) } else { 0.0 };
            *s = Seg { level: *level, time, shape, hold: false, proportional: false };
        }
        if sustain + 1 == count
            && let Some(s) = e.segs.get_mut(count)
        {
            *s = Seg { level: 0.0, time: off.0.clamp(0.0, 1000.0), shape: off.1, hold: false, proportional: false };
            count += 1;
        }
        e.count = count;
        e.enter(0);
        e
    }

    /// Sets up segment `at` from the current level, skipping the ones without length.
    fn enter(&mut self, mut at: usize) {
        loop {
            let Some(seg) = self.segs.get(at).copied().filter(|_| at < self.count) else {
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
                if at == self.sustain {
                    self.state = State::Sustain;
                    return;
                }
                at += 1;
                continue;
            }
            let d = target - cur;
            self.left = len;
            self.time = seg.time;
            self.total = f64::from(len);
            self.delta = d as f32;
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

    /// The key is up: on from the segment after the sustain, wherever the envelope is.
    pub(crate) fn release(&mut self) {
        if self.state != State::Done && self.at <= self.sustain {
            self.state = State::Running;
            self.enter(self.sustain + 1);
        }
    }

    /// Releases over `time` seconds: from now, also when it is releasing already.
    pub(crate) fn release_in(&mut self, time: f32) {
        if self.state == State::Done {
            return;
        }
        if let Some(s) = self.segs.get_mut(self.sustain + 1) {
            s.time = if time.is_finite() { time.clamp(0.0, 1000.0) } else { 0.0 };
        }
        self.state = State::Running;
        self.enter(self.sustain + 1);
    }

    /// Releases to silence in `time` seconds with `shape` instead (voices cut by `off_by` or
    /// stolen).
    pub(crate) fn cut(&mut self, time: f32, shape: f32) {
        if self.state == State::Done {
            return;
        }
        let at = (self.sustain + 1).min(MAX_POINTS - 1);
        if let Some(s) = self.segs.get_mut(at) {
            *s = Seg { level: 0.0, time: time.clamp(0.0, 1000.0), shape, hold: false, proportional: false };
        }
        self.count = at + 1;
        self.cut = true;
        self.state = State::Running;
        self.enter(at);
    }

    #[cfg(test)]
    pub(crate) fn done(&self) -> bool {
        self.state == State::Done
    }

    pub(crate) fn releasing(&self) -> bool {
        self.at > self.sustain || self.state == State::Done
    }

    /// The segment playing, unless it is held, over or cut short.
    pub(crate) fn running(&self) -> Option<usize> {
        (self.state == State::Running && !self.cut).then_some(self.at)
    }

    /// The time the segment playing was given.
    pub(crate) fn time(&self) -> f32 {
        self.time
    }

    /// Gives the segment playing a new time (seconds, for its whole length) as ARIA's dynamic
    /// envelopes do: the part already played stays played, the rest is stretched to fit.
    pub(crate) fn retime(&mut self, time: f32) {
        if self.state != State::Running {
            return;
        }
        let proportional = self.segs.get(self.at).is_some_and(|s| s.proportional);
        let mut t = f64::from(time);
        if t > 0.0 {
            if proportional {
                t *= -f64::from(self.delta);
            }
            let total = self.total;
            let elapsed = total - f64::from(self.left);
            let (e, y) = if elapsed >= 0.0 { (elapsed, total - elapsed) } else { (0.0, total) };
            let frames = t * f64::from(self.sr);
            let frames = frames - e * frames / total;
            if y > 0.0 && frames > 0.0 {
                let len = ((frames + 0.5).floor() as u32).saturating_add(2) & !3;
                if len > 0 {
                    self.time = time;
                    self.left = len;
                    self.total = f64::from(len) + e * f64::from(len) / y;
                    match self.shape {
                        Shape::Exp => {
                            self.r = (f64::from(self.segs.get(self.at).map_or(0.0, |s| s.shape)) / self.total).exp()
                        }
                        Shape::Line => self.slope = f64::from(self.delta) / self.total,
                        Shape::Hold => {}
                    }
                    return;
                }
            }
        }
        // No time left: straight to the segment's end.
        self.level = match self.shape {
            Shape::Hold => self.level,
            Shape::Line => self.level + f64::from(self.left) * self.slope,
            Shape::Exp => self.x * self.r.powf(f64::from(self.left)) + self.offset,
        };
        self.left = 0;
        self.end_segment();
    }

    /// What follows a segment that has run its length.
    fn end_segment(&mut self) {
        if self.at == self.sustain {
            self.state = State::Sustain;
        } else if self.at + 1 >= self.count {
            self.state = State::Done;
        } else {
            self.enter(self.at + 1);
        }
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
                // ARIA keeps the level an exponential has reached as a float.
                self.level = f64::from(y as f32);
                y
            }
        };
        self.left -= 1;
        if self.left == 0 {
            self.end_segment();
        }
        out as f32
    }

    /// Moves on `frames` and returns the level it has reached (envelopes that modulate once
    /// per engine segment). Over, it keeps its last level.
    pub(crate) fn advance(&mut self, frames: usize) -> f32 {
        for _ in 0..frames {
            if self.state != State::Running {
                break;
            }
            self.next();
        }
        self.level as f32
    }

    /// ARIA ends a voice whose envelope, in its release, is under −90 dB after a segment.
    pub(crate) fn faded(&self) -> bool {
        self.state == State::Done || (self.at > self.sustain && self.level.abs() < 3.2e-5)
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

/// ARIA's band-limited oscillators (`*saw`, `*square`, `*triangle`): 4096-point tables by
/// harmonic count, level L holding harmonics 1..=L+1 (301 at most), each level the one before
/// plus a harmonic, kept in float. Built once, at load.
pub(crate) struct Wavetable {
    levels: Vec<f32>,
    gain: f64,
    /// Where a note starts in the table.
    pub phase: f64,
}

const POINTS: usize = 4096;
const HARMONICS: usize = 301;

impl Wavetable {
    /// The table of `source`, or `None` if it is not one of these oscillators.
    pub(crate) fn of(source: Source) -> Option<&'static Wavetable> {
        static TABLES: [OnceLock<Wavetable>; 3] = [OnceLock::new(), OnceLock::new(), OnceLock::new()];
        let k = match source {
            Source::Saw => 0,
            Source::Square => 1,
            Source::Triangle => 2,
            _ => return None,
        };
        TABLES.get(k).map(|t| t.get_or_init(|| Wavetable::build(k)))
    }

    fn build(kind: usize) -> Wavetable {
        let mut levels = vec![0.0f32; HARMONICS * POINTS];
        let mut prev = vec![0.0f32; POINTS];
        for (h, level) in (1..=HARMONICS).zip(levels.as_chunks_mut::<POINTS>().0) {
            let k = h as f64;
            for (i, (y, p)) in level.iter_mut().zip(prev.iter_mut()).enumerate() {
                let at = std::f64::consts::TAU * k * i as f64 / POINTS as f64;
                let term = match kind {
                    0 => 0.5 / k * at.sin(),
                    1 if h % 2 == 1 => at.sin() / k,
                    2 if h % 2 == 1 => at.cos() / (k * k),
                    _ => 0.0,
                };
                *p = (f64::from(*p) + term) as f32;
                *y = *p;
            }
        }
        let (gain, phase) = [(1.0 / 0.9341, 0.0), (1.0 / 0.943_48, 0.0), (1.0 / 1.231_43, 3072.0)][kind % 3];
        Wavetable { levels, gain, phase }
    }

    /// Renders `out` at `step` cycles a frame from `phase` (table points), returning the phase
    /// after it; `None` past half the sample rate (ARIA then plays nothing). Two levels are
    /// mixed by the harmonic count; points are read as ARIA reads them, t[i] + (t[i] − t[i+1])·f.
    pub(crate) fn render(&self, step: f64, mut phase: f64, out: &mut [f32]) -> Option<f64> {
        let harmonics = 0.5 / step;
        if harmonics < 1.0 {
            return None;
        }
        let h = harmonics - 1.0;
        let (n, frac) = (h as i32, h - f64::from(h as i32));
        let level = |l: i32| {
            let at = (l.clamp(0, HARMONICS as i32 - 1) as usize) * POINTS;
            self.levels.get(at..at + POINTS).unwrap_or_default()
        };
        let (lo, hi) = (level(n), level(n + 1));
        let inc = step * POINTS as f64;
        let read = |t: &[f32], i: usize, j: usize, f: f64| {
            let (a, b) = (t.get(i).copied().unwrap_or(0.0), t.get(j).copied().unwrap_or(0.0));
            f64::from(a - b) * f + f64::from(a)
        };
        for y in out.iter_mut() {
            let whole = phase as i32;
            let i = (whole & 0xfff) as usize;
            let j = if i + 1 == POINTS { 0 } else { i + 1 };
            let f = phase - f64::from(whole);
            *y = if n < 399 {
                ((read(hi, i, j, f) * frac + read(lo, i, j, f) * (1.0 - frac)) * self.gain) as f32
            } else {
                (read(lo, i, j, f) * self.gain) as f32
            };
            phase += inc;
        }
        Some(phase - f64::from(phase as i32) + f64::from(phase as i32 & 0xfff))
    }
}

/// `*sine`: the LFO's sine table, read between its points from a phase in 1024ths.
pub(crate) fn sine(inc: f64, mut phase: f64, out: &mut [f32]) -> f64 {
    for y in out.iter_mut() {
        let whole = phase as i32;
        *y = wave(1, (whole & 1023) as u32, phase - f64::from(whole), 0.0);
        phase += inc;
    }
    phase - f64::from(phase as i32) + f64::from(phase as i32 & 1023)
}

/// Waves the SFZ 2 LFO reads at 1024 points a period: ARIA's numbering.
fn wave(w: i32, i: u32, frac: f64, held: f32) -> f32 {
    let x = i as f32;
    // Smooth waves read between their points; pulses and sample-and-hold do not.
    let between = |v: f32, slope: f32| (f64::from(slope) * frac + f64::from(v)) as f32;
    match w {
        0 => {
            let v = match i {
                0..=256 => x / 256.0,
                257..=768 => 2.0 - x / 256.0,
                _ => x / 256.0 - 4.0,
            };
            between(v, if (256..768).contains(&i) { -1.0 / 256.0 } else { 1.0 / 256.0 })
        }
        1 => {
            let at = |k: u32| (std::f64::consts::TAU * f64::from(k & 1023) / 1024.0).sin() as f32;
            let v = at(i);
            between(v, at(i + 1) - v)
        }
        2..=5 => f32::from(i < [768, 512, 256, 128][(w - 2) as usize & 3]),
        6 => between(-1.0 + x / 512.0, if i == 1023 { -1.998_046_9 } else { 1.0 / 512.0 }),
        7 => between(1.0 - x / 512.0, if i == 1023 { 1.998_046_9 } else { -1.0 / 512.0 }),
        12 => held,
        // Chipsounds' and user waves, and the deprecated −1.
        _ => 0.0,
    }
}

/// An SFZ 2 LFO (`lfoN_*`) as it runs: up to eight waves, each with its phase (0..1024).
#[derive(Clone, Copy, Debug)]
pub(crate) struct LfoNState {
    phase: [f32; 8],
    /// The main wave, its controllers applied at the note-on.
    wave: i32,
    /// Frames still to wait; the fade-in's level and its step per frame.
    delay: u32,
    fade: f32,
    fade_step: f32,
    /// Sample-and-hold: the point last read and its value.
    point: [u32; 8],
    held: [f32; 8],
}

impl LfoNState {
    pub(crate) const OFF: LfoNState = LfoNState {
        phase: [0.0; 8],
        wave: 0,
        delay: 0,
        fade: 1.0,
        fade_step: 0.0,
        point: [u32::MAX; 8],
        held: [0.0; 8],
    };

    /// Starts an LFO at the note-on: `wave`, `delay`, `fade` and `phase` carry their controllers.
    pub(crate) fn start(l: &LfoN, wave: f32, delay: f32, fade: f32, phase: f32, sr: f32, rng: &mut Rng) -> LfoNState {
        let mut s = LfoNState { wave: (f64::from(wave) + 0.5).floor() as i32, ..LfoNState::OFF };
        for (i, p) in s.phase.iter_mut().enumerate().take(usize::from(l.count)) {
            let w = if i == 0 { s.wave } else { l.waves.get(i).map_or(0, |w| w.wave) };
            // Sample-and-hold starts anywhere.
            let unit = if w == 12 { rng.next() as f32 / u32::MAX as f32 } else { phase };
            *p = (f64::from(unit) * 1024.0) as f32;
        }
        if fade > 0.0 {
            s.fade_step = (1.0 / (f64::from(fade) * f64::from(sr))) as f32;
            s.fade = 0.0;
        }
        if delay > 0.0 {
            s.delay = ((f64::from(delay) * f64::from(sr) + 0.5).floor() as u32) & !3;
        }
        s
    }

    /// Moves on `frames` at `freq` Hz and returns the LFO's value there (ARIA aims each segment
    /// at its modulators' values at its end).
    pub(crate) fn step(&mut self, l: &LfoN, freq: f32, frames: usize, sr: f32, rng: &mut Rng) -> f32 {
        let mut n = frames as u32;
        if self.delay > 0 {
            if n <= self.delay {
                self.delay -= n;
                return 0.0;
            }
            n -= self.delay;
            self.delay = 0;
        }
        let rate = 1024.0 / f64::from(sr);
        let mut sum = 0.0f64;
        for (i, w) in l.waves.iter().enumerate().take(usize::from(l.count)) {
            let kind = if i == 0 { self.wave } else { w.wave };
            // Sample-and-hold takes a new value twice a period.
            let hz = if kind == 12 { f64::from(freq) * 0.001_953_125 } else { f64::from(freq) };
            let Some(phase) = self.phase.get_mut(i) else { break };
            let at = (hz * rate * f64::from(w.ratio)).abs() * f64::from(n) + f64::from(*phase);
            let whole = at as u32;
            let (point, frac) = (whole & 1023, at - f64::from(whole));
            if kind == 12
                && let (Some(p), Some(h)) = (self.point.get_mut(i), self.held.get_mut(i))
                && *p != point
            {
                (*p, *h) = (point, rng.noise());
            }
            let v = wave(kind, point, frac, self.held.get(i).copied().unwrap_or(0.0));
            *phase = (f64::from(point) + frac) as f32;
            sum += f64::from(v * w.scale + w.offset);
        }
        if self.fade != 1.0 {
            let f = n as f32 * self.fade_step + self.fade;
            if f <= 1.0 {
                self.fade = f;
                sum *= f64::from(f);
            } else {
                self.fade = 1.0;
            }
        }
        sum as f32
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

    /// The five terms ARIA's filters keep and glide, all near 1 or b0: from −a2, −a1, b0,
    /// b2/b0, b1/b0 (`0x4529d0`).
    fn terms(self) -> [f32; 5] {
        let [fa, fb, gain, za, zb] = self.aria();
        [fb + ONE, (ONE - fa) - fb, gain, ONE - zb, za + ONE + zb]
    }
}

/// ARIA's offsets of the glided filter terms.
const ONE: f32 = 1.000_002;
const TWO: f32 = 2.000_004;

/// The direct form II a filter runs from its terms' bits: −a2, −a1, b0, b2/b0, b1/b0.
fn untermed(bits: &[i32; 5]) -> [f32; 5] {
    let k = bits.map(|b| f32::from_bits(b as u32));
    [k[0] - ONE, (TWO - k[1]) - k[0], k[2], ONE - k[3], (k[3] + k[4]) - TWO]
}

/// One frame through ARIA's filter biquad (`0x451810`): `z` holds the last and the one before.
#[inline]
fn filter_frame(c: &[f32; 5], z: &mut [f32; 2], x: f32) -> f32 {
    let [old_a, new_a, gain, old_b, new_b] = *c;
    let w = old_a * z[1] + new_a * z[0] + x * gain;
    let y = z[1] * old_b + new_b * z[0] + w;
    (z[0], z[1]) = (if w.is_finite() { w } else { 0.0 }, z[0]);
    y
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
        FilterType::Skirt => {
            let al = band(resonance);
            ([sin / 2.0, 0.0, -sin / 2.0], [1.0 + al, -2.0 * cos, 1.0 - al])
        }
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
    /// Settings last aimed at.
    to: Settings,
    /// The biquad's terms ([`Coefs::terms`]) as float bits. A new design glides there in whole
    /// steps of the bits, one every four frames, over 15 ms (`0x452a30`): about a straight
    /// line in cents.
    bits: [i32; 5],
    inc: [i32; 5],
    left: u32,
    /// One-pole coefficient, and each channel's state.
    pole: f32,
    lp: [f32; 2],
    /// Per stage and channel: the two last inner values of the direct form II.
    z: [[[f32; 2]; 2]; 3],
    fresh: bool,
}

impl FilterState {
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
            to: [0.0; 3],
            bits: Coefs::THROUGH.terms().map(|t| t.to_bits() as i32),
            inc: [0; 5],
            left: 0,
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

    /// Aims the filter at a cutoff offset (cents), a resonance and a gain. A biquad glides
    /// there; the one-pole jumps.
    pub(crate) fn aim(&mut self, cents: f32, resonance: f32, gain: f32) {
        let to = [cents, resonance, gain];
        let p = 1.0 - 2.0 * self.frequency(cents);
        self.pole = p * p;
        if !self.fresh && to == self.to {
            return;
        }
        self.to = to;
        let aim = design(self.kind, self.frequency(cents), resonance, gain).terms().map(|t| t.to_bits() as i32);
        if std::mem::take(&mut self.fresh) {
            (self.bits, self.inc, self.left) = (aim, [0; 5], 0);
            return;
        }
        // The steps land exactly on the new terms: the start moves by the division's remainder.
        let steps = (((f64::from(self.sr) * 0.015) as u32 & !3) >> 2).max(1);
        for ((b, inc), a) in self.bits.iter_mut().zip(self.inc.iter_mut()).zip(aim) {
            *inc = a.wrapping_sub(*b) / steps as i32;
            *b = a.wrapping_sub(inc.wrapping_mul(steps as i32));
        }
        self.left = steps;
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
                self.bits.iter_mut().zip(self.inc).for_each(|(b, i)| *b = b.wrapping_add(i));
            }
            let c = untermed(&self.bits);
            for stage in self.z.iter_mut().take(self.stages) {
                let [zl, zr] = stage;
                a.iter_mut().for_each(|x| *x = filter_frame(&c, zl, *x));
                b.iter_mut().for_each(|x| *x = filter_frame(&c, zr, *x));
            }
        }
    }
}

/// ARIA's bit reducer and decimator (`SFZLayerBRD`, 0x442960): every frame it keeps is cut to
/// 16 − 15·bitred bits (truncating), and kept for decim·sr/240 frames more.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Crush {
    /// Decimation it holds for, and the frames it has held.
    decim: f32,
    hold: f32,
    count: i32,
    held: [f32; 2],
}

impl Crush {
    pub(crate) const START: Crush = Crush { decim: 0.0, hold: 0.0, count: 0, held: [0.0; 2] };

    /// As a new note starts it: only the frame held stays.
    pub(crate) fn restart(&self) -> Crush {
        Crush { held: self.held, ..Crush::START }
    }

    pub(crate) fn process(&mut self, bitred: f32, decim: f32, sr: f32, l: &mut [f32], r: &mut [f32]) {
        if decim != self.decim {
            self.decim = decim;
            self.count = 0;
            self.hold = (f64::from(decim) * (1.0 / 240.0) * f64::from(sr)) as f32;
        }
        let bits = ((f64::from(bitred) * 15.0) as i32 as u8 & 0x1f) as u32;
        let cut = |x: f32| (((x * 32767.0) as i32 >> bits) << bits) as f32 * 3.051_851e-5;
        for (a, b) in l.iter_mut().zip(r.iter_mut()) {
            if self.count < self.hold as i32 {
                self.count += 1;
            } else {
                self.count = 0;
                self.held = [cut(*a), cut(*b)];
            }
            (*a, *b) = (self.held[0], self.held[1]);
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
