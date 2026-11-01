//! 808 Kit: an analog-style drum machine, fully synthesized, on the General MIDI drum map.
//!
//! 36 kick, 37 rim, 38/40 snare, 39 clap, 41/43 low tom, 45/47 mid tom, 48/50 high tom,
//! 42/44 closed hat (chokes the open hat), 46 open hat, 49/57 cymbal, 56 cowbell, 70 maracas,
//! 75 clave.

use crate::common::{Events, Params, Rng, Synth, copy_first, exp_coef, lin, log, run, sane_rate};
use soundcraft_dsp::biquad::{Biquad, FilterType};
use soundcraft_dsp::{Category, ParamInfo, Plugin, PluginInfo, Unit, db_to_gain};
use std::f32::consts::TAU;

static PARAMS: [ParamInfo; 11] = [
    lin("level", "Level", -48.0, 6.0, -3.0, Unit::Db),
    lin("kick_tune", "Kick Tune", -12.0, 12.0, 0.0, Unit::Semitones),
    log("kick_decay", "Kick Decay", 80.0, 4000.0, 900.0, Unit::Ms),
    lin("kick_click", "Kick Click", 0.0, 100.0, 30.0, Unit::Percent),
    lin("snare_tune", "Snare Tune", -12.0, 12.0, 0.0, Unit::Semitones),
    lin("snare_snappy", "Snare Snappy", 0.0, 100.0, 60.0, Unit::Percent),
    lin("tom_tune", "Tom Tune", -12.0, 12.0, 0.0, Unit::Semitones),
    log("hat_decay", "Closed Hat Decay", 10.0, 400.0, 60.0, Unit::Ms),
    log("open_hat_decay", "Open Hat Decay", 80.0, 3000.0, 500.0, Unit::Ms),
    log("cymbal_decay", "Cymbal Decay", 300.0, 8000.0, 2500.0, Unit::Ms),
    lin("accent", "Velocity Sensitivity", 0.0, 100.0, 60.0, Unit::Percent),
];

pub static INFO: PluginInfo = PluginInfo {
    id: "kit808",
    name: "808 Kit",
    short_name: "808",
    category: Category::Instrument,
    params: &PARAMS,
    is_instrument: true,
    audiosuite: false,
};

#[derive(Clone, Copy, PartialEq)]
enum Sound {
    Kick,
    Rim,
    Snare,
    Clap,
    Tom(f32),
    ClosedHat,
    OpenHat,
    Cymbal,
    Cowbell,
    Maracas,
    Clave,
}

fn sound_for(note: u8) -> Option<(usize, Sound)> {
    Some(match note {
        35 | 36 => (0, Sound::Kick),
        37 => (1, Sound::Rim),
        38 | 40 => (2, Sound::Snare),
        39 => (3, Sound::Clap),
        41 | 43 => (4, Sound::Tom(90.0)),
        45 | 47 => (5, Sound::Tom(130.0)),
        48 | 50 => (6, Sound::Tom(180.0)),
        42 | 44 => (7, Sound::ClosedHat),
        46 => (8, Sound::OpenHat),
        49 | 57 => (9, Sound::Cymbal),
        56 => (10, Sound::Cowbell),
        70 => (11, Sound::Maracas),
        75 => (12, Sound::Clave),
        _ => return None,
    })
}

const VOICES: usize = 13;
/// The 808's six square-wave "metal" oscillators (Hz).
const METAL: [f32; 6] = [205.3, 304.4, 369.6, 522.7, 540.0, 800.0];

#[derive(Clone, Copy)]
struct Voice {
    sound: Sound,
    on: bool,
    t: u32,
    vel: f32,
    phase: [f32; 6],
    amp: f32,
    amp_coef: f32,
    noise_amp: f32,
    noise_coef: f32,
}

impl Voice {
    const OFF: Voice = Voice {
        sound: Sound::Kick,
        on: false,
        t: 0,
        vel: 0.0,
        phase: [0.0; 6],
        amp: 0.0,
        amp_coef: 0.0,
        noise_amp: 0.0,
        noise_coef: 0.0,
    };
}

pub struct Kit808 {
    p: Params,
    sr: f32,
    events: Events,
    voices: [Voice; VOICES],
    filters: [Biquad; VOICES],
    rng: Rng,
}

impl Kit808 {
    pub fn new() -> Self {
        Self {
            p: Params::new(&PARAMS),
            sr: 48_000.0,
            events: Events::new(),
            voices: [Voice::OFF; VOICES],
            filters: std::array::from_fn(|_| Biquad::design(FilterType::BandPass, 1000.0, 1.0, 0.0, 48_000.0)),
            rng: Rng::new(808),
        }
    }

    fn trigger(&mut self, note: u8, vel: u8) {
        let Some((slot, sound)) = sound_for(note) else { return };
        let sr = self.sr;
        let p = &self.p;
        let accent = p.v(10) / 100.0;
        let vel = (1.0 - accent) + accent * f32::from(vel) / 127.0;
        let ms = |v: f32| exp_coef(v, sr);
        // (amp decay ms, noise level, noise decay ms, filter type, filter Hz, Q)
        let (decay, noise, noise_decay, ft, fhz, q) = match sound {
            Sound::Kick => (p.v(2), p.v(3) / 100.0, 4.0, FilterType::LowPass, 3000.0, 0.7),
            Sound::Rim => (25.0, 0.0, 1.0, FilterType::HighPass, 300.0, 0.7),
            Sound::Snare => (160.0, p.v(5) / 100.0, 260.0, FilterType::HighPass, 1800.0, 0.7),
            Sound::Clap => (0.0, 1.0, 180.0, FilterType::BandPass, 1100.0, 1.8),
            Sound::Tom(_) => (450.0, 0.05, 80.0, FilterType::LowPass, 2500.0, 0.7),
            Sound::ClosedHat => (p.v(7), 0.2, p.v(7), FilterType::HighPass, 7500.0, 1.0),
            Sound::OpenHat => (p.v(8), 0.2, p.v(8), FilterType::HighPass, 7500.0, 1.0),
            Sound::Cymbal => (p.v(9), 0.2, p.v(9) * 0.5, FilterType::BandPass, 5500.0, 0.8),
            Sound::Cowbell => (180.0, 0.0, 1.0, FilterType::BandPass, 2600.0, 1.5),
            Sound::Maracas => (0.0, 1.0, 45.0, FilterType::HighPass, 5000.0, 0.7),
            Sound::Clave => (40.0, 0.0, 1.0, FilterType::BandPass, 2500.0, 4.0),
        };
        if sound == Sound::ClosedHat
            && let Some(open) = self.voices.get_mut(8)
        {
            open.on = false;
        }
        if let (Some(v), Some(f)) = (self.voices.get_mut(slot), self.filters.get_mut(slot)) {
            *v = Voice {
                sound,
                on: true,
                t: 0,
                vel,
                phase: [0.0; 6],
                amp: if decay > 0.0 { 1.0 } else { 0.0 },
                amp_coef: ms(decay),
                noise_amp: noise,
                noise_coef: ms(noise_decay),
            };
            f.set(ft, fhz, q, 0.0, sr);
        }
    }

    fn sample(&mut self, i: usize) -> f32 {
        let sr = self.sr;
        let p = &self.p;
        let kick_hz = 50.0 * 2f32.powf(p.v(1) / 12.0);
        let snare_ratio = 2f32.powf(p.v(4) / 12.0);
        let tom_ratio = 2f32.powf(p.v(6) / 12.0);
        let (Some(v), Some(filter)) = (self.voices.get_mut(i), self.filters.get_mut(i)) else { return 0.0 };
        if !v.on {
            return 0.0;
        }
        let t = v.t as f32 / sr;
        let noise = self.rng.noise();
        let mut osc = |k: usize, hz: f32| {
            let Some(ph) = v.phase.get_mut(k) else { return 0.0 };
            *ph = (*ph + hz / sr).fract();
            *ph
        };
        let sine = |ph: f32| (ph * TAU).sin();
        let square = |ph: f32| if ph < 0.5 { 1.0 } else { -1.0 };
        let tone = match v.sound {
            Sound::Kick => sine(osc(0, kick_hz * (1.0 + 1.6 * (-t / 0.012).exp()))).tanh(),
            Sound::Rim => 0.6 * sine(osc(0, 1667.0)) + 0.4 * sine(osc(1, 455.0)),
            Sound::Snare => {
                let body = (-t / 0.06).exp();
                body * (0.6 * sine(osc(0, 180.0 * snare_ratio)) + 0.4 * sine(osc(1, 330.0 * snare_ratio)))
            }
            Sound::Tom(hz) => sine(osc(0, hz * tom_ratio * (1.0 + 0.3 * (-t / 0.05).exp()))),
            Sound::ClosedHat | Sound::OpenHat | Sound::Cymbal => {
                METAL.iter().enumerate().map(|(k, hz)| square(osc(k, *hz))).sum::<f32>() / 6.0
            }
            Sound::Cowbell => 0.5 * (square(osc(0, 540.0)) + square(osc(1, 800.0))),
            Sound::Clave => sine(osc(0, 2500.0)),
            Sound::Clap | Sound::Maracas => 0.0,
        };
        // Clap: three fast bursts, then the tail.
        let burst = if v.sound == Sound::Clap {
            let ms = t * 1000.0;
            if ms < 30.0 { (-(ms % 10.0) / 2.5).exp() * 2.0 } else { 1.0 }
        } else {
            1.0
        };
        let x = tone * v.amp + noise * v.noise_amp * burst;
        v.amp *= v.amp_coef;
        v.noise_amp *= v.noise_coef;
        v.t = v.t.saturating_add(1);
        if v.amp < 1.0e-4 && v.noise_amp < 1.0e-4 {
            v.on = false;
        }
        filter.process_sample(x) * v.vel
    }
}

impl Default for Kit808 {
    fn default() -> Self {
        Self::new()
    }
}

impl Synth for Kit808 {
    fn events(&mut self) -> &mut Events {
        &mut self.events
    }
    fn handle(&mut self, msg: [u8; 3]) {
        let [status, note, vel] = msg;
        match status & 0xF0 {
            0x90 if vel > 0 => self.trigger(note, vel),
            0xB0 if note == 120 || note == 123 => self.voices.iter_mut().for_each(|v| v.on = false),
            _ => {}
        }
    }
    fn render(&mut self, io: &mut [Vec<f32>], from: usize, to: usize) {
        let gain = db_to_gain(self.p.v(0));
        for n in from..to {
            let mut x = 0.0;
            for i in 0..VOICES {
                x += self.sample(i);
            }
            if let Some(o) = io.first_mut().and_then(|c| c.get_mut(n)) {
                *o = x * gain;
            }
        }
        copy_first(io, from, to);
    }
}

impl Plugin for Kit808 {
    fn info(&self) -> &'static PluginInfo {
        &INFO
    }
    fn prepare(&mut self, sample_rate: f32, _max_block: usize, _channels: usize) {
        self.sr = sane_rate(sample_rate);
        self.reset();
    }
    fn reset(&mut self) {
        self.voices = [Voice::OFF; VOICES];
        self.filters.iter_mut().for_each(Biquad::reset);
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
    fn note_off(&mut self, _offset: usize, _note: u8) {}
    fn midi(&mut self, offset: usize, msg: [u8; 3]) {
        self.events.push(offset, msg);
    }
    fn all_notes_off(&mut self) {}
    fn tail_samples(&self) -> usize {
        (self.sr * 8.0) as usize
    }
    fn process(&mut self, io: &mut [Vec<f32>], frames: usize) {
        run(self, io, frames);
    }
}
