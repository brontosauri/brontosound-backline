//! Decent Sampler's oscillators. `pluck1` follows the plug-in's code: a plucked string made of a
//! 4096-frame delay line read with cubic Lagrange interpolation, a one-zero damping filter in the
//! loop, and a 128-frame excitation blending a triangle with fading noise. The basic waveforms
//! are as measured: unit sine, square and triangle, a saw from π/2 down to -π/2.

use std::f32::consts::{FRAC_PI_2, PI, TAU};

const LINE: usize = 4096;
const MASK: usize = LINE - 1;
const BURST: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Wave {
    Sine,
    Saw,
    Square,
    Triangle,
    Noise,
    Pluck,
}

impl Wave {
    pub(crate) fn parse(s: &str) -> Option<Wave> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "sine" => Wave::Sine,
            "saw" => Wave::Saw,
            "square" => Wave::Square,
            "triangle" => Wave::Triangle,
            "white_noise" | "noise" => Wave::Noise,
            "pluck1" => Wave::Pluck,
            _ => return None,
        })
    }

    /// One cycle's value at `phase` (0..1); noise draws from `rng`.
    #[inline]
    pub(crate) fn at(self, phase: f32, rng: &mut u32) -> f32 {
        match self {
            Wave::Sine => (TAU * phase).sin(),
            Wave::Saw => FRAC_PI_2 - PI * phase,
            Wave::Square => {
                if phase < 0.5 {
                    1.0
                } else {
                    -1.0
                }
            }
            Wave::Triangle => {
                if phase < 0.5 {
                    4.0 * phase - 1.0
                } else {
                    3.0 - 4.0 * phase
                }
            }
            Wave::Noise => {
                *rng ^= *rng << 13;
                *rng ^= *rng >> 17;
                *rng ^= *rng << 5;
                *rng as f32 / u32::MAX as f32 * 2.0 - 1.0
            }
            Wave::Pluck => 0.0,
        }
    }
}

/// The plucked string of one voice.
pub(crate) struct Pluck {
    line: Box<[f32]>,
    w: usize,
    /// Delay in frames, gliding to `target`.
    delay: f32,
    target: f32,
    /// The previous interpolated frame (the damping filter's memory).
    last: f32,
    /// Damping filter weight and loop gain.
    a: f32,
    g: f32,
    burst: [f32; BURST],
    at: usize,
    pub on: bool,
    /// Follows the output, to stop when it has died away.
    level: f32,
}

impl Pluck {
    pub(crate) fn new() -> Pluck {
        Pluck {
            line: vec![0.0; LINE].into_boxed_slice(),
            w: 0,
            delay: 100.0,
            target: 100.0,
            last: 0.0,
            a: 0.525,
            g: 0.999,
            burst: [0.0; BURST],
            at: BURST,
            on: false,
            level: 0.0,
        }
    }

    /// Delay for `freq` Hz (glides there, as a pitch bend does in the plug-in).
    pub(crate) fn tune(&mut self, freq: f32, sr: f32) {
        if freq > 0.0 && freq < sr * 0.5 {
            self.target = (sr / freq).clamp(2.0, (LINE - 1) as f32);
        }
    }

    /// Starts a note: `amp` 0..1 (the velocity), `pluck` blends triangle (0) and noise (1),
    /// `damping` 0..1 rings longer and darker.
    pub(crate) fn pluck(&mut self, amp: f32, freq: f32, sr: f32, pluck: f32, damping: f32, rng: &mut u32) {
        self.line.fill(0.0);
        self.w = 0;
        self.last = 0.0;
        self.tune(freq, sr);
        self.delay = self.target;
        // The plug-in derives the loop gain at its default 220 Hz, whatever the note.
        self.a = (0.05 + 0.95 * damping).clamp(0.05, 0.95);
        self.g = (0.93 + 0.0699 * damping).max(0.0).powf(82.5 / 220.0).clamp(0.93, 0.999_99);
        let amp = amp.clamp(0.0, 1.0);
        let p = pluck.clamp(0.0, 1.0);
        let width = ((1.5 * self.target) as usize).clamp(10, BURST);
        for (i, e) in self.burst.iter_mut().enumerate() {
            *e = if i < width {
                let x = i as f32 / width as f32;
                let tri = if x < 0.5 { 2.0 * x } else { 2.0 - 2.0 * x };
                let noise = Wave::Noise.at(0.0, rng) * amp * (1.0 - x) * 2.0;
                noise * p + (1.0 - p) * amp * tri
            } else {
                0.0
            };
        }
        self.at = 0;
        self.on = true;
        self.level = amp;
    }

    #[inline]
    pub(crate) fn next(&mut self) -> f32 {
        if !self.on {
            return 0.0;
        }
        self.delay += (self.target - self.delay) * 0.001;
        let x = match self.burst.get(self.at) {
            Some(e) => {
                self.at += 1;
                *e
            }
            None => 0.0,
        };
        let d = self.delay as usize;
        let t = self.delay - d as f32;
        let base = self.w + 2 * LINE - d;
        let p = |k: usize| self.line.get((base + k).wrapping_sub(2) & MASK).copied().unwrap_or(0.0);
        // Frames at -1, 0, 1, 2 around the read point (newest first), as Lagrange weights them.
        let (p0, p1, p2, p3) = (p(3), p(2), p(1), p(0));
        let s = -t * (t - 1.0) * (t - 2.0) / 6.0 * p0 + (t - 1.0) * (t + 1.0) * (t - 2.0) * 0.5 * p1
            - (t + 1.0) * t * (t - 2.0) * 0.5 * p2
            + t * (t + 1.0) * (t - 1.0) / 6.0 * p3;
        let y = self.g * (s + self.a * self.last) / (1.0 + self.a);
        let y = if y.is_finite() { y } else { 0.0 };
        self.last = s;
        if let Some(slot) = self.line.get_mut(self.w) {
            *slot = x + 0.9995 * y;
        }
        self.level = 0.001 * y.abs() + 0.999 * self.level;
        self.w = (self.w + 1) & MASK;
        if self.w & 1023 == 0 && self.level < 1e-5 {
            self.on = false;
        }
        y
    }
}
