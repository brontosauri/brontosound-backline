//! The application without its UI. The UI, the MCP server and the CLI all drive an [`App`].
//!
//! Editing model: change `app.project` directly, then call [`App::commit`]. Commit records
//! undo, syncs the engine and schedules the autosave. Files edited outside the app are picked
//! up by [`App::tick`].

pub mod demo;
mod health;
#[cfg(not(target_arch = "wasm32"))]
pub mod mcp;

pub use health::{Check, Health};

use backline_engine::{Action, Engine, Event};
use backline_model::{Doc, Project, Settings, TempoMap, bar_len, brand};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use web_time::Instant;

/// What the UI shows. Part of the state an LLM reads and sets.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UiState {
    pub page: Page,
    /// Selected preset (Instruments page).
    pub preset: Option<String>,
    /// Selected slot id in the preset chain.
    pub device: Option<String>,
    /// Song the transport plays.
    pub song: Option<String>,
    /// Scene being edited; `None` is the song's main scene.
    pub scene: Option<String>,
    /// Selected block (index in the scene's blocks).
    pub block: Option<usize>,
    /// Active setlist.
    pub setlist: Option<String>,
    /// Selected surface (Surfaces page).
    pub surface: Option<String>,
    /// Live page: where a click on the song map lands and when the jump happens.
    pub snap: Snap,
    /// Live page: the song map ignores clicks.
    pub locked: bool,
}

/// The grid a jump snaps to. While playing, a jump waits for the next line of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Snap {
    /// Anywhere, at once.
    Off,
    Beat,
    #[default]
    Bar,
    Scene,
}

impl Snap {
    pub const ALL: [Snap; 4] = [Snap::Off, Snap::Beat, Snap::Bar, Snap::Scene];

    pub fn label(self) -> &'static str {
        match self {
            Snap::Off => "Off",
            Snap::Beat => "Beat",
            Snap::Bar => "Bar",
            Snap::Scene => "Scene",
        }
    }

    /// The line at or before `beat`: where a click lands. `scenes` as
    /// [`backline_model::Song::scene_blocks`].
    pub fn floor(self, beat: f64, tempo: &TempoMap, scenes: &[(String, f64, f64)]) -> f64 {
        let b = beat + 1e-9;
        let unit = 4.0 / f64::from(tempo.sig_at(b)[1]);
        let into = tempo.bar_beat(b).1 - 1.0;
        match self {
            Snap::Off => beat,
            Snap::Beat => b - into.fract() * unit,
            Snap::Bar => b - into * unit,
            Snap::Scene => {
                scenes.iter().rev().find(|s| s.1 <= b).map_or_else(|| Snap::Bar.floor(beat, tempo, &[]), |s| s.1)
            }
        }
    }

    /// The first line after `beat`: when a jump happens.
    pub fn next(self, beat: f64, tempo: &TempoMap, scenes: &[(String, f64, f64)]) -> f64 {
        match self {
            Snap::Off => beat,
            Snap::Beat => self.floor(beat, tempo, scenes) + 4.0 / f64::from(tempo.sig_at(beat)[1]),
            Snap::Bar => self.floor(beat, tempo, scenes) + bar_len(tempo.sig_at(beat)),
            Snap::Scene => {
                let edge = scenes
                    .iter()
                    .flat_map(|s| [s.1, s.1 + s.2])
                    .filter(|e| *e > beat + 1e-9)
                    .fold(f64::INFINITY, f64::min);
                if edge.is_finite() { edge } else { Snap::Bar.next(beat, tempo, scenes) }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Page {
    #[default]
    Home,
    Instruments,
    Songs,
    Setlists,
    Surfaces,
    Settings,
    Stage,
}

impl Page {
    pub const SIDEBAR: [Page; 6] =
        [Page::Home, Page::Instruments, Page::Songs, Page::Setlists, Page::Surfaces, Page::Settings];

    pub fn label(self) -> &'static str {
        match self {
            Page::Home => "Soundcheck",
            Page::Instruments => "Patches",
            Page::Songs => "Songs",
            Page::Setlists => "Setlists",
            Page::Surfaces => "Surfaces",
            Page::Settings => "Settings",
            Page::Stage => "Stage",
        }
    }
}

pub struct App {
    pub project: Project,
    pub settings: Settings,
    pub engine: Engine,
    pub ui: UiState,
    undo: Vec<Project>,
    redo: Vec<Project>,
    /// The project as of the last commit.
    last: Project,
    last_label: &'static str,
    last_commit: Instant,
    dirty: bool,
    /// Files that failed to load: path → error. Never overwritten.
    pub broken: BTreeMap<String, String>,
    /// Modification times of document files as we last wrote or read them.
    disk: BTreeMap<String, SystemTime>,
    last_poll: Instant,
    /// Clip files in the project folder.
    pub clips: Vec<String>,
    health: Option<Health>,
    /// Latest error to show the user.
    pub message: Option<String>,
    /// Where settings are saved; `None` (the default): nowhere, for tests and tools.
    pub settings_file: Option<PathBuf>,
}

const UNDO_LIMIT: usize = 200;

impl App {
    /// Opens a project folder.
    pub fn open(root: &Path, settings: Settings, engine: Engine) -> Result<App, String> {
        let mut app = App::in_memory(Project::default(), settings, engine);
        app.switch(root)?;
        Ok(app)
    }

    /// An app on a project that lives only in memory (the web demo).
    pub fn in_memory(project: Project, settings: Settings, engine: Engine) -> App {
        let mut app = App {
            last: project.clone(),
            project,
            settings,
            engine,
            ui: UiState::default(),
            undo: Vec::new(),
            redo: Vec::new(),
            last_label: "",
            last_commit: Instant::now(),
            dirty: false,
            broken: BTreeMap::new(),
            disk: BTreeMap::new(),
            last_poll: Instant::now(),
            clips: Vec::new(),
            health: None,
            message: None,
            settings_file: None,
        };
        app.ui.setlist = app.project.meta.default_setlist.clone();
        app.ui.song = app.setlist_songs().first().cloned();
        app.ui.preset = app.project.patch_order().first().cloned();
        app.sync();
        app
    }

    /// Saves the current project and opens another one in its place.
    pub fn switch(&mut self, root: &Path) -> Result<(), String> {
        let (project, errors) = Project::load(root)?;
        if self.dirty {
            self.save();
        }
        self.engine.stop();
        self.last = project.clone();
        self.project = project;
        self.broken = errors.into_iter().collect();
        self.undo.clear();
        self.redo.clear();
        self.dirty = false;
        self.disk = self.mtimes();
        self.clips = clip_files(root);
        self.ui = UiState { page: self.ui.page, ..Default::default() };
        self.ui.setlist =
            self.project.meta.default_setlist.clone().or_else(|| self.project.setlists.keys().next().cloned());
        self.ui.song = self.setlist_songs().first().cloned().or_else(|| self.project.songs.keys().next().cloned());
        self.ui.preset = self.project.patch_order().first().cloned();
        self.settings.last_project = Some(root.to_path_buf());
        self.save_settings();
        self.engine.reload_clips();
        self.sync();
        self.engine.seek(0.0);
        Ok(())
    }

    /// Creates `root` with an empty project and opens it.
    pub fn create(root: &Path, settings: Settings, engine: Engine) -> Result<App, String> {
        new_project(root)?;
        App::open(root, settings, engine)
    }

    /// Records an edit made to `self.project`. Edits with the same label within a second
    /// coalesce into one undo step (a fader drag).
    pub fn commit(&mut self, label: &'static str) {
        if self.project == self.last {
            return;
        }
        let coalesce = label == self.last_label && self.last_commit.elapsed() < Duration::from_secs(1);
        if !coalesce {
            self.undo.push(std::mem::replace(&mut self.last, self.project.clone()));
            if self.undo.len() > UNDO_LIMIT {
                self.undo.remove(0);
            }
            self.redo.clear();
        } else {
            self.last = self.project.clone();
        }
        self.last_label = label;
        self.last_commit = Instant::now();
        self.dirty = true;
        self.sync();
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self) {
        if let Some(p) = self.undo.pop() {
            self.redo.push(std::mem::replace(&mut self.project, p));
            self.after_history();
        }
    }

    pub fn redo(&mut self) {
        if let Some(p) = self.redo.pop() {
            self.undo.push(std::mem::replace(&mut self.project, p));
            self.after_history();
        }
    }

    fn after_history(&mut self) {
        self.last = self.project.clone();
        self.last_label = "";
        self.dirty = true;
        self.sync();
    }

    /// Pushes the document to the engine.
    pub fn sync(&mut self) {
        let mut roots: Vec<PathBuf> =
            Some(self.project.root.clone()).filter(|r| !r.as_os_str().is_empty()).into_iter().collect();
        roots.extend(self.settings.library_folders.iter().cloned());
        backline_devices::decent::set_roots(roots);
        let focus = self.ui.song.as_deref().map(|s| (s, self.ui.scene.as_deref()));
        self.engine.sync(&self.project, &self.settings, focus);
        let audition = match (self.ui.page, &self.ui.preset) {
            (Page::Instruments, Some(p)) => Some(backline_engine::preset_key(p)),
            _ => None,
        };
        self.engine.audition(audition.as_deref());
        self.health = None;
    }

    /// Writes the settings to [`App::settings_file`].
    pub fn save_settings(&self) {
        if let Some(path) = &self.settings_file {
            save_settings(path, &self.settings);
        }
    }

    /// Settings changed: save them and apply. `audio` reopens the audio device.
    pub fn settings_changed(&mut self, audio: bool) {
        self.save_settings();
        if audio {
            self.engine.restart(&self.settings);
        }
        self.sync();
    }

    /// Plays `song` from the top (`scene` alone when given).
    pub fn cue(&mut self, song: Option<&str>, scene: Option<&str>) {
        self.engine.cancel_jump();
        self.engine.stop();
        self.ui.song = song.map(String::from);
        self.ui.scene = scene.map(String::from);
        self.ui.block = None;
        self.sync();
        self.engine.seek(0.0);
    }

    /// Moves the playhead to `beat`. While playing, the move waits for the next `snap` line so
    /// the music stays in time; then it returns `true`.
    pub fn jump(&mut self, beat: f64, snap: Snap) -> bool {
        let scene = self.ui.scene.as_deref();
        let Some(song) = self.ui.song.as_ref().and_then(|s| self.project.songs.get(s)) else { return false };
        let len = song.len(scene);
        let to = if beat.is_finite() { beat.clamp(0.0, len) } else { 0.0 };
        let sh = self.engine.shared();
        if snap == Snap::Off || !sh.playing.load(std::sync::atomic::Ordering::Relaxed) {
            self.engine.seek(to);
            return false;
        }
        let tempo = song.tempo_map(scene).unwrap_or_default();
        let scenes = if scene.is_none() { song.scene_blocks() } else { Vec::new() };
        let at = snap.next(sh.beat(), &tempo, &scenes).min(len);
        self.engine.jump(to, at);
        true
    }

    /// Songs of the active setlist.
    pub fn setlist_songs(&self) -> Vec<String> {
        self.ui.setlist.as_ref().and_then(|s| self.project.setlists.get(s)).map(|s| s.songs.clone()).unwrap_or_default()
    }

    /// Next (`+1`) or previous (`-1`) song of the setlist.
    pub fn step_song(&mut self, by: i32) {
        let songs = self.setlist_songs();
        let at = self.ui.song.as_ref().and_then(|s| songs.iter().position(|x| x == s));
        let next = match at {
            Some(i) => i as i64 + i64::from(by),
            None => 0,
        };
        if let Some(s) = usize::try_from(next).ok().and_then(|i| songs.get(i)).cloned() {
            self.cue(Some(&s), None);
        }
    }

    pub fn set_page(&mut self, page: Page) {
        if self.ui.page != page {
            self.ui.page = page;
            self.sync();
        }
    }

    /// Health of the active setlist (cached until the next change).
    pub fn health(&mut self) -> &Health {
        if self.health.is_none() {
            self.health = Some(health::check(self));
        }
        self.health.get_or_insert_with(Health::default)
    }

    /// Housekeeping; call often (every UI frame). Returns engine events for the UI.
    pub fn tick(&mut self) -> Vec<Event> {
        let events = self.engine.poll();
        for e in &events {
            match e {
                Event::Action(Action::Next) => self.step_song(1),
                Event::Action(Action::Prev) => self.step_song(-1),
                _ => {}
            }
        }
        let edits = self.engine.editor_changes();
        if !edits.is_empty() {
            for (owner, slot, param, value) in edits {
                if let Some(s) = self.slot_mut(&owner, &slot)
                    && let backline_model::SlotKind::Device { params, .. } = &mut s.kind
                {
                    params.insert(param, value);
                }
            }
            self.commit("Plugin edit");
        }
        if self.dirty && self.last_commit.elapsed() > Duration::from_millis(500) {
            self.save();
        }
        if self.last_poll.elapsed() > Duration::from_secs(2) {
            self.last_poll = Instant::now();
            if self.engine.refresh_ports() {
                self.sync();
            }
            self.reload_external();
            self.clips = clip_files(&self.project.root);
            self.health = None;
        }
        events
    }

    /// A slot by instance-key owner (`preset/<name>`, `audio/<name>`, `midi/<name>`).
    pub fn slot_mut(&mut self, owner: &str, slot: &str) -> Option<&mut backline_model::Slot> {
        let (kind, name) = owner.split_once('/')?;
        let chain = match kind {
            "preset" => &mut self.project.presets.get_mut(name)?.chain,
            "audio" => &mut self.project.audio_players.get_mut(name)?.chain,
            "midi" => &mut self.project.midi_players.get_mut(name)?.chain,
            _ => return None,
        };
        backline_model::find_mut(chain, slot)
    }

    /// Writes changed documents now. In-memory projects (empty root, e.g. on the web) are not
    /// saved.
    pub fn save(&mut self) {
        if self.project.root.as_os_str().is_empty() {
            self.dirty = false;
            return;
        }
        for (owner, slot, state) in self.engine.plugin_states() {
            if let Some(s) = self.slot_mut(&owner, &slot)
                && let backline_model::SlotKind::Device { state: st, .. } = &mut s.kind
            {
                *st = Some(state);
            }
        }
        self.last = self.project.clone();
        let keep: BTreeSet<String> = self.broken.keys().cloned().collect();
        match self.project.save(&keep) {
            Ok(_) => {
                self.dirty = false;
                self.disk = self.mtimes();
            }
            Err(e) => self.message = Some(format!("Cannot save: {e}")),
        }
    }

    /// Adds `preset` to the show as `name` (or a free name like it), its tile at `at` of the
    /// strip, and opens it. Returns its name.
    pub fn add_patch(&mut self, name: &str, preset: backline_model::Preset, at: usize) -> String {
        let name = backline_model::unique_name(name, |n| self.project.presets.contains_key(n));
        self.project.presets.insert(name.clone(), preset);
        self.project.move_patch(&name, at);
        self.ui.preset = Some(name.clone());
        self.ui.device = None;
        self.commit("Add patch");
        name
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    fn mtimes(&self) -> BTreeMap<String, SystemTime> {
        let mut out = BTreeMap::new();
        let root = &self.project.root;
        let mut visit = |rel: String| {
            if let Ok(t) = std::fs::metadata(root.join(&rel)).and_then(|m| m.modified()) {
                out.insert(rel, t);
            }
        };
        for dir in ["", "presets", "audio-players", "midi-players", "setlists", "surfaces"] {
            for e in std::fs::read_dir(root.join(dir)).into_iter().flatten().flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                visit(if dir.is_empty() { name } else { format!("{dir}/{name}") });
            }
        }
        for song in std::fs::read_dir(root.join("songs")).into_iter().flatten().flatten() {
            let s = song.file_name().to_string_lossy().into_owned();
            for e in std::fs::read_dir(song.path()).into_iter().flatten().flatten() {
                visit(format!("songs/{s}/{}", e.file_name().to_string_lossy()));
            }
        }
        out.retain(|rel, _| Doc::parse(rel).is_some());
        out
    }

    /// Applies documents changed on disk by someone else (an editor, an agent).
    fn reload_external(&mut self) {
        if self.dirty {
            return;
        }
        let now = self.mtimes();
        if now == self.disk {
            return;
        }
        let mut changed = false;
        for (rel, t) in &now {
            if self.disk.get(rel) == Some(t) {
                continue;
            }
            let Some(doc) = Doc::parse(rel) else { continue };
            if let Doc::Scene(s, _) = &doc {
                self.project.songs.entry(s.clone()).or_default();
            }
            let text = std::fs::read_to_string(self.project.root.join(rel)).map_err(|e| e.to_string());
            match text.and_then(|t| self.project.write(&doc, &t)) {
                Ok(()) => _ = self.broken.remove(rel),
                Err(e) => _ = self.broken.insert(rel.clone(), e),
            }
            changed = true;
        }
        for rel in self.disk.keys().filter(|r| !now.contains_key(*r)) {
            if let Some(doc) = Doc::parse(rel) {
                changed |= self.project.remove(&doc);
            }
            self.broken.remove(rel);
        }
        self.disk = now;
        if changed {
            self.engine.reload_clips();
            self.commit("External edit");
            self.dirty = false;
        }
    }

    /// Replaces a document from JSON (agents, the file browser).
    pub fn write_doc(&mut self, rel: &str, json: &str) -> Result<(), String> {
        let doc = Doc::parse(rel).ok_or_else(|| format!("`{rel}` is not a project document path"))?;
        self.project.write(&doc, json)?;
        self.broken.remove(rel);
        self.commit("Edit file");
        Ok(())
    }

    /// Renames a preset and every reference to it.
    pub fn rename_preset(&mut self, old: &str, new: &str) -> Result<(), String> {
        let p = &mut self.project;
        if !backline_model::valid_name(new) || p.presets.contains_key(new) {
            return Err(format!("`{new}` is not a free preset name"));
        }
        let preset = p.presets.remove(old).ok_or_else(|| format!("no preset `{old}`"))?;
        p.presets.insert(new.into(), preset);
        for n in &mut p.meta.patches {
            if n == old {
                *n = new.into();
            }
        }
        let fix = |chain: &mut Vec<backline_model::Slot>| {
            backline_model::walk_mut(chain, &mut |s| {
                if let backline_model::SlotKind::Preset { preset } = &mut s.kind
                    && preset == old
                {
                    *preset = new.into();
                }
            });
        };
        p.presets.values_mut().for_each(|x| fix(&mut x.chain));
        for m in p.midi_players.values_mut() {
            fix(&mut m.chain);
            if m.instrument.as_deref() == Some(old) {
                m.instrument = Some(new.into());
            }
        }
        for song in p.songs.values_mut() {
            for t in std::iter::once(&mut song.main).chain(song.scenes.values_mut()) {
                for b in &mut t.blocks {
                    if let backline_model::BlockKind::Preset(x) = &mut b.kind
                        && x.name == old
                    {
                        x.name = new.into();
                    }
                }
            }
        }
        if self.ui.preset.as_deref() == Some(old) {
            self.ui.preset = Some(new.into());
        }
        self.commit("Rename preset");
        Ok(())
    }

    /// Copies a patch of the show; the copy's tile follows the original's and it opens.
    pub fn duplicate_preset(&mut self, name: &str) -> Option<String> {
        let copy = self.project.presets.get(name).cloned()?;
        let new = backline_model::unique_name(name, |n| self.project.presets.contains_key(n));
        let at = self.project.patch_order().iter().position(|n| n == name).map_or(usize::MAX, |i| i + 1);
        self.project.presets.insert(new.clone(), copy);
        self.project.move_patch(&new, at);
        self.ui.preset = Some(new.clone());
        self.ui.device = None;
        self.commit("Duplicate patch");
        Some(new)
    }

    /// Renames a song and its setlist entries.
    pub fn rename_song(&mut self, old: &str, new: &str) -> Result<(), String> {
        let p = &mut self.project;
        if !backline_model::valid_name(new) || p.songs.contains_key(new) {
            return Err(format!("`{new}` is not a free song name"));
        }
        let song = p.songs.remove(old).ok_or_else(|| format!("no song `{old}`"))?;
        p.songs.insert(new.into(), song);
        for s in p.setlists.values_mut().flat_map(|l| l.songs.iter_mut()) {
            if s == old {
                *s = new.into();
            }
        }
        if self.ui.song.as_deref() == Some(old) {
            self.ui.song = Some(new.into());
        }
        self.commit("Rename song");
        Ok(())
    }

    pub fn delete_doc(&mut self, rel: &str) -> Result<(), String> {
        let doc = Doc::parse(rel).ok_or_else(|| format!("`{rel}` is not a project document path"))?;
        if !self.project.remove(&doc) {
            return Err(format!("no `{rel}`"));
        }
        self.commit("Delete file");
        Ok(())
    }
}

/// Writes an empty project (default players) into `root`.
pub fn new_project(root: &Path) -> Result<(), String> {
    Project::new(root.to_path_buf()).save(&BTreeSet::new()).map(|_| ())
}

/// Audio and MIDI files under the project folder, project-relative.
pub fn clip_files(root: &Path) -> Vec<String> {
    fn walk(root: &Path, dir: &Path, depth: usize, out: &mut Vec<String>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            if p.is_dir() && depth < 5 {
                walk(root, &p, depth + 1, out);
            } else if is_clip(&name)
                && let Ok(rel) = p.strip_prefix(root)
            {
                out.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, 0, &mut out);
    out.sort();
    out
}

pub fn is_clip(name: &str) -> bool {
    is_midi(name)
        || ["wav", "aif", "aiff", "flac", "mp3", "ogg"].iter().any(|e| name.to_lowercase().ends_with(&format!(".{e}")))
}

pub fn is_midi(name: &str) -> bool {
    let n = name.to_lowercase();
    n.ends_with(".mid") || n.ends_with(".midi")
}

/// Where settings live: `<config dir>/<brand id>/settings.json`, or `$BACKLINE_SETTINGS`
/// (empty: no settings file, for tests and scripts).
pub fn settings_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("BACKLINE_SETTINGS") {
        return (!p.is_empty()).then(|| PathBuf::from(p));
    }
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support"))
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
    };
    Some(base?.join(brand::ID).join("settings.json"))
}

pub fn load_settings() -> Settings {
    settings_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str(&t).map_err(|e| log::warn!("settings: {e}")).ok())
        .unwrap_or_default()
}

fn save_settings(path: &Path, s: &Settings) {
    let Ok(text) = serde_json::to_string_pretty(s) else { return };
    let r = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(path, text + "\n"));
    if let Err(e) = r {
        log::warn!("cannot save settings: {e}");
    }
}

#[cfg(test)]
mod tests;
