//! Model Context Protocol server: JSON-RPC 2.0 over stdio (headless) or HTTP (the running
//! app, so an agent sees and drives what the musician sees). Tool reference: `docs/reference/mcp.md`.

use crate::{App, Page, Snap, clip_files, is_midi};
use backline_model::Note;
use backline_model::{Doc, SlotKind, brand};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex, MutexGuard};

const PROTOCOLS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

fn instructions() -> String {
    format!(
        "{} is a live-performance rig for musicians. A project is a folder of JSON documents (list_files): \
presets/<name>.json are device chains (instruments: MIDI in, audio out; MIDI effects; audio effects; `layers` racks; \
`preset` references; `chain` patch blocks, copies of a patch's chain) plus `controls` that map musician-facing knobs to device params, bound to a virtual surface element. \
songs/<song>/song.json is the song's main timeline of blocks (preset, audio, midi, tempo, scene); \
songs/<song>/<scene>.scene.json are reusable scenes. Time is in beats (quarter notes). Clips name a patch and an output. \
Clips in songs/<song>/ belong to that song alone; clips in clips/ any song may play. \
To edit: read_file, then write_file the whole document (validated and applied live); a .mid file reads and writes as {{\"notes\": [...]}}. \
edit_timeline does what the song editor's menus do (split, cut time, scenes). describe_device gives param ids and \
ranges; set_param tweaks one param audibly; play_notes lets the musician hear a preset. get_state shows what the musician \
sees; ui navigates the app; health lists what is not ready for the show.",
        brand::NAME
    )
}

fn tool(name: &str, desc: &str, props: Value, required: &[&str]) -> Value {
    json!({"name": name, "description": desc, "inputSchema": {"type": "object", "properties": props, "required": required}})
}

pub fn tools() -> Vec<Value> {
    let s = json!({"type": "string"});
    vec![
        tool(
            "get_state",
            "Project overview, the UI state (page and selection), transport, live presets and readiness.",
            json!({}),
            &[],
        ),
        tool(
            "list_files",
            "Project documents (JSON), clips (audio/MIDI) and files that fail to parse.",
            json!({}),
            &[],
        ),
        tool(
            "read_file",
            "A project document's JSON, a MIDI clip's notes, or an audio clip's duration.",
            json!({"path": s}),
            &["path"],
        ),
        tool(
            "write_file",
            "Create or replace a project document (path like presets/Pad.json), or the notes of a MIDI clip (clips/x.mid, content {\"notes\": [{\"start\", \"len\", \"pitch\", \"velocity\"}]}, beats). `content` is the JSON (object or string). Validated, applied live and saved.",
            json!({"path": s, "content": {}}),
            &["path", "content"],
        ),
        tool("delete_file", "Delete a project document.", json!({"path": s}), &["path"]),
        tool(
            "list_devices",
            "Devices that can go in a chain: built-ins and scanned plugins.",
            json!({"kind": {"type": "string", "enum": ["instrument", "midi_effect", "audio_effect"]}}),
            &[],
        ),
        tool(
            "describe_device",
            "A device's parameters: id, name, range, default, unit, choices.",
            json!({"id": s}),
            &["id"],
        ),
        tool(
            "set_param",
            "Set one device parameter in a preset (path of its document, device = slot id). Applied live and saved.",
            json!({"path": s, "device": s, "param": s, "value": {"type": "number"}}),
            &["path", "device", "param", "value"],
        ),
        tool(
            "play_notes",
            "Play MIDI notes through a preset so the musician can hear it (blocks for `ms`).",
            json!({"preset": s, "notes": {"type": "array", "items": {"type": "integer"}}, "velocity": {"type": "integer"}, "ms": {"type": "integer"}}),
            &["preset", "notes"],
        ),
        tool(
            "ui",
            "Navigate: set any of page (home, instruments, songs, setlists, surfaces, settings, stage), preset, device, song (opens it), scene, blocks (selected indices), range ([from, to] beats, the time selection), looping, setlist, surface; the stage page's snap (off, beat, bar, scene) and locked (clicks on the song map do nothing). Returns the UI state.",
            json!({"page": s, "preset": s, "device": s, "song": s, "scene": s, "blocks": {"type": "array", "items": {"type": "integer"}}, "range": {"type": "array", "items": {"type": "number"}}, "looping": {"type": "boolean"}, "setlist": s, "surface": s, "snap": s, "locked": {"type": "boolean"}}),
            &[],
        ),
        tool(
            "transport",
            "play, stop, seek (to `beat`, at once), jump (to `beat`; while playing it waits for the next `snap` line: off, beat, bar or scene, default the stage page's), cancel (a waiting jump), or cue (load `song`, optional `scene`, from the top).",
            json!({"action": {"type": "string", "enum": ["play", "stop", "seek", "jump", "cancel", "cue"]}, "beat": {"type": "number"}, "snap": s, "song": s, "scene": s}),
            &["action"],
        ),
        tool(
            "edit_timeline",
            "Edit the open song's timeline (the scene being edited): split (`blocks` at `beat`), delete_range, delete_time, duplicate_time (`from`, `to`), insert_time (`beat`, `len`), group (`blocks`, or `from`, `to`; optional `name`), ungroup, make_unique (`block`, a scene use). A tempo change may not end up overlapping another. Saved.",
            json!({"action": {"type": "string", "enum": ["split", "delete_range", "delete_time", "duplicate_time", "insert_time", "group", "ungroup", "make_unique"]},
                "beat": {"type": "number"}, "len": {"type": "number"}, "from": {"type": "number"}, "to": {"type": "number"},
                "blocks": {"type": "array", "items": {"type": "integer"}}, "block": {"type": "integer"}, "name": s}),
            &["action"],
        ),
        tool(
            "import_song",
            "Copy a song from another project folder into this one, with its clips and the patches this project lacks, and open it. Opening the same version again opens the copy.",
            json!({"folder": s, "song": s}),
            &["folder", "song"],
        ),
        tool(
            "health",
            "The pre-show checklist for the active setlist: what works, what does not and how to fix it.",
            json!({}),
            &[],
        ),
        tool(
            "history",
            "Undo or redo the last edit.",
            json!({"action": {"type": "string", "enum": ["undo", "redo"]}}),
            &["action"],
        ),
        tool(
            "share",
            "Sharing the Live page with phones and tablets: returns where remotes find it, the PIN and who is connected. Set any of on, public (through Brontosound, the PIN lets anyone in; else band members only), port, new_pin (true: make another PIN), link (the band's Brontosound, like band.example: the musician then confirms at `confirm_at`, where the page shows `code`; empty unlinks), take (true: be the band's Backline again after another one took over).",
            json!({"on": {"type": "boolean"}, "public": {"type": "boolean"}, "port": {"type": "integer"}, "new_pin": {"type": "boolean"}, "link": s, "take": {"type": "boolean"}}),
            &[],
        ),
        tool("scan_plugins", "Scan for installed CLAP/VST3/AU plugins (slow).", json!({}), &[]),
    ]
}

fn lock(app: &Mutex<App>) -> MutexGuard<'_, App> {
    app.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Handles one JSON-RPC message; `None` for notifications.
pub fn handle(app: &Arc<Mutex<App>>, req: &Value) -> Option<Value> {
    let id = req.get("id").cloned()?;
    let params = req.get("params").cloned().unwrap_or(Value::Null);
    let result = match req.get("method").and_then(Value::as_str).unwrap_or_default() {
        "initialize" => {
            let asked = params.get("protocolVersion").and_then(Value::as_str).unwrap_or_default();
            let version = PROTOCOLS.iter().find(|v| **v == asked).copied().unwrap_or(PROTOCOLS[0]);
            Ok(json!({
                "protocolVersion": version,
                "capabilities": {"tools": {}},
                "serverInfo": {"name": brand::ID, "version": env!("CARGO_PKG_VERSION")},
                "instructions": instructions(),
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({"tools": tools()})),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or_default();
            let args = params.get("arguments").cloned().unwrap_or(json!({}));
            let (text, is_error) = match call(app, name, &args) {
                Ok(v) => (if let Value::String(s) = v { s } else { v.to_string() }, false),
                Err(e) => (e, true),
            };
            Ok(json!({"content": [{"type": "text", "text": text}], "isError": is_error}))
        }
        m => Err(json!({"code": -32601, "message": format!("unknown method `{m}`")})),
    };
    Some(match result {
        Ok(r) => json!({"jsonrpc": "2.0", "id": id, "result": r}),
        Err(e) => json!({"jsonrpc": "2.0", "id": id, "error": e}),
    })
}

fn arg<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    args.get(key).and_then(Value::as_str).ok_or_else(|| format!("missing `{key}`"))
}

fn owner_key(doc: &Doc) -> Option<String> {
    Some(match doc {
        Doc::Preset(n) => backline_engine::preset_key(n),
        _ => return None,
    })
}

/// Runs a tool. Edits are saved at once (headless servers have no autosave tick).
pub fn call(app: &Arc<Mutex<App>>, name: &str, args: &Value) -> Result<Value, String> {
    match name {
        "get_state" => Ok(state(&mut lock(app))),
        "list_files" => {
            let a = lock(app);
            let docs: Vec<String> = a.project.docs().iter().map(Doc::path).collect();
            Ok(json!({"documents": docs, "clips": clip_files(&a.project.root), "unreadable": a.broken}))
        }
        "read_file" => {
            let path = arg(args, "path")?;
            let mut a = lock(app);
            if let Some(doc) = Doc::parse(path) {
                if let Some(e) = a.broken.get(path) {
                    let raw = std::fs::read_to_string(a.project.root.join(path)).unwrap_or_default();
                    return Ok(json!({"error": e, "raw": raw}));
                }
                return a.project.read(&doc).map(Value::String).ok_or_else(|| format!("no `{path}`"));
            }
            let full = a.project.root.join(path);
            if is_midi(path) {
                let notes = a.open_notes(path);
                Ok(json!({"notes": notes, "beats": a.midi_beats(path)}))
            } else {
                let c = a.engine.audio_clip(&full)?;
                let bpm = backline_engine::detect_bpm(&c, 120.0);
                Ok(
                    json!({"seconds": c.seconds(), "channels": c.channels.len(), "sample_rate": c.sample_rate, "bpm": bpm}),
                )
            }
        }
        "write_file" => {
            let path = arg(args, "path")?;
            let content = match args.get("content") {
                Some(Value::String(s)) => s.clone(),
                Some(v) => serde_json::to_string_pretty(v).map_err(|e| e.to_string())?,
                None => return Err("missing `content`".into()),
            };
            let mut a = lock(app);
            if is_midi(path) {
                let notes = args.get("content").and_then(|c| c.get("notes")).cloned().unwrap_or(json!([]));
                let mut notes: Vec<Note> = serde_json::from_value(notes).map_err(|e| e.to_string())?;
                for n in &mut notes {
                    (n.pitch, n.velocity, n.channel) = (n.pitch.min(127), n.velocity.clamp(1, 127), n.channel.min(15));
                    (n.start, n.len) = (n.start.max(0.0), n.len.max(1.0 / 64.0));
                }
                a.open_notes(path);
                a.project.notes.insert(path.to_string(), notes);
                a.commit("Edit notes");
            } else {
                a.write_doc(path, &content)?;
            }
            a.save();
            Ok(json!({"ok": true, "problems": problems(&mut a)}))
        }
        "delete_file" => {
            let mut a = lock(app);
            a.delete_doc(arg(args, "path")?)?;
            a.save();
            Ok(json!({"ok": true}))
        }
        "list_devices" => {
            let kind = args.get("kind").and_then(Value::as_str);
            let mut all = backline_devices::builtins();
            all.extend(backline_devices::external());
            all.extend(backline_devices::sampler::entries());
            let all: Vec<_> = all
                .into_iter()
                .filter(|e| {
                    kind.is_none_or(|k| serde_json::to_value(e.kind).ok().as_ref().and_then(Value::as_str) == Some(k))
                })
                .collect();
            serde_json::to_value(all).map_err(|e| e.to_string())
        }
        "describe_device" => {
            let id = arg(args, "id")?;
            let info = backline_devices::info(id).ok_or_else(|| format!("unknown device `{id}`"))?;
            let params: Vec<Value> = info
                .params
                .iter()
                .map(|p| {
                    json!({"id": p.id, "name": p.name, "min": p.min, "max": p.max, "default": p.default,
                        "unit": format!("{:?}", p.unit), "choices": p.choices})
                })
                .collect();
            Ok(json!({"id": info.id, "name": info.name, "kind": backline_devices::kind(id), "params": params}))
        }
        "set_param" => {
            let (path, device, param) = (arg(args, "path")?, arg(args, "device")?, arg(args, "param")?);
            let value = args.get("value").and_then(Value::as_f64).ok_or("missing `value`")? as f32;
            let owner =
                Doc::parse(path).as_ref().and_then(owner_key).ok_or("path must be a preset or player document")?;
            let mut a = lock(app);
            let slot = a.slot_mut(&owner, device).ok_or_else(|| format!("no device `{device}` in {path}"))?;
            let SlotKind::Device { plugin, params, .. } = &mut slot.kind else {
                return Err(format!("`{device}` is not a device"));
            };
            let info = backline_devices::info(plugin).and_then(|i| i.params.iter().find(|p| p.id == param));
            let info = info.ok_or_else(|| format!("`{plugin}` has no param `{param}` (see describe_device)"))?;
            let v = info.clamp(value);
            params.insert(param.to_string(), v);
            a.commit("Set parameter");
            a.save();
            Ok(json!({"value": v, "shown": info.format(v)}))
        }
        "play_notes" => {
            let key = backline_engine::preset_key(arg(args, "preset")?);
            let notes: Vec<u8> = args
                .get("notes")
                .and_then(Value::as_array)
                .map(|n| {
                    n.iter()
                        .filter_map(Value::as_u64)
                        .filter_map(|n| u8::try_from(n).ok())
                        .filter(|n| *n < 128)
                        .collect()
                })
                .unwrap_or_default();
            let vel = args.get("velocity").and_then(Value::as_u64).map_or(100, |v| v.clamp(1, 127) as u8);
            let ms = args.get("ms").and_then(Value::as_u64).unwrap_or(1500).min(10_000);
            for n in &notes {
                lock(app).engine.midi(&key, [0x90, *n, vel]);
            }
            std::thread::sleep(std::time::Duration::from_millis(ms));
            for n in &notes {
                lock(app).engine.midi(&key, [0x80, *n, 0]);
            }
            Ok(json!({"played": notes}))
        }
        "ui" => {
            let mut a = lock(app);
            let text = |k: &str| args.get(k).and_then(Value::as_str).map(String::from);
            if let Some(page) = args.get("page") {
                let page: Page = serde_json::from_value(page.clone()).map_err(|e| e.to_string())?;
                a.ui.page = page;
            }
            for (k, field) in [("preset", 0), ("device", 1), ("setlist", 2), ("surface", 3)] {
                if let Some(v) = text(k) {
                    let slot = match field {
                        0 => &mut a.ui.preset,
                        1 => &mut a.ui.device,
                        2 => &mut a.ui.setlist,
                        _ => &mut a.ui.surface,
                    };
                    *slot = Some(v);
                }
            }
            if let Some(song) = text("song") {
                a.ui.open = Some(song.clone());
                a.cue(Some(&song), text("scene").as_deref());
            } else if let Some(scene) = text("scene") {
                a.ui.scene = Some(scene).filter(|s| !s.is_empty() && s != "main");
            }
            if let Some(b) = args.get("blocks").and_then(Value::as_array) {
                a.ui.blocks = b.iter().filter_map(Value::as_u64).filter_map(|i| usize::try_from(i).ok()).collect();
            }
            if let Some(r) = args.get("range").and_then(Value::as_array) {
                a.ui.range = match r.as_slice() {
                    [x, y] => x.as_f64().zip(y.as_f64()).filter(|(x, y)| x < y),
                    _ => None,
                };
            }
            if let Some(on) = args.get("looping").and_then(Value::as_bool) {
                a.ui.looping = on;
            }
            if let Some(snap) = args.get("snap") {
                a.ui.snap = serde_json::from_value(snap.clone()).map_err(|e| e.to_string())?;
            }
            if let Some(locked) = args.get("locked").and_then(Value::as_bool) {
                a.ui.locked = locked;
            }
            a.sync();
            a.apply_loop();
            serde_json::to_value(&a.ui).map_err(|e| e.to_string())
        }
        "transport" => {
            let mut a = lock(app);
            match arg(args, "action")? {
                "play" => a.engine.play(),
                "stop" => a.engine.stop(),
                "seek" => a.engine.seek(args.get("beat").and_then(Value::as_f64).unwrap_or(0.0)),
                "jump" => {
                    let beat = args.get("beat").and_then(Value::as_f64).ok_or("missing `beat`")?;
                    let snap: Snap = match args.get("snap") {
                        Some(v) => serde_json::from_value(v.clone()).map_err(|e| e.to_string())?,
                        None => a.ui.snap,
                    };
                    let waits = a.jump(beat, snap);
                    return Ok(json!({"ok": true, "waits": waits}));
                }
                "cancel" => a.engine.cancel_jump(),
                "cue" => {
                    let song = text_arg(args, "song");
                    a.cue(song.as_deref(), text_arg(args, "scene").as_deref());
                }
                other => return Err(format!("unknown action `{other}`")),
            }
            Ok(json!({"ok": true}))
        }
        "edit_timeline" => edit_timeline(&mut lock(app), args),
        "import_song" => {
            let mut a = lock(app);
            let done = a.import_song(std::path::Path::new(arg(args, "folder")?), arg(args, "song")?)?;
            a.save();
            Ok(json!({"song": done.song, "patches": done.patches, "clips": done.clips}))
        }
        "health" => serde_json::to_value(lock(app).health()).map_err(|e| e.to_string()),
        "history" => {
            let mut a = lock(app);
            match arg(args, "action")? {
                "undo" => a.undo(),
                "redo" => a.redo(),
                other => return Err(format!("unknown action `{other}`")),
            }
            a.save();
            Ok(json!({"ok": true}))
        }
        "share" => {
            let mut a = lock(app);
            let before = a.settings.share.clone();
            let flag = |k: &str| args.get(k).and_then(Value::as_bool);
            if let Some(on) = flag("on") {
                a.settings.share.on = on;
            }
            if let Some(public) = flag("public") {
                a.settings.share.public = public;
            }
            if let Some(port) = args.get("port").and_then(Value::as_u64) {
                a.settings.share.port =
                    u16::try_from(port).ok().filter(|p| *p >= 1024).ok_or("port must be 1024 to 65535")?;
            }
            if flag("new_pin") == Some(true) {
                a.settings.share.pin = crate::share::new_pin();
            }
            if let Some(address) = args.get("link").and_then(Value::as_str) {
                a.settings.share.link = None;
                a.share.linking = match address {
                    "" => None,
                    _ => Some(crate::share::Linking::new(address).ok_or("`link` is an address like band.example")?),
                };
            }
            if flag("take") == Some(true) {
                a.share.take = true;
            }
            if a.settings.share != before {
                a.save_settings();
            }
            let (share, status) = (&a.settings.share, &a.share);
            let remotes: Vec<Value> =
                status.remotes.iter().map(|r| json!({"name": r.name, "direct": r.direct, "through": if r.here { "this network" } else { "brontosound" }})).collect();
            Ok(json!({
                "on": share.on, "port": share.port, "pin": share.pin, "public": share.public,
                "addresses": status.lan, "problem": status.lan_error,
                "confirm_at": status.linking.as_ref().map(crate::share::Linking::page),
                "code": status.linking.as_ref().map(crate::share::Linking::code),
                "brontosound": share.link.as_ref().map(|l| json!({"url": l.url, "state": format!("{:?}", status.link).to_lowercase()})),
                "remotes": remotes,
            }))
        }
        "scan_plugins" => {
            let folders = lock(app).settings.plugin_folders.clone();
            let found = backline_devices::scan(&folders);
            lock(app).sync();
            serde_json::to_value(found).map_err(|e| e.to_string())
        }
        other => Err(format!("unknown tool `{other}`")),
    }
}

fn edit_timeline(a: &mut App, args: &Value) -> Result<Value, String> {
    let name = a.ui.song.clone().ok_or("no song is open")?;
    let scene = a.ui.scene.clone();
    let scene = scene.as_deref();
    let before = a.project.songs.get(&name).ok_or("no such song")?.clone();
    let mut song = before.clone();
    let num = |k: &str| args.get(k).and_then(Value::as_f64).ok_or_else(|| format!("missing `{k}`"));
    let range = || {
        Ok::<_, String>((num("from")?, num("to")?))
            .and_then(|(x, y)| if x < y { Ok((x, y)) } else { Err("`from` must come before `to`".to_string()) })
    };
    let list: Vec<usize> = args
        .get("blocks")
        .and_then(Value::as_array)
        .map(|b| b.iter().filter_map(Value::as_u64).filter_map(|i| usize::try_from(i).ok()).collect())
        .unwrap_or_default();
    let block = args.get("block").and_then(Value::as_u64).and_then(|i| usize::try_from(i).ok());
    let scene_name = text_arg(args, "name").unwrap_or_else(|| song.next_scene_name());
    let out = match arg(args, "action")? {
        "split" => json!(song.split(scene, &list, num("beat")?)),
        "delete_range" => {
            let (x, y) = range()?;
            song.delete_range(scene, x, y);
            json!(true)
        }
        "delete_time" => {
            let (x, y) = range()?;
            song.delete_time(scene, x, y);
            json!(true)
        }
        "duplicate_time" => {
            let (x, y) = range()?;
            json!(song.duplicate_time(scene, x, y))
        }
        "insert_time" => {
            song.insert_time(scene, num("beat")?, num("len")?.max(0.0));
            json!(true)
        }
        "group" if list.is_empty() => {
            let (x, y) = range()?;
            json!(song.group_range(scene, x, y, &scene_name))
        }
        "group" => json!(song.group(scene, &list, &scene_name)),
        "ungroup" => json!(song.ungroup(scene, block.ok_or("missing `block`")?)),
        "make_unique" => json!(song.make_unique(scene, block.ok_or("missing `block`")?)),
        other => return Err(format!("unknown action `{other}`")),
    };
    if let Some(o) = song.overlaps_more_than(&before) {
        return Err(format!("The tempo change would overlap {} at beat {}", o.early.tempo.label(), o.late.start));
    }
    a.project.songs.insert(name, song);
    a.ui.blocks.clear();
    a.commit("Edit timeline");
    a.save();
    Ok(json!({"ok": true, "result": out}))
}

fn text_arg(args: &Value, key: &str) -> Option<String> {
    args.get(key).and_then(Value::as_str).map(String::from)
}

fn problems(a: &mut App) -> Vec<String> {
    a.health().problems().map(|c| c.what.clone()).collect()
}

/// What the musician sees, compactly.
pub fn state(a: &mut App) -> Value {
    let p = &a.project;
    let songs: serde_json::Map<String, Value> =
        p.songs.iter().map(|(n, s)| (n.clone(), json!(s.scenes.keys().collect::<Vec<_>>()))).collect();
    let sh = a.engine.shared();
    let beat = sh.beat();
    let tempo =
        a.ui.song
            .as_ref()
            .and_then(|s| p.songs.get(s))
            .and_then(|s| s.tempo_map(a.ui.scene.as_deref()).ok())
            .unwrap_or_default();
    let (bar, beat_in_bar) = tempo.bar_beat(beat);
    let jump = sh.jump().map(|(to, at)| json!({"to": to, "at": at}));
    let transport = json!({"playing": sh.playing.load(std::sync::atomic::Ordering::Relaxed), "beat": beat, "bar": bar,
        "beat_in_bar": beat_in_bar, "bpm": tempo.bpm_at(beat), "sig": tempo.sig_at(beat), "jump": jump, "dsp_load": sh.load()});
    let project = json!({
        "name": p.name(), "root": p.root, "presets": p.presets.keys().collect::<Vec<_>>(),
        "songs": songs, "setlists": p.setlists, "surfaces": p.surface_names(), "default_setlist": p.meta.default_setlist,
    });
    let live: serde_json::Map<String, Value> = a.engine.live().into_iter().map(|(b, k)| (b, json!(k))).collect();
    let ui = serde_json::to_value(&a.ui).unwrap_or_default();
    let health = a.health();
    json!({
        "app": brand::NAME, "project": project, "ui": ui, "transport": transport, "live": live,
        "ready": health.ready(), "problems": health.problems().map(|c| &c.what).collect::<Vec<_>>(),
        "warnings": health.warnings().map(|c| &c.what).collect::<Vec<_>>(),
    })
}

/// Serves MCP over stdin/stdout until stdin closes.
pub fn serve_stdio(app: &Arc<Mutex<App>>) {
    use std::io::{BufRead, Write};
    let stdin = std::io::stdin();
    let mut out = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        // Headless: no UI frame drives housekeeping, so each request does.
        lock(app).tick();
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(req) => handle(app, &req),
            Err(e) => Some(json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": e.to_string()}})),
        };
        if let Some(r) = reply {
            let _ = writeln!(out, "{r}");
            let _ = out.flush();
        }
    }
}

/// Serves MCP over HTTP (POST /mcp) on 127.0.0.1:`port` from a background thread.
/// `changed` runs after every request (e.g. to repaint the UI).
pub fn serve_http(app: Arc<Mutex<App>>, port: u16, changed: impl Fn() + Send + 'static) -> Result<(), String> {
    let server = tiny_http::Server::http(("127.0.0.1", port)).map_err(|e| e.to_string())?;
    std::thread::Builder::new()
        .name("mcp-http".into())
        .spawn(move || {
            for mut req in server.incoming_requests() {
                if *req.method() != tiny_http::Method::Post {
                    let _ = req.respond(tiny_http::Response::empty(405));
                    continue;
                }
                let mut body = String::new();
                if std::io::Read::read_to_string(&mut std::io::Read::take(req.as_reader(), 8 << 20), &mut body).is_err()
                {
                    let _ = req.respond(tiny_http::Response::empty(400));
                    continue;
                }
                let reply = match serde_json::from_str::<Value>(&body) {
                    Ok(Value::Array(batch)) => {
                        let replies: Vec<Value> = batch.iter().filter_map(|r| handle(&app, r)).collect();
                        (!replies.is_empty()).then_some(Value::Array(replies))
                    }
                    Ok(r) => handle(&app, &r),
                    Err(e) => {
                        Some(json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": e.to_string()}}))
                    }
                };
                changed();
                let response = match reply {
                    Some(v) => {
                        let mut r = tiny_http::Response::from_string(v.to_string());
                        if let Ok(h) = tiny_http::Header::from_bytes("Content-Type", "application/json") {
                            r.add_header(h);
                        }
                        r
                    }
                    None => tiny_http::Response::from_string(String::new()).with_status_code(202),
                };
                let _ = req.respond(response);
            }
        })
        .map(|_| ())
        .map_err(|e| e.to_string())
}
