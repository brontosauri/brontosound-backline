//! Decoded clips, cached by path.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Planar audio at its own sample rate.
pub struct AudioClip {
    pub sample_rate: f64,
    pub channels: Vec<Vec<f32>>,
}

impl AudioClip {
    pub fn frames(&self) -> usize {
        self.channels.iter().map(Vec::len).min().unwrap_or(0)
    }
    pub fn seconds(&self) -> f64 {
        self.frames() as f64 / self.sample_rate.max(1.0)
    }
    /// Linear-interpolated sample of `ch` at fractional frame `pos` (mono clips feed both sides).
    pub(crate) fn at(&self, ch: usize, pos: f64) -> f32 {
        let Some(c) = self.channels.get(ch).or_else(|| self.channels.first()) else { return 0.0 };
        let i = pos.floor();
        let frac = (pos - i) as f32;
        let i = i as usize;
        let a = c.get(i).copied().unwrap_or(0.0);
        let b = c.get(i + 1).copied().unwrap_or(0.0);
        a + (b - a) * frac
    }
}

/// MIDI events in beats, sorted.
pub struct MidiClip {
    pub events: Vec<(f64, [u8; 3])>,
    /// End of the last event, in beats.
    pub beats: f64,
}

impl MidiClip {
    /// `base` (controllers and all) with its notes replaced by `notes`.
    pub fn with_notes(base: Option<&MidiClip>, notes: &[backline_model::Note]) -> MidiClip {
        let is_note = |m: &[u8; 3]| matches!(m[0] & 0xF0, 0x80 | 0x90);
        let mut events: Vec<(f64, [u8; 3])> =
            base.map(|c| c.events.iter().filter(|e| !is_note(&e.1)).copied().collect()).unwrap_or_default();
        for n in notes {
            let ch = n.channel & 15;
            events.push((n.start, [0x90 | ch, n.pitch & 127, n.velocity.clamp(1, 127)]));
            events.push((n.start + n.len, [0x80 | ch, n.pitch & 127, 0]));
        }
        sort(&mut events);
        let beats = events.last().map_or(0.0, |e| e.0);
        MidiClip { events, beats }
    }
}

/// Note-offs before note-ons at the same time.
fn sort(events: &mut [(f64, [u8; 3])]) {
    events.sort_by(|a, b| a.0.total_cmp(&b.0).then((a.1[0] & 0xF0 == 0x90).cmp(&(b.1[0] & 0xF0 == 0x90))));
}

/// Biggest audio file we decode, in bytes.
const MAX_FILE: u64 = 1 << 30;

fn read(path: &Path) -> Result<Vec<u8>, String> {
    let len = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?.len();
    if len > MAX_FILE {
        return Err(format!("{}: file too large", path.display()));
    }
    std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))
}

pub fn load_audio(path: &Path) -> Result<AudioClip, String> {
    let bytes = read(path)?;
    let ext = path.extension().and_then(|e| e.to_str());
    let (_, buf) = soundcraft_audio_io::decode(&bytes, ext).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(AudioClip { sample_rate: f64::from(buf.sample_rate.max(1)), channels: buf.channels })
}

pub fn load_midi(path: &Path) -> Result<MidiClip, String> {
    let bytes = read(path)?;
    let smf = soundcraft_midi::read_smf(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    let ppq = f64::from(soundcraft_midi::PPQ);
    let mut events = Vec::new();
    for track in &smf.tracks {
        for n in &track.sequence.notes {
            let ch = n.channel & 15;
            events.push((n.start as f64 / ppq, [0x90 | ch, n.pitch & 127, n.velocity.clamp(1, 127)]));
            events.push((n.end() as f64 / ppq, [0x80 | ch, n.pitch & 127, 0]));
        }
        for c in &track.sequence.ctrls {
            use soundcraft_midi::CtrlKind;
            let ch = c.channel & 15;
            let v7 = c.value.clamp(0, 127) as u8;
            let msg = match c.kind {
                CtrlKind::Cc(n) => [0xB0 | ch, n & 127, v7],
                CtrlKind::Program => [0xC0 | ch, v7, 0],
                CtrlKind::ChannelPressure => [0xD0 | ch, v7, 0],
                CtrlKind::PolyPressure(n) => [0xA0 | ch, n & 127, v7],
                CtrlKind::PitchBend => {
                    let v = (c.value + 8192).clamp(0, 16383) as u16;
                    [0xE0 | ch, (v & 127) as u8, (v >> 7) as u8]
                }
            };
            events.push((c.tick as f64 / ppq, msg));
        }
    }
    sort(&mut events);
    let beats = events.last().map_or(0.0, |e| e.0);
    Ok(MidiClip { events, beats })
}

/// Attacks in a clip, in seconds, in order.
pub fn transients(clip: &AudioClip) -> Vec<f64> {
    let hits = soundcraft_dsp::offline::detect_transients(&clip.channels, clip.sample_rate as f32, 0.5);
    hits.into_iter().map(|h| h as f64 / clip.sample_rate.max(1.0)).collect()
}

/// Clips by absolute path; failures are cached too until [`Clips::forget`].
#[derive(Default)]
pub struct Clips {
    audio: HashMap<PathBuf, Result<Arc<AudioClip>, String>>,
    midi: HashMap<PathBuf, Result<Arc<MidiClip>, String>>,
}

impl Clips {
    pub fn audio(&mut self, path: &Path) -> Result<Arc<AudioClip>, String> {
        self.audio.entry(path.to_path_buf()).or_insert_with(|| load_audio(path).map(Arc::new)).clone()
    }

    pub fn midi(&mut self, path: &Path) -> Result<Arc<MidiClip>, String> {
        self.midi.entry(path.to_path_buf()).or_insert_with(|| load_midi(path).map(Arc::new)).clone()
    }

    /// Drops cached results (files may have changed on disk).
    pub fn forget(&mut self) {
        self.audio.clear();
        self.midi.clear();
    }
}
