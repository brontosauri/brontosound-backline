//! Decent Sampler instruments (`.dspreset`), played as Decent Sampler 1.40 plays them
//! (`docs/instruments/decent-sampler.md`). Everything that decides how a preset sounds is in this module.
//!
//! Presets inside `.dslibrary` files (zip archives) have the archive in their path:
//! `ds:Organ.dslibrary/Organ/Organ.dspreset`. The preset's UI controls (knobs, buttons, menus)
//! are the device's parameters. Its effects play too: they are part of how the library sounds.

mod conv;
mod format;
mod fx;
mod osc;
mod synth;

pub(crate) use format::Program;
pub use synth::DecentSampler;

use super::{archive, disk, leak};
use soundcraft_dsp::{ParamInfo, Plugin, PluginInfo, Taper, Unit};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Prefix of every Decent Sampler device id.
pub const ID_PREFIX: &str = "ds:";

/// Reads and parses the preset at `path` (a file, or an entry of an archive).
pub(crate) fn load(path: &Path) -> Result<Program, String> {
    let xml = archive::read(path, format::MAX_FILE).map_err(|e| format!("{}: {e}", path.display()))?;
    let dir = path.parent().unwrap_or(Path::new("."));
    format::parse(&String::from_utf8_lossy(&xml), dir)
}

/// The device's parameters: the preset's controls.
pub(crate) fn params(prog: &Program) -> Vec<ParamInfo> {
    prog.controls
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
        .collect()
}

/// The files a preset plays: samples, then impulse responses.
pub(crate) fn files(prog: &Program) -> Vec<&Path> {
    prog.files.iter().map(|f| f.path.as_path()).chain(prog.irs.iter().map(PathBuf::as_path)).collect()
}

/// A new instrument playing `prog`.
pub(crate) fn instrument(info: &'static PluginInfo, prog: Arc<Program>) -> Box<dyn Plugin> {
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
    let irs: Vec<Arc<conv::IrSlot>> = (0..convolutions).map(|_| Arc::new(conv::IrSlot::default())).collect();
    let tended = irs.iter().map(|s| Arc::clone(s) as Arc<dyn disk::Tend>).collect();
    let pool = disk::Pool::new(files, synth::SLOTS, tended);
    Box::new(DecentSampler::new(info, prog, pool, irs))
}

#[cfg(test)]
mod tests;
