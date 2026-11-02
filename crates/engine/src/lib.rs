//! The realtime engine.
//!
//! Every preset and player of the project is a live *instance*, so switching presets on stage
//! is instant. [`Engine::sync`] turns the document into instances and a sequenced song,
//! sending only what changed: a parameter edit becomes a parameter message, a new device
//! rebuilds that one instance.

mod chain;
mod clips;
mod io;
mod process;
mod rig;

pub use clips::{AudioClip, Clips, MidiClip, load_audio, load_midi};
pub use io::{AudioStatus, audio_devices};
pub use process::{Action, Event, Shared};
pub use rig::Flow;

use backline_devices::PluginStateReader;
use backline_model::{ALL_INPUTS, BlockKind, Curve, MidiCtl, Project, Settings, Slot, SlotKind, Song, flatten};
use process::{ControlRt, Garbage, Instance, Item, ItemKind, Msg, Ports, Process, Routing, SongRt, TargetRt};
use rig::{Dev, Spec, db_gain, devices, instantiate, resolve, same_shape};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};

/// Checks a chain's MIDI/audio flow (and preset references).
pub fn chain_flow(project: &Project, slots: &[Slot]) -> Result<Flow, String> {
    resolve(project, "", slots, &mut Vec::new()).map(|r| r.1)
}

/// Instance key of a preset, audio player or MIDI player.
pub fn preset_key(name: &str) -> String {
    format!("preset/{name}")
}
pub fn audio_player_key(name: &str) -> String {
    format!("audio/{name}")
}
pub fn midi_player_key(name: &str) -> String {
    format!("midi/{name}")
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
    gain: f32,
    outputs: Vec<u16>,
    midi_out: Option<usize>,
}

struct Built {
    spec: InstSpec,
    handles: Vec<rig::Handles>,
    controls: Option<ControlsKey>,
}

type ControlsKey = Vec<(Vec<(usize, MidiCtl)>, Vec<(usize, &'static str, f32, f32, Curve)>)>;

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
    routing: Option<RoutingKey>,
    bus_names: Vec<String>,
    song: Option<(String, Option<String>, Song, u64)>,
    /// Build problems by instance key or `song`.
    errors: BTreeMap<String, String>,
    /// Bus index → instance playing on it.
    slots: BTreeMap<usize, usize>,
    audition: Option<usize>,
}

const QUEUE: usize = 4096;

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
            routing: None,
            bus_names: Vec::new(),
            song: None,
            errors: BTreeMap::new(),
            slots: BTreeMap::new(),
            audition: None,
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

    /// Makes a preset play on an input bus, as a preset block would.
    pub fn set_live(&self, bus: &str, preset: Option<&str>) {
        let Some(bus) = self.bus_names.iter().position(|b| b == bus) else { return };
        let inst = preset.and_then(|p| self.keys.get(&preset_key(p)).copied());
        self.send(Msg::Slot { bus, channel: None, inst });
    }

    /// Plays a MIDI message into an instance (on-screen keyboard).
    pub fn midi(&self, key: &str, msg: [u8; 3]) {
        if let Some(&inst) = self.keys.get(key) {
            self.send(Msg::Midi { inst, msg });
        }
    }

    /// Peak level since the last call, linear.
    pub fn meter(&self, key: &str) -> f32 {
        self.keys
            .get(key)
            .and_then(|i| self.meters.get(i))
            .map_or(0.0, |m| f32::from_bits(m.swap(0, Ordering::Relaxed)))
    }

    /// Instance index of a key (matches [`Event::Control`]'s `inst`).
    pub fn instance(&self, key: &str) -> Option<usize> {
        self.keys.get(key).copied()
    }

    pub fn key(&self, inst: usize) -> Option<&str> {
        self.keys.iter().find(|(_, i)| **i == inst).map(|(k, _)| k.as_str())
    }

    /// Input bus → key of the instance playing on it.
    pub fn live(&self) -> Vec<(String, String)> {
        self.slots
            .iter()
            .filter_map(|(bus, inst)| Some((self.bus_names.get(*bus)?.clone(), self.key(*inst)?.to_string())))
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
        for b in self.built.values_mut() {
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
        for b in self.built.values_mut() {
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
        let mut wanted = Vec::new();
        for (name, p) in &project.presets {
            let spec =
                self.spec(project, settings, &preset_key(name), &p.chain, Some(name), p.volume_db, p.mute, &p.output);
            wanted.push((preset_key(name), spec));
        }
        for (name, p) in &project.audio_players {
            let key = audio_player_key(name);
            let spec =
                self.spec(project, settings, &key, &p.chain, None, p.volume_db, false, &p.output).and_then(|s| {
                    if s.midi_in { Err("audio players take audio effects only".to_string()) } else { Ok(s) }
                });
            wanted.push((key, spec));
        }
        for (name, p) in &project.midi_players {
            let key = midi_player_key(name);
            let mut chain = p.chain.clone();
            let mut db = p.volume_db;
            if let Some(inst) = &p.instrument {
                chain.push(Slot {
                    id: "instrument".into(),
                    bypass: false,
                    kind: SlotKind::Preset { preset: inst.clone() },
                });
                db += project.presets.get(inst).map_or(0.0, |x| x.volume_db);
            }
            let spec = self.spec(project, settings, &key, &chain, None, db, false, &p.output);
            wanted.push((key, spec));
        }
        let keep: Vec<String> = wanted.iter().map(|w| w.0.clone()).collect();
        for (key, spec) in wanted {
            self.apply(&key, spec);
        }
        let gone: Vec<(String, usize)> =
            self.keys.iter().filter(|(k, _)| !keep.contains(k)).map(|(k, i)| (k.clone(), *i)).collect();
        for (k, i) in gone {
            self.keys.remove(&k);
            self.built.remove(&i);
            self.meters.remove(&i);
            self.errors.remove(&k);
            self.send(Msg::Instance(i, None));
            self.generation += 1;
        }
        for (name, p) in &project.presets {
            self.sync_controls(settings, &preset_key(name), p);
        }
        self.sync_song(project, song);
    }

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
        output: &str,
    ) -> Result<InstSpec, String> {
        let mut stack: Vec<String> = preset.map(String::from).into_iter().collect();
        let (nodes, flow) = resolve(project, key, chain, &mut stack)?;
        let (midi_in, ends_midi) = flow.unwrap_or((true, false));
        let midi_out = if ends_midi {
            let port = settings
                .midi_output(output)
                .map(|o| o.port.clone())
                .ok_or_else(|| format!("no MIDI output bus `{output}`"))?;
            Some(self.midi.output_index(&port).ok_or_else(|| format!("MIDI port `{port}` is not connected"))?)
        } else {
            None
        };
        let bus = settings.output(output).or_else(|| settings.output(backline_model::MASTER));
        let max = self.status.outputs.max(2);
        let outputs =
            bus.map_or(vec![0, 1], |b| b.channels.iter().copied().filter(|c| usize::from(*c) < max).collect());
        Ok(InstSpec { nodes, midi_in, gain: if mute { 0.0 } else { db_gain(volume_db) }, outputs, midi_out })
    }

    fn apply(&mut self, key: &str, spec: Result<InstSpec, String>) {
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
            && (b.spec.midi_in, &b.spec.outputs, b.spec.midi_out) == (spec.midi_in, &spec.outputs, spec.midi_out)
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
        let sr = if self.status.sample_rate > 0 { self.status.sample_rate as f32 } else { 48_000.0 };
        match instantiate(&spec.nodes, sr, &mut handles) {
            Ok(chain) => {
                let meter = Arc::clone(self.meters.entry(idx).or_default());
                let mut inst = Instance::new(chain, spec.midi_in, meter);
                inst.gain = spec.gain;
                inst.outputs = spec.outputs.clone();
                inst.midi_out = spec.midi_out;
                self.send(Msg::Instance(idx, Some(Box::new(inst))));
                self.built.insert(idx, Built { spec, handles, controls: None });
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

    fn sync_controls(&mut self, settings: &Settings, key: &str, preset: &backline_model::Preset) {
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
                let Some(d) = devs.iter().position(|d| d.owner == key && d.slot == t.device) else { continue };
                let plugin = devs.get(d).map(|x| x.plugin.as_str()).unwrap_or_default();
                let Some(param) =
                    backline_devices::info(plugin).and_then(|i| i.params.iter().find(|p| p.id == t.param))
                else {
                    continue;
                };
                targets.push((d, param.id, t.min, t.max, t.curve));
            }
            ck.push((sources.clone(), targets.clone()));
            rt.push(ControlRt {
                sources,
                targets: targets
                    .into_iter()
                    .map(|(device, param, min, max, curve)| TargetRt { device, param, min, max, curve })
                    .collect(),
            });
        }
        if built.controls.as_ref() != Some(&ck) {
            self.send(Msg::Controls(idx, rt));
            if let Some(b) = self.built.get_mut(&idx) {
                b.controls = Some(ck);
            }
        }
    }

    fn sync_song(&mut self, project: &Project, focus: Option<(&str, Option<&str>)>) {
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
        let key = (name.to_string(), scene.map(String::from), song.clone(), self.generation);
        if self.song.as_ref() == Some(&key) {
            return;
        }
        self.errors.remove("song");
        match self.build_song(project, song, scene) {
            Ok(rt) => self.send(Msg::Song(Some(Box::new(rt)))),
            Err(e) => {
                self.errors.insert("song".into(), e);
                self.send(Msg::Song(None));
            }
        }
        self.song = Some(key);
    }

    fn build_song(&mut self, project: &Project, song: &Song, scene: Option<&str>) -> Result<SongRt, String> {
        let flat = flatten(song, scene)?;
        let tempo = song.tempo_map(scene)?;
        let mut items = Vec::new();
        let mut problems = Vec::new();
        for f in &flat {
            let kind = match &f.kind {
                BlockKind::Preset(p) => {
                    let bus = self.bus_names.iter().position(|b| *b == p.input);
                    match (bus, self.keys.get(&preset_key(&p.name))) {
                        (Some(bus), Some(&inst)) => ItemKind::Preset { bus, channel: p.channel, inst },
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
                    let clip = self.clips.audio(&project.root.join(&a.file));
                    match (clip, self.keys.get(&audio_player_key(&a.player))) {
                        (Ok(clip), Some(&inst)) => {
                            ItemKind::Audio { clip, inst, gain: db_gain(a.gain_db), looped: a.looped }
                        }
                        (Err(e), _) => {
                            problems.push(e);
                            continue;
                        }
                        (_, None) => {
                            problems.push(format!("no audio player `{}`", a.player));
                            continue;
                        }
                    }
                }
                BlockKind::Midi(m) => {
                    let clip = self.clips.midi(&project.root.join(&m.file));
                    match (clip, self.keys.get(&midi_player_key(&m.player))) {
                        (Ok(clip), Some(&inst)) => {
                            let bar = backline_model::bar_len(tempo.sig_at(f.at));
                            let loop_len = m.looped.then(|| ((clip.beats / bar).ceil().max(1.0)) * bar);
                            ItemKind::Midi { clip, inst, transpose: m.transpose, loop_len }
                        }
                        (Err(e), _) => {
                            problems.push(e);
                            continue;
                        }
                        (_, None) => {
                            problems.push(format!("no MIDI player `{}`", m.player));
                            continue;
                        }
                    }
                }
                BlockKind::Tempo(_) | BlockKind::Scene(_) => continue,
            };
            items.push(Item { at: f.at, len: f.len, kind });
        }
        if !problems.is_empty() {
            problems.dedup();
            self.errors.insert("song".into(), problems.join("; "));
        }
        Ok(SongRt { tempo, items, len: song.len(scene) })
    }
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
