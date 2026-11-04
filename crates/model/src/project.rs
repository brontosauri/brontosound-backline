//! The project folder: one JSON file per document, clips anywhere inside.
//!
//! ```text
//! project.json                    Meta
//! presets/<name>.json             Preset
//! audio-players/<name>.json       AudioPlayer
//! midi-players/<name>.json        MidiPlayer
//! songs/<song>/song.json          Song main scene
//! songs/<song>/<scene>.scene.json Scene
//! setlists/<name>.json            Setlist
//! surfaces/<name>.json            Surface (custom layouts)
//! ```

use crate::{AudioPlayer, MidiPlayer, Preset, Song, Surface, Timeline};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Meta {
    /// Setlist the home page and stage mode start with.
    pub default_setlist: Option<String>,
    /// The patches in show order (the Patches strip). Patches not listed follow, by name.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub patches: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Setlist {
    pub songs: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Project {
    pub root: PathBuf,
    pub meta: Meta,
    pub presets: BTreeMap<String, Preset>,
    pub audio_players: BTreeMap<String, AudioPlayer>,
    pub midi_players: BTreeMap<String, MidiPlayer>,
    pub songs: BTreeMap<String, Song>,
    pub setlists: BTreeMap<String, Setlist>,
    pub surfaces: BTreeMap<String, Surface>,
}

/// A document of the project, i.e. one JSON file.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Doc {
    Meta,
    Preset(String),
    AudioPlayer(String),
    MidiPlayer(String),
    Song(String),
    Scene(String, String),
    Setlist(String),
    Surface(String),
}

const SCENE_EXT: &str = ".scene.json";

impl Doc {
    /// Project-relative path, `/`-separated.
    pub fn path(&self) -> String {
        match self {
            Doc::Meta => "project.json".into(),
            Doc::Preset(n) => format!("presets/{n}.json"),
            Doc::AudioPlayer(n) => format!("audio-players/{n}.json"),
            Doc::MidiPlayer(n) => format!("midi-players/{n}.json"),
            Doc::Song(n) => format!("songs/{n}/song.json"),
            Doc::Scene(s, n) => format!("songs/{s}/{n}{SCENE_EXT}"),
            Doc::Setlist(n) => format!("setlists/{n}.json"),
            Doc::Surface(n) => format!("surfaces/{n}.json"),
        }
    }

    pub fn parse(rel: &str) -> Option<Doc> {
        let rel = rel.replace('\\', "/");
        let parts: Vec<&str> = rel.trim_start_matches("./").split('/').collect();
        let stem = |f: &str, ext: &str| f.strip_suffix(ext).filter(|n| crate::valid_name(n)).map(String::from);
        Some(match parts.as_slice() {
            ["project.json"] => Doc::Meta,
            ["presets", f] => Doc::Preset(stem(f, ".json")?),
            ["audio-players", f] => Doc::AudioPlayer(stem(f, ".json")?),
            ["midi-players", f] => Doc::MidiPlayer(stem(f, ".json")?),
            ["setlists", f] => Doc::Setlist(stem(f, ".json")?),
            ["surfaces", f] => Doc::Surface(stem(f, ".json")?),
            ["songs", s, "song.json"] if crate::valid_name(s) => Doc::Song((*s).into()),
            ["songs", s, f] if crate::valid_name(s) => Doc::Scene((*s).into(), stem(f, SCENE_EXT)?),
            _ => return None,
        })
    }
}

fn pretty<T: Serialize>(v: &T) -> Option<String> {
    serde_json::to_string_pretty(v).ok().map(|s| s + "\n")
}

fn parse<T: serde::de::DeserializeOwned>(json: &str) -> Result<T, String> {
    serde_json::from_str(json).map_err(|e| e.to_string())
}

impl Project {
    /// An empty project with the default players.
    pub fn new(root: PathBuf) -> Self {
        let mut p = Project { root, ..Default::default() };
        p.audio_players.insert(crate::DEFAULT.into(), AudioPlayer::default());
        p.midi_players.insert(crate::DEFAULT.into(), MidiPlayer::default());
        p
    }

    /// Folder name.
    pub fn name(&self) -> String {
        self.root.file_name().map_or_else(|| "Untitled".into(), |n| n.to_string_lossy().into_owned())
    }

    /// Every document, in a stable order.
    pub fn docs(&self) -> Vec<Doc> {
        let mut docs = vec![Doc::Meta];
        docs.extend(self.presets.keys().cloned().map(Doc::Preset));
        docs.extend(self.audio_players.keys().cloned().map(Doc::AudioPlayer));
        docs.extend(self.midi_players.keys().cloned().map(Doc::MidiPlayer));
        for (name, song) in &self.songs {
            docs.push(Doc::Song(name.clone()));
            docs.extend(song.scenes.keys().map(|s| Doc::Scene(name.clone(), s.clone())));
        }
        docs.extend(self.setlists.keys().cloned().map(Doc::Setlist));
        docs.extend(self.surfaces.keys().cloned().map(Doc::Surface));
        docs
    }

    /// A document as the JSON its file holds.
    pub fn read(&self, doc: &Doc) -> Option<String> {
        match doc {
            Doc::Meta => pretty(&self.meta),
            Doc::Preset(n) => pretty(self.presets.get(n)?),
            Doc::AudioPlayer(n) => pretty(self.audio_players.get(n)?),
            Doc::MidiPlayer(n) => pretty(self.midi_players.get(n)?),
            Doc::Song(n) => pretty(&self.songs.get(n)?.main),
            Doc::Scene(s, n) => pretty(self.songs.get(s)?.scenes.get(n)?),
            Doc::Setlist(n) => pretty(self.setlists.get(n)?),
            Doc::Surface(n) => pretty(self.surfaces.get(n)?),
        }
    }

    /// Replaces (or creates) a document from JSON. A scene needs its song.
    pub fn write(&mut self, doc: &Doc, json: &str) -> Result<(), String> {
        match doc {
            Doc::Meta => self.meta = parse(json)?,
            Doc::Preset(n) => _ = self.presets.insert(n.clone(), parse(json)?),
            Doc::AudioPlayer(n) => _ = self.audio_players.insert(n.clone(), parse(json)?),
            Doc::MidiPlayer(n) => _ = self.midi_players.insert(n.clone(), parse(json)?),
            Doc::Song(n) => self.songs.entry(n.clone()).or_default().main = parse(json)?,
            Doc::Scene(s, n) => {
                let t: Timeline = parse(json)?;
                let song = self.songs.get_mut(s).ok_or_else(|| format!("no song `{s}`"))?;
                song.scenes.insert(n.clone(), t);
            }
            Doc::Setlist(n) => _ = self.setlists.insert(n.clone(), parse(json)?),
            Doc::Surface(n) => _ = self.surfaces.insert(n.clone(), parse(json)?),
        }
        Ok(())
    }

    /// Removes a document; `false` if it did not exist. Removing a song removes its scenes.
    pub fn remove(&mut self, doc: &Doc) -> bool {
        match doc {
            Doc::Meta => false,
            Doc::Preset(n) => self.presets.remove(n).is_some(),
            Doc::AudioPlayer(n) => self.audio_players.remove(n).is_some(),
            Doc::MidiPlayer(n) => self.midi_players.remove(n).is_some(),
            Doc::Song(n) => self.songs.remove(n).is_some(),
            Doc::Scene(s, n) => self.songs.get_mut(s).is_some_and(|song| song.scenes.remove(n).is_some()),
            Doc::Setlist(n) => self.setlists.remove(n).is_some(),
            Doc::Surface(n) => self.surfaces.remove(n).is_some(),
        }
    }

    /// Reads a project folder. Files that fail to parse are reported, not fatal.
    pub fn load(root: &Path) -> Result<(Project, Vec<(String, String)>), String> {
        if !root.is_dir() {
            return Err(format!("{} is not a folder", root.display()));
        }
        let mut p = Project { root: root.to_path_buf(), ..Default::default() };
        let mut errors = Vec::new();
        let mut files = json_files(root);
        // Songs before their scenes.
        files.sort_by_key(|rel| (rel.ends_with(SCENE_EXT), rel.clone()));
        for rel in files {
            let Some(doc) = Doc::parse(&rel) else { continue };
            if let Doc::Scene(s, _) = &doc {
                p.songs.entry(s.clone()).or_default();
            }
            let result = fs::read_to_string(root.join(&rel)).map_err(|e| e.to_string()).and_then(|j| p.write(&doc, &j));
            if let Err(e) = result {
                errors.push((rel, e));
            }
        }
        Ok((p, errors))
    }

    /// Writes changed documents and deletes files of removed ones. Paths in `keep` are never
    /// touched (files that failed to load). Returns the paths written or deleted.
    pub fn save(&self, keep: &BTreeSet<String>) -> Result<Vec<String>, String> {
        let mut changed = Vec::new();
        let docs = self.docs();
        let wanted: BTreeSet<String> = docs.iter().map(Doc::path).collect();
        for doc in &docs {
            let rel = doc.path();
            if keep.contains(&rel) {
                continue;
            }
            let Some(json) = self.read(doc) else { continue };
            let path = self.root.join(&rel);
            if fs::read_to_string(&path).ok().as_deref() == Some(json.as_str()) {
                continue;
            }
            write_atomic(&path, &json).map_err(|e| format!("{rel}: {e}"))?;
            changed.push(rel);
        }
        for rel in json_files(&self.root) {
            if Doc::parse(&rel).is_some() && !wanted.contains(&rel) && !keep.contains(&rel) {
                fs::remove_file(self.root.join(&rel)).map_err(|e| format!("{rel}: {e}"))?;
                changed.push(rel);
            }
        }
        Ok(changed)
    }

    /// Every patch in show order: [`Meta::patches`], then the rest by name.
    pub fn patch_order(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::with_capacity(self.presets.len());
        for n in &self.meta.patches {
            if self.presets.contains_key(n) && !out.contains(n) {
                out.push(n.clone());
            }
        }
        out.extend(self.presets.keys().filter(|n| !self.meta.patches.contains(n)).cloned());
        out
    }

    /// Puts patch `name` at `index` of the show order.
    pub fn move_patch(&mut self, name: &str, index: usize) {
        let mut order = self.patch_order();
        order.retain(|n| n != name);
        order.insert(index.min(order.len()), name.to_string());
        self.meta.patches = order;
    }

    /// A project surface, else a built-in one.
    pub fn surface(&self, name: &str) -> Option<Surface> {
        self.surfaces.get(name).cloned().or_else(|| crate::builtin_surfaces().remove(name))
    }

    /// Names of all surfaces: built-in and project.
    pub fn surface_names(&self) -> Vec<String> {
        let mut names: Vec<String> = crate::builtin_surfaces().into_keys().collect();
        names.extend(self.surfaces.keys().filter(|n| !names.contains(n)).cloned().collect::<Vec<_>>());
        names
    }
}

pub fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, text)?;
    fs::rename(&tmp, path)
}

/// Project-relative paths of the JSON files where documents live.
fn json_files(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let list = |dir: &Path| -> Vec<String> {
        fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().is_file())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".json"))
            .collect()
    };
    if root.join("project.json").is_file() {
        out.push("project.json".to_string());
    }
    for dir in ["presets", "audio-players", "midi-players", "setlists", "surfaces"] {
        out.extend(list(&root.join(dir)).into_iter().map(|f| format!("{dir}/{f}")));
    }
    for song in fs::read_dir(root.join("songs")).into_iter().flatten().flatten() {
        if song.path().is_dir() {
            let s = song.file_name().to_string_lossy().into_owned();
            out.extend(list(&song.path()).into_iter().map(|f| format!("songs/{s}/{f}")));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Block, BlockKind, PresetBlock, Slot};

    #[test]
    fn doc_paths_round_trip() {
        for d in [
            Doc::Meta,
            Doc::Preset("Juno Pad".into()),
            Doc::Song("Night Drive".into()),
            Doc::Scene("Night Drive".into(), "VERSE".into()),
            Doc::Surface("Mine".into()),
        ] {
            assert_eq!(Doc::parse(&d.path()), Some(d));
        }
        assert_eq!(Doc::parse("presets/../x.json"), None);
        assert_eq!(Doc::parse("clips/a.wav"), None);
    }

    #[test]
    fn save_load_round_trip_and_cleanup() {
        let dir = std::env::temp_dir().join(format!("backline-model-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut p = Project::new(dir.clone());
        let mut preset = Preset::default();
        preset.chain.push(Slot::device("piano", "stage_piano"));
        p.presets.insert("Piano".into(), preset);
        let mut song = Song::default();
        song.main.blocks.push(Block {
            row: 0,
            at: 0.0,
            len: 0.0,
            kind: BlockKind::Preset(PresetBlock { name: "Piano".into(), ..Default::default() }),
        });
        song.scenes.insert("VERSE".into(), Timeline::default());
        p.songs.insert("Ballad".into(), song);
        p.save(&BTreeSet::new()).unwrap();

        let (loaded, errors) = Project::load(&dir).unwrap();
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(loaded, p);

        p.presets.clear();
        let changed = p.save(&BTreeSet::new()).unwrap();
        assert_eq!(changed, vec!["presets/Piano.json".to_string()]);
        assert!(!dir.join("presets/Piano.json").exists());

        fs::write(dir.join("presets/Broken.json"), "{").unwrap();
        let (_, errors) = Project::load(&dir).unwrap();
        assert_eq!(errors.len(), 1);
        fs::remove_dir_all(&dir).unwrap();
    }
}
