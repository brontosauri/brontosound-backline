//! The MDA plug-ins Sforzando ships (`MDAPlugins.so`): Paul Kellett's mda-vst effects built into
//! ARIA, with ARIA's own default settings. Each is ported from Sforzando 1.982's library and
//! checked against its output (`docs/instruments/sfz.md`). A parameter change recomputes the plug-in's
//! settings at once, as its `resume()` does.

use crate::common::Rng;

/// One MDA plug-in.
pub(crate) trait Mda: Send {
    fn params(&self) -> usize;
    /// Sets parameter `i` (0..1).
    fn set(&mut self, i: usize, value: f32);
    fn prepare(&mut self, sr: f32);
    /// Clears its sound, keeping its parameters.
    fn reset(&mut self);
    fn process(&mut self, l: &mut [f32], r: &mut [f32]);
}

/// The plug-ins' ids, as `<effect> type=` names them.
pub(crate) const NAMES: [&str; 14] = [
    "com.mda.Detune",
    "com.mda.Limiter",
    "com.mda.Overdrive",
    "com.mda.RingMod",
    "com.mda.Delay",
    "com.mda.DubDelay",
    "com.mda.Ambience",
    "com.mda.Degrade",
    "com.mda.Combo",
    "com.mda.Bandisto",
    "com.mda.Leslie",
    "com.mda.SubSynth",
    "com.mda.RezFilter",
    "com.mda.Dither",
];

/// A new plug-in by its index in [`NAMES`].
pub(crate) fn new(kind: u8) -> Option<Box<dyn Mda>> {
    Some(match kind {
        0 => Box::new(Detune::new()),
        1 => Box::new(Limiter::new()),
        2 => Box::new(Overdrive::new()),
        3 => Box::new(RingMod::new()),
        4 => Box::new(Delay::new()),
        5 => Box::new(DubDelay::new()),
        6 => Box::new(Ambience::new()),
        7 => Box::new(Degrade::new()),
        8 => Box::new(Combo::new()),
        9 => Box::new(Bandisto::new()),
        10 => Box::new(Leslie::new()),
        11 => Box::new(SubSynth::new()),
        12 => Box::new(RezFilter::new()),
        13 => Box::new(Dither::new()),
        _ => return None,
    })
}

/// mda Detune: a pitch shift up and one down, from windowed reads of a delay line.
pub(crate) struct Detune {
    /// Detune, mix, output, latency.
    p: [f32; 4],
    buf: Vec<f32>,
    win: Vec<f32>,
    len: usize,
    pos: usize,
    pos1: f32,
    pos2: f32,
    step1: f32,
    step2: f32,
    wet: f32,
    dry: f32,
}

impl Detune {
    fn new() -> Detune {
        let mut d = Detune {
            p: [0.4, 0.4, 0.5, 0.5],
            buf: vec![0.0; 4096],
            win: vec![0.0; 4096],
            len: 0,
            pos: 0,
            pos1: 0.0,
            pos2: 0.0,
            step1: 1.0,
            step2: 1.0,
            wet: 0.0,
            dry: 0.0,
        };
        d.resume();
        d
    }

    fn resume(&mut self) {
        let [detune, mix, output, latency] = self.p;
        let semi = detune * 3.0 * detune * detune;
        self.step2 = 1.059_463_1f32.powf(semi);
        self.step1 = 1.0 / self.step2;
        let level = 10f32.powf((output + output) - 1.0);
        self.wet = ((level + level) - mix * level) * mix;
        self.dry = level - mix * mix * level;
        let len = 1usize << (((latency * 4.9) as i32 + 8) & 31).min(12);
        if len != self.len {
            self.len = len;
            #[allow(clippy::approx_constant)] // mda's 2π, a hair under TAU
            let step = 6.283_185_307_18 / len as f64;
            let mut x = step + 0.0;
            if let Some(w) = self.win.first_mut() {
                *w = 0.0;
            }
            for w in self.win.iter_mut().take(len).skip(1) {
                *w = (0.5 - x.cos() * 0.5) as f32;
                x += step;
            }
        }
    }
}

impl Mda for Detune {
    fn params(&self) -> usize {
        4
    }

    fn set(&mut self, i: usize, value: f32) {
        if let Some(p) = self.p.get_mut(i) {
            *p = value;
            self.resume();
        }
    }

    fn prepare(&mut self, _sr: f32) {
        self.reset();
    }

    fn reset(&mut self) {
        self.buf.iter_mut().for_each(|x| *x = 0.0);
        (self.pos, self.pos1, self.pos2) = (0, 0.0, 0.0);
    }

    fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        let (len, mask, half) = (self.len, self.len - 1, self.len >> 1);
        let lenf = len as f32;
        let (mut p, mut p1, mut p2) = (self.pos, self.pos1, self.pos2);
        for (a, b) in l.iter_mut().zip(r.iter_mut()) {
            let (x, y) = (*a, *b);
            p1 -= self.step1;
            p = p.wrapping_sub(1) & mask;
            if let Some(s) = self.buf.get_mut(p) {
                *s = (x + y) * self.wet;
            }
            if p1 < 0.0 {
                p1 += lenf;
            }
            let (buf, win) = (&self.buf, &self.win);
            let at = |i: usize| buf.get(i & mask).copied().unwrap_or(0.0);
            // Two taps half a buffer apart, crossfaded by the window.
            let tap = |pos: f32| {
                let i = pos as i64 as usize;
                let f = pos - i as f32;
                let j = (i + 1) & mask;
                let k = (j + half) & mask;
                let near = (at(j) - at(i)) * f + at(i);
                let far = (at(k + 1) - at(k)) * f + at(k);
                (near - far) * win.get(j.wrapping_sub(p) & mask).copied().unwrap_or(0.0) + far
            };
            let left = tap(p1);
            p2 -= self.step2;
            if p2 < 0.0 {
                p2 += lenf;
            }
            *a = left + self.dry * x;
            *b = tap(p2) + self.dry * y;
        }
        (self.pos, self.pos1, self.pos2) = (p, p1, p2);
    }
}

/// The sample rate an MDA plug-in is built with, before the host's is known. Plug-ins whose
/// `prepare` does not recompute keep settings made for it until a parameter changes.
const BUILT_RATE: f32 = 44_100.0;

/// Sets parameter `i` of `p` and says whether it was one.
fn put<const N: usize>(p: &mut [f32; N], i: usize, value: f32) -> bool {
    p.get_mut(i).map(|x| *x = value).is_some()
}

/// mda Limiter: a peak follower with a hard or soft knee.
pub(crate) struct Limiter {
    /// Threshold, output, attack, release, knee.
    p: [f32; 5],
    thresh: f32,
    out: f32,
    att: f32,
    rel: f32,
    gain: f32,
}

impl Limiter {
    fn new() -> Limiter {
        let mut m = Limiter { p: [0.6, 0.6, 0.15, 0.5, 0.4], thresh: 0.0, out: 0.0, att: 0.0, rel: 0.0, gain: 1.0 };
        m.resume();
        m
    }

    fn resume(&mut self) {
        let [thresh, out, att, rel, knee] = self.p.map(f64::from);
        let t = thresh + thresh;
        self.thresh = if knee <= 0.5 { 10f64.powf(t - 2.0) } else { 10f64.powf(1.0 - t) } as f32;
        self.out = 10f64.powf((out + out) - 1.0) as f32;
        self.att = 10f64.powf(att * -2.0) as f32;
        self.rel = 10f64.powf(-2.0 - rel * 3.0) as f32;
    }
}

impl Mda for Limiter {
    fn params(&self) -> usize {
        5
    }

    fn set(&mut self, i: usize, value: f32) {
        if put(&mut self.p, i, value) {
            self.resume();
        }
    }

    fn prepare(&mut self, _sr: f32) {}

    fn reset(&mut self) {
        self.gain = 1.0;
    }

    fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        let mut g = self.gain;
        let soft = self.p.get(4).is_some_and(|k| *k > 0.5);
        for (a, b) in l.iter_mut().zip(r.iter_mut()) {
            if soft {
                let level = 1.0 / ((*a + *b).abs() * self.thresh + 1.0);
                if level < g {
                    g -= (g - level) * self.att;
                } else {
                    g += (level - g) * self.rel;
                }
            } else {
                let level = (*a + *b).abs() * g * 0.5;
                if self.thresh < level {
                    g -= (level - self.thresh) * self.att;
                } else {
                    g += (1.0 - g) * self.rel;
                }
            }
            *a = *a * self.out * g;
            *b = *b * self.out * g;
        }
        self.gain = g;
    }
}

/// mda Overdrive: a square-root shaper mixed in by the drive, then a low-pass and a level.
pub(crate) struct Overdrive {
    /// Drive, muffle, output.
    p: [f32; 3],
    filt: f32,
    gain: f32,
    z: [f32; 2],
}

impl Overdrive {
    fn new() -> Overdrive {
        Overdrive { p: [0.0, 0.0, 0.5], filt: 1.0, gain: 1.0, z: [0.0; 2] }
    }
}

impl Mda for Overdrive {
    fn params(&self) -> usize {
        3
    }

    fn set(&mut self, i: usize, value: f32) {
        if put(&mut self.p, i, value) {
            let [_, muffle, out] = self.p;
            self.filt = 10f32.powf(muffle * -1.6);
            self.gain = 10f32.powf((out + out) - 1.0);
        }
    }

    fn prepare(&mut self, _sr: f32) {}

    fn reset(&mut self) {
        self.z = [0.0; 2];
    }

    fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        let drive = self.p[0];
        let [mut zl, mut zr] = self.z;
        let shape = |x: f32| if x <= 0.0 { -(-x).sqrt() } else { x.sqrt() };
        for (a, b) in l.iter_mut().zip(r.iter_mut()) {
            zl += (((shape(*a) - *a) * drive + *a) - zl) * self.filt;
            zr += (((shape(*b) - *b) * drive + *b) - zr) * self.filt;
            *a = self.gain * zl;
            *b = self.gain * zr;
        }
        let flush = |z: f32| if z.abs() <= 1.0e-10 { 0.0 } else { z };
        self.z = [flush(zl), flush(zr)];
    }
}

/// mda RingMod: the signal times a sine, with feedback.
pub(crate) struct RingMod {
    /// Frequency (coarse), fine, feedback.
    p: [f32; 3],
    sr: f32,
    phase: f32,
    step: f32,
    fb: f32,
    prev: f32,
}

const TWO_PI: f32 = 6.283_185_5;

impl RingMod {
    fn new() -> RingMod {
        let mut m = RingMod { p: [0.0625, 0.0, 0.0], sr: 48_000.0, phase: 0.0, step: 0.0, fb: 0.0, prev: 0.0 };
        m.resume();
        m
    }

    fn resume(&mut self) {
        let [coarse, fine, fb] = self.p;
        self.step = (coarse * 160.0 + fine) * (TWO_PI * 100.0) / self.sr;
        self.fb = fb * 0.95;
    }
}

impl Mda for RingMod {
    fn params(&self) -> usize {
        3
    }

    fn set(&mut self, i: usize, value: f32) {
        if put(&mut self.p, i, value) {
            self.resume();
        }
    }

    fn prepare(&mut self, sr: f32) {
        self.sr = sr;
        self.resume();
    }

    fn reset(&mut self) {
        (self.phase, self.prev) = (0.0, 0.0);
    }

    fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        let mut back = self.fb * self.prev;
        for (a, b) in l.iter_mut().zip(r.iter_mut()) {
            let g = self.phase.sin();
            self.phase = (self.phase + self.step) % TWO_PI;
            *a = (back + *a) * g;
            self.prev = *a;
            back = self.fb * *a;
            *b = (*b + back) * g;
        }
    }
}

/// mda Delay: a left and a right delay (a ratio of the left) sharing a filtered feedback.
pub(crate) struct Delay {
    /// Left delay, right ratio, feedback, feedback tone, mix, output.
    p: [f32; 6],
    sr: f32,
    buf: Vec<f32>,
    pos: usize,
    left: usize,
    right: usize,
    wet: f32,
    dry: f32,
    fb: f32,
    low: f32,
    high: f32,
    fil: f32,
    z: f32,
}

/// The delay line's last index.
const DELAY_SIZE: usize = 32_766;
/// Right-to-left delay ratios, in steps of the second parameter.
const RATIOS: [f32; 9] = [2.0, 1.5, 1.333_3, 1.2, 1.0, 0.833_3, 0.75, 0.666_7, 0.5];

impl Delay {
    fn new() -> Delay {
        let mut m = Delay {
            p: [0.5, 0.27, 0.7, 0.5, 0.33, 0.5],
            sr: 48_000.0,
            buf: vec![0.0; DELAY_SIZE + 2],
            pos: 0,
            left: 4,
            right: 4,
            wet: 0.0,
            dry: 0.0,
            fb: 0.0,
            low: 0.0,
            high: 0.0,
            fil: 0.0,
            z: 0.0,
        };
        m.resume();
        m
    }

    fn resume(&mut self) {
        let [left, ratio, fb, tone, mix, out] = self.p;
        let size = DELAY_SIZE as f32;
        let t = size * left * left;
        self.left = (t as i64).max(4) as usize;
        let k = (ratio * 17.9) as i32 - 9;
        let ratio = usize::try_from(k).ok().and_then(|k| RATIOS.get(k).copied()).unwrap_or(ratio * 4.0);
        self.right = ((t * ratio) as i64).clamp(4, DELAY_SIZE as i64) as usize;
        let tone = if tone <= 0.5 {
            (self.high, self.low) = (tone + tone, 1.0 - (tone + tone));
            tone
        } else {
            let t = tone * 0.5 - 0.25;
            (self.high, self.low) = (1.0, t * -2.0);
            t
        };
        self.fil = ((10f32.powf(tone * 4.5 + 2.2) * -TWO_PI) / self.sr).exp();
        self.fb = fb * 0.495;
        self.wet = (1.0 - (1.0 - mix) * (1.0 - mix)) * out;
        self.dry = (1.0 - mix * mix) * (out + out);
    }
}

impl Mda for Delay {
    fn params(&self) -> usize {
        6
    }

    fn set(&mut self, i: usize, value: f32) {
        if put(&mut self.p, i, value) {
            self.resume();
        }
    }

    fn prepare(&mut self, sr: f32) {
        self.sr = sr;
        self.resume();
        self.reset();
    }

    fn reset(&mut self) {
        self.buf.iter_mut().for_each(|x| *x = 0.0);
    }

    fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        let n = DELAY_SIZE + 1;
        let mut i = self.pos;
        let (mut li, mut ri) = ((self.left + i) % n, (self.right + i) % n);
        let mut z = self.z;
        let down = |k: usize| if k == 0 { DELAY_SIZE } else { k - 1 };
        for (a, b) in l.iter_mut().zip(r.iter_mut()) {
            let (dl, dr) = (self.buf.get(li).copied().unwrap_or(0.0), self.buf.get(ri).copied().unwrap_or(0.0));
            let t = (dr + dl) * self.fb + (*b + *a) * self.wet;
            z = (z - t) * self.fil + t;
            if let Some(s) = self.buf.get_mut(i) {
                *s = t * self.high + self.low * z;
            }
            (i, li, ri) = (down(i), down(li), down(ri));
            *a = *a * self.dry + dl;
            *b = *b * self.dry + dr;
        }
        self.pos = i;
        self.z = if z.abs() < 1.0e-10 { 0.0 } else { z };
    }
}

/// mda DubDelay: one delay of the left input, its time swept by an LFO, filtered and softly
/// limited in its feedback, heard on both sides.
pub(crate) struct DubDelay {
    /// Delay, feedback, feedback tone, LFO depth, LFO rate, mix, output.
    p: [f32; 7],
    sr: f32,
    /// The line's last index: 0.743 s of frames.
    size: usize,
    buf: Vec<f32>,
    pos: usize,
    wet: f32,
    dry: f32,
    fb: f32,
    low: f32,
    high: f32,
    fil: f32,
    z: f32,
    env: f32,
    rel: f32,
    del: f32,
    depth: f32,
    phase: f32,
    step: f32,
    /// The delay in use, in frames.
    now: f32,
}

impl DubDelay {
    fn new() -> DubDelay {
        let mut m = DubDelay {
            p: [0.3, 0.7, 0.4, 0.0, 0.5, 0.33, 0.5],
            sr: 48_000.0,
            size: DELAY_SIZE,
            buf: Vec::new(),
            pos: 0,
            wet: 0.0,
            dry: 0.0,
            fb: 0.0,
            low: 0.0,
            high: 0.0,
            fil: 0.0,
            z: 0.0,
            env: 0.0,
            rel: 0.0,
            del: 0.0,
            depth: 0.0,
            phase: 0.0,
            step: 0.0,
            now: 0.0,
        };
        m.resume();
        m
    }

    fn resume(&mut self) {
        let sr = if self.sr < 8000.0 { 44_100.0 } else { self.sr };
        let [del, fb, tone, depth, rate, mix, out] = self.p;
        self.del = del * del * self.size as f32;
        self.depth = depth * 0.049 * self.del;
        let tone = if tone <= 0.5 {
            (self.high, self.low) = (tone + tone, 1.0 - (tone + tone));
            tone
        } else {
            let t = tone * 0.5 - 0.25;
            (self.high, self.low) = (1.0, t * -2.0);
            t
        };
        self.fil = ((10f32.powf(tone * 4.5 + 2.2) * -TWO_PI) / sr).exp();
        self.fb = (fb * 2.2 - 1.1).abs();
        self.rel = if fb <= 0.5 { 0.8 } else { 0.9997 };
        self.wet = (1.0 - (1.0 - mix) * (1.0 - mix)) * out;
        self.dry = (1.0 - mix * mix) * (out + out);
        self.step = (10f32.powf(rate * 3.0 - 2.0) * 628.318_54) / sr;
    }
}

impl Mda for DubDelay {
    fn params(&self) -> usize {
        7
    }

    fn set(&mut self, i: usize, value: f32) {
        if put(&mut self.p, i, value) {
            self.resume();
        }
    }

    fn prepare(&mut self, sr: f32) {
        self.sr = sr;
        self.size = (f64::from(sr) * 0.742_993_197_278_912) as usize;
        self.buf = vec![0.0; self.size + 2];
        self.resume();
        self.reset();
    }

    fn reset(&mut self) {
        self.buf.iter_mut().for_each(|x| *x = 0.0);
        (self.pos, self.z, self.env, self.phase, self.now) = (0, 0.0, 0.0, 0.0, 0.0);
    }

    fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        let size = self.size;
        let (mut i, mut z, mut env, mut now) = (self.pos, self.z, self.env, self.now);
        let (mut aim, mut slide, mut count) = (now, 0.0f32, 0u32);
        for (a, b) in l.iter_mut().zip(r.iter_mut()) {
            let (x, y) = (*a, *b);
            // Every 100 frames the delay heads for where the LFO puts it.
            if count == 0 {
                let lfo = self.phase.sin();
                self.phase += self.step;
                aim += (((self.del - aim) - self.depth) - self.depth * lfo) * 0.01;
                slide = (aim - now) * 0.01;
                if self.phase > TWO_PI {
                    self.phase -= TWO_PI;
                }
                count = 99;
            } else {
                count -= 1;
            }
            now += slide;
            i = if i == 0 { size } else { i - 1 };
            let held = env * self.rel;
            let whole = now as i64;
            let mut d = (whole + i as i64) as usize;
            if d > size {
                d -= size + 1;
            }
            let at = |k: usize| self.buf.get(k).copied().unwrap_or(0.0);
            let next = if d >= size { at(0) } else { at(d + 1) };
            let out = at(d) + (next - at(d)) * (now - whole as f32);
            let t = self.fb * out + x;
            z = (z - t) * self.fil + t;
            let mut t = self.low * z + self.high * t;
            env = t.abs().max(held);
            if env > 1.0 {
                t /= env;
            }
            if let Some(s) = self.buf.get_mut(i) {
                *s = t;
            }
            let out = self.wet * out;
            *a = x * self.dry + out;
            *b = y * self.dry + out;
        }
        (self.pos, self.now) = (i, now);
        (self.z, self.env) = if z.abs() < 1.0e-10 { (0.0, 0.0) } else { (z, env) };
    }
}

/// mda Ambience: four all-passes on a damped mono feed, a small room.
pub(crate) struct Ambience {
    /// Size, damping, mix, output.
    p: [f32; 4],
    bufs: [Vec<f32>; 4],
    pos: usize,
    fil: f32,
    damp: f32,
    wet: f32,
    dry: f32,
    size: f32,
    /// The size changed: the buffers are cleared before the next block.
    clear: bool,
}

/// The all-passes' gain.
const AMBIENCE_FB: f32 = 0.8;

impl Ambience {
    fn new() -> Ambience {
        let mut m = Ambience {
            p: [0.7, 0.7, 0.9, 0.5],
            bufs: [vec![0.0; 1024], vec![0.0; 1024], vec![0.0; 1024], vec![0.0; 1024]],
            pos: 0,
            fil: 0.0,
            damp: 0.0,
            wet: 0.0,
            dry: 0.0,
            size: 0.0,
            clear: true,
        };
        m.resume();
        m
    }

    fn resume(&mut self) {
        let [size, damp, mix, out] = self.p;
        self.damp = damp * 0.9 + 0.05;
        let level = 10f32.powf((out + out) - 1.0);
        self.wet = mix * 0.8 * level;
        self.dry = level - mix * mix * level;
        let size = size * 2.665 + 0.025;
        self.clear |= size != self.size;
        self.size = size;
    }
}

impl Mda for Ambience {
    fn params(&self) -> usize {
        4
    }

    fn set(&mut self, i: usize, value: f32) {
        if put(&mut self.p, i, value) {
            self.resume();
        }
    }

    fn prepare(&mut self, _sr: f32) {
        self.reset();
    }

    fn reset(&mut self) {
        self.bufs.iter_mut().for_each(|b| b.iter_mut().for_each(|x| *x = 0.0));
    }

    fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        if std::mem::take(&mut self.clear) {
            self.reset();
        }
        let mut p = self.pos;
        let tap = |k: f32| (self.size * k) as i64 as usize + p;
        let mut d = [tap(107.0), tap(142.0), tap(277.0), tap(379.0)];
        let mut fil = self.fil;
        let [b1, b2, b3, b4] = &mut self.bufs;
        let stage = |buf: &mut Vec<f32>, d: &mut usize, x: f32| {
            if let Some(s) = buf.get_mut(*d & 1023) {
                *s = x;
            }
            *d = (*d & 1023) + 1;
        };
        for (a, b) in l.iter_mut().zip(r.iter_mut()) {
            let (x, y) = (*a, *b);
            let at = |buf: &Vec<f32>| buf.get(p).copied().unwrap_or(0.0);
            let r1 = at(b1);
            fil += ((x + y) * self.wet - fil) * self.damp;
            let t1 = fil - AMBIENCE_FB * r1;
            stage(b1, &mut d[0], t1);
            let r2 = at(b2);
            let t2 = (r1 + t1) - AMBIENCE_FB * r2;
            stage(b2, &mut d[1], t2);
            let r3 = at(b3);
            let t3 = (t2 + r2) - AMBIENCE_FB * r3;
            stage(b3, &mut d[2], t3);
            let s3 = r3 + t3;
            let r4 = at(b4);
            p = (p + 1) & 1023;
            let t4 = s3 - AMBIENCE_FB * r4;
            stage(b4, &mut d[3], t4);
            *a = (x * self.dry + s3) - fil;
            *b = ((y * self.dry + t4) + r4) - fil;
        }
        self.pos = p;
        self.fil = if fil.abs() <= 1.0e-10 { 0.0 } else { fil };
    }
}

/// mda Degrade: the two channels summed, held for a number of frames, cut to fewer bits,
/// bent and clipped, then low-passed by eight one-poles; the same on both sides.
pub(crate) struct Degrade {
    /// Headroom, quantization, rate, post-filter, non-linearity, output.
    p: [f32; 6],
    sr: f32,
    clip: f32,
    neg: f32,
    pos: f32,
    mul: f32,
    div: f32,
    out: f32,
    /// Hold: 0 takes the last frame, 1 averages.
    mode: f32,
    lp: f32,
    gain: f32,
    hold: i32,
    count: i32,
    sum: f32,
    held: f32,
    f: [f32; 8],
}

impl Degrade {
    fn new() -> Degrade {
        let mut m = Degrade {
            p: [0.8, 0.5, 0.65, 0.9, 0.58, 0.5],
            sr: BUILT_RATE,
            clip: 0.0,
            neg: 0.0,
            pos: 0.0,
            mul: 0.0,
            div: 0.0,
            out: 0.0,
            mode: 0.0,
            lp: 0.0,
            gain: 0.0,
            hold: 1,
            count: 1,
            sum: 0.0,
            held: 0.0,
            f: [0.0; 8],
        };
        m.resume();
        m
    }

    fn resume(&mut self) {
        let [headroom, quant, rate, post, bend, out] = self.p;
        let x = if rate <= 0.5 {
            self.mode = 0.0;
            0.5 - rate
        } else {
            self.mode = 1.0;
            rate - 0.5
        };
        self.hold = (x * 18.0).exp() as i32;
        self.count = 1;
        self.clip = 10f32.powf(headroom * 1.5 - 1.5);
        let fo = 10f32.powf(post + post + 2.301_04);
        let t = 2.0 - ((fo * 0.647) / self.sr).cos() * 1.996_002_1;
        self.lp = ((t * t - 1.598_338e-5).max(0.0).sqrt() - t) / -0.003_997_922;
        let g = (1.0 - self.lp) * (1.0 - self.lp);
        self.gain = g * g;
        let steps = 2f64.powf(f64::from((quant * 12.0) as i32) + 2.0) as f32;
        self.div = 1.0 / (steps + steps);
        self.mul = if rate > 0.5 { -steps / self.hold as f32 } else { -steps };
        self.out = 10f32.powf((out + out) - 1.0);
        if bend > 0.5 {
            self.neg = 10f32.powf((0.5 - bend) * 0.3);
            self.pos = self.neg;
        } else {
            self.neg = 10f32.powf((bend - 0.5) * 0.3);
            self.pos = 1.0;
        }
    }
}

impl Mda for Degrade {
    fn params(&self) -> usize {
        6
    }

    fn set(&mut self, i: usize, value: f32) {
        if put(&mut self.p, i, value) {
            self.resume();
        }
    }

    /// As in ARIA, the rate counts from the next parameter change on.
    fn prepare(&mut self, sr: f32) {
        self.sr = sr;
    }

    fn reset(&mut self) {
        (self.sum, self.held, self.f) = (0.0, 0.0, [0.0; 8]);
    }

    fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        let (mut sum, mut held, mut count, mut f) = (self.sum, self.held, self.count, self.f);
        for (a, b) in l.iter_mut().zip(r.iter_mut()) {
            sum = sum * self.mode + *a + *b;
            if self.hold == count {
                let q = ((sum * self.mul) as i32) as f32 * self.div;
                held = if q <= 0.0 {
                    let h = (-q).powf(self.neg);
                    if h <= self.clip { -h } else { -self.clip }
                } else {
                    q.powf(self.pos).min(self.clip)
                };
                (count, sum) = (1, 0.0);
            } else {
                count += 1;
            }
            let lp = self.lp;
            f[0] = f[0] * lp + held * self.out * self.gain;
            f[1] = f[1] * lp + f[0];
            f[2] = f[2] * lp + f[1];
            f[3] = f[3] * lp + f[2];
            f[4] = f[4] * lp + self.gain * f[3];
            f[5] = f[5] * lp + f[4];
            f[6] = f[6] * lp + f[5];
            f[7] = f[7] * lp + f[6];
            (*a, *b) = (f[7], f[7]);
        }
        if f[0].abs() >= 1.0e-10 {
            (self.sum, self.held, self.count, self.f) = (sum, held, count, f);
        } else {
            (self.sum, self.held, self.f) = (0.0, 0.0, [0.0; 8]);
        }
    }
}

/// mda's one-pole coefficient for a cutoff `hz` at `sr`.
fn filter_freq(hz: f32, sr: f32) -> f32 {
    let t = 2.0 - (hz / sr).cos() * 1.996_002_1;
    ((t * t - 1.598_338e-5).max(0.0).sqrt() - t) / -0.003_997_922
}

/// mda Combo: an amp and speaker model, mono (both channels summed) or stereo.
pub(crate) struct Combo {
    /// Model, drive, bias, output, stereo, high-pass frequency, high-pass resonance.
    p: [f32; 7],
    sr: f32,
    stereo: bool,
    soft: bool,
    gain: f32,
    lp: f32,
    hp: f32,
    taps: [usize; 2],
    tap_gains: [f32; 2],
    drive: f32,
    clip: f32,
    bias: f32,
    hpf: [f32; 2],
    hpf_state: [f32; 2],
    bufs: [Vec<f32>; 2],
    pos: usize,
    /// Per channel: four low-pass stages and the high-pass's state.
    f: [[f32; 5]; 2],
}

impl Combo {
    fn new() -> Combo {
        let mut m = Combo {
            p: [1.0, 0.5, 0.5, 0.5, 0.4, 0.0, 0.5],
            sr: BUILT_RATE,
            stereo: false,
            soft: false,
            gain: 0.0,
            lp: 0.0,
            hp: 0.0,
            taps: [0; 2],
            tap_gains: [0.0; 2],
            drive: 0.0,
            clip: 0.0,
            bias: 0.0,
            hpf: [0.0; 2],
            hpf_state: [0.0; 2],
            bufs: [vec![0.0; 1000], vec![0.0; 1000]],
            pos: 0,
            f: [[0.0; 5]; 2],
        };
        m.resume();
        m
    }

    fn resume(&mut self) {
        let [model, drive, bias, out, stereo, hpf, reso] = self.p;
        let sr = self.sr;
        self.stereo = stereo > 0.5;
        self.hp = filter_freq(16.175, sr);
        // Per model: gain, low-pass and high-pass cutoffs, tap gains, tap delays (sr / x).
        let (gain, lp, hp, gains, taps): (f32, f32, Option<f32>, [f32; 2], [f32; 2]) = match (model * 6.9) as i32 {
            0 => (0.5, 0.0, None, [0.0; 2], [0.0; 2]),
            1 => (0.53, 1746.9, Some(247.154), [0.0; 2], [0.0; 2]),
            2 => (1.1, 1_090.195_1, None, [-1.7, 0.82], [6546.0, 4315.0]),
            3 => (0.98, 896.095, None, [-0.53, 0.21], [7345.0, 1193.0]),
            4 => (0.96, 1_090.195_1, None, [-0.85, 0.41], [6546.0, 3315.0]),
            5 => (0.59, 1808.365, Some(296.973), [-0.29, 0.38], [982.0, 2402.0]),
            _ => (0.3, 1128.368, Some(247.154), [-0.96, 1.6], [356.0, 1263.0]),
        };
        self.gain = gain;
        self.lp = if lp > 0.0 { filter_freq(lp, sr) } else { 0.0 };
        if let Some(hz) = hp {
            self.hp = filter_freq(hz, sr);
        }
        self.tap_gains = gains;
        self.taps = taps.map(|x| if x > 0.0 { (sr / x) as i32 as usize } else { 0 });
        if (model * 6.9) as i32 == 0 {
            self.hpf_state = [0.0; 2];
        }
        if drive >= 0.5 {
            self.soft = false;
            self.drive = 1.0;
            self.clip = 11.7 - drive * 16.0;
            if drive > 0.7 {
                self.drive = 10f32.powf(drive * 7.0 - 4.9);
                self.clip = 0.5;
            }
        } else {
            self.soft = true;
            self.drive = 10f32.powf(2.0 - drive * 6.0);
            self.gain *= drive.powf(4.0) * 150.0 + 0.55;
        }
        let off = if drive <= 0.5 { 0.5 - drive } else { drive - 0.5 };
        self.bias = (bias * 1.2 - 0.6) / (off * 3.0 + 1.0);
        self.gain *= 10f32.powf((out + out) - 1.0);
        if self.stereo {
            self.gain += self.gain;
        }
        self.hpf = [hpf, 1.1 - reso];
        if hpf > 0.05 {
            self.drive *= self.drive * 0.1 + 1.0;
        }
    }

    /// Clips or softly saturates one frame.
    fn shape(&self, x: f32) -> f32 {
        if self.soft { x / (x.abs() + 1.0) } else { x.min(self.clip).max(-self.clip) }
    }
}

impl Mda for Combo {
    fn params(&self) -> usize {
        7
    }

    fn set(&mut self, i: usize, value: f32) {
        if put(&mut self.p, i, value) {
            self.resume();
        }
    }

    /// As in ARIA, the rate counts from the next parameter change on.
    fn prepare(&mut self, sr: f32) {
        self.sr = sr;
    }

    fn reset(&mut self) {
        self.bufs.iter_mut().for_each(|b| b.iter_mut().for_each(|x| *x = 0.0));
        (self.f, self.hpf_state) = ([[0.0; 5]; 2], [0.0; 2]);
    }

    fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        let (lp, hp, bias, drive) = (self.lp, self.hp, self.bias, self.drive);
        let k = 1.0 - lp;
        let g = self.gain * k * k * k * k;
        let [ga, gb] = self.tap_gains;
        let [ta, tb] = self.taps;
        let at = |buf: &Vec<f32>, k: usize| buf.get(k % 1000).copied().unwrap_or(0.0);
        let stage = |f: &mut [f32; 5], x: f32| {
            f[0] = f[0] * lp + x;
            f[1] = f[1] * lp + f[0];
            f[2] = f[2] * lp + f[1];
            f[3] = f[3] * lp + f[2];
            f[4] = (f[4] - f[3]) * hp + f[3];
            f[3] - f[4]
        };
        let mut i = self.pos;
        let [mut f0, mut f1] = self.f;
        if self.stereo {
            // ARIA's stereo path keeps one buffer slot for the whole block.
            for (a, b) in l.iter_mut().zip(r.iter_mut()) {
                let (x, y) = (self.shape((*a + bias) * drive), self.shape((bias + *b) * drive));
                let [bl, br] = &mut self.bufs;
                if let (Some(s), Some(t)) = (bl.get_mut(i), br.get_mut(i)) {
                    (*s, *t) = (x, y);
                }
                let [bl, br] = &self.bufs;
                *a = stage(&mut f0, (at(bl, ta + i) * ga + gb * at(bl, tb + i) + x) * g);
                *b = stage(&mut f1, (at(br, ta + i) * ga + gb * at(br, tb + i) + y) * g);
            }
        } else {
            let [freq, q] = self.hpf;
            let [mut h1, mut h2] = self.hpf_state;
            for (a, b) in l.iter_mut().zip(r.iter_mut()) {
                let x = (*b + *a + bias) * drive;
                h1 += (x + h2) * freq;
                h2 -= (q * h2 + h1) * freq;
                let x = self.shape(x + h2);
                if let Some(s) = self.bufs[0].get_mut(i) {
                    *s = x;
                }
                let buf = &self.bufs[0];
                let y = stage(&mut f0, (at(buf, tb + i) * gb + at(buf, ta + i) * ga + x) * g);
                i = if i == 0 { 999 } else { i - 1 };
                (*a, *b) = (y, y);
            }
            self.hpf_state = if h1.abs() < 1.0e-10 { [0.0; 2] } else { [h1, h2] };
        }
        self.pos = i;
        let flush = |f: [f32; 5]| if f[0].abs() >= 1.0e-10 { f } else { [0.0; 5] };
        self.f = [flush(f0), flush(f1)];
    }
}

/// mda Bandisto: three bands, each distorted on its own, mixed back.
pub(crate) struct Bandisto {
    /// Listen, low/mid, mid/high, low drive, mid drive, high drive, low, mid and high level, mode.
    p: [f32; 10],
    drive: [f32; 3],
    trim: [f32; 3],
    width: f32,
    valve: bool,
    /// Crossovers: in and out coefficients.
    x1: [f32; 2],
    x2: [f32; 2],
    f: [f32; 3],
}

impl Bandisto {
    fn new() -> Bandisto {
        let mut m = Bandisto {
            p: [1.0, 0.4, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.4],
            drive: [0.0; 3],
            trim: [0.0; 3],
            width: 0.0,
            valve: false,
            x1: [0.0; 2],
            x2: [0.0; 2],
            f: [0.0; 3],
        };
        m.resume();
        m
    }

    fn resume(&mut self) {
        let [listen, x1, x2, dl, dm, dh, ol, om, oh, mode] = self.p;
        self.drive = [dl, dm, dh].map(|d| 10f32.powf(d * 6.0 * d - 1.0));
        self.valve = (mode * 1.99) as i32 != 0;
        let trims = if self.valve { [0.5; 3] } else { [dl, dm, dh].map(|d| 10f32.powf(d.powf(3.0) * 4.0) * 0.3) };
        self.trim = [ol, om, oh].map(|o| 10f32.powf((o + o) - 1.0));
        self.trim.iter_mut().zip(trims).for_each(|(t, k)| *t *= k);
        self.width = 0.0;
        match (listen * 5.0) as i32 {
            0 => (self.trim[1], self.trim[2]) = (0.0, 0.0),
            1 => (self.trim[0], self.trim[2]) = (0.0, 0.0),
            2 => (self.trim[0], self.trim[1]) = (0.0, 0.0),
            _ => self.width = 0.5,
        }
        let a = 10f32.powf(x1 - 1.7);
        self.x1 = [a, 1.0 - a];
        let b = 10f32.powf(x2 - 1.05);
        self.x2 = [b, 1.0 - b];
    }
}

impl Mda for Bandisto {
    fn params(&self) -> usize {
        10
    }

    fn set(&mut self, i: usize, value: f32) {
        if put(&mut self.p, i, value) {
            self.resume();
        }
    }

    fn prepare(&mut self, _sr: f32) {}

    fn reset(&mut self) {
        self.f = [0.0; 3];
    }

    fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        let [mut f1, mut f2, mut f3] = self.f;
        let ([i1, o1], [i2, o2]) = (self.x1, self.x2);
        let [dl, dm, dh] = self.drive;
        let [tl, tm, th] = self.trim;
        for (a, b) in l.iter_mut().zip(r.iter_mut()) {
            let side = (*a - *b) * self.width;
            let mono = (f64::from(*b) + 2.0e-5) as f32 + *a;
            f2 = f2 * o2 + i2 * mono;
            let mut hi = mono - f2;
            f1 = f1 * o1 + i1 * f2;
            f3 = f3 * o1 + i1 * f1;
            let mut mid = f2 - f3;
            // In double, as ARIA's build has it.
            let soft = |x: f32, d: f32| (1.0 / (f64::from(x.abs() * d) + 1.0)) as f32;
            let (gl, gm, gh) = (soft(f3, dl), soft(mid, dm), soft(hi, dh));
            let lo = if !self.valve {
                hi *= gh;
                mid *= gm;
                gl * f3
            } else {
                if mid <= 0.0 {
                    mid *= gm;
                }
                if hi <= 0.0 {
                    hi *= gh;
                }
                if f3 <= 0.0 { gl * f3 } else { f3 }
            };
            let out = lo * tl + mid * tm + hi * th;
            *a = side + out;
            *b = out - side;
        }
        self.f = [f1, f2, f3];
    }
}

/// mda Leslie: a rotary speaker, a low rotor (amplitude) and a horn (doppler and amplitude).
pub(crate) struct Leslie {
    /// Mode (stop, slow, fast), low width, low throb, high width, high depth, high throb,
    /// crossover, output, speed, in the order of their parameters.
    p: [f32; 9],
    sr: f32,
    filo: f32,
    gain: f32,
    /// Horn and low rotor: speed now, where it heads, its lag.
    hspd: f32,
    hset: f32,
    hlag: f32,
    lspd: f32,
    lset: f32,
    llag: f32,
    hphi: f32,
    lphi: f32,
    hwid: f32,
    hdep: f32,
    hthr: f32,
    lwid: f32,
    lthr: f32,
    lp: [f32; 2],
    buf: Vec<f32>,
    hpos: i64,
    /// The speed the rotor speeds were last worked out from: ARIA reads it before a new one is
    /// stored, so a speed change takes effect with the next change of anything.
    speed: f32,
}

impl Leslie {
    fn new() -> Leslie {
        let mut m = Leslie {
            p: [0.66, 0.5, 0.6, 0.7, 0.6, 0.7, 0.48, 0.5, 0.5],
            sr: BUILT_RATE,
            filo: 0.0,
            gain: 0.0,
            hspd: 0.0,
            hset: 0.0,
            hlag: 0.0,
            lspd: 0.0,
            lset: 0.0,
            llag: 0.0,
            hphi: 1.6,
            lphi: 0.0,
            hwid: 0.0,
            hdep: 0.0,
            hthr: 0.0,
            lwid: 0.0,
            lthr: 0.0,
            lp: [0.0; 2],
            buf: vec![0.0; 256],
            hpos: 0,
            speed: 0.5,
        };
        m.resume();
        m
    }

    fn resume(&mut self) {
        let [mode, lwid, lthr, hwid, hdep, hthr, xover, out, _] = self.p;
        let inv = 1.0 / self.sr;
        let spd = (TWO_PI * inv + TWO_PI * inv) * self.speed;
        self.filo = 1.0 - 10f32.powf((2.27 - xover * 0.54) * xover - 1.92);
        // Horn and low rotor speeds and their lags, by mode.
        let (hset, hlag, lset, llag) = if mode >= 0.5 {
            (6.4, 0.09, 5.31, 0.14)
        } else if mode < 0.1 {
            (0.0, 0.1, 0.0, 0.12)
        } else {
            (0.66, 0.18, 0.49, 0.27)
        };
        self.hlag = 10f32.powf(-inv / hlag);
        self.llag = 10f32.powf(-inv / llag);
        self.hset = hset * spd;
        self.lset = spd * lset;
        let g = 10f32.powf((out + out) - 1.0);
        self.gain = g * 0.4;
        let g9 = g * 0.4 * 0.9;
        self.lwid = lwid * lwid;
        self.lthr = g9 * lthr * lthr;
        self.hwid = hwid * hwid;
        self.hdep = (hdep * hdep * self.sr) / 760.0;
        self.hthr = g9 * hthr * hthr;
    }
}

impl Mda for Leslie {
    fn params(&self) -> usize {
        9
    }

    fn set(&mut self, i: usize, value: f32) {
        self.speed = self.p[8];
        if put(&mut self.p, i, value) {
            self.resume();
        }
    }

    fn prepare(&mut self, sr: f32) {
        self.sr = sr;
        self.speed = self.p[8];
        self.resume();
    }

    fn reset(&mut self) {
        self.buf.iter_mut().for_each(|x| *x = 0.0);
    }

    fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        let (hs, hc) = self.hphi.sin_cos();
        let (ls, lc) = self.lphi.sin_cos();
        // The rotors' sines and cosines, stepped towards where they will be 32 frames on.
        let (mut chp, mut clp, mut shp, mut slp) = (hc * hc * hc, lc, hs, ls);
        let (mut dchp, mut dclp, mut dshp, mut dslp) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        let (mut lp1, mut lp2) = (self.lp[0], self.lp[1]);
        let mut k = 0u32;
        for (a, b) in l.iter_mut().zip(r.iter_mut()) {
            let x = *a + *b;
            if k == 0 {
                self.hspd = self.hspd * self.hlag + (1.0 - self.hlag) * self.hset;
                self.lspd = self.lspd * self.llag + (1.0 - self.llag) * self.lset;
                self.hphi += self.hspd * 32.0;
                self.lphi += self.lspd * 32.0;
                let (s1, c1) = (self.hspd * 32.0 + self.hphi).sin_cos();
                dchp = (c1 * c1 * c1 - chp) * 0.031_25;
                let (s2, c2) = (self.lspd * 32.0 + self.lphi).sin_cos();
                k = 32;
                dclp = (c2 - clp) * 0.031_25;
                dshp = (s1 - shp) * 0.031_25;
                dslp = (s2 - slp) * 0.031_25;
            } else {
                k -= 1;
            }
            lp1 = (lp1 - x) * self.filo + x;
            lp2 = (lp2 - lp1) * self.filo + lp1;
            let lo = (self.gain - clp * self.lthr) * lp2;
            let hi = (self.gain - self.hthr * chp) * (x - lp2);
            let dpos = if self.hpos < 1 {
                self.hpos = 200;
                200.0
            } else {
                self.hpos -= 1;
                self.hpos as f32
            };
            let d = (chp + 1.0) * self.hdep + dpos;
            let id = d as i32;
            let (cur, next) = if id < 200 {
                (id as i64, id as i64 + 1)
            } else {
                (if id == 200 { 200 } else { id as i64 - 201 }, id as i64 - 200)
            };
            if let Some(w) = usize::try_from(self.hpos).ok().and_then(|i| self.buf.get_mut(i)) {
                *w = hi;
            }
            let at = |i: i64| usize::try_from(i).ok().and_then(|i| self.buf.get(i)).copied().unwrap_or(0.0);
            let (c, n) = (at(cur), at(next));
            let h = (n - c) * (d - id as f32) + c + hi;
            let m = lo + h;
            let h = h * self.hwid * shp;
            let lo = slp * self.lwid * lo;
            *a = (h - lo) + m;
            *b = (lo - h) + m;
            chp += dchp;
            clp += dclp;
            shp += dshp;
            slp += dslp;
        }
        let since = 32.0 - k as f32;
        self.lphi = (self.lspd * since + self.lphi) % TWO_PI;
        self.hphi = (self.hspd * since + self.hphi) % TWO_PI;
        let flush = |z: f32| if z.abs() <= 1.0e-10 { 0.0 } else { z };
        self.lp = [flush(lp1), flush(lp2)];
    }
}

/// mda SubSynth: a sub-bass from the low end of the input: an octave divider, its inverse, or
/// an oscillator keyed by it.
pub(crate) struct SubSynth {
    /// Type, level, tune, dry, threshold, release.
    p: [f32; 6],
    kind: i32,
    fi: f32,
    fo: f32,
    wet: f32,
    dry: f32,
    thr: f32,
    rls: f32,
    dphi: f32,
    /// The octave divider's state and the phase it flips.
    dvd: f32,
    phs: f32,
    env: f32,
    osc: f32,
    f: [f32; 4],
}

impl SubSynth {
    fn new() -> SubSynth {
        let mut m = SubSynth {
            p: [0.0, 0.3, 0.6, 1.0, 0.6, 0.65],
            kind: 0,
            fi: 0.0,
            fo: 0.0,
            wet: 0.0,
            dry: 0.0,
            thr: 0.0,
            rls: 0.0,
            dphi: 0.0,
            dvd: 1.0,
            phs: 1.0,
            env: 0.0,
            osc: 0.0,
            f: [0.0; 4],
        };
        m.resume();
        m
    }

    fn resume(&mut self) {
        let [kind, level, tune, dry, thr, rls] = self.p;
        (self.dvd, self.phs) = (1.0, 1.0);
        self.kind = (kind * 3.5) as i32;
        (self.fi, self.fo) = if self.kind == 3 {
            (0.018, 0.982)
        } else {
            let fi = 10f64.powf(f64::from((tune + tune) - 3.0)) as f32;
            (fi, 1.0 - fi)
        };
        (self.wet, self.dry) = (level, dry);
        self.thr = 10f64.powf(f64::from(thr * 3.0 - 3.0)) as f32;
        self.rls = (1.0 - 10f64.powf(f64::from(-2.0 - rls * 3.0))) as f32;
        self.dphi = (10f64.powf(f64::from(tune * 1.5 - 2.5)) * 0.456_158_995_628_356_93) as f32;
    }
}

impl Mda for SubSynth {
    fn params(&self) -> usize {
        6
    }

    fn set(&mut self, i: usize, value: f32) {
        if put(&mut self.p, i, value) {
            self.resume();
        }
    }

    fn prepare(&mut self, _sr: f32) {}

    fn reset(&mut self) {
        (self.f, self.osc) = ([0.0; 4], 0.0);
    }

    fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        let [mut f1, mut f2, mut f3, mut f4] = self.f;
        let (fi, fo, thr) = (self.fi, self.fo, self.thr);
        for (a, b) in l.iter_mut().zip(r.iter_mut()) {
            f1 = f1 * fo + (*a + *b) * fi;
            f2 = f2 * fo + fi * f1;
            let mut sub = if f2 > thr {
                1.0
            } else if -thr <= f2 {
                0.0
            } else {
                -1.0
            };
            // The octave divider.
            if sub * self.dvd < 0.0 {
                self.dvd = -self.dvd;
                if self.dvd < 0.0 {
                    self.phs = -self.phs;
                }
            }
            match self.kind {
                1 => sub *= self.phs,
                2 => sub = self.phs * f2 + self.phs * f2,
                3 => {
                    self.env = if thr < f2 { 1.0 } else { self.env * self.rls };
                    sub = (f64::from(self.osc).sin() * f64::from(self.env)) as f32;
                    self.osc = (f64::from(self.osc + self.dphi) % 6.283_185_005_187_988) as f32;
                }
                _ => {}
            }
            f3 = f3 * fo + sub * fi;
            f4 = f4 * fo + fi * f3;
            let wet = self.wet * f4;
            *a = *a * self.dry + wet;
            *b = *b * self.dry + wet;
        }
        let flush = |z: f32| if z.abs() < 1.0e-10 { 0.0 } else { z };
        self.f = [flush(f1), flush(f2), flush(f3), flush(f4)];
    }
}

/// mda RezFilter: the two channels summed through a resonant low-pass whose cutoff follows the
/// input's level and an LFO (a sine, or a sample-and-hold below the middle); the same on both
/// sides. With a trigger level the level follows peaks at once.
pub(crate) struct RezFilter {
    /// Frequency, resonance, gain, envelope, attack, release, LFO, rate, trigger, maximum.
    p: [f32; 10],
    sr: f32,
    ff: f32,
    q: f32,
    g: f32,
    fmax: f32,
    fenv: f32,
    att: f32,
    rel: f32,
    flfo: f32,
    dphi: f32,
    tthr: f32,
    hold: bool,
    b: [f32; 2],
    env: f32,
    env2: f32,
    phi: f32,
    lfo: f32,
    attack: bool,
    triggered: bool,
    rng: Rng,
}

/// The 2π RezFilter's LFO rate uses.
#[allow(clippy::approx_constant)]
const ROUGH_TWO_PI: f32 = 6.2832;

impl RezFilter {
    fn new() -> RezFilter {
        let mut m = RezFilter {
            p: [0.33, 0.7, 0.5, 0.85, 0.0, 0.5, 0.7, 0.4, 0.0, 0.75],
            sr: BUILT_RATE,
            ff: 0.0,
            q: 0.0,
            g: 0.0,
            fmax: 0.0,
            fenv: 0.0,
            att: 0.0,
            rel: 0.0,
            flfo: 0.0,
            dphi: 0.0,
            tthr: 0.0,
            hold: false,
            b: [0.0; 2],
            env: 0.0,
            env2: 0.0,
            phi: 0.0,
            lfo: 0.0,
            attack: false,
            triggered: false,
            rng: Rng::new(1),
        };
        m.resume();
        m
    }

    fn resume(&mut self) {
        let [f, q, g, fenv, att, rel, lfo, rate, trigger, max] = self.p;
        self.ff = f * 1.5 * f - 0.15;
        self.q = q.powf(0.3) * 0.99;
        self.g = 10f32.powf((g + g) - 1.0) * 0.5;
        self.fmax = (q * 0.3 + 0.99).min(max * 1.3);
        let e = 0.5 - fenv;
        self.fenv = if fenv <= 0.5 { -((e + e) * e) } else { (e + e) * e };
        self.att = 10f32.powf(-0.01 - att * 4.0);
        self.rel = 1.0 - 10f32.powf(-2.0 - rel * 4.0);
        let l = lfo - 0.5;
        self.flfo = l * (l + l);
        self.dphi = (10f32.powf(rate * 3.0 - 1.5) * ROUGH_TWO_PI) / self.sr;
        self.hold = lfo < 0.5;
        if self.hold {
            self.dphi *= 0.15915;
            self.flfo *= 0.001;
        }
        self.tthr = if trigger < 0.1 { 0.0 } else { trigger * 3.0 * trigger };
    }
}

impl Mda for RezFilter {
    fn params(&self) -> usize {
        10
    }

    fn set(&mut self, i: usize, value: f32) {
        if put(&mut self.p, i, value) {
            self.resume();
        }
    }

    /// As in ARIA, the LFO rate counts from the next parameter change on.
    fn prepare(&mut self, sr: f32) {
        self.sr = sr;
    }

    fn reset(&mut self) {
        self.b = [0.0; 2];
    }

    fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        let [mut b0, mut b1] = self.b;
        let (mut e, mut e2, mut ph, mut bl) = (self.env, self.env2, self.phi, self.lfo);
        let (q, fm, at, re, th) = (self.q, self.fmax, self.att, self.rel, self.tthr);
        for (a, b) in l.iter_mut().zip(r.iter_mut()) {
            let x = *a + *b;
            let i = x.abs();
            if th == 0.0 {
                e = if e < i { e + (i - e) * at } else { e * re };
            } else {
                e = if e < i { i } else { e * re };
                if th < e {
                    if !self.triggered {
                        self.attack = true;
                        if self.hold {
                            ph = 2.0;
                        }
                    }
                    self.triggered = true;
                } else {
                    self.triggered = false;
                }
                if self.attack {
                    e2 += (1.0 - e2) * at;
                    self.attack = e2 <= 0.999;
                } else {
                    e2 *= re;
                }
            }
            if !self.hold {
                bl = ph.sin() * self.flfo;
            } else if ph > 1.0 {
                ph = 0.0;
                bl = ((self.rng.next() % 2000) as i32 - 1000) as f32 * self.flfo;
            }
            ph += self.dphi;
            let f = self.fenv * e + self.ff + bl;
            let i = if f < 0.0 { 0.0 } else { f.min(fm) };
            let tmp = ((i * 1.1 + 1.0) * i + 1.0) * q;
            b0 += ((x * self.g - b0) + (tmp + q) * (b0 - b1)) * i;
            b1 += i * (b0 - b1);
            // Sforzando's own build runs to infinity at high resonance and maximum: here it
            // restarts.
            if !(b0.is_finite() && b1.is_finite()) {
                (b0, b1) = (0.0, 0.0);
            }
            (*a, *b) = (b1, b1);
        }
        self.b = if b0.abs() >= 1.0e-10 { [b0, b1] } else { [0.0; 2] };
        (self.env, self.env2, self.lfo) = (e, e2, bl);
        self.phi = ph % TWO_PI;
    }
}

/// mda Dither: each channel cut to a word length, with triangular dither, high-passed dither or
/// noise shaping first; "zoom" cuts to 6 bits at a lower level, to hear it.
pub(crate) struct Dither {
    /// Word length, dither type, dither level, DC trim, zoom.
    p: [f32; 5],
    wlen: f32,
    gain: f32,
    offs: f32,
    dith: f32,
    shaping: f32,
    /// Each channel's last two errors.
    sh: [f32; 4],
    /// The last random values, left and right.
    r: [i64; 2],
    rng: Rng,
}

impl Dither {
    fn new() -> Dither {
        let mut m = Dither {
            p: [0.5, 0.88, 0.5, 0.5, 0.0],
            wlen: 0.0,
            gain: 0.0,
            offs: 0.0,
            dith: 0.0,
            shaping: 0.0,
            sh: [0.0; 4],
            r: [0; 2],
            rng: Rng::new(1),
        };
        m.resume();
        m
    }

    fn resume(&mut self) {
        let [bits, kind, level, trim, zoom] = self.p;
        let bits = (bits * 8.9).floor();
        let bits = bits + bits + 8.0;
        let scale = if zoom <= 0.1 {
            (self.wlen, self.gain) = (2f32.powf(bits - 1.0), 1.0);
            self.wlen * 32767.0
        } else {
            (self.wlen, self.gain) = (32.0, (1.0 - zoom) * (1.0 - zoom));
            1_048_544.0
        };
        self.offs = (trim * 4.0 - 1.5) / self.wlen;
        let mode = (f64::from(kind) * 3.9) as i64;
        self.dith = if mode == 0 { 0.0 } else { (level + level) / scale };
        self.shaping = if mode == 3 { 0.5 } else { 0.0 };
    }
}

impl Mda for Dither {
    fn params(&self) -> usize {
        5
    }

    fn set(&mut self, i: usize, value: f32) {
        if put(&mut self.p, i, value) {
            self.resume();
        }
    }

    fn prepare(&mut self, _sr: f32) {}

    /// As in ARIA, the noise shaping keeps its errors.
    fn reset(&mut self) {}

    fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        let (w, step) = (self.wlen, 1.0 / self.wlen);
        let triangular = (self.p[1] * 3.9) as i64 == 1;
        let [mut s1, mut s2, mut s3, mut s4] = self.sh;
        let [mut r1, mut r2] = self.r;
        let cut = |x: f32| {
            let x = if x < 0.0 { x - step } else { x };
            (x * w) as i64 as f32 * step
        };
        for (a, b) in l.iter_mut().zip(r.iter_mut()) {
            let (mut r3, mut r4) = (r1, r2);
            if triangular {
                let n = self.rng.next();
                (r3, r4) = (i64::from((n & 0x7f) << 8), i64::from(n & 0x7fff));
            }
            let n = self.rng.next();
            (r1, r2) = (i64::from(n & 0x7fff), i64::from((n & 0x7f) << 8));
            let sl = ((s1 + s1) - s2) * self.shaping + *a * self.gain;
            let sr = ((s3 + s3) - s4) * self.shaping + *b * self.gain;
            let ol = cut((r1 - r3) as f32 * self.dith + self.offs + sl);
            let or = cut((r2 - r4) as f32 * self.dith + self.offs + sr);
            (s2, s4) = (s1, s3);
            (s1, s3) = (sl - ol, sr - or);
            (*a, *b) = (ol, or);
        }
        (self.sh, self.r) = ([s1, s2, s3, s4], [r1, r2]);
    }
}
