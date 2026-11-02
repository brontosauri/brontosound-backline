use super::*;
use serde_json::json;
use std::sync::{Arc, Mutex};

fn demo_app(tag: &str) -> (App, PathBuf) {
    settings_off();
    let dir = std::env::temp_dir().join(format!("backline-app-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    demo::write(&dir).unwrap();
    let settings = Settings::default();
    let engine = Engine::offline(&settings);
    (App::open(&dir, settings, engine).unwrap(), dir)
}

/// Tests must not touch the real settings file.
fn settings_off() {
    assert_eq!(
        std::env::var_os("BACKLINE_SETTINGS").as_deref(),
        Some(std::ffi::OsStr::new("")),
        "run tests with BACKLINE_SETTINGS="
    );
}

#[test]
fn demo_opens_with_only_hardware_problems() {
    let (mut app, dir) = demo_app("health");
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
    call("ui", json!({"song": "Night Drive", "snap": "scene", "locked": true})).unwrap();
    assert_eq!(app.lock().unwrap().ui.snap, Snap::Scene);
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
