//! SFZ instruments (`.sfz`), played as Plogue Sforzando 1.982 plays them: the ARIA engine,
//! which extends SFZ 1 and 2 and is what today's SFZ libraries are made for (`docs/instruments/sfz.md`).
//! Everything that decides how an SFZ file sounds is in this module.
//!
//! The device's parameters are the MIDI controllers the file names (`label_ccN`), sets
//! (`set_ccN`) or listens to, as on Sforzando's Controls page.
//!
//! Encrypted ARIA libraries are not played: [`locked`] tells them apart, and loading one fails.

mod dsp;
mod fx;
mod mda;
mod parse;
mod region;
mod synth;

pub(crate) use region::Program;
pub use synth::SfzSampler;

use super::{disk, leak};
use backline_model::brand;
use soundcraft_dsp::{ParamInfo, Plugin, PluginInfo, Taper, Unit};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::SystemTime;

/// Prefix of every SFZ device id.
pub const ID_PREFIX: &str = "sfz:";

/// What loading an encrypted library says.
pub fn locked_message() -> String {
    format!("Only unencrypted libraries can be loaded to the {}", brand::SAMPLER)
}

/// Whether the SFZ file at `path` belongs to an encrypted library: its text is not readable, or
/// it plays ARIA's encrypted sample files (`.audio`). Remembered until the file changes.
pub fn locked(path: &Path) -> bool {
    type Cache = Mutex<HashMap<PathBuf, (Option<SystemTime>, bool)>>;
    static CACHE: OnceLock<Cache> = OnceLock::new();
    let time = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    let cache = CACHE.get_or_init(Mutex::default);
    if let Some((t, l)) = cache.lock().unwrap_or_else(PoisonError::into_inner).get(path)
        && *t == time
    {
        return *l;
    }
    let l = std::fs::read(path).is_ok_and(|bytes| is_locked(&bytes));
    let mut cache = cache.lock().unwrap_or_else(PoisonError::into_inner);
    if cache.len() > 4096 {
        cache.clear();
    }
    cache.insert(path.to_path_buf(), (time, l));
    l
}

/// Whether the SFZ file at `path` is a piece of a library rather than an instrument: an ARIA
/// bank (`*.bank.xml`) in its folder or up to two above lists the library's programs, and this
/// file is not one of them (the others are what the programs `#include`).
pub fn fragment(path: &Path) -> bool {
    type Cache = Mutex<HashMap<PathBuf, (Option<SystemTime>, Vec<PathBuf>)>>;
    static CACHE: OnceLock<Cache> = OnceLock::new();
    let Some(dir) = path.parent() else { return false };
    for folder in dir.ancestors().take(3) {
        let banks = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path());
        for bank in banks.filter(|p| p.to_string_lossy().to_lowercase().ends_with(".bank.xml")) {
            let time = std::fs::metadata(&bank).and_then(|m| m.modified()).ok();
            let mut cache = CACHE.get_or_init(Mutex::default).lock().unwrap_or_else(PoisonError::into_inner);
            let programs = match cache.get(&bank) {
                Some((t, p)) if *t == time => p.clone(),
                _ => {
                    let xml = std::fs::read_to_string(&bank).unwrap_or_default();
                    let programs: Vec<PathBuf> = xml
                        .split("<AriaElement")
                        .skip(1)
                        .filter_map(|tag| {
                            let rest = tag.get(tag.find("path=\"")? + 6..)?;
                            Some(super::resolve_in(folder, rest.get(..rest.find('"')?)?))
                        })
                        .collect();
                    cache.insert(bank.clone(), (time, programs.clone()));
                    programs
                }
            };
            if !programs.is_empty() {
                return !programs.iter().any(|p| p == path);
            }
        }
    }
    false
}

fn is_locked(bytes: &[u8]) -> bool {
    if !parse::readable(bytes) {
        return !bytes.is_empty();
    }
    String::from_utf8_lossy(bytes).lines().any(|line| {
        let line = line.split("//").next().unwrap_or_default();
        line.split("sample=").skip(1).any(|v| {
            let end = v.find(['=', '<']).unwrap_or(v.len());
            let value = v.get(..end).unwrap_or_default();
            // The value runs to the next opcode's name.
            let name = value
                .rfind(char::is_whitespace)
                .filter(|_| end < v.len())
                .map_or(value, |i| value.get(..i).unwrap_or_default());
            parse::encrypted_sample(Path::new(name.trim()))
        })
    })
}

/// Reads and parses the instrument at `path`.
pub(crate) fn load(path: &Path) -> Result<Program, String> {
    let size = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?.len();
    if size > parse::MAX_FILE {
        return Err(format!("{}: too large", path.display()));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if is_locked(&bytes) {
        return Err(locked_message());
    }
    let prog = parse::parse(&String::from_utf8_lossy(&bytes), &parse::dir_of(path))?;
    if prog.files.iter().any(|f| parse::encrypted_sample(&f.path)) {
        return Err(locked_message());
    }
    if prog.regions.is_empty() {
        return Err(format!("{}: no regions", path.display()));
    }
    // The oscillators' tables are built here, not when a note first plays.
    for r in &prog.regions {
        let _ = dsp::Wavetable::of(r.source);
    }
    Ok(prog)
}

/// The device's parameters: the file's controllers, 0..127.
pub(crate) fn params(prog: &Program) -> Vec<ParamInfo> {
    prog.controls
        .iter()
        .map(|c| ParamInfo {
            id: leak(&format!("cc{}", c.cc)),
            name: leak(&c.label),
            min: 0.0,
            max: 127.0,
            default: (c.default * 127.0).round(),
            unit: Unit::None,
            taper: Taper::Linear,
            choices: &[],
        })
        .collect()
}

/// The sample files an instrument plays.
pub(crate) fn files(prog: &Program) -> Vec<&Path> {
    prog.files.iter().map(|f| f.path.as_path()).collect()
}

/// A new instrument playing `prog`.
pub(crate) fn instrument(info: &'static PluginInfo, prog: Arc<Program>) -> Box<dyn Plugin> {
    // Four frames past the head serve the cubic interpolation.
    let files = prog
        .files
        .iter()
        .map(|f| disk::file(&f.path, f.max_offset.saturating_add(disk::HEAD), prog.ram_based, f.loops))
        .collect();
    let pool = disk::Pool::new(files, synth::SLOTS, Vec::new());
    Box::new(SfzSampler::new(info, prog, pool))
}

#[cfg(test)]
mod tests;
