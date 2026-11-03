//! Decent Sampler instruments (`.dspreset`), played natively: the same sample libraries on
//! every platform, no plug-in needed.
//!
//! Device ids are `ds:` plus the preset's path relative to the project folder or a library
//! folder (settings), so projects travel between machines. Presets inside `.dslibrary` files
//! (zip archives) have the archive in their path: `ds:Organ.dslibrary/Organ/Organ.dspreset`.
//! The preset's UI controls (knobs, buttons, menus) are the device's parameters. Its effects
//! play too: they are part of how the library sounds.

mod archive;
mod conv;
mod disk;
mod flac;
mod format;
mod fx;
mod osc;
mod synth;

pub use synth::DecentSampler;

use crate::{Entry, Kind};
use soundcraft_dsp::{Category, ParamInfo, Plugin, PluginInfo, Taper, Unit};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::SystemTime;

/// Prefix of every Decent Sampler device id.
pub const ID_PREFIX: &str = "ds:";
/// Most files and folders looked at per root when listing presets.
const MAX_WALK: usize = 50_000;

#[derive(Default)]
struct Registry {
    roots: Vec<PathBuf>,
    found: Vec<Entry>,
    /// Parsed presets by id: file time, leaked info, program.
    parsed: HashMap<String, (Option<SystemTime>, &'static PluginInfo, Arc<format::Program>)>,
}

fn registry() -> std::sync::MutexGuard<'static, Registry> {
    static R: OnceLock<Mutex<Registry>> = OnceLock::new();
    R.get_or_init(Mutex::default).lock().unwrap_or_else(PoisonError::into_inner)
}

/// Sets the folders `ds:` paths are relative to: the project folder, then the library folders.
/// Lists their presets when they changed.
pub fn set_roots(roots: Vec<PathBuf>) {
    if registry().roots == roots {
        return;
    }
    let found = list(&roots);
    let mut r = registry();
    r.roots = roots;
    r.found = found;
}

/// Lists the presets in the roots again (new files).
pub fn rescan() {
    let roots = registry().roots.clone();
    let found = list(&roots);
    registry().found = found;
}

/// Presets found in the roots.
pub fn entries() -> Vec<Entry> {
    registry().found.clone()
}

fn list(roots: &[PathBuf]) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    for root in roots {
        let mut seen = 0;
        let mut stack = vec![(root.clone(), 0)];
        while let Some((dir, depth)) = stack.pop() {
            for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                seen += 1;
                if seen > MAX_WALK {
                    break;
                }
                let path = e.path();
                let name = e.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') || name == "__MACOSX" {
                    continue;
                }
                let presets = if path.is_dir() {
                    if depth < 6 {
                        stack.push((path, depth + 1));
                    }
                    Vec::new()
                } else if is_preset(&name) {
                    vec![path]
                } else if is_library(&name) {
                    in_library(&path)
                } else {
                    Vec::new()
                };
                for p in presets {
                    let id = id_for(&p, std::slice::from_ref(root));
                    if !out.iter().any(|x| x.id == id) {
                        out.push(entry(id, &p));
                    }
                }
            }
        }
    }
    out.sort_by_key(|a| a.name.to_lowercase());
    out
}

fn entry(id: String, path: &Path) -> Entry {
    let name = path.file_stem().map_or_else(String::new, |s| s.to_string_lossy().into_owned());
    // The library: the archive a preset is in, else its folder.
    let vendor = match archive::split(path) {
        Some((a, _)) => a.file_stem().map(|s| s.to_string_lossy().into_owned()),
        None => path.parent().and_then(Path::file_name).map(|s| s.to_string_lossy().into_owned()),
    };
    Entry { id, name, kind: Kind::Instrument, format: "Decent Sampler", vendor: vendor.unwrap_or_default() }
}

/// The entry of preset `id`, if it is on this machine.
pub fn entry_of(id: &str) -> Option<Entry> {
    resolve(id).map(|p| entry(id.to_string(), &p))
}

/// Whether a file name is a Decent Sampler preset.
pub fn is_preset(name: &str) -> bool {
    name.to_lowercase().ends_with(".dspreset")
}

/// Whether a file name is a Decent Sampler library (a `.dslibrary` archive).
pub fn is_library(name: &str) -> bool {
    archive::is_archive(name)
}

/// The presets inside a `.dslibrary`, as paths through it.
pub fn in_library(path: &Path) -> Vec<PathBuf> {
    archive::index(path).map(|a| a.names_ending(".dspreset").iter().map(|n| path.join(n)).collect()).unwrap_or_default()
}

/// The id of the preset at `path`: relative to the first root holding it, else absolute.
pub fn id_for(path: &Path, roots: &[PathBuf]) -> String {
    let rel = roots.iter().find_map(|r| path.strip_prefix(r).ok());
    let shown = rel.unwrap_or(path).to_string_lossy().replace('\\', "/");
    format!("{ID_PREFIX}{shown}")
}

/// The id of the preset at `path`, with the current roots.
pub fn id_of(path: &Path) -> String {
    id_for(path, &registry().roots)
}

/// The preset file an id names, if it is on this machine.
pub fn resolve(id: &str) -> Option<PathBuf> {
    let rel = id.strip_prefix(ID_PREFIX)?.trim();
    if rel.is_empty() || !is_preset(rel) {
        return None;
    }
    if Path::new(rel).is_absolute() {
        return archive::exists(Path::new(rel)).then(|| PathBuf::from(rel));
    }
    if Path::new(rel).components().any(|c| matches!(c, std::path::Component::ParentDir)) {
        return None;
    }
    let roots = registry().roots.clone();
    roots
        .iter()
        .map(|r| r.join(rel))
        .find(|p| archive::exists(p))
        .or_else(|| roots.iter().map(|r| format::resolve(r, rel)).find(|p| archive::exists(p)))
}

fn leak(s: &str) -> &'static str {
    Box::leak(s.to_string().into_boxed_str())
}

/// The leaked description of a parsed preset: its controls are the parameters.
fn describe(id: &str, path: &Path, prog: &format::Program) -> &'static PluginInfo {
    let params: Vec<ParamInfo> = prog
        .controls
        .iter()
        .map(|c| {
            let (unit, taper, choices): (Unit, Taper, &'static [&'static str]) = if c.choices.is_empty() {
                match c.unit {
                    format::Unit::Seconds => (Unit::Seconds, Taper::Linear, &[]),
                    format::Unit::Semitones => (Unit::Semitones, Taper::Linear, &[]),
                    format::Unit::Hertz => (Unit::Hz, Taper::Linear, &[]),
                    format::Unit::None => (Unit::None, Taper::Linear, &[]),
                }
            } else {
                let names: Vec<&'static str> = c.choices.iter().map(|(n, _)| leak(n)).collect();
                (Unit::Choice, Taper::Linear, Box::leak(names.into_boxed_slice()))
            };
            ParamInfo {
                id: leak(&c.id),
                name: leak(&c.name),
                min: c.min,
                max: c.max,
                default: c.default,
                unit,
                taper,
                choices,
            }
        })
        .collect();
    let name = path.file_stem().map_or_else(|| id.to_string(), |s| s.to_string_lossy().into_owned());
    let short: String = name.chars().filter(|c| !c.is_whitespace()).take(8).collect();
    Box::leak(Box::new(PluginInfo {
        id: leak(id),
        name: leak(&name),
        short_name: leak(&short),
        category: Category::Instrument,
        params: Box::leak(params.into_boxed_slice()),
        is_instrument: true,
        audiosuite: false,
    }))
}

/// The parsed preset behind `id`, read again when its file changed.
fn parsed(id: &str) -> Result<(&'static PluginInfo, Arc<format::Program>), String> {
    let path =
        resolve(id).ok_or_else(|| format!("no Decent Sampler preset `{}` here", id.trim_start_matches(ID_PREFIX)))?;
    // A preset in an archive changes with the archive.
    let on_disk = archive::split(&path).map_or_else(|| path.clone(), |(a, _)| a);
    let time = std::fs::metadata(&on_disk).and_then(|m| m.modified()).ok();
    if let Some((t, info, prog)) = registry().parsed.get(id)
        && *t == time
    {
        return Ok((info, Arc::clone(prog)));
    }
    let xml = archive::read(&path, format::MAX_FILE).map_err(|e| format!("{}: {e}", path.display()))?;
    let dir = path.parent().unwrap_or(Path::new("."));
    let prog = Arc::new(format::parse(&String::from_utf8_lossy(&xml), dir)?);
    let info = describe(id, &path, &prog);
    registry().parsed.insert(id.to_string(), (time, info, Arc::clone(&prog)));
    Ok((info, prog))
}

pub fn info(id: &str) -> Option<&'static PluginInfo> {
    parsed(id).ok().map(|(i, _)| i)
}

/// A new instrument for preset `id`. Its samples load in the background; until a sample is in,
/// its notes are silent.
pub fn create(id: &str) -> Result<Box<dyn Plugin>, String> {
    let (info, prog) = parsed(id)?;
    // Samples, then impulse responses (whole).
    let files = prog
        .files
        .iter()
        .map(|f| disk::file(&f.path, f.max_start.saturating_add(disk::HEAD), f.loops, f.maybe_loops))
        .chain(prog.irs.iter().map(|p| disk::file(p, 0, true, false)))
        .collect();
    let convolutions = prog
        .effects
        .iter()
        .chain(prog.groups.iter().flat_map(|g| &g.effects))
        .filter(|e| e.kind == Some(fx::Kind::Convolution))
        .count();
    let pool = disk::Pool::new(files, synth::SLOTS, convolutions);
    Ok(Box::new(DecentSampler::new(info, prog, pool)))
}

/// How a preset's samples are doing: still loading, and the ones that failed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Samples {
    pub total: usize,
    pub loading: usize,
    pub failed: Vec<String>,
}

pub fn samples(id: &str) -> Samples {
    let Ok((_, prog)) = parsed(id) else { return Samples::default() };
    let paths: Vec<&Path> =
        prog.files.iter().map(|f| f.path.as_path()).chain(prog.irs.iter().map(PathBuf::as_path)).collect();
    let mut s = Samples { total: paths.len(), ..Default::default() };
    for p in paths {
        match disk::state(p) {
            None => s.loading += 1,
            Some(Ok(())) => {}
            Some(Err(e)) => s.failed.push(e),
        }
    }
    s
}

#[cfg(test)]
mod tests;
