//! The realtime engine.
//!
//! Every patch of the project is a live *instance*, so switching presets on stage is instant. [`Engine::sync`] turns the document into instances and a sequenced song,
//! sending only what changed: a parameter edit becomes a parameter message, a new device
//! rebuilds that one instance.

mod chain;
mod clips;
mod io;
mod meter;
pub mod notes;
mod process;
mod rig;
mod tempo;

pub use clips::{AudioClip, Clips, MidiClip, load_audio, load_midi, transients};
pub use io::{AudioStatus, audio_devices};
pub use meter::Level;
pub use process::{Action, Event, Shared};
pub use rig::Flow;
pub use tempo::detect_bpm;

use backline_devices::PluginStateReader;
use backline_model::{ALL_INPUTS, BlockKind, MidiCtl, Note, Preset, Project, Settings, Slot, Song, flatten};
use process::{
    AudioRt, ControlRt, Garbage, Instance, Item, ItemKind, Listening, Msg, Ports, Process, Route, Routing, SongRt,
    TargetRt,
};
use rig::{Dev, Spec, db_gain, devices, instantiate, resolve, same_shape};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};

/// Checks a chain's MIDI/audio flow (and preset references).
pub fn chain_flow(project: &Project, slots: &[Slot]) -> Result<Flow, String> {
    resolve(project, "", slots, &mut Vec::new()).map(|r| r.1)
}

/// What `slot` takes and gives inside preset `owner`. Fails on an unknown device or a preset
/// that contains `owner`.
pub fn slot_flow(project: &Project, owner: &str, slot: &Slot) -> Result<Flow, String> {
    resolve(project, "", std::slice::from_ref(slot), &mut vec![owner.to_string()]).map(|r| r.1)
}

/// What a preset takes and gives; `None` when it is empty or broken.
pub fn preset_flow(project: &Project, name: &str) -> Flow {
    let p = project.presets.get(name)?;
    resolve(project, "", &p.chain, &mut vec![name.to_string()]).ok()?.1
}

/// Instance key of a preset.
pub fn preset_key(name: &str) -> String {
    format!("preset/{name}")
}

/// Instance key of the copy of a preset that one input plays. Each input has its own copy:
/// its own notes, knobs and output. Preset names have no `:`.
fn copy_key(name: &str, input: &str, channel: Option<u8>) -> String {
    match channel {
        Some(c) => format!("preset/{name}:{input}:{c}"),
        None => format!("preset/{name}:{input}"),
    }
}

/// Instance key of what plays clips through `patch` to `output`: a copy of the patch, or a bare
/// route without one. Every (patch, output) has its own.
pub fn clip_key(midi: bool, patch: Option<&str>, output: &str) -> String {
    match patch {
        Some(p) => format!("preset/{p}:clip:{output}"),
        None if midi => format!("clip/midi/{output}"),
        None => format!("clip/audio/{output}"),
    }
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct PortInfo {
    pub name: String,
    pub connected: bool,
}

#[derive(Clone, PartialEq)]
struct InstSpec {
    nodes: Vec<Spec>,
    midi_in: bool,
    midi_out: bool,
    gain: f32,
    route: Route,
}

struct Built {
    spec: InstSpec,
    handles: Vec<rig::Handles>,
    controls: Option<ControlsKey>,
    /// A preset's copy for one input: its plugin windows and states are not the document's.
    copy: bool,
}

/// Song, scene, the song, generation, output routes, edited notes: what the running song was
/// built from.
type SongKey = (String, Option<String>, Song, u64, Vec<Result<Route, String>>, BTreeMap<String, Vec<Note>>);

type ControlsKey = Vec<(Vec<(usize, MidiCtl)>, Vec<TargetRt>)>;

#[derive(Clone, PartialEq, Default)]
struct RoutingKey {
    hears: Vec<Vec<u16>>,
    audio_in: Vec<Vec<u16>>,
    actions: Vec<(usize, MidiCtl, Action)>,
}

pub struct Engine {
    tx: SyncSender<Msg>,
    events: Receiver<Event>,
    garbage: Receiver<Garbage>,
    midi_tx: SyncSender<(usize, [u8; 3])>,
    shared: Arc<Shared>,
    status: AudioStatus,
    audio: Option<io::AudioHandle>,
    midi: io::Midi,
    clips: Clips,
    keys: HashMap<String, usize>,
    next_index: usize,
    generation: u64,
    built: HashMap<usize, Built>,
    meters: HashMap<usize, Arc<AtomicU32>>,
    /// Instance → its taps (see [`Engine::levels`]).
    taps: HashMap<usize, Vec<(String, Arc<meter::Meter>)>>,
    routing: Option<RoutingKey>,
    bus_names: Vec<String>,
    song: Option<SongKey>,
    /// Build problems by instance key or `song`.
    errors: BTreeMap<String, String>,
    /// Bus index → instance playing on it.
    slots: BTreeMap<usize, usize>,
    audition: Option<usize>,
    /// The patch the browser previews.
    preview: Option<Preset>,
}

const QUEUE: usize = 4096;
/// Instance key of the browser's preview.
const PREVIEW: &str = "preview";

impl Engine {
    /// Starts audio and MIDI.
    pub fn new(settings: &Settings) -> Self {
        Self::with_midi(settings, io::Midi::default(), true)
    }

    /// Without an audio device (headless tools); MIDI still works.
    pub fn offline(settings: &Settings) -> Self {
        Self::with_midi(settings, io::Midi::default(), false)
    }

    fn with_midi(settings: &Settings, mut midi: io::Midi, audio: bool) -> Self {
        let (tx, msgs) = sync_channel(QUEUE);
        let (ev_tx, events) = sync_channel(QUEUE);
        let (g_tx, garbage) = sync_channel(QUEUE);
        let (midi_tx, midi_in) = sync_channel(QUEUE);
        let (out_tx, out_rx) = sync_channel(QUEUE);
        let shared = Arc::new(Shared::default());
        let ports =
            Ports { msgs, events: ev_tx, garbage: g_tx, midi_in, midi_out: out_tx, shared: Arc::clone(&shared) };
        let (audio, status) =
            io::start(audio.then_some(&settings.audio), Process::new(ports), !settings.audio_inputs.is_empty());
        if let Some(e) = &status.error {
            log::warn!("audio: {e}");
        }
        midi.refresh(&midi_tx);
        midi.spawn_sender(out_rx);
        Self {
            tx,
            events,
            garbage,
            midi_tx,
            shared,
            status,
            audio: Some(audio),
            midi,
            clips: Clips::default(),
            keys: HashMap::new(),
            next_index: 0,
            generation: 0,
            built: HashMap::new(),
            meters: HashMap::new(),
            taps: HashMap::new(),
            routing: None,
            bus_names: Vec::new(),
            song: None,
            errors: BTreeMap::new(),
            slots: BTreeMap::new(),
            audition: None,
            preview: None,
        }
    }

    /// Reopens the audio device with new settings; every instance is rebuilt by the next
    /// [`Engine::sync`].
    pub fn restart(&mut self, settings: &Settings) {
        self.audio = None; // closes the device before reopening it
        let mut midi = std::mem::take(&mut self.midi);
        midi.disconnect_inputs();
        let clips = std::mem::take(&mut self.clips);
        *self = Engine::with_midi(settings, midi, true);
        self.clips = clips;
    }

    fn send(&self, msg: Msg) {
        if self.tx.try_send(msg).is_err() {
            log::warn!("engine queue full; message dropped");
        }
    }

    pub fn shared(&self) -> &Shared {
        &self.shared
    }

    pub fn status(&self) -> &AudioStatus {
        &self.status
    }

    pub fn errors(&self) -> &BTreeMap<String, String> {
        &self.errors
    }

    pub fn play(&self) {
        self.send(Msg::Play);
    }

    pub fn stop(&self) {
        self.send(Msg::Stop);
    }

    /// Moves the playhead now; cancels a waiting jump.
    pub fn seek(&self, beat: f64) {
        self.send(Msg::Seek(beat));
    }

    /// Moves the playhead to `to` when playback reaches `at`, to the sample. Stopping first
    /// moves it at once. Replaces a waiting jump.
    pub fn jump(&self, to: f64, at: f64) {
        self.send(Msg::Jump(Some((to.max(0.0), at))));
    }

    pub fn cancel_jump(&self) {
        self.send(Msg::Jump(None));
    }

    /// Plays `from..to` over and over; `None`: no loop.
    pub fn set_loop(&self, stretch: Option<(f64, f64)>) {
        self.send(Msg::Loop(stretch));
    }

    /// Releases every note everywhere.
    pub fn panic(&self) {
        self.send(Msg::Panic);
    }

    /// Sends all MIDI input to this instance (e.g. the preset being edited), or back to the
    /// song's routing with `None`.
    pub fn audition(&mut self, key: Option<&str>) {
        let i = key.and_then(|k| self.keys.get(k).copied());
        if i != self.audition {
            self.audition = i;
            self.send(Msg::Audition(i));
        }
    }

    /// Plays a MIDI message into an instance (on-screen keyboard).
    pub fn midi(&self, key: &str, msg: [u8; 3]) {
        if let Some(&inst) = self.keys.get(key) {
            self.send(Msg::Midi { inst, msg });
        }
    }

    /// Turns control `control` of instance `key` to `travel` (0..1), as its surface element
    /// would: for trying a control from the screen.
    pub fn turn(&self, key: &str, control: usize, travel: f32) {
        if let Some(&inst) = self.keys.get(key) {
            self.send(Msg::Turn { inst, control, travel: travel.clamp(0.0, 1.0) });
        }
    }

    /// Plays `patch` on its own, out of Master: the browser's preview. `None` removes it.
    pub fn preview(&mut self, project: &Project, settings: &Settings, patch: Option<Preset>) {
        self.preview = patch;
        match &self.preview {
            Some(p) => {
                let spec = self.spec(project, settings, PREVIEW, &p.chain, None, p.volume_db, false, None);
                self.apply(PREVIEW, spec, false);
            }
            None => self.remove(PREVIEW),
        }
    }

    /// Plays a MIDI message into the preview.
    pub fn preview_midi(&self, msg: [u8; 3]) {
        self.midi(PREVIEW, msg);
    }

    /// Plays an audio clip on its own out of Master, from its start: the browser's preview. `None`
    /// stops it.
    pub fn listen(&self, settings: &Settings, clip: Option<Arc<AudioClip>>) {
        let route = self.route(settings, backline_model::MASTER, false).unwrap_or_default();
        self.send(Msg::Listen(clip.map(|c| Box::new(Listening::new(c, route)))));
    }

    fn remove(&mut self, key: &str) {
        if let Some(i) = self.keys.remove(key) {
            self.built.remove(&i);
            self.meters.remove(&i);
            self.taps.remove(&i);
            self.errors.remove(key);
            self.send(Msg::Instance(i, None));
            self.generation += 1;
        }
    }

    /// Peak level since the last call, linear.
    pub fn meter(&self, key: &str) -> f32 {
        self.keys
            .get(key)
            .and_then(|i| self.meters.get(i))
            .map_or(0.0, |m| f32::from_bits(m.swap(0, Ordering::Relaxed)))
    }

    /// What each tap of instance `key` saw since the last call: after slot `id` (`id`), at the
    /// end of a rack's layer `k` (`id/k`), and at the input (`""`).
    pub fn levels(&self, key: &str) -> Vec<(String, Level)> {
        let taps = self.keys.get(key).and_then(|i| self.taps.get(i));
        taps.map(|t| t.iter().map(|(k, m)| (k.clone(), m.read())).collect()).unwrap_or_default()
    }

    /// Instance index of a key (matches [`Event::Control`]'s `inst`).
    pub fn instance(&self, key: &str) -> Option<usize> {
        self.keys.get(key).copied()
    }

    pub fn key(&self, inst: usize) -> Option<&str> {
        self.keys.iter().find(|(_, i)| **i == inst).map(|(k, _)| k.as_str())
    }

    /// Input bus → preset playing on it.
    pub fn live(&self) -> Vec<(String, String)> {
        self.slots
            .iter()
            .filter_map(|(bus, inst)| {
                let name = self.key(*inst)?.strip_prefix("preset/")?.split(':').next()?;
                Some((self.bus_names.get(*bus)?.clone(), name.to_string()))
            })
            .collect()
    }

    pub fn midi_inputs(&self) -> Vec<PortInfo> {
        self.midi.inputs.iter().map(|p| PortInfo { name: p.name.clone(), connected: p.conn.is_some() }).collect()
    }

    pub fn midi_outputs(&self) -> Vec<PortInfo> {
        self.midi
            .outputs
            .lock()
            .map(|o| o.iter().map(|p| PortInfo { name: p.name.clone(), connected: p.conn.is_some() }).collect())
            .unwrap_or_default()
    }

    /// Looks for MIDI devices plugged in or out. `true` when something changed (then sync).
    pub fn refresh_ports(&mut self) -> bool {
        let changed = self.midi.refresh(&self.midi_tx);
        if changed {
            self.routing = None;
            self.built.values_mut().for_each(|b| b.controls = None);
        }
        changed
    }

    /// Drains the audio thread's reports. Call every UI frame.
    pub fn poll(&mut self) -> Vec<Event> {
        while self.garbage.try_recv().is_ok() {}
        let events: Vec<Event> = self.events.try_iter().collect();
        for e in &events {
            if let Event::Slot { bus, inst } = e {
                match inst {
                    Some(i) => self.slots.insert(*bus, *i),
                    None => self.slots.remove(bus),
                };
            }
        }
        events
    }

    /// Opens an external plugin's own window.
    pub fn open_editor(&mut self, key: &str, owner: &str, slot: &str) -> Result<(), String> {
        let built = self.keys.get(key).and_then(|i| self.built.get_mut(i)).ok_or("not loaded")?;
        let n = devices(&built.spec.nodes)
            .iter()
            .position(|d| d.owner == owner && d.slot == slot)
            .ok_or("no such device")?;
        built.handles.get_mut(n).and_then(|h| h.editor.as_mut()).ok_or("this device has no editor of its own")?.open()
    }

    /// Parameter changes made in plugin windows: `(owner, slot, param, value)`.
    pub fn editor_changes(&mut self) -> Vec<(String, String, String, f32)> {
        let mut out = Vec::new();
        for b in self.built.values_mut().filter(|b| !b.copy) {
            let devs: Vec<(String, String)> =
                devices(&b.spec.nodes).iter().map(|d| (d.owner.clone(), d.slot.clone())).collect();
            for (h, (owner, slot)) in b.handles.iter_mut().zip(devs) {
                if let Some(ed) = h.editor.as_mut().filter(|e| e.is_open()) {
                    out.extend(ed.idle().into_iter().map(|(p, v)| (owner.clone(), slot.clone(), p, v)));
                }
            }
        }
        out
    }

    /// External plugins' current states (base64): `(owner, slot, state)`.
    pub fn plugin_states(&mut self) -> Vec<(String, String, String)> {
        let mut out = Vec::new();
        for b in self.built.values_mut().filter(|b| !b.copy) {
            let devs: Vec<(String, String)> =
                devices(&b.spec.nodes).iter().map(|d| (d.owner.clone(), d.slot.clone())).collect();
            for (h, (owner, slot)) in b.handles.iter_mut().zip(devs) {
                if let Some(bytes) = h.state.as_mut().and_then(|r| PluginStateReader::save_state(r.as_mut())) {
                    out.push((owner, slot, rig::encode64(&bytes)));
                }
            }
        }
        out
    }

    /// Clip from the cache (decoded on first use).
    pub fn audio_clip(&mut self, path: &std::path::Path) -> Result<Arc<AudioClip>, String> {
        self.clips.audio(path)
    }

    pub fn midi_clip(&mut self, path: &std::path::Path) -> Result<Arc<MidiClip>, String> {
        self.clips.midi(path)
    }

    /// Forgets decoded clips (files changed on disk); the next sync reloads them.
    pub fn reload_clips(&mut self) {
        self.clips.forget();
        self.song = None;
    }

    /// Brings the engine in line with the document. `song` is the song (and scene) the
    /// transport plays.
    pub fn sync(&mut self, project: &Project, settings: &Settings, song: Option<(&str, Option<&str>)>) {
        self.sync_routing(settings);
        // Each preset once for its editor, and once per input its preset blocks play it from.
        let mut copies = BTreeMap::<&str, Vec<String>>::new();
        for song in project.songs.values() {
            for t in std::iter::once(&song.main).chain(song.scenes.values()) {
                for b in &t.blocks {
                    if let BlockKind::Preset(pb) = &b.kind {
                        let key = copy_key(&pb.name, &pb.input, pb.channel);
                        let keys = copies.entry(pb.name.as_str()).or_default();
                        if !keys.contains(&key) {
                            keys.push(key);
                        }
                    }
                }
            }
        }
        let mut wanted = Vec::new();
        for (name, p) in &project.presets {
            let spec = self.spec(project, settings, &preset_key(name), &p.chain, Some(name), p.volume_db, p.mute, None);
            for key in copies.get(name.as_str()).into_iter().flatten() {
                wanted.push((key.clone(), spec.clone(), true));
            }
            wanted.push((preset_key(name), spec, false));
        }
        for (midi, patch, output) in clip_routes(project) {
            let key = clip_key(midi, patch.as_deref(), &output);
            let spec = self.clip_spec(project, settings, midi, patch.as_deref(), &output);
            wanted.push((key, spec, patch.is_some()));
        }
        if let Some(p) = &self.preview {
            let spec = self.spec(project, settings, PREVIEW, &p.chain, None, p.volume_db, false, None);
            wanted.push((PREVIEW.to_string(), spec, false));
        }
        let keep: Vec<String> = wanted.iter().map(|w| w.0.clone()).collect();
        for (key, spec, copy) in wanted {
            self.apply(&key, spec, copy);
        }
        let gone: Vec<(String, usize)> =
            self.keys.iter().filter(|(k, _)| !keep.contains(k)).map(|(k, i)| (k.clone(), *i)).collect();
        for (k, _) in gone {
            self.remove(&k);
        }
        for (name, p) in &project.presets {
            let owner = preset_key(name);
            self.sync_controls(settings, &owner, &owner, p);
            for key in copies.get(name.as_str()).into_iter().flatten() {
                self.sync_controls(settings, key, &owner, p);
            }
        }
        self.sync_song(project, settings, song);
    }

    /// What plays clips through `patch` to `output`.
    fn clip_spec(
        &self,
        project: &Project,
        settings: &Settings,
        midi: bool,
        patch: Option<&str>,
        output: &str,
    ) -> Result<InstSpec, String> {
        let Some(name) = patch else {
            let route = self.route(settings, output, midi)?;
            let nodes = vec![Spec::Tap(String::new())];
            return Ok(InstSpec { nodes, midi_in: midi, midi_out: midi, gain: 1.0, route });
        };
        let p = project.presets.get(name).ok_or_else(|| format!("no patch `{name}`"))?;
        let key = preset_key(name);
        let spec = self.spec(project, settings, &key, &p.chain, Some(name), p.volume_db, p.mute, Some(output))?;
        if spec.midi_in != midi {
            let wants = if midi { "takes audio, not notes" } else { "takes notes, not audio" };
            return Err(format!("{name} {wants}"));
        }
        Ok(spec)
    }

    /// `output` is a clip's; a preset plays to Master or the first MIDI output until a preset
    /// block routes it.
    #[allow(clippy::too_many_arguments)]
    fn spec(
        &self,
        project: &Project,
        settings: &Settings,
        key: &str,
        chain: &[Slot],
        preset: Option<&str>,
        volume_db: f32,
        mute: bool,
        output: Option<&str>,
    ) -> Result<InstSpec, String> {
        let mut stack: Vec<String> = preset.map(String::from).into_iter().collect();
        let (mut nodes, flow) = resolve(project, key, chain, &mut stack)?;
        nodes.insert(0, Spec::Tap(String::new()));
        let (midi_in, midi_out) = flow.unwrap_or((true, false));
        let route = match output {
            Some(o) => self.route(settings, o, midi_out)?,
            None if midi_out => {
                settings.midi_outputs.first().and_then(|o| self.route(settings, &o.name, true).ok()).unwrap_or_default()
            }
            None => self.route(settings, backline_model::MASTER, false)?,
        };
        Ok(InstSpec { nodes, midi_in, midi_out, gain: if mute { 0.0 } else { db_gain(volume_db) }, route })
    }

    /// The channels of audio bus `output` (Master when it is missing), or the port of MIDI
    /// output bus `output`.
    fn route(&self, settings: &Settings, output: &str, midi: bool) -> Result<Route, String> {
        if midi {
            let port = settings
                .midi_output(output)
                .map(|o| o.port.clone())
                .ok_or_else(|| format!("no MIDI output bus `{output}`"))?;
            let i = self.midi.output_index(&port).ok_or_else(|| format!("MIDI port `{port}` is not connected"))?;
            return Ok(Route::midi(i));
        }
        let bus = settings.output(output).or_else(|| settings.output(backline_model::MASTER));
        let max = self.status.outputs.max(2);
        Ok(bus.map_or(Route::audio([0, 1]), |b| {
            Route::audio(b.channels.iter().copied().filter(|c| usize::from(*c) < max))
        }))
    }

    fn apply(&mut self, key: &str, spec: Result<InstSpec, String>, copy: bool) {
        let flow = |e: &Self, i: usize| e.built.get(&i).map(|b| (b.spec.midi_in, b.spec.midi_out));
        let idx = self.keys.get(key).copied();
        let before = idx.and_then(|i| flow(self, i));
        self.apply_spec(key, spec, copy);
        if copy {
            // Reported once, under the preset's own key.
            self.errors.remove(key);
        }
        // Preset blocks route by what the preset gives.
        if let Some(i) = idx
            && flow(self, i) != before
        {
            self.generation += 1;
        }
    }

    fn apply_spec(&mut self, key: &str, spec: Result<InstSpec, String>, copy: bool) {
        let idx = match self.keys.get(key) {
            Some(i) => *i,
            None => {
                let i = self.next_index;
                if i >= process::MAX_INSTANCES {
                    self.errors.insert(key.into(), "too many presets and players".into());
                    return;
                }
                self.next_index += 1;
                self.keys.insert(key.into(), i);
                self.generation += 1;
                i
            }
        };
        let spec = match spec {
            Ok(s) => s,
            Err(e) => {
                self.errors.insert(key.into(), e);
                if self.built.remove(&idx).is_some() {
                    self.send(Msg::Instance(idx, None));
                }
                return;
            }
        };
        if let Some(b) = self.built.get(&idx)
            && same_shape(&b.spec.nodes, &spec.nodes)
            && (b.spec.midi_in, b.spec.midi_out, b.spec.route) == (spec.midi_in, spec.midi_out, spec.route)
        {
            let msgs = diff(idx, &b.spec, &spec);
            for m in msgs {
                self.send(m);
            }
            if let Some(b) = self.built.get_mut(&idx) {
                b.spec = spec;
            }
            self.errors.remove(key);
            return;
        }
        let mut handles = Vec::new();
        let mut taps = Vec::new();
        let sr = if self.status.sample_rate > 0 { self.status.sample_rate as f32 } else { 48_000.0 };
        match instantiate(&spec.nodes, sr, &mut handles, &mut taps) {
            Ok(chain) => {
                self.taps.insert(idx, taps);
                let meter = Arc::clone(self.meters.entry(idx).or_default());
                let mut inst = Instance::new(chain, spec.midi_in, spec.midi_out, spec.route, meter);
                inst.gain = spec.gain;
                self.send(Msg::Instance(idx, Some(Box::new(inst))));
                self.built.insert(idx, Built { spec, handles, controls: None, copy });
                self.errors.remove(key);
            }
            Err(e) => {
                self.errors.insert(key.into(), e);
            }
        }
    }

    fn sync_routing(&mut self, settings: &Settings) {
        let mut names = vec![ALL_INPUTS.to_string()];
        names.extend(settings.inputs.iter().map(|b| b.name.clone()));
        let audio_start = names.len();
        names.extend(settings.audio_inputs.iter().map(|b| b.name.clone()));
        let hears: Vec<Vec<u16>> = self
            .midi
            .inputs
            .iter()
            .map(|port| {
                names
                    .iter()
                    .map(|bus| {
                        (0..16u8).filter(|c| settings.bus_hears(bus, &port.name, *c)).fold(0u16, |m, c| m | 1 << c)
                    })
                    .collect()
            })
            .collect();
        let mut audio_in = vec![Vec::new(); audio_start];
        audio_in.extend(settings.audio_inputs.iter().map(|b| b.channels.clone()));
        let mut actions = Vec::new();
        for c in &settings.controllers {
            let Some(port) = self.midi.inputs.iter().position(|p| !c.port.is_empty() && p.name.contains(&c.port))
            else {
                continue;
            };
            for (element, ctl) in &c.map {
                if let Some(a) = Action::from_element(element) {
                    actions.push((port, *ctl, a));
                }
            }
        }
        let key = RoutingKey { hears, audio_in, actions };
        if self.routing.as_ref() != Some(&key) || self.bus_names != names {
            self.send(Msg::Routing(Box::new(Routing {
                hears: key.hears.clone(),
                audio_in: key.audio_in.clone(),
                actions: key.actions.clone(),
            })));
            self.routing = Some(key);
            if self.bus_names != names {
                self.bus_names = names;
                self.song = None;
            }
        }
    }

    /// Controls of instance `key`, whose devices `owner` (the preset's key) holds. Each target
    /// keeps the saved value a preset block resets it to.
    fn sync_controls(&mut self, settings: &Settings, key: &str, owner: &str, preset: &backline_model::Preset) {
        let Some(&idx) = self.keys.get(key) else { return };
        let Some(built) = self.built.get(&idx) else { return };
        let devs: Vec<&Dev> = devices(&built.spec.nodes);
        let mut rt = Vec::new();
        let mut ck: ControlsKey = Vec::new();
        for control in &preset.controls {
            let mut sources = Vec::new();
            if let Some(el) = &control.element {
                for c in settings.controllers.iter().filter(|c| c.surface == preset.surface) {
                    let port = self.midi.inputs.iter().position(|p| !c.port.is_empty() && p.name.contains(&c.port));
                    if let (Some(port), Some(ctl)) = (port, c.map.get(el)) {
                        sources.push((port, *ctl));
                    }
                }
            }
            let mut targets = Vec::new();
            for t in &control.targets {
                let Some(d) = devs.iter().position(|d| d.owner == owner && d.slot == t.device) else { continue };
                let Some(dev) = devs.get(d) else { continue };
                let Some(param) =
                    backline_devices::info(&dev.plugin).and_then(|i| i.params.iter().find(|p| p.id == t.param))
                else {
                    continue;
                };
                let saved = dev.params.get(param.id).copied().unwrap_or(param.default);
                targets.push(TargetRt { device: d, param: param.id, min: t.min, max: t.max, curve: t.curve, saved });
            }
            ck.push((sources.clone(), targets.clone()));
            rt.push(ControlRt { sources, targets });
        }
        if built.controls.as_ref() != Some(&ck) {
            self.send(Msg::Controls(idx, rt));
            if let Some(b) = self.built.get_mut(&idx) {
                b.controls = Some(ck);
            }
        }
    }

    fn sync_song(&mut self, project: &Project, settings: &Settings, focus: Option<(&str, Option<&str>)>) {
        let Some((name, scene)) = focus else {
            if self.song.take().is_some() {
                self.send(Msg::Song(None));
            }
            return;
        };
        let Some(song) = project.songs.get(name) else {
            self.errors.insert("song".into(), format!("no song `{name}`"));
            return;
        };
        let routes = settings
            .outputs
            .iter()
            .map(|b| self.route(settings, &b.name, false))
            .chain(settings.midi_outputs.iter().map(|b| self.route(settings, &b.name, true)))
            .collect();
        let notes = project.notes.clone();
        let key = (name.to_string(), scene.map(String::from), song.clone(), self.generation, routes, notes);
        if self.song.as_ref() == Some(&key) {
            return;
        }
        self.errors.remove("song");
        match self.build_song(project, settings, song, scene) {
            Ok(rt) => self.send(Msg::Song(Some(Box::new(rt)))),
            Err(e) => {
                self.errors.insert("song".into(), e);
                self.send(Msg::Song(None));
            }
        }
        self.song = Some(key);
    }

    /// The instance clips play through; a problem when it doesn't exist.
    fn clip_instance(
        &self,
        midi: bool,
        patch: Option<&str>,
        output: &str,
        problems: &mut Vec<String>,
    ) -> Option<usize> {
        let inst = self.keys.get(&clip_key(midi, patch, output)).copied().filter(|i| self.built.contains_key(i));
        if inst.is_none() {
            problems.push(match patch {
                Some(p) => format!("{p} can't play this clip"),
                None => format!("no output `{output}`"),
            });
        }
        inst
    }

    fn build_song(
        &mut self,
        project: &Project,
        settings: &Settings,
        song: &Song,
        scene: Option<&str>,
    ) -> Result<SongRt, String> {
        let flat = flatten(song, scene)?;
        let tempo = song.tempo_map(scene)?;
        let mut items = Vec::new();
        let mut problems = Vec::new();
        for f in &flat {
            let kind = match &f.kind {
                BlockKind::Preset(p) => {
                    let bus = self.bus_names.iter().position(|b| *b == p.input);
                    match (bus, self.keys.get(&copy_key(&p.name, &p.input, p.channel))) {
                        (Some(bus), Some(&inst)) => {
                            let midi = self.built.get(&inst).is_some_and(|b| b.spec.midi_out);
                            let route = self.route(settings, &p.output, midi).unwrap_or_else(|e| {
                                problems.push(format!("{}: {e}", p.name));
                                Route::default()
                            });
                            ItemKind::Preset { bus, channel: p.channel, inst, route }
                        }
                        (None, _) => {
                            problems.push(format!("no input bus `{}`", p.input));
                            continue;
                        }
                        (_, None) => {
                            problems.push(format!("no preset `{}`", p.name));
                            continue;
                        }
                    }
                }
                BlockKind::Audio(a) => {
                    let inst = self.clip_instance(false, a.patch.as_deref(), &a.output, &mut problems);
                    let clip = self.clips.audio(&project.root.join(&a.file)).map_err(|e| problems.push(e));
                    let (Ok(clip), Some(inst)) = (clip, inst) else { continue };
                    let warp = (a.warp.on && a.warp.bpm > 0.0).then(|| a.warp.clone());
                    ItemKind::Audio(Box::new(AudioRt {
                        clip,
                        inst,
                        gain: db_gain(a.gain_db),
                        looped: a.looped,
                        reverse: a.reverse,
                        offset: f.offset,
                        speed: a.speed(),
                        fade_in: a.fade_in,
                        fade_out: a.fade_out,
                        warp,
                    }))
                }
                BlockKind::Midi(m) => {
                    let inst = self.clip_instance(true, m.patch.as_deref(), &m.output, &mut problems);
                    let clip = self.clips.midi(&project.root.join(&m.file));
                    let clip = match project.notes.get(&m.file) {
                        Some(notes) => Ok(Arc::new(MidiClip::with_notes(clip.ok().as_deref(), notes))),
                        None => clip.map_err(|e| problems.push(e)),
                    };
                    let (Ok(clip), Some(inst)) = (clip, inst) else { continue };
                    let bar = backline_model::bar_len(tempo.sig_at(f.at));
                    let own = ((clip.beats / bar).ceil().max(1.0)) * bar;
                    let loop_len = m.looped.then_some(if m.loop_len > 0.0 { m.loop_len } else { own });
                    ItemKind::Midi { clip, inst, transpose: m.transpose, loop_len, offset: f.offset }
                }
                BlockKind::Tempo(_) | BlockKind::Scene(_) => continue,
            };
            items.push(Item { at: f.at, len: f.len, skip: f.skip, kind });
        }
        if !problems.is_empty() {
            problems.sort();
            problems.dedup();
            self.errors.insert("song".into(), problems.join("; "));
        }
        Ok(SongRt { tempo, items, len: song.len(scene) })
    }
}

/// (is MIDI, patch, output) of every clip in the project.
fn clip_routes(project: &Project) -> std::collections::BTreeSet<(bool, Option<String>, String)> {
    let timelines = project.songs.values().flat_map(|s| std::iter::once(&s.main).chain(s.scenes.values()));
    timelines
        .flat_map(|t| &t.blocks)
        .filter_map(|b| match &b.kind {
            BlockKind::Audio(a) => Some((false, a.patch.clone(), a.output.clone())),
            BlockKind::Midi(m) => Some((true, m.patch.clone(), m.output.clone())),
            _ => None,
        })
        .collect()
}

/// Messages that turn instance `a` into `b` (same shape).
fn diff(idx: usize, a: &InstSpec, b: &InstSpec) -> Vec<Msg> {
    let mut out = Vec::new();
    for (n, (x, y)) in devices(&a.nodes).into_iter().zip(devices(&b.nodes)).enumerate() {
        if x.params != y.params {
            let Some(info) = backline_devices::info(&y.plugin) else { continue };
            for p in info.params {
                let (old, new) = (x.params.get(p.id), y.params.get(p.id));
                if old != new {
                    out.push(Msg::Param { inst: idx, device: n, id: p.id, value: new.copied().unwrap_or(p.default) });
                }
            }
        }
        if x.bypass != y.bypass {
            out.push(Msg::Bypass { inst: idx, device: n, on: y.bypass });
        }
    }
    if a.gain != b.gain {
        out.push(Msg::Gain { inst: idx, gain: b.gain });
    }
    out
}

#[cfg(test)]
mod tests;
