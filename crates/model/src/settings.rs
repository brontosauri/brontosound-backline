//! Machine settings: how this computer's hardware maps to the names a project uses.
//! Projects name buses and surfaces; settings bind them to ports and channels, so one project
//! runs on the home, studio and stage rigs.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub last_project: Option<PathBuf>,
    pub audio: AudioSettings,
    /// Audio output buses.
    pub outputs: Vec<AudioBus>,
    /// Audio input buses (for presets that process audio, e.g. a vocal chain).
    pub audio_inputs: Vec<AudioBus>,
    /// MIDI input buses.
    pub inputs: Vec<MidiBus>,
    pub midi_outputs: Vec<MidiOut>,
    /// Physical controllers mapped onto virtual surfaces.
    pub controllers: Vec<Controller>,
    /// Extra folders to scan for CLAP/VST3 plugins.
    pub plugin_folders: Vec<PathBuf>,
    /// Folders shown in the browser (e.g. other projects).
    pub library_folders: Vec<PathBuf>,
    /// Port of the MCP HTTP endpoint of the running app; `None` disables it.
    pub mcp_port: Option<u16>,
    /// The Live page, shared with phones and tablets.
    pub share: Share,
    /// Light colors on the work screens; Stage mode stays dark.
    pub light: bool,
}

/// Sharing the Live page with remotes: browsers on phones and tablets that show it and drive it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Share {
    pub on: bool,
    /// Port of the page on this network.
    pub port: u16,
    /// What a remote types to get in; made when sharing first turns on.
    pub pin: String,
    /// The band's Brontosound, once linked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<Link>,
    /// Through Brontosound the PIN lets anyone in; else band members only.
    pub public: bool,
}

impl Default for Share {
    fn default() -> Self {
        Self { on: false, port: 7707, pin: String::new(), link: None, public: false }
    }
}

/// A Brontosound server and the token it gave this computer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Link {
    /// `https://band.example`
    pub url: String,
    pub token: String,
}

impl Link {
    /// `band.example`
    pub fn host(&self) -> &str {
        self.url.split_once("://").map_or(self.url.as_str(), |x| x.1)
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            last_project: None,
            audio: AudioSettings::default(),
            outputs: vec![AudioBus { name: crate::MASTER.into(), channels: vec![0, 1] }],
            audio_inputs: Vec::new(),
            inputs: Vec::new(),
            midi_outputs: Vec::new(),
            controllers: Vec::new(),
            plugin_folders: Vec::new(),
            library_folders: Vec::new(),
            mcp_port: Some(7700),
            share: Share::default(),
            light: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioSettings {
    /// Audio system (ALSA, JACK, CoreAudio, WASAPI, ...); `None` is the platform default.
    pub host: Option<String>,
    pub output: Option<String>,
    pub input: Option<String>,
    pub sample_rate: Option<u32>,
    /// Buffer size in frames.
    pub buffer: Option<u32>,
}

/// Named group of device channels (0-based).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioBus {
    pub name: String,
    pub channels: Vec<u16>,
}

/// Named group of MIDI sources.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct MidiBus {
    pub name: String,
    pub sources: Vec<MidiSource>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct MidiSource {
    /// Port name, or a part of it.
    pub port: String,
    /// Only this channel (1-16).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<u8>,
}

impl MidiSource {
    pub fn matches(&self, port: &str, channel: u8) -> bool {
        !self.port.is_empty() && port.contains(&self.port) && self.channel.is_none_or(|c| c == channel + 1)
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct MidiOut {
    pub name: String,
    pub port: String,
}

/// A physical controller (by port name) and how its controls map onto a virtual surface.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Controller {
    pub port: String,
    pub surface: String,
    /// Virtual element id → the MIDI message that moves it.
    pub map: BTreeMap<String, MidiCtl>,
}

/// A control change (`note: false`) or a note (`note: true`) on a channel (1-16).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MidiCtl {
    pub channel: u8,
    pub number: u8,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub note: bool,
}

impl Settings {
    pub fn output(&self, name: &str) -> Option<&AudioBus> {
        self.outputs.iter().find(|b| b.name == name)
    }

    pub fn input(&self, name: &str) -> Option<&MidiBus> {
        self.inputs.iter().find(|b| b.name == name)
    }

    pub fn audio_input(&self, name: &str) -> Option<&AudioBus> {
        self.audio_inputs.iter().find(|b| b.name == name)
    }

    pub fn midi_output(&self, name: &str) -> Option<&MidiOut> {
        self.midi_outputs.iter().find(|b| b.name == name)
    }

    /// Whether MIDI from `port` on `channel` (0-based) reaches input bus `bus`.
    pub fn bus_hears(&self, bus: &str, port: &str, channel: u8) -> bool {
        bus == crate::ALL_INPUTS || self.input(bus).is_some_and(|b| b.sources.iter().any(|s| s.matches(port, channel)))
    }
}
