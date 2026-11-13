//! The SFZ instrument: plays a [`Program`] the way Sforzando 1.982 (ARIA) does, as measured
//! against the plug-in and read from its engine (`docs/instruments/sfz.md`).
//!
//! Like ARIA it works in segments: events land on a multiple of four frames, and the stretch
//! between two events is cut into pieces of at most 256 frames. Controllers, LFOs, pitch and
//! filter settings take one value per segment; gains glide in a straight line across it; the
//! amplitude envelope runs per frame. Voices mix into a double-precision bus. Sforzando then
//! applies its own volume (CC 7) and pan (CC 10): the volume unless the file uses CC 7, the pan
//! (with its 3 dB make-up) only when the file uses neither controller; and last the file's
//! `<effect>`s.

use super::dsp::{self, Crush, Envelope, EqState, FilterState, LfoNState, LfoState, Wavetable};
use super::fx::Effect;
use super::region::*;
use crate::common::{MidiEvent, Rng, sane_rate, sort_events};
use crate::sampler::disk::{Loaded, Pool, Slot};
use soundcraft_dsp::{Plugin, PluginInfo, Transport};
use std::f32::consts::FRAC_PI_2;
use std::sync::Arc;

/// Sforzando's default polyphony.
pub(crate) const VOICES: usize = 64;
/// Voice slots: stolen voices fade out in the spare ones.
pub(crate) const SLOTS: usize = VOICES + 16;
/// Longest segment, frames.
const SEGMENT: usize = 256;
/// The player's pan stage makes up its law's 3 dB with exactly 3 dB, not √2.
const PAN_GAIN: f32 = 1.412_537_5;
/// Seconds the player's volume and pan take to follow CC 7 and CC 10.
const SLOT_RAMP: f32 = 0.05;
const MAX_EVENTS: usize = 1024;
/// Extended controllers.
const CC_BEND: usize = 128;
const CC_CHANAFT: usize = 129;
const CC_VELOCITY: usize = 131;
const CC_KEY: usize = 133;
const CC_GATE: usize = 134;
const CC_RANDOM: usize = 135;
const CC_BIPOLAR: usize = 136;
const CC_ALTERNATE: usize = 137;

/// What a voice's SFZ 2 LFOs and flex envelopes move in a segment, in the targets' units.
#[derive(Clone, Copy, Default)]
struct Moved {
    vol: f32,
    amp: f32,
    pan: f32,
    tune: f32,
    cutoff: [f32; 2],
    reso: [f32; 2],
}

/// A controller's hold on one of a voice's settings, gliding to its aim.
#[derive(Clone, Copy, Debug)]
struct ModState {
    cur: f32,
    aim: f32,
    inc: f32,
    left: u32,
}

struct Voice {
    on: bool,
    region: u32,
    key: u8,
    /// Velocity, 0..1.
    vel: f32,
    /// The note-on it belongs to.
    serial: u64,
    /// When it started: the oldest is stolen first.
    born: u64,
    /// Its key is down; or up but held by the sustain / sostenuto pedal.
    held: bool,
    sustained: bool,
    sostenuto: bool,
    /// Started by a key's release: nothing will release it.
    by_release: bool,
    /// Frames still to wait (`delay`), then beats (`delay_beats`).
    delay: u32,
    beats: f64,
    pos: f64,
    /// File rate / host rate.
    rate: f64,
    /// Cents from key tracking, tuning, velocity and chance.
    cents: f32,
    /// One past the last frame played.
    end: u64,
    /// Loop start and end (inclusive) while it loops.
    looping: Option<(u64, u64)>,
    /// The loop ends with the key (`loop_sustain`).
    loop_sustain: bool,
    /// Plays left after this one (`count`): the "loop" is then the whole play.
    passes: u32,
    /// Plays the file backwards (`direction=reverse`): frame i is the file's frames − 1 − i.
    reverse: bool,
    one_shot: bool,
    stereo: bool,
    generation: u32,
    /// Level from velocity, key tracking, crossfades and chance.
    gain: f32,
    /// Channel gains and width at the end of the last segment.
    now: Option<[f32; 3]>,
    env: Envelope,
    fileg: Option<(Envelope, f32)>,
    pitcheg: Option<(Envelope, f32)>,
    lfos: [LfoState; 3],
    /// SFZ 2 LFOs and flex envelopes, as [`Region::lfos`] and [`Region::egs`] list them.
    lfon: [LfoNState; MAX_LFOS],
    egn: [Envelope; MAX_EGS],
    /// A flex envelope (`egN_ampeg`) is its amplitude envelope.
    flex_amp: bool,
    filters: [Option<(FilterState, f32)>; 2],
    crush: Crush,
    eqs: [EqState; 3],
    mods: Vec<ModState>,
    /// A generator's phase.
    phase: f64,
    noise: Rng,
}

impl Voice {
    fn idle(mods: usize) -> Voice {
        Voice {
            on: false,
            region: 0,
            key: 0,
            vel: 0.0,
            serial: 0,
            born: 0,
            held: false,
            sustained: false,
            sostenuto: false,
            by_release: false,
            delay: 0,
            beats: 0.0,
            pos: 0.0,
            rate: 1.0,
            cents: 0.0,
            end: 0,
            looping: None,
            loop_sustain: false,
            passes: 0,
            reverse: false,
            one_shot: false,
            stereo: false,
            generation: 0,
            gain: 0.0,
            now: None,
            env: Envelope::OFF,
            fileg: None,
            pitcheg: None,
            lfos: [LfoState::START; 3],
            lfon: [LfoNState::OFF; MAX_LFOS],
            egn: [Envelope::OFF; MAX_EGS],
            flex_amp: false,
            filters: [None; 2],
            crush: Crush::START,
            eqs: [EqState::OFF; 3],
            mods: Vec::with_capacity(mods),
            phase: 0.0,
            noise: Rng::new(1),
        }
    }
}

/// What a modulation is worth with its controller at `x` (0..1; −1..1 for bipolar ones).
fn mod_value(m: &Mod, curves: &[Curve], x: f32) -> f32 {
    let shaped = match curves.get(usize::from(m.curve)) {
        // Random, bend and the like pass as they are through the plain curve.
        Some(c) if m.curve != 0 || (0.0..=1.0).contains(&x) => c.at(x),
        _ => x,
    };
    let v = m.depth * shaped;
    if m.step > 0.0 { (v / m.step).round() * m.step } else { v }
}

/// The sum (or for amplitude, the product) of every modulation of `target`, read once: what
/// settings fixed at the note-on use.
fn mods_now(r: &Region, curves: &[Curve], cc: &[f32; 256], target: Target) -> f32 {
    let values = r.mods.iter().filter(|m| m.target == target).map(|m| mod_value(m, curves, cc_of(cc, m.cc)));
    if target == Target::Amplitude { values.product() } else { values.sum() }
}

fn cc_of(cc: &[f32; 256], n: u16) -> f32 {
    cc.get(usize::from(n)).copied().unwrap_or(0.0)
}

/// A point of ARIA's 128-point crossfade tables: `t` of the way in, rounded to the nearest
/// point, or for controllers to the next one up. Key and velocity fades in a straight line
/// (`gain`) skip the table.
fn xfade_point(t: f32, by_cc: bool) -> f32 {
    let i = if by_cc { (127.0 * t - 1.0e-4).ceil() } else { (127.0 * t + 0.5).floor() };
    i.clamp(0.0, 127.0) / 127.0
}

/// The gain of a fade-in from `f.lo` to `f.hi` at `x`.
fn fade_in(f: &Fade, x: f32, power: bool, by_cc: bool) -> f32 {
    if x <= f.lo {
        return 0.0;
    } else if x >= f.hi {
        return 1.0;
    }
    let t = (x - f.lo) / (f.hi - f.lo);
    match (power, by_cc) {
        (true, _) => xfade_point(t, by_cc).sqrt(),
        (false, true) => xfade_point(t, true),
        (false, false) => t,
    }
}

fn fade_out(f: &Fade, x: f32, power: bool, by_cc: bool) -> f32 {
    if x <= f.lo {
        return 1.0;
    } else if x >= f.hi {
        return 0.0;
    }
    let t = (x - f.lo) / (f.hi - f.lo);
    match (power, by_cc) {
        // Controllers walk the table forwards; keys and velocities come at it from the far end.
        (true, true) => (1.0 - xfade_point(t, true)).sqrt(),
        (true, false) => xfade_point(1.0 - t, false).sqrt(),
        (false, true) => 1.0 - xfade_point(t, true),
        (false, false) => 1.0 - t,
    }
}

/// The time of an envelope's stage (0 delay .. 4 release) now, with velocity and controllers:
/// ARIA reads a stage's controllers when it starts.
fn stage_time(kind: EgKind, e: &Eg, r: &Region, curves: &[Curve], cc: &[f32; 256], vel: f32, stage: usize) -> f32 {
    let (base, by_vel, s) = match stage {
        0 => (e.delay, e.vel2delay, Stage::Delay),
        1 => (e.attack, e.vel2attack, Stage::Attack),
        2 => (e.hold, e.vel2hold, Stage::Hold),
        3 => (e.decay, e.vel2decay, Stage::Decay),
        _ => (e.release, e.vel2release, Stage::Release),
    };
    base + by_vel * vel + mods_now(r, curves, cc, Target::Eg(kind, s))
}

/// Lets a voice go: its envelopes release.
fn let_go(v: &mut Voice, prog: &Program, cc: &[f32; 256]) {
    let Some(r) = prog.regions.get(v.region as usize) else { return };
    if v.flex_amp {
        v.env.release();
    } else {
        v.env.release_in(stage_time(EgKind::Amp, &r.ampeg, r, &prog.curves, cc, v.vel, 4));
    }
    for (e, _) in v.fileg.iter_mut().chain(v.pitcheg.iter_mut()) {
        e.release();
    }
    v.egn.iter_mut().for_each(Envelope::release);
}

/// ARIA's velocity curve: (v/127)², or the file's `amp_velcurve_N` points joined by lines.
fn velocity_gain(r: &Region, vel: f32, track: f32) -> f32 {
    let curve = if r.velcurve.is_empty() {
        vel * vel
    } else {
        let v = vel * 127.0;
        let mut prev = (0.0, 0.0);
        let mut out = None;
        for p in r.velcurve.iter().map(|p| (f32::from(p.0), p.1)).chain(std::iter::once((127.0, 1.0))) {
            if v <= p.0 {
                let t = if p.0 > prev.0 { (v - prev.0) / (p.0 - prev.0) } else { 1.0 };
                out = Some(prev.1 + (p.1 - prev.1) * t);
                break;
            }
            prev = p;
        }
        out.unwrap_or(1.0)
    };
    // A negative tracking inverts, as in ARIA: louder for softer notes, with the sign flipped.
    if track >= 0.0 { 1.0 - track + track * curve } else { track * (1.0 - curve) }
}

pub struct SfzSampler {
    info: &'static PluginInfo,
    prog: Arc<Program>,
    pool: Arc<Pool>,
    sr: f32,
    max_block: usize,
    events: Vec<MidiEvent>,
    voices: Vec<Voice>,
    /// Controllers 0..1; from 128 on ARIA's extended ones (bend is −1..1).
    cc: [f32; 256],
    /// The mix bus, and one segment of a voice's source.
    mix: [Vec<f64>; 2],
    scratch: [Vec<f32>; 2],
    down: [bool; 128],
    /// Per key: the note-on's serial, velocity and frame time, for release samples.
    notes: [(u64, f32, u64); 128],
    /// Keys let go under the pedal: their release samples wait for it to lift.
    pending: [bool; 128],
    pedal: bool,
    sostenuto: bool,
    /// Per region: note-ons it matched, for `seq_position`.
    seq: Vec<u32>,
    /// Per region: its `on_ccN` range held last time.
    cc_gate: Vec<bool>,
    last_switch: Option<u8>,
    previous_key: Option<u8>,
    /// The last note-on's velocity, for `sw_vel=previous`.
    previous_vel: Option<f32>,
    /// The host's tempo: ARIA's 120 without one.
    tempo: f32,
    serial: u64,
    born: u64,
    /// Frames rendered since the start.
    clock: u64,
    rng: Rng,
    /// The player's volume and pan now, where they head, and frames left to get there.
    slot: [f32; 2],
    slot_aim: [f32; 2],
    slot_left: f32,
    effects: Vec<Effect>,
    /// The block after the player's stage, where the effects run.
    out: [Vec<f32>; 2],
}

impl SfzSampler {
    pub(crate) fn new(info: &'static PluginInfo, prog: Arc<Program>, pool: Arc<Pool>) -> SfzSampler {
        let mods = prog.regions.iter().map(|r| r.mods.len()).max().unwrap_or(0);
        let mut s = SfzSampler {
            info,
            sr: 48_000.0,
            max_block: 512,
            events: Vec::with_capacity(MAX_EVENTS),
            voices: (0..SLOTS).map(|_| Voice::idle(mods)).collect(),
            cc: [0.0; 256],
            mix: [Vec::new(), Vec::new()],
            scratch: [vec![0.0; SEGMENT], vec![0.0; SEGMENT]],
            down: [false; 128],
            notes: [(0, 0.0, 0); 128],
            pending: [false; 128],
            pedal: false,
            sostenuto: false,
            seq: vec![0; prog.regions.len()],
            cc_gate: vec![false; prog.regions.len()],
            last_switch: prog.sw_default,
            previous_key: None,
            previous_vel: None,
            tempo: 120.0,
            serial: 0,
            born: 0,
            clock: 0,
            rng: Rng::new(0x5F2A),
            slot: [0.0; 2],
            slot_aim: [0.0; 2],
            slot_left: 0.0,
            effects: prog.effects.iter().map(Effect::new).collect(),
            out: [Vec::new(), Vec::new()],
            prog,
            pool,
        };
        s.defaults();
        // The file's `set_ccN` values reach its effects at load; the other controllers do not.
        let sets: Vec<(u8, f32)> = s.prog.controls.iter().filter(|c| c.set).map(|c| (c.cc, c.default)).collect();
        for (cc, v) in sets {
            s.effect_cc(cc, v);
        }
        s.prepare(48_000.0, 512, 2);
        s
    }

    /// Controllers as the file sets them; the player's volume at 100 and pan in the middle.
    fn defaults(&mut self) {
        self.cc = [0.0; 256];
        if let Some(c) = self.cc.get_mut(7) {
            *c = 100.0 / 127.0;
        }
        if let Some(c) = self.cc.get_mut(10) {
            *c = 64.0 / 127.0;
        }
        for c in &self.prog.controls {
            if let Some(slot) = self.cc.get_mut(usize::from(c.cc)) {
                *slot = c.default;
            }
        }
    }

    /// The player's volume (a gain) and pan (0 left .. 1 right) for the current CC 7 and CC 10.
    fn slot_aim(&self) -> [f32; 2] {
        let volume = if self.prog.uses_cc7 { 1.0 } else { cc_of(&self.cc, 7).powi(2) };
        let cc = (cc_of(&self.cc, 10) * 127.0).round();
        // 63 and 64 are both the centre.
        let pan = if cc == 63.0 || cc == 64.0 { 0.5 } else { cc / 127.0 };
        [volume, pan]
    }

    /// Channel gains of the player's stage at volume and pan `s`.
    fn slot_gains(&self, s: [f32; 2]) -> [f32; 2] {
        if self.prog.uses_cc7 || self.prog.uses_cc10 {
            return [s[0]; 2];
        }
        [s[0] * PAN_GAIN * (s[1] * FRAC_PI_2).cos(), s[0] * PAN_GAIN * (s[1] * FRAC_PI_2).sin()]
    }

    fn file(&self, r: &Region) -> Option<&Loaded> {
        let Source::File(i) = r.source else { return None };
        self.pool.files.get(i as usize)?.data.get()?.as_ref().ok()
    }

    /// A slot for a new voice; past [`VOICES`] the oldest is cut.
    fn alloc(&mut self) -> usize {
        let playing = self.voices.iter().filter(|v| v.on && !v.env.releasing()).count();
        if playing >= VOICES
            && let Some(old) = self.voices.iter_mut().filter(|v| v.on && !v.env.releasing()).min_by_key(|v| v.born)
        {
            old.env.cut(0.006, SHAPE);
        }
        if let Some(i) = self.voices.iter().position(|v| !v.on) {
            return i;
        }
        self.voices
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| a.env.level.total_cmp(&b.env.level))
            .map_or(0, |(i, _)| i)
    }

    /// Whether region `r` answers this key and velocity with the controllers as they are.
    fn matches(&self, r: &Region, key: u8, vel: f32, chance: f32) -> bool {
        let sw = |k: Option<u8>| k.and_then(|k| self.down.get(usize::from(k))).copied();
        (r.keys.0..=r.keys.1).contains(&key)
            && vel >= r.vels.0
            && vel <= r.vels.1
            && chance >= r.rand.0
            && (chance < r.rand.1 || r.rand.1 >= 1.0)
            && r.ccs.iter().all(|(n, lo, hi)| (*lo..=*hi).contains(&cc_of(&self.cc, *n)))
            && (r.bend.0..=r.bend.1).contains(&cc_of(&self.cc, CC_BEND as u16))
            && self.tempo >= r.bpm.0
            && self.tempo < r.bpm.1
            && (r.chanaft.0..=r.chanaft.1).contains(&cc_of(&self.cc, CC_CHANAFT as u16))
            && r.sw_last.is_none_or(|(lo, hi)| self.last_switch.is_some_and(|k| (lo..=hi).contains(&k)))
            && sw(r.sw_down).is_none_or(|d| d)
            && sw(r.sw_up).is_none_or(|d| !d)
            && r.sw_previous.is_none_or(|k| self.previous_key == Some(k))
    }

    /// Starts region `ri` for `key`. `held`: seconds the key was down, for release samples.
    fn start(&mut self, ri: usize, key: u8, vel: f32, serial: u64, held: Option<f32>) {
        let prog = Arc::clone(&self.prog);
        let Some(r) = prog.regions.get(ri) else { return };
        let sr = self.sr;
        // Voices this region's group turns off; then the limits on its own.
        for w in self.voices.iter_mut().filter(|w| w.on && w.serial != serial) {
            let Some(wr) = prog.regions.get(w.region as usize) else { continue };
            if wr.off_by == Some(r.group) {
                match wr.off_mode {
                    OffMode::Fast => w.env.cut(wr.off_time, wr.off_shape),
                    OffMode::Normal => let_go(w, &prog, &self.cc),
                }
            }
        }
        if r.source == Source::Silence {
            return;
        }
        let same_group = |w: &Voice| {
            w.on && !w.env.releasing() && prog.regions.get(w.region as usize).is_some_and(|x| x.group == r.group)
        };
        // Measured: without a group of its own a region's `note_polyphony` cuts nothing.
        if let Some(limit) = r.note_polyphony.filter(|_| r.group != 0) {
            let on_key = |w: &Voice| same_group(w) && w.key == key && w.serial != serial;
            while self.voices.iter().filter(|w| on_key(w)).count() as u32 >= limit {
                let masked = |w: &&mut Voice| on_key(w) && (!r.note_selfmask || w.vel <= vel);
                match self.voices.iter_mut().filter(masked).min_by_key(|w| w.born) {
                    Some(w) => w.env.cut(r.off_time, r.off_shape),
                    None => break,
                }
            }
        }
        if let Some(limit) = r.polyphony {
            while self.voices.iter().filter(|w| same_group(w) && w.serial != serial).count() as u32 >= limit.max(1) {
                match self.voices.iter_mut().filter(|w| same_group(w) && w.serial != serial).min_by_key(|w| w.born) {
                    Some(w) => w.env.cut(r.off_time, r.off_shape),
                    None => break,
                }
            }
        }
        let curves = &prog.curves;
        let cc = self.cc;
        let now = |t: Target| mods_now(r, curves, &cc, t);
        let mut chance = || self.rng.next() as f32 / u32::MAX as f32;
        let (c_delay, c_offset, c_pitch, c_amp, c_fil) = (chance(), chance(), chance(), chance(), chance());
        // Level.
        let track = (r.amp_veltrack + now(Target::VelTrack)).clamp(-1.0, 1.0);
        let k = f32::from(key);
        let mut db = r.amp_keytrack * (k - f32::from(r.amp_keycenter)) + r.amp_random * c_amp;
        if let Some(secs) = held {
            db -= r.rt_decay * secs;
        }
        let mut gain = velocity_gain(r, vel, track) * 10f32.powf(db / 20.0);
        gain *= r.xfin_key.map_or(1.0, |f| fade_in(&f, k, r.xf_key_power, false));
        gain *= r.xfout_key.map_or(1.0, |f| fade_out(&f, k, r.xf_key_power, false));
        gain *= r.xfin_vel.map_or(1.0, |f| fade_in(&f, vel, r.xf_vel_power, false));
        gain *= r.xfout_vel.map_or(1.0, |f| fade_out(&f, vel, r.xf_vel_power, false));
        // Pitch.
        let center = f32::from(r.keycenter.unwrap_or(60));
        let cents = (k - center) * r.keytrack
            + r.tune
            + r.tune_levels.iter().sum::<f32>()
            + r.transpose * 100.0
            + r.pitch_veltrack * vel
            + r.pitch_random * c_pitch;
        // Envelopes: velocity and controllers move their times, once.
        let eg = |kind: EgKind, e: &Eg| {
            let m = |s: Stage| now(Target::Eg(kind, s));
            let time = |stage: usize| stage_time(kind, e, r, curves, &cc, vel, stage);
            Eg {
                delay: time(0),
                attack: time(1),
                hold: time(2),
                decay: time(3),
                sustain: e.sustain + e.vel2sustain * vel + m(Stage::Sustain),
                release: time(4),
                depth: e.depth + e.vel2depth * vel + m(Stage::Depth),
                ..*e
            }
        };
        let side = |kind: EgKind, e: &Eg| {
            e.used.then(|| {
                let e = eg(kind, e);
                (Envelope::start(&e, e.start * 0.01, sr), e.depth)
            })
        };
        let delay_secs = (r.delay + r.delay_random * c_delay + now(Target::Delay)).clamp(0.0, 100.0);
        let mut v = Voice {
            on: true,
            region: ri as u32,
            key,
            vel,
            serial,
            born: self.born,
            held: held.is_none(),
            by_release: held.is_some(),
            delay: ((delay_secs * sr) as u32) & !3,
            beats: f64::from(r.delay_beats),
            cents,
            gain,
            env: Envelope::start(&eg(EgKind::Amp, &r.ampeg), 0.0, sr),
            fileg: side(EgKind::Fil, &r.fileg),
            pitcheg: side(EgKind::Pitch, &r.pitcheg),
            one_shot: r.loop_mode == LoopMode::OneShot || r.count > 0,
            phase: Wavetable::of(r.source).map_or(0.0, |t| t.phase),
            noise: Rng::new(self.rng.next()),
            ..Voice::idle(0)
        };
        // SFZ 2 LFOs and flex envelopes: their controllers read now.
        for (i, (l, s)) in r.lfos.iter().zip(v.lfon.iter_mut()).enumerate() {
            let m = |p: LfoParam| now(Target::LfoN(i as u8, p));
            let wave = l.waves.first().map_or(0, |w| w.wave) as f32 + m(LfoParam::Wave);
            *s = LfoNState::start(
                l,
                wave,
                l.delay + m(LfoParam::Delay),
                l.fade + m(LfoParam::Fade),
                l.phase + m(LfoParam::Phase),
                sr,
                &mut v.noise,
            );
        }
        for (i, (e, s)) in r.egs.iter().zip(v.egn.iter_mut()).enumerate() {
            let mut points = [(0.0f32, 0.0f32); MAX_POINTS];
            for (k, (p, q)) in e.points.iter().zip(points.iter_mut()).enumerate() {
                let m = |p: EgParam| now(Target::EgN(i as u8, p));
                *q = ((p.level + m(EgParam::Level(k as u8))).clamp(-1.0, 1.0), p.time + m(EgParam::Time(k as u8)));
            }
            let env =
                Envelope::flex(e, points.get(..e.points.len()).unwrap_or_default(), (r.off_time, r.off_shape), sr);
            if e.ampeg {
                (v.env, v.flex_amp) = (env, true);
            } else {
                *s = env;
            }
        }
        for (slot, f) in v.filters.iter_mut().zip(&r.filters) {
            if f.cutoff.is_some() {
                let cents = f.keytrack * (k - f32::from(f.keycenter)) + f.veltrack * vel + f.random * c_fil;
                *slot = Some((FilterState::new(f, sr), cents));
            }
        }
        for (i, (slot, e)) in v.eqs.iter_mut().zip(&r.eqs).enumerate() {
            let gain = e.gain + e.vel2gain * vel + now(Target::EqGain(i as u8));
            let freq = e.freq + e.vel2freq * vel + now(Target::EqFreq(i as u8));
            *slot = EqState::new(freq, e.bw, gain, sr);
        }
        let i = self.alloc();
        if let Source::File(fi) = r.source {
            let Some(d) = self.file(r) else { return };
            let (frames, head, streams) = (d.frames, d.head_len(), d.stream.is_some());
            let end = match r.end {
                Some(e) if e <= 0 => return,
                Some(e) => (e as u64).saturating_add(1).min(frames),
                None => frames,
            };
            let mut offset =
                r.offset + (r.offset_random as f32 * c_offset) as f64 + f64::from(now(Target::Offset).max(0.0));
            if r.offset_percent {
                offset *= frames as f64 / 100.0;
            }
            let start = (offset as u64).min(frames.saturating_sub(1));
            if start >= end {
                return;
            }
            // Loop points: the region's, else the file's own; unset `loop_mode` follows the file.
            let points = (
                r.loop_start.or(d.looped.map(|l| l.0)).unwrap_or(0),
                r.loop_end.or(d.looped.map(|l| l.1)).unwrap_or(frames.saturating_sub(1)),
            );
            let wanted = match r.loop_mode {
                LoopMode::Continuous | LoopMode::Sustain => true,
                LoopMode::Auto => d.looped.is_some(),
                LoopMode::NoLoop | LoopMode::OneShot => false,
            };
            v.looping = Some(points).filter(|(s, e)| wanted && s < e && *e < head && *e < end && start <= *e);
            v.loop_sustain = r.loop_mode == LoopMode::Sustain;
            // `count`: the whole play repeats, nothing else loops.
            if r.count > 0 {
                v.looping = (r.count > 1 && end <= head).then(|| (start, end.saturating_sub(1)));
                v.passes = r.count - 1;
            }
            v.reverse = r.reverse;
            v.stereo = d.head.len() > 1;
            v.rate = f64::from(d.rate) / f64::from(sr);
            v.pos = start as f64;
            v.end = end;
            v.generation = match self.pool.slots.get(i) {
                Some(s) if streams && v.looping.is_none() && end > head => s.request(fi, head),
                Some(s) => {
                    s.stop();
                    0
                }
                None => 0,
            };
        } else if let Some(s) = self.pool.slots.get(i) {
            s.stop();
        }
        self.born = self.born.wrapping_add(1);
        if let Some(slot) = self.voices.get_mut(i) {
            // Keep the slot's modulation list: it is sized for the largest region.
            let mut mods = std::mem::take(&mut slot.mods);
            mods.clear();
            for m in &r.mods {
                let x = mod_value(m, curves, cc_of(&cc, m.cc));
                if mods.len() < mods.capacity() {
                    mods.push(ModState { cur: x, aim: x, inc: 0.0, left: 0 });
                }
            }
            v.mods = mods;
            // ARIA's crusher keeps the frame its voice last held: a new note starts on it.
            v.crush = slot.crush.restart();
            *slot = v;
        }
    }

    fn note_on(&mut self, key: u8, velocity: u8) {
        let prog = Arc::clone(&self.prog);
        let vel = f32::from(velocity) / 127.0;
        let chance = self.rng.next() as f32 / u32::MAX as f32;
        for (n, x) in [
            (CC_VELOCITY, vel),
            (CC_KEY, f32::from(key) / 127.0),
            (CC_GATE, 1.0),
            (CC_RANDOM, chance),
            (CC_BIPOLAR, self.rng.noise()),
            (CC_ALTERNATE, 1.0 - cc_of(&self.cc, CC_ALTERNATE as u16)),
        ] {
            if let Some(c) = self.cc.get_mut(n) {
                *c = x;
            }
        }
        if prog.sw_range.is_some_and(|(lo, hi)| (lo..=hi).contains(&key)) {
            self.last_switch = Some(key);
        }
        let others = self.down.iter().enumerate().any(|(k, d)| *d && k != usize::from(key));
        let serial = self.serial;
        self.serial = self.serial.wrapping_add(1);
        if let Some(d) = self.down.get_mut(usize::from(key)) {
            *d = true;
        }
        if let Some(n) = self.notes.get_mut(usize::from(key)) {
            *n = (serial, vel, self.clock);
        }
        if let Some(p) = self.pending.get_mut(usize::from(key)) {
            *p = false;
        }
        for (i, r) in prog.regions.iter().enumerate() {
            let wanted = match r.trigger {
                Trigger::Attack => true,
                Trigger::First => !others,
                Trigger::Legato => others,
                Trigger::Release | Trigger::ReleaseKey => false,
            };
            let vel = if r.sw_vel_previous { self.previous_vel.unwrap_or(vel) } else { vel };
            if wanted && self.matches(r, key, vel, chance) && self.in_turn(i, r) {
                self.start(i, key, vel, serial, None);
            }
        }
        self.previous_vel = Some(vel);
        self.previous_key = Some(key);
    }

    /// Counts a note for region `i`'s round robin and says whether it is its turn.
    fn in_turn(&mut self, i: usize, r: &Region) -> bool {
        if r.seq_length <= 1 {
            return true;
        }
        let Some(count) = self.seq.get_mut(i) else { return true };
        let at = *count % r.seq_length;
        *count = count.wrapping_add(1);
        at + 1 == r.seq_position
    }

    fn note_off(&mut self, key: u8) {
        match self.down.get_mut(usize::from(key)) {
            Some(d) if *d => *d = false,
            _ => return,
        }
        if !self.down.iter().any(|d| *d)
            && let Some(c) = self.cc.get_mut(CC_GATE)
        {
            *c = 0.0;
        }
        let pedal = self.pedal;
        let prog = Arc::clone(&self.prog);
        for v in self.voices.iter_mut().filter(|v| v.on && v.key == key && v.held) {
            v.held = false;
            if v.one_shot {
                continue;
            }
            if pedal {
                v.sustained = true;
            } else if !v.sostenuto {
                let_go(v, &prog, &self.cc);
            }
        }
        self.release_samples(key, Trigger::ReleaseKey);
        // Release samples play when the note ends: under the pedal, when it lifts.
        match self.pending.get_mut(usize::from(key)) {
            Some(p) if pedal => *p = true,
            _ => self.release_samples(key, Trigger::Release),
        }
    }

    /// Starts the regions of `kind` (release triggers) for the last note on `key`.
    fn release_samples(&mut self, key: u8, kind: Trigger) {
        let prog = Arc::clone(&self.prog);
        let (serial, vel, since) = self.notes.get(usize::from(key)).copied().unwrap_or_default();
        let held = self.clock.saturating_sub(since) as f32 / self.sr;
        let sounding = self.voices.iter().any(|v| v.on && v.serial == serial && !v.by_release);
        let chance = self.rng.next() as f32 / u32::MAX as f32;
        for (i, r) in prog.regions.iter().enumerate() {
            if r.trigger == kind && (sounding || r.rt_dead) && self.matches(r, key, vel, chance) && self.in_turn(i, r) {
                self.start(i, key, vel, serial, Some(held));
            }
        }
    }

    fn all_off(&mut self) {
        self.pedal = false;
        self.sostenuto = false;
        self.pending = [false; 128];
        self.down = [false; 128];
        let prog = Arc::clone(&self.prog);
        for v in self.voices.iter_mut().filter(|v| v.on) {
            (v.held, v.sustained, v.sostenuto) = (false, false, false);
            let_go(v, &prog, &self.cc);
        }
    }

    /// Controller `n` as an effect's parameter: CC `param_offset + i` is parameter `i`.
    fn effect_cc(&mut self, n: u8, value: f32) {
        for (fx, def) in self.effects.iter_mut().zip(&self.prog.effects) {
            let i = usize::from(n).wrapping_sub(usize::from(def.param_offset));
            if i < fx.params() {
                fx.set(i, value);
            }
        }
    }

    fn control(&mut self, n: u8, value: f32) {
        let prog = Arc::clone(&self.prog);
        if let Some(c) = self.cc.get_mut(usize::from(n)) {
            *c = value;
        }
        self.effect_cc(n, value);
        if n == prog.sustain_cc {
            let was = std::mem::replace(&mut self.pedal, value >= prog.sustain_lo && value > 0.0);
            if was && !self.pedal {
                for v in self.voices.iter_mut().filter(|v| v.on && v.sustained) {
                    v.sustained = false;
                    if !v.sostenuto {
                        let_go(v, &prog, &self.cc);
                    }
                }
                for key in 0..128u8 {
                    if self.pending.get_mut(usize::from(key)).is_some_and(std::mem::take) {
                        self.release_samples(key, Trigger::Release);
                    }
                }
            }
        }
        if n == prog.sostenuto_cc {
            let was = std::mem::replace(&mut self.sostenuto, value >= prog.sostenuto_lo && value > 0.0);
            if !was && self.sostenuto {
                self.voices.iter_mut().filter(|v| v.on && v.held).for_each(|v| v.sostenuto = true);
            } else if was && !self.sostenuto {
                for v in self.voices.iter_mut().filter(|v| v.on && v.sostenuto) {
                    v.sostenuto = false;
                    if !v.held && !v.sustained {
                        let_go(v, &prog, &self.cc);
                    }
                }
            }
        }
        if matches!(n, 120 | 123) {
            self.all_off();
        }
        // Regions a controller starts: when it moves into their `on_loccN`..`on_hiccN`.
        for (i, r) in prog.regions.iter().enumerate().filter(|(_, r)| !r.on_ccs.is_empty()) {
            let inside = r.on_ccs.iter().all(|(c, lo, hi)| (*lo..=*hi).contains(&cc_of(&self.cc, *c)));
            let was = self.cc_gate.get_mut(i).is_some_and(|g| std::mem::replace(g, inside));
            if inside && !was {
                let key = r.keycenter.unwrap_or(60);
                let serial = self.serial;
                self.serial = self.serial.wrapping_add(1);
                self.start(i, key, 1.0, serial, Some(0.0));
            }
        }
    }

    fn handle(&mut self, msg: [u8; 3]) {
        let [_, d1, d2] = msg.map(|b| b & 0x7F);
        match msg[0] & 0xF0 {
            0x90 if d2 > 0 => self.note_on(d1, d2),
            0x80 | 0x90 => self.note_off(d1),
            0xB0 => self.control(d1, f32::from(d2) / 127.0),
            0xD0 => {
                if let Some(c) = self.cc.get_mut(CC_CHANAFT) {
                    *c = f32::from(d1) / 127.0;
                }
            }
            0xE0 => {
                if let Some(c) = self.cc.get_mut(CC_BEND) {
                    *c = ((i32::from(d2) << 7 | i32::from(d1)) - 8192) as f32 / 8192.0;
                }
            }
            _ => {}
        }
    }

    /// Renders frames `from..to` (one segment) of every voice into the mix bus.
    fn render(&mut self, from: usize, to: usize) {
        let Self { prog, pool, voices, cc, mix, scratch, sr, tempo, .. } = self;
        let [ml, mr] = mix;
        let (Some(ml), Some(mr)) = (ml.get_mut(from..to), mr.get_mut(from..to)) else { return };
        let [sl, sr_buf] = scratch;
        for (i, v) in voices.iter_mut().enumerate().filter(|(_, v)| v.on) {
            let Some(r) = prog.regions.get(v.region as usize) else {
                v.on = false;
                continue;
            };
            let file = match r.source {
                Source::File(f) => pool.files.get(f as usize).and_then(|f| f.data.get()).and_then(|d| d.as_ref().ok()),
                _ => None,
            };
            if matches!(r.source, Source::File(_)) && file.is_none() {
                v.on = false;
            } else {
                render_voice(
                    v,
                    r,
                    prog,
                    file,
                    pool.slots.get(i),
                    cc,
                    (*sr, *tempo),
                    (&mut *ml, &mut *mr),
                    (&mut *sl, &mut *sr_buf),
                );
            }
            if !v.on
                && let Some(s) = pool.slots.get(i)
            {
                s.stop();
            }
        }
        self.clock += (to - from) as u64;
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

/// Adds one segment of voice `v` to the bus.
#[allow(clippy::too_many_arguments)]
fn render_voice(
    v: &mut Voice,
    r: &Region,
    prog: &Program,
    file: Option<&Loaded>,
    slot: Option<&Slot>,
    cc: &[f32; 256],
    (sr, tempo): (f32, f32),
    bus: (&mut [f64], &mut [f64]),
    scratch: (&mut [f32], &mut [f32]),
) {
    let n = bus.0.len();
    if v.delay as usize >= n {
        v.delay -= n as u32;
        return;
    }
    // `delay_beats` counts down in beats, a segment's worth at a time, after `delay`.
    if v.delay == 0 && v.beats > 0.0 {
        let tempo = f64::from(tempo);
        let segment = tempo * (1.0 / 60.0) / f64::from(sr) * n as f64;
        if segment <= v.beats {
            v.beats -= segment;
            return;
        }
        let frames = ((v.beats * (60.0 / tempo) * f64::from(sr)) as u32) & !3;
        v.beats = 0.0;
        if frames as usize >= n {
            v.on = false;
            return;
        }
        v.delay = frames;
    }
    let skip = v.delay as usize;
    v.delay = 0;
    let frames = n - skip;
    let (Some(bl), Some(br)) = (bus.0.get_mut(skip..), bus.1.get_mut(skip..)) else { return };
    let (Some(sl), Some(sr_buf)) = (scratch.0.get_mut(..frames), scratch.1.get_mut(..frames)) else { return };

    // Controllers: each modulation glides to where its controller is now.
    let (mut vol, mut amp, mut pan, mut width, mut tune) = (0.0f32, 1.0f32, 0.0f32, 0.0f32, 0.0f32);
    let (mut cutoff, mut reso) = ([0.0f32; 2], [0.0f32; 2]);
    let (mut lfo_depth, mut lfo_freq) = ([0.0f32; 3], [0.0f32; 3]);
    let mut lfon_freq = [0.0f32; MAX_LFOS];
    let (mut bitred, mut decim) = (0.0f32, 0.0f32);
    // Links' depths: their controllers add to them, or for amplitude multiply them.
    let mut depth = [0.0f32; MAX_LINKS];
    depth.iter_mut().zip(&r.links).for_each(|(d, l)| *d = l.depth);
    for (m, s) in r.mods.iter().zip(v.mods.iter_mut()) {
        let aim = mod_value(m, &prog.curves, cc_of(cc, m.cc));
        // Chance and the note's own velocity and key stay as they were at the note-on.
        if aim != s.aim && !matches!(m.cc, 131..=137) {
            s.aim = aim;
            let ramp = m.smooth * 0.001 * sr;
            if ramp >= 1.0 {
                s.left = ramp as u32;
                s.inc = (aim - s.cur) / ramp.floor();
            } else {
                (s.cur, s.left) = (aim, 0);
            }
        }
        if s.left > 0 {
            let k = s.left.min(frames as u32);
            s.cur += s.inc * k as f32;
            s.left -= k;
            if s.left == 0 {
                s.cur = s.aim;
            }
        }
        let kind = |k: EgKind| k as usize;
        match m.target {
            Target::Volume => vol += s.cur,
            Target::Amplitude => amp *= s.cur,
            Target::Pan => pan += s.cur,
            Target::Width => width += s.cur,
            Target::Tune => tune += s.cur,
            Target::Cutoff(f) => cutoff[usize::from(f.min(1))] += s.cur,
            Target::Resonance(f) => reso[usize::from(f.min(1))] += s.cur,
            Target::LfoDepth(k) => lfo_depth[kind(k)] += s.cur,
            Target::LfoFreq(k) => lfo_freq[kind(k)] += s.cur,
            Target::Bitred => bitred += s.cur,
            Target::Decim => decim += s.cur,
            Target::LfoN(i, LfoParam::Freq) => {
                if let Some(f) = lfon_freq.get_mut(usize::from(i)) {
                    *f += s.cur;
                }
            }
            Target::Link(i) => {
                if let (Some(d), Some(l)) = (depth.get_mut(usize::from(i)), r.links.get(usize::from(i))) {
                    if l.target == Target::Amplitude { *d *= s.cur } else { *d += s.cur }
                }
            }
            _ => {}
        }
    }
    // Dynamic envelopes (`ampeg_dynamic`, `egN_dynamic`): the stage playing follows its time's
    // controllers, keeping what it has played.
    if r.ampeg_dynamic
        && !v.flex_amp
        && let Some(k) = v.env.running()
    {
        let t = stage_time(EgKind::Amp, &r.ampeg, r, &prog.curves, cc, v.vel, k);
        if t != v.env.time() {
            v.env.retime(t);
        }
    }
    for (i, e) in r.egs.iter().enumerate().filter(|(_, e)| e.dynamic) {
        let env = if e.ampeg { Some(&mut v.env) } else { v.egn.get_mut(i) };
        if let Some(env) = env
            && let Some(k) = env.running()
        {
            let t = e.points.get(k).map_or(0.0, |p| p.time)
                + mods_now(r, &prog.curves, cc, Target::EgN(i as u8, EgParam::Time(k as u8)));
            if t != env.time() {
                env.retime(t);
            }
        }
    }
    // LFOs and the pitch and filter envelopes: one value for the segment.
    let lfo = |i: usize, l: &Lfo, state: &mut LfoState| {
        let depth = l.depth + lfo_depth.get(i).copied().unwrap_or(0.0);
        if depth == 0.0 {
            0.0
        } else {
            depth * state.step(l, l.freq + lfo_freq.get(i).copied().unwrap_or(0.0), frames, sr)
        }
    };
    let [amp_lfo, fil_lfo, pitch_lfo] = &mut v.lfos;
    let amp_db = lfo(0, &r.amplfo, amp_lfo);
    let fil_cents = lfo(1, &r.fillfo, fil_lfo);
    let pitch_cents = lfo(2, &r.pitchlfo, pitch_lfo);
    // A new voice's filters start where their modulators start, then glide.
    let fileg0 = v.fileg.as_ref().map_or(0.0, |(e, depth)| e.level as f32 * *depth);
    let fileg = v.fileg.as_mut().map_or(0.0, |(e, depth)| e.advance(frames) * *depth);
    let pitcheg = v.pitcheg.as_mut().map_or(0.0, |(e, depth)| e.advance(frames) * *depth);
    // SFZ 2 LFOs and flex envelopes, and what they move through their links. A new voice also
    // needs where they start, for its first glide.
    let mut lfon = [0.0f32; MAX_LFOS];
    let mut egn = [0.0f32; MAX_EGS];
    let start = v.now.is_none().then(|| {
        let mut l = [0.0f32; MAX_LFOS];
        for ((lfo, s), o) in r.lfos.iter().zip(v.lfon.iter_mut()).zip(l.iter_mut()) {
            *o = s.step(lfo, lfo.freq, 0, sr, &mut v.noise);
        }
        let mut e = [0.0f32; MAX_EGS];
        e.iter_mut().zip(&v.egn).for_each(|(o, env)| *o = env.level as f32);
        (l, e)
    });
    for (i, ((lfo, s), o)) in r.lfos.iter().zip(v.lfon.iter_mut()).zip(lfon.iter_mut()).enumerate() {
        *o = s.step(lfo, lfo.freq + lfon_freq.get(i).copied().unwrap_or(0.0), frames, sr, &mut v.noise);
    }
    for ((e, env), o) in r.egs.iter().zip(v.egn.iter_mut()).zip(egn.iter_mut()) {
        if !e.ampeg {
            *o = env.advance(frames);
        }
    }
    let linked = |lfon: &[f32; MAX_LFOS], egn: &[f32; MAX_EGS]| {
        let mut m = Moved { amp: 1.0, ..Moved::default() };
        for (l, d) in r.links.iter().zip(depth) {
            let g = match l.from {
                Gen::Lfo(i) => lfon.get(usize::from(i)),
                Gen::Eg(i) => egn.get(usize::from(i)),
            };
            let x = d * g.copied().unwrap_or(0.0);
            match l.target {
                Target::Volume => m.vol += x,
                Target::Amplitude => m.amp *= x,
                Target::Pan => m.pan += x,
                Target::Tune => m.tune += x,
                Target::Cutoff(f) => m.cutoff[usize::from(f.min(1))] += x,
                Target::Resonance(f) => m.reso[usize::from(f.min(1))] += x,
                _ => {}
            }
        }
        m
    };
    let moved = linked(&lfon, &egn);
    let moved0 = start.map(|(l, e)| linked(&l, &e));

    // Pitch: bend moves in `bend_step`s.
    let bend = cc_of(cc, CC_BEND as u16);
    let mut bent = if bend >= 0.0 { bend * r.bend_up } else { -bend * r.bend_down };
    if r.bend_step > 1.0 {
        bent = (bent / r.bend_step).round() * r.bend_step;
    }
    // As ARIA: the note's cents and the modulations' in double, 2^(c/1200) by `pow`.
    let moved_cents = f64::from(bent + tune + pitcheg + pitch_cents + moved.tune);
    let ratio = 2f64.powf((moved_cents + f64::from(v.cents)) * (1.0 / 1200.0));
    let mut finished = false;
    match (r.source, file) {
        (Source::File(_), Some(d)) => {
            let slot = slot.filter(|_| v.generation != 0);
            let avail = slot.map_or(0, |s| s.available(v.generation));
            // ARIA keeps the step as a float; steps past 16 play nothing.
            let step = f64::from((v.rate * ratio) as f32);
            if !(step > 0.0 && step <= 16.0) {
                v.on = false;
                return;
            }
            if v.loop_sustain && !(v.held || v.sustained || v.sostenuto) {
                v.looping = None;
            }
            let (end, reverse, frames_in) = (v.end, v.reverse, d.frames);
            let at = |i: i64, lp: Option<(u64, u64)>| -> (f32, f32) {
                if i < 0 {
                    return (0.0, 0.0);
                }
                let mut i = i as u64;
                if let Some((s, e)) = lp
                    && i > e
                {
                    i = s + (i - e - 1) % (e - s + 1);
                }
                match (i >= end, reverse) {
                    (true, _) => (0.0, 0.0),
                    (false, true) => raw(d, slot, avail, frames_in.saturating_sub(1).saturating_sub(i)),
                    (false, false) => raw(d, slot, avail, i),
                }
            };
            // At its own pitch ARIA copies, from the nearest frame.
            let copy = step == 1.0;
            // A segment that would pass the last frame plays ((last − pos)/step + 2) & ~3 frames
            // and ends the voice.
            let last = end.saturating_sub(1) as f64;
            let mut play = frames;
            if v.looping.is_none() && v.pos + frames as f64 * step > last {
                play = ((((last - v.pos) / step + 2.0) as i64) & !3).clamp(0, frames as i64) as usize;
                finished = true;
                sl.iter_mut().chain(sr_buf.iter_mut()).for_each(|x| *x = 0.0);
            }
            for (a, b) in sl.iter_mut().zip(sr_buf.iter_mut()).take(play) {
                let (i, t) = if copy {
                    ((v.pos + 0.5).floor(), 0.0)
                } else {
                    let i = v.pos.floor();
                    (i, (v.pos - i) as f32)
                };
                let i = i as i64;
                let p1 = at(i, v.looping);
                if t == 0.0 {
                    (*a, *b) = p1;
                } else {
                    // Catmull-Rom through the four frames around the position.
                    let (p0, p2, p3) = (at(i - 1, v.looping), at(i + 1, v.looping), at(i + 2, v.looping));
                    let cubic = |y0: f32, y1: f32, y2: f32, y3: f32| {
                        y1 + 0.5
                            * t
                            * (y2 - y0 + t * (2.0 * y0 - 5.0 * y1 + 4.0 * y2 - y3 + t * (3.0 * (y1 - y2) + y3 - y0)))
                    };
                    *a = cubic(p0.0, p1.0, p2.0, p3.0);
                    *b = cubic(p0.1, p1.1, p2.1, p3.1);
                }
                v.pos += step;
                if let Some((s, e)) = v.looping
                    && v.pos >= (e + 1) as f64
                {
                    v.pos -= (e - s + 1) as f64;
                    if v.passes > 0 {
                        v.passes -= 1;
                        if v.passes == 0 {
                            v.looping = None;
                        }
                    }
                }
            }
            if let Some(s) = slot {
                s.release_before((v.pos as u64).saturating_sub(3));
            }
        }
        (Source::Sine | Source::Saw | Source::Square | Source::Triangle, _) => {
            // ARIA's note table: 8.1757989… Hz at key 0, each key the one before × 2^(1/12).
            let center = r.keycenter.unwrap_or(60);
            let hz = (0..center).fold(8.175_798_915_643_709, |f, _| f * 1.059_463_094_359_295_3);
            if r.source == Source::Sine {
                v.phase = dsp::sine(hz * 1024.0 / f64::from(sr) * ratio, v.phase, sl);
            } else if let Some(table) = Wavetable::of(r.source) {
                match table.render(hz / f64::from(sr) * ratio, v.phase, sl) {
                    Some(phase) => v.phase = phase,
                    None => {
                        v.on = false;
                        return;
                    }
                }
            }
            sr_buf.copy_from_slice(sl);
        }
        (Source::Noise, _) => {
            for (a, b) in sl.iter_mut().zip(sr_buf.iter_mut()) {
                *a = v.noise.noise();
                *b = *a;
            }
        }
        _ => {
            v.on = false;
            return;
        }
    }
    if r.crush {
        v.crush.process(bitred, decim, sr, sl, sr_buf);
    }
    for (i, f) in r.filters.iter().enumerate() {
        if let Some(Some((state, track))) = v.filters.get_mut(i) {
            let by = |a: &[f32; 2], b: &[f32; 2]| a.get(i).copied().unwrap_or(0.0) + b.get(i).copied().unwrap_or(0.0);
            if let Some(m) = &moved0 {
                state.aim(*track + by(&cutoff, &m.cutoff) + fileg0, f.resonance + by(&reso, &m.reso), f.gain);
            }
            state.aim(
                *track + by(&cutoff, &moved.cutoff) + fileg + fil_cents,
                f.resonance + by(&reso, &moved.reso),
                f.gain,
            );
            state.process(sl, sr_buf);
        }
    }
    for eq in v.eqs.iter_mut().filter(|e| e.on) {
        eq.process(sl, sr_buf);
    }

    // Level and place: aims for the end of the segment, reached in a straight line.
    let (key, vel, base) = (f32::from(v.key), v.vel, v.gain);
    let place = |m: &Moved, amp_db: f32| {
        let db = r.volume + r.volume_levels.iter().sum::<f32>() + vol + amp_db + m.vol;
        let mut gain =
            base * 10f32.powf(db / 20.0) * r.amplitude * r.amplitude_levels.iter().product::<f32>() * amp * m.amp;
        for (n, f) in &r.xfin_cc {
            gain *= fade_in(f, cc_of(cc, *n), r.xf_cc_power, true);
        }
        for (n, f) in &r.xfout_cc {
            gain *= fade_out(f, cc_of(cc, *n), r.xf_cc_power, true);
        }
        let place = r.pan
            + r.pan_levels.iter().sum::<f32>()
            + pan
            + m.pan
            + r.pan_keytrack * (key - f32::from(r.pan_keycenter))
            + r.pan_veltrack * vel;
        let p = (place.clamp(-100.0, 100.0) + 100.0) / 200.0;
        let (pl, pr) = match r.pan_law {
            PanLaw::Mma => ((p * FRAC_PI_2).cos(), (p * FRAC_PI_2).sin()),
            PanLaw::Balance => ((2.0 * (1.0 - p)).min(1.0), (2.0 * p).min(1.0)),
        };
        [gain * pl, gain * pr, r.width + width]
    };
    let aim = place(&moved, amp_db);
    // A new voice starts where its LFOs and envelopes start.
    let from = v.now.unwrap_or_else(|| start.map_or(aim, |(l, e)| place(&linked(&l, &e), 0.0)));
    let inv = 1.0 / frames as f32;
    let stereo = v.stereo;
    for (i, ((x, y), (l, r))) in sl.iter().zip(sr_buf.iter()).zip(bl.iter_mut().zip(br.iter_mut())).enumerate() {
        let t = i as f32 * inv;
        let [gl, gr] = [0, 1].map(|k| from[k] + (aim[k] - from[k]) * t);
        // Width does not glide.
        let w = aim[2];
        let e = v.env.next();
        let (mut a, mut b) = (*x, *y);
        if stereo {
            let (mid, side) = ((a + b) * 0.5, (a - b) * 0.5);
            (a, b) = (mid + w * side, mid - w * side);
        }
        *l += f64::from(a * gl * e);
        *r += f64::from(b * gr * e);
    }
    v.now = Some(aim);
    if finished || v.env.faded() {
        v.on = false;
    }
}

impl Plugin for SfzSampler {
    fn info(&self) -> &'static PluginInfo {
        self.info
    }

    fn prepare(&mut self, sample_rate: f32, max_block: usize, _channels: usize) {
        self.sr = sane_rate(sample_rate);
        self.max_block = max_block.clamp(64, 1 << 14);
        self.mix = [vec![0.0; self.max_block], vec![0.0; self.max_block]];
        self.out = [vec![0.0; self.max_block], vec![0.0; self.max_block]];
        for fx in &mut self.effects {
            fx.prepare(self.sr, self.max_block);
        }
        self.reset();
    }

    fn reset(&mut self) {
        for (i, v) in self.voices.iter_mut().enumerate() {
            v.on = false;
            if let Some(s) = self.pool.slots.get(i) {
                s.stop();
            }
        }
        self.events.clear();
        self.down = [false; 128];
        self.pending = [false; 128];
        (self.pedal, self.sostenuto) = (false, false);
        if let Some(c) = self.cc.get_mut(CC_BEND) {
            *c = 0.0;
        }
        self.slot = self.slot_aim();
        self.slot_aim = self.slot;
        self.slot_left = 0.0;
        self.effects.iter_mut().for_each(Effect::reset);
    }

    fn set_param(&mut self, id: &str, value: f32) -> bool {
        let Some(n) = id.strip_prefix("cc").and_then(|n| n.parse::<u8>().ok()) else { return false };
        if !self.prog.controls.iter().any(|c| c.cc == n) {
            return false;
        }
        let v = if value.is_nan() { 0.0 } else { value.clamp(0.0, 127.0) };
        // As the controller itself, so pedals, triggers and glides follow.
        self.control(n, v.round() / 127.0);
        true
    }

    fn param(&self, id: &str) -> Option<f32> {
        let n = id.strip_prefix("cc")?.parse::<u8>().ok()?;
        self.prog.controls.iter().any(|c| c.cc == n).then(|| (cc_of(&self.cc, u16::from(n)) * 127.0).round())
    }

    fn note_on(&mut self, offset: usize, note: u8, velocity: u8) {
        self.midi(offset, [0x90, note & 127, velocity.clamp(1, 127)]);
    }

    fn note_off(&mut self, offset: usize, note: u8) {
        self.midi(offset, [0x80, note & 127, 0]);
    }

    fn midi(&mut self, offset: usize, msg: [u8; 3]) {
        if self.events.len() < MAX_EVENTS {
            self.events.push(MidiEvent { offset: offset.min(u32::MAX as usize) as u32, msg });
        }
    }

    fn set_transport(&mut self, t: &Transport) {
        if t.tempo.is_finite() && t.tempo > 0.0 {
            self.tempo = (t.tempo as f32).clamp(1.0, 1000.0);
        }
    }

    fn all_notes_off(&mut self) {
        self.midi(0, [0xB0, 123, 0]);
    }

    fn tail_samples(&self) -> usize {
        let release = self.prog.regions.iter().map(|r| r.ampeg.release).fold(0.0f32, f32::max).min(60.0);
        ((release + 0.1) * self.sr) as usize
    }

    fn process(&mut self, io: &mut [Vec<f32>], frames: usize) {
        let n = io.iter().map(Vec::len).min().unwrap_or(0).min(frames);
        let block = n.min(self.max_block);
        for ch in &mut self.mix {
            ch.iter_mut().take(block).for_each(|x| *x = 0.0);
        }
        sort_events(&mut self.events);
        let mut pos = 0;
        let segments = |s: &mut Self, pos: &mut usize, to: usize| {
            while *pos < to {
                let end = (*pos + SEGMENT).min(to);
                s.render(*pos, end);
                *pos = end;
            }
        };
        for i in 0..self.events.len() {
            let Some(e) = self.events.get(i).copied() else { break };
            // Events land on a multiple of four frames.
            let at = ((e.offset as usize).min(block) & !3).max(pos);
            segments(self, &mut pos, at);
            self.handle(e.msg);
        }
        segments(self, &mut pos, block);
        self.events.clear();
        // The player's volume and pan follow their controllers over 50 ms, a block at a time.
        let aim = self.slot_aim();
        if aim != self.slot_aim {
            self.slot_aim = aim;
            self.slot_left = SLOT_RAMP * self.sr;
        }
        let part = if self.slot_left > 0.0 { (block as f32 / self.slot_left).min(1.0) } else { 1.0 };
        let from = self.slot_gains(self.slot);
        self.slot = [self.slot[0] + (aim[0] - self.slot[0]) * part, self.slot[1] + (aim[1] - self.slot[1]) * part];
        let to = self.slot_gains(self.slot);
        self.slot_left = (self.slot_left - block as f32).max(0.0);
        let inv = 1.0 / block.max(1) as f32;
        let [l, r] = &mut self.out;
        let (Some(l), Some(r)) = (l.get_mut(..block), r.get_mut(..block)) else { return };
        for (k, (side, mix)) in [&mut *l, &mut *r].into_iter().zip(&self.mix).enumerate() {
            for (f, (y, m)) in side.iter_mut().zip(mix.iter()).enumerate() {
                let g = from[k] + (to[k] - from[k]) * f as f32 * inv;
                *y = *m as f32 * g;
            }
        }
        for fx in &mut self.effects {
            fx.process(l, r);
        }
        for (c, ch) in io.iter_mut().enumerate() {
            for (f, x) in ch.iter_mut().take(n).enumerate() {
                let side = |k: usize| self.out.get(k).and_then(|o| o.get(f)).copied().unwrap_or(0.0);
                let y = match c {
                    0 => side(0),
                    1 => side(1),
                    _ => 0.5 * (side(0) + side(1)),
                };
                *x = if f < block && y.is_finite() { y } else { 0.0 };
            }
        }
    }
}
