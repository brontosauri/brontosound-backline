//! The instrument: plays a [`Program`] the way Decent Sampler 1.40 does, as measured against
//! the plug-in (`docs/instruments/decent-sampler.md`): velocity curve, envelope shapes, round robins,
//! loops, levels, pan law, oscillators, effects and the output limiter.
//!
//! Signal path: each voice (halved, like the plug-in does) goes to its group's bus when the group
//! has effects, else straight to the instrument's. A group bus runs its effects, then its
//! group's volume; the instrument bus runs the instrument's effects, then `<groups>` volume, then
//! the limiter.

use super::conv::IrSlot;
use super::format::{Binding, Env, Program, SeqMode, Stage, Target, Trigger, Zone};
use super::fx::{Fx, Kind as FxKind, Limiter, Param as FxParam};
use super::osc::{Pluck, Wave};
use crate::common::{Events, Rng, Synth, run, sane_rate};
use crate::sampler::disk::{Loaded, Pool, Slot};
use soundcraft_dsp::{Plugin, PluginInfo};
use std::f32::consts::{FRAC_PI_2, TAU};
use std::sync::Arc;

/// Voices sounding at once: a note past them cuts the oldest, as in the plug-in.
pub(crate) const VOICES: usize = 100;
/// Voice slots: cut voices fade out in the spare ones.
pub(crate) const SLOTS: usize = VOICES + 8;
/// The plug-in halves every voice.
const VOICE_GAIN: f32 = 0.5;
/// Shortest release, so cut notes don't click.
const MIN_RELEASE: f32 = 0.002;
/// Per-sample smoothing of level changes from controls.
const SMOOTH: f32 = 0.002;
/// Effects and LFOs advance in steps of this many frames.
const STEP: usize = 64;

/// Decent Sampler's curve at ±100, fitted to the plug-in's output (error below 0.0003): an
/// exponential that lands on zero on time, blended with a little of the straight line.
const CURVE_K: f32 = 4.696_56;
const CURVE_W: f32 = 0.917_84;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    Idle,
    Attack,
    Decay,
    Sustain,
    Release,
}

/// ADSR whose phases end exactly on time; each phase blends a straight line with
/// Decent Sampler's curve by its curve amount.
#[derive(Clone, Copy, Debug)]
struct Envelope {
    phase: Phase,
    level: f32,
    /// Progress through the phase (0..1) and its step per sample.
    x: f32,
    dx: f32,
    /// e^(-K x), kept by multiplication; e^(-K).
    ex: f32,
    ex_step: f32,
    ek: f32,
    /// Curve amount, -1..1.
    curve: f32,
    from: f32,
    to: f32,
    n: u32,
    p: Env,
    sr: f32,
}

impl Envelope {
    const IDLE: Envelope = Envelope {
        phase: Phase::Idle,
        level: 0.0,
        x: 0.0,
        dx: 0.0,
        ex: 1.0,
        ex_step: 1.0,
        ek: 0.0,
        curve: 0.0,
        from: 0.0,
        to: 0.0,
        n: 0,
        p: super::format::DEFAULT_ENV,
        sr: 48_000.0,
    };

    fn start(p: Env, sr: f32) -> Envelope {
        let mut e = Envelope { p, sr, ek: (-CURVE_K).exp(), ..Envelope::IDLE };
        e.enter(Phase::Attack);
        e
    }

    fn enter(&mut self, phase: Phase) {
        let p = self.p;
        let (secs, curve, from, to) = match phase {
            Phase::Attack => (p.attack, p.attack_curve, 0.0, 1.0),
            Phase::Decay if p.sustain < 1.0 => (p.decay, p.decay_curve, 1.0, p.sustain),
            Phase::Release => (p.release.max(MIN_RELEASE), p.release_curve, self.level, 0.0),
            Phase::Decay | Phase::Sustain => {
                self.phase = Phase::Sustain;
                self.level = p.sustain;
                return;
            }
            Phase::Idle => {
                self.phase = Phase::Idle;
                self.level = 0.0;
                return;
            }
        };
        let n = secs * self.sr;
        // Shorter than a sample: done at once.
        if n.is_nan() || n < 1.0 {
            self.level = to;
            self.enter(if phase == Phase::Attack { Phase::Decay } else { Phase::Sustain });
            return;
        }
        *self = Envelope {
            phase,
            from,
            to,
            curve: (curve / 100.0).clamp(-1.0, 1.0),
            x: 0.0,
            dx: 1.0 / n,
            ex: 1.0,
            ex_step: (-CURVE_K / n).exp(),
            n: 0,
            ..*self
        };
    }

    fn release(&mut self) {
        if matches!(self.phase, Phase::Attack | Phase::Decay | Phase::Sustain) {
            self.enter(Phase::Release);
        }
    }

    /// A fast fade from wherever it is.
    fn cut(&mut self) {
        if self.phase != Phase::Idle {
            self.p.release = 0.0;
            self.p.release_curve = 0.0;
            self.enter(Phase::Release);
        }
    }

    #[inline]
    fn next(&mut self) -> f32 {
        let phase = self.phase;
        if matches!(phase, Phase::Idle | Phase::Sustain) {
            return self.level;
        }
        let x = self.x;
        let w = CURVE_W / (1.0 - self.ek);
        // The curve falling from 1 to 0 at x, and at 1 - x.
        let e = w * (self.ex - self.ek) + (1.0 - CURVE_W) * (1.0 - x);
        let e_back = w * (self.ek / self.ex - self.ek) + (1.0 - CURVE_W) * x;
        let c = self.curve;
        let level = if phase == Phase::Attack {
            let shape = if c < 0.0 { 1.0 - e } else { e_back };
            self.from + (self.to - self.from) * (x + c.abs() * (shape - x))
        } else {
            let line = 1.0 - x;
            let shape = if c >= 0.0 { e } else { 1.0 - e_back };
            self.to + (self.from - self.to) * (line + c.abs() * (shape - line))
        };
        self.level = level;
        self.x += self.dx;
        self.ex *= self.ex_step;
        self.n = self.n.wrapping_add(1);
        if self.n.is_multiple_of(256) {
            self.ex = (-CURVE_K * self.x).exp();
        }
        if self.x >= 1.0 {
            self.level = self.to;
            self.enter(match phase {
                Phase::Attack => Phase::Decay,
                Phase::Decay => Phase::Sustain,
                _ => Phase::Idle,
            });
        }
        level
    }
}

#[derive(Clone, Copy, Debug)]
struct LoopRt {
    start: u64,
    /// Inclusive.
    end: u64,
    len: u64,
    crossfade: u64,
    equal_power: bool,
}

#[derive(Clone, Copy, Debug)]
struct Voice {
    on: bool,
    zone: u32,
    group: u32,
    key: u8,
    /// The note-on it belongs to.
    serial: u64,
    /// When it started: the oldest is cut first.
    born: u64,
    /// Cut to make room.
    stolen: bool,
    /// Its key is down.
    held: bool,
    /// Its key is up but the sustain pedal holds it.
    sustained: bool,
    /// Read position and step in frames of the file; for oscillators, the step in cycles.
    pos: f64,
    step: f64,
    /// Pitch bend range, semitones.
    bend: f32,
    /// One past the last frame it plays.
    end: u64,
    looping: Option<LoopRt>,
    gain: f32,
    /// -100 (left) .. 100 (right), before the instrument's pan.
    pan: f32,
    /// Live level (group, tag), smoothed.
    live: f32,
    env: Envelope,
    /// Stream generation; 0 when it plays from memory only.
    generation: u32,
    /// An oscillator instead of a sample: its wave, phase and noise state.
    wave: Option<Wave>,
    phase: f32,
    noise: u32,
}

impl Voice {
    const OFF: Voice = Voice {
        on: false,
        zone: 0,
        group: 0,
        key: 0,
        serial: 0,
        born: 0,
        stolen: false,
        held: false,
        sustained: false,
        pos: 0.0,
        step: 1.0,
        bend: 2.0,
        end: 0,
        looping: None,
        gain: 0.0,
        pan: 0.0,
        live: 0.0,
        env: Envelope::IDLE,
        generation: 0,
        wave: None,
        phase: 0.0,
        noise: 1,
    };
}

/// A group's settings as controls changed them.
#[derive(Clone, Copy, Debug)]
struct GroupLive {
    volume: f32,
    enabled: bool,
    tuning: Option<f32>,
    pan: Option<f32>,
    vel_track: Option<f32>,
    /// Attack, decay, sustain, release and their curves.
    env: [Option<f32>; 7],
    pluck_type: Option<f32>,
    damping: Option<f32>,
}

#[derive(Clone, Copy, Debug)]
struct TagLive {
    volume: f32,
    enabled: bool,
}

/// Decent Sampler's velocity, 0..1: JUCE's MIDI 1 to MPE conversion.
pub(crate) fn velocity(v: u8) -> f32 {
    let v = u32::from(v.min(127));
    let x = if v <= 64 { v << 7 } else { ((v - 64) as f32 / 63.0 * 8191.0) as u32 + 8192 };
    x as f32 / 16_383.0
}

/// An LFO's value at `phase`, -1..1.
fn lfo(wave: Wave, phase: f32) -> f32 {
    match wave {
        Wave::Square => {
            if phase < 0.5 {
                1.0
            } else {
                -1.0
            }
        }
        Wave::Saw => 1.0 - 2.0 * phase,
        Wave::Triangle => {
            if phase < 0.5 {
                4.0 * phase - 1.0
            } else {
                3.0 - 4.0 * phase
            }
        }
        _ => (TAU * phase).sin(),
    }
}

pub struct DecentSampler {
    info: &'static PluginInfo,
    prog: Arc<Program>,
    pool: Arc<Pool>,
    /// One engine slot per convolution effect, in the order `prepare` builds the chains.
    irs: Vec<Arc<IrSlot>>,
    sr: f32,
    max_block: usize,
    events: Events,
    voices: Vec<Voice>,
    /// A plucked string per voice slot, when the preset plucks.
    plucks: Vec<Pluck>,
    /// Control values, as in `prog.controls`, and whether each was set.
    values: Vec<f32>,
    touched: Vec<bool>,
    groups: Vec<GroupLive>,
    tags: Vec<TagLive>,
    /// Instrument volume (linear), tuning (semitones) and pan (-1..1).
    volume: f32,
    tuning: f32,
    pan: f32,
    /// Stereo buses, two channels each: the instrument's, then one per group with effects.
    buses: Vec<Vec<f32>>,
    /// Per group: its bus (0: the instrument's).
    bus_of: Vec<usize>,
    /// The group of each bus after the first.
    bus_group: Vec<u32>,
    /// Per group: its volume acts after its effects. The plug-in does so for samples; for
    /// oscillators it acts before, on each voice.
    post: Vec<bool>,
    /// Per bus: its volume, smoothed (group volume; `<groups>` volume for the first).
    bus_level: Vec<f32>,
    /// Per bus: its effects.
    chains: Vec<Vec<Fx>>,
    limiter: Limiter,
    lfo_phase: Vec<f32>,
    cc: [u8; 128],
    down: [bool; 128],
    /// Per key: the note-on serial, velocity and random draws, for release samples.
    notes: [(u64, u8, u32, u32); 128],
    /// Keys let go under the pedal: their release samples wait for it to lift.
    pending: [bool; 128],
    pedal: bool,
    serial: u64,
    born: u64,
    rng: Rng,
    last_random: u32,
    /// Pitch bend, -1..1.
    bend: f32,
}

impl DecentSampler {
    pub(crate) fn new(
        info: &'static PluginInfo,
        prog: Arc<Program>,
        pool: Arc<Pool>,
        irs: Vec<Arc<IrSlot>>,
    ) -> DecentSampler {
        let plucks = prog.zones.iter().any(|z| z.osc.is_some_and(|o| o.wave == Wave::Pluck));
        let mut s = DecentSampler {
            info,
            values: prog.controls.iter().map(|c| c.default).collect(),
            touched: vec![false; prog.controls.len()],
            groups: Vec::new(),
            tags: Vec::new(),
            volume: prog.volume,
            tuning: 0.0,
            pan: 0.0,
            buses: Vec::new(),
            bus_of: Vec::new(),
            bus_group: Vec::new(),
            post: Vec::new(),
            bus_level: Vec::new(),
            chains: Vec::new(),
            limiter: Limiter::new(48_000.0),
            lfo_phase: vec![0.0; prog.lfos.len()],
            prog,
            pool,
            irs,
            sr: 48_000.0,
            max_block: 512,
            events: Events::new(),
            voices: vec![Voice::OFF; SLOTS],
            plucks: if plucks { (0..SLOTS).map(|_| Pluck::new()).collect() } else { Vec::new() },
            cc: [0; 128],
            down: [false; 128],
            notes: [(0, 0, 0, 0); 128],
            pending: [false; 128],
            pedal: false,
            serial: 0,
            born: 0,
            rng: Rng::new(0x5EED),
            last_random: u32::MAX,
            bend: 0.0,
        };
        s.prepare(48_000.0, 512, 2);
        s
    }

    fn file(&self, z: &Zone) -> Option<&Loaded> {
        self.pool.files.get(z.file as usize)?.data.get()?.as_ref().ok()
    }

    /// A slot for a new voice. Past [`VOICES`] the oldest voice is cut first, even a held one.
    fn alloc(&mut self) -> usize {
        let playing = self.voices.iter().filter(|v| v.on && !v.stolen).count();
        if playing >= VOICES
            && let Some(old) = self.voices.iter_mut().filter(|v| v.on && !v.stolen).min_by_key(|v| v.born)
        {
            old.stolen = true;
            old.env.cut();
        }
        if let Some(i) = self.voices.iter().position(|v| !v.on) {
            return i;
        }
        // No spare slot: the quietest cut voice.
        self.voices
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| (!a.stolen).cmp(&!b.stolen).then(a.env.level.total_cmp(&b.env.level)))
            .map_or(0, |(i, _)| i)
    }

    /// Plays `z` now (round robin and triggers already decided).
    fn start(&mut self, zi: usize, key: u8, vel: u8, serial: u64, held: bool) {
        let prog = Arc::clone(&self.prog);
        let Some(z) = prog.zones.get(zi) else { return };
        let g = self.groups.get(z.group as usize).copied();
        let g = g.as_ref();
        // Notes with a tag this zone is silenced by stop; tags with a polyphony keep to it.
        for w in self.voices.iter_mut().filter(|w| w.on && w.serial != serial) {
            let Some(wz) = prog.zones.get(w.zone as usize) else { continue };
            if wz.silenced_by.iter().any(|t| z.tags.contains(t)) {
                if wz.fast_choke { w.env.cut() } else { w.env.release() }
            }
        }
        for t in &z.tags {
            let Some(limit) = prog.tags.get(*t as usize).and_then(|x| x.polyphony) else { continue };
            loop {
                let playing = |w: &Voice| {
                    w.on && w.env.phase != Phase::Release
                        && prog.zones.get(w.zone as usize).is_some_and(|wz| wz.tags.contains(t))
                };
                if (self.voices.iter().filter(|w| playing(w)).count() as u32) < limit {
                    break;
                }
                let oldest = self.voices.iter_mut().filter(|w| playing(w)).min_by_key(|w| w.serial);
                match oldest {
                    Some(w) => w.env.cut(),
                    None => break,
                }
            }
        }
        let tuning = g.and_then(|g| g.tuning).unwrap_or(z.tuning) + self.tuning;
        let t = g.and_then(|g| g.vel_track).unwrap_or(z.vel_track);
        let gain = VOICE_GAIN * z.volume * (1.0 - t + t * velocity(vel));
        let mut env = z.env;
        if let Some(g) = g {
            for (i, v) in g.env.iter().enumerate() {
                let Some(v) = *v else { continue };
                match i {
                    0 => env.attack = v.clamp(0.0, 3600.0),
                    1 => env.decay = v.clamp(0.0, 3600.0),
                    2 => env.sustain = v.clamp(0.0, 1.0),
                    3 => env.release = v.clamp(0.0, 3600.0),
                    4 => env.attack_curve = v,
                    5 => env.decay_curve = v,
                    _ => env.release_curve = v,
                }
            }
        }
        let mut v = Voice {
            on: true,
            zone: zi as u32,
            group: z.group,
            key,
            serial,
            born: self.born,
            held,
            bend: z.bend,
            gain,
            pan: g.and_then(|g| g.pan).unwrap_or(z.pan),
            live: self.live(z),
            env: Envelope::start(env, self.sr),
            ..Voice::OFF
        };
        let i = if let Some(o) = z.osc {
            let freq = 440.0 * ((f32::from(key) - 69.0 + tuning) / 12.0).exp2();
            if !(freq > 0.0 && freq.is_finite()) {
                return;
            }
            v.wave = Some(o.wave);
            v.step = f64::from(freq / self.sr);
            v.noise = self.rng.next().max(1);
            let i = self.alloc();
            if o.wave == Wave::Pluck {
                let Some(p) = self.plucks.get_mut(i) else { return };
                let pluck = g.and_then(|g| g.pluck_type).unwrap_or(o.pluck_type);
                let damping = g.and_then(|g| g.damping).unwrap_or(o.damping);
                p.pluck(velocity(vel), freq, self.sr, pluck, damping, &mut v.noise);
            }
            if let Some(s) = self.pool.slots.get(i) {
                s.stop();
            }
            i
        } else {
            let Some(d) = self.file(z) else { return };
            let (frames, head, rate, streams) = (d.frames, d.head_len(), d.rate, d.stream.is_some());
            let looped = d.looped;
            let start = z.start.min(frames.saturating_sub(1));
            let end = z.end.map_or(frames, |e| e.saturating_add(1).min(frames));
            if start >= end {
                return;
            }
            let semis = (f32::from(key) - z.root) * z.key_track + tuning;
            let step = f64::from(rate / self.sr) * f64::from(semis / 12.0).exp2();
            if !(step > 0.0 && step.is_finite()) {
                return;
            }
            let points = match (z.looping.start, z.looping.end) {
                (None, None) => looped,
                (s, e) => Some((
                    s.or(looped.map(|l| l.0)).unwrap_or(0),
                    e.or(looped.map(|l| l.1)).unwrap_or(frames.saturating_sub(1)),
                )),
            };
            let looping = points.filter(|_| z.looping.enabled != Some(false)).and_then(|(s, e)| {
                let len = e.checked_sub(s)? + 1;
                (s < e && e < head && e < end && start <= e).then_some(LoopRt {
                    start: s,
                    end: e,
                    len,
                    crossfade: z.looping.crossfade.min(len).min(s),
                    equal_power: z.looping.equal_power,
                })
            });
            let i = self.alloc();
            v.generation = match self.pool.slots.get(i) {
                Some(s) if streams && looping.is_none() && end > head => s.request(z.file, head),
                Some(s) => {
                    s.stop();
                    0
                }
                None => 0,
            };
            v.pos = start as f64;
            v.step = step.min(64.0);
            v.end = end;
            v.looping = looping;
            i
        };
        self.born = self.born.wrapping_add(1);
        if let Some(slot) = self.voices.get_mut(i) {
            *slot = v;
        }
    }

    /// A voice's level before its bus: its tags' volumes, and its group's unless the group's
    /// bus applies it.
    fn live(&self, z: &Zone) -> f32 {
        let g = z.group as usize;
        let group = match self.post.get(g) {
            Some(true) => 1.0,
            _ => self.groups.get(g).map_or(1.0, |g| g.volume),
        };
        group * z.tags.iter().map(|t| self.tags.get(*t as usize).map_or(1.0, |t| t.volume)).product::<f32>()
    }

    /// Whether `z` sounds for this key, velocity and controller state.
    fn plays(&self, z: &Zone, key: u8, vel: u8) -> bool {
        let v = (velocity(vel) * 127.0) as u8;
        (z.keys.0..=z.keys.1).contains(&key)
            && (z.vels.0..=z.vels.1).contains(&v)
            && self.groups.get(z.group as usize).is_some_and(|g| g.enabled)
            && z.tags.iter().all(|t| self.tags.get(*t as usize).is_none_or(|t| t.enabled))
            && z.ccs.iter().all(|(c, lo, hi)| self.cc.get(usize::from(*c)).is_some_and(|v| (lo..=hi).contains(&v)))
    }

    /// Whether it is `z`'s turn in its round robin.
    fn in_turn(&self, z: &Zone, serial: u64, random: u32, true_random: u32) -> bool {
        let len = z.seq_len.unwrap_or(self.prog.seq_len).max(1);
        let at = match z.seq_mode {
            SeqMode::Always => return true,
            SeqMode::RoundRobin => (serial % u64::from(len)) as u32,
            SeqMode::Random => random % len,
            SeqMode::TrueRandom => true_random % len,
        };
        at + 1 == z.seq_pos
    }

    fn note_on(&mut self, key: u8, vel: u8) {
        let prog = Arc::clone(&self.prog);
        for (_, bindings) in prog.keys.iter().filter(|(k, _)| *k == key) {
            for b in bindings {
                self.apply(b, f32::from(vel), 0.0, 127.0);
            }
        }
        // Playing a key again releases its earlier note.
        for v in self.voices.iter_mut().filter(|v| v.on && v.key == key && (v.held || v.sustained)) {
            v.held = false;
            v.sustained = false;
            v.env.release();
        }
        // Every note-on starts the LFOs over, as in the plug-in.
        self.lfo_phase.iter_mut().for_each(|p| *p = 0.0);
        let others = self.down.iter().enumerate().any(|(k, d)| *d && k != usize::from(key));
        let serial = self.serial;
        self.serial = self.serial.wrapping_add(1);
        // Random: never the same position twice in a row.
        let len = self.prog.seq_len.max(1);
        let mut random = self.rng.next() % len;
        if len > 1 && random == self.last_random {
            random = (random + 1 + self.rng.next() % (len - 1)) % len;
        }
        self.last_random = random;
        let true_random = self.rng.next();
        if let Some(d) = self.down.get_mut(usize::from(key)) {
            *d = true;
        }
        if let Some(n) = self.notes.get_mut(usize::from(key)) {
            *n = (serial, vel, random, true_random);
        }
        for (i, z) in prog.zones.iter().enumerate() {
            let wanted = match z.trigger {
                Trigger::Attack => true,
                Trigger::First => !others,
                Trigger::Legato => others,
                Trigger::Release => false,
            };
            if wanted && self.plays(z, key, vel) && self.in_turn(z, serial, random, true_random) {
                self.start(i, key, vel, serial, true);
            }
        }
    }

    fn note_off(&mut self, key: u8) {
        match self.down.get_mut(usize::from(key)) {
            Some(d) if *d => *d = false,
            _ => return,
        }
        let pedal = self.pedal;
        for v in self.voices.iter_mut().filter(|v| v.on && v.key == key && v.held) {
            v.held = false;
            if pedal {
                v.sustained = true;
            } else {
                v.env.release();
            }
        }
        // Release samples play when the note ends: under the pedal, when it lifts.
        match self.pending.get_mut(usize::from(key)) {
            Some(p) if pedal => *p = true,
            _ => self.release_samples(key),
        }
    }

    /// Starts the release-triggered zones of the last note on `key`.
    fn release_samples(&mut self, key: u8) {
        let prog = Arc::clone(&self.prog);
        let (serial, vel, random, true_random) = self.notes.get(usize::from(key)).copied().unwrap_or_default();
        for (i, z) in prog.zones.iter().enumerate() {
            if z.trigger == Trigger::Release && self.plays(z, key, vel) && self.in_turn(z, serial, random, true_random)
            {
                self.start(i, key, vel, serial, false);
            }
        }
    }

    fn all_off(&mut self) {
        self.pedal = false;
        self.pending = [false; 128];
        self.down = [false; 128];
        for v in self.voices.iter_mut().filter(|v| v.on) {
            v.held = false;
            v.sustained = false;
            v.env.release();
        }
    }

    fn control(&mut self, cc: u8, value: u8) {
        if let Some(c) = self.cc.get_mut(usize::from(cc)) {
            *c = value;
        }
        match cc {
            64 => {
                self.pedal = value >= 64;
                if !self.pedal {
                    for v in self.voices.iter_mut().filter(|v| v.on && v.sustained) {
                        v.sustained = false;
                        v.env.release();
                    }
                    for key in 0..128u8 {
                        if let Some(p) = self.pending.get_mut(usize::from(key))
                            && std::mem::take(p)
                        {
                            self.release_samples(key);
                        }
                    }
                }
            }
            120 | 123 => self.all_off(),
            _ => {}
        }
        let prog = Arc::clone(&self.prog);
        for (_, bindings) in prog.cc.iter().filter(|(n, _)| *n == cc) {
            for b in bindings {
                self.apply(b, f32::from(value), 0.0, 127.0);
            }
        }
    }

    /// Drives a binding's target with `value` from a source ranging `lo..hi`.
    fn apply(&mut self, b: &Binding, value: f32, lo: f32, hi: f32) {
        let v = b.value(value, lo, hi);
        if !v.is_finite() {
            return;
        }
        let groups = &mut self.groups;
        let mut each = |gs: &[u32], f: &mut dyn FnMut(&mut GroupLive)| {
            for g in gs {
                if let Some(g) = groups.get_mut(*g as usize) {
                    f(g);
                }
            }
        };
        match &b.target {
            Target::Volume => self.volume = v.clamp(0.0, 16.0),
            Target::GroupVolume(gs) => {
                for g in gs {
                    // The binding sets `volume`; `modVolume` still multiplies.
                    let m = self.prog.groups.get(*g as usize).map_or(1.0, |x| x.mod_volume);
                    if let Some(live) = self.groups.get_mut(*g as usize) {
                        live.volume = (v.clamp(0.0, 16.0) * m).clamp(0.0, 16.0);
                    }
                }
            }
            Target::TagVolume(t) => {
                if let Some(t) = self.tags.get_mut(*t as usize) {
                    t.volume = v.clamp(0.0, 16.0);
                }
            }
            Target::TagEnabled(t) => {
                if let Some(t) = self.tags.get_mut(*t as usize) {
                    t.enabled = v >= 0.5;
                }
            }
            Target::Tuning => self.tuning = v.clamp(-96.0, 96.0),
            Target::GroupTuning(gs) => each(gs, &mut |g| g.tuning = Some(v.clamp(-96.0, 96.0))),
            Target::GroupPan(gs) => each(gs, &mut |g| g.pan = Some(v.clamp(-100.0, 100.0))),
            Target::VelTrack(gs) => each(gs, &mut |g| g.vel_track = Some(v.clamp(0.0, 1.0))),
            Target::GroupEnabled(gs) => each(gs, &mut |g| g.enabled = v >= 0.5),
            Target::PluckType(gs) => each(gs, &mut |g| g.pluck_type = Some(v.clamp(0.0, 1.0))),
            Target::Damping(gs) => each(gs, &mut |g| g.damping = Some(v.clamp(0.0, 1.0))),
            Target::Env(gs, stage) => {
                let i = match stage {
                    Stage::Attack => 0,
                    Stage::Decay => 1,
                    Stage::Sustain => 2,
                    Stage::Release => 3,
                    Stage::AttackCurve => 4,
                    Stage::DecayCurve => 5,
                    Stage::ReleaseCurve => 6,
                };
                each(gs, &mut |g| {
                    if let Some(e) = g.env.get_mut(i) {
                        *e = Some(v);
                    }
                });
            }
            Target::Pan => self.pan = v.clamp(-1.0, 1.0),
            Target::Fx(refs, p) => {
                // An impulse response: the pool keeps them after the samples, counted from 1.
                let x = if *p == FxParam::Ir { (self.prog.files.len() as f32 + v + 1.0).max(0.0) } else { v };
                for r in refs {
                    let bus = match r.group {
                        None => Some(0),
                        Some(g) => self.bus_of.get(g as usize).copied().filter(|b| *b > 0),
                    };
                    if let Some(fx) =
                        bus.and_then(|b| self.chains.get_mut(b)).and_then(|c| c.get_mut(usize::from(r.index)))
                    {
                        fx.set(*p, x);
                    }
                }
            }
        }
    }

    fn control_changed(&mut self, c: usize) {
        let prog = Arc::clone(&self.prog);
        let (Some(ctl), Some(v)) = (prog.controls.get(c), self.values.get(c).copied()) else { return };
        if ctl.choices.is_empty() {
            for b in &ctl.bindings {
                self.apply(b, v, ctl.min, ctl.max);
            }
        } else if let Some((_, bindings)) = ctl.choices.get(v as usize) {
            for b in bindings {
                self.apply(b, v, ctl.min, ctl.max);
            }
        }
    }

    /// Advances the LFOs by `frames` and sets their targets.
    fn modulate(&mut self, frames: usize) {
        let prog = Arc::clone(&self.prog);
        for (i, l) in prog.lfos.iter().enumerate() {
            let Some(phase) = self.lfo_phase.get_mut(i) else { continue };
            let v = l.amount * lfo(l.wave, *phase);
            *phase = (*phase + l.rate * frames as f32 / self.sr).fract();
            for b in &l.bindings {
                self.apply(b, v, -1.0, 1.0);
            }
        }
    }

    /// Frames `at..end` of the buses through the group effects, group volumes, the instrument's
    /// effects, its volume and the limiter, into the first bus.
    fn mix_down(&mut self, at: usize, end: usize) {
        let Self { buses, chains, bus_group, bus_level, groups, post, volume, limiter, .. } = self;
        let split = buses.len().min(2);
        let (inst, rest) = buses.split_at_mut(split);
        let [il, ir] = inst else { return };
        for (k, pair) in rest.chunks_mut(2).enumerate() {
            let [gl, gr] = pair else { continue };
            let (Some(gl), Some(gr)) = (gl.get_mut(at..end), gr.get_mut(at..end)) else { continue };
            for fx in chains.get_mut(k + 1).into_iter().flatten() {
                fx.process(gl, gr);
            }
            let g = bus_group.get(k).map_or(0, |g| *g as usize);
            let target =
                if post.get(g).copied().unwrap_or(false) { groups.get(g).map_or(1.0, |g| g.volume) } else { 1.0 };
            let Some(level) = bus_level.get_mut(k + 1) else { continue };
            for (i, (a, b)) in gl.iter().zip(gr.iter()).enumerate() {
                *level += (target - *level) * SMOOTH;
                if let (Some(x), Some(y)) = (il.get_mut(at + i), ir.get_mut(at + i)) {
                    *x += a * *level;
                    *y += b * *level;
                }
            }
        }
        let (Some(l), Some(r)) = (il.get_mut(at..end), ir.get_mut(at..end)) else { return };
        for fx in chains.first_mut().into_iter().flatten() {
            fx.process(l, r);
        }
        if let Some(level) = bus_level.first_mut() {
            for (a, b) in l.iter_mut().zip(r.iter_mut()) {
                *level += (*volume - *level) * SMOOTH;
                *a *= *level;
                *b *= *level;
            }
        }
        limiter.process(l, r);
    }
}

/// One frame of the file, from memory or the stream.
#[inline]
fn raw(d: &Loaded, slot: Option<&Slot>, avail: u64, i: u64) -> (f32, f32) {
    let at = i as usize;
    match d.head.first().and_then(|c| c.get(at)).copied() {
        Some(l) => (l, d.head.get(1).and_then(|c| c.get(at)).copied().unwrap_or(l)),
        None if i < avail => slot.map_or((0.0, 0.0), |s| s.frame(i)),
        None => (0.0, 0.0),
    }
}

/// Frame `i` as the voice plays it: wrapped into its loop, crossfaded before the loop end.
#[inline]
fn frame(v: &Voice, d: &Loaded, slot: Option<&Slot>, avail: u64, i: u64) -> (f32, f32) {
    let Some(lp) = v.looping else { return raw(d, slot, avail, i) };
    let i = if i > lp.end { lp.start + (i - lp.end - 1) % lp.len } else { i };
    if lp.crossfade > 0 && i + lp.crossfade > lp.end {
        let t = (i + lp.crossfade - lp.end - 1) as f32 / lp.crossfade as f32;
        let (out, inn) = if lp.equal_power { ((1.0 - t).sqrt(), t.sqrt()) } else { (1.0 - t, t) };
        let a = raw(d, slot, avail, i);
        let b = raw(d, slot, avail, i - lp.len);
        return (a.0 * out + b.0 * inn, a.1 * out + b.1 * inn);
    }
    raw(d, slot, avail, i)
}

/// Where a voice renders and how loud: its bus's two channels, its live level, pan gains and
/// pitch bend ratio.
struct Out<'a> {
    l: &'a mut [f32],
    r: &'a mut [f32],
    live: f32,
    pan: (f32, f32),
    bend: f64,
}

/// Adds frames `from..to` of a sample voice, with linear interpolation like Decent Sampler.
fn render_voice(v: &mut Voice, d: &Loaded, slot: Option<&Slot>, o: Out, from: usize, to: usize) {
    let slot = slot.filter(|_| v.generation != 0);
    let avail = slot.map_or(0, |s| s.available(v.generation));
    let step = v.step * o.bend;
    for n in from..to {
        let i = v.pos as u64;
        let t = (v.pos - i as f64) as f32;
        let a = frame(v, d, slot, avail, i);
        let b = frame(v, d, slot, avail, i + 1);
        let env = v.env.next();
        v.live += (o.live - v.live) * SMOOTH;
        let g = env * v.gain * v.live;
        if let Some(x) = o.l.get_mut(n) {
            *x += (a.0 + (b.0 - a.0) * t) * o.pan.0 * g;
        }
        if let Some(x) = o.r.get_mut(n) {
            *x += (a.1 + (b.1 - a.1) * t) * o.pan.1 * g;
        }
        v.pos += step;
        match v.looping {
            Some(lp) if v.pos >= (lp.end + 1) as f64 => {
                v.pos = lp.start as f64 + (v.pos - (lp.end + 1) as f64).rem_euclid(lp.len as f64);
            }
            Some(_) => {}
            None if v.pos >= v.end as f64 => v.on = false,
            None => {}
        }
        if v.env.phase == Phase::Idle || !v.on {
            v.on = false;
            break;
        }
    }
    if let Some(s) = slot {
        s.release_before((v.pos as u64).saturating_sub(2));
    }
}

/// Adds frames `from..to` of an oscillator voice.
fn render_osc(v: &mut Voice, wave: Wave, mut pluck: Option<&mut Pluck>, o: Out, from: usize, to: usize, sr: f32) {
    let step = (v.step * o.bend) as f32;
    if let Some(p) = pluck.as_deref_mut() {
        p.tune(step * sr, sr);
    }
    for n in from..to {
        let x = match pluck.as_deref_mut() {
            Some(p) => p.next(),
            None => {
                let x = wave.at(v.phase, &mut v.noise);
                v.phase = (v.phase + step).fract();
                x
            }
        };
        let env = v.env.next();
        v.live += (o.live - v.live) * SMOOTH;
        let g = env * v.gain * v.live;
        if let Some(y) = o.l.get_mut(n) {
            *y += x * o.pan.0 * g;
        }
        if let Some(y) = o.r.get_mut(n) {
            *y += x * o.pan.1 * g;
        }
        if v.env.phase == Phase::Idle {
            v.on = false;
            break;
        }
    }
    if pluck.is_some_and(|p| !p.on) {
        v.on = false;
    }
}

impl Synth for DecentSampler {
    fn events(&mut self) -> &mut Events {
        &mut self.events
    }

    fn handle(&mut self, msg: [u8; 3]) {
        let [_, d1, d2] = msg.map(|b| b & 0x7F);
        match msg[0] & 0xF0 {
            0x90 if d2 > 0 => self.note_on(d1, d2),
            0x80 | 0x90 => self.note_off(d1),
            0xB0 => self.control(d1, d2),
            0xE0 => self.bend = ((i32::from(d2) << 7 | i32::from(d1)) - 8192) as f32 / 8192.0,
            _ => {}
        }
    }

    /// Renders the voices into their buses; `process` mixes the buses down.
    fn render(&mut self, _io: &mut [Vec<f32>], from: usize, to: usize) {
        let Self { prog, pool, voices, groups, tags, buses, bus_of, post, plucks, bend, pan, sr, .. } = self;
        for (i, v) in voices.iter_mut().enumerate().filter(|(_, v)| v.on) {
            let Some(z) = prog.zones.get(v.zone as usize) else {
                v.on = false;
                continue;
            };
            let g = v.group as usize;
            let bus = bus_of.get(g).copied().unwrap_or(0);
            let group =
                if post.get(g).copied().unwrap_or(false) { 1.0 } else { groups.get(g).map_or(1.0, |g| g.volume) };
            let tag: f32 = z.tags.iter().map(|t| tags.get(*t as usize).map_or(1.0, |t| t.volume)).product();
            let angle = ((v.pan + *pan * 100.0).clamp(-100.0, 100.0) + 100.0) / 200.0 * FRAC_PI_2;
            let Some([l, r]) = buses.get_mut(2 * bus..2 * bus + 2) else { continue };
            let o = Out {
                l: l.as_mut_slice(),
                r: r.as_mut_slice(),
                live: group * tag,
                pan: (angle.cos(), angle.sin()),
                bend: f64::from(*bend * v.bend / 12.0).exp2(),
            };
            match v.wave {
                Some(w) => render_osc(v, w, plucks.get_mut(i).filter(|_| w == Wave::Pluck), o, from, to, *sr),
                None => {
                    let file = pool.files.get(z.file as usize).and_then(|f| f.data.get()).and_then(|r| r.as_ref().ok());
                    let Some(d) = file else {
                        v.on = false;
                        continue;
                    };
                    render_voice(v, d, pool.slots.get(i), o, from, to);
                }
            }
            if !v.on
                && let Some(s) = pool.slots.get(i)
            {
                s.stop();
            }
        }
    }
}

impl Plugin for DecentSampler {
    fn info(&self) -> &'static PluginInfo {
        self.info
    }

    fn prepare(&mut self, sample_rate: f32, max_block: usize, _channels: usize) {
        self.sr = sane_rate(sample_rate);
        self.max_block = max_block.clamp(64, 1 << 14);
        let prog = Arc::clone(&self.prog);
        // Groups with effects get their own bus.
        self.bus_group = (0..prog.groups.len() as u32)
            .filter(|g| prog.groups.get(*g as usize).is_some_and(|x| !x.effects.is_empty()))
            .collect();
        self.bus_of = vec![0; prog.groups.len()];
        for (k, g) in self.bus_group.iter().enumerate() {
            if let Some(b) = self.bus_of.get_mut(*g as usize) {
                *b = k + 1;
            }
        }
        self.post = (0..prog.groups.len())
            .map(|g| {
                let fx = prog.groups.get(g).is_some_and(|x| !x.effects.is_empty());
                fx && !prog.zones.iter().any(|z| z.group as usize == g && z.osc.is_some())
            })
            .collect();
        let buses = 1 + self.bus_group.len();
        self.buses = vec![vec![0.0; self.max_block]; 2 * buses];
        // Effects, each convolution with its own engine slot.
        let mut irs = self.irs.iter();
        let first_ir = prog.files.len() as f32 + 1.0;
        let sr = self.sr;
        let mut chain = |defs: &[super::format::Effect]| -> Vec<Fx> {
            defs.iter()
                .map(|e| {
                    let slot = if e.kind == Some(FxKind::Convolution) { irs.next().cloned() } else { None };
                    let mut fx = Fx::new(e.kind, &e.params, e.enabled, sr, slot);
                    if let Some(ir) = e.ir {
                        fx.set(FxParam::Ir, first_ir + ir as f32);
                    }
                    fx
                })
                .collect()
        };
        let mut chains = vec![chain(&prog.effects)];
        for g in &self.bus_group {
            chains.push(prog.groups.get(*g as usize).map(|x| chain(&x.effects)).unwrap_or_default());
        }
        self.chains = chains;
        self.limiter = Limiter::new(sr);
        self.groups = prog
            .groups
            .iter()
            .map(|g| GroupLive {
                volume: g.volume,
                enabled: g.enabled,
                tuning: None,
                pan: None,
                vel_track: None,
                env: [None; 7],
                pluck_type: None,
                damping: None,
            })
            .collect();
        self.tags = prog.tags.iter().map(|t| TagLive { volume: t.volume, enabled: true }).collect();
        self.volume = prog.volume;
        self.tuning = 0.0;
        self.pan = 0.0;
        self.lfo_phase = vec![0.0; prog.lfos.len()];
        self.reset();
        // Like the plug-in, a control acts once it is set; the ones the musician set keep acting.
        for c in 0..self.values.len() {
            if self.touched.get(c).copied().unwrap_or(false) {
                self.control_changed(c);
            }
        }
        self.modulate(0);
        self.bus_level = (0..buses)
            .map(|b| match b {
                0 => self.volume,
                _ => match self.bus_group.get(b - 1).map(|g| *g as usize) {
                    Some(g) if self.post.get(g).copied().unwrap_or(false) => {
                        self.groups.get(g).map_or(1.0, |g| g.volume)
                    }
                    _ => 1.0,
                },
            })
            .collect();
    }

    fn reset(&mut self) {
        for (i, v) in self.voices.iter_mut().enumerate() {
            *v = Voice::OFF;
            if let Some(s) = self.pool.slots.get(i) {
                s.stop();
            }
        }
        for fx in self.chains.iter_mut().flatten() {
            fx.reset();
        }
        self.limiter.reset();
        self.down = [false; 128];
        self.pedal = false;
        self.bend = 0.0;
    }

    fn set_param(&mut self, id: &str, value: f32) -> bool {
        let Some(c) = self.prog.controls.iter().position(|c| c.id == id) else { return false };
        let Some(ctl) = self.prog.controls.get(c) else { return false };
        let v = if value.is_nan() { ctl.default } else { value.clamp(ctl.min, ctl.max) };
        let v = if ctl.choices.is_empty() { v } else { v.round() };
        if let (Some(x), Some(t)) = (self.values.get_mut(c), self.touched.get_mut(c)) {
            *x = v;
            *t = true;
        }
        self.control_changed(c);
        true
    }

    fn param(&self, id: &str) -> Option<f32> {
        let c = self.prog.controls.iter().position(|c| c.id == id)?;
        self.values.get(c).copied()
    }

    fn note_on(&mut self, offset: usize, note: u8, velocity: u8) {
        self.events.push(offset, [0x90, note & 127, velocity.clamp(1, 127)]);
    }

    fn note_off(&mut self, offset: usize, note: u8) {
        self.events.push(offset, [0x80, note & 127, 0]);
    }

    fn midi(&mut self, offset: usize, msg: [u8; 3]) {
        self.events.push(offset, msg);
    }

    fn all_notes_off(&mut self) {
        self.events.push(0, [0xB0, 123, 0]);
    }

    fn tail_samples(&self) -> usize {
        let release = self.prog.zones.iter().map(|z| z.env.release).fold(0.0f32, f32::max).min(60.0);
        let fx = self.chains.iter().flatten().map(Fx::tail).fold(0.0f32, f32::max);
        ((release + fx + 0.1) * self.sr) as usize
    }

    fn process(&mut self, io: &mut [Vec<f32>], frames: usize) {
        let n = io.iter().map(Vec::len).min().unwrap_or(0).min(frames);
        let block = n.min(self.max_block);
        for ch in &mut self.buses {
            ch.iter_mut().take(block).for_each(|x| *x = 0.0);
        }
        run(self, io, block);
        let mut at = 0;
        while at < block {
            let end = (at + STEP).min(block);
            self.modulate(end - at);
            self.mix_down(at, end);
            at = end;
        }
        for (c, ch) in io.iter_mut().enumerate() {
            for (f, x) in ch.iter_mut().take(n).enumerate() {
                let l = self.buses.first().and_then(|m| m.get(f)).copied().unwrap_or(0.0);
                let r = self.buses.get(1).and_then(|m| m.get(f)).copied().unwrap_or(0.0);
                let y = match c {
                    0 => l,
                    1 => r,
                    _ => 0.5 * (l + r),
                };
                *x = if f < block && y.is_finite() { y } else { 0.0 };
            }
        }
    }
}
