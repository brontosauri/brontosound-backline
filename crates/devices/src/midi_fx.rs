//! MIDI effects: MIDI in, MIDI out.

use crate::common::{MidiEvent, Params, choice, lin, sort_events};
use soundcraft_dsp::{Category, ParamInfo, PluginInfo, Transport, Unit};

/// Capacity of the event lists hosts pass to [`MidiFx::process`]; effects never grow them.
pub const MAX_EVENTS: usize = 1024;

pub trait MidiFx: Send {
    fn info(&self) -> &'static PluginInfo;
    fn set_param(&mut self, id: &str, value: f32) -> bool;
    fn param(&self, id: &str) -> Option<f32>;
    fn prepare(&mut self, sample_rate: f32);
    /// Rewrites `events` (sorted by offset) for a block of `frames`. Must not allocate:
    /// stays within `events.capacity()`.
    fn process(&mut self, events: &mut Vec<MidiEvent>, frames: usize, transport: &Transport);
}

pub(crate) fn create(id: &str) -> Option<Box<dyn MidiFx>> {
    Some(match id {
        "transpose" => Box::new(Transpose::new()),
        "velocity" => Box::new(Velocity::new()),
        "chord" => Box::new(Chord::new()),
        "arpeggiator" => Box::new(Arp::new()),
        _ => return None,
    })
}

pub(crate) static INFOS: [&PluginInfo; 4] = [&TRANSPOSE, &VELOCITY, &CHORD, &ARP];

const fn info(id: &'static str, name: &'static str, params: &'static [ParamInfo]) -> PluginInfo {
    PluginInfo {
        id,
        name,
        short_name: name,
        category: Category::Other,
        params,
        is_instrument: false,
        audiosuite: false,
    }
}

fn push(events: &mut Vec<MidiEvent>, e: MidiEvent) {
    if events.len() < events.capacity() {
        events.push(e);
    }
}

/// Note state per channel and key, to release exactly what a note-on produced.
struct Held([[i8; 128]; 16]);

impl Held {
    fn new() -> Self {
        Self([[0; 128]; 16])
    }
    fn slot(&mut self, e: &MidiEvent) -> Option<&mut i8> {
        self.0.get_mut(usize::from(e.channel()))?.get_mut(usize::from(e.msg[1] & 127))
    }
}

macro_rules! params_impl {
    () => {
        fn set_param(&mut self, id: &str, value: f32) -> bool {
            self.p.set(id, value)
        }
        fn param(&self, id: &str) -> Option<f32> {
            self.p.get(id)
        }
    };
}

static TRANSPOSE_PARAMS: [ParamInfo; 1] = [lin("semitones", "Semitones", -48.0, 48.0, 0.0, Unit::Semitones)];
static TRANSPOSE: PluginInfo = info("transpose", "Transpose", &TRANSPOSE_PARAMS);

struct Transpose {
    p: Params,
    held: Held,
}

impl Transpose {
    fn new() -> Self {
        Self { p: Params::new(&TRANSPOSE_PARAMS), held: Held::new() }
    }
}

fn shift(note: u8, by: i32) -> Option<u8> {
    u8::try_from(i32::from(note) + by).ok().filter(|n| *n < 128)
}

impl MidiFx for Transpose {
    fn info(&self) -> &'static PluginInfo {
        &TRANSPOSE
    }
    params_impl!();
    fn prepare(&mut self, _sample_rate: f32) {}
    fn process(&mut self, events: &mut Vec<MidiEvent>, _frames: usize, _t: &Transport) {
        let by = self.p.v(0) as i32;
        events.retain_mut(|e| {
            let used = if e.is_on() {
                let Some(s) = self.held.slot(e) else { return false };
                *s = by as i8;
                by
            } else if e.is_off() {
                self.held.slot(e).map_or(by, |s| i32::from(*s))
            } else {
                return true;
            };
            match shift(e.msg[1], used) {
                Some(n) => {
                    e.msg[1] = n;
                    true
                }
                None => false,
            }
        });
    }
}

static VELOCITY_PARAMS: [ParamInfo; 3] = [
    lin("min", "Min", 1.0, 127.0, 1.0, Unit::None),
    lin("max", "Max", 1.0, 127.0, 127.0, Unit::None),
    lin("drive", "Drive", -100.0, 100.0, 0.0, Unit::Percent),
];
static VELOCITY: PluginInfo = info("velocity", "Velocity", &VELOCITY_PARAMS);

struct Velocity {
    p: Params,
}

impl Velocity {
    fn new() -> Self {
        Self { p: Params::new(&VELOCITY_PARAMS) }
    }
}

impl MidiFx for Velocity {
    fn info(&self) -> &'static PluginInfo {
        &VELOCITY
    }
    params_impl!();
    fn prepare(&mut self, _sample_rate: f32) {}
    fn process(&mut self, events: &mut Vec<MidiEvent>, _frames: usize, _t: &Transport) {
        let (min, max, drive) = (self.p.v(0), self.p.v(1), self.p.v(2) / 100.0);
        // Drive > 0 lifts soft notes, < 0 lowers them.
        let exponent = 2f32.powf(-2.0 * drive);
        for e in events.iter_mut().filter(|e| e.is_on()) {
            let t = (f32::from(e.msg[2]) / 127.0).powf(exponent);
            e.msg[2] = (min + (max - min) * t).round().clamp(1.0, 127.0) as u8;
        }
    }
}

static CHORD_PARAMS: [ParamInfo; 3] = [
    lin("note2", "Note 2", -24.0, 24.0, 4.0, Unit::Semitones),
    lin("note3", "Note 3", -24.0, 24.0, 7.0, Unit::Semitones),
    lin("note4", "Note 4", -24.0, 24.0, 0.0, Unit::Semitones),
];
static CHORD: PluginInfo = info("chord", "Chord", &CHORD_PARAMS);

/// Adds up to three notes at fixed intervals (0 = off).
struct Chord {
    p: Params,
    held: [[[i8; 3]; 128]; 16],
}

impl Chord {
    fn new() -> Self {
        Self { p: Params::new(&CHORD_PARAMS), held: [[[0; 3]; 128]; 16] }
    }
}

impl MidiFx for Chord {
    fn info(&self) -> &'static PluginInfo {
        &CHORD
    }
    params_impl!();
    fn prepare(&mut self, _sample_rate: f32) {}
    fn process(&mut self, events: &mut Vec<MidiEvent>, _frames: usize, _t: &Transport) {
        let now = [self.p.v(0) as i8, self.p.v(1) as i8, self.p.v(2) as i8];
        let n = events.len();
        for i in 0..n {
            let Some(e) = events.get(i).copied() else { break };
            if !e.is_on() && !e.is_off() {
                continue;
            }
            let Some(slot) =
                self.held.get_mut(usize::from(e.channel())).and_then(|c| c.get_mut(usize::from(e.msg[1] & 127)))
            else {
                continue;
            };
            if e.is_on() {
                *slot = now;
            }
            for interval in slot.iter().filter(|i| **i != 0) {
                if let Some(note) = shift(e.msg[1], i32::from(*interval)) {
                    push(events, MidiEvent { msg: [e.msg[0], note, e.msg[2]], ..e });
                }
            }
        }
        sort_events(events);
    }
}

const RATES: &[&str] = &["1/4", "1/8", "1/8T", "1/16", "1/16T", "1/32"];
const RATE_BEATS: [f64; 6] = [1.0, 0.5, 1.0 / 3.0, 0.25, 1.0 / 6.0, 0.125];
const MODES: &[&str] = &["Up", "Down", "Up-Down", "As Played"];

static ARP_PARAMS: [ParamInfo; 4] = [
    choice("rate", "Rate", RATES, 3),
    choice("mode", "Mode", MODES, 0),
    lin("octaves", "Octaves", 1.0, 4.0, 1.0, Unit::None),
    lin("gate", "Gate", 5.0, 100.0, 50.0, Unit::Percent),
];
static ARP: PluginInfo = info("arpeggiator", "Arpeggiator", &ARP_PARAMS);

/// Plays held notes one at a time, in time with the transport tempo.
struct Arp {
    p: Params,
    sr: f64,
    /// Held notes in the order played (note, velocity).
    held: Vec<(u8, u8)>,
    sorted: Vec<(u8, u8)>,
    channel: u8,
    step: usize,
    /// Samples until the next step.
    next: f64,
    /// Sounding note and samples until its note-off.
    sounding: Option<(u8, f64)>,
}

impl Arp {
    fn new() -> Self {
        Self {
            p: Params::new(&ARP_PARAMS),
            sr: 48_000.0,
            held: Vec::with_capacity(128),
            sorted: Vec::with_capacity(128),
            channel: 0,
            step: 0,
            next: 0.0,
            sounding: None,
        }
    }

    /// The note for step `i` of the pattern.
    fn pick(&self, i: usize) -> Option<(u8, u8)> {
        let octaves = (self.p.v(2) as usize).clamp(1, 4);
        let base = if self.p.v(1) as usize == 3 { &self.held } else { &self.sorted };
        let n = base.len() * octaves;
        if n == 0 {
            return None;
        }
        let k = match self.p.v(1) as usize {
            1 => n - 1 - i % n,
            2 if n > 1 => {
                let period = 2 * n - 2;
                let j = i % period;
                if j < n { j } else { period - j }
            }
            _ => i % n,
        };
        let (note, vel) = *base.get(k % base.len())?;
        shift(note, 12 * (k / base.len()) as i32).map(|n| (n, vel))
    }
}

impl MidiFx for Arp {
    fn info(&self) -> &'static PluginInfo {
        &ARP
    }
    params_impl!();
    fn prepare(&mut self, sample_rate: f32) {
        self.sr = f64::from(sample_rate.max(8000.0));
    }
    fn process(&mut self, events: &mut Vec<MidiEvent>, frames: usize, t: &Transport) {
        // Take notes out of the stream; keep everything else.
        let was_empty = self.held.is_empty();
        events.retain(|e| {
            if e.is_on() {
                self.held.retain(|(n, _)| *n != e.msg[1]);
                if self.held.len() < self.held.capacity() {
                    self.held.push((e.msg[1], e.msg[2]));
                }
                self.channel = e.channel();
                false
            } else if e.is_off() {
                self.held.retain(|(n, _)| *n != e.msg[1]);
                false
            } else {
                true
            }
        });
        self.sorted.clear();
        self.sorted.extend_from_slice(&self.held);
        self.sorted.sort_unstable();
        if was_empty && !self.held.is_empty() {
            self.step = 0;
            self.next = 0.0;
        }
        let tempo = if t.tempo > 0.0 { t.tempo } else { 120.0 };
        let step_len = RATE_BEATS.get(self.p.v(0) as usize).copied().unwrap_or(0.25) * 60.0 / tempo * self.sr;
        let gate = step_len * f64::from(self.p.v(3)) / 100.0;
        let ch = self.channel;
        let mut pos = 0.0;
        let end = frames as f64;
        while pos < end {
            let off_at = self.sounding.map_or(f64::INFINITY, |(_, at)| at);
            let step_at = if self.held.is_empty() { f64::INFINITY } else { self.next };
            let at = off_at.min(step_at);
            if pos + at >= end {
                let elapsed = end - pos;
                self.next = (self.next - elapsed).max(0.0);
                if let Some((_, left)) = &mut self.sounding {
                    *left -= elapsed;
                }
                break;
            }
            pos += at;
            self.next -= at;
            if let Some((_, left)) = &mut self.sounding {
                *left -= at;
            }
            let offset = pos as u32;
            if let Some((note, left)) = self.sounding
                && left <= 0.0
            {
                push(events, MidiEvent::note_off(offset, ch, note));
                self.sounding = None;
            }
            if !self.held.is_empty() && self.next <= 0.0 {
                if let Some((note, _)) = self.sounding.take() {
                    push(events, MidiEvent::note_off(offset, ch, note));
                }
                if let Some((note, vel)) = self.pick(self.step) {
                    push(events, MidiEvent::note_on(offset, ch, note, vel));
                    self.sounding = Some((note, gate));
                }
                self.step = self.step.wrapping_add(1);
                self.next = step_len;
            }
        }
        if self.held.is_empty()
            && let Some((note, _)) = self.sounding.take()
        {
            push(events, MidiEvent::note_off(0, ch, note));
        }
        sort_events(events);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(fx: &mut dyn MidiFx, input: &[MidiEvent], frames: usize) -> Vec<MidiEvent> {
        let mut ev = Vec::with_capacity(MAX_EVENTS);
        ev.extend_from_slice(input);
        fx.process(&mut ev, frames, &Transport { tempo: 120.0, ..Default::default() });
        ev
    }

    #[test]
    fn transpose_releases_what_it_played() {
        let mut t = Transpose::new();
        t.set_param("semitones", 12.0);
        assert_eq!(run(&mut t, &[MidiEvent::note_on(0, 0, 60, 100)], 64)[0].msg[1], 72);
        t.set_param("semitones", 0.0);
        assert_eq!(run(&mut t, &[MidiEvent::note_off(0, 0, 60)], 64)[0].msg[1], 72);
    }

    #[test]
    fn chord_adds_notes() {
        let mut c = Chord::new();
        let out = run(&mut c, &[MidiEvent::note_on(0, 0, 60, 100)], 64);
        let notes: Vec<u8> = out.iter().map(|e| e.msg[1]).collect();
        assert_eq!(notes, vec![60, 64, 67]);
    }

    #[test]
    fn arp_steps_in_time() {
        let mut a = Arp::new();
        a.prepare(48_000.0);
        // 1/16 at 120 bpm = 6000 samples.
        let first = run(&mut a, &[MidiEvent::note_on(0, 0, 60, 100), MidiEvent::note_on(0, 0, 64, 100)], 12_000);
        let ons: Vec<(u32, u8)> = first.iter().filter(|e| e.is_on()).map(|e| (e.offset, e.msg[1])).collect();
        assert_eq!(ons, vec![(0, 60), (6000, 64)]);
        let off = run(&mut a, &[MidiEvent::note_off(0, 0, 60), MidiEvent::note_off(0, 0, 64)], 64);
        assert!(off.iter().all(|e| e.is_off()));
    }
}
