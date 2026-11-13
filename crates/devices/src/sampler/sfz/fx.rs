//! `<effect>` sections: the plug-ins Sforzando runs on an instrument's output, after its own
//! volume and pan. An effect's parameters are the controllers from `param_offset` up (CC
//! `param_offset + i` is parameter `i`, its value /127); they reach it once per block, before
//! it runs, and the file's `set_ccN` values reach it at load.
//!
//! Plogue's Saturation is read from Sforzando 1.982's `Saturation.so`, the MDA set ([`super::mda`])
//! from its `MDAPlugins.so`, and checked against it (`docs/instruments/sfz.md`).

use super::mda::{self, Mda};

/// An `<effect>` as the file gives it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct EffectDef {
    pub kind: Kind,
    pub param_offset: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// `com.Plogue.Saturation` (4 parameters) and `.Basic` (the drive only).
    Saturation { basic: bool },
    /// One of [`mda::NAMES`].
    Mda(u8),
}

impl Kind {
    /// The plug-in a `type` names; `None` for those ARIA would not find either.
    pub(crate) fn of(name: &str) -> Option<Kind> {
        Some(match name.trim() {
            "com.Plogue.Saturation.Basic" => Kind::Saturation { basic: true },
            "com.Plogue.Saturation" => Kind::Saturation { basic: false },
            other => Kind::Mda(mda::NAMES.iter().position(|n| *n == other)? as u8),
        })
    }
}

/// A running effect.
pub(crate) enum Effect {
    Saturation(Box<Saturation>),
    Mda(Box<dyn Mda>),
    /// A plug-in that could not be made: it plays nothing, as ARIA skips it.
    None,
}

impl Effect {
    pub(crate) fn new(def: &EffectDef) -> Effect {
        match def.kind {
            Kind::Saturation { basic } => Effect::Saturation(Box::new(Saturation::new(basic))),
            Kind::Mda(k) => mda::new(k).map_or(Effect::None, Effect::Mda),
        }
    }

    /// How many parameters it takes.
    pub(crate) fn params(&self) -> usize {
        match self {
            Effect::Saturation(s) => s.params,
            Effect::Mda(m) => m.params(),
            Effect::None => 0,
        }
    }

    /// Sets parameter `i` to `value` (0..1).
    pub(crate) fn set(&mut self, i: usize, value: f32) {
        match self {
            Effect::Saturation(s) => s.set(i, value),
            Effect::Mda(m) => m.set(i, value),
            Effect::None => {}
        }
    }

    /// Sizes the work buffers (not real-time), then [`Effect::reset`].
    pub(crate) fn prepare(&mut self, sr: f32, max_block: usize) {
        match self {
            Effect::Saturation(s) => s.prepare(sr, max_block),
            Effect::Mda(m) => m.prepare(sr),
            Effect::None => {}
        }
    }

    /// Clears its sound, keeping its parameters.
    pub(crate) fn reset(&mut self) {
        match self {
            Effect::Saturation(s) => s.reset(),
            Effect::Mda(m) => m.reset(),
            Effect::None => {}
        }
    }

    pub(crate) fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        match self {
            Effect::Saturation(s) => s.process(l, r),
            Effect::Mda(m) => m.process(l, r),
            Effect::None => {}
        }
    }
}

/// Denormal guard the resamplers add and take away again.
const TINY: f32 = 1.0e-20;
/// Largest oversampling: 16 times.
const MAX_FACTOR: usize = 16;

/// Plogue's half-band all-pass coefficients (in pairs: path A, path B), by filter set:
/// O(4) 53 dB 0.05, O(4) 70 dB 0.1, O(6) 51 dB 0.01, O(6) 80 dB 0.05, O(8) 69 dB 0.01,
/// O(8) 106 dB 0.05, O(10) 86 dB 0.01, O(10) 133 dB 0.05, O(12) 104 dB 0.01, O(12) 150 dB 0.05.
const HALFBANDS: [&[f64]; 10] = [
    &[0.12073211751675449, 0.3903621872345006, 0.663202022419399, 0.890786832653497],
    &[0.07986642623635751, 0.28382934487410993, 0.5453536510711322, 0.8344118914807379],
    &[
        0.1271414136264853,
        0.40056789819445626,
        0.6528245886369117,
        0.8204163891923343,
        0.9176942834328115,
        0.9763114515836773,
    ],
    &[
        0.06029739095712437,
        0.21597144456092948,
        0.4125907203610563,
        0.6043586264658363,
        0.7727156537429234,
        0.9238861386532906,
    ],
    &[
        0.07711507983241622,
        0.2659685265210946,
        0.4820706250610472,
        0.6651041532634957,
        0.7968204713315797,
        0.8841015085506159,
        0.9412514277740471,
        0.9820054141886075,
    ],
    &[
        0.03583278843106211,
        0.1340901419430669,
        0.2720401433964576,
        0.4243248712718685,
        0.5720571972357003,
        0.7062921421386394,
        0.827124761997324,
        0.9415030941737551,
    ],
    &[
        0.051457617441190984,
        0.18621906251989334,
        0.35978656070567017,
        0.529951372847964,
        0.6725475931034693,
        0.7810257527489514,
        0.8590884928249939,
        0.9141815687605308,
        0.9540209867860787,
        0.985475023014907,
    ],
    &[
        0.02366831419883467,
        0.09056555904993387,
        0.18989476227180174,
        0.3078575723749043,
        0.43157318062118555,
        0.5516782402507934,
        0.6632020224193995,
        0.7652146863779808,
        0.860015542499582,
        0.9524772837866754,
    ],
    &[
        0.036681502163648017,
        0.13654762463195771,
        0.2746317593794541,
        0.42313861743656667,
        0.5610989697879195,
        0.6775400499741616,
        0.769741833862266,
        0.839889624849638,
        0.8922608180038789,
        0.9315419599631839,
        0.962094548378084,
        0.9878163707328971,
    ],
    &[
        0.01677466677723562,
        0.06501319274445962,
        0.13902148819717805,
        0.23094129990840923,
        0.3325011117394731,
        0.4364942348420355,
        0.53766105314488,
        0.6329609551399348,
        0.7214184024215805,
        0.8037808679411123,
        0.8821858402078155,
        0.9599687404800694,
    ],
];

/// One first-order all-pass of a half-band path, as Plogue computes it: in double, kept in
/// float. `x1`, `y1`: the last input and output.
#[inline]
fn allpass(c: f64, x: f32, x1: f32, y1: f32) -> f32 {
    (f64::from(x - y1) * c + f64::from(x1)) as f32
}

/// A two-path polyphase half-band, up or down by two: up to six all-pass stages per path.
#[derive(Clone, Copy, Default)]
struct Halfband {
    /// Last inputs: the one input when upsampling; even and odd when downsampling.
    x: [f32; 2],
    /// Last output of each stage, paths A and B.
    y: [[f32; 2]; 6],
}

impl Halfband {
    /// Two frames out per frame in.
    fn up(&mut self, c: &[f64], input: &[f32], out: &mut [f32]) {
        for (x, o) in input.iter().zip(out.as_chunks_mut::<2>().0) {
            let x = x + TINY;
            let ([mut a, mut b], [mut a1, mut b1]) = ([x; 2], [self.x[0]; 2]);
            for (y, [ka, kb]) in self.y.iter_mut().zip(c.as_chunks::<2>().0) {
                let (ya, yb) = (allpass(*ka, a, a1, y[0]), allpass(*kb, b, b1, y[1]));
                (a1, b1) = (y[0], y[1]);
                *y = [ya, yb];
                (a, b) = (ya, yb);
            }
            self.x[0] = x;
            o[0] = a - TINY;
            o[1] = b - TINY;
        }
    }

    /// One frame out per two in: the even path plus the odd one a frame late, halved.
    fn down(&mut self, c: &[f64], input: &[f32], out: &mut [f32]) {
        let last = (c.len() / 2).max(1) - 1;
        for ([even, odd], o) in input.as_chunks::<2>().0.iter().zip(out.iter_mut()) {
            let late = self.y.get(last).map_or(0.0, |y| y[1]);
            let (mut a, mut b) = (even + TINY, odd + TINY);
            let (mut a1, mut b1) = (self.x[0], self.x[1]);
            self.x = [a, b];
            for (y, [ka, kb]) in self.y.iter_mut().zip(c.as_chunks::<2>().0) {
                let (ya, yb) = (allpass(*ka, a, a1, y[0]), allpass(*kb, b, b1, y[1]));
                (a1, b1) = (y[0], y[1]);
                *y = [ya, yb];
                (a, b) = (ya, yb);
            }
            *o = (a + late) * 0.5 - TINY;
        }
    }
}

/// A curve sampled at 129 points over −1..1, read between them; ±1 and beyond hold the ends.
struct Table([(f32, f32); 129]);

impl Table {
    fn new(f: fn(f64) -> f64) -> Table {
        let mut t = [(0.0f32, 0.0f32); 129];
        for (i, p) in t.iter_mut().enumerate() {
            let x = i as f64 / 128.0;
            p.0 = f(x + x - 1.0) as f32;
        }
        for i in 0..128 {
            let next = t.get(i + 1).map_or(0.0, |p| p.0);
            if let Some(p) = t.get_mut(i) {
                p.1 = next - p.0;
            }
        }
        Table(t)
    }

    #[inline]
    fn at(&self, x: f32) -> f32 {
        if x <= -1.0 {
            return self.0[0].0;
        } else if x >= 1.0 || x.is_nan() {
            return self.0[128].0;
        }
        let d = (f64::from(x) + 1.0) * 64.0;
        let i = d as i32;
        let (v, slope) = self.0.get(i as usize).copied().unwrap_or_default();
        (d - f64::from(i)) as f32 * slope + v
    }
}

/// Saturation's curve: 2v up to 1/3, a parabola to ±1 at 2/3, then flat.
fn soft_clip(v: f64) -> f64 {
    let a = v.abs();
    if a < 1.0 / 3.0 {
        return v + v;
    }
    let y = if a <= 2.0 / 3.0 {
        let d = 2.0 - a * 3.0;
        (3.0 - d * d) * (1.0 / 3.0)
    } else {
        1.0
    };
    if v <= 0.0 { -y } else { y }
}

/// Its second curve (parameter 3): v³.
fn cube(v: f64) -> f64 {
    v * v * v
}

/// The "2x + LPF" mode's low-pass: 21 taps, a Hamming-windowed sinc at 0.05 of the doubled rate,
/// normalized to unity at DC.
fn split_fir() -> [f32; 21] {
    const FC: f64 = 0.05;
    let mut h = [0.0f32; 21];
    let mut sum = 0.0f64;
    for (i, tap) in h.iter_mut().enumerate() {
        let n = i as f64 - 10.0;
        *tap = if n == 0.0 {
            FC as f32
        } else {
            let w = (n * std::f64::consts::TAU / 21.0).cos() * 0.46 + 0.54;
            let arg = n * (FC * std::f64::consts::PI);
            (w * (arg.sin() / arg) * FC) as f32
        };
        sum += f64::from(*tap);
    }
    h.map(|t| (f64::from(t) / sum) as f32)
}

/// `out = input × gain`, the gain moving by `inc` per frame, kept in four interleaved float
/// accumulators as Plogue's loop keeps it.
fn ramp(gain: f32, inc: f32, input: &[f32], out: &mut [f32]) {
    let step = inc * 4.0;
    let mut g = [gain, gain + inc, inc + inc + gain, inc * 3.0 + gain];
    for (i, o) in input.chunks(4).zip(out.chunks_mut(4)) {
        for ((x, y), g) in i.iter().zip(o.iter_mut()).zip(g.iter_mut()) {
            *y = x * *g;
            *g += step;
        }
    }
}

/// `wet × w + dry × d`, both gains moving, as [`ramp`].
fn mix(w: (f32, f32), d: (f32, f32), wet: &mut [f32], dry: &[f32]) {
    let (sw, sd) = (w.1 * 4.0, d.1 * 4.0);
    let mut gw = [w.0, w.0 + w.1, w.1 + w.1 + w.0, w.1 * 3.0 + w.0];
    let mut gd = [d.0, d.0 + d.1, d.1 + d.1 + d.0, d.1 * 3.0 + d.0];
    for (o, i) in wet.chunks_mut(4).zip(dry.chunks(4)) {
        for (k, (y, x)) in o.iter_mut().zip(i).enumerate() {
            if let (Some(a), Some(b)) = (gw.get_mut(k), gd.get_mut(k)) {
                *y = *y * *a + *x * *b;
                *a += sw;
                *b += sd;
            }
        }
    }
}

/// One channel's Saturation: its own copy of the settings, gains and filters.
struct Channel {
    /// Drive, percent, and the one the gains were last aimed at.
    drive: f32,
    aimed: f32,
    /// Curve asked for and in use.
    kind: u32,
    kind_now: u32,
    /// Curve 0: the gain before it. Curve 1: the wet and dry gains.
    gain: [f32; 2],
    /// Oversampling mode and filter set asked for, and in use.
    mode: usize,
    mode_now: Option<usize>,
    set: usize,
    set_now: Option<usize>,
    up: [Halfband; 4],
    down: [Halfband; 4],
    /// "2x + LPF": the 20 last inputs of the low-pass.
    hist: [f32; 20],
}

impl Channel {
    fn new() -> Channel {
        Channel {
            drive: 0.0,
            aimed: 0.0,
            kind: 0,
            kind_now: 0,
            gain: [1.0 / 3.0, 1.0],
            mode: 2,
            mode_now: None,
            set: 0,
            set_now: None,
            up: [Halfband::default(); 4],
            down: [Halfband::default(); 4],
            hist: [0.0; 20],
        }
    }

    /// The gains a curve takes at drive `p` (percent).
    fn gains(kind: u32, p: f32) -> [f32; 2] {
        if kind == 0 {
            let t = (f64::from(p) * 2.3 - f64::from(p * p) * 0.013) as f32;
            [(f64::from(t) * 0.01 + 1.0 / 3.0) as f32, 1.0]
        } else {
            let w = (f64::from(p) * 0.01) as f32;
            [w, (f64::from(1.0 - w) * (2.0 / 3.0)) as f32]
        }
    }
}

/// Bypass crossfades: drive 0 fades the effect out over 6 ms and stops it; any other drive
/// fades it back in.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Bypass {
    On,
    FadingOut,
    FadingIn,
    Off,
}

pub(crate) struct Saturation {
    params: usize,
    /// Parameters as last set, 0..1.
    values: [f32; 4],
    channels: [Channel; 2],
    bypass: Bypass,
    pos: usize,
    /// sin(i/len · 90°), len = 6 ms.
    fade: Vec<f32>,
    soft: Table,
    cube: Table,
    fir: [f32; 21],
    /// Work buffers: two at the highest rate, the low-pass's delayed input, the dry block.
    a: Vec<f32>,
    b: Vec<f32>,
    c: Vec<f32>,
    dry: Vec<f32>,
}

impl Saturation {
    fn new(basic: bool) -> Saturation {
        Saturation {
            params: if basic { 1 } else { 4 },
            // Plogue's defaults: no drive, "2x + LPF" (1/3 of six modes), the first filter set.
            values: [0.0, 1.0 / 3.0, 0.0, 0.0],
            channels: [Channel::new(), Channel::new()],
            bypass: Bypass::Off,
            pos: 0,
            fade: Vec::new(),
            soft: Table::new(soft_clip),
            cube: Table::new(cube),
            fir: split_fir(),
            a: Vec::new(),
            b: Vec::new(),
            c: Vec::new(),
            dry: Vec::new(),
        }
    }

    fn prepare(&mut self, sr: f32, max_block: usize) {
        let len = (f64::from(sr) * 0.006) as usize;
        self.fade =
            (0..len).map(|i| (i as f64 * (1.0 / len as f64) * std::f64::consts::FRAC_PI_2).sin() as f32).collect();
        let n = max_block * MAX_FACTOR;
        (self.a, self.b, self.c, self.dry) = (vec![0.0; n], vec![0.0; n], vec![0.0; n], vec![0.0; max_block]);
        self.reset();
    }

    /// As just loaded, bypassed, then given its parameters again.
    fn reset(&mut self) {
        let values = std::mem::replace(&mut self.values, Saturation::new(true).values);
        (self.channels, self.bypass, self.pos) = ([Channel::new(), Channel::new()], Bypass::Off, 0);
        for (i, v) in values.iter().enumerate() {
            self.set(i, *v);
        }
    }

    fn set(&mut self, i: usize, value: f32) {
        if i >= self.params {
            return;
        }
        let old = self.values.get(i).copied().unwrap_or(0.0);
        if let Some(v) = self.values.get_mut(i) {
            *v = value;
        }
        let v = if value.is_finite() { value } else { 0.0 };
        match i {
            0 => {
                if v == 0.0 && old != 0.0 {
                    (self.bypass, self.pos) = (Bypass::FadingOut, 0);
                } else if old == 0.0 && v != 0.0 {
                    (self.bypass, self.pos) = (Bypass::FadingIn, 0);
                }
                self.channels.iter_mut().for_each(|c| c.drive = v * 100.0);
            }
            1 => self.channels.iter_mut().for_each(|c| c.mode = ((v * 6.0) as i32).clamp(0, 5) as usize),
            2 => self.channels.iter_mut().for_each(|c| c.set = ((v * 10.0) as i32).clamp(0, 9) as usize),
            _ => self.channels.iter_mut().for_each(|c| c.kind = u32::from(v >= 1.0)),
        }
    }

    fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        let n = l.len().min(r.len()).min(self.dry.len());
        let (l, r) = (&mut l[..n], &mut r[..n]);
        if self.bypass == Bypass::Off {
            return;
        }
        let len = self.fade.len();
        let fading = self.bypass != Bypass::On;
        for (ch, x) in [l, r].into_iter().enumerate() {
            let Some(dry) = self.dry.get_mut(..n) else { return };
            dry.copy_from_slice(x);
            if let Some(c) = self.channels.get_mut(ch) {
                run(c, (&self.soft, &self.cube), &self.fir, x, (&mut self.a, &mut self.b, &mut self.c));
            }
            if fading {
                let ramp = len.saturating_sub(self.pos).min(n);
                let fade = self.fade.get(self.pos..).unwrap_or_default();
                for (i, (y, d)) in x.iter_mut().zip(dry.iter()).enumerate() {
                    let f = fade.get(i).copied().filter(|_| i < ramp);
                    *y = match (self.bypass, f) {
                        (Bypass::FadingOut, Some(f)) => f * d + (1.0 - f) * *y,
                        (Bypass::FadingOut, None) => *d,
                        (_, Some(f)) => d * (1.0 - f) + *y * f,
                        _ => *y,
                    };
                }
            }
        }
        if fading {
            self.pos += n;
            if len < self.pos {
                self.bypass = if self.bypass == Bypass::FadingOut { Bypass::Off } else { Bypass::On };
                self.pos = 0;
            }
        }
    }
}

/// One block of one channel, in place: up to the oversampled rate, gain and curve, back down.
fn run(
    c: &mut Channel,
    curves: (&Table, &Table),
    fir: &[f32; 21],
    x: &mut [f32],
    buf: (&mut [f32], &mut [f32], &mut [f32]),
) {
    let n = x.len();
    if c.set_now != Some(c.set) || c.mode_now != Some(c.mode) {
        (c.set_now, c.mode_now) = (Some(c.set), Some(c.mode));
        (c.up, c.down) = ([Halfband::default(); 4], [Halfband::default(); 4]);
    }
    // A new curve takes its gains at once; a new drive glides to them across the block.
    if c.kind != c.kind_now {
        c.gain = Channel::gains(c.kind, c.drive);
        c.kind_now = c.kind;
    }
    let from = c.gain;
    let aim = if c.drive == c.aimed { from } else { Channel::gains(c.kind, c.drive) };
    c.aimed = c.drive;
    c.gain = aim;
    let factor = match c.mode {
        0 => 1,
        1 | 2 => 2,
        m => 1usize << (m - 1).min(4),
    };
    let k = 1.0 / factor as f32;
    let inc = [(aim[0] - from[0]) / n as f32 * k, (aim[1] - from[1]) / n as f32 * k];
    let stages = factor.trailing_zeros() as usize;
    let coefs = HALFBANDS.get(c.set).copied().unwrap_or_default();
    let (Some(hi), Some(tmp), Some(late)) =
        (buf.0.get_mut(..n * factor), buf.1.get_mut(..n * factor), buf.2.get_mut(..n * factor))
    else {
        return;
    };
    // Up, doubling each stage: `hi` ends up holding the oversampled block.
    let mut len = n;
    match c.up.first_mut() {
        Some(up) if stages > 0 => {
            up.up(coefs, x, &mut hi[..2 * n]);
            len = 2 * n;
            for up in c.up.iter_mut().take(stages).skip(1) {
                tmp[..len].copy_from_slice(&hi[..len]);
                up.up(coefs, &tmp[..len], &mut hi[..2 * len]);
                len *= 2;
            }
        }
        _ => hi.copy_from_slice(x),
    }
    let (soft, cube) = curves;
    if c.kind == 0 {
        ramp(from[0], inc[0], hi, tmp);
        if c.mode == 2 {
            // Only the band under the low-pass saturates; the rest passes, delayed to match.
            for ((y, u), d) in hi.iter_mut().zip(tmp.iter()).zip(late.iter_mut()) {
                let mut lp = fir[20] * c.hist[19] + *u * fir[0];
                for (h, t) in c.hist.iter().zip(&fir[1..20]) {
                    lp += h * t;
                }
                *d = c.hist[9];
                c.hist.copy_within(..19, 1);
                c.hist[0] = *u;
                *y = (soft.at(lp) - lp) + *d;
            }
        } else {
            hi.iter_mut().zip(tmp.iter()).for_each(|(y, u)| *y = soft.at(*u));
        }
    } else {
        tmp.iter_mut().zip(hi.iter()).for_each(|(y, u)| *y = cube.at(*u));
        mix((from[0], inc[0]), (from[1], inc[1]), tmp, hi);
        hi.copy_from_slice(tmp);
    }
    // Down again.
    if stages == 0 {
        x.copy_from_slice(hi);
        return;
    }
    for down in c.down.iter_mut().take(stages).skip(1).rev() {
        down.down(coefs, &hi[..len], &mut tmp[..len / 2]);
        len /= 2;
        hi[..len].copy_from_slice(&tmp[..len]);
    }
    if let Some(down) = c.down.first_mut() {
        down.down(coefs, &hi[..len], x);
    }
}
