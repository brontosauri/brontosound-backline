//! Finds a clip's tempo, the way Ableton's warping does. Beat detection over the file: how strongly
//! sound starts at each moment, then the beat length those starts repeat at. What is short enough
//! to be a loop then lands on its length: a whole number of bars.

use crate::clips::AudioClip;

/// About this many frames of the onset curve per second.
const RATE: f64 = 200.0;
const MIN_BPM: f64 = 60.0;
const MAX_BPM: f64 = 200.0;
/// The most of a clip analysed, in seconds.
const LONGEST: f64 = 120.0;
/// Multiples of the beat length that must agree.
const MULTIPLES: usize = 8;
/// Tempos fall around this one, within this many octaves: it settles 70 against 140.
const LIKELY_BPM: f64 = 120.0;
const SPREAD: f64 = 0.85;
/// How far above the average a tempo must score to count as found.
const CLEAR: f64 = 1.25;
/// A rise in energy smaller than this, in log units, isn't a sound starting: it's a tone's own beating.
const FLOOR: f32 = 0.3;
/// How close a length must come to the beat detection's tempo to settle it.
const LOOP_MATCH: f64 = 0.007;

/// How strongly sound starts in each frame, and the frames per second: rises in low, middle and
/// high energy. The bands keep a loud bass from hiding the hats, and rises count in log, as ears do.
fn onsets(clip: &AudioClip) -> (Vec<f32>, f64) {
    let sr = clip.sample_rate.max(1.0);
    let hop = ((sr / RATE) as usize).max(1);
    let rate = sr / hop as f64;
    let frames = clip.frames().min((LONGEST * sr) as usize);
    let (a_low, a_mid) = ((-std::f64::consts::TAU * 200.0 / sr).exp(), (-std::f64::consts::TAU * 2000.0 / sr).exp());
    let (a_low, a_mid) = (a_low as f32, a_mid as f32);
    let (mut low, mut mid) = (0.0f32, 0.0f32);
    let mut energy = [0.0f32; 3];
    let mut held = [0.0f32; 3];
    let mut last = [0.0f32; 3];
    let mut out = Vec::with_capacity(frames / hop + 1);
    for i in 0..frames {
        let x = (clip.at(0, i as f64) + clip.at(1, i as f64)) * 0.5;
        low = a_low * low + (1.0 - a_low) * x;
        mid = a_mid * mid + (1.0 - a_mid) * x;
        let bands = [low, mid - low, x - mid];
        for (e, b) in energy.iter_mut().zip(bands) {
            *e += b * b;
        }
        if (i + 1) % hop == 0 {
            let mut flux = 0.0;
            for ((e, h), l) in energy.iter_mut().zip(&mut held).zip(&mut last) {
                // Held a little, so a tone's cycles don't read as rises.
                *h = 0.6 * *h + 0.4 * *e / hop as f32;
                let now = (1.0 + 1.0e4 * *h).ln();
                flux += (now - *l).max(0.0);
                *l = now;
                *e = 0.0;
            }
            out.push(flux);
        }
    }
    // Only what stands above its neighbours: a swell isn't a beat.
    let reach = (0.2 * rate) as usize;
    let mean = |k: usize| {
        let part = out.get(k.saturating_sub(reach)..(k + reach).min(out.len())).unwrap_or_default();
        part.iter().sum::<f32>() / part.len().max(1) as f32
    };
    let peaks: Vec<f32> =
        (0..out.len()).map(|k| (out.get(k).copied().unwrap_or(0.0) - mean(k) - FLOOR).max(0.0)).collect();
    // Softened by a frame each way, so a beat falling between frames counts for both.
    let near = |k: usize| peaks.get(k).copied().unwrap_or(0.0);
    let soft = (0..peaks.len()).map(|k| 0.25 * near(k.wrapping_sub(1)) + 0.5 * near(k) + 0.25 * near(k + 1));
    (soft.collect(), rate)
}

/// How much the curve agrees with itself `lag` frames later.
fn correlate(curve: &[f32], lags: usize) -> Vec<f32> {
    (0..lags)
        .map(|lag| {
            let later = curve.get(lag..).unwrap_or_default();
            let sum: f32 = curve.iter().zip(later).map(|(a, b)| a * b).sum();
            sum / later.len().max(1) as f32
        })
        .collect()
}

/// The tempo the curve repeats at, when it repeats clearly.
fn from_beats(curve: &[f32], rate: f64) -> Option<f64> {
    let longest = 60.0 / MIN_BPM * rate * MULTIPLES as f64;
    let lags = correlate(curve, longest as usize + 2);
    let at = |lag: f64| {
        let k = lag.floor();
        let (a, b) = (lags.get(k as usize).copied()?, lags.get(k as usize + 1).copied()?);
        Some(f64::from(a + (b - a) * (lag - k) as f32))
    };
    // Lags late in a short clip compare next to nothing.
    let reach = curve.len() as f64 * 0.7;
    let (mut best, mut best_bpm, mut sum, mut n) = (0.0, None, 0.0, 0.0);
    let mut bpm = MIN_BPM;
    while bpm <= MAX_BPM {
        let period = 60.0 / bpm * rate;
        let lags_in = (1..=MULTIPLES).map(|m| period * m as f64).filter(|l| *l <= reach);
        let (total, count) = lags_in.filter_map(at).fold((0.0, 0.0), |(t, c), a| (t + a, c + 1.0));
        let agree = total / f64::max(count, 1.0);
        let likely = ((bpm / LIKELY_BPM).log2() / SPREAD).powi(2) * -0.5;
        let score = agree * likely.exp();
        sum += score;
        n += 1.0;
        if score > best {
            (best, best_bpm) = (score, Some(bpm));
        }
        bpm += 0.05;
    }
    best_bpm.filter(|_| best > CLEAR * sum / f64::max(n, 1.0) && best > 0.0)
}

/// Tempos that make `secs` a whole number of 4/4 bars: a loop's length gives its tempo away.
fn loop_tempos(secs: f64) -> impl Iterator<Item = f64> {
    [1.0, 2.0, 4.0, 8.0, 16.0, 32.0].into_iter().map(move |bars| bars * 240.0 / secs.max(1e-6))
}

/// A clip's tempo in bpm; `None` when nothing repeats and the length says nothing either. `near`:
/// the song's tempo, which decides for a loop without clear beats.
pub fn detect_bpm(clip: &AudioClip, near: f64) -> Option<f64> {
    let secs = clip.seconds();
    let (curve, rate) = onsets(clip);
    let beats = from_beats(&curve, rate);
    let fits = |t: &f64| (MIN_BPM..=MAX_BPM).contains(t);
    if let Some(found) = beats {
        // The same tempo counted double or half is still that loop.
        let off = |t: &f64| [0.5, 1.0, 2.0].iter().map(|m| (t * m / found - 1.0).abs()).fold(f64::MAX, f64::min);
        let closest = |a: &f64, b: &f64| (a / found).log2().abs().total_cmp(&(b / found).log2().abs());
        if let Some(t) = loop_tempos(secs).filter(fits).filter(|t| off(t) < LOOP_MATCH).min_by(closest) {
            return Some(t);
        }
        // Drum machines and click tracks run at whole tempos.
        return Some(if (found - found.round()).abs() < 0.15 { found.round() } else { found });
    }
    let distance = |t: &f64| (t / near.max(1.0)).log2().abs();
    loop_tempos(secs).filter(fits).min_by(|a, b| distance(a).total_cmp(&distance(b)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f64 = 44_100.0;

    /// `secs` of hits: at `at(k)` seconds a decaying noise burst of `pitch` Hz.
    fn hits(secs: f64, each: f64, offbeat: bool) -> AudioClip {
        let n = (secs * SR) as usize;
        let mut c = vec![0.0f32; n];
        let mut seed = 7u32;
        let mut noise = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as f32 / u32::MAX as f32 * 2.0 - 1.0
        };
        let mut hit = |c: &mut [f32], at: f64, hz: f64, gain: f32, sharp: bool| {
            let start = (at * SR) as usize;
            for (i, s) in c.iter_mut().skip(start).take((0.15 * SR) as usize).enumerate() {
                let t = i as f64 / SR;
                let tone = (std::f64::consts::TAU * hz * t).sin() as f32;
                let v = if sharp { noise() } else { tone };
                *s += v * gain * (-t * 30.0).exp() as f32;
            }
        };
        let mut t = 0.0;
        let mut k = 0;
        while t < secs {
            hit(&mut c, t, 60.0, 0.8, false);
            if offbeat {
                hit(&mut c, t + each / 2.0, 0.0, 0.25, true);
                if k % 2 == 1 {
                    hit(&mut c, t, 0.0, 0.5, true);
                }
            }
            t += each;
            k += 1;
        }
        AudioClip { sample_rate: SR, channels: vec![c.clone(), c] }
    }

    #[test]
    fn beats_give_the_tempo_of_a_long_clip() {
        for bpm in [84.0, 96.0, 128.0, 137.0, 150.0] {
            let got = detect_bpm(&hits(41.0, 60.0 / bpm, true), 120.0).unwrap();
            assert!((got - bpm).abs() < 0.2, "at {bpm} got {got}");
        }
    }

    #[test]
    fn a_loop_lands_on_its_length() {
        // Two bars at 137.5 bpm, cut exactly.
        let each = 60.0 / 137.5;
        let got = detect_bpm(&hits(each * 8.0, each, true), 120.0).unwrap();
        assert!((got - 137.5).abs() < 1e-3, "got {got}");
    }

    #[test]
    fn a_sound_without_beats_leans_on_its_length_and_the_song() {
        let secs = 4.0;
        let n = (secs * SR) as usize;
        let pad: Vec<f32> = (0..n).map(|i| ((i as f64 / SR * 220.0).sin() * 0.3) as f32).collect();
        let clip = AudioClip { sample_rate: SR, channels: vec![pad.clone(), pad] };
        assert_eq!(detect_bpm(&clip, 118.0), Some(120.0), "two bars of 120 are nearest");
        let long = AudioClip { sample_rate: SR, channels: vec![vec![0.0; (700.0 * SR) as usize]] };
        assert_eq!(detect_bpm(&long, 120.0), None);
    }
}
