//! Decent Sampler's effects and output limiter, measured against the plug-in
//! (`docs/instruments/decent-sampler.md`). The instrument and each group with effects run their own chain,
//! in the preset's order. Filters are Soundcraft's biquads: the same designs as the plug-in's.

use super::conv::{Convolver, IrSlot};
use soundcraft_dsp::biquad::{Biquad, FilterType};
use std::f32::consts::PI;
use std::sync::Arc;

/// Longest delay of the delay effect, seconds.
const MAX_DELAY: f32 = 4.0;
/// Settings glide to new values over this long, seconds.
const GLIDE: f32 = 0.01;

/// What an effect is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// `lowpass` and `lowpass_4pl`: the plug-in makes both two-pole.
    Lowpass,
    Lowpass1,
    Highpass,
    Bandpass,
    Notch,
    Peak,
    LowShelf,
    HighShelf,
    Reverb,
    Delay,
    Chorus,
    Gain,
    Compressor,
    Folder,
    Shaper,
    Crusher,
    Convolution,
}

impl Kind {
    pub(crate) fn parse(s: &str) -> Option<Kind> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "lowpass" | "lowpass_4pl" => Kind::Lowpass,
            "lowpass_1pl" => Kind::Lowpass1,
            "highpass" => Kind::Highpass,
            "bandpass" => Kind::Bandpass,
            "notch" => Kind::Notch,
            "peak" => Kind::Peak,
            "low_shelf" => Kind::LowShelf,
            "high_shelf" => Kind::HighShelf,
            "reverb" => Kind::Reverb,
            "delay" => Kind::Delay,
            "chorus" => Kind::Chorus,
            "gain" => Kind::Gain,
            "compressor" => Kind::Compressor,
            "wave_folder" => Kind::Folder,
            "wave_shaper" => Kind::Shaper,
            "bit_crusher" => Kind::Crusher,
            "convolution" => Kind::Convolution,
            _ => return None,
        })
    }
}

/// An effect setting, as attributes and bindings name it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Param {
    Frequency,
    /// Low-, high- and band-pass resonance.
    Resonance,
    /// Notch, peak and shelf Q.
    Q,
    /// Peak and shelf gain, a linear factor.
    Gain,
    Wet,
    RoomSize,
    Damping,
    DelayTime,
    StereoOffset,
    Feedback,
    Mix,
    ModRate,
    ModDepth,
    /// The gain effect's level, dB.
    Level,
    Drive,
    Threshold,
    OutputLevel,
    BitDepth,
    Reduction,
    Ratio,
    Attack,
    Release,
    InputGain,
    OutputGain,
    Enabled,
    /// The impulse response: an index into the program's files of them.
    Ir,
}

impl Param {
    /// The setting an `<effect>` attribute holds.
    pub(crate) fn attribute(name: &str) -> Option<Param> {
        Some(match name {
            "frequency" => Param::Frequency,
            "resonance" => Param::Resonance,
            "q" | "Q" => Param::Q,
            "gain" => Param::Gain,
            "wetLevel" => Param::Wet,
            "roomSize" => Param::RoomSize,
            "damping" => Param::Damping,
            "delayTime" => Param::DelayTime,
            "stereoOffset" => Param::StereoOffset,
            "feedback" => Param::Feedback,
            "mix" => Param::Mix,
            "modRate" => Param::ModRate,
            "modDepth" => Param::ModDepth,
            "level" => Param::Level,
            "drive" => Param::Drive,
            "threshold" => Param::Threshold,
            "outputLevel" => Param::OutputLevel,
            "bitDepth" => Param::BitDepth,
            "sampleRateReduction" => Param::Reduction,
            "ratio" => Param::Ratio,
            "attack" => Param::Attack,
            "release" => Param::Release,
            "inputGain" => Param::InputGain,
            "outputGain" => Param::OutputGain,
            _ => return None,
        })
    }

    /// The setting a binding's `parameter` names.
    pub(crate) fn binding(name: &str) -> Option<Param> {
        Some(match name.trim().to_ascii_uppercase().as_str() {
            "FX_FILTER_FREQUENCY" => Param::Frequency,
            "FX_FILTER_RESONANCE" => Param::Resonance,
            "FX_FILTER_Q" => Param::Q,
            "FX_FILTER_GAIN" => Param::Gain,
            "FX_REVERB_WET_LEVEL" | "FX_WET_LEVEL" => Param::Wet,
            "FX_REVERB_ROOM_SIZE" => Param::RoomSize,
            "FX_REVERB_DAMPING" => Param::Damping,
            "FX_DELAY_TIME" => Param::DelayTime,
            "FX_STEREO_OFFSET" => Param::StereoOffset,
            "FX_FEEDBACK" => Param::Feedback,
            "FX_MIX" => Param::Mix,
            "FX_MOD_RATE" => Param::ModRate,
            "FX_MOD_DEPTH" => Param::ModDepth,
            "FX_DRIVE" => Param::Drive,
            "FX_THRESHOLD" => Param::Threshold,
            "FX_OUTPUT_LEVEL" => Param::OutputLevel,
            "FX_BIT_DEPTH" => Param::BitDepth,
            "FX_SAMPLE_RATE_REDUCTION" => Param::Reduction,
            "FX_RATIO" => Param::Ratio,
            "FX_ATTACK" => Param::Attack,
            "FX_RELEASE" => Param::Release,
            "FX_INPUT_GAIN" => Param::InputGain,
            "FX_OUTPUT_GAIN" => Param::OutputGain,
            "ENABLED" => Param::Enabled,
            "FX_IR_FILE" => Param::Ir,
            _ => return None,
        })
    }
}

/// An effect's settings. Units as in the preset: seconds, Hz, dB for gains named so.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Values {
    frequency: f32,
    resonance: f32,
    q: f32,
    gain: f32,
    wet: f32,
    room: f32,
    damping: f32,
    delay: f32,
    offset: f32,
    feedback: f32,
    mix: f32,
    rate: f32,
    depth: f32,
    level: f32,
    drive: f32,
    threshold: f32,
    output: f32,
    bits: f32,
    reduction: f32,
    ratio: f32,
    attack: f32,
    release: f32,
    input_gain: f32,
    output_gain: f32,
}

impl Values {
    /// The plug-in's defaults (measured where presets rely on them).
    fn new(kind: Kind) -> Values {
        Values {
            frequency: match kind {
                Kind::Lowpass | Kind::Lowpass1 => 22_000.0,
                Kind::Highpass => 20.0,
                _ => 1_000.0,
            },
            resonance: std::f32::consts::FRAC_1_SQRT_2,
            q: std::f32::consts::FRAC_1_SQRT_2,
            gain: 1.0,
            wet: if kind == Kind::Delay { 0.5 } else { 0.0 },
            room: 0.7,
            damping: 0.3,
            delay: 0.5,
            offset: -0.02,
            feedback: 0.5,
            mix: if kind == Kind::Crusher { 1.0 } else { 0.5 },
            rate: 0.2,
            depth: 0.2,
            level: -6.020_6,
            drive: 1.0,
            threshold: if kind == Kind::Folder { 1.0 } else { 0.0 },
            output: 1.0,
            bits: 24.0,
            reduction: 1.0,
            ratio: 1.0,
            attack: 10.0,
            release: 100.0,
            input_gain: 0.0,
            output_gain: 0.0,
        }
    }
}

/// A value gliding linearly to its target, like JUCE's smoothed values.
#[derive(Debug, Clone, Copy)]
struct Glide {
    now: f32,
    to: f32,
    step: f32,
    left: u32,
    steps: u32,
}

impl Glide {
    fn new(v: f32, sr: f32) -> Glide {
        Glide { now: v, to: v, step: 0.0, left: 0, steps: (GLIDE * sr) as u32 }
    }

    fn set(&mut self, v: f32) {
        if v != self.to {
            self.to = v;
            self.left = self.steps;
            self.step = if self.steps > 0 { (v - self.now) / self.steps as f32 } else { 0.0 };
            if self.steps == 0 {
                self.now = v;
            }
        }
    }

    #[inline]
    fn next(&mut self) -> f32 {
        if self.left > 0 {
            self.left -= 1;
            self.now = if self.left == 0 { self.to } else { self.now + self.step };
        }
        self.now
    }
}

fn db(v: f32) -> f32 {
    10f32.powf(v.clamp(-120.0, 48.0) / 20.0)
}

/// Keeps denormals and garbage out of feedback paths.
#[inline]
fn clean(x: f32) -> f32 {
    if x.is_finite() && x.abs() > 1e-20 { x } else { 0.0 }
}

/// One-pole smoothing coefficient for a time constant of `ms`.
fn pole(ms: f32, sr: f32) -> f32 {
    if ms < 1e-3 { 0.0 } else { (-1000.0 / (ms * sr)).exp() }
}

/// Reads a ring buffer `d` frames behind `w` (fractional, linear interpolation).
#[inline]
fn tap(buf: &[f32], w: usize, d: f32) -> f32 {
    let mask = buf.len().wrapping_sub(1);
    let i = d as usize;
    let t = d - i as f32;
    let at = |k: usize| buf.get(w.wrapping_sub(k) & mask).copied().unwrap_or(0.0);
    let (a, b) = (at(i), at(i + 1));
    a + (b - a) * t
}

/// A ring buffer of at least `n` frames (a power of two).
fn ring(n: usize) -> Vec<f32> {
    vec![0.0; n.max(4).next_power_of_two()]
}

/// JUCE's Freeverb, at Decent Sampler's levels: dry at -6 dB doubled, wet at -6 dB times its level.
struct Reverb {
    combs: Vec<(Vec<f32>, usize, f32)>,
    allpasses: Vec<(Vec<f32>, usize)>,
    damp: Glide,
    feedback: Glide,
    dry: Glide,
    wet: Glide,
}

const COMBS: [usize; 8] = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
const ALLPASSES: [usize; 4] = [556, 441, 341, 225];
const SPREAD: usize = 23;

impl Reverb {
    fn new(sr: f32) -> Reverb {
        let size = |n: usize| (sr as usize * n / 44_100).max(1);
        let combs =
            [0, SPREAD].iter().flat_map(|s| COMBS.iter().map(move |c| (vec![0.0; size(c + s)], 0, 0.0))).collect();
        let allpasses =
            [0, SPREAD].iter().flat_map(|s| ALLPASSES.iter().map(move |a| (vec![0.0; size(a + s)], 0))).collect();
        Reverb {
            combs,
            allpasses,
            damp: Glide::new(0.0, sr),
            feedback: Glide::new(0.0, sr),
            dry: Glide::new(0.0, sr),
            wet: Glide::new(0.0, sr),
        }
    }

    fn set(&mut self, v: &Values) {
        self.damp.set(v.damping.clamp(0.0, 1.0) * 0.4);
        self.feedback.set(v.room.clamp(0.0, 1.0) * 0.28 + 0.7);
        self.dry.set(2.0 * 0.501_187);
        self.wet.set(3.0 * 0.501_187 * v.wet.clamp(0.0, 1.0));
    }

    fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        for (xl, xr) in l.iter_mut().zip(r.iter_mut()) {
            let input = (*xl + *xr) * 0.015;
            let (damp, fb) = (self.damp.next(), self.feedback.next());
            let mut out = [0.0f32; 2];
            for (i, (buf, at, last)) in self.combs.iter_mut().enumerate() {
                let Some(slot) = buf.get_mut(*at) else { continue };
                let y = *slot;
                *last = clean(y * (1.0 - damp) + *last * damp);
                *slot = clean(input + *last * fb);
                *at = (*at + 1) % buf.len().max(1);
                if let Some(o) = out.get_mut(i / COMBS.len()) {
                    *o += y;
                }
            }
            for (i, (buf, at)) in self.allpasses.iter_mut().enumerate() {
                let Some(o) = out.get_mut(i / ALLPASSES.len()) else { continue };
                let Some(slot) = buf.get_mut(*at) else { continue };
                let b = *slot;
                *slot = clean(*o + b * 0.5);
                *at = (*at + 1) % buf.len().max(1);
                *o = b - *o;
            }
            let (dry, wet) = (self.dry.next(), self.wet.next());
            *xl = out[0] * wet + *xl * dry;
            *xr = out[1] * wet + *xr * dry;
        }
    }
}

/// The delay: each channel repeats itself, left `stereoOffset / 2` earlier than the delay time
/// and right as much later. The dry signal passes at full level.
struct Delay {
    buf: [Vec<f32>; 2],
    w: usize,
    /// Current delay of each channel, frames, gliding to the set one.
    d: [f32; 2],
}

/// The chorus: left reads 14.1 ms behind, right 10 ms, each swept by its own sine; the right
/// one runs 10/9 as fast.
struct Chorus {
    buf: [Vec<f32>; 2],
    w: usize,
    phase: f32,
}

enum Dsp {
    Filter([Biquad; 2]),
    Reverb(Box<Reverb>),
    Delay(Box<Delay>),
    Chorus(Box<Chorus>),
    Compressor { env: f32 },
    Crusher { count: f32, held: [f32; 2] },
    Convolution(Box<Convolver>),
    Pass,
}

/// One effect of a chain.
pub(crate) struct Fx {
    kind: Option<Kind>,
    on: bool,
    v: Values,
    sr: f32,
    changed: bool,
    dsp: Dsp,
}

impl Fx {
    /// `kind` `None` passes the sound through (an effect the plug-in has and we don't play).
    pub(crate) fn new(kind: Option<Kind>, params: &[(Param, f32)], on: bool, sr: f32, ir: Option<Arc<IrSlot>>) -> Fx {
        let mut v = kind.map_or_else(|| Values::new(Kind::Gain), Values::new);
        let dsp = match kind {
            Some(Kind::Reverb) => Dsp::Reverb(Box::new(Reverb::new(sr))),
            Some(Kind::Delay) => Dsp::Delay(Box::new(Delay {
                buf: [ring((MAX_DELAY * sr) as usize + 4), ring((MAX_DELAY * sr) as usize + 4)],
                w: 0,
                d: [0.0; 2],
            })),
            Some(Kind::Chorus) => {
                let n = (0.03 * sr) as usize + 4;
                Dsp::Chorus(Box::new(Chorus { buf: [ring(n), ring(n)], w: 0, phase: 0.0 }))
            }
            Some(Kind::Compressor) => Dsp::Compressor { env: 0.0 },
            Some(Kind::Crusher) => Dsp::Crusher { count: 0.0, held: [0.0; 2] },
            Some(Kind::Convolution) => match ir {
                Some(slot) => Dsp::Convolution(Box::new(Convolver::new(slot))),
                None => Dsp::Pass,
            },
            Some(Kind::Lowpass | Kind::Lowpass1 | Kind::Highpass | Kind::Bandpass)
            | Some(Kind::Notch | Kind::Peak | Kind::LowShelf | Kind::HighShelf) => Dsp::Filter([Biquad::default(); 2]),
            _ => Dsp::Pass,
        };
        let mut fx = Fx { kind, on, v, sr, changed: true, dsp };
        for (p, x) in params {
            fx.set(*p, *x);
        }
        v = fx.v;
        if let Dsp::Delay(d) = &mut fx.dsp {
            d.d = Fx::delays(&v, sr);
        }
        fx.update();
        fx
    }

    /// Changes a setting. Real-time safe.
    pub(crate) fn set(&mut self, p: Param, x: f32) {
        if !x.is_finite() {
            return;
        }
        let v = &mut self.v;
        match p {
            Param::Frequency => v.frequency = x.clamp(1.0, 96_000.0),
            Param::Resonance => v.resonance = x.clamp(0.025, 100.0),
            Param::Q => v.q = x.clamp(0.025, 100.0),
            Param::Gain => v.gain = x.clamp(0.0, 256.0),
            // The chorus and convolution call their wet level a mix.
            Param::Wet if matches!(self.kind, Some(Kind::Chorus | Kind::Convolution | Kind::Crusher)) => {
                v.mix = x.clamp(0.0, 1.0)
            }
            Param::Wet => v.wet = x.clamp(0.0, 4.0),
            Param::Mix if matches!(self.kind, Some(Kind::Delay | Kind::Reverb)) => v.wet = x.clamp(0.0, 4.0),
            Param::Mix => v.mix = x.clamp(0.0, 1.0),
            Param::RoomSize => v.room = x.clamp(0.0, 1.0),
            Param::Damping => v.damping = x.clamp(0.0, 1.0),
            Param::DelayTime => v.delay = x.clamp(0.0, MAX_DELAY - 0.1),
            Param::StereoOffset => v.offset = x.clamp(-0.1, 0.1),
            Param::Feedback => v.feedback = x.clamp(0.0, 0.99),
            Param::ModRate => v.rate = x.clamp(0.0, 100.0),
            Param::ModDepth => v.depth = x.clamp(0.0, 1.0),
            Param::Level => v.level = x.clamp(-120.0, 48.0),
            Param::Drive => v.drive = x.clamp(0.0, 1000.0),
            Param::Threshold if self.kind == Some(Kind::Compressor) => v.threshold = x.clamp(-120.0, 24.0),
            Param::Threshold => v.threshold = x.clamp(0.0, 16.0),
            Param::OutputLevel => v.output = x.clamp(0.0, 16.0),
            Param::BitDepth => v.bits = x.clamp(1.0, 32.0),
            Param::Reduction => v.reduction = x.clamp(1.0, 1000.0),
            Param::Ratio => v.ratio = x.clamp(1.0, 1000.0),
            Param::Attack => v.attack = x.clamp(0.0, 10_000.0),
            Param::Release => v.release = x.clamp(0.0, 10_000.0),
            Param::InputGain => v.input_gain = x.clamp(-120.0, 48.0),
            Param::OutputGain => v.output_gain = x.clamp(-120.0, 48.0),
            Param::Enabled => self.on = x >= 0.5,
            Param::Ir => {
                if let Dsp::Convolution(c) = &mut self.dsp {
                    c.select(x as u32, self.sr);
                }
            }
        }
        self.changed = true;
    }

    fn delays(v: &Values, sr: f32) -> [f32; 2] {
        let d = |s: f32| (s * sr).clamp(1.0, (MAX_DELAY - 0.05) * sr);
        [d(v.delay - v.offset / 2.0), d(v.delay + v.offset / 2.0)]
    }

    /// Recomputes what depends on the settings.
    fn update(&mut self) {
        self.changed = false;
        let (v, sr) = (self.v, self.sr);
        match (&mut self.dsp, self.kind) {
            (Dsp::Filter(f), Some(kind)) => {
                let gain = 20.0 * v.gain.max(1e-6).log10();
                let (t, q, g) = match kind {
                    Kind::Lowpass => (FilterType::LowPass, v.resonance, 0.0),
                    Kind::Highpass => (FilterType::HighPass, v.resonance, 0.0),
                    Kind::Bandpass => (FilterType::BandPass, v.resonance, 0.0),
                    Kind::Notch => (FilterType::Notch, v.q, 0.0),
                    Kind::LowShelf => (FilterType::LowShelf, v.q, gain),
                    Kind::HighShelf => (FilterType::HighShelf, v.q, gain),
                    _ => (FilterType::Peak, v.q, gain),
                };
                for b in f.iter_mut() {
                    b.set(t, v.frequency, q, g, sr);
                    let c = &mut b.coeffs;
                    match kind {
                        // The plug-in's band-pass peaks at Q.
                        Kind::Bandpass => (c.b0, c.b1, c.b2) = (c.b0 * q, c.b1 * q, c.b2 * q),
                        // Its one-pole low-pass: y += (1 - p)(x - y), p = e^(-2πf/rate).
                        Kind::Lowpass1 => {
                            let p = (-2.0 * PI * v.frequency.min(sr * 0.5) / sr).exp();
                            *c = soundcraft_dsp::biquad::Coeffs { b0: 1.0 - p, b1: 0.0, b2: 0.0, a1: -p, a2: 0.0 };
                        }
                        _ => {}
                    }
                }
            }
            (Dsp::Reverb(r), _) => r.set(&v),
            (Dsp::Convolution(c), _) => c.select_rate(sr),
            _ => {}
        }
    }

    pub(crate) fn reset(&mut self) {
        match &mut self.dsp {
            Dsp::Filter(f) => f.iter_mut().for_each(Biquad::reset),
            Dsp::Reverb(r) => {
                r.combs.iter_mut().for_each(|c| {
                    c.0.fill(0.0);
                    c.2 = 0.0;
                });
                r.allpasses.iter_mut().for_each(|a| a.0.fill(0.0));
            }
            Dsp::Delay(d) => d.buf.iter_mut().for_each(|b| b.fill(0.0)),
            Dsp::Chorus(c) => c.buf.iter_mut().for_each(|b| b.fill(0.0)),
            Dsp::Compressor { env } => *env = 0.0,
            Dsp::Crusher { count, held } => {
                *count = 0.0;
                *held = [0.0; 2];
            }
            Dsp::Convolution(c) => c.reset(),
            Dsp::Pass => {}
        }
    }

    /// Runs the effect over a stereo block in place.
    pub(crate) fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        if self.changed {
            self.update();
        }
        if !self.on {
            return;
        }
        let (v, sr) = (self.v, self.sr);
        match (&mut self.dsp, self.kind) {
            (Dsp::Filter([a, b]), _) => {
                a.process_block(l);
                b.process_block(r);
            }
            (Dsp::Reverb(rv), _) => rv.process(l, r),
            (Dsp::Delay(d), _) => {
                let want = Fx::delays(&v, sr);
                let k = 1.0 - (-1.0 / (GLIDE * sr)).exp();
                let Delay { buf, w, d: cur } = &mut **d;
                for (xl, xr) in l.iter_mut().zip(r.iter_mut()) {
                    for (c, x) in [xl, xr].into_iter().enumerate() {
                        let (Some(b), Some(dc), Some(to)) = (buf.get_mut(c), cur.get_mut(c), want.get(c)) else {
                            continue;
                        };
                        *dc += (to - *dc) * k;
                        let y = tap(b, *w, *dc);
                        let mask = b.len() - 1;
                        if let Some(s) = b.get_mut(*w & mask) {
                            *s = clean(*x + v.feedback * y);
                        }
                        *x += v.wet * y;
                    }
                    *w = w.wrapping_add(1);
                }
            }
            (Dsp::Chorus(c), _) => {
                let Chorus { buf, w, phase } = &mut **c;
                let step = v.rate / sr;
                for (xl, xr) in l.iter_mut().zip(r.iter_mut()) {
                    let left = (2.0 * PI * *phase).sin();
                    let right = (2.0 * PI * (*phase * 10.0 / 9.0).fract()).sin();
                    // Wraps every 9 cycles, where both sines start over.
                    *phase = (*phase + step) % 9.0;
                    let delays = [0.014_142 * (1.0 + v.depth * left) * sr, 0.010 * (1.0 - v.depth * right) * sr];
                    for ((b, x), d) in buf.iter_mut().zip([xl, xr]).zip(delays) {
                        let mask = b.len() - 1;
                        if let Some(s) = b.get_mut(*w & mask) {
                            *s = *x;
                        }
                        let y = tap(b, *w, d);
                        *x = *x * (1.0 - v.mix) + y * v.mix;
                    }
                    *w = w.wrapping_add(1);
                }
            }
            (Dsp::Compressor { env }, _) => {
                // Stereo-linked: the louder channel sets the gain.
                let (gin, gout, thr) = (db(v.input_gain), db(v.output_gain), db(v.threshold));
                let (att, rel) = (pole(v.attack, sr), pole(v.release, sr));
                let exp = 1.0 / v.ratio - 1.0;
                for (xl, xr) in l.iter_mut().zip(r.iter_mut()) {
                    let (a, b) = (*xl * gin, *xr * gin);
                    let peak = a.abs().max(b.abs());
                    let c = if peak > *env { att } else { rel };
                    *env = clean(peak + c * (*env - peak));
                    let g = if *env > thr { (*env / thr).powf(exp) } else { 1.0 } * gout;
                    *xl = a * g;
                    *xr = b * g;
                }
            }
            (Dsp::Crusher { count, held }, _) => {
                let q = 2f32.powf(v.bits - 1.0);
                // Holds a new frame each time the count passes the reduction.
                for (xl, xr) in l.iter_mut().zip(r.iter_mut()) {
                    *count += 1.0;
                    if *count >= v.reduction {
                        *count -= v.reduction;
                        *held = [(*xl * q).round() / q, (*xr * q).round() / q];
                    }
                    *xl = *xl * (1.0 - v.mix) + held[0] * v.mix;
                    *xr = *xr * (1.0 - v.mix) + held[1] * v.mix;
                }
            }
            (Dsp::Convolution(c), _) => c.process(l, r, v.mix),
            (Dsp::Pass, Some(Kind::Gain)) => {
                let g = db(v.level);
                l.iter_mut().chain(r.iter_mut()).for_each(|x| *x *= g);
            }
            (Dsp::Pass, Some(Kind::Folder)) => {
                // One reflection off the threshold, scaled back by the drive.
                if v.drive < 1e-6 {
                    return;
                }
                let t = v.threshold;
                for x in l.iter_mut().chain(r.iter_mut()) {
                    let z = *x * v.drive;
                    let z = if z > t {
                        2.0 * t - z
                    } else if z < -t {
                        -2.0 * t - z
                    } else {
                        z
                    };
                    *x = z / v.drive;
                }
            }
            (Dsp::Pass, Some(Kind::Shaper)) => {
                for x in l.iter_mut().chain(r.iter_mut()) {
                    *x = v.output * (v.drive * *x).tanh();
                }
            }
            (Dsp::Pass, _) => {}
        }
    }

    /// How long it rings after its input stops, seconds.
    pub(crate) fn tail(&self) -> f32 {
        match self.kind {
            Some(Kind::Reverb) => 3.0,
            Some(Kind::Delay) => self.v.delay * 12.0,
            Some(Kind::Convolution) => 10.0,
            Some(Kind::Chorus) => 0.05,
            _ => 0.0,
        }
    }
}

/// The plug-in's output stage, JUCE's limiter: a 4:1 compressor at -10 dB, a 1000:1 one at
/// -3.75 dB, 3.75 dB of makeup gain, then a clip at full scale.
pub(crate) struct Limiter {
    env: [[f32; 2]; 2],
    attack: [f32; 2],
    release: [f32; 2],
}

/// JUCE's ballistics: `exp(-2π·1000 / (ms · rate))`.
fn juce_pole(ms: f32, sr: f32) -> f32 {
    if ms < 1e-3 { 0.0 } else { (-2.0 * PI * 1000.0 / (ms * sr)).exp() }
}

const STAGES: [(f32, f32); 2] = [(0.316_227_77, 0.25 - 1.0), (0.649_381_5, 0.001 - 1.0)];
pub(crate) const MAKEUP: f32 = 1.539_927;

impl Limiter {
    pub(crate) fn new(sr: f32) -> Limiter {
        Limiter {
            env: [[0.0; 2]; 2],
            attack: [juce_pole(2.0, sr), juce_pole(0.001, sr)],
            release: [juce_pole(200.0, sr), juce_pole(100.0, sr)],
        }
    }

    pub(crate) fn reset(&mut self) {
        self.env = [[0.0; 2]; 2];
    }

    pub(crate) fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        for (c, ch) in [l, r].into_iter().enumerate() {
            for x in ch.iter_mut() {
                let mut y = *x;
                for (s, (thr, exp)) in STAGES.iter().enumerate() {
                    let (Some(env), Some(a), Some(rl)) =
                        (self.env.get_mut(s).and_then(|e| e.get_mut(c)), self.attack.get(s), self.release.get(s))
                    else {
                        continue;
                    };
                    let e = y.abs();
                    let k = if e > *env { *a } else { *rl };
                    *env = clean(e + k * (*env - e));
                    if *env > *thr {
                        y *= (*env / thr).powf(*exp);
                    }
                }
                *x = (y * MAKEUP).clamp(-1.0, 1.0);
            }
        }
    }
}
