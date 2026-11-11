//! The sampler: instruments made of sample files, played natively, the same on every platform.
//!
//! One engine per format, each in its own module and each faithful to its reference player:
//! - [`decent`]: Decent Sampler presets (`.dspreset`), as Decent Sampler plays them.
//! - [`sfz`]: SFZ instruments (`.sfz`), as Plogue Sforzando's ARIA engine plays them.
//!
//! Engines share nothing that shapes the sound: only this registry (library folders, ids,
//! listing, parsed presets) and the reading of sample files (`disk`, `flac`, `archive`).
//! Changing one engine cannot change how another sounds.
//!
//! A device id is the format's prefix plus the preset's path relative to the project folder or a
//! library folder (settings), so projects travel between machines: `ds:Organ/Organ.dspreset`,
//! `sfz:Rhodes/jRhodes3d-st.sfz`.

mod archive;
pub mod decent;
mod disk;
mod flac;
pub mod sfz;
#[cfg(test)]
pub(crate) mod testing;

use crate::{Entry, Kind};
use soundcraft_dsp::{Category, ParamInfo, Plugin, PluginInfo};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::SystemTime;

/// Most files and folders looked at per root when listing presets.
const MAX_WALK: usize = 50_000;

/// A preset format, and with it the engine that plays it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Decent,
    Sfz,
}

impl Format {
    const ALL: [Format; 2] = [Format::Decent, Format::Sfz];

    /// Prefix of the format's device ids.
    pub fn prefix(self) -> &'static str {
        match self {
            Format::Decent => decent::ID_PREFIX,
            Format::Sfz => sfz::ID_PREFIX,
        }
    }

    /// The format's name for musicians.
    pub fn name(self) -> &'static str {
        match self {
            Format::Decent => "Decent Sampler",
            Format::Sfz => "SFZ",
        }
    }

    fn extension(self) -> &'static str {
        match self {
            Format::Decent => ".dspreset",
            Format::Sfz => ".sfz",
        }
    }

    /// The format of a preset file, by its name.
    pub fn of_file(name: &str) -> Option<Format> {
        let lower = name.to_lowercase();
        Format::ALL.into_iter().find(|f| lower.ends_with(f.extension()))
    }

    /// The format a device id belongs to.
    pub fn of_id(id: &str) -> Option<Format> {
        Format::ALL.into_iter().find(|f| id.starts_with(f.prefix()))
    }
}

/// A parsed preset, for its engine.
#[derive(Clone)]
enum Program {
    Decent(Arc<decent::Program>),
    Sfz(Arc<sfz::Program>),
}

#[derive(Default)]
struct Registry {
    roots: Vec<PathBuf>,
    found: Vec<Entry>,
    /// Parsed presets by id: file time, leaked info, program.
    parsed: HashMap<String, (Option<SystemTime>, &'static PluginInfo, Program)>,
}

fn registry() -> std::sync::MutexGuard<'static, Registry> {
    static R: OnceLock<Mutex<Registry>> = OnceLock::new();
    R.get_or_init(Mutex::default).lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether a device id names a sampler preset.
pub fn is_id(id: &str) -> bool {
    Format::of_id(id).is_some()
}

/// Sets the folders preset ids are relative to: the project folder, then the library folders.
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
                } else if is_preset(&name) && !hidden(&path) {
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
    let format = Format::of_id(&id).map_or("Sampler", Format::name);
    Entry { id, name, kind: Kind::Instrument, format, vendor: vendor.unwrap_or_default() }
}

/// The entry of preset `id`, if it is on this machine.
pub fn entry_of(id: &str) -> Option<Entry> {
    resolve(id).map(|p| entry(id.to_string(), &p))
}

/// A preset's name for musicians: its file's name.
pub fn name_of(id: &str) -> String {
    let path = Format::of_id(id).and_then(|f| id.strip_prefix(f.prefix())).unwrap_or(id);
    Path::new(path).file_stem().map_or_else(|| path.to_string(), |s| s.to_string_lossy().into_owned())
}

/// Whether a file name is a sampler preset of any format.
pub fn is_preset(name: &str) -> bool {
    Format::of_file(name).is_some()
}

/// Whether the browser leaves the preset at `path` out: a file a library's programs include,
/// not an instrument of its own.
pub fn hidden(path: &Path) -> bool {
    path.file_name().and_then(|n| Format::of_file(&n.to_string_lossy())) == Some(Format::Sfz) && sfz::fragment(path)
}

/// Whether a file name is a library archive holding presets (a `.dslibrary`).
pub fn is_library(name: &str) -> bool {
    archive::is_archive(name)
}

/// The presets inside a library archive, as paths through it.
pub fn in_library(path: &Path) -> Vec<PathBuf> {
    let Ok(index) = archive::index(path) else { return Vec::new() };
    Format::ALL.into_iter().flat_map(|f| index.names_ending(f.extension())).map(|n| path.join(n)).collect()
}

/// Whether the preset at `path` is encrypted: the sampler shows it as locked and does not load it.
pub fn locked(path: &Path) -> bool {
    match path.file_name().and_then(|n| Format::of_file(&n.to_string_lossy())) {
        Some(Format::Sfz) => sfz::locked(path),
        _ => false,
    }
}

/// The id of the preset at `path`: relative to the first root holding it, else absolute.
pub fn id_for(path: &Path, roots: &[PathBuf]) -> String {
    let rel = roots.iter().find_map(|r| path.strip_prefix(r).ok());
    let shown = rel.unwrap_or(path).to_string_lossy().replace('\\', "/");
    let format = path.file_name().and_then(|n| Format::of_file(&n.to_string_lossy())).unwrap_or(Format::Decent);
    format!("{}{shown}", format.prefix())
}

/// The id of the preset at `path`, with the current roots.
pub fn id_of(path: &Path) -> String {
    id_for(path, &registry().roots)
}

/// The preset file an id names, if it is on this machine.
pub fn resolve(id: &str) -> Option<PathBuf> {
    let format = Format::of_id(id)?;
    let rel = id.strip_prefix(format.prefix())?.trim();
    if rel.is_empty() || Format::of_file(rel) != Some(format) {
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
        .or_else(|| roots.iter().map(|r| resolve_in(r, rel)).find(|p| archive::exists(p)))
}

/// `path` from `dir`, with `\` as a separator and letter case forgiven, so presets made on
/// Windows and macOS play here.
pub(crate) fn resolve_in(dir: &Path, path: &str) -> PathBuf {
    let rel = path.trim().replace('\\', "/");
    let joined = if Path::new(&rel).is_absolute() { PathBuf::from(&rel) } else { dir.join(&rel) };
    if joined.exists() {
        return joined;
    }
    let mut at = if Path::new(&rel).is_absolute() { PathBuf::from("/") } else { dir.to_path_buf() };
    for part in rel.split('/').filter(|p| !p.is_empty() && *p != ".") {
        let exact = at.join(part);
        if exact.exists() || part == ".." {
            at = exact;
            continue;
        }
        let lower = part.to_lowercase();
        let found = std::fs::read_dir(&at)
            .into_iter()
            .flatten()
            .flatten()
            .find(|e| e.file_name().to_string_lossy().to_lowercase() == lower)
            .map(|e| e.path());
        match found {
            Some(p) => at = p,
            None => return joined,
        }
    }
    at
}

pub(crate) fn leak(s: &str) -> &'static str {
    Box::leak(s.to_string().into_boxed_str())
}

/// The leaked description of a parsed preset: `params` are what its engine lets musicians set.
fn describe(id: &str, params: Vec<ParamInfo>) -> &'static PluginInfo {
    let name = name_of(id);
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
fn parsed(id: &str) -> Result<(&'static PluginInfo, Program), String> {
    let format = Format::of_id(id).ok_or_else(|| format!("unknown device `{id}`"))?;
    let shown = id.trim_start_matches(format.prefix());
    let path = resolve(id).ok_or_else(|| format!("no {} instrument `{shown}` here", format.name()))?;
    // A preset in an archive changes with the archive.
    let on_disk = archive::split(&path).map_or_else(|| path.clone(), |(a, _)| a);
    let time = std::fs::metadata(&on_disk).and_then(|m| m.modified()).ok();
    if let Some((t, info, prog)) = registry().parsed.get(id)
        && *t == time
    {
        return Ok((info, prog.clone()));
    }
    let (prog, params) = match format {
        Format::Decent => {
            let prog = decent::load(&path)?;
            let params = decent::params(&prog);
            (Program::Decent(Arc::new(prog)), params)
        }
        Format::Sfz => {
            let prog = sfz::load(&path)?;
            let params = sfz::params(&prog);
            (Program::Sfz(Arc::new(prog)), params)
        }
    };
    let info = describe(id, params);
    registry().parsed.insert(id.to_string(), (time, info, prog.clone()));
    Ok((info, prog))
}

pub fn info(id: &str) -> Option<&'static PluginInfo> {
    parsed(id).ok().map(|(i, _)| i)
}

/// A new instrument for preset `id`. Its samples load in the background; until a sample is in,
/// its notes are silent.
pub fn create(id: &str) -> Result<Box<dyn Plugin>, String> {
    let (info, prog) = parsed(id)?;
    Ok(match prog {
        Program::Decent(p) => decent::instrument(info, p),
        Program::Sfz(p) => sfz::instrument(info, p),
    })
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
    let paths = match &prog {
        Program::Decent(p) => decent::files(p),
        Program::Sfz(p) => sfz::files(p),
    };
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
