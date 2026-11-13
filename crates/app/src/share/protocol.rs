//! What a remote sees and may do, as JSON. Reference: `docs/reference/share.md`.

use crate::{App, Snap, first_patch};
use backline_model::{BlockKind, bar_len, flatten};
use serde_json::{Value, json};
use std::time::Duration;

/// Bumped when a remote built for the old messages would misread the new ones.
pub const VERSION: u32 = 1;

/// The show: setlist, the song the transport plays, its bars, scenes and patch changes.
/// It changes when the musician edits or cues; remotes get it again whenever it does.
pub fn show(app: &App) -> Value {
    let songs: Vec<Value> = app
        .setlist_songs()
        .iter()
        .map(|name| {
            let song = app.project.songs.get(name);
            json!({
                "name": name,
                "secs": app.song_seconds(name),
                "bpm": song.map(|s| s.tempo_map(None).map_or(120.0, |t| t.bpm_at(0.0))),
                "first": song.and_then(first_patch),
                "problem": app.song_problem(name),
            })
        })
        .collect();
    let scene = app.ui.scene.as_deref();
    let song = app.ui.song.as_ref().and_then(|s| app.project.songs.get(s));
    let len = song.map_or(0.0, |s| s.len(scene)).max(1.0);
    let tempo = song.and_then(|s| s.tempo_map(scene).ok()).unwrap_or_default();
    let flat = song.and_then(|s| flatten(s, scene).ok()).unwrap_or_default();
    let patches: Vec<Value> = flat
        .iter()
        .filter_map(|f| match &f.kind {
            BlockKind::Preset(p) => Some(json!([f.at, p.input, p.name])),
            _ => None,
        })
        .collect();
    // Runs of equal bars: [first beat, beats per bar, beat unit, bars, number of the first bar].
    // `times`: the seconds at which each bar starts, then at which the song ends. With them a
    // remote that lost its connection keeps following the song, tempo changes included.
    let mut bars: Vec<(f64, [u8; 2], u32, i64)> = Vec::new();
    let mut times: Vec<f64> = Vec::new();
    let mut start = 0.0;
    for _ in 0..10_000 {
        if start >= len - 1e-9 {
            break;
        }
        let sig = tempo.sig_at(start + 1e-9);
        match bars.last_mut() {
            Some(run) if run.1 == sig => run.2 += 1,
            _ => bars.push((start, sig, 1, tempo.bar_beat(start + 1e-9).0)),
        }
        times.push(tempo.seconds_at(start));
        start += bar_len(sig);
    }
    times.push(tempo.seconds_at(len));
    let bars: Vec<Value> = bars.iter().map(|(at, sig, n, bar)| json!([at, sig[0], sig[1], n, bar])).collect();
    let scenes = if scene.is_none() { song.map(|s| s.scene_blocks()).unwrap_or_default() } else { Vec::new() };
    json!({
        "t": "show",
        "project": app.project.name(),
        "setlist": app.ui.setlist,
        "songs": songs,
        "song": app.ui.song,
        "len": len,
        "bars": bars,
        "times": times,
        "scenes": scenes,
        "patches": patches,
        "any": backline_model::ALL_INPUTS,
    })
}

/// The transport, right now. Remotes move the playhead on their own between two of these.
#[derive(Debug, Clone, PartialEq)]
pub struct Now {
    pub playing: bool,
    pub beat: f64,
    pub bpm: f64,
    pub sig: [u8; 2],
    /// Seconds into the song.
    pub secs: f64,
    /// The jump waiting for its moment: (to, at) in beats.
    pub jump: Option<(f64, f64)>,
    /// Input bus → the patch playing on it.
    pub live: Vec<(String, String)>,
}

impl Now {
    pub fn read(app: &App) -> Now {
        let sh = app.engine.shared();
        let beat = sh.beat();
        let song = app.ui.song.as_ref().and_then(|s| app.project.songs.get(s));
        let tempo = song.and_then(|s| s.tempo_map(app.ui.scene.as_deref()).ok()).unwrap_or_default();
        Now {
            playing: sh.playing.load(std::sync::atomic::Ordering::Relaxed),
            beat,
            bpm: sh.bpm(),
            sig: sh.sig(),
            secs: tempo.seconds_at(beat),
            jump: sh.jump(),
            live: app.engine.live(),
        }
    }

    /// Where a remote that got `self` `ago` thinks the playhead is.
    fn guess(&self, ago: Duration) -> f64 {
        if self.playing { self.beat + ago.as_secs_f64() * self.bpm / 60.0 } else { self.beat }
    }

    /// Whether a remote that got `self` `ago` shows something else than `new`.
    pub fn stale(&self, new: &Now, ago: Duration) -> bool {
        (self.playing, self.sig, &self.jump, &self.live) != (new.playing, new.sig, &new.jump, &new.live)
            || (self.bpm - new.bpm).abs() > 0.05
            || (self.guess(ago) - new.beat).abs() > 0.03
    }

    pub fn json(&self) -> Value {
        json!({
            "t": "now",
            "playing": self.playing,
            "beat": self.beat,
            "bpm": self.bpm,
            "sig": self.sig,
            "secs": self.secs,
            "jump": self.jump,
            "live": self.live,
        })
    }
}

/// Does what a remote asked (a `do` message). `false`: not something a remote may ask.
pub fn run(app: &mut App, cmd: &Value) -> bool {
    match cmd.get("cmd").and_then(Value::as_str).unwrap_or_default() {
        "play" => app.engine.play(),
        "pause" => app.engine.stop(),
        "restart" => app.engine.seek(0.0),
        "cancel" => app.engine.cancel_jump(),
        "panic" => app.engine.panic(),
        "cue" => {
            let Some(song) = cmd.get("song").and_then(Value::as_str) else { return false };
            if !app.project.songs.contains_key(song) {
                return false;
            }
            app.cue(Some(song), None);
        }
        "jump" => {
            let Some(beat) = cmd.get("beat").and_then(Value::as_f64).filter(|b| b.is_finite()) else { return false };
            let snap: Snap = cmd.get("snap").cloned().and_then(|s| serde_json::from_value(s).ok()).unwrap_or_default();
            let scene = app.ui.scene.as_deref();
            let Some(song) = app.ui.song.as_ref().and_then(|s| app.project.songs.get(s)) else { return false };
            let tempo = song.tempo_map(scene).unwrap_or_default();
            let scenes = if scene.is_none() { song.scene_blocks() } else { Vec::new() };
            let to = snap.floor(beat.clamp(0.0, song.len(scene)), &tempo, &scenes);
            app.jump(to, snap);
        }
        _ => return false,
    }
    true
}
