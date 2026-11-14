use super::*;
use serde_json::json;
use std::sync::{Arc, Mutex};

pub(crate) fn demo_app(tag: &str) -> (App, PathBuf) {
    let dir = std::env::temp_dir().join(format!("backline-app-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    demo::write(&dir).unwrap();
    let settings = Settings::default();
    let engine = Engine::offline(&settings);
    (App::open(&dir, settings, engine).unwrap(), dir)
}

#[test]
fn demo_opens_with_only_hardware_problems() {
    let (mut app, dir) = demo_app("health");
    // Apps save settings only where they are told to.
    assert!(app.settings_file.is_none());
    assert_eq!(app.ui.setlist.as_deref(), Some("Tonight"));
    assert_eq!(app.ui.song.as_deref(), Some("Opening"));
    let h = app.health().clone();
    let (ok, total) = h.plugins;
    assert_eq!(ok, total, "{h:?}");
    for c in h.problems() {
        assert_eq!(c.page, Some(crate::Page::Settings), "unexpected problem: {}", c.what);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn edits_undo_save_and_reload() {
    let (mut app, dir) = demo_app("edit");
    app.project.presets.remove("Lead");
    app.commit("Delete preset");
    app.save();
    assert!(!dir.join("presets/Lead.json").exists());
    app.undo();
    app.save();
    assert!(dir.join("presets/Lead.json").exists());
    // An outside edit is picked up.
    std::fs::write(dir.join("setlists/Late.json"), r#"{"songs":["Ballad"]}"#).unwrap();
    app.reload_external();
    assert!(app.project.setlists.contains_key("Late"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn snap_lines() {
    let song = demo::project(Path::new("")).songs.remove("Night Drive").unwrap();
    let tempo = song.tempo_map(None).unwrap();
    let scenes = song.scene_blocks();
    assert_eq!(
        scenes.iter().map(|s| (s.1, s.2)).collect::<Vec<_>>(),
        [(0.0, 16.0), (16.0, 16.0), (32.0, 16.0), (48.0, 16.0)]
    );
    assert_eq!(Snap::Beat.floor(5.5, &tempo, &scenes), 5.0);
    assert_eq!(Snap::Bar.floor(7.9, &tempo, &scenes), 4.0);
    assert_eq!(Snap::Scene.floor(30.0, &tempo, &scenes), 16.0);
    assert_eq!(Snap::Beat.next(5.0, &tempo, &scenes), 6.0);
    assert_eq!(Snap::Bar.next(8.0, &tempo, &scenes), 12.0);
    assert_eq!(Snap::Scene.next(17.0, &tempo, &scenes), 32.0);
    // Past the last scene: the next bar.
    assert_eq!(Snap::Scene.next(65.0, &tempo, &scenes), 68.0);
    let three = demo::project(Path::new("")).songs.remove("Ballad").unwrap().tempo_map(None).unwrap();
    assert_eq!(Snap::Bar.next(4.0, &three, &[]), 6.0);
}

#[test]
fn mcp_tools_work() {
    let (app, dir) = demo_app("mcp");
    let app = Arc::new(Mutex::new(app));
    let call = |name: &str, args: serde_json::Value| mcp::call(&app, name, &args);
    let state = call("get_state", json!({})).unwrap();
    assert_eq!(state["project"]["songs"]["Night Drive"], json!(["CHORUS", "VERSE"]));
    let v =
        call("set_param", json!({"path": "presets/Lead.json", "device": "mono", "param": "cutoff", "value": 99999}))
            .unwrap();
    assert_eq!(v["value"], json!(18000.0));
    let notes = call("read_file", json!({"path": "clips/chords.mid"})).unwrap();
    assert_eq!(notes["notes"].as_array().unwrap().len(), 12);
    let one = json!({"notes": [{"start": 0.0, "len": 1.0, "pitch": 60, "velocity": 100}]});
    call("write_file", json!({"path": "clips/chords.mid", "content": one})).unwrap();
    assert_eq!(backline_engine::notes::read_notes(&dir.join("clips/chords.mid")).unwrap().len(), 1);
    assert!(call("write_file", json!({"path": "presets/Bad.json", "content": "{"})).is_err());
    call(
        "write_file",
        json!({"path": "presets/Bass.json", "content": {"chain": [{"id": "b", "plugin": "mono_synth"}]}}),
    )
    .unwrap();
    assert!(dir.join("presets/Bass.json").exists());
    let read = call("read_file", json!({"path": "presets/Bass.json"})).unwrap();
    assert!(read.as_str().unwrap().contains("mono_synth"));
    call("ui", json!({"page": "songs", "song": "Night Drive", "scene": "VERSE"})).unwrap();
    assert_eq!(app.lock().unwrap().ui.scene.as_deref(), Some("VERSE"));
    call("ui", json!({"song": "Night Drive", "snap": "scene", "locked": true, "blocks": [1], "range": [4, 8]}))
        .unwrap();
    assert_eq!(app.lock().unwrap().ui.snap, Snap::Scene);
    assert_eq!(app.lock().unwrap().ui.range, Some((4.0, 8.0)));
    let edit = |args| call("edit_timeline", args);
    edit(json!({"action": "group", "from": 16, "to": 32, "name": "MID"})).unwrap();
    assert!(app.lock().unwrap().project.songs.get("Night Drive").unwrap().scenes.contains_key("MID"));
    edit(json!({"action": "insert_time", "beat": 0, "len": 4})).unwrap();
    // Stopped: a jump moves at once.
    assert_eq!(call("transport", json!({"action": "jump", "beat": 16})).unwrap()["waits"], json!(false));
    let d = call("describe_device", json!({"id": "kit808"})).unwrap();
    assert!(d["params"].as_array().unwrap().len() > 5);
    let init = mcp::handle(
        &app,
        &json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-03-26"}}),
    )
    .unwrap();
    assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
    assert!(mcp::handle(&app, &json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).is_none());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn notes_undo_past_a_save() {
    let (mut app, dir) = demo_app("notes");
    let rel = "clips/chords.mid";
    let before = app.open_notes(rel);
    assert_eq!(before.len(), 12);
    app.project.notes.get_mut(rel).unwrap().clear();
    app.commit("Edit notes");
    app.save();
    assert!(backline_engine::notes::read_notes(&dir.join(rel)).unwrap().is_empty());
    app.undo();
    app.save();
    assert_eq!(backline_engine::notes::read_notes(&dir.join(rel)).unwrap(), before);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn deleted_clips_come_back_with_undo() {
    let (mut app, dir) = demo_app("clips");
    let rel = "clips/riser.wav";
    app.delete_clip(rel).unwrap();
    assert!(!dir.join(rel).exists());
    assert!(app.clip_songs(rel).is_empty());
    app.undo();
    assert!(dir.join(rel).exists());
    assert_eq!(app.clip_songs(rel), ["Night Drive"]);
    let new = app.rename_clip(rel, "up.wav").unwrap();
    assert_eq!(new, "clips/up.wav");
    assert_eq!(app.clip_songs(&new), ["Night Drive"]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn songs_open_duplicate_and_delete() {
    let (mut app, dir) = demo_app("songs");
    assert_eq!(app.ui.open, None, "the Songs section starts empty");
    app.open_song("Ballad");
    assert_eq!((app.ui.open.as_deref(), app.ui.song.as_deref()), (Some("Ballad"), Some("Ballad")));
    assert_eq!(app.duplicate_song("Ballad").as_deref(), Some("Ballad 2"));
    assert_eq!(app.setlists_with("Ballad"), ["Tonight"]);
    app.delete_song("Ballad");
    assert_eq!(app.ui.open, None);
    assert!(app.setlists_with("Ballad").is_empty());
    let name = app.new_song();
    assert_eq!(app.ui.open, Some(name));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn overlaps_count_as_problems() {
    let (mut app, dir) = demo_app("overlap");
    let flag = backline_model::Block::new(0, 60.0, 0.0, BlockKind::Tempo(backline_model::TempoBlock::default()));
    app.project.songs.get_mut("Night Drive").unwrap().main.blocks.push(flag);
    app.commit("Add tempo");
    let h = app.health().clone();
    let c = h.problems().find(|c| c.what.contains("overlap")).expect("a problem");
    assert_eq!(c.song.as_deref(), Some("Night Drive"));
    assert_eq!(c.what, "Night Drive: two tempo changes overlap at bar 16");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn songs_come_in_with_what_they_need() {
    let (mut other, source) = demo_app("import-source");
    // The other project's Lead differs from ours; its Bass doesn't exist here.
    other.project.presets.get_mut("Lead").unwrap().volume_db = -6.0;
    other.project.presets.insert("Bass".into(), backline_model::Preset::default());
    let change = |name: &str| {
        let pb = backline_model::PresetBlock { name: name.into(), ..Default::default() };
        backline_model::Block::new(0, 0.0, 0.0, BlockKind::Preset(pb))
    };
    let song = other.project.songs.get_mut("Ballad").unwrap();
    song.main.blocks.push(change("Lead"));
    song.main.blocks.push(change("Bass"));
    let clip = backline_model::AudioBlock { file: "clips/riser.wav".into(), ..Default::default() };
    song.main.blocks.push(backline_model::Block::new(3, 0.0, 4.0, BlockKind::Audio(clip)));
    let mid = backline_model::MidiBlock { file: "clips/chords.mid".into(), ..Default::default() };
    song.main.blocks.push(backline_model::Block::new(4, 0.0, 4.0, BlockKind::Midi(mid)));
    // A clip of the song's own folder goes into the copy's folder.
    std::fs::create_dir_all(source.join("songs/Ballad")).unwrap();
    std::fs::copy(source.join("clips/beat.mid"), source.join("songs/Ballad/take.mid")).unwrap();
    let own = backline_model::MidiBlock { file: "songs/Ballad/take.mid".into(), ..Default::default() };
    let song = other.project.songs.get_mut("Ballad").unwrap();
    song.main.blocks.push(backline_model::Block::new(5, 0.0, 4.0, BlockKind::Midi(own)));
    other.save();
    std::fs::write(source.join("clips/chords.mid"), b"not the same").unwrap();

    let (mut app, dir) = demo_app("import");
    let done = app.import_song(&source, "Ballad").unwrap();
    assert_eq!(done.song, "Ballad 2", "ours keeps its name");
    assert_eq!(done.patches, ["Bass", "Lead 2"]);
    assert_eq!(done.clips, 2, "the same file is shared");
    assert!(dir.join("clips/chords 2.mid").exists());
    assert!(dir.join("songs/Ballad 2/take.mid").exists());
    let blocks = &app.project.songs.get("Ballad 2").unwrap().main.blocks;
    assert!(blocks.iter().any(|b| matches!(&b.kind, BlockKind::Preset(p) if p.name == "Lead 2")));
    assert!(blocks.iter().any(|b| matches!(&b.kind, BlockKind::Midi(m) if m.file == "clips/chords 2.mid")));
    assert_eq!(app.ui.open.as_deref(), Some("Ballad 2"));
    let again = app.import_song(&source, "Ballad").unwrap();
    assert_eq!(again.song, "Ballad 2", "the same version opens the copy");
    assert!(again.patches.is_empty());
    std::fs::remove_dir_all(dir).unwrap();
    std::fs::remove_dir_all(source).unwrap();
}

/// The clip files of song `name` blocks play.
fn files_of(app: &App, name: &str) -> Vec<String> {
    app.project.songs.get(name).map(|s| song_clips(s).collect()).unwrap_or_default()
}

#[test]
fn a_songs_folder_holds_its_own_clips_and_they_go_where_it_goes() {
    let (mut app, dir) = demo_app("song-clips");
    let rel = app.new_midi_clip("Opening");
    assert_eq!(rel, "songs/Opening/MIDI clip.mid");
    assert!(dir.join(&rel).exists());
    let midi = backline_model::MidiBlock { file: rel.clone(), ..Default::default() };
    app.project.songs.get_mut("Opening").unwrap().main.blocks.push(Block::new(3, 0.0, 4.0, BlockKind::Midi(midi)));
    app.commit("Add clip");
    assert_eq!(app.own_clips("Opening"), std::slice::from_ref(&rel));

    // Another song may not play it; a copy of its own it may.
    let mut blocks = app.project.songs.get("Opening").unwrap().main.blocks.clone();
    assert_eq!(app.foreign_clips("Night Drive", &blocks), std::slice::from_ref(&rel));
    app.adopt_clips("Night Drive", &mut blocks).unwrap();
    assert!(app.foreign_clips("Night Drive", &blocks).is_empty());
    assert!(dir.join("songs/Night Drive/MIDI clip.mid").exists());
    assert!(app.foreign_clips("Night Drive", &[blocks[2].clone()]).is_empty(), "clips/ is for every song");

    // Renamed, the song takes its clips along; undo brings them back.
    app.rename_song("Opening", "Intro").unwrap();
    assert!(dir.join("songs/Intro/MIDI clip.mid").exists());
    assert!(!dir.join(&rel).exists());
    assert!(files_of(&app, "Intro").contains(&"songs/Intro/MIDI clip.mid".to_string()));
    app.undo();
    assert!(dir.join(&rel).exists());
    assert!(files_of(&app, "Opening").contains(&rel));
    app.redo();
    assert!(dir.join("songs/Intro/MIDI clip.mid").exists());

    // A copy of the song plays copies.
    let copy = app.duplicate_song("Intro").unwrap();
    assert!(files_of(&app, &copy).contains(&format!("songs/{copy}/MIDI clip.mid")));
    assert!(dir.join(format!("songs/{copy}/MIDI clip.mid")).exists());

    // Moved to Clips, every song may play it.
    let shared = app.share_clip("songs/Intro/MIDI clip.mid").unwrap();
    assert_eq!(shared, "clips/MIDI clip.mid");
    assert!(files_of(&app, "Intro").contains(&shared));
    std::fs::remove_dir_all(dir).unwrap();
}
