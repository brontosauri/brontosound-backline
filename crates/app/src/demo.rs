//! The demo project: a small band setlist that shows every feature. All audio is synthesized
//! here, so it ships no third-party material.

use backline_model::{
    AudioBlock, AudioPlayer, Block, BlockKind, Control, Curve, Layer, Meta, MidiBlock, MidiPlayer, Preset, PresetBlock,
    Project, Setlist, Slot, SlotKind, Song, Target, TempoBlock, TempoPoint, Timeline,
};
use soundcraft_midi::{Note, Sequence, Smf, SmfTrack};
use std::collections::BTreeSet;
use std::path::Path;

fn target(device: &str, param: &str, min: f32, max: f32, curve: Curve) -> Target {
    Target { device: device.into(), param: param.into(), min, max, curve }
}

fn control(name: &str, element: &str, targets: Vec<Target>) -> Control {
    Control { name: name.into(), element: Some(element.into()), targets }
}

fn preset(chain: Vec<Slot>, controls: Vec<Control>) -> Preset {
    Preset { chain, controls, ..Default::default() }
}

fn block(row: u32, at: f64, len: f64, kind: BlockKind) -> Block {
    Block { row, at, len, kind }
}

fn preset_block(name: &str) -> BlockKind {
    BlockKind::Preset(PresetBlock { name: name.into(), ..Default::default() })
}

fn tempo(points: &[(f64, f64, [u8; 2])]) -> BlockKind {
    BlockKind::Tempo(TempoBlock {
        points: points.iter().map(|&(at, bpm, sig)| TempoPoint { at, bpm, sig, curve: Curve::Linear }).collect(),
    })
}

fn midi(file: &str, player: &str) -> BlockKind {
    BlockKind::Midi(MidiBlock { file: file.into(), player: player.into(), looped: true, ..Default::default() })
}

pub fn project(root: &Path) -> Project {
    let mut p = Project::new(root.to_path_buf());
    p.meta = Meta { default_setlist: Some("Tonight".into()) };

    let pad = preset(
        vec![
            Slot::device("synth", "subtractive_synth").with_params(&[
                ("osc2_detune", 12.0),
                ("cutoff", 1400.0),
                ("resonance", 25.0),
                ("amp_attack", 400.0),
                ("amp_release", 1500.0),
                ("filter_env_amount", 15.0),
            ]),
            Slot::device("chorus", "chorus"),
            Slot::device("reverb", "plate_reverb").with_params(&[("mix", 35.0), ("decay", 4.0)]),
        ],
        vec![
            control(
                "Brightness",
                "K1",
                vec![
                    target("synth", "cutoff", 300.0, 8000.0, Curve::Exponential),
                    target("synth", "resonance", 10.0, 45.0, Curve::Linear),
                ],
            ),
            control("Space", "K2", vec![target("reverb", "mix", 0.0, 70.0, Curve::Linear)]),
        ],
    );
    p.presets.insert("Juno Pad".into(), pad);

    let piano = preset(
        vec![Slot::device("piano", "stage_piano"), Slot::device("room", "room_reverb").with_params(&[("mix", 18.0)])],
        vec![
            control("Tone", "K1", vec![target("piano", "brightness", 10.0, 90.0, Curve::Linear)]),
            control("Room", "K2", vec![target("room", "mix", 0.0, 50.0, Curve::Linear)]),
        ],
    );
    p.presets.insert("Stage Piano".into(), piano);

    let lead = preset(
        vec![
            Slot::device("mono", "mono_synth").with_params(&[("glide", 60.0), ("emphasis", 45.0)]),
            Slot::device("delay", "mod_delay").with_params(&[("time", 375.0), ("mix", 22.0)]),
        ],
        vec![
            control("Cutoff", "K1", vec![target("mono", "cutoff", 150.0, 9000.0, Curve::Exponential)]),
            control("Glide", "K2", vec![target("mono", "glide", 0.0, 400.0, Curve::Exponential)]),
            control("Echo", "F1", vec![target("delay", "mix", 0.0, 50.0, Curve::Linear)]),
        ],
    );
    p.presets.insert("Lead".into(), lead);

    let split = Slot {
        id: "split".into(),
        bypass: false,
        kind: SlotKind::Layers {
            layers: vec![
                Layer {
                    name: "Piano".into(),
                    keys: [0, 59],
                    chain: vec![Slot {
                        id: "piano".into(),
                        bypass: false,
                        kind: SlotKind::Preset { preset: "Stage Piano".into() },
                    }],
                    ..Default::default()
                },
                Layer {
                    name: "Lead".into(),
                    keys: [60, 127],
                    volume_db: -3.0,
                    chain: vec![Slot {
                        id: "lead".into(),
                        bypass: false,
                        kind: SlotKind::Preset { preset: "Lead".into() },
                    }],
                    ..Default::default()
                },
            ],
        },
    };
    p.presets.insert("Piano + Lead".into(), preset(vec![split], Vec::new()));
    p.presets.insert(
        "808 Kit".into(),
        preset(
            vec![Slot::device("kit", "kit808")],
            vec![control("Kick Decay", "K8", vec![target("kit", "kick_decay", 200.0, 2500.0, Curve::Exponential)])],
        ),
    );

    let mut limiter = AudioPlayer::default();
    limiter.chain.push(Slot::device("limiter", "maximizer").with_params(&[("threshold", -3.0), ("ceiling", -1.0)]));
    p.audio_players.insert(backline_model::DEFAULT.into(), limiter);
    p.midi_players.insert("808".into(), MidiPlayer { instrument: Some("808 Kit".into()), ..Default::default() });
    p.midi_players
        .insert(backline_model::DEFAULT.into(), MidiPlayer { output: "MIDI Out".into(), ..Default::default() });

    p.songs.insert(
        "Opening".into(),
        Song {
            main: Timeline {
                blocks: vec![
                    block(0, 0.0, 0.0, tempo(&[(0.0, 120.0, [4, 4])])),
                    block(1, 0.0, 0.0, preset_block("Juno Pad")),
                ],
                ..Default::default()
            },
            ..Default::default()
        },
    );

    let mut night = Song::default();
    let verse = Timeline {
        blocks: vec![
            block(0, 0.0, 0.0, preset_block("Piano + Lead")),
            block(1, 0.0, 16.0, midi("clips/beat.mid", "808")),
            block(2, 12.0, 4.0, BlockKind::Audio(AudioBlock { file: "clips/riser.wav".into(), ..Default::default() })),
        ],
        ..Default::default()
    };
    let chorus = Timeline {
        blocks: vec![block(0, 0.0, 0.0, preset_block("Juno Pad")), block(1, 0.0, 16.0, midi("clips/beat.mid", "808"))],
        ..Default::default()
    };
    night.scenes.insert("VERSE".into(), verse);
    night.scenes.insert("CHORUS".into(), chorus);
    night.main.blocks = vec![
        block(0, 0.0, 0.0, tempo(&[(0.0, 96.0, [4, 4])])),
        block(1, 0.0, 0.0, BlockKind::Scene("VERSE".into())),
        block(1, 16.0, 0.0, BlockKind::Scene("CHORUS".into())),
        block(1, 32.0, 0.0, BlockKind::Scene("VERSE".into())),
        block(1, 48.0, 0.0, BlockKind::Scene("CHORUS".into())),
        // Ritardando over the last two bars.
        block(0, 56.0, 0.0, tempo(&[(0.0, 96.0, [4, 4]), (8.0, 76.0, [4, 4])])),
        block(2, 64.0, 4.0, midi("clips/fill.mid", "808")),
    ];
    p.songs.insert("Night Drive".into(), night);

    p.songs.insert(
        "Ballad".into(),
        Song {
            main: Timeline {
                blocks: vec![
                    block(0, 0.0, 0.0, tempo(&[(0.0, 72.0, [3, 4])])),
                    block(1, 0.0, 0.0, preset_block("Stage Piano")),
                ],
                ..Default::default()
            },
            ..Default::default()
        },
    );
    p.setlists
        .insert("Tonight".into(), Setlist { songs: vec!["Opening".into(), "Night Drive".into(), "Ballad".into()] });
    p
}

/// Writes the demo project (documents and clips) into `root`.
pub fn write(root: &Path) -> Result<(), String> {
    let p = project(root);
    p.save(&BTreeSet::new())?;
    let clips = root.join("clips");
    std::fs::create_dir_all(&clips).map_err(|e| e.to_string())?;
    std::fs::write(clips.join("riser.wav"), riser()?).map_err(|e| e.to_string())?;
    std::fs::write(clips.join("beat.mid"), beat(false)?).map_err(|e| e.to_string())?;
    std::fs::write(clips.join("fill.mid"), beat(true)?).map_err(|e| e.to_string())?;
    Ok(())
}

/// A 2.5 s noise sweep with a rising tone.
fn riser() -> Result<Vec<u8>, String> {
    let sr = 48_000u32;
    let n = sr as usize * 5 / 2;
    let mut buf = soundcraft_audio_io::AudioBuffer::new(sr, 2, n);
    let mut seed = 1u32;
    let mut lp = [0.0f32; 2];
    let mut phase = 0.0f32;
    for i in 0..n {
        let t = i as f32 / n as f32;
        let cutoff = 0.02 + 0.5 * t * t;
        phase += (200.0 + 1800.0 * t * t) / sr as f32;
        let tone = (phase * std::f32::consts::TAU).sin() * 0.15 * t;
        for (c, ch) in buf.channels.iter_mut().enumerate() {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let noise = seed as f32 / u32::MAX as f32 * 2.0 - 1.0;
            let state = lp.get_mut(c).ok_or("channel")?;
            *state += (noise - *state) * cutoff;
            if let Some(s) = ch.get_mut(i) {
                *s = (*state * 0.6 + tone) * t * t;
            }
        }
    }
    soundcraft_audio_io::encode(&buf, &soundcraft_audio_io::EncodeOptions::default()).map_err(|e| e.to_string())
}

/// One bar of 808: kick, snare, hats; `fill` adds toms and a clap.
fn beat(fill: bool) -> Result<Vec<u8>, String> {
    let q = i64::from(soundcraft_midi::PPQ);
    let s = q / 4;
    let note = |pitch: u8, step: i64, velocity: u8| Note {
        pitch,
        velocity,
        release_velocity: 64,
        channel: 9,
        start: step * s,
        length: s,
    };
    let mut notes = Vec::new();
    for step in 0..16 {
        notes.push(note(42, step, if step % 4 == 2 { 110 } else { 70 }));
    }
    for step in [0, 6, 10] {
        notes.push(note(36, step, 120));
    }
    for step in [4, 12] {
        notes.push(note(38, step, 110));
    }
    if fill {
        for (step, pitch) in [(8, 50), (10, 48), (12, 45), (14, 41)] {
            notes.push(note(pitch, step, 115));
        }
        notes.push(note(39, 15, 120));
        notes.push(note(49, 0, 100));
    }
    let mut seq = Sequence { notes, ctrls: Vec::new() };
    seq.sort();
    let smf = Smf { format: 1, tracks: vec![SmfTrack { name: "808".into(), sequence: seq }], ..Default::default() };
    soundcraft_midi::write_smf(&smf).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_round_trips_and_checks() {
        let dir = std::env::temp_dir().join(format!("backline-demo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        write(&dir).unwrap();
        let (loaded, errors) = Project::load(&dir).unwrap();
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(loaded, project(&dir));
        for (name, preset) in &loaded.presets {
            backline_engine::chain_flow(&loaded, &preset.chain).unwrap_or_else(|e| panic!("{name}: {e}"));
        }
        let clip = backline_engine::load_midi(&dir.join("clips/beat.mid")).unwrap();
        assert!(clip.events.len() >= 40 && clip.beats <= 4.0, "{}", clip.beats);
        assert!(backline_engine::load_audio(&dir.join("clips/riser.wav")).unwrap().seconds() > 2.0);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
