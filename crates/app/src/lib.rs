//! The application without its UI. The UI, the MCP server and the CLI all drive an [`App`].
//!
//! Editing model: change `app.project` directly, then call [`App::commit`]. Commit records
//! undo, syncs the engine and schedules the autosave. Files edited outside the app are picked
//! up by [`App::tick`].

pub mod demo;
mod health;
mod import;
#[cfg(not(target_arch = "wasm32"))]
pub mod mcp;
pub mod share;

pub use health::{Check, Health};
pub use import::Imported;

use backline_engine::{Action, Engine, Event};
use backline_model::{
    Block, BlockKind, Doc, Note, Project, Settings, Song, TempoBlock, TempoMap, Timeline, bar_len, brand, clip_song,
    song_dir, unique_name,
};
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
    /// Song open in the Songs section; `None` until one is picked.
    pub open: Option<String>,
    /// Scene being edited; `None` is the song's main scene.
    pub scene: Option<String>,
    /// Selected blocks (indices in the scene's blocks).
    pub blocks: Vec<usize>,
    /// The time selection, in beats.
    pub range: Option<(f64, f64)>,
    /// The transport loops `range`, or the whole timeline without one.
    pub looping: bool,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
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
    /// Clip files deleted this session, so undo can bring them back: path, content.
    deleted: Vec<(String, Vec<u8>)>,
    /// Clip files moved this session, so undo and redo can move them back: from, to.
    moved: Vec<(String, String)>,
    /// How sharing the Live page is going.
    pub share: share::Status,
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
            deleted: Vec::new(),
            moved: Vec::new(),
            share: share::Status::default(),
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
        self.deleted.clear();
        self.moved.clear();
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
        self.restore_clips();
        self.sync();
    }

    /// Deleted clips that blocks use again are put back; moved ones go where blocks look for them.
    fn restore_clips(&mut self) {
        let used: BTreeSet<String> = self.project.songs.values().flat_map(song_clips).collect();
        let root = self.project.root.clone();
        let there = |rel: &str| root.join(rel).exists();
        for (from, to) in self.moved.clone().iter().rev() {
            let (a, b) = if used.contains(from) && !there(from) { (to, from) } else { (from, to) };
            if used.contains(b) && !there(b) && there(a) {
                let target = root.join(b);
                let done = target
                    .parent()
                    .map_or(Ok(()), std::fs::create_dir_all)
                    .and_then(|()| std::fs::rename(root.join(a), &target));
                if let Err(e) = done {
                    self.message = Some(format!("Cannot move {a} back: {e}"));
                }
            }
        }
        self.engine.reload_clips();
        let (back, gone): (Vec<_>, Vec<_>) =
            std::mem::take(&mut self.deleted).into_iter().partition(|(rel, _)| used.contains(rel));
        self.deleted = gone;
        for (rel, bytes) in back {
            let path = self.project.root.join(&rel);
            let written =
                path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(path, bytes));
            if let Err(e) = written {
                self.message = Some(format!("Cannot restore {rel}: {e}"));
            }
        }
        self.clips = clip_files(&self.project.root);
    }

    /// Pushes the document to the engine.
    pub fn sync(&mut self) {
        let mut roots: Vec<PathBuf> =
            Some(self.project.root.clone()).filter(|r| !r.as_os_str().is_empty()).into_iter().collect();
        roots.extend(self.settings.library_folders.iter().cloned());
        backline_devices::sampler::set_roots(roots);
        let focus = self.ui.song.as_deref().map(|s| (s, self.ui.scene.as_deref()));
        self.engine.sync(&self.project, &self.settings, focus);
        let audition = match (self.ui.page, &self.ui.preset) {
            (Page::Instruments, Some(p)) => Some(backline_engine::preset_key(p)),
            _ => None,
        };
        self.engine.audition(audition.as_deref());
        self.apply_loop();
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
        self.ui.blocks.clear();
        self.ui.range = None;
        self.sync();
        self.engine.seek(0.0);
    }

    /// Opens `song` in the Songs section.
    pub fn open_song(&mut self, song: &str) {
        self.ui.open = Some(song.to_string());
        self.cue(Some(song), None);
    }

    /// Empties the Songs section.
    pub fn close_song(&mut self) {
        self.ui.open = None;
        self.ui.blocks.clear();
        self.ui.range = None;
        self.ui.looping = false;
        self.engine.stop();
        self.apply_loop();
    }

    /// Tells the engine what loops: the time selection, else the whole timeline.
    pub fn apply_loop(&self) {
        let len =
            self.ui.song.as_ref().and_then(|s| self.project.songs.get(s)).map(|s| s.len(self.ui.scene.as_deref()));
        let stretch = self.ui.range.or(len.map(|l| (0.0, l)));
        // Stage mode plays the show as it is.
        self.engine.set_loop(stretch.filter(|_| self.ui.looping && self.ui.page != Page::Stage));
    }

    /// A new song (a tempo at the start and nothing else). Returns its name.
    pub fn new_song(&mut self) -> String {
        let name = unique_name("New song", |n| self.project.songs.contains_key(n));
        let tempo = Block::new(0, 0.0, 0.0, BlockKind::Tempo(TempoBlock::default()));
        let main = Timeline { blocks: vec![tempo], ..Default::default() };
        self.project.songs.insert(name.clone(), Song { main, ..Default::default() });
        self.commit("New song");
        self.open_song(&name);
        name
    }

    /// A copy of a song, next to it, with copies of the clips of its folder. Returns its name.
    pub fn duplicate_song(&mut self, name: &str) -> Option<String> {
        let mut copy = self.project.songs.get(name)?.clone();
        let new = unique_name(name, |n| self.project.songs.contains_key(n));
        for t in std::iter::once(&mut copy.main).chain(copy.scenes.values_mut()) {
            if let Err(e) = self.adopt_clips(&new, &mut t.blocks) {
                self.message = Some(e);
                return None;
            }
        }
        self.project.songs.insert(new.clone(), copy);
        self.clips = clip_files(&self.project.root);
        self.commit("Duplicate song");
        Some(new)
    }

    /// Deletes a song and takes it out of the setlists; open, it empties the page.
    pub fn delete_song(&mut self, name: &str) {
        self.project.songs.remove(name);
        for l in self.project.setlists.values_mut() {
            l.songs.retain(|s| s != name);
        }
        if self.ui.open.as_deref() == Some(name) {
            self.close_song();
        }
        if self.ui.song.as_deref() == Some(name) {
            self.ui.song = self.setlist_songs().first().cloned();
            self.ui.scene = None;
        }
        self.commit("Delete song");
    }

    /// Setlists holding `song`.
    pub fn setlists_with(&self, song: &str) -> Vec<String> {
        let holds = |l: &backline_model::Setlist| l.songs.iter().any(|s| s == song);
        self.project.setlists.iter().filter(|(_, l)| holds(l)).map(|(n, _)| n.clone()).collect()
    }

    pub fn add_to_setlist(&mut self, setlist: &str, song: &str) {
        if let Some(l) = self.project.setlists.get_mut(setlist)
            && !l.songs.iter().any(|s| s == song)
        {
            l.songs.push(song.to_string());
            self.commit("Add to setlist");
        }
    }

    /// Loads a MIDI clip's notes into the document, into every undo step too: from here on undo
    /// reaches them, whatever was saved to the file since.
    pub fn open_notes(&mut self, rel: &str) -> Vec<Note> {
        if let Some(n) = self.project.notes.get(rel) {
            return n.clone();
        }
        // A file that can't be read stays out: nothing may overwrite it.
        let Ok(notes) = backline_engine::notes::read_notes(&self.project.root.join(rel)) else { return Vec::new() };
        let all = std::iter::once(&mut self.project).chain(std::iter::once(&mut self.last));
        for p in all.chain(self.undo.iter_mut()).chain(self.redo.iter_mut()) {
            p.notes.entry(rel.to_string()).or_insert_with(|| notes.clone());
        }
        notes
    }

    /// A MIDI clip's own length in beats.
    pub fn midi_beats(&mut self, rel: &str) -> f64 {
        if let Some(notes) = self.project.notes.get(rel) {
            return notes.iter().map(|n| n.start + n.len).fold(0.0, f64::max);
        }
        self.engine.midi_clip(&self.project.root.join(rel)).map_or(0.0, |c| c.beats)
    }

    /// A new empty MIDI clip in the folder of `song`. Returns its path.
    pub fn new_midi_clip(&mut self, song: &str) -> String {
        let dir = song_dir(song);
        let path = |n: &str| format!("{dir}/{n}.mid");
        let root = self.project.root.clone();
        let name =
            unique_name("MIDI clip", |n| root.join(path(n)).exists() || self.project.notes.contains_key(&path(n)));
        let rel = path(&name);
        self.project.notes.insert(rel.clone(), Vec::new());
        self.write_notes();
        self.clips = clip_files(&self.project.root);
        rel
    }

    /// A copy of a clip in folder `into` (project-relative), else next to it. Returns its path.
    pub fn copy_clip(&mut self, rel: &str, into: Option<&str>) -> Result<String, String> {
        let path = Path::new(rel);
        let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let ext = path.extension().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let dir = match into {
            Some(d) => d.to_string(),
            None => path.parent().map(|d| d.to_string_lossy().replace('\\', "/")).unwrap_or_default(),
        };
        let full = |name: &str| if dir.is_empty() { format!("{name}.{ext}") } else { format!("{dir}/{name}.{ext}") };
        let root = self.project.root.clone();
        let taken = |n: &str| root.join(full(n)).exists() || self.project.notes.contains_key(&full(n));
        let new = full(&unique_name(&stem, taken));
        if !root.as_os_str().is_empty() {
            let target = root.join(&new);
            target.parent().map_or(Ok(()), std::fs::create_dir_all).map_err(|e| format!("{dir}: {e}"))?;
            std::fs::copy(root.join(rel), target).map_err(|e| format!("{rel}: {e}"))?;
        }
        if let Some(notes) = self.project.notes.get(rel).cloned() {
            self.project.notes.insert(new.clone(), notes);
        }
        self.clips = clip_files(&root);
        Ok(new)
    }

    /// Every block using clip `old` uses `new`.
    fn repoint_clip(&mut self, old: &str, new: &str) {
        for s in self.project.songs.values_mut() {
            for b in std::iter::once(&mut s.main).chain(s.scenes.values_mut()).flat_map(|t| &mut t.blocks) {
                match &mut b.kind {
                    BlockKind::Audio(a) if a.file == old => a.file = new.to_string(),
                    BlockKind::Midi(m) if m.file == old => m.file = new.to_string(),
                    _ => {}
                }
            }
        }
    }

    /// Renames a clip file (`name` with its extension) and every use of it. Returns its path.
    pub fn rename_clip(&mut self, rel: &str, name: &str) -> Result<String, String> {
        let at = Path::new(rel).parent().unwrap_or(Path::new(""));
        let new = at.join(name).to_string_lossy().replace('\\', "/");
        if !backline_model::valid_name(name) || self.project.root.join(&new).exists() {
            return Err(format!("`{name}` is not a free name"));
        }
        self.move_clip(rel, &new)?;
        self.engine.reload_clips();
        self.clips = clip_files(&self.project.root);
        self.commit("Rename clip");
        Ok(new)
    }

    /// Moves a clip of a song's folder into `clips/`, for every song. Returns its path.
    pub fn share_clip(&mut self, rel: &str) -> Result<String, String> {
        let path = Path::new(rel);
        let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let ext = path.extension().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let full = |n: &str| format!("clips/{n}.{ext}");
        let root = self.project.root.clone();
        let new =
            full(&unique_name(&stem, |n| root.join(full(n)).exists() || self.project.notes.contains_key(&full(n))));
        self.move_clip(rel, &new)?;
        self.engine.reload_clips();
        self.clips = clip_files(&self.project.root);
        self.commit("Move clip");
        Ok(new)
    }

    /// Moves clip file `from` to `to` (project-relative), and every use and the notes with it.
    fn move_clip(&mut self, from: &str, to: &str) -> Result<(), String> {
        let root = &self.project.root;
        if !root.as_os_str().is_empty() {
            let target = root.join(to);
            if target.exists() {
                return Err(format!("{to} is already there"));
            }
            target.parent().map_or(Ok(()), std::fs::create_dir_all).map_err(|e| format!("{to}: {e}"))?;
            std::fs::rename(root.join(from), target).map_err(|e| format!("{from}: {e}"))?;
        }
        if let Some(notes) = self.project.notes.remove(from) {
            self.project.notes.insert(to.to_string(), notes);
        }
        self.repoint_clip(from, to);
        self.moved.push((from.to_string(), to.to_string()));
        Ok(())
    }

    /// Clips of song `name`'s folder: those only it plays.
    pub fn own_clips(&self, name: &str) -> Vec<String> {
        let all = self.clips.iter().chain(self.project.notes.keys());
        let mine: BTreeSet<String> = all.filter(|c| clip_song(c) == Some(name)).cloned().collect();
        mine.into_iter().collect()
    }

    /// Clips in `blocks` from the folder of a song other than `song`: `song` may not play them.
    pub fn foreign_clips(&self, song: &str, blocks: &[Block]) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for b in blocks {
            let file = match &b.kind {
                BlockKind::Audio(a) => &a.file,
                BlockKind::Midi(m) => &m.file,
                _ => continue,
            };
            if clip_song(file).is_some_and(|s| s != song) && !out.contains(file) {
                out.push(file.clone());
            }
        }
        out
    }

    /// Gives `song` its own copies of the clips in `blocks` that belong to another song.
    pub fn adopt_clips(&mut self, song: &str, blocks: &mut [Block]) -> Result<(), String> {
        let mut copies: BTreeMap<String, String> = BTreeMap::new();
        for file in self.foreign_clips(song, blocks) {
            self.open_notes(&file);
            let new = self.copy_clip(&file, Some(&song_dir(song)))?;
            copies.insert(file, new);
        }
        for b in blocks {
            let file = match &mut b.kind {
                BlockKind::Audio(a) => &mut a.file,
                BlockKind::Midi(m) => &mut m.file,
                _ => continue,
            };
            if let Some(new) = copies.get(file.as_str()) {
                file.clone_from(new);
            }
        }
        Ok(())
    }

    /// Deletes a clip file and the blocks that play it. Undo brings both back.
    pub fn delete_clip(&mut self, rel: &str) -> Result<(), String> {
        let path = self.project.root.join(rel);
        let bytes = std::fs::read(&path).map_err(|e| format!("{rel}: {e}"))?;
        std::fs::remove_file(&path).map_err(|e| format!("{rel}: {e}"))?;
        self.deleted.push((rel.to_string(), bytes));
        self.project.notes.remove(rel);
        let plays = |b: &Block| match &b.kind {
            BlockKind::Audio(a) => a.file == rel,
            BlockKind::Midi(m) => m.file == rel,
            _ => false,
        };
        for s in self.project.songs.values_mut() {
            for t in std::iter::once(&mut s.main).chain(s.scenes.values_mut()) {
                t.blocks.retain(|b| !plays(b));
            }
        }
        self.ui.blocks.clear();
        self.clips = clip_files(&self.project.root);
        self.commit("Delete clip");
        Ok(())
    }

    /// Clip files some block plays.
    pub fn used_clips(&self) -> BTreeSet<String> {
        self.project.songs.values().flat_map(song_clips).collect()
    }

    /// Songs playing clip `rel`.
    pub fn clip_songs(&self, rel: &str) -> Vec<String> {
        self.project.songs.iter().filter(|(_, s)| song_clips(s).any(|c| c == rel)).map(|(n, _)| n.clone()).collect()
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

    /// How long a song plays, in seconds; `None` when nothing in it takes time.
    pub fn song_seconds(&self, name: &str) -> Option<f64> {
        let s = self.project.songs.get(name)?;
        let secs = s.tempo_map(None).ok()?.seconds_at(s.len(None));
        (secs >= 0.5).then_some(secs)
    }

    /// What keeps a song from playing as written, if anything.
    pub fn song_problem(&self, name: &str) -> Option<&'static str> {
        let Some(song) = self.project.songs.get(name) else { return Some("Missing song") };
        let Ok(flat) = backline_model::flatten(song, None) else { return Some("Scenes loop") };
        let missing = |file: &str| !self.clips.iter().any(|c| c == file);
        flat.iter()
            .any(|f| match &f.kind {
                BlockKind::Audio(a) => missing(&a.file),
                BlockKind::Midi(m) => missing(&m.file),
                _ => false,
            })
            .then_some("Missing clip")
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

    /// A slot by instance-key owner (`preset/<name>`).
    pub fn slot_mut(&mut self, owner: &str, slot: &str) -> Option<&mut backline_model::Slot> {
        let name = owner.strip_prefix("preset/")?;
        backline_model::find_mut(&mut self.project.presets.get_mut(name)?.chain, slot)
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
        self.write_notes();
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

    /// Writes edited notes to their `.mid` files.
    fn write_notes(&mut self) {
        if self.project.root.as_os_str().is_empty() {
            return;
        }
        for (rel, notes) in &self.project.notes {
            if let Err(e) = backline_engine::notes::write_notes(&self.project.root.join(rel), notes) {
                self.message = Some(format!("Cannot save: {e}"));
            }
        }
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
        for dir in ["", "presets", "setlists", "surfaces"] {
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
        for song in p.songs.values_mut() {
            for t in std::iter::once(&mut song.main).chain(song.scenes.values_mut()) {
                for b in &mut t.blocks {
                    match &mut b.kind {
                        BlockKind::Preset(x) if x.name == old => x.name = new.into(),
                        BlockKind::Audio(x) if x.patch.as_deref() == Some(old) => x.patch = Some(new.into()),
                        BlockKind::Midi(x) if x.patch.as_deref() == Some(old) => x.patch = Some(new.into()),
                        _ => {}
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
        // Its clips move with it.
        for clip in self.own_clips(old) {
            let to = format!("{}{}", song_dir(new), clip.strip_prefix(&song_dir(old)).unwrap_or_default());
            if let Err(e) = self.move_clip(&clip, &to) {
                self.message = Some(e);
            }
        }
        self.engine.reload_clips();
        self.clips = clip_files(&self.project.root);
        let p = &mut self.project;
        for s in p.setlists.values_mut().flat_map(|l| l.songs.iter_mut()) {
            if s == old {
                *s = new.into();
            }
        }
        if self.ui.song.as_deref() == Some(old) {
            self.ui.song = Some(new.into());
        }
        if self.ui.open.as_deref() == Some(old) {
            self.ui.open = Some(new.into());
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

/// The patch a song starts with.
pub fn first_patch(song: &Song) -> Option<String> {
    backline_model::flatten(song, None)
        .ok()?
        .into_iter()
        .filter_map(|f| match f.kind {
            BlockKind::Preset(p) => Some((f.at, p.name)),
            _ => None,
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|x| x.1)
}

/// Clips a song plays.
fn song_clips(s: &Song) -> impl Iterator<Item = String> {
    std::iter::once(&s.main).chain(s.scenes.values()).flat_map(|t| &t.blocks).filter_map(|b| match &b.kind {
        BlockKind::Audio(a) => Some(a.file.clone()),
        BlockKind::Midi(m) => Some(m.file.clone()),
        _ => None,
    })
}

/// Writes an empty project into `root`.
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
