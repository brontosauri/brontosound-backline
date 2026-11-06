//! Projects from before clips named patches. `audio-players/` and `midi-players/` turn into patches
//! as their songs load; the folders go with the next save.

use crate::project::list;
use crate::{MASTER, Preset, Slot, SlotKind, unique_name};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

#[derive(Default, Deserialize)]
#[serde(default)]
struct Player {
    volume_db: f32,
    output: Option<String>,
    chain: Vec<Slot>,
    instrument: Option<String>,
}

/// The players of a project, read once.
#[derive(Default)]
pub(crate) struct Players {
    audio: BTreeMap<String, Player>,
    midi: BTreeMap<String, Player>,
    /// What each became: (is MIDI, player) → patch.
    made: BTreeMap<(bool, String), Option<String>>,
}

const AUDIO: &str = "audio-players";
const MIDI: &str = "midi-players";

impl Players {
    pub(crate) fn read(root: &Path, errors: &mut Vec<(String, String)>) -> Self {
        let mut folder = |dir: &str| {
            let mut out = BTreeMap::new();
            for f in list(&root.join(dir)) {
                let rel = format!("{dir}/{f}");
                let parsed = fs::read_to_string(root.join(&rel))
                    .map_err(|e| e.to_string())
                    .and_then(|j| serde_json::from_str(&j).map_err(|e| e.to_string()));
                match parsed {
                    Ok(p) => _ = out.insert(f.trim_end_matches(".json").to_string(), p),
                    Err(e) => errors.push((rel, e)),
                }
            }
            out
        };
        Players { audio: folder(AUDIO), midi: folder(MIDI), made: BTreeMap::new() }
    }

    /// The patch a player becomes, added to `presets` the first time a clip needs it.
    fn patch(&mut self, midi: bool, name: &str, presets: &mut BTreeMap<String, Preset>) -> Option<String> {
        if let Some(made) = self.made.get(&(midi, name.to_string())) {
            return made.clone();
        }
        let p = if midi { self.midi.get(name) } else { self.audio.get(name) };
        let made = p.and_then(|p| {
            if let (Some(i), true, true) = (&p.instrument, p.chain.is_empty(), p.volume_db == 0.0) {
                return Some(i.clone());
            }
            if p.chain.is_empty() && p.instrument.is_none() {
                return None;
            }
            let lone_limiter = matches!(p.chain.as_slice(),
                [Slot { kind: SlotKind::Device { plugin, .. }, .. }] if plugin == "maximizer");
            let base = if lone_limiter { "Limiter" } else { name };
            let new = unique_name(base, |n| presets.contains_key(n));
            let mut chain = p.chain.clone();
            if let Some(i) = &p.instrument {
                chain.push(Slot {
                    id: "instrument".into(),
                    bypass: false,
                    kind: SlotKind::Preset { preset: i.clone() },
                });
            }
            presets.insert(new.clone(), Preset { chain, volume_db: p.volume_db, ..Default::default() });
            Some(new)
        });
        self.made.insert((midi, name.to_string()), made.clone());
        made
    }

    /// Rewrites the clips of a timeline's JSON from players to patches and outputs.
    pub(crate) fn fix(&mut self, text: &str, presets: &mut BTreeMap<String, Preset>) -> String {
        if !text.contains("\"player\"") {
            return text.to_string();
        }
        let Ok(mut doc) = serde_json::from_str::<Value>(text) else { return text.to_string() };
        let blocks = doc.get_mut("blocks").and_then(Value::as_array_mut);
        for b in blocks.into_iter().flatten() {
            for (key, midi) in [("audio", false), ("midi", true)] {
                let Some(clip) = b.get_mut(key).and_then(Value::as_object_mut) else { continue };
                let Some(name) = clip.remove("player").and_then(|v| v.as_str().map(String::from)) else { continue };
                if let Some(patch) = self.patch(midi, &name, presets) {
                    clip.insert("patch".into(), json!(patch));
                }
                let p = if midi { self.midi.get(&name) } else { self.audio.get(&name) };
                clip.insert("output".into(), json!(p.and_then(|p| p.output.clone()).unwrap_or(MASTER.into())));
            }
        }
        serde_json::to_string(&doc).unwrap_or_else(|_| text.to_string())
    }
}

/// Removes the player folders, once the songs are saved without them.
pub(crate) fn remove_players(root: &Path, keep: &BTreeSet<String>) {
    for dir in [AUDIO, MIDI] {
        for f in list(&root.join(dir)) {
            if !keep.contains(&format!("{dir}/{f}")) {
                let _ = fs::remove_file(root.join(dir).join(f));
            }
        }
        let _ = fs::remove_dir(root.join(dir));
    }
}

#[cfg(test)]
mod tests {
    use crate::{BlockKind, Project};
    use std::fs;

    #[test]
    fn players_turn_into_patches() {
        let dir = std::env::temp_dir().join(format!("backline-migrate-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        for d in ["audio-players", "midi-players", "presets", "songs/Old"] {
            fs::create_dir_all(dir.join(d)).unwrap();
        }
        fs::write(dir.join("presets/Kit.json"), r#"{"chain":[{"id":"k","plugin":"kit808"}]}"#).unwrap();
        fs::write(
            dir.join("audio-players/Default.json"),
            r#"{"output":"Master","chain":[{"id":"l","plugin":"maximizer"}]}"#,
        )
        .unwrap();
        fs::write(dir.join("midi-players/808.json"), r#"{"instrument":"Kit","output":"In-ear"}"#).unwrap();
        fs::write(dir.join("midi-players/Default.json"), r#"{"output":"MIDI Out"}"#).unwrap();
        fs::write(
            dir.join("songs/Old/song.json"),
            r#"{"blocks":[
                {"row":0,"at":0,"len":4,"audio":{"file":"a.wav","player":"Default"}},
                {"row":1,"at":0,"len":4,"midi":{"file":"b.mid","player":"808"}},
                {"row":2,"at":0,"len":4,"midi":{"file":"c.mid","player":"Default"}}
            ]}"#,
        )
        .unwrap();
        let (p, errors) = Project::load(&dir).unwrap();
        assert!(errors.is_empty(), "{errors:?}");
        assert!(p.presets.contains_key("Limiter"));
        let blocks = &p.songs.get("Old").unwrap().main.blocks;
        let [a, b, c] = blocks.as_slice() else { panic!("{blocks:?}") };
        assert!(
            matches!(&a.kind, BlockKind::Audio(x) if x.patch.as_deref() == Some("Limiter") && x.output == "Master")
        );
        assert!(matches!(&b.kind, BlockKind::Midi(x) if x.patch.as_deref() == Some("Kit") && x.output == "In-ear"));
        assert!(matches!(&c.kind, BlockKind::Midi(x) if x.patch.is_none() && x.output == "MIDI Out"));
        p.save(&Default::default()).unwrap();
        assert!(!dir.join("audio-players").exists() && !dir.join("midi-players").exists());
        let (again, _) = Project::load(&dir).unwrap();
        assert_eq!(again, p);
        fs::remove_dir_all(&dir).unwrap();
    }
}
