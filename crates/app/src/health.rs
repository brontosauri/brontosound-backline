//! The pre-show checklist: everything the active setlist needs, checked against this machine.

use crate::App;
use backline_engine::{audio_player_key, chain_flow, midi_player_key, preset_key};
use backline_model::{ALL_INPUTS, BlockKind, Project, Slot, SlotKind, flatten, walk};
use serde::Serialize;
use std::collections::BTreeSet;

#[derive(Debug, Clone, Default, Serialize)]
pub struct Health {
    pub checks: Vec<Check>,
    /// Devices that load / devices used.
    pub plugins: (usize, usize),
    /// MIDI inputs the setlist uses and whether something is connected to each.
    pub inputs: Vec<(String, bool)>,
    /// Audio output buses the setlist uses and whether the device has their channels.
    pub outputs: Vec<(String, bool)>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Check {
    pub ok: bool,
    pub what: String,
    /// What to do about it (empty when ok).
    pub fix: String,
}

impl Health {
    pub fn ready(&self) -> bool {
        self.checks.iter().all(|c| c.ok)
    }

    pub fn problems(&self) -> impl Iterator<Item = &Check> {
        self.checks.iter().filter(|c| !c.ok)
    }

    fn ok(&mut self, what: String) {
        self.checks.push(Check { ok: true, what, fix: String::new() });
    }

    fn fail(&mut self, what: String, fix: &str) {
        self.checks.push(Check { ok: false, what, fix: fix.into() });
    }
}

/// What the setlist uses.
#[derive(Default)]
struct Uses {
    songs: Vec<String>,
    presets: BTreeSet<String>,
    audio_players: BTreeSet<String>,
    midi_players: BTreeSet<String>,
    inputs: BTreeSet<String>,
    clips: BTreeSet<String>,
}

fn uses(app: &App) -> Uses {
    let p = &app.project;
    let mut u = Uses { songs: app.setlist_songs(), ..Default::default() };
    if u.songs.is_empty() {
        u.songs = p.songs.keys().cloned().collect();
    }
    for name in &u.songs {
        let Some(song) = p.songs.get(name) else { continue };
        for t in std::iter::once(&song.main).chain(song.scenes.values()) {
            for b in &t.blocks {
                match &b.kind {
                    BlockKind::Preset(x) => {
                        u.presets.insert(x.name.clone());
                        u.inputs.insert(x.input.clone());
                    }
                    BlockKind::Audio(x) => {
                        u.audio_players.insert(x.player.clone());
                        u.clips.insert(x.file.clone());
                    }
                    BlockKind::Midi(x) => {
                        u.midi_players.insert(x.player.clone());
                        u.clips.insert(x.file.clone());
                        if let Some(i) = p.midi_players.get(&x.player).and_then(|m| m.instrument.clone()) {
                            u.presets.insert(i);
                        }
                    }
                    BlockKind::Tempo(_) | BlockKind::Scene(_) => {}
                }
            }
        }
    }
    // Presets nested in presets.
    let mut queue: Vec<String> = u.presets.iter().cloned().collect();
    while let Some(name) = queue.pop() {
        let Some(preset) = p.presets.get(&name) else { continue };
        walk(&preset.chain, &mut |s: &Slot| {
            if let SlotKind::Preset { preset } = &s.kind
                && u.presets.insert(preset.clone())
            {
                queue.push(preset.clone());
            }
        });
    }
    u
}

fn plugins_in(chain: &[Slot], out: &mut BTreeSet<String>) {
    walk(chain, &mut |s: &Slot| {
        if let Some(id) = s.plugin() {
            out.insert(id.to_string());
        }
    });
}

pub(crate) fn check(app: &mut App) -> Health {
    let mut h = Health::default();
    let u = uses(app);
    let p: &Project = &app.project;
    let settings = &app.settings;
    let engine = &app.engine;

    // Audio interface.
    let st = engine.status();
    match &st.error {
        None => h.ok(format!("{} running at {} Hz, {} outputs", st.device, st.sample_rate, st.outputs)),
        Some(e) => h.fail(format!("Audio interface: {e}"), "Connect the interface, then pick it in Settings › Audio."),
    }
    let load = engine.shared().load();
    if load > 0.8 {
        h.fail(format!("DSP load is {:.0}%", load * 100.0), "Raise the buffer size in Settings › Audio.");
    }

    // Setlist songs exist and expand.
    for s in &u.songs {
        match p.songs.get(s) {
            None => h.fail(format!("Setlist song `{s}` does not exist"), "Remove it from the setlist or create it."),
            Some(song) => {
                if let Err(e) = flatten(song, None) {
                    h.fail(format!("Song `{s}`: {e}"), "Fix the scene blocks in the song.");
                }
            }
        }
    }

    // MIDI inputs.
    let ports = engine.midi_inputs();
    for bus in &u.inputs {
        let connected = if bus == ALL_INPUTS {
            // ALSA's "Midi Through" is always there and is not a controller.
            ports.iter().any(|x| x.connected && !x.name.starts_with("Midi Through"))
        } else {
            settings.input(bus).is_some_and(|b| {
                b.sources
                    .iter()
                    .any(|src| ports.iter().any(|x| x.connected && !src.port.is_empty() && x.name.contains(&src.port)))
            }) || settings.audio_input(bus).is_some_and(|_| st.inputs > 0)
        };
        h.inputs.push((bus.clone(), connected));
        if connected {
            h.ok(format!("Input `{bus}` connected"));
        } else if bus != ALL_INPUTS && settings.input(bus).is_none() && settings.audio_input(bus).is_none() {
            h.fail(format!("Input bus `{bus}` is not defined on this machine"), "Add it in Settings › Inputs.");
        } else {
            h.fail(
                format!("Nothing is connected to input `{bus}`"),
                "Plug in the controller (or fix the port name in Settings › Inputs).",
            );
        }
    }

    // Outputs.
    let mut outs = BTreeSet::new();
    for name in &u.presets {
        if let Some(x) = p.presets.get(name) {
            outs.insert(x.output.clone());
        }
    }
    for name in &u.audio_players {
        if let Some(x) = p.audio_players.get(name) {
            outs.insert(x.output.clone());
        }
    }
    for name in &u.midi_players {
        if let Some(x) = p.midi_players.get(name) {
            if x.instrument.is_some() {
                outs.insert(x.output.clone());
            } else {
                let port = settings.midi_output(&x.output).map(|m| m.port.clone());
                let ok = port.as_ref().is_some_and(|port| {
                    engine.midi_outputs().iter().any(|o| o.connected && o.name.contains(port.as_str()))
                });
                if !ok {
                    h.fail(
                        format!("MIDI player `{name}`: MIDI output `{}` is not connected", x.output),
                        "Define the bus in Settings › MIDI outputs and plug in the device.",
                    );
                }
            }
        }
    }
    for bus in outs {
        let ok = settings
            .output(&bus)
            .is_some_and(|b| st.error.is_some() || b.channels.iter().all(|c| usize::from(*c) < st.outputs.max(2)));
        h.outputs.push((bus.clone(), ok));
        if !ok {
            h.fail(
                format!("Output bus `{bus}` is not available on this interface"),
                "Map it to existing channels in Settings › Outputs.",
            );
        }
    }

    // Presets and players: references, flow, plugins.
    let mut used_plugins = BTreeSet::new();
    let mut chains: Vec<(String, &[Slot])> = Vec::new();
    for name in &u.presets {
        match p.presets.get(name) {
            Some(x) => chains.push((preset_key(name), &x.chain)),
            None => h.fail(format!("Preset `{name}` does not exist"), "Create it, or change the preset block."),
        }
    }
    for name in &u.audio_players {
        match p.audio_players.get(name) {
            Some(x) => chains.push((audio_player_key(name), &x.chain)),
            None => h.fail(
                format!("Audio player `{name}` does not exist"),
                "Create it, or pick another player in the clip block.",
            ),
        }
    }
    for name in &u.midi_players {
        match p.midi_players.get(name) {
            Some(x) => chains.push((midi_player_key(name), &x.chain)),
            None => h.fail(
                format!("MIDI player `{name}` does not exist"),
                "Create it, or pick another player in the clip block.",
            ),
        }
    }
    let externals = backline_devices::external();
    for (key, chain) in &chains {
        if let Err(e) = chain_flow(p, chain) {
            h.fail(format!("{key}: {e}"), "Reorder the chain: MIDI effects, then an instrument, then audio effects.");
        }
        if let Some(e) = engine.errors().get(key) {
            h.fail(format!("{key}: {e}"), "Open it on the Instruments page and fix or replace the device.");
        }
        plugins_in(chain, &mut used_plugins);
    }
    let mut working = 0;
    for id in &used_plugins {
        let found = backline_devices::kind(id).is_some()
            && (!backline_devices::is_external(id) || externals.iter().any(|e| &e.id == id));
        if found {
            working += 1;
        } else {
            h.fail(
                format!("Plugin `{id}` is not installed"),
                "Install it, add its folder in Settings › Plugins, and rescan.",
            );
        }
    }
    h.plugins = (working, used_plugins.len());

    // Surfaces: a controller for every surface whose controls are bound.
    let connected: Vec<&str> = ports.iter().filter(|x| x.connected).map(|x| x.name.as_str()).collect();
    let mut surfaces = BTreeSet::new();
    for name in &u.presets {
        if let Some(x) = p.presets.get(name).filter(|x| x.controls.iter().any(|c| c.element.is_some())) {
            surfaces.insert(x.surface.clone());
        }
    }
    for s in surfaces {
        let ok = settings
            .controllers
            .iter()
            .any(|c| c.surface == s && connected.iter().any(|n| !c.port.is_empty() && n.contains(&c.port)));
        if ok {
            h.ok(format!("A controller is mapped to surface `{s}`"));
        } else {
            h.fail(
                format!("No connected controller is mapped to surface `{s}`"),
                "Map your controller to it in Settings › Controllers.",
            );
        }
    }

    // Clips.
    for clip in &u.clips {
        let path = p.root.join(clip);
        let r = if crate::is_midi(clip) {
            app.engine.midi_clip(&path).map(|_| ())
        } else {
            app.engine.audio_clip(&path).map(|_| ())
        };
        if let Err(e) = r {
            h.fail(format!("Clip: {e}"), "Put the file back in the project folder, or change the clip block.");
        }
    }
    if let Some(e) = app.engine.errors().get("song") {
        h.fail(format!("Current song: {e}"), "Open the song and fix the block.");
    }

    for (rel, e) in &app.broken {
        h.fail(format!("{rel} cannot be read: {e}"), "Fix the file (it is left untouched until then).");
    }
    h
}
