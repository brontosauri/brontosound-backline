//! Everything that can sit in a chain, behind one registry:
//! - instruments (MIDI in, audio out), audio effects (audio in, audio out): [`Plugin`]
//! - MIDI effects (MIDI in, MIDI out): [`MidiFx`]
//!
//! Sources: our built-ins (Mono Synth, 808 Kit, Stage Piano, MIDI effects), Soundcraft's
//! built-ins (`soundcraft-dsp`), Decent Sampler presets (`ds:` ids, played by our own
//! [`decent`] instrument), and external plugins through Soundcraft's hosts: CLAP (`clap:` ids,
//! every desktop platform), VST3 (`vst3:`, every desktop platform) and Audio Units (`au:`,
//! macOS). On the web only built-ins exist.

mod common;
pub mod decent;
mod kit808;
mod midi_fx;
mod mono_synth;
mod piano;

pub use common::{MidiEvent, sort_events};
pub use midi_fx::{MAX_EVENTS, MidiFx};
pub use soundcraft_dsp::{ParamInfo, Plugin, PluginEditor, PluginInfo, PluginStateReader, Taper, Transport, Unit};

use serde::Serialize;
use std::path::PathBuf;

/// What a device takes and gives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// MIDI in, audio out.
    Instrument,
    /// MIDI in, MIDI out.
    MidiEffect,
    /// Audio in, audio out.
    AudioEffect,
}

/// A device the browser can offer.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub kind: Kind,
    /// "Built-in", "CLAP", "VST3" or "AU".
    pub format: &'static str,
    pub vendor: String,
}

/// A live device instance.
pub enum Device {
    Audio(Box<dyn Plugin>),
    Midi(Box<dyn MidiFx>),
}

static OURS: [&PluginInfo; 3] = [&mono_synth::INFO, &kit808::INFO, &piano::INFO];
/// Soundcraft built-ins that make no sense on stage.
const HIDDEN: &[&str] = &["signal_generator", "time_shift", "dither", "invert", "dc_offset_removal"];

fn builtin_info(id: &str) -> Option<&'static PluginInfo> {
    OURS.iter().chain(midi_fx::INFOS.iter()).copied().find(|i| i.id == id).or_else(|| soundcraft_dsp::plugin_info(id))
}

fn entry(info: &PluginInfo, kind: Kind) -> Entry {
    Entry { id: info.id.into(), name: info.name.into(), kind, format: "Built-in", vendor: String::new() }
}

/// Built-in devices: instruments, MIDI effects, audio effects.
pub fn builtins() -> Vec<Entry> {
    let sc = soundcraft_dsp::plugins().iter().filter(|i| !HIDDEN.contains(&i.id));
    let mut out: Vec<Entry> = OURS.iter().map(|i| entry(i, Kind::Instrument)).collect();
    out.extend(sc.clone().filter(|i| i.is_instrument).map(|i| entry(i, Kind::Instrument)));
    out.extend(midi_fx::INFOS.iter().map(|i| entry(i, Kind::MidiEffect)));
    out.extend(sc.filter(|i| !i.is_instrument).map(|i| entry(i, Kind::AudioEffect)));
    out
}

fn kind_of(is_instrument: bool) -> Kind {
    if is_instrument { Kind::Instrument } else { Kind::AudioEffect }
}

/// Plug-ins found on this machine by the last scan (none until [`scan`] ran). Decent Sampler
/// presets are files: [`decent::entries`].
pub fn external() -> Vec<Entry> {
    let mut out = Vec::new();
    for d in soundcraft_clap_host::cached().unwrap_or_default() {
        out.push(Entry { id: d.id, name: d.name, kind: kind_of(d.is_instrument), format: "CLAP", vendor: d.vendor });
    }
    for d in soundcraft_vst3_host::cached().unwrap_or_default() {
        out.push(Entry { id: d.id, name: d.name, kind: kind_of(d.is_instrument), format: "VST3", vendor: d.vendor });
    }
    if cfg!(target_os = "macos") {
        for d in soundcraft_au_host::scan() {
            out.push(Entry { id: d.id, name: d.name, kind: kind_of(d.is_instrument), format: "AU", vendor: d.vendor });
        }
    }
    out
}

/// Scans the standard plugin folders plus `extra`. Slow (loads every binary): run it off the
/// UI thread.
pub fn scan(extra: &[PathBuf]) -> Vec<Entry> {
    decent::rescan();
    soundcraft_clap_host::rescan();
    soundcraft_vst3_host::rescan();
    for dir in extra {
        soundcraft_clap_host::add_search_dir(dir);
        soundcraft_vst3_host::add_search_dir(dir);
    }
    external()
}

/// What a device id names, for showing it: a Decent Sampler preset or a plug-in found here.
pub fn entry_of(id: &str) -> Option<Entry> {
    if id.starts_with(decent::ID_PREFIX) {
        return decent::entry_of(id);
    }
    external().into_iter().find(|e| e.id == id)
}

pub fn is_external(id: &str) -> bool {
    id.starts_with(soundcraft_clap_host::ID_PREFIX)
        || id.starts_with(soundcraft_vst3_host::ID_PREFIX)
        || id.starts_with(soundcraft_au_host::ID_PREFIX)
}

/// The kind of a device, without instantiating external plugins.
pub fn kind(id: &str) -> Option<Kind> {
    if id.starts_with(decent::ID_PREFIX) {
        return decent::resolve(id).map(|_| Kind::Instrument);
    }
    if midi_fx::INFOS.iter().any(|i| i.id == id) {
        return Some(Kind::MidiEffect);
    }
    if let Some(i) = builtin_info(id) {
        return Some(kind_of(i.is_instrument));
    }
    external().into_iter().find(|e| e.id == id).map(|e| e.kind)
}

/// Name and parameters. External plugins are instantiated once the first time.
pub fn info(id: &str) -> Option<&'static PluginInfo> {
    if id.starts_with(decent::ID_PREFIX) {
        return decent::info(id);
    }
    builtin_info(id)
        .or_else(|| soundcraft_clap_host::plugin_info(id))
        .or_else(|| soundcraft_vst3_host::plugin_info(id))
        .or_else(|| soundcraft_au_host::plugin_info(id))
}

/// A new instance, prepared for `sample_rate`, `max_block` frames and `channels`.
pub fn create(id: &str, sample_rate: f32, max_block: usize, channels: usize) -> Result<Device, String> {
    if let Some(mut fx) = midi_fx::create(id) {
        fx.prepare(sample_rate);
        return Ok(Device::Midi(fx));
    }
    let plugin: Option<Box<dyn Plugin>> = match id {
        _ if id.starts_with(decent::ID_PREFIX) => Some(decent::create(id)?),
        "mono_synth" => Some(Box::new(mono_synth::MonoSynth::new())),
        "kit808" => Some(Box::new(kit808::Kit808::new())),
        "stage_piano" => Some(Box::new(piano::StagePiano::new())),
        _ => soundcraft_dsp::create(id),
    };
    let mut plugin = match plugin {
        Some(p) => p,
        None if id.starts_with(soundcraft_clap_host::ID_PREFIX) => {
            soundcraft_clap_host::instantiate(id).map_err(|e| e.to_string())?
        }
        None if id.starts_with(soundcraft_vst3_host::ID_PREFIX) => {
            soundcraft_vst3_host::instantiate(id).map_err(|e| e.to_string())?
        }
        None if id.starts_with(soundcraft_au_host::ID_PREFIX) => {
            soundcraft_au_host::instantiate(id).map_err(|e| e.to_string())?
        }
        None => return Err(format!("unknown device `{id}`")),
    };
    plugin.prepare(sample_rate, max_block, channels);
    Ok(Device::Audio(plugin))
}

/// Unloads plugin binaries. Call on the main thread once instances are dropped, before exit.
pub fn shutdown() {
    soundcraft_vst3_host::shutdown();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(id: &str, notes: &[u8]) -> f32 {
        let Ok(Device::Audio(mut p)) = create(id, 48_000.0, 512, 2) else { panic!("{id}") };
        for (i, n) in notes.iter().enumerate() {
            p.note_on(i * 10, *n, 110);
        }
        let mut io = vec![vec![0.0f32; 512]; 2];
        let mut peak = 0.0f32;
        for _ in 0..40 {
            p.process(&mut io, 512);
            peak = io.iter().flatten().fold(peak, |m, x| {
                assert!(x.is_finite(), "{id} produced {x}");
                m.max(x.abs())
            });
        }
        peak
    }

    #[test]
    fn our_instruments_make_bounded_sound() {
        for (id, notes) in [
            ("mono_synth", &[48u8][..]),
            ("stage_piano", &[36, 60, 64, 67, 96]),
            ("kit808", &[36, 38, 39, 42, 46, 49, 56]),
        ] {
            let peak = render(id, notes);
            assert!(peak > 0.01 && peak < 4.0, "{id}: peak {peak}");
        }
    }

    #[test]
    fn instruments_survive_hostile_params() {
        for id in ["mono_synth", "stage_piano", "kit808"] {
            let Ok(Device::Audio(mut p)) = create(id, 48_000.0, 64, 2) else { panic!() };
            for info in p.info().params {
                for v in [f32::NAN, f32::INFINITY, -1.0e9, 1.0e9] {
                    p.set_param(info.id, v);
                }
            }
            p.note_on(0, 60, 127);
            let mut io = vec![vec![0.0f32; 64]; 2];
            p.process(&mut io, 64);
            assert!(io.iter().flatten().all(|x| x.is_finite()), "{id}");
        }
    }

    #[test]
    fn registry_knows_kinds() {
        assert_eq!(kind("stage_piano"), Some(Kind::Instrument));
        assert_eq!(kind("arpeggiator"), Some(Kind::MidiEffect));
        assert_eq!(kind("maximizer"), Some(Kind::AudioEffect));
        assert!(builtins().iter().all(|e| kind(&e.id) == Some(e.kind)));
    }
}
