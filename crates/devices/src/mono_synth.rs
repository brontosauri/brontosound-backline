//! Mono Synth: a classic three-oscillator monophonic synth with a 4-pole ladder filter,
//! single-trigger envelopes and glide.

use crate::common::{
    Adsr, Events, Params, Rng, Synth, choice, copy_first, lin, log, note_hz, poly_blep, run, sane_rate,
};
use soundcraft_dsp::{Category, ParamInfo, Plugin, PluginInfo, Unit, db_to_gain};
use std::f32::consts::PI;

const RANGES: &[&str] = &["32'", "16'", "8'", "4'", "2'"];
const WAVES: &[&str] = &["Triangle", "Saw", "Square", "Pulse"];

static PARAMS: [ParamInfo; 24] = [
    choice("osc1_range", "Osc 1 Range", RANGES, 2),
    choice("osc1_wave", "Osc 1 Wave", WAVES, 1),
    lin("osc1_level", "Osc 1 Level", 0.0, 100.0, 100.0, Unit::Percent),
    choice("osc2_range", "Osc 2 Range", RANGES, 2),
    choice("osc2_wave", "Osc 2 Wave", WAVES, 1),
    lin("osc2_detune", "Osc 2 Detune", -700.0, 700.0, 6.0, Unit::Cents),
    lin("osc2_level", "Osc 2 Level", 0.0, 100.0, 80.0, Unit::Percent),
    choice("osc3_range", "Osc 3 Range", RANGES, 1),
    choice("osc3_wave", "Osc 3 Wave", WAVES, 2),
    lin("osc3_detune", "Osc 3 Detune", -700.0, 700.0, -4.0, Unit::Cents),
    lin("osc3_level", "Osc 3 Level", 0.0, 100.0, 50.0, Unit::Percent),
    lin("noise", "Noise", 0.0, 100.0, 0.0, Unit::Percent),
    log("cutoff", "Cutoff", 20.0, 18000.0, 900.0, Unit::Hz),
    lin("emphasis", "Emphasis", 0.0, 100.0, 30.0, Unit::Percent),
    lin("contour", "Contour Amount", 0.0, 100.0, 50.0, Unit::Percent),
    lin("key_track", "Keyboard Tracking", 0.0, 100.0, 50.0, Unit::Percent),
    log("filter_attack", "Filter Attack", 1.0, 10000.0, 5.0, Unit::Ms),
    log("filter_decay", "Filter Decay", 1.0, 10000.0, 400.0, Unit::Ms),
    lin("filter_sustain", "Filter Sustain", 0.0, 100.0, 30.0, Unit::Percent),
    log("amp_attack", "Amp Attack", 1.0, 10000.0, 3.0, Unit::Ms),
    log("amp_decay", "Amp Decay", 1.0, 10000.0, 600.0, Unit::Ms),
    lin("amp_sustain", "Amp Sustain", 0.0, 100.0, 80.0, Unit::Percent),
    log("release", "Release", 1.0, 10000.0, 150.0, Unit::Ms),
    lin("glide", "Glide", 0.0, 2000.0, 0.0, Unit::Ms),
];
// Not in the table to keep the panel short: level is fixed at -6 dB.
const LEVEL_DB: f32 = -6.0;

pub static INFO: PluginInfo = PluginInfo {
    id: "mono_synth",
    name: "Mono Synth",
    short_name: "Mono",
    category: Category::Instrument,
    params: &PARAMS,
    is_instrument: true,
    audiosuite: false,
};

#[derive(Clone, Copy, Default)]
struct Osc {
    phase: f32,
}

impl Osc {
    fn next(&mut self, wave: usize, dt: f32) -> f32 {
        let t = self.phase;
        self.phase += dt;
        if self.phase >= 1.0 {
            self.phase -= 1.0;
        }
        let pulse = |width: f32| {
            let mut v = if t < width { 1.0 } else { -1.0 };
            v += poly_blep(t, dt);
            let t2 = (t + 1.0 - width).fract();
            v - poly_blep(t2, dt)
        };
        match wave {
            0 => 4.0 * (t - 0.5).abs() - 1.0,
            1 => 2.0 * t - 1.0 - poly_blep(t, dt),
            2 => pulse(0.5),
            _ => pulse(0.25),
        }
    }
}

pub struct MonoSynth {
    p: Params,
    sr: f32,
    events: Events,
    held: Vec<u8>,
    sustain_pedal: bool,
    pedal_release: bool,
    osc: [Osc; 3],
    rng: Rng,
    freq: f32,
    target: f32,
    note: f32,
    bend: f32,
    modwheel: f32,
    fenv: Adsr,
    aenv: Adsr,
    stage: [f32; 4],
    velocity: f32,
}

impl MonoSynth {
    pub fn new() -> Self {
        Self {
            p: Params::new(&PARAMS),
            sr: 48_000.0,
            events: Events::new(),
            held: Vec::with_capacity(128),
            sustain_pedal: false,
            pedal_release: false,
            osc: [Osc::default(); 3],
            rng: Rng::new(7),
            freq: 220.0,
            target: 220.0,
            note: 57.0,
            bend: 0.0,
            modwheel: 0.0,
            fenv: Adsr::default(),
            aenv: Adsr::default(),
            stage: [0.0; 4],
            velocity: 1.0,
        }
    }

    fn handle_msg(&mut self, msg: [u8; 3]) {
        let [status, d1, d2] = msg;
        match status & 0xF0 {
            0x90 if d2 > 0 => {
                let legato = !self.held.is_empty() && self.aenv.active();
                self.held.retain(|n| *n != d1);
                if self.held.len() < self.held.capacity() {
                    self.held.push(d1);
                }
                self.set_note(f32::from(d1), legato);
                self.velocity = f32::from(d2) / 127.0;
                self.pedal_release = false;
            }
            0x80 | 0x90 => {
                self.held.retain(|n| *n != d1);
                match self.held.last() {
                    Some(&n) => self.set_note(f32::from(n), true),
                    None if self.sustain_pedal => self.pedal_release = true,
                    None => self.gate_off(),
                }
            }
            0xB0 => match d1 {
                1 => self.modwheel = f32::from(d2) / 127.0,
                64 => {
                    self.sustain_pedal = d2 >= 64;
                    if !self.sustain_pedal && self.pedal_release && self.held.is_empty() {
                        self.gate_off();
                    }
                }
                120 | 123 => self.all_notes_off(),
                _ => {}
            },
            0xE0 => self.bend = ((i32::from(d2) << 7 | i32::from(d1)) - 8192) as f32 / 8192.0 * 2.0,
            _ => {}
        }
    }

    fn set_note(&mut self, note: f32, legato: bool) {
        self.note = note;
        self.target = note_hz(note);
        if !legato {
            if self.p.v(23) <= 0.0 || !self.aenv.active() {
                self.freq = self.target;
            }
            self.fenv.gate_on();
            self.aenv.gate_on();
        }
    }

    fn gate_off(&mut self) {
        self.fenv.gate_off();
        self.aenv.gate_off();
    }

    fn render_mono(&mut self, out: &mut [f32]) {
        let sr = self.sr;
        let p = &self.p;
        let range = |i: usize| 2f32.powi(p.v(i) as i32 - 2);
        let cents = |c: f32| 2f32.powf(c / 1200.0);
        let ratios = [range(0), range(3) * cents(p.v(5)), range(7) * cents(p.v(9))];
        let waves = [p.v(1) as usize, p.v(4) as usize, p.v(8) as usize];
        let levels = [p.v(2) / 100.0, p.v(6) / 100.0, p.v(10) / 100.0];
        let noise = p.v(11) / 100.0;
        let k = 4.0 * p.v(13) / 100.0;
        let contour = p.v(14) / 100.0 * 5.0; // up to 5 octaves
        let track = p.v(15) / 100.0 * (self.note - 60.0) / 12.0;
        let glide = if p.v(23) > 0.0 { 1.0 - (-1.0 / (p.v(23) * 0.001 * sr)).exp() } else { 1.0 };
        let base_oct = p.v(12).log2() + track + self.modwheel * 2.0;
        let gain = db_to_gain(LEVEL_DB) * (0.4 + 0.6 * self.velocity);
        let bend = 2f32.powf(self.bend / 12.0);
        for o in out.iter_mut() {
            self.freq += (self.target - self.freq) * glide;
            let f = self.freq * bend;
            let mut x = 0.0;
            for i in 0..3 {
                let (Some(osc), Some(r), Some(w), Some(l)) =
                    (self.osc.get_mut(i), ratios.get(i), waves.get(i), levels.get(i))
                else {
                    continue;
                };
                x += osc.next(*w, (f * r / sr).min(0.45)) * l;
            }
            x = x * 0.4 + self.rng.noise() * noise * 0.3;
            let fe = self.fenv.next();
            let fc = 2f32.powf(base_oct + fe * contour).clamp(20.0, sr * 0.45);
            let g = (PI * fc / sr).tan();
            let gg = g / (1.0 + g);
            let mut y = (x - k * self.stage[3]).tanh();
            for s in self.stage.iter_mut() {
                let v = (y - *s) * gg;
                y = v + *s;
                *s = y + v;
            }
            *o = y * self.aenv.next() * gain * (1.0 + k * 0.5);
        }
    }
}

impl Default for MonoSynth {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for MonoSynth {
    fn info(&self) -> &'static PluginInfo {
        &INFO
    }
    fn prepare(&mut self, sample_rate: f32, _max_block: usize, _channels: usize) {
        self.sr = sane_rate(sample_rate);
        self.reset();
    }
    fn reset(&mut self) {
        self.held.clear();
        self.fenv.reset();
        self.aenv.reset();
        self.stage = [0.0; 4];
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
        self.held.clear();
        self.gate_off();
    }
    fn process(&mut self, io: &mut [Vec<f32>], frames: usize) {
        let (p, sr) = (&self.p, self.sr);
        self.fenv.set(p.v(16), p.v(17), p.v(18) / 100.0, p.v(22), sr);
        self.aenv.set(p.v(19), p.v(20), p.v(21) / 100.0, p.v(22), sr);
        run(self, io, frames);
    }
}

impl Synth for MonoSynth {
    fn events(&mut self) -> &mut Events {
        &mut self.events
    }
    fn handle(&mut self, msg: [u8; 3]) {
        self.handle_msg(msg);
    }
    fn render(&mut self, io: &mut [Vec<f32>], from: usize, to: usize) {
        if let Some(out) = io.first_mut().and_then(|c| c.get_mut(from..to)) {
            self.render_mono(out);
        }
        copy_first(io, from, to);
    }
}
