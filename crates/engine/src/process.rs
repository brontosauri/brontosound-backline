//! The audio thread: routes MIDI, runs the song, processes instances and mixes the output.
//!
//! It owns every live device. The UI thread talks to it only through bounded channels
//! ([`Msg`] in; [`Event`] and [`Garbage`] out) and atomics ([`Shared`]); nothing here
//! blocks, and steady-state processing does not allocate.

use crate::chain::{Chain, MAX_BLOCK, buffer, clear};
use crate::clips::{AudioClip, MidiClip};
use backline_devices::{MAX_EVENTS, MidiEvent, Transport, sort_events};
use backline_model::{Curve, Fade, MidiCtl, TempoMap, Warp, WarpMode};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender};

/// Most instances (patches and their copies) a project can load.
pub(crate) const MAX_INSTANCES: usize = 1024;
const MAX_SLOTS: usize = 64;
/// Most audio channels one output bus can have.
const MAX_OUT: usize = 8;
/// Blocks an instance keeps processing after it went quiet (reverb tails).
const TAIL_BLOCKS: u32 = 1000;
/// Beats closer than this are the same point.
const EPS: f64 = 1e-9;
/// The shortest fade at a clip's ends, in seconds: cuts never click.
const DECLICK: f64 = 0.005;

/// State the UI reads without locking.
#[derive(Default)]
pub struct Shared {
    pub playing: AtomicBool,
    beat: AtomicU64,
    bpm: AtomicU64,
    /// Time signature: numerator << 8 | denominator.
    sig: AtomicU32,
    /// Processing time / block time, ×1000.
    load: AtomicU32,
    jumping: AtomicBool,
    jump_to: AtomicU64,
    jump_at: AtomicU64,
    /// A clip is playing on its own.
    listening: AtomicBool,
}

impl Shared {
    pub fn beat(&self) -> f64 {
        f64::from_bits(self.beat.load(Ordering::Relaxed))
    }
    pub fn bpm(&self) -> f64 {
        f64::from_bits(self.bpm.load(Ordering::Relaxed))
    }
    pub fn sig(&self) -> [u8; 2] {
        let v = self.sig.load(Ordering::Relaxed);
        [(v >> 8) as u8, v as u8]
    }
    /// DSP load, 0..1 (1 = the whole block time).
    pub fn load(&self) -> f32 {
        self.load.load(Ordering::Relaxed) as f32 / 1000.0
    }
    /// Whether a clip previewed with [`crate::Engine::listen`] is still playing.
    pub fn listening(&self) -> bool {
        self.listening.load(Ordering::Relaxed)
    }
    /// The jump waiting for the playhead: (to, at) in beats.
    pub fn jump(&self) -> Option<(f64, f64)> {
        self.jumping.load(Ordering::Relaxed).then(|| {
            (f64::from_bits(self.jump_to.load(Ordering::Relaxed)), f64::from_bits(self.jump_at.load(Ordering::Relaxed)))
        })
    }
}

/// A transport or setlist action from a surface button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Play,
    Stop,
    Prev,
    Next,
}

impl Action {
    /// Surface element ids that trigger actions.
    pub fn from_element(id: &str) -> Option<Action> {
        Some(match id {
            "play" => Action::Play,
            "stop" => Action::Stop,
            "prev" => Action::Prev,
            "next" => Action::Next,
            _ => return None,
        })
    }
}

/// What the audio thread reports.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Event {
    /// Incoming MIDI (activity lights, MIDI learn).
    Midi {
        port: usize,
        msg: [u8; 3],
    },
    /// A surface moved a preset control (`value` 0..1).
    Control {
        inst: usize,
        control: usize,
        value: f32,
    },
    /// An input bus switched preset.
    Slot {
        bus: usize,
        inst: Option<usize>,
    },
    Action(Action),
    /// The song reached its end.
    Ended,
}

/// Where an instance's sound goes: audio channels, or a MIDI port for chains that end in MIDI.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct Route {
    channels: [u16; MAX_OUT],
    len: usize,
    pub(crate) midi_out: Option<usize>,
}

impl Route {
    pub(crate) fn audio(channels: impl IntoIterator<Item = u16>) -> Self {
        let mut r = Route::default();
        for (slot, c) in r.channels.iter_mut().zip(channels) {
            *slot = c;
            r.len += 1;
        }
        r
    }

    pub(crate) fn midi(port: usize) -> Self {
        Route { midi_out: Some(port), ..Default::default() }
    }

    fn channels(&self) -> &[u16] {
        self.channels.get(..self.len).unwrap_or_default()
    }
}

pub(crate) struct Instance {
    pub(crate) chain: Chain,
    pub(crate) midi_in: bool,
    /// The chain ends in MIDI: it plays to `route.midi_out`.
    pub(crate) midi_out: bool,
    pub(crate) gain: f32,
    pub(crate) route: Route,
    /// A preset block chose `route`; a rebuilt instance keeps it.
    routed: bool,
    pub(crate) controls: Vec<ControlRt>,
    pub(crate) meter: Arc<AtomicU32>,
    pub(crate) buf: Vec<Vec<f32>>,
    pub(crate) events: Vec<MidiEvent>,
    idle: u32,
}

impl Instance {
    pub(crate) fn new(chain: Chain, midi_in: bool, midi_out: bool, route: Route, meter: Arc<AtomicU32>) -> Self {
        Self {
            chain,
            midi_in,
            midi_out,
            gain: 1.0,
            route,
            routed: false,
            controls: Vec::new(),
            meter,
            buf: buffer(),
            events: Vec::with_capacity(MAX_EVENTS),
            idle: TAIL_BLOCKS,
        }
    }

    fn push(&mut self, e: MidiEvent) {
        if self.events.len() < self.events.capacity() {
            self.events.push(e);
        }
        self.idle = 0;
    }
}

pub(crate) struct ControlRt {
    pub(crate) sources: Vec<(usize, MidiCtl)>,
    pub(crate) targets: Vec<TargetRt>,
}

#[derive(Clone, PartialEq)]
pub(crate) struct TargetRt {
    pub(crate) device: usize,
    pub(crate) param: &'static str,
    pub(crate) min: f32,
    pub(crate) max: f32,
    pub(crate) curve: Curve,
    /// The preset's own value, restored by each preset block.
    pub(crate) saved: f32,
}

fn matches(ctl: &MidiCtl, msg: [u8; 3]) -> bool {
    let kind = msg[0] & 0xF0;
    let ch = msg[0] & 15;
    ch + 1 == ctl.channel && msg[1] == ctl.number && if ctl.note { kind == 0x90 || kind == 0x80 } else { kind == 0xB0 }
}

/// How MIDI and audio inputs reach buses. Bus 0 is "All".
#[derive(Default)]
pub(crate) struct Routing {
    /// `[port][bus]`: channels (bit per channel) the bus hears on that port.
    pub(crate) hears: Vec<Vec<u16>>,
    /// `[bus]`: device input channels of audio buses.
    pub(crate) audio_in: Vec<Vec<u16>>,
    pub(crate) actions: Vec<(usize, MidiCtl, Action)>,
}

impl Routing {
    fn hears(&self, port: usize, bus: usize, ch: u8) -> bool {
        bus == 0 || self.hears.get(port).and_then(|b| b.get(bus)).is_some_and(|mask| mask & (1 << (ch & 15)) != 0)
    }
}

pub(crate) struct SongRt {
    pub(crate) tempo: TempoMap,
    pub(crate) items: Vec<Item>,
    pub(crate) len: f64,
}

pub(crate) struct Item {
    pub(crate) at: f64,
    pub(crate) len: f64,
    /// Beats cut off its start: it plays from `at + skip`.
    pub(crate) skip: f64,
    pub(crate) kind: ItemKind,
}

pub(crate) enum ItemKind {
    Preset { bus: usize, channel: Option<u8>, inst: usize, route: Route },
    Audio(Box<AudioRt>),
    Midi { clip: Arc<MidiClip>, inst: usize, transpose: i8, loop_len: Option<f64>, offset: f64 },
}

/// An audio clip as it plays.
pub(crate) struct AudioRt {
    pub(crate) clip: Arc<AudioClip>,
    pub(crate) inst: usize,
    pub(crate) gain: f32,
    pub(crate) looped: bool,
    pub(crate) reverse: bool,
    /// Seconds of the file where it starts.
    pub(crate) offset: f64,
    /// Transpose and detune as a speed. Warp off: how fast the file plays. On: its pitch.
    pub(crate) speed: f64,
    pub(crate) fade_in: Fade,
    pub(crate) fade_out: Fade,
    pub(crate) warp: Option<Warp>,
}

/// A clip playing on its own.
pub(crate) struct Listening {
    clip: Arc<AudioClip>,
    route: Route,
    /// In file frames.
    pos: f64,
}

impl Listening {
    pub(crate) fn new(clip: Arc<AudioClip>, route: Route) -> Self {
        Self { clip, route, pos: 0.0 }
    }
}

/// What a block's rendering needs from the sequencer: the beats and frames it covers.
struct Span {
    b0: f64,
    /// Beats per frame.
    step: f64,
    f0: usize,
    f1: usize,
}

impl AudioRt {
    /// Seconds into the file at `beat`, for a block starting at `at`.
    fn file_pos(&self, tempo: &TempoMap, at: f64, beat: f64) -> f64 {
        match &self.warp {
            Some(w) => w.seconds_at(w.beat_at(self.offset) + (beat - at)),
            None => self.offset + (tempo.seconds_at(beat) - tempo.seconds_at(at)) * self.speed,
        }
    }

    /// Sample of channel `c` at `pos`, in file frames along the clip.
    fn read(&self, c: usize, pos: f64) -> f32 {
        let frames = self.clip.frames() as f64;
        let pos = if self.looped && frames > 1.0 { pos.rem_euclid(frames) } else { pos };
        if pos < 0.0 || pos >= frames {
            return 0.0;
        }
        self.clip.at(c, if self.reverse { frames - 1.0 - pos } else { pos })
    }

    /// Grain length in seconds and voices of a warp mode that keeps pitch. Overlapping grains
    /// read near the place the tempo asks for, each at the clip's own pitch; where the tempo is
    /// the file's own they all read the same samples, so nothing changes.
    fn grains(&self) -> Option<(f64, usize)> {
        match self.warp.as_ref()?.mode {
            WarpMode::Beats => Some((0.03, 2)),
            WarpMode::Tones => Some((0.07, 2)),
            WarpMode::Complex => Some((0.1, 4)),
            WarpMode::Repitch => None,
        }
    }

    /// Mixes its part of a block into `buf`. Allocates nothing.
    fn render(&self, buf: &mut [Vec<f32>], tempo: &TempoMap, sr: f64, it: &Item, span: &Span) {
        let n = span.f1.saturating_sub(span.f0);
        if n == 0 {
            return;
        }
        let beat0 = span.b0 + span.f0 as f64 * span.step;
        let beat1 = span.b0 + span.f1 as f64 * span.step;
        let csr = self.clip.sample_rate;
        let p0 = self.file_pos(tempo, it.at, beat0) * csr;
        let rate = (self.file_pos(tempo, it.at, beat1) * csr - p0) / n as f64;
        let grains = self.grains().map(|(secs, voices)| (secs * sr, voices));
        let pitch = self.speed * csr / sr;
        let time0 = tempo.seconds_at(beat0) * sr;
        let (start, end) = (it.at + it.skip, it.at + it.len);
        let declick = DECLICK * tempo.bpm_at(beat0) / 60.0;
        for k in 0..n {
            let beat = beat0 + k as f64 * span.step;
            let pos = p0 + k as f64 * rate;
            let g = self.gain * self.fades(beat - start, end - beat, declick);
            let mut heads = [(pos, 1.0f32); 4];
            let voices = match grains {
                Some((len, voices)) => {
                    let time = time0 + k as f64;
                    for (v, head) in heads.iter_mut().enumerate().take(voices) {
                        let phase = (time / len + v as f64 / voices as f64).fract();
                        let w = (phase * std::f64::consts::PI).sin();
                        *head = (pos + phase * len * (pitch - rate), (w * w * 2.0 / voices as f64) as f32);
                    }
                    voices
                }
                None => 1,
            };
            for (c, ch) in buf.iter_mut().enumerate() {
                let s: f32 = heads.iter().take(voices).map(|(head, w)| self.read(c, *head) * w).sum();
                if let Some(d) = ch.get_mut(span.f0 + k) {
                    *d += s * g;
                }
            }
        }
    }

    /// The fades' gain `head` beats after the start and `tail` before the end.
    fn fades(&self, head: f64, tail: f64, declick: f64) -> f32 {
        let one = |fade: Fade, x: f64| {
            if fade.len > declick && x < fade.len {
                fade.gain((x / fade.len) as f32)
            } else if x < declick {
                (x / declick.max(1e-9)) as f32
            } else {
                1.0
            }
        };
        one(self.fade_in, head) * one(self.fade_out, tail)
    }
}

#[derive(Clone, Copy)]
struct Slot {
    bus: usize,
    channel: Option<u8>,
    inst: usize,
}

pub(crate) enum Msg {
    Instance(usize, Option<Box<Instance>>),
    Param {
        inst: usize,
        device: usize,
        id: &'static str,
        value: f32,
    },
    Bypass {
        inst: usize,
        device: usize,
        on: bool,
    },
    Gain {
        inst: usize,
        gain: f32,
    },
    Controls(usize, Vec<ControlRt>),
    /// Turns control `control` of `inst` to `travel` (0..1), as its surface element would.
    Turn {
        inst: usize,
        control: usize,
        travel: f32,
    },
    Song(Option<Box<SongRt>>),
    Routing(Box<Routing>),
    Play,
    Stop,
    Seek(f64),
    /// Seek to `.0` when the playhead reaches `.1`; `None` cancels.
    Jump(Option<(f64, f64)>),
    /// Plays this stretch over and over; `None`: no loop.
    Loop(Option<(f64, f64)>),
    /// Plays a clip on its own; `None` stops it.
    Listen(Option<Box<Listening>>),
    Audition(Option<usize>),
    Midi {
        inst: usize,
        msg: [u8; 3],
    },
    Panic,
}

/// Replaced objects, sent back so they are freed on the UI thread.
pub(crate) enum Garbage {
    Instance(#[allow(dead_code)] Box<Instance>),
    Song(#[allow(dead_code)] Box<SongRt>),
    Listening(#[allow(dead_code)] Box<Listening>),
    Routing(#[allow(dead_code)] Box<Routing>),
    Controls(#[allow(dead_code)] Vec<ControlRt>),
}

pub(crate) struct Ports {
    pub(crate) msgs: Receiver<Msg>,
    pub(crate) events: SyncSender<Event>,
    pub(crate) garbage: SyncSender<Garbage>,
    pub(crate) midi_in: Receiver<(usize, [u8; 3])>,
    pub(crate) midi_out: SyncSender<(usize, [u8; 3])>,
    pub(crate) shared: Arc<Shared>,
}

pub(crate) struct Process {
    sr: f64,
    ports: Ports,
    instances: Vec<Option<Box<Instance>>>,
    song: Option<Box<SongRt>>,
    routing: Box<Routing>,
    slots: Vec<Slot>,
    audition: Option<usize>,
    playing: bool,
    beat: f64,
    jump: Option<(f64, f64)>,
    looping: Option<(f64, f64)>,
    listening: Option<Box<Listening>>,
    mix: Vec<Vec<f32>>,
    input: Vec<Vec<f32>>,
    input_rx: Option<rtrb::Consumer<f32>>,
    in_channels: usize,
}

impl Process {
    pub(crate) fn new(ports: Ports) -> Self {
        let mut instances = Vec::with_capacity(MAX_INSTANCES);
        instances.resize_with(MAX_INSTANCES, || None);
        Self {
            sr: 48_000.0,
            ports,
            instances,
            song: None,
            routing: Box::default(),
            slots: Vec::with_capacity(MAX_SLOTS),
            audition: None,
            playing: false,
            beat: 0.0,
            jump: None,
            looping: None,
            listening: None,
            mix: Vec::new(),
            input: Vec::new(),
            input_rx: None,
            in_channels: 0,
        }
    }

    /// Sizes buffers for the device. Call before the stream starts.
    pub(crate) fn configure(&mut self, sr: f64, out_channels: usize, input: Option<(rtrb::Consumer<f32>, usize)>) {
        self.sr = sr.max(8000.0);
        self.mix = vec![vec![0.0; MAX_BLOCK]; out_channels.max(1)];
        self.in_channels = input.as_ref().map_or(0, |i| i.1);
        self.input = vec![vec![0.0; MAX_BLOCK]; self.in_channels];
        self.input_rx = input.map(|i| i.0);
    }

    fn event(&self, e: Event) {
        let _ = self.ports.events.try_send(e);
    }

    fn trash(&self, g: Garbage) {
        // A full channel drops (frees) here: rare, and better than blocking.
        let _ = self.ports.garbage.try_send(g);
    }

    fn inst(&mut self, i: usize) -> Option<&mut Instance> {
        self.instances.get_mut(i).and_then(|o| o.as_deref_mut())
    }

    fn drain(&mut self) {
        while let Ok(msg) = self.ports.msgs.try_recv() {
            match msg {
                Msg::Instance(i, mut new) => {
                    if let Some(slot) = self.instances.get_mut(i) {
                        if let (Some(old), Some(new)) = (slot.as_deref(), new.as_deref_mut())
                            && old.routed
                            && old.midi_out == new.midi_out
                        {
                            new.route = old.route;
                            new.routed = true;
                        }
                        let old = std::mem::replace(slot, new);
                        if let Some(old) = old {
                            self.trash(Garbage::Instance(old));
                        }
                    }
                }
                Msg::Param { inst, device, id, value } => {
                    if let Some(x) = self.inst(inst) {
                        x.chain.set_param(device, id, value);
                    }
                }
                Msg::Bypass { inst, device, on } => {
                    if let Some(x) = self.inst(inst) {
                        x.chain.set_bypass(device, on);
                    }
                }
                Msg::Gain { inst, gain } => {
                    if let Some(x) = self.inst(inst) {
                        x.gain = gain;
                    }
                }
                Msg::Controls(i, mut c) => {
                    if let Some(x) = self.inst(i) {
                        std::mem::swap(&mut x.controls, &mut c);
                    }
                    self.trash(Garbage::Controls(c));
                }
                Msg::Turn { inst, control, travel } => {
                    if let Some(x) = self.inst(inst)
                        && let Some(c) = x.controls.get(control)
                    {
                        for t in &c.targets {
                            x.chain.set_param(t.device, t.param, t.min + (t.max - t.min) * t.curve.apply(travel));
                        }
                        let _ = self.ports.events.try_send(Event::Control { inst, control, value: travel });
                    }
                }
                Msg::Song(new) => {
                    self.stop_players();
                    if let Some(old) = std::mem::replace(&mut self.song, new) {
                        self.trash(Garbage::Song(old));
                    }
                    self.seek(self.beat);
                }
                Msg::Routing(r) => {
                    let old = std::mem::replace(&mut self.routing, r);
                    self.trash(Garbage::Routing(old));
                }
                Msg::Play => self.playing = true,
                Msg::Stop => self.stop(),
                Msg::Seek(beat) => {
                    self.jump = None;
                    self.seek(beat);
                }
                Msg::Jump(j) => self.jump = j,
                Msg::Loop(l) => self.looping = l.filter(|l| l.1 > l.0),
                Msg::Listen(l) => {
                    if let Some(old) = std::mem::replace(&mut self.listening, l) {
                        self.trash(Garbage::Listening(old));
                    }
                }
                Msg::Audition(i) => self.audition = i,
                Msg::Midi { inst, msg } => {
                    if let Some(x) = self.inst(inst) {
                        x.push(MidiEvent { offset: 0, msg });
                    }
                }
                Msg::Panic => {
                    for x in self.instances.iter_mut().flatten() {
                        x.chain.notes_off();
                    }
                }
            }
        }
    }

    /// Makes `inst` play from `bus` (and `channel`) to `route`, its controls back at the
    /// preset's values.
    fn set_slot(&mut self, bus: usize, channel: Option<u8>, inst: usize, route: Route) {
        if let Some(x) = self.inst(inst) {
            x.route = route;
            x.routed = true;
            let Instance { controls, chain, .. } = x;
            for t in controls.iter().flat_map(|c| &c.targets) {
                chain.set_param(t.device, t.param, t.saved);
            }
        }
        let pos = self.slots.iter().position(|s| s.bus == bus && s.channel == channel);
        let old = pos.and_then(|p| self.slots.get(p)).map(|s| s.inst);
        if old == Some(inst) {
            return;
        }
        if let Some(o) = old
            && let Some(x) = self.inst(o)
        {
            x.chain.notes_off();
        }
        if let Some(s) = pos.and_then(|p| self.slots.get_mut(p)) {
            s.inst = inst;
        } else if self.slots.len() < MAX_SLOTS {
            self.slots.push(Slot { bus, channel, inst });
        }
        self.event(Event::Slot { bus, inst: Some(inst) });
    }

    #[cfg(test)]
    pub(crate) fn param(&mut self, inst: usize, device: usize, id: &str) -> Option<f32> {
        self.inst(inst)?.chain.param(device, id)
    }

    /// Moves the playhead; presets set before it take effect.
    fn seek(&mut self, beat: f64) {
        self.stop_players();
        self.beat = beat.max(0.0);
        let Some(song) = self.song.take() else { return };
        let now = self.beat;
        for it in song.items.iter().take_while(|it| it.at + it.skip <= now) {
            if let ItemKind::Preset { bus, channel, inst, route } = it.kind {
                self.set_slot(bus, channel, inst, route);
            }
        }
        self.song = Some(song);
    }

    /// Stops; a waiting jump happens now, so the playhead waits where it was going.
    fn stop(&mut self) {
        self.playing = false;
        self.stop_players();
        if let Some((to, _)) = self.jump.take() {
            self.seek(to);
        }
    }

    fn stop_players(&mut self) {
        let Some(song) = &self.song else { return };
        for it in &song.items {
            let i = match &it.kind {
                ItemKind::Midi { inst, .. } => *inst,
                ItemKind::Audio(a) => a.inst,
                ItemKind::Preset { .. } => continue,
            };
            if let Some(x) = self.instances.get_mut(i).and_then(|o| o.as_deref_mut()) {
                x.chain.notes_off();
            }
        }
    }

    fn midi_input(&mut self, port: usize, msg: [u8; 3]) {
        self.event(Event::Midi { port, msg });
        let pressed = msg[2] > 0 && msg[0] & 0xF0 != 0x80;
        if let Some(action) =
            self.routing.actions.iter().find(|(p, ctl, _)| *p == port && matches(ctl, msg)).map(|a| a.2)
        {
            if pressed {
                match action {
                    Action::Play => self.playing = true,
                    Action::Stop => self.stop(),
                    Action::Prev | Action::Next => self.event(Event::Action(action)),
                }
            }
            return;
        }
        // Surface controls of the presets that are playing live, each only from its own input.
        let mut consumed = false;
        let ch = msg[0] & 15;
        let live: [Option<usize>; MAX_SLOTS] = std::array::from_fn(|k| match self.audition {
            Some(a) => (k == 0).then_some(a),
            None => self
                .slots
                .get(k)
                .filter(|s| self.routing.hears(port, s.bus, ch) && s.channel.is_none_or(|c| c == ch + 1))
                .map(|s| s.inst),
        });
        for i in live.iter().flatten().copied() {
            let Some(x) = self.instances.get_mut(i).and_then(|o| o.as_deref_mut()) else { continue };
            for (c, control) in x.controls.iter().enumerate() {
                if !control.sources.iter().any(|(p, ctl)| *p == port && matches(ctl, msg)) {
                    continue;
                }
                consumed = true;
                let travel = f32::from(msg[2]) / 127.0;
                for t in &control.targets {
                    let value = t.min + (t.max - t.min) * t.curve.apply(travel);
                    x.chain.set_param(t.device, t.param, value);
                }
                let _ = self.ports.events.try_send(Event::Control { inst: i, control: c, value: travel });
            }
        }
        if consumed || msg[0] >= 0xF0 {
            return;
        }
        let e = MidiEvent { offset: 0, msg };
        if let Some(a) = self.audition {
            if let Some(x) = self.inst(a) {
                x.push(e);
            }
            return;
        }
        for k in 0..self.slots.len() {
            let Some(s) = self.slots.get(k).copied() else { break };
            if self.routing.hears(port, s.bus, ch)
                && s.channel.is_none_or(|c| c == ch + 1)
                && let Some(x) = self.inst(s.inst)
                && x.midi_in
            {
                x.push(e);
            }
        }
    }

    /// Plays the song between beats `b0` and `b1` (this block).
    fn sequence(&mut self, b0: f64, b1: f64, frames: usize) {
        let Some(song) = self.song.take() else { return };
        let span = (b1 - b0).max(1.0e-12);
        let to_frame = |beat: f64| (((beat - b0) / span) * frames as f64).clamp(0.0, frames as f64) as usize;
        for it in song.items.iter().take_while(|it| it.at + it.skip < b1) {
            let start = it.at + it.skip;
            let end = it.at + it.len;
            match &it.kind {
                ItemKind::Preset { bus, channel, inst, route } => {
                    if it.at >= b0 {
                        self.set_slot(*bus, *channel, *inst, *route);
                    }
                }
                ItemKind::Audio(a) => {
                    if end <= b0 {
                        continue;
                    }
                    let (f0, f1) = (to_frame(start.max(b0)), to_frame(end.min(b1)));
                    let Some(x) = self.instances.get_mut(a.inst).and_then(|o| o.as_deref_mut()) else { continue };
                    x.idle = 0;
                    let step = span / frames.max(1) as f64;
                    a.render(&mut x.buf, &song.tempo, self.sr, it, &Span { b0, step, f0, f1 });
                }
                ItemKind::Midi { clip, inst, transpose, loop_len, offset } => {
                    if end <= b0 {
                        continue;
                    }
                    let Some(x) = self.instances.get_mut(*inst).and_then(|o| o.as_deref_mut()) else { continue };
                    x.idle = 0;
                    // In the clip's own beats.
                    let origin = it.at - offset;
                    let (w0, w1) = (b0.max(start) - origin, b1.min(end) - origin);
                    let period = loop_len.filter(|l| *l > 0.0).unwrap_or(f64::INFINITY);
                    let mut base = if period.is_finite() { (w0 / period).floor().max(0.0) * period } else { 0.0 };
                    while base < w1 {
                        for (beat, msg) in &clip.events {
                            let local = base + beat;
                            if *beat >= period || local < w0 {
                                continue;
                            }
                            if local >= w1 {
                                break;
                            }
                            let mut msg = *msg;
                            if matches!(msg[0] & 0xF0, 0x80 | 0x90 | 0xA0) {
                                let n = i16::from(msg[1]) + i16::from(*transpose);
                                let Ok(n) = u8::try_from(n) else { continue };
                                if n > 127 {
                                    continue;
                                }
                                msg[1] = n;
                            }
                            x.push(MidiEvent { offset: to_frame(origin + local) as u32, msg });
                        }
                        base += period;
                    }
                    if end <= b1 {
                        let off = to_frame(end).min(frames.saturating_sub(1)) as u32;
                        for ch in 0..16u8 {
                            x.push(MidiEvent { offset: off, msg: [0xB0 | ch, 123, 0] });
                        }
                    }
                }
            }
        }
        let jumps = self.jump.is_some_and(|(_, at)| at <= b1 + EPS) || self.looping.is_some_and(|l| b0 < l.1);
        if song.len > 0.0 && b0 < song.len && b1 >= song.len && !jumps {
            self.playing = false;
            self.event(Event::Ended);
        }
        self.song = Some(song);
    }

    /// Mixes the clip playing on its own into `self.mix`, until it ends.
    fn listen(&mut self, frames: usize) {
        let Some(l) = &mut self.listening else { return };
        let total = l.clip.frames() as f64;
        let step = l.clip.sample_rate / self.sr;
        let outs = l.route.channels();
        for k in 0..frames {
            if l.pos >= total {
                break;
            }
            let (left, right) = (l.clip.at(0, l.pos), l.clip.at(1, l.pos));
            for (c, out) in outs.iter().enumerate() {
                let s = match (outs.len(), c % 2) {
                    (1, _) => (left + right) * 0.5,
                    (_, 0) => left,
                    _ => right,
                };
                if let Some(d) = self.mix.get_mut(usize::from(*out)).and_then(|ch| ch.get_mut(k)) {
                    *d += s;
                }
            }
            l.pos += step;
        }
        if l.pos >= total
            && let Some(done) = self.listening.take()
        {
            self.trash(Garbage::Listening(done));
        }
    }

    fn transport(&self) -> Transport {
        let (tempo, sig) = match &self.song {
            Some(s) => (s.tempo.bpm_at(self.beat), s.tempo.sig_at(self.beat)),
            None => (120.0, [4, 4]),
        };
        let (bar, _) = self.song.as_ref().map_or((1, 1.0), |s| s.tempo.bar_beat(self.beat));
        Transport {
            playing: self.playing,
            recording: false,
            tempo,
            numerator: u32::from(sig[0]),
            denominator: u32::from(sig[1]),
            samples: 0,
            seconds: self.song.as_ref().map_or(0.0, |s| s.tempo.seconds_at(self.beat)),
            quarters: self.beat,
            bar_start: 0.0,
            bar: bar - 1,
        }
    }

    /// Renders `frames` (≤ [`MAX_BLOCK`]) into `self.mix`.
    fn block(&mut self, frames: usize) {
        clear(&mut self.mix, frames);
        for x in self.instances.iter_mut().flatten() {
            clear(&mut x.buf, frames);
            x.events.clear();
        }
        // After the clear: messages can carry notes for this block (on-screen keyboard).
        self.drain();
        while let Ok((port, msg)) = self.ports.midi_in.try_recv() {
            self.midi_input(port, msg);
        }
        let t = self.transport();
        let b0 = self.beat;
        let b1 = b0 + frames as f64 / self.sr * t.tempo / 60.0;
        if self.playing {
            self.sequence(b0, b1, frames);
        }
        self.read_input(frames);
        // Live presets fed by audio inputs.
        for k in 0..self.slots.len() {
            let Some(s) = self.slots.get(k).copied() else { break };
            let chans = self.routing.audio_in.get(s.bus);
            let Some(x) = self.instances.get_mut(s.inst).and_then(|o| o.as_deref_mut()) else { continue };
            x.idle = 0;
            if let Some(chans) = chans.filter(|_| !x.midi_in) {
                for (c, buf) in x.buf.iter_mut().enumerate() {
                    let src = chans.get(c % chans.len().max(1)).and_then(|i| self.input.get(usize::from(*i)));
                    if let Some(src) = src {
                        for (d, s) in buf.iter_mut().zip(src.iter()).take(frames) {
                            *d += *s;
                        }
                    }
                }
            }
        }
        if let Some(x) = self.audition.and_then(|a| self.instances.get_mut(a)).and_then(|o| o.as_deref_mut()) {
            x.idle = 0;
        }
        for x in self.instances.iter_mut().flatten() {
            if x.idle >= TAIL_BLOCKS {
                continue;
            }
            x.idle = x.idle.saturating_add(1);
            sort_events(&mut x.events);
            x.chain.process(&mut x.buf, frames, &mut x.events, &t);
            if x.midi_out {
                if let Some(port) = x.route.midi_out {
                    for e in &x.events {
                        let _ = self.ports.midi_out.try_send((port, e.msg));
                    }
                }
                continue;
            }
            let mut peak = 0.0f32;
            let outs = x.route.channels();
            let n = outs.len();
            for (k, out) in outs.iter().enumerate() {
                let Some(dst) = self.mix.get_mut(usize::from(*out)) else { continue };
                for f in 0..frames {
                    let l = x.buf.first().and_then(|c| c.get(f)).copied().unwrap_or(0.0);
                    let r = x.buf.get(1).and_then(|c| c.get(f)).copied().unwrap_or(l);
                    let s = x.gain
                        * if n == 1 {
                            (l + r) * 0.5
                        } else if k % 2 == 0 {
                            l
                        } else {
                            r
                        };
                    peak = peak.max(s.abs());
                    if let Some(d) = dst.get_mut(f) {
                        *d += s;
                    }
                }
            }
            let old = f32::from_bits(x.meter.load(Ordering::Relaxed));
            if peak > old || !old.is_finite() {
                x.meter.store(peak.to_bits(), Ordering::Relaxed);
            }
        }
        self.listen(frames);
        if self.playing {
            self.beat = b1;
            if let Some((to, at)) = self.jump.filter(|j| b1 >= j.1 - EPS) {
                self.jump = None;
                self.seek(to + (b1 - at.max(b0)).max(0.0));
            } else if let Some((from, to)) = self.looping.filter(|l| b0 < l.1 && b1 >= l.1 - EPS) {
                self.seek(from + (b1 - to).max(0.0));
            }
        }
        let sh = &self.ports.shared;
        sh.playing.store(self.playing, Ordering::Relaxed);
        sh.beat.store(self.beat.to_bits(), Ordering::Relaxed);
        sh.bpm.store(t.tempo.to_bits(), Ordering::Relaxed);
        sh.sig.store(t.numerator << 8 | t.denominator, Ordering::Relaxed);
        sh.jumping.store(self.jump.is_some(), Ordering::Relaxed);
        sh.listening.store(self.listening.is_some(), Ordering::Relaxed);
        if let Some((to, at)) = self.jump {
            sh.jump_to.store(to.to_bits(), Ordering::Relaxed);
            sh.jump_at.store(at.to_bits(), Ordering::Relaxed);
        }
    }

    /// Frames until a waiting jump is due, so that a block ends exactly there.
    fn frames_to_jump(&self) -> usize {
        let edge = self.looping.map(|l| l.1).filter(|e| *e > self.beat);
        let next = self.jump.map(|j| j.1).filter(|a| *a > self.beat).into_iter().chain(edge).reduce(f64::min);
        match next {
            Some(at) if self.playing => {
                let per_frame = self.transport().tempo / 60.0 / self.sr;
                ((at - self.beat) / per_frame).ceil().clamp(1.0, MAX_BLOCK as f64) as usize
            }
            _ => MAX_BLOCK,
        }
    }

    fn read_input(&mut self, frames: usize) {
        clear(&mut self.input, frames);
        let n = self.in_channels;
        let Some(rx) = &mut self.input_rx else { return };
        if n == 0 || rx.slots() < frames * n {
            return;
        }
        for f in 0..frames {
            for c in 0..n {
                let v = rx.pop().unwrap_or(0.0);
                if let Some(s) = self.input.get_mut(c).and_then(|ch| ch.get_mut(f)) {
                    *s = v;
                }
            }
        }
    }

    /// Fills an interleaved device buffer.
    pub(crate) fn render(&mut self, out: &mut [f32], channels: usize) {
        #[cfg(not(target_arch = "wasm32"))]
        let start = std::time::Instant::now();
        let channels = channels.max(1);
        let total = out.len() / channels;
        let mut done = 0;
        while done < total {
            let frames = self.frames_to_jump().min(total - done);
            self.block(frames);
            let Some(chunk) = out.get_mut(done * channels..(done + frames) * channels) else { break };
            done += frames;
            for (f, frame) in chunk.chunks_mut(channels).enumerate() {
                for (c, s) in frame.iter_mut().enumerate() {
                    *s = self.mix.get(c).and_then(|ch| ch.get(f)).copied().unwrap_or(0.0).clamp(-1.0, 1.0);
                }
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let budget = total as f64 / self.sr;
            let used = start.elapsed().as_secs_f64();
            if budget > 0.0 {
                self.ports.shared.load.store((used / budget * 1000.0).min(10_000.0) as u32, Ordering::Relaxed);
            }
        }
        let _ = total;
    }
}
