//! The convolution effect: impulse response files, convolved without latency by a uniformly
//! partitioned convolution (JUCE's algorithm). The disk thread loads the file and builds the
//! engine; the audio thread only swaps it in, through a lock it never waits on.

use crate::sampler::disk::{Loaded, SampleFile, Tend};
use rustfft::num_complex::Complex;
use rustfft::{Fft, FftPlanner};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

/// Frames per partition.
const BLOCK: usize = 1024;
/// Longest impulse response, seconds.
const MAX_SECONDS: f32 = 20.0;
/// The plug-in's wet level: a quarter of the plain convolution.
const WET: f32 = 0.25;

type C = Complex<f32>;

/// Where a convolution effect and the disk thread meet.
#[derive(Default)]
pub(crate) struct IrSlot {
    /// Wanted: the sample rate's bits << 32 | pool file index + 1; 0 for none.
    want: AtomicU64,
    /// What the last engine was built for.
    built: AtomicU64,
    swap: Mutex<Swap>,
}

#[derive(Default)]
struct Swap {
    /// Built, waiting for the audio thread.
    incoming: Option<Box<Engine>>,
    /// Swapped out by the audio thread, for the disk thread to free.
    retired: Option<Box<Engine>>,
}

fn lock(m: &Mutex<Swap>) -> std::sync::MutexGuard<'_, Swap> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The disk thread's part: frees retired engines and builds the wanted one once its file is in.
/// True when it built one.
impl Tend for IrSlot {
    fn tend(&self, files: &[Arc<SampleFile>]) -> bool {
        tend(self, files)
    }
}

pub(crate) fn tend(slot: &IrSlot, files: &[Arc<SampleFile>]) -> bool {
    let old = lock(&slot.swap).retired.take();
    drop(old);
    let want = slot.want.load(Ordering::Acquire);
    if want == slot.built.load(Ordering::Relaxed) {
        return false;
    }
    let file = (want & 0xFFFF_FFFF) as usize;
    let sr = f32::from_bits((want >> 32) as u32);
    let engine = match file.checked_sub(1).and_then(|i| files.get(i)) {
        Some(f) => match f.data.get() {
            Some(Ok(d)) => Engine::build(d, sr).map(Box::new),
            Some(Err(_)) => None,
            None => return false,
        },
        None => None,
    };
    let stale = engine.and_then(|e| lock(&slot.swap).incoming.replace(e));
    drop(stale);
    slot.built.store(want, Ordering::Release);
    true
}

/// The audio thread's part of a convolution effect.
pub(crate) struct Convolver {
    slot: Arc<IrSlot>,
    engine: Option<Box<Engine>>,
    file: u32,
    sr: f32,
}

impl Convolver {
    pub(crate) fn new(slot: Arc<IrSlot>) -> Convolver {
        // A new effect (the instrument prepared again) gets an engine of its own.
        slot.built.store(0, Ordering::Release);
        Convolver { slot, engine: None, file: 0, sr: 0.0 }
    }

    fn ask(&self) {
        let want = if self.file == 0 || self.sr <= 0.0 {
            0
        } else {
            u64::from(self.sr.to_bits()) << 32 | u64::from(self.file)
        };
        self.slot.want.store(want, Ordering::Release);
    }

    /// Uses pool file `file` (index + 1; 0 for none) as the impulse response.
    pub(crate) fn select(&mut self, file: u32, sr: f32) {
        self.file = file;
        self.sr = sr;
        self.ask();
    }

    pub(crate) fn select_rate(&mut self, sr: f32) {
        if sr != self.sr {
            self.sr = sr;
            self.ask();
        }
    }

    pub(crate) fn reset(&mut self) {
        if let Some(e) = &mut self.engine {
            e.reset();
        }
    }

    /// Mixes `mix` of the convolved signal into the dry one.
    pub(crate) fn process(&mut self, l: &mut [f32], r: &mut [f32], mix: f32) {
        if let Ok(mut s) = self.slot.swap.try_lock()
            && s.retired.is_none()
            && let Some(e) = s.incoming.take()
        {
            s.retired = self.engine.replace(e);
        }
        match &mut self.engine {
            Some(e) if mix > 0.0 => e.process(l, r, mix),
            _ => l.iter_mut().chain(r.iter_mut()).for_each(|x| *x *= 1.0 - mix),
        }
    }
}

/// `n` frames of `src` read `ratio` frames apart, as JUCE's Lagrange interpolator reads them:
/// five points around each position, two frames late.
fn lagrange(src: &[f32], ratio: f32, n: usize) -> Vec<f32> {
    let mut last = [0.0f32; 5];
    let (mut at, mut pos, mut next) = (0, 1.0f64, 0);
    (0..n)
        .map(|_| {
            while pos >= 1.0 {
                if let Some(slot) = last.get_mut(at) {
                    *slot = src.get(next).copied().unwrap_or(0.0);
                }
                next += 1;
                at = (at + 1) % 5;
                pos -= 1.0;
            }
            let x = pos as f32;
            let y = (0..5)
                .map(|k| {
                    let w: f32 =
                        (0..5).filter(|j| *j != k).map(|j| (j as f32 - 2.0 - x) / (j as f32 - k as f32)).product();
                    last.get((at + k) % 5).copied().unwrap_or(0.0) * w
                })
                .sum();
            pos += f64::from(ratio);
            y
        })
        .collect()
}

/// A uniformly partitioned convolution of a stereo signal: both channels go through one complex
/// FFT (left real, right imaginary) and split by symmetry.
pub(crate) struct Engine {
    fft: Arc<dyn Fft<f32>>,
    ifft: Arc<dyn Fft<f32>>,
    /// Spectra of the response's partitions, per channel: partition `p` is at `p * (BLOCK + 1)`.
    h: [Vec<C>; 2],
    /// Spectra of the past input blocks, newest at `cur`, older ones after it.
    x: [Vec<C>; 2],
    parts: usize,
    cur: usize,
    /// The block being filled, as left + i·right, zero-padded.
    input: Vec<C>,
    pos: usize,
    /// The older blocks' contribution to this one.
    acc: [Vec<C>; 2],
    out: Vec<C>,
    overlap: [Vec<f32>; 2],
    scratch: Vec<C>,
}

impl Engine {
    /// The engine for impulse response `d` at `sr`; `None` when it holds nothing.
    pub(crate) fn build(d: &Loaded, sr: f32) -> Option<Engine> {
        let n = 2 * BLOCK;
        let mut planner = FftPlanner::new();
        let fft = planner.plan_fft_forward(n);
        let ifft = planner.plan_fft_inverse(n);
        // Resampled to the engine's rate.
        let ratio = d.rate / sr;
        let len = ((d.frames as f32 / ratio).round() as usize).min((MAX_SECONDS * sr) as usize);
        if len == 0 || !ratio.is_finite() {
            return None;
        }
        // Resampled like the plug-in: JUCE's Lagrange interpolator, scaled by the rate ratio.
        let channel = |c: usize| -> Vec<f32> {
            let src = d.head.get(c).or(d.head.first()).map_or(&[][..], Vec::as_slice);
            if (ratio - 1.0).abs() < 1e-6 {
                return src.iter().take(len).copied().collect();
            }
            lagrange(src, ratio, len).into_iter().map(|x| x * ratio).collect()
        };
        let ir = [channel(0), channel(1)];
        let parts = len.div_ceil(BLOCK);
        let mut scratch = vec![C::default(); fft.get_inplace_scratch_len().max(ifft.get_inplace_scratch_len())];
        let mut buf = vec![C::default(); n];
        let scale = WET / n as f32;
        let mut h = [Vec::with_capacity(parts * (BLOCK + 1)), Vec::with_capacity(parts * (BLOCK + 1))];
        for p in 0..parts {
            for (c, ch) in ir.iter().enumerate() {
                buf.fill(C::default());
                for (b, x) in buf.iter_mut().zip(ch.iter().skip(p * BLOCK).take(BLOCK)) {
                    b.re = *x * scale;
                }
                fft.process_with_scratch(&mut buf, &mut scratch);
                if let Some(hc) = h.get_mut(c) {
                    hc.extend_from_slice(buf.get(..=BLOCK).unwrap_or_default());
                }
            }
        }
        let zeros = || vec![C::default(); parts * (BLOCK + 1)];
        Some(Engine {
            fft,
            ifft,
            h,
            x: [zeros(), zeros()],
            parts,
            cur: 0,
            input: vec![C::default(); n],
            pos: 0,
            acc: [vec![C::default(); BLOCK + 1], vec![C::default(); BLOCK + 1]],
            out: vec![C::default(); n],
            overlap: [vec![0.0; BLOCK], vec![0.0; BLOCK]],
            scratch,
        })
    }

    fn reset(&mut self) {
        self.x.iter_mut().for_each(|x| x.fill(C::default()));
        self.input.fill(C::default());
        self.overlap.iter_mut().for_each(|o| o.fill(0.0));
        self.pos = 0;
    }

    fn process(&mut self, l: &mut [f32], r: &mut [f32], mix: f32) {
        let n = 2 * BLOCK;
        let w = BLOCK + 1;
        let mut i = 0;
        let frames = l.len().min(r.len());
        while i < frames {
            let first = self.pos == 0;
            let k = (frames - i).min(BLOCK - self.pos);
            for j in 0..k {
                if let (Some(s), Some(a), Some(b)) = (self.input.get_mut(self.pos + j), l.get(i + j), r.get(i + j)) {
                    *s = C::new(*a, *b);
                }
            }
            self.out.copy_from_slice(&self.input);
            self.fft.process_with_scratch(&mut self.out, &mut self.scratch);
            // Split into the two channels' spectra, kept as this block's history.
            let at = self.cur * w;
            let [hl, hr] = &mut self.x;
            for b in 0..w {
                let z = self.out.get(b).copied().unwrap_or_default();
                let zc = self.out.get((n - b) % n).copied().unwrap_or_default().conj();
                if let (Some(xl), Some(xr)) = (hl.get_mut(at + b), hr.get_mut(at + b)) {
                    *xl = (z + zc) * 0.5;
                    *xr = (z - zc) * C::new(0.0, -0.5);
                }
            }
            if first {
                for (c, acc) in self.acc.iter_mut().enumerate() {
                    acc.fill(C::default());
                    for p in 1..self.parts {
                        let past = (self.cur + p) % self.parts * w;
                        let (Some(x), Some(h)) = (self.x[c].get(past..past + w), self.h[c].get(p * w..p * w + w))
                        else {
                            continue;
                        };
                        for ((a, x), h) in acc.iter_mut().zip(x).zip(h) {
                            *a += x * h;
                        }
                    }
                }
            }
            // This block's own partition, packed back into one spectrum.
            for b in 0..w {
                let y = |c: usize| {
                    let x = self.x[c].get(at + b).copied().unwrap_or_default();
                    let h = self.h[c].get(b).copied().unwrap_or_default();
                    self.acc[c].get(b).copied().unwrap_or_default() + x * h
                };
                let (yl, yr) = (y(0), y(1));
                if let Some(o) = self.out.get_mut(b) {
                    *o = yl + C::new(0.0, 1.0) * yr;
                }
                if b > 0
                    && b < BLOCK
                    && let Some(o) = self.out.get_mut(n - b)
                {
                    *o = yl.conj() + C::new(0.0, 1.0) * yr.conj();
                }
            }
            self.ifft.process_with_scratch(&mut self.out, &mut self.scratch);
            for j in 0..k {
                let at = self.pos + j;
                let y = self.out.get(at).copied().unwrap_or_default();
                let wet = [
                    y.re + self.overlap[0].get(at).copied().unwrap_or(0.0),
                    y.im + self.overlap[1].get(at).copied().unwrap_or(0.0),
                ];
                for (ch, wet) in [&mut *l, &mut *r].into_iter().zip(wet) {
                    if let Some(x) = ch.get_mut(i + j) {
                        *x = *x * (1.0 - mix) + wet * mix;
                    }
                }
            }
            self.pos += k;
            i += k;
            if self.pos == BLOCK {
                let [ol, or] = &mut self.overlap;
                for (j, y) in self.out.iter().skip(BLOCK).enumerate() {
                    if let (Some(a), Some(b)) = (ol.get_mut(j), or.get_mut(j)) {
                        *a = y.re;
                        *b = y.im;
                    }
                }
                self.input.fill(C::default());
                self.pos = 0;
                self.cur = (self.cur + self.parts - 1) % self.parts;
            }
        }
    }
}
