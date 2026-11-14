//! Songs from other folders. A song in a folder added to Files is read-only: opening it copies it
//! into the project with what it needs, and opens the copy.

use crate::App;
use backline_model::{
    BlockKind, Preset, Project, Slot, SlotKind, Song, clip_song, song_dir, unique_name, walk, walk_mut,
};
use std::collections::BTreeMap;
use std::path::Path;

/// What came in with a song.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Imported {
    /// Its name here.
    pub song: String,
    /// Patches added, by their names here.
    pub patches: Vec<String>,
    /// Clip files copied.
    pub clips: usize,
}

/// FNV-1a over the song's documents: same text, same hash.
fn version(song: &Song) -> String {
    let main = serde_json::to_string(&song.main).unwrap_or_default();
    let scenes = serde_json::to_string(&song.scenes).unwrap_or_default();
    let hash = main
        .bytes()
        .chain(scenes.bytes())
        .fold(0xcbf29ce484222325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100000001b3));
    format!("{hash:016x}")
}

fn blocks_mut(song: &mut Song) -> impl Iterator<Item = &mut BlockKind> {
    std::iter::once(&mut song.main).chain(song.scenes.values_mut()).flat_map(|t| &mut t.blocks).map(|b| &mut b.kind)
}

/// The patches `song` plays, with the ones they hold.
fn patches_of(from: &Project, song: &mut Song) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let mut queue: Vec<String> = blocks_mut(song)
        .filter_map(|k| match k {
            BlockKind::Preset(p) => Some(p.name.clone()),
            BlockKind::Audio(a) => a.patch.clone(),
            BlockKind::Midi(m) => m.patch.clone(),
            _ => None,
        })
        .collect();
    while let Some(n) = queue.pop() {
        if names.contains(&n) {
            continue;
        }
        if let Some(p) = from.presets.get(&n) {
            walk(&p.chain, &mut |s: &Slot| {
                if let SlotKind::Preset { preset } = &s.kind {
                    queue.push(preset.clone());
                }
            });
        }
        names.push(n);
    }
    names
}

/// The patch here for `name` over there, among `presets`: the same one when it is identical, else
/// a free name. `Err` is the name to add it under.
fn fit(presets: &BTreeMap<String, Preset>, name: &str, wanted: &Preset) -> Result<String, String> {
    match presets.iter().find(|(n, p)| (*n == name || n.starts_with(&format!("{name} "))) && *p == wanted) {
        Some((n, _)) => Ok(n.clone()),
        None => Err(unique_name(name, |n| presets.contains_key(n))),
    }
}

impl App {
    /// Copies `name` from the project in `dir` into this one and opens the copy. The same version
    /// imported twice opens the first copy.
    pub fn import_song(&mut self, dir: &Path, name: &str) -> Result<Imported, String> {
        let (from, _) = Project::load(dir)?;
        let original = from.songs.get(name).ok_or_else(|| format!("no song `{name}`"))?;
        let hash = version(original);
        if let Some(there) =
            self.project.songs.iter().find(|(_, s)| s.main.source.as_deref() == Some(&hash)).map(|(n, _)| n.clone())
        {
            self.open_song(&there);
            return Ok(Imported { song: there, ..Default::default() });
        }
        let mut song = original.clone();
        song.main.source = Some(hash);

        let mut renames = BTreeMap::new();
        let mut added = Vec::new();
        for n in patches_of(&from, &mut song) {
            let Some(p) = from.presets.get(&n) else { continue };
            let here = match fit(&self.project.presets, &n, p) {
                Ok(here) => here,
                Err(free) => {
                    self.project.presets.insert(free.clone(), p.clone());
                    added.push(free.clone());
                    free
                }
            };
            renames.insert(n, here);
        }
        for n in &added {
            if let Some(p) = self.project.presets.get_mut(n) {
                walk_mut(&mut p.chain, &mut |s| {
                    if let SlotKind::Preset { preset } = &mut s.kind
                        && let Some(new) = renames.get(preset.as_str())
                    {
                        *preset = new.clone();
                    }
                });
            }
        }

        let new = unique_name(name, |n| self.project.songs.contains_key(n));
        let mut clips = BTreeMap::new();
        for k in blocks_mut(&mut song) {
            let rename = |n: &mut String| {
                if let Some(new) = renames.get(n.as_str()) {
                    *n = new.clone();
                }
            };
            let file = match k {
                BlockKind::Preset(p) => {
                    rename(&mut p.name);
                    continue;
                }
                BlockKind::Audio(a) => {
                    a.patch.iter_mut().for_each(rename);
                    &mut a.file
                }
                BlockKind::Midi(m) => {
                    m.patch.iter_mut().for_each(rename);
                    &mut m.file
                }
                _ => continue,
            };
            if !clips.contains_key(file.as_str()) {
                // The song's own clips go into its folder here; the others are shared.
                let into = if clip_song(file) == Some(name) { song_dir(&new) } else { "clips".to_string() };
                let here = copy_clip(dir, file, &self.project.root, &into)?;
                clips.insert(file.clone(), here);
            }
            if let Some(here) = clips.get(file.as_str()) {
                *file = here.0.clone();
            }
        }

        self.project.songs.insert(new.clone(), song);
        self.clips = crate::clip_files(&self.project.root);
        self.commit("Add song");
        self.open_song(&new);
        added.sort();
        Ok(Imported { song: new, patches: added, clips: clips.values().filter(|c| c.1).count() })
    }
}

/// Puts a clip of folder `from` into `root`'s folder `into`, unless an identical file is there.
/// Returns its path here and whether it was copied. A missing clip stays missing: Soundcheck says so.
fn copy_clip(from: &Path, rel: &str, root: &Path, into: &str) -> Result<(String, bool), String> {
    let Ok(bytes) = std::fs::read(from.join(rel)) else { return Ok((rel.to_string(), false)) };
    let path = Path::new(rel);
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = path.extension().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let dir = root.join(into);
    let file = |n: &str| dir.join(format!("{n}.{ext}"));
    let name = unique_name(&stem, |n| file(n).exists() && std::fs::read(file(n)).ok().as_ref() != Some(&bytes));
    let target = file(&name);
    let copied = !target.exists();
    if copied {
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        std::fs::write(&target, bytes).map_err(|e| e.to_string())?;
    }
    Ok((format!("{into}/{name}.{ext}"), copied))
}
