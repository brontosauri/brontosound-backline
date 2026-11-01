//! Stage Piano: additive piano. Each voice sums slightly inharmonic partials with a fast
//! "prompt" decay and a slow "aftersound" decay, plus a hammer thump. Velocity sets loudness
//! and brightness; the sustain pedal holds the dampers up.

use crate::common::{Events, Params, Rng, Synth, exp_coef, lin, log, note_hz, run, sane_rate};
use soundcraft_dsp::{Category, ParamInfo, Plugin, PluginInfo, Unit, db_to_gain};
use std::f32::consts::TAU;

static PARAMS: [ParamInfo; 6] = [
    lin("level", "Level", -48.0, 6.0, -6.0, Unit::Db),
    log("decay", "Decay", 0.5, 30.0, 8.0, Unit::Seconds),
    log("release", "Release", 20.0, 2000.0, 250.0, Unit::Ms),
    lin("brightness", "Brightness", 0.0, 100.0, 50.0, Unit::Percent),
    lin("hardness", "Hammer Hardness", 0.0, 100.0, 50.0, Unit::Percent),
    lin("width", "Stereo Width", 0.0, 100.0, 60.0, Unit::Percent),
];

pub static INFO: PluginInfo = PluginInfo {
    id: "stage_piano",
    name: "Stage Piano",
    short_name: "Piano",
    category: Category::Instrument,
    params: &PARAMS,
    is_instrument: true,
    audiosuite: false,
};

const VOICES: usize = 24;
const PARTIALS: usize = 10;

/// One partial: a rotating phasor (`re`, `im`) with two decaying amplitudes.
#[derive(Clone, Copy)]
struct Partial {
    re: f32,
    im: f32,
    rot_re: f32,
    rot_im: f32,
    fast: f32,
    slow: f32,
    fast_coef: f32,
    slow_coef: f32,
}

impl Partial {
    const OFF: Partial =
        Partial { re: 1.0, im: 0.0, rot_re: 1.0, rot_im: 0.0, fast: 0.0, slow: 0.0, fast_coef: 0.0, slow_coef: 0.0 };

    fn next(&mut self) -> f32 {
        let out = self.im * (self.fast + self.slow);
        (self.re, self.im) =
            (self.re * self.rot_re - self.im * self.rot_im, self.re * self.rot_im + self.im * self.rot_re);
        self.fast *= self.fast_coef;
        self.slow *= self.slow_coef;
        out
    }

    fn renormalise(&mut self) {
        let m = (self.re * self.re + self.im * self.im).sqrt().max(1.0e-9);
        self.re /= m;
        self.im /= m;
    }
}

#[derive(Clone, Copy)]
struct Voice {
    note: u8,
    held: bool,
    age: u32,
    partials: [Partial; PARTIALS],
    damp: f32,
    thump: f32,
    pan: f32,
}

impl Voice {
    const OFF: Voice =
        Voice { note: 0, held: false, age: 0, partials: [Partial::OFF; PARTIALS], damp: 0.0, thump: 0.0, pan: 0.5 };

    fn loudness(&self) -> f32 {
        self.damp * self.partials.iter().map(|p| p.fast + p.slow).sum::<f32>()
    }
}

pub struct StagePiano {
    p: Params,
    sr: f32,
    events: Events,
    voices: [Voice; VOICES],
    pedal: bool,
    release_coef: f32,
    rng: Rng,
    thump_lp: f32,
}

impl StagePiano {
    pub fn new() -> Self {
        Self {
            p: Params::new(&PARAMS),
            sr: 48_000.0,
            events: Events::new(),
            voices: [Voice::OFF; VOICES],
            pedal: false,
            release_coef: 0.999,
            rng: Rng::new(88),
            thump_lp: 0.0,
        }
    }

    fn strike(&mut self, note: u8, vel: u8) {
        let sr = self.sr;
        let (decay, bright, hard) = (self.p.v(1), self.p.v(3) / 100.0, self.p.v(4) / 100.0);
        let v = f32::from(vel) / 127.0;
        // Reuse the same key, else the quietest voice.
        let slot = self
            .voices
            .iter()
            .position(|x| x.note == note && x.loudness() > 0.0)
            .or_else(|| {
                self.voices.iter().enumerate().min_by(|a, b| a.1.loudness().total_cmp(&b.1.loudness())).map(|(i, _)| i)
            })
            .unwrap_or(0);
        let f0 = note_hz(f32::from(note));
        // Inharmonicity grows towards the top of the keyboard.
        let b = 0.00008 * 2f32.powf((f32::from(note) - 21.0) / 24.0);
        // Low notes ring longer.
        let length = decay * 2f32.powf((60.0 - f32::from(note)) / 30.0);
        // Higher velocity and brightness keep more upper partials.
        let tilt = 2.2 - 1.4 * bright - (0.4 + 0.8 * hard) * v;
        let mut voice = Voice::OFF;
        voice.note = note;
        voice.held = true;
        voice.pan = 0.5 + (f32::from(note) - 64.0) / 128.0;
        voice.thump = v * (0.3 + 0.7 * hard);
        let amp = v * v.sqrt();
        voice.damp = 1.0;
        for (k, pt) in voice.partials.iter_mut().enumerate() {
            let n = (k + 1) as f32;
            let hz = f0 * n * (1.0 + b * n * n).sqrt();
            if hz >= sr * 0.45 {
                continue;
            }
            let w = TAU * hz / sr;
            let a = amp / n.powf(tilt.max(0.3));
            *pt = Partial {
                re: 1.0,
                im: 0.0,
                rot_re: w.cos(),
                rot_im: w.sin(),
                fast: a * 0.6,
                slow: a * 0.4,
                fast_coef: exp_coef(length * 1000.0 * 0.12 / n.sqrt(), sr),
                slow_coef: exp_coef(length * 1000.0 / (1.0 + 0.25 * n), sr),
            };
        }
        if let Some(slot) = self.voices.get_mut(slot) {
            *slot = voice;
        }
    }

    fn release(&mut self, note: u8) {
        for v in self.voices.iter_mut().filter(|v| v.note == note && v.held) {
            v.held = false;
        }
    }
}

impl Default for StagePiano {
    fn default() -> Self {
        Self::new()
    }
}

impl Synth for StagePiano {
    fn events(&mut self) -> &mut Events {
        &mut self.events
    }
    fn handle(&mut self, msg: [u8; 3]) {
        let [status, d1, d2] = msg;
        match status & 0xF0 {
            0x90 if d2 > 0 => self.strike(d1, d2),
            0x80 | 0x90 => self.release(d1),
            0xB0 if d1 == 64 => self.pedal = d2 >= 64,
            0xB0 if d1 == 120 || d1 == 123 => self.voices.iter_mut().for_each(|v| v.held = false),
            _ => {}
        }
    }
    fn render(&mut self, io: &mut [Vec<f32>], from: usize, to: usize) {
        let gain = db_to_gain(self.p.v(0)) * 0.5;
        let width = self.p.v(5) / 100.0;
        for n in from..to {
            let (mut l, mut r) = (0.0, 0.0);
            let thump_noise = self.rng.noise();
            let mut thump = 0.0;
            for v in self.voices.iter_mut() {
                if !v.held && !self.pedal {
                    v.damp *= self.release_coef;
                }
                if v.damp < 1.0e-4 {
                    v.damp = 0.0;
                    continue;
                }
                let mut s: f32 = v.partials.iter_mut().map(Partial::next).sum();
                thump += v.thump;
                v.thump *= 0.995;
                s *= v.damp;
                v.age = v.age.saturating_add(1);
                // Renormalise the phasors now and then against rounding drift.
                if v.age % 4096 == 0 {
                    v.partials.iter_mut().for_each(Partial::renormalise);
                }
                let pan = 0.5 + (v.pan - 0.5) * width;
                l += s * (1.0 - pan).sqrt();
                r += s * pan.sqrt();
            }
            self.thump_lp += (thump_noise * thump - self.thump_lp) * 0.08;
            let t = self.thump_lp * 0.3;
            if let Some(o) = io.first_mut().and_then(|c| c.get_mut(n)) {
                *o = (l + t) * gain;
            }
            if let Some(o) = io.get_mut(1).and_then(|c| c.get_mut(n)) {
                *o = (r + t) * gain;
            }
        }
        // Extra channels get the mid signal.
        for ch in 2..io.len() {
            for n in from..to {
                let mid = (io.first().and_then(|c| c.get(n)).copied().unwrap_or(0.0)
                    + io.get(1).and_then(|c| c.get(n)).copied().unwrap_or(0.0))
                    * 0.5;
                if let Some(o) = io.get_mut(ch).and_then(|c| c.get_mut(n)) {
                    *o = mid;
                }
            }
        }
    }
}

impl Plugin for StagePiano {
    fn info(&self) -> &'static PluginInfo {
        &INFO
    }
    fn prepare(&mut self, sample_rate: f32, _max_block: usize, _channels: usize) {
        self.sr = sane_rate(sample_rate);
        self.reset();
    }
    fn reset(&mut self) {
        self.voices = [Voice::OFF; VOICES];
        self.pedal = false;
    }
    fn set_param(&mut self, id: &str, value: f32) -> bool {
        self.p.set(id, value)
    }
    fn param(&self, id: &str) -> Option<f32> {
        self.p.get(id)
    }
    fn note_on(&mut self, offset: usize, note: u8, velocity: u8) {
        self.events.push(offset, [0x90, note, velocity.max(1)]);
    }
    fn note_off(&mut self, offset: usize, note: u8) {
        self.events.push(offset, [0x80, note, 0]);
    }
    fn midi(&mut self, offset: usize, msg: [u8; 3]) {
        self.events.push(offset, msg);
    }
    fn all_notes_off(&mut self) {
        self.voices.iter_mut().for_each(|v| v.held = false);
        self.pedal = false;
    }
    fn tail_samples(&self) -> usize {
        (self.sr * 2.0) as usize
    }
    fn process(&mut self, io: &mut [Vec<f32>], frames: usize) {
        self.release_coef = exp_coef(self.p.v(2), self.sr);
        run(self, io, frames);
    }
}
