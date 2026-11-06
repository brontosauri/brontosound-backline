//! The pre-show checklist: everything the active setlist needs, checked against this machine.
//! Written for musicians: what is wrong, which songs it affects, where to fix it.

use crate::{App, Page};
use backline_engine::{chain_flow, preset_flow, preset_key};
use backline_model::{ALL_INPUTS, BlockKind, Project, Slot, SlotKind, flatten, walk};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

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
    /// A problem that doesn't touch the show (a patch no song plays).
    pub warn: bool,
    pub what: String,
    /// What to do about it (empty when ok).
    pub fix: String,
    /// The page where it gets fixed.
    pub page: Option<Page>,
    /// The song to open for it.
    pub song: Option<String>,
}

impl Health {
    pub fn ready(&self) -> bool {
        self.problems().next().is_none()
    }

    /// What stands between the setlist and the show.
    pub fn problems(&self) -> impl Iterator<Item = &Check> {
        self.checks.iter().filter(|c| !c.ok && !c.warn)
    }

    pub fn warnings(&self) -> impl Iterator<Item = &Check> {
        self.checks.iter().filter(|c| c.warn)
    }

    fn ok(&mut self, what: String) {
        self.checks.push(Check { ok: true, warn: false, what, fix: String::new(), page: None, song: None });
    }

    fn fail(&mut self, what: String, fix: String, page: Option<Page>) {
        self.checks.push(Check { ok: false, warn: false, what, fix, page, song: None });
    }

    fn warn(&mut self, what: String, fix: String, page: Option<Page>) {
        self.checks.push(Check { ok: false, warn: true, what, fix, page, song: None });
    }
}

/// Whether device `id` is on this machine (`externals`: the plug-ins found).
fn loads(id: &str, externals: &[backline_devices::Entry]) -> bool {
    backline_devices::kind(id).is_some() && (!backline_devices::is_external(id) || externals.iter().any(|e| e.id == id))
}

/// A device's name for musicians.
fn device_name(id: &str) -> String {
    match id.strip_prefix(backline_devices::decent::ID_PREFIX) {
        Some(path) => std::path::Path::new(path).file_stem().map_or(path.into(), |s| s.to_string_lossy().into_owned()),
        None => backline_devices::entry_of(id).map_or_else(|| id.to_string(), |e| e.name),
    }
}

/// What the setlist uses.
#[derive(Default)]
struct Uses {
    songs: Vec<String>,
    presets: BTreeSet<String>,
    /// (is MIDI, patch, output) of the clips.
    clips_out: BTreeSet<(bool, Option<String>, String)>,
    /// Input bus → songs playing from it.
    inputs: BTreeMap<String, BTreeSet<String>>,
    /// (output bus, preset) of preset blocks.
    outputs: BTreeSet<(String, String)>,
    /// Clip → songs using it.
    clips: BTreeMap<String, BTreeSet<String>>,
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
                        u.inputs.entry(x.input.clone()).or_default().insert(name.clone());
                        u.outputs.insert((x.output.clone(), x.name.clone()));
                    }
                    BlockKind::Audio(x) => {
                        u.clips_out.insert((false, x.patch.clone(), x.output.clone()));
                        u.presets.extend(x.patch.clone());
                        u.clips.entry(x.file.clone()).or_default().insert(name.clone());
                    }
                    BlockKind::Midi(x) => {
                        u.clips_out.insert((true, x.patch.clone(), x.output.clone()));
                        u.presets.extend(x.patch.clone());
                        u.clips.entry(x.file.clone()).or_default().insert(name.clone());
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

/// "Opening plays", "Opening and Ballad play", with `verb` in its plural form.
fn songs_that(songs: &BTreeSet<String>, singular: &str, plural: &str) -> String {
    let names: Vec<&str> = songs.iter().map(String::as_str).collect();
    match names.as_slice() {
        [] => String::new(),
        [a] => format!("{a} {singular}"),
        [a, b] => format!("{a} and {b} {plural}"),
        [a, rest @ ..] => format!("{a} and {} more songs {plural}", rest.len()),
    }
}

/// The thing an engine key names, for people.
fn who(key: &str) -> (String, Page) {
    match key.split_once('/') {
        Some(("preset", n)) => (format!("The patch {n}"), Page::Instruments),
        Some(("clip", n)) => (format!("Clips to {}", n.rsplit('/').next().unwrap_or(n)), Page::Songs),
        _ => (key.to_string(), Page::Songs),
    }
}

/// Bar `tempo` numbers `beat` with, for people.
fn bar(tempo: &backline_model::TempoMap, beat: f64) -> i64 {
    tempo.bar_beat(beat).0
}

/// Tempo changes that share time: they play, but not as they look.
fn overlaps(h: &mut Health, name: &str, song: &backline_model::Song) {
    let tempo = song.tempo_map(None).unwrap_or_default();
    for o in song.overlaps() {
        let (a, b) = (&o.early, &o.late);
        let what = format!("{name}: two tempo changes overlap at bar {}", bar(&tempo, b.start));
        let (from, to) = (bar(&tempo, a.start), bar(&tempo, a.end));
        let held = if a.tempo.is_curve() {
            format!("{} runs from bar {from} to {to}", a.tempo.name())
        } else {
            format!("{} sits at {from}", a.tempo.name())
        };
        let (name_b, at) = (b.tempo.name(), bar(&tempo, b.start));
        let fix = format!("{held}; {name_b} sits at {at}. From bar {at}, {name_b} plays.");
        h.fail(what, fix, Some(Page::Songs));
        if let Some(c) = h.checks.last_mut() {
            c.song = Some(name.to_string());
        }
    }
}

fn sentence(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
}

pub(crate) fn check(app: &mut App) -> Health {
    let mut h = Health::default();
    let u = uses(app);
    let p: &Project = &app.project;
    let settings = &app.settings;
    let engine = &app.engine;
    let settings_page = Some(Page::Settings);

    // Audio interface.
    let st = engine.status();
    match &st.error {
        None => h.ok("Audio interface responding".into()),
        Some(e) => h.fail(
            "The audio interface isn't running".into(),
            format!("{}. Connect it, then pick it in Settings.", sentence(e)),
            settings_page,
        ),
    }
    let load = engine.shared().load();
    if load > 0.8 {
        h.fail(
            format!("The computer is struggling: audio load is at {:.0}%", load * 100.0),
            "Raise the buffer size in Settings.".into(),
            settings_page,
        );
    } else {
        h.ok("Plenty of CPU headroom".into());
    }

    // Setlist songs exist and expand.
    for s in &u.songs {
        match p.songs.get(s) {
            None => h.fail(
                format!("{s} is in the setlist but doesn't exist"),
                "Take it out of the setlist, or make the song.".into(),
                Some(Page::Setlists),
            ),
            Some(song) => {
                if let Err(e) = flatten(song, None) {
                    h.fail(
                        format!("{s} can't play: {e}"),
                        "Open the song and fix its scenes.".into(),
                        Some(Page::Songs),
                    );
                }
                overlaps(&mut h, s, song);
            }
        }
    }

    // MIDI inputs.
    let ports = engine.midi_inputs();
    for (bus, songs) in &u.inputs {
        let all = bus == ALL_INPUTS;
        let connected = if all {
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
        let playing = songs_that(songs, "plays from it", "play from it");
        if connected {
            h.ok(if all { "A keyboard is connected".into() } else { format!("{bus} is connected") });
        } else if !all && settings.input(bus).is_none() && settings.audio_input(bus).is_none() {
            h.fail(
                format!("{bus} isn't set up on this computer"),
                format!("{playing}. Add it in Settings, under keyboards and controllers."),
                settings_page,
            );
        } else {
            h.fail(
                if all { "No keyboard is connected".into() } else { format!("{bus} isn't connected") },
                format!("{playing}. Plug it in, or check its port in Settings."),
                settings_page,
            );
        }
    }

    // Outputs.
    let mut outs = BTreeSet::new();
    let midi_ok = |bus: &str| {
        settings.midi_output(bus).is_some_and(|m| {
            engine.midi_outputs().iter().any(|o| o.connected && !m.port.is_empty() && o.name.contains(m.port.as_str()))
        })
    };
    for (bus, name) in &u.outputs {
        if !preset_flow(p, name).is_some_and(|f| f.1) {
            outs.insert(bus.clone());
        } else if !midi_ok(bus) {
            h.fail(
                format!("The patch {name} sends notes to {bus}, which isn't connected"),
                "Plug in the device, or set up the MIDI output in Settings.".into(),
                settings_page,
            );
        }
    }
    for (midi, patch, output) in &u.clips_out {
        let to_midi = patch.as_ref().map_or(*midi, |n| preset_flow(p, n).is_some_and(|f| f.1));
        if !to_midi {
            outs.insert(output.clone());
        } else if !midi_ok(output) {
            h.fail(
                format!("A clip sends notes to {output}, which isn't connected"),
                "Plug in the device, or set up the MIDI output in Settings.".into(),
                settings_page,
            );
        }
        if let Some(n) = patch
            && let Some((takes_midi, _)) = preset_flow(p, n)
            && takes_midi != *midi
        {
            let (kind, wants) = if *midi { ("MIDI", "audio") } else { ("audio", "notes") };
            h.fail(
                format!("A {kind} clip plays through {n}, which takes {wants}"),
                "Pick another patch for the clip.".into(),
                Some(Page::Songs),
            );
        }
    }
    let mut good = Vec::new();
    for bus in outs {
        let ok = settings
            .output(&bus)
            .is_some_and(|b| st.error.is_some() || b.channels.iter().all(|c| usize::from(*c) < st.outputs.max(2)));
        h.outputs.push((bus.clone(), ok));
        if ok {
            good.push(bus);
        } else {
            h.fail(
                format!("The output {bus} isn't on this audio interface"),
                "Pick its channels in Settings.".into(),
                settings_page,
            );
        }
    }
    match good.as_slice() {
        [] => {}
        [one] => h.ok(format!("{one} output exists")),
        [rest @ .., last] => h.ok(format!("{} and {last} outputs exist", rest.join(", "))),
    }

    // Presets: references, flow, plugins.
    let mut used_plugins = BTreeSet::new();
    let mut chains: Vec<(String, &[Slot])> = Vec::new();
    for name in &u.presets {
        match p.presets.get(name) {
            Some(x) => chains.push((preset_key(name), &x.chain)),
            None => h.fail(
                format!("The patch {name} doesn't exist"),
                "Make it, or change the patch change in the song.".into(),
                Some(Page::Songs),
            ),
        }
    }
    let externals = backline_devices::external();
    let mut failed = 0;
    for (key, chain) in &chains {
        let (name, page) = who(key);
        if let Err(e) = chain_flow(p, chain) {
            failed += 1;
            h.fail(
                format!("{name} can't play: {e}"),
                "Put MIDI effects first, then the instrument, then audio effects.".into(),
                Some(page),
            );
        }
        if let Some(e) = engine.errors().get(key) {
            failed += 1;
            h.fail(format!("{name} doesn't load: {e}"), "Open it and fix or replace the device.".into(), Some(page));
        }
        plugins_in(chain, &mut used_plugins);
    }
    if failed == 0 && !u.presets.is_empty() {
        let n = u.presets.len();
        h.ok(if n == 1 { "The patch loads".into() } else { format!("All {n} patches load") });
    }
    let mut working = 0;
    for id in &used_plugins {
        let found = loads(id, &externals);
        if id.starts_with(backline_devices::decent::ID_PREFIX) {
            let name = device_name(id);
            if !found {
                h.fail(
                    format!("The instrument {name} isn't in your library folders"),
                    "Add the folder that holds it in Settings.".into(),
                    settings_page,
                );
                continue;
            }
            working += 1;
            let s = backline_devices::decent::samples(id);
            if s.loading > 0 {
                h.fail(
                    format!("{name} is still loading its samples ({} of {} to go)", s.loading, s.total),
                    "Wait a moment.".into(),
                    None,
                );
            }
            if let Some(first) = s.failed.first() {
                h.fail(
                    format!("{name} can't play {} of its samples ({first})", s.failed.len()),
                    "Put the files back next to the preset.".into(),
                    None,
                );
            }
            continue;
        }
        if found {
            working += 1;
        } else {
            h.fail(
                format!("The plug-in {id} isn't installed"),
                "Install it, or add its folder in Settings and scan again.".into(),
                settings_page,
            );
        }
    }
    h.plugins = (working, used_plugins.len());
    if working == used_plugins.len() && working > 0 {
        h.ok(format!("All {working} plug-ins load"));
    }
    // Patches no song plays: what keeps them from loading is a warning.
    for (name, x) in &p.presets {
        if u.presets.contains(name) {
            continue;
        }
        let mut ids = BTreeSet::new();
        plugins_in(&x.chain, &mut ids);
        let problem = match ids.iter().find(|id| !loads(id, &externals)) {
            Some(id) => Some(format!("{} isn't on this computer", device_name(id))),
            None => engine.errors().get(&preset_key(name)).cloned(),
        };
        if let Some(what) = problem {
            h.warn(
                format!("The patch {name} can't play: {what}"),
                "No song in the setlist uses it.".into(),
                Some(Page::Instruments),
            );
        }
    }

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
            h.ok(format!("A controller is mapped to {s}"));
        } else {
            h.fail(
                format!("No connected controller is mapped to {s}"),
                "Patches put their knobs on it. Map your controller to it in Settings.".into(),
                settings_page,
            );
        }
    }

    // Clips.
    for (clip, songs) in &u.clips {
        let path = p.root.join(clip);
        let r = if crate::is_midi(clip) {
            app.engine.midi_clip(&path).map(|_| ())
        } else {
            app.engine.audio_clip(&path).map(|_| ())
        };
        if let Err(e) = r {
            let file =
                std::path::Path::new(clip).file_name().map_or(clip.clone(), |f| f.to_string_lossy().into_owned());
            let what = if path.exists() {
                format!("The clip {file} can't be read: {e}")
            } else {
                format!("The clip {file} is missing")
            };
            let using = songs_that(songs, "uses it", "use it");
            h.fail(
                what,
                format!("{using}. Put it back in the project folder, or pick another clip."),
                Some(Page::Songs),
            );
        }
    }
    if let Some(e) = app.engine.errors().get("song") {
        h.fail(
            format!("The current song can't play: {e}"),
            "Open the song and fix the block.".into(),
            Some(Page::Songs),
        );
    }

    for (rel, e) in &app.broken {
        h.fail(format!("{rel} can't be read: {e}"), "Fix the file. It stays untouched until then.".into(), None);
    }
    h
}
