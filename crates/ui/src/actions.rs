//! What the timeline and Files can do. Menus, shortcuts and touch quick actions all run a [`Cmd`].

use crate::icons::Icon;
use crate::menus::{Menu, Row, item, sub};
use crate::timeline::{self, Pane};
use crate::widgets::{self, cmd as key};
use crate::{Services, View, blocks, browser, list_names, note, say, songs, theme};
use backline_app::{App, Page, is_midi};
use backline_model::{
    AudioBlock, Block, BlockKind, Curve, MidiBlock, Preset, PresetBlock, Song, TempoBlock, TempoMap, TempoPoint,
    Timeline, Warp, bar_len, clip_song, flatten, song_dir,
};
use egui::{Context, Event, Key, Modifiers, Pos2};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// A place on the timeline.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Spot {
    pub(crate) beat: f64,
    pub(crate) row: u32,
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) enum Cmd {
    // Blocks, or the time selection when there is one.
    Cut,
    Copy,
    Paste(Option<Spot>),
    Duplicate,
    /// Duplicate, each MIDI clip and scene with a copy of its own.
    DuplicateUnique,
    Delete,
    SelectAll,
    Clear,
    Split,
    Group,
    Ungroup,
    MakeUnique,
    Deactivate,
    ToggleLoop,
    LoopScene(String),
    ReplaceFile,
    ShowInFiles,
    RenameClip,
    /// In the MIDI clip editor.
    Notes(crate::midi::Edit),
    AddPoint,
    MakeFlag,
    // Adding.
    AddPatch(String, Spot),
    AddTempo(Spot),
    AddMidi(Spot),
    AddClip(String, Spot),
    AddFile(Spot),
    AddScene(String, Spot),
    NewScene(Spot),
    // Scenes.
    OpenScene(String),
    /// A scene of a song, open or not.
    OpenSongScene(String, String),
    /// A block of a song, by scene (`None`: the main timeline) and index: opened and selected.
    ShowBlock(String, Option<String>, usize),
    RenameScene(String),
    DuplicateScene(String),
    DeleteScene(String),
    // Time.
    InsertSilence(f64),
    LoopRange,
    CutTime,
    PasteTime,
    DuplicateTime,
    DeleteTime,
    ZoomRange,
    // Files.
    NewSong,
    CloseSong,
    ShowSong(String),
    RenameSong(String),
    OpenSong(String),
    ImportSong(PathBuf, String),
    DuplicateSong(String),
    DeleteSong(String),
    ToSetlist(String, String),
    RenameFile(PathBuf),
    Reveal(PathBuf),
    RemoveFolder(usize),
    DuplicateClip(String),
    ShareClip(String),
    DeleteClip(String),
    EditPatch(String),
    DuplicatePatch(String),
    SwapPatch(String),
    DeletePatch(String),
    AddPatchFile(PathBuf),
    AddDevice(String),
}

/// What is being asked.
pub(crate) enum Ask {
    /// Insert silence, without a time selection: where and how many beats.
    Silence {
        at: f64,
        beats: f64,
    },
    DeleteSong(String),
    DeleteClip(String),
    /// Blocks play clips of another song's folder: copies for this song first?
    Adopt(Placing),
}

/// Blocks on their way onto the timeline.
#[derive(Clone)]
pub(crate) struct Placing {
    pub(crate) blocks: Vec<Block>,
    /// Where the first beat of `blocks` goes.
    pub(crate) at: f64,
    /// Where the topmost goes; `None`: the rows they have.
    pub(crate) row: Option<u32>,
    /// Paste time: the beats opened for them.
    pub(crate) time: Option<f64>,
    pub(crate) label: &'static str,
    pub(crate) verb: &'static str,
}

impl Placing {
    pub(crate) fn one(b: Block, label: &'static str) -> Self {
        let (at, row) = (b.at, Some(b.row));
        Self { blocks: vec![Block { at: 0.0, row: 0, ..b }], at, row, time: None, label, verb: "added" }
    }
}

/// Puts blocks on the timeline and selects them. Clips that belong to another song ask first.
pub(crate) fn put(app: &mut App, v: &mut View, p: Placing) {
    let Some(song) = app.ui.open.clone() else { return };
    if !app.foreign_clips(&song, &p.blocks).is_empty() {
        v.ask = Some(Ask::Adopt(p));
        return;
    }
    let Placing { blocks, at, row, time, label, verb } = p;
    let done = edit(app, v, label, verb, |s, sc| match time {
        Some(len) => s.paste_time(sc, &blocks, len, at),
        None => s.paste(sc, &blocks, at, row),
    });
    if let Some(added) = done {
        app.ui.blocks = added;
        app.ui.range = None;
        v.tl.pane = Pane::Timeline;
        v.tl.reveal = Some(timeline::Reveal::Selection);
    }
}

/// What Copy put away. On the system clipboard as JSON too, so it travels between windows.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Clipboard {
    pub(crate) blocks: Vec<Block>,
    /// Beats it spans.
    pub(crate) len: f64,
}

pub(crate) fn selected(app: &App) -> Vec<usize> {
    app.ui.blocks.clone()
}

/// The timeline being edited.
pub(crate) fn timeline(app: &App) -> Option<&Timeline> {
    app.project.songs.get(app.ui.open.as_ref()?)?.timeline(app.ui.scene.as_deref())
}

/// Applies `f` to a copy of the open song; the copy replaces it unless it breaks a rule. `verb`
/// finishes "Not …: the tempo change would overlap …".
pub(crate) fn edit<R>(
    app: &mut App,
    v: &mut View,
    label: &'static str,
    verb: &str,
    f: impl FnOnce(&mut Song, Option<&str>) -> R,
) -> Option<R> {
    let name = app.ui.open.clone()?;
    let scene = app.ui.scene.clone();
    let before = app.project.songs.get(&name)?;
    let mut new = before.clone();
    let out = f(&mut new, scene.as_deref());
    if flatten(&new, scene.as_deref()).is_err() {
        note(v, format!("Not {verb}: a scene can't go inside itself."));
        return None;
    }
    if let Some(o) = new.overlaps_more_than(before) {
        let had = before.tempo_uses(None);
        let other =
            if had.iter().any(|u| u.tempo == o.early.tempo && u.start == o.early.start) { o.early } else { o.late };
        let bar = before.tempo_map(None).unwrap_or_default().bar_beat(other.start).0;
        note(v, format!("Not {verb}: the tempo change would overlap {} at bar {bar}.", other.tempo.name()));
        return None;
    }
    app.project.songs.insert(name, new);
    app.commit(label);
    Some(out)
}

/// Blocks `which`, the first one at beat 0, with what they span.
fn clip_of(t: &Timeline, song: &Song, which: &[usize]) -> Clipboard {
    let picked: Vec<&Block> = which.iter().filter_map(|i| t.blocks.get(*i)).collect();
    let start = picked.iter().map(|b| b.at).fold(f64::INFINITY, f64::min);
    let end = picked.iter().map(|b| b.at + song.block_len(b).max(1.0)).fold(0.0, f64::max);
    let blocks = picked.iter().map(|b| Block { at: b.at - start, ..(*b).clone() }).collect();
    Clipboard { blocks, len: (end - start).max(0.0) }
}

fn copy(ctx: &Context, app: &App, v: &mut View) -> bool {
    let Some(song) = app.ui.open.as_ref().and_then(|s| app.project.songs.get(s)) else { return false };
    let scene = app.ui.scene.as_deref();
    let clip = match app.ui.range {
        Some((a, z)) => Clipboard { blocks: song.extract(scene, a, z), len: z - a },
        None => {
            let Some(t) = song.timeline(scene) else { return false };
            clip_of(t, song, &app.ui.blocks)
        }
    };
    if clip.blocks.is_empty() {
        return false;
    }
    if let Ok(text) = serde_json::to_string(&clip) {
        ctx.copy_text(text);
    }
    v.tl.clip = Some(clip);
    true
}

fn delete(app: &mut App, v: &mut View) {
    if let Some((a, z)) = app.ui.range {
        edit(app, v, "Delete", "deleted", |s, sc| s.delete_range(sc, a, z));
    } else {
        let which = selected(app);
        edit(app, v, "Delete", "deleted", |s, sc| s.remove_blocks(sc, &which));
    }
    app.ui.blocks.clear();
}

fn paste(app: &mut App, v: &mut View, spot: Option<Spot>) {
    let Some(clip) = v.tl.clip.clone() else { return };
    let at = spot.map(|s| s.beat).or(app.ui.range.map(|r| r.0)).unwrap_or(app.engine.shared().beat());
    let row = spot.map(|s| s.row);
    put(app, v, Placing { blocks: clip.blocks, at, row, time: None, label: "Paste", verb: "pasted" });
}

fn add(app: &mut App, v: &mut View, b: Block, spot: Spot) {
    put(app, v, Placing::one(Block { at: spot.beat, row: spot.row, ..b }, "Add block"));
}

/// The patch new MIDI clips play through: the one the song's MIDI clips use, else the first that
/// makes sound from notes.
pub(crate) fn midi_patch(app: &App) -> Option<String> {
    let song = app.ui.open.as_ref().and_then(|s| app.project.songs.get(s));
    let used = song.into_iter().flat_map(|s| std::iter::once(&s.main).chain(s.scenes.values())).flat_map(|t| &t.blocks);
    let used = used.filter_map(|b| match &b.kind {
        BlockKind::Midi(m) => m.patch.clone(),
        _ => None,
    });
    let mut used: Vec<String> = used.collect();
    used.pop().or_else(|| {
        app.project
            .patch_order()
            .into_iter()
            .find(|n| backline_engine::preset_flow(&app.project, n) == Some((true, false)))
    })
}

/// The block a clip file makes at `at`. A file from outside the project keeps its path until it
/// lands ([`songs::import_clip`]).
pub(crate) fn clip_block(app: &mut App, path: &str, at: f64, map: &TempoMap) -> Block {
    let full = app.project.root.join(path);
    if is_midi(path) {
        let beats = app.midi_beats(path);
        let bar = bar_len(map.sig_at(at));
        let kind = BlockKind::Midi(MidiBlock { file: path.to_string(), patch: midi_patch(app), ..Default::default() });
        return Block::new(0, at, (beats / bar).ceil().max(1.0) * bar, kind);
    }
    let a = AudioBlock { file: path.to_string(), ..Default::default() };
    let secs = app.engine.audio_clip(&full).map_or(2.0, |c| c.seconds());
    let len = a.beats_for(map, 0.0, at, secs);
    Block::new(0, at, len, BlockKind::Audio(a))
}

/// A clip that lands learns its file's tempo: slow, so not while it's being dragged.
pub(crate) fn detect_tempo(app: &mut App, b: &mut Block, map: &TempoMap) {
    let at = b.at;
    if let BlockKind::Audio(a) = &mut b.kind {
        let clip = app.engine.audio_clip(&app.project.root.join(&a.file)).ok();
        let song = map.bpm_at(at);
        let bpm = clip.and_then(|c| backline_engine::detect_bpm(&c, song));
        a.warp = Warp { bpm: bpm.unwrap_or(song), ..Default::default() };
    }
}

fn tempo(app: &App) -> TempoMap {
    songs::tempo_map(app)
}

/// Opens the name of scene `name` for typing.
fn name_scene(v: &mut View, name: &str) {
    v.tl.rename_tab = Some(name.to_string());
}

pub(crate) fn rename_scene(app: &mut App, old: &str, new: &str) -> Result<(), String> {
    let song = app.ui.open.clone().ok_or("no song is open")?;
    app.project.songs.get_mut(&song).ok_or("no such song")?.rename_scene(old, new)?;
    if app.ui.scene.as_deref() == Some(old) {
        app.ui.scene = Some(new.to_string());
    }
    app.commit("Rename scene");
    Ok(())
}

fn each_tempo(app: &mut App, v: &mut View, f: impl Fn(&mut TempoBlock, f64)) {
    let which = selected(app);
    let beat = app.engine.shared().beat();
    edit(app, v, "Edit tempo", "changed", |s, sc| {
        let Some(t) = s.timeline_mut(sc) else { return };
        for i in &which {
            if let Some(b) = t.blocks.get_mut(*i) {
                let at = b.at;
                if let BlockKind::Tempo(x) = &mut b.kind {
                    f(x, beat - at);
                }
            }
        }
    });
}

/// Runs a command.
pub(crate) fn run(ctx: &Context, app: &mut App, v: &mut View, services: &Services, c: Cmd) {
    match c {
        Cmd::Cut => {
            if copy(ctx, app, v) {
                delete(app, v);
            }
        }
        Cmd::Copy => _ = copy(ctx, app, v),
        Cmd::Paste(spot) => paste(app, v, spot),
        Cmd::Delete => delete(app, v),
        Cmd::SelectAll => {
            app.ui.blocks = (0..timeline(app).map_or(0, |t| t.blocks.len())).collect();
            app.ui.range = None;
        }
        Cmd::Clear => {
            app.ui.blocks.clear();
            app.ui.range = None;
        }
        Cmd::Notes(e) => crate::midi::run(app, v, e),
        Cmd::Duplicate => duplicate(app, v, false),
        Cmd::DuplicateUnique => duplicate(app, v, true),
        Cmd::Split => split(app, v),
        Cmd::Group => {
            let Some(name) = app.ui.open.as_ref().and_then(|s| app.project.songs.get(s)).map(Song::next_scene_name)
            else {
                return;
            };
            let which = selected(app);
            let range = app.ui.range;
            let made = edit(app, v, "Group to scene", "grouped", |s, sc| match range {
                Some((a, z)) => s.group_range(sc, a, z, &name),
                None => s.group(sc, &which, &name),
            });
            if let Some(Some(i)) = made {
                app.ui.blocks = vec![i];
                app.ui.range = None;
                name_scene(v, &name);
            }
        }
        Cmd::Ungroup => {
            if let [i] = selected(app).as_slice() {
                let i = *i;
                if let Some(added) = edit(app, v, "Ungroup", "ungrouped", |s, sc| s.ungroup(sc, i)) {
                    app.ui.blocks = added;
                }
            }
        }
        Cmd::MakeUnique => make_unique(app, v, &selected(app), "Make unique"),
        Cmd::Deactivate => {
            let which = selected(app);
            edit(app, v, "Deactivate", "changed", |s, sc| {
                let Some(t) = s.timeline_mut(sc) else { return };
                let off = !which.iter().filter_map(|i| t.blocks.get(*i)).all(|b| b.off);
                for i in &which {
                    if let Some(b) = t.blocks.get_mut(*i) {
                        b.off = off;
                    }
                }
            });
        }
        Cmd::ToggleLoop => {
            let which = selected(app);
            edit(app, v, "Loop", "changed", |s, sc| {
                let mut scenes = Vec::new();
                let Some(t) = s.timeline_mut(sc) else { return };
                for i in &which {
                    match t.blocks.get_mut(*i).map(|b| &mut b.kind) {
                        Some(BlockKind::Audio(a)) => a.looped = !a.looped,
                        Some(BlockKind::Midi(m)) => m.looped = !m.looped,
                        Some(BlockKind::Scene(n)) if !scenes.contains(n) => scenes.push(n.clone()),
                        _ => {}
                    }
                }
                for n in scenes {
                    if let Some(x) = s.scenes.get_mut(&n) {
                        x.looped = !x.looped;
                    }
                }
            });
        }
        Cmd::LoopScene(name) => {
            edit(app, v, "Loop", "changed", |s, _| {
                if let Some(t) = s.scenes.get_mut(&name) {
                    t.looped = !t.looped;
                }
            });
        }
        Cmd::ReplaceFile => replace_file(app, v, services),
        Cmd::ShowInFiles => {
            if let Some(f) = one_selected(app).as_ref().and_then(clip_file) {
                v.file = Some(app.project.root.join(&f));
                v.tl.pane = Pane::Files;
                (v.files_hidden, v.files_open) = (false, true);
                browser::reveal_clip(ctx, v, &f);
            }
        }
        Cmd::RenameClip => {
            if let Some(f) = one_selected(app).as_ref().and_then(clip_file) {
                v.tl.editor_hidden = false;
                widgets::start_rename(ctx, "clip", &file_stem(&f));
            }
        }
        Cmd::AddPoint => each_tempo(app, v, |t, beat| {
            let last = t.points.iter().map(|p| p.at).fold(0.0, f64::max);
            let at = if !t.is_curve() || beat <= 0.0 || beat >= last { last + 4.0 } else { beat };
            let bpm = t.bpm_at(at).round();
            let sig = t.points.first().map_or([4, 4], |p| p.sig);
            t.points.push(TempoPoint { at, bpm, sig, curve: Curve::Linear });
            t.points.sort_by(|a, b| a.at.total_cmp(&b.at));
        }),
        Cmd::MakeFlag => each_tempo(app, v, |t, _| t.points.truncate(1)),
        Cmd::AddPatch(name, spot) => {
            let mut pb = PresetBlock { name, ..Default::default() };
            blocks::fit(app, &mut pb);
            add(app, v, Block::new(0, 0.0, 0.0, BlockKind::Preset(pb)), spot);
        }
        Cmd::AddTempo(spot) => {
            let map = tempo(app);
            let point =
                TempoPoint { bpm: map.bpm_at(spot.beat).round(), sig: map.sig_at(spot.beat), ..Default::default() };
            let kind = BlockKind::Tempo(TempoBlock { points: vec![point] });
            add(app, v, Block::new(0, 0.0, 0.0, kind), spot);
        }
        Cmd::AddMidi(spot) => {
            let map = tempo(app);
            let Some(song) = app.ui.open.clone() else { return };
            let file = app.new_midi_clip(&song);
            let kind = BlockKind::Midi(MidiBlock { file, patch: midi_patch(app), ..Default::default() });
            add(app, v, Block::new(0, 0.0, bar_len(map.sig_at(spot.beat)), kind), spot);
        }
        Cmd::AddClip(path, spot) => {
            let map = tempo(app);
            let mut b = clip_block(app, &path, spot.beat, &map);
            detect_tempo(app, &mut b, &map);
            add(app, v, b, spot);
        }
        Cmd::AddFile(spot) => {
            let Some(path) = services.pick_file.as_ref().and_then(|p| p("Add an audio clip")) else { return };
            let map = tempo(app);
            match songs::import_clip(app, &path.to_string_lossy()) {
                Ok(rel) => {
                    let mut b = clip_block(app, &rel, spot.beat, &map);
                    detect_tempo(app, &mut b, &map);
                    add(app, v, b, spot);
                }
                Err(e) => app.message = Some(e),
            }
        }
        Cmd::AddScene(name, spot) => add(app, v, Block::new(0, 0.0, 0.0, BlockKind::Scene(name)), spot),
        Cmd::NewScene(spot) => {
            let Some(name) = app.ui.open.as_ref().and_then(|s| app.project.songs.get(s)).map(Song::next_scene_name)
            else {
                return;
            };
            let scene = name.clone();
            let b = Block::new(spot.row, spot.beat, 0.0, BlockKind::Scene(name.clone()));
            let made = edit(app, v, "New scene", "added", |s, sc| {
                s.scenes.insert(scene, Timeline::default());
                s.paste(sc, &[Block { at: 0.0, row: 0, ..b }], spot.beat, Some(spot.row))
            });
            if let Some(added) = made {
                app.ui.blocks = added;
                name_scene(v, &name);
            }
        }
        Cmd::InsertSilence(at) => match app.ui.range {
            Some((a, z)) => _ = edit(app, v, "Insert silence", "inserted", |s, sc| s.insert_time(sc, a, z - a)),
            None => {
                let beats = bar_len(tempo(app).sig_at(at));
                v.ask = Some(Ask::Silence { at, beats });
            }
        },
        Cmd::LoopRange => {
            app.ui.looping = !app.ui.looping;
            app.apply_loop();
        }
        Cmd::CutTime => {
            if let Some((a, z)) = app.ui.range
                && copy(ctx, app, v)
            {
                edit(app, v, "Cut time", "cut", |s, sc| s.delete_time(sc, a, z));
                app.ui.range = None;
            }
        }
        Cmd::PasteTime => {
            let Some(clip) = v.tl.clip.clone() else { return };
            let at = app.ui.range.map_or(app.engine.shared().beat(), |r| r.0);
            let time = Some(clip.len);
            put(app, v, Placing { blocks: clip.blocks, at, row: None, time, label: "Paste time", verb: "pasted" });
        }
        Cmd::DuplicateTime => {
            if let Some((a, z)) = app.ui.range {
                edit(app, v, "Duplicate time", "duplicated", |s, sc| s.duplicate_time(sc, a, z));
            }
        }
        Cmd::DeleteTime => {
            if let Some((a, z)) = app.ui.range {
                edit(app, v, "Delete time", "deleted", |s, sc| s.delete_time(sc, a, z));
                app.ui.range = None;
            }
        }
        Cmd::ZoomRange => timeline::zoom_to_selection(app, v),
        Cmd::Reveal(path) => {
            if let Some(show) = &services.reveal {
                show(&path);
            }
        }
        Cmd::RemoveFolder(i) => {
            if i < app.settings.library_folders.len() {
                app.settings.library_folders.remove(i);
                app.settings_changed(false);
            }
        }
        other => files(ctx, app, v, other),
    }
    let n = timeline_len(app);
    app.ui.blocks.retain(|i| *i < n);
}

fn timeline_len(app: &App) -> usize {
    timeline(app).map_or(usize::MAX, |t| t.blocks.len())
}

/// Commands on what Files shows.
pub(crate) fn files(ctx: &Context, app: &mut App, v: &mut View, c: Cmd) {
    match c {
        Cmd::NewSong => songs::new_song(app, ctx),
        Cmd::CloseSong => app.close_song(),
        Cmd::ShowSong(name) => {
            v.file = Some(browser::song_path(&app.project.root, &name));
            v.tl.pane = Pane::Files;
            (v.files_hidden, v.files_open) = (false, true);
            browser::reveal(ctx, v, "songs");
        }
        Cmd::RenameSong(name) => widgets::start_rename(ctx, "song", &name),
        Cmd::OpenSong(name) => {
            app.set_page(Page::Songs);
            app.open_song(&name);
        }
        Cmd::ImportSong(dir, name) => match app.import_song(&dir, &name) {
            Ok(done) => {
                app.set_page(Page::Songs);
                v.folders.insert("songs".into(), true);
                if !done.patches.is_empty() || done.clips > 0 {
                    say(v, added_text(app, &done));
                }
            }
            Err(e) => app.message = Some(e),
        },
        Cmd::DuplicateSong(name) => _ = app.duplicate_song(&name),
        Cmd::DeleteSong(name) => v.ask = Some(Ask::DeleteSong(name)),
        Cmd::ToSetlist(list, song) => app.add_to_setlist(&list, &song),
        Cmd::RenameFile(path) => browser::start_rename(ctx, &path),
        Cmd::DuplicateClip(rel) => {
            if let Err(e) = app.copy_clip(&rel, None) {
                app.message = Some(e);
            }
        }
        Cmd::ShareClip(rel) => match app.share_clip(&rel) {
            Ok(new) => {
                v.file = Some(app.project.root.join(&new));
                browser::reveal_clip(ctx, v, &new);
            }
            Err(e) => app.message = Some(e),
        },
        Cmd::DeleteClip(rel) => v.ask = Some(Ask::DeleteClip(rel)),
        Cmd::EditPatch(name) => {
            app.ui.preset = Some(name);
            app.ui.device = None;
            app.set_page(Page::Instruments);
        }
        Cmd::DuplicatePatch(name) => {
            if let Some(new) = app.duplicate_preset(&name) {
                v.file = Some(browser::patch_path(app, &new));
            }
        }
        Cmd::DeletePatch(name) => v.deleting = Some((name, None)),
        Cmd::SwapPatch(name) => {
            let (Some(i), Some(mut b)) = (selected(app).first().copied(), one_selected(app)) else { return };
            if let BlockKind::Preset(p) = &mut b.kind {
                p.name = name;
                blocks::fit(app, p);
            }
            edit(app, v, "Swap patch", "changed", |s, sc| {
                if let Some(x) = s.timeline_mut(sc).and_then(|t| t.blocks.get_mut(i)) {
                    *x = b;
                }
            });
        }
        Cmd::AddPatchFile(path) => browser::add_patch_file(ctx, app, v, &path),
        Cmd::AddDevice(id) => {
            let name = backline_devices::info(&id).map_or_else(|| id.clone(), |i| i.name.to_string());
            let p = Preset { chain: vec![crate::chain::device_slot(&id)], ..Default::default() };
            app.add_patch(&name, p, usize::MAX);
        }
        Cmd::OpenScene(name) => {
            let song = app.ui.open.clone();
            app.cue(song.as_deref(), Some(&name));
        }
        Cmd::ShowBlock(song, scene, i) => {
            app.set_page(Page::Songs);
            if app.ui.open.as_ref() != Some(&song) {
                app.open_song(&song);
            }
            if app.ui.scene != scene {
                app.cue(Some(&song), scene.as_deref());
            }
            app.ui.blocks = vec![i];
            app.ui.range = None;
            v.tl.reveal = Some(timeline::Reveal::Selection);
        }
        Cmd::OpenSongScene(song, name) => {
            app.set_page(Page::Songs);
            if app.ui.open.as_ref() != Some(&song) {
                app.open_song(&song);
            }
            app.cue(Some(&song), Some(&name));
        }
        Cmd::RenameScene(name) => name_scene(v, &name),
        Cmd::DuplicateScene(name) => {
            edit(app, v, "Duplicate scene", "duplicated", |s, _| s.duplicate_scene(&name));
        }
        Cmd::DeleteScene(name) => {
            if app.ui.scene.as_deref() == Some(&name) {
                let song = app.ui.open.clone();
                app.cue(song.as_deref(), None);
            }
            edit(app, v, "Delete scene", "deleted", |s, _| s.remove_scene(&name));
        }
        _ => {}
    }
}

/// "Added Lighthouse to Demo, with Rhodes and 3 clips".
fn added_text(app: &App, done: &backline_app::Imported) -> String {
    let mut with = done.patches.clone();
    match done.clips {
        0 => {}
        1 => with.push("1 clip".into()),
        n => with.push(format!("{n} clips")),
    }
    format!("Added {} to {}, with {}", done.song, app.project.name(), list_names(&with))
}

fn duplicate(app: &mut App, v: &mut View, unique: bool) {
    let done = if let Some((a, z)) = app.ui.range {
        edit(app, v, "Duplicate", "duplicated", |s, sc| {
            let blocks = s.extract(sc, a, z);
            s.paste(sc, &blocks, z, None)
        })
    } else {
        let which = selected(app);
        edit(app, v, "Duplicate", "duplicated", |s, sc| {
            let Some(t) = s.timeline(sc) else { return Vec::new() };
            let clip = clip_of(t, s, &which);
            let start = which.iter().filter_map(|i| t.blocks.get(*i)).map(|b| b.at).fold(f64::INFINITY, f64::min);
            s.paste(sc, &clip.blocks, start + clip.len, None)
        })
    };
    if let Some(added) = done {
        if unique {
            make_unique(app, v, &added, "Duplicate");
        }
        app.ui.blocks = added;
        app.ui.range = None;
        v.tl.reveal = Some(timeline::Reveal::Selection);
    }
}

/// Splits what's selected at the playhead, or a time selection's edges.
fn split(app: &mut App, v: &mut View) {
    let n = timeline(app).map_or(0, |t| t.blocks.len());
    if let Some((a, z)) = app.ui.range {
        let all: Vec<usize> = (0..n).collect();
        edit(app, v, "Split", "split", |s, sc| {
            s.split(sc, &all, a);
            s.split(sc, &(0..s.timeline(sc).map_or(0, |t| t.blocks.len())).collect::<Vec<_>>(), z);
        });
        return;
    }
    let which = selected(app);
    let beat = app.engine.shared().beat();
    if let Some(added) = edit(app, v, "Split", "split", |s, sc| s.split(sc, &which, beat)) {
        app.ui.blocks.extend(added);
    }
}

/// Blocks `which` get their own: a MIDI clip a copy of its notes in the song's folder, a scene a
/// copy of the scene. `label`: the undo step, which an edit just made with it joins.
fn make_unique(app: &mut App, v: &mut View, which: &[usize], label: &'static str) {
    let Some(song) = app.ui.open.clone() else { return };
    let Some(t) = timeline(app) else { return };
    let files: Vec<(usize, String)> = which
        .iter()
        .filter_map(|i| match &t.blocks.get(*i)?.kind {
            BlockKind::Midi(m) => Some((*i, m.file.clone())),
            _ => None,
        })
        .collect();
    let mut copies = Vec::with_capacity(files.len());
    for (i, file) in files {
        app.open_notes(&file);
        match app.copy_clip(&file, Some(&song_dir(&song))) {
            Ok(new) => copies.push((i, new)),
            Err(e) => {
                app.message = Some(e);
                return;
            }
        }
    }
    let which = which.to_vec();
    edit(app, v, label, "made unique", |s, sc| {
        for (i, new) in copies {
            if let Some(BlockKind::Midi(m)) = s.timeline_mut(sc).and_then(|t| t.blocks.get_mut(i)).map(|b| &mut b.kind)
            {
                m.file = new;
            }
        }
        for i in which {
            s.make_unique(sc, i);
        }
    });
}

/// The file a clip block plays.
pub(crate) fn clip_file(b: &Block) -> Option<String> {
    match &b.kind {
        BlockKind::Audio(a) => Some(a.file.clone()),
        BlockKind::Midi(m) => Some(m.file.clone()),
        _ => None,
    }
}

/// A clip's name without its extension: what renaming it types over.
pub(crate) fn file_stem(file: &str) -> String {
    std::path::Path::new(file).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Swaps the file of the selected clips.
fn replace_file(app: &mut App, v: &mut View, services: &Services) {
    let Some(path) = services.pick_file.as_ref().and_then(|p| p("Replace file")) else { return };
    let rel = match songs::import_clip(app, &path.to_string_lossy()) {
        Ok(rel) => rel,
        Err(e) => {
            app.message = Some(e);
            return;
        }
    };
    let which = selected(app);
    edit(app, v, "Replace file", "replaced", |s, sc| {
        let Some(t) = s.timeline_mut(sc) else { return };
        for i in &which {
            match t.blocks.get_mut(*i).map(|b| &mut b.kind) {
                Some(BlockKind::Audio(a)) if !is_midi(&rel) => a.file = rel.clone(),
                Some(BlockKind::Midi(m)) if is_midi(&rel) => m.file = rel.clone(),
                _ => {}
            }
        }
    });
}

/// "2.3" for people.
pub(crate) fn place(map: &TempoMap, beat: f64) -> String {
    let (bar, b) = map.bar_beat(beat + 1e-9);
    format!("{bar}.{}", b.floor() as i64)
}

/// Bars a stretch of time spans, for titles: "Bars 7 to 11".
pub(crate) fn span_text(map: &TempoMap, a: f64, z: f64) -> String {
    format!("Bars {} to {}", map.bar_beat(a + 1e-9).0, map.bar_beat(z - 1e-9).0 + 1)
}

/// Cut, Copy, Duplicate, Delete. `linked`: what's selected can share what it plays (MIDI clips,
/// scenes), so Duplicate says which way.
fn std_rows(rows: &mut Vec<Row>, linked: bool) {
    rows.push(item(Icon::Cut, "Cut", Cmd::Cut).key(key("X")).row());
    rows.push(item(Icon::Copy, "Copy", Cmd::Copy).key(key("C")).row());
    if linked {
        rows.push(item(Icon::Duplicate, "Duplicate linked", Cmd::Duplicate).key(key("D")).row());
        rows.push(item(Icon::Duplicate, "Duplicate unique", Cmd::DuplicateUnique).key(alt_key("D")).row());
    } else {
        rows.push(item(Icon::Duplicate, "Duplicate", Cmd::Duplicate).key(key("D")).row());
    }
    rows.push(item(Icon::Trash, "Delete", Cmd::Delete).key("Del").row());
}

/// How many blocks of the project play clip `file`.
pub(crate) fn plays(app: &App, file: &str) -> usize {
    let timelines = app.project.songs.values().flat_map(|s| std::iter::once(&s.main).chain(s.scenes.values()));
    timelines.flat_map(|t| &t.blocks).filter(|b| clip_file(b).as_deref() == Some(file)).count()
}

/// Whether a block shares what it plays with its copies.
fn links(b: &Block) -> bool {
    matches!(b.kind, BlockKind::Midi(_) | BlockKind::Scene(_))
}

fn group_row() -> Row {
    item(Icon::Scene, "Group to scene", Cmd::Group).key(key("G")).row()
}

fn deactivate_row(off: bool) -> Row {
    let text = if off { "Activate" } else { "Deactivate" };
    item(Icon::Power, text, Cmd::Deactivate).key("0").row()
}

fn shift_key(k: &str) -> String {
    if cfg!(target_os = "macos") { format!("⌘Shift+{k}") } else { format!("Ctrl+Shift+{k}") }
}

fn alt_key(k: &str) -> String {
    if cfg!(target_os = "macos") { format!("⌘Option+{k}") } else { format!("Ctrl+Alt+{k}") }
}

/// The menu of an empty spot.
pub(crate) fn empty_menu(app: &App, v: &View, pos: Pos2, spot: Spot, services: &Services) -> Menu {
    let patches: Vec<Row> = app
        .project
        .patch_order()
        .into_iter()
        .map(|n| item(Icon::Keyboard, &n, Cmd::AddPatch(n.clone(), spot)).row())
        .collect();
    let song_name = app.ui.open.clone().unwrap_or_default();
    let mut audio: Vec<Row> = app
        .clips
        .iter()
        .filter(|c| !is_midi(c) && clip_song(c).is_none_or(|s| s == song_name))
        .map(|c| item(Icon::Audio, songs::stem(c), Cmd::AddClip(c.clone(), spot)).row())
        .collect();
    if services.pick_file.is_some() {
        if !audio.is_empty() {
            audio.push(Row::Sep);
        }
        audio.push(item(Icon::Folder, "Choose file…", Cmd::AddFile(spot)).row());
    }
    let song = app.ui.open.as_ref().and_then(|s| app.project.songs.get(s));
    let here = app.ui.scene.clone();
    let mut scenes: Vec<Row> = song
        .map(|s| {
            s.scenes
                .keys()
                .filter(|n| Some(*n) != here.as_ref())
                .map(|n| item(Icon::Scene, n, Cmd::AddScene(n.clone(), spot)).row())
                .collect()
        })
        .unwrap_or_default();
    if !scenes.is_empty() {
        scenes.push(Row::Sep);
    }
    scenes.push(item(Icon::Plus, "New scene", Cmd::NewScene(spot)).row());
    let mut rows = Vec::new();
    if !patches.is_empty() {
        rows.push(sub(Icon::Keyboard, "Add patch change", patches).row());
    }
    rows.push(item(Icon::Tempo, "Add tempo change", Cmd::AddTempo(spot)).row());
    rows.push(item(Icon::Midi, "Add MIDI clip", Cmd::AddMidi(spot)).key(shift_key("M")).row());
    if !audio.is_empty() {
        rows.push(sub(Icon::Audio, "Add audio clip", audio).row());
    }
    rows.push(sub(Icon::Scene, "Add scene", scenes).row());
    rows.push(Row::Sep);
    rows.push(item(Icon::Silence, "Insert silence…", Cmd::InsertSilence(spot.beat)).key(key("I")).row());
    rows.push(Row::Sep);
    let paste = item(Icon::Paste, "Paste", Cmd::Paste(Some(spot))).key(key("V"));
    rows.push(if v.tl.clip.is_some() { paste.row() } else { paste.off("Nothing copied yet").row() });
    rows.push(item(Icon::All, "Select all", Cmd::SelectAll).key(key("A")).row());
    Menu::new(pos, 244.0, rows)
}

/// Split's row: which blocks the playhead crosses, or why it can't.
fn split_row(app: &App, song: &Song, which: &[usize], map: &TempoMap) -> Row {
    let scene = app.ui.scene.as_deref();
    let beat = app.engine.shared().beat();
    let crossed = which.iter().filter(|i| song.can_split(scene, **i, beat)).count();
    let name = if crossed > 1 || (crossed == 1 && which.len() > 1) {
        format!("Split {crossed} {} at playhead", if crossed == 1 { "block" } else { "blocks" })
    } else {
        "Split at playhead".to_string()
    };
    let row = item(Icon::Split, name, Cmd::Split).key(key("E")).preview();
    if crossed > 0 {
        return row.row();
    }
    let what = match which {
        [i] => song.timeline(scene).and_then(|t| t.blocks.get(*i)).map_or(String::new(), block_name),
        _ => format!("{} blocks", which.len()),
    };
    row.off(format!("The playhead ({}) isn't inside {what}", place(map, beat))).row()
}

/// What a block is called.
pub(crate) fn block_name(b: &Block) -> String {
    match &b.kind {
        BlockKind::Preset(p) => p.name.clone(),
        BlockKind::Audio(a) => songs::stem(&a.file),
        BlockKind::Midi(m) => songs::stem(&m.file),
        BlockKind::Tempo(t) => t.label(),
        BlockKind::Scene(s) => s.clone(),
    }
}

/// The menu of the selected blocks.
/// Loop, for a scene's tab.
pub(crate) fn loop_scene_row(app: &App, name: &str) -> Row {
    let looped =
        app.ui.open.as_ref().and_then(|s| app.project.songs.get(s)?.scenes.get(name)).is_some_and(|t| t.looped);
    item(Icon::Loop, "Loop", Cmd::LoopScene(name.to_string())).check(looped).row()
}

pub(crate) fn block_menu(app: &App, pos: Pos2) -> Option<Menu> {
    let song = app.project.songs.get(app.ui.open.as_ref()?)?;
    let scene = app.ui.scene.as_deref();
    let t = song.timeline(scene)?;
    let which = selected(app);
    let map = song.tempo_map(scene).unwrap_or_default();
    let off = which.iter().filter_map(|i| t.blocks.get(*i)).all(|b| b.off);
    let mut rows = Vec::new();
    if let [i] = which.as_slice() {
        let b = t.blocks.get(*i)?;
        match &b.kind {
            BlockKind::Audio(_) | BlockKind::Midi(_) => {
                let looped = matches!(&b.kind, BlockKind::Audio(a) if a.looped)
                    || matches!(&b.kind, BlockKind::Midi(m) if m.looped);
                rows.push(Row::Title(block_name(b)));
                rows.push(item(Icon::Pencil, "Rename", Cmd::RenameClip).key(key("R")).row());
                if let BlockKind::Midi(m) = &b.kind {
                    let unique = item(Icon::Duplicate, "Make unique", Cmd::MakeUnique);
                    let shared = plays(app, &m.file) > 1;
                    rows.push(if shared { unique.row() } else { unique.off("No other block plays its notes").row() });
                }
                rows.push(Row::Sep);
                rows.push(split_row(app, song, &which, &map));
                rows.push(Row::Sep);
                std_rows(&mut rows, links(b));
                rows.push(Row::Sep);
                rows.push(group_row());
                rows.push(item(Icon::Loop, "Loop", Cmd::ToggleLoop).check(looped).row());
                rows.push(deactivate_row(off));
                rows.push(Row::Sep);
                rows.push(item(Icon::Replace, "Replace file…", Cmd::ReplaceFile).row());
                rows.push(item(Icon::Search, "Show in Files", Cmd::ShowInFiles).row());
                return Some(Menu::new(pos, 270.0, rows));
            }
            BlockKind::Scene(name) => {
                let uses: Vec<String> =
                    song.scene_starts(name).iter().map(|b| map.bar_beat(*b).0.to_string()).collect();
                let title = match uses.as_slice() {
                    [] => name.clone(),
                    [one] => format!("{name} · used at bar {one}"),
                    many => format!("{name} · used at bars {}", list_names(many)),
                };
                rows.push(Row::Title(title));
                rows.push(item(Icon::Open, "Open", Cmd::OpenScene(name.clone())).key("Double-click").row());
                rows.push(item(Icon::Pencil, "Rename", Cmd::RenameScene(name.clone())).key(key("R")).row());
                rows.push(item(Icon::Duplicate, "Make unique", Cmd::MakeUnique).row());
                rows.push(item(Icon::Ungroup, "Ungroup", Cmd::Ungroup).key(shift_key("G")).row());
                rows.push(Row::Sep);
                rows.push(split_row(app, song, &which, &map));
                std_rows(&mut rows, true);
                rows.push(Row::Sep);
                let looped = song.scenes.get(name).is_some_and(|t| t.looped);
                rows.push(item(Icon::Loop, "Loop", Cmd::ToggleLoop).check(looped).row());
                rows.push(deactivate_row(off));
                return Some(Menu::new(pos, 280.0, rows));
            }
            BlockKind::Tempo(tempo) => {
                rows.push(Row::Title(tempo.label()));
                if tempo.is_curve() {
                    rows.push(item(Icon::Point, "Add point at playhead", Cmd::AddPoint).row());
                    rows.push(item(Icon::Flag, "Make it a flag", Cmd::MakeFlag).row());
                    rows.push(split_row(app, song, &which, &map));
                } else {
                    rows.push(item(Icon::Point, "Add point", Cmd::AddPoint).row());
                }
                rows.push(Row::Sep);
                std_rows(&mut rows, false);
                rows.push(Row::Sep);
                rows.push(deactivate_row(off));
                return Some(Menu::new(pos, 270.0, rows));
            }
            BlockKind::Preset(p) => {
                rows.push(Row::Title(p.name.clone()));
                rows.push(item(Icon::Open, "Edit patch", Cmd::EditPatch(p.name.clone())).row());
                rows.push(Row::Sep);
                std_rows(&mut rows, false);
                rows.push(Row::Sep);
                rows.push(deactivate_row(off));
                return Some(Menu::new(pos, 240.0, rows));
            }
        }
    }
    rows.push(Row::Title(format!("{} blocks", which.len())));
    rows.push(split_row(app, song, &which, &map));
    rows.push(Row::Sep);
    std_rows(&mut rows, which.iter().filter_map(|i| t.blocks.get(*i)).any(links));
    rows.push(Row::Sep);
    rows.push(group_row());
    rows.push(deactivate_row(off));
    Some(Menu::new(pos, 250.0, rows))
}

/// The menu of the time selection.
pub(crate) fn range_menu(app: &App, v: &View, pos: Pos2, (a, z): (f64, f64)) -> Menu {
    let map = tempo(app);
    let bars = map.bar_beat(z - 1e-9).0 + 1 - map.bar_beat(a + 1e-9).0;
    let unit = if bars == 1 { "bar" } else { "bars" };
    let paste = item(Icon::Paste, "Paste time", Cmd::PasteTime).key(shift_key("V"));
    let rows = vec![
        Row::Title(format!("{} · {bars} {unit}", span_text(&map, a, z))),
        item(Icon::Loop, "Loop selection", Cmd::LoopRange).key(key("L")).check(app.ui.looping).row(),
        item(Icon::Split, "Split at edges", Cmd::Split).key(key("E")).row(),
        item(Icon::Scene, "Group to scene", Cmd::Group).key(key("G")).row(),
        Row::Sep,
        item(Icon::Cut, "Cut", Cmd::Cut).key(key("X")).row(),
        item(Icon::Copy, "Copy", Cmd::Copy).key(key("C")).row(),
        item(Icon::Duplicate, "Duplicate", Cmd::Duplicate).key(key("D")).row(),
        item(Icon::Trash, "Delete", Cmd::Delete).key("Del").row(),
        Row::Sep,
        item(Icon::Silence, "Insert silence", Cmd::InsertSilence(a)).key(key("I")).row(),
        item(Icon::Cut, "Cut time", Cmd::CutTime).key(shift_key("X")).row(),
        if v.tl.clip.is_some() { paste.row() } else { paste.off("Nothing copied yet").row() },
        item(Icon::Duplicate, "Duplicate time", Cmd::DuplicateTime).key(shift_key("D")).row(),
        item(Icon::DeleteTime, "Delete time", Cmd::DeleteTime).key(shift_key("Del")).row(),
        Row::Sep,
        item(Icon::Zoom, "Zoom to selection", Cmd::ZoomRange).key("Z").row(),
    ];
    Menu::new(pos, 262.0, rows)
}

/// The timeline's keys. Single keys never fire while typing.
pub(crate) fn keys(ctx: &Context, app: &mut App, v: &mut View, services: &Services) {
    if ctx.egui_wants_keyboard_input() || v.menu.is_some() || v.ask.is_some() || v.deleting.is_some() {
        return;
    }
    // Copy, Cut and Paste arrive as events of their own from the window.
    let (cut, copied, pasted, shift) = ctx.input(|i| {
        let mut out = (false, false, None, i.modifiers.shift);
        for e in &i.events {
            match e {
                Event::Cut => out.0 = true,
                Event::Copy => out.1 = true,
                Event::Paste(text) => out.2 = Some(text.clone()),
                _ => {}
            }
        }
        out
    });
    let press = |m: Modifiers, k: Key| ctx.input_mut(|i| i.consume_key(m, k));
    let ctrl = Modifiers::COMMAND;
    if press(ctrl, Key::PageUp) {
        next_tab(app, -1);
    } else if press(ctrl, Key::PageDown) {
        next_tab(app, 1);
    }
    if v.tl.pane != Pane::Timeline {
        return;
    }
    if let Some(text) = &pasted
        && let Ok(clip) = serde_json::from_str::<Clipboard>(text)
    {
        v.tl.clip = Some(clip);
    }
    let both = Modifiers::COMMAND | Modifiers::SHIFT;
    if press(ctrl | Modifiers::ALT, Key::Num3) {
        v.tl.editor_hidden = !v.tl.editor_hidden;
    }
    let mut c = None;
    if cut || press(ctrl, Key::X) || press(both, Key::X) {
        c = Some(if shift { Cmd::CutTime } else { Cmd::Cut });
    }
    if copied || press(ctrl, Key::C) {
        c = Some(Cmd::Copy);
    }
    if pasted.is_some() || press(ctrl, Key::V) || press(both, Key::V) {
        c = Some(if shift { Cmd::PasteTime } else { Cmd::Paste(None) });
    }
    let playhead = app.engine.shared().beat();
    let delete_keys = |m: Modifiers| press(m, Key::Delete) || press(m, Key::Backspace);
    if press(both, Key::D) {
        c = Some(Cmd::DuplicateTime);
    } else if press(ctrl | Modifiers::ALT, Key::D) {
        c = Some(Cmd::DuplicateUnique);
    } else if press(ctrl, Key::D) {
        c = Some(Cmd::Duplicate);
    } else if delete_keys(both) {
        c = Some(Cmd::DeleteTime);
    } else if delete_keys(Modifiers::NONE) {
        c = Some(Cmd::Delete);
    } else if press(ctrl, Key::A) {
        c = Some(Cmd::SelectAll);
    } else if press(Modifiers::NONE, Key::Escape) {
        c = Some(Cmd::Clear);
    } else if press(ctrl, Key::E) {
        c = Some(Cmd::Split);
    } else if press(both, Key::G) {
        c = Some(Cmd::Ungroup);
    } else if press(ctrl, Key::G) {
        c = Some(Cmd::Group);
    } else if press(Modifiers::NONE, Key::Num0) {
        c = Some(Cmd::Deactivate);
    } else if press(both, Key::M) {
        c = Some(Cmd::AddMidi(Spot { beat: playhead, row: 0 }));
    } else if press(ctrl, Key::I) {
        c = Some(Cmd::InsertSilence(playhead));
    } else if press(ctrl, Key::L) {
        c = Some(Cmd::LoopRange);
    } else if press(Modifiers::NONE, Key::Z) {
        c = Some(Cmd::ZoomRange);
    } else if press(Modifiers::NONE, Key::X) {
        timeline::zoom_back(&mut v.tl);
    } else if press(ctrl, Key::Num1) {
        timeline::finer(&mut v.tl);
    } else if press(ctrl, Key::Num2) {
        timeline::coarser(&mut v.tl);
    } else if press(ctrl, Key::Num3) {
        v.tl.triplet = !v.tl.triplet;
    } else if press(ctrl, Key::Num4) {
        v.tl.snap_on = !v.tl.snap_on;
    } else if press(Modifiers::NONE, Key::Plus) || press(Modifiers::NONE, Key::Equals) {
        v.tl.zoom = (v.tl.zoom * 1.25).min(timeline::MAX_ZOOM);
    } else if press(Modifiers::NONE, Key::Minus) {
        v.tl.zoom = (v.tl.zoom / 1.25).max(timeline::MIN_ZOOM);
    } else if press(ctrl, Key::R) {
        match one_selected(app).map(|b| b.kind) {
            Some(BlockKind::Scene(s)) => c = Some(Cmd::RenameScene(s)),
            Some(BlockKind::Audio(_) | BlockKind::Midi(_)) => c = Some(Cmd::RenameClip),
            _ => {}
        }
    } else if press(Modifiers::NONE, Key::Enter) {
        if let Some(BlockKind::Scene(s)) = one_selected(app).map(|b| b.kind) {
            c = Some(Cmd::OpenScene(s));
        }
    } else if press(Modifiers::NONE, Key::ArrowLeft) {
        arrow(app, v, -1.0);
    } else if press(Modifiers::NONE, Key::ArrowRight) {
        arrow(app, v, 1.0);
    }
    if let Some(c) = c {
        run(ctx, app, v, services, c);
    }
}

/// The tab `step` away from this one, going around.
fn next_tab(app: &mut App, step: isize) {
    let Some(name) = app.ui.open.clone() else { return };
    let Some(song) = app.project.songs.get(&name) else { return };
    let tabs: Vec<Option<String>> = std::iter::once(None).chain(song.scenes.keys().cloned().map(Some)).collect();
    let here = tabs.iter().position(|t| *t == app.ui.scene).unwrap_or(0) as isize;
    let to = (here + step).rem_euclid(tabs.len() as isize) as usize;
    if let Some(tab) = tabs.get(to) {
        app.cue(Some(&name), tab.as_deref());
    }
}

fn one_selected(app: &App) -> Option<Block> {
    match selected(app).as_slice() {
        [i] => timeline(app)?.blocks.get(*i).cloned(),
        _ => None,
    }
}

/// ← → move what's selected a grid step; the playhead once the ruler was clicked, or with nothing
/// selected.
fn arrow(app: &mut App, v: &mut View, dir: f64) {
    if !v.tl.arrows_playhead && !app.ui.blocks.is_empty() {
        nudge(app, v, dir);
        return;
    }
    let beat = timeline::step(&v.tl, &tempo(app), app.engine.shared().beat(), dir);
    app.engine.seek(beat);
    v.start = beat;
    v.tl.reveal = Some(timeline::Reveal::Beat(beat));
}

/// Moves what's selected one grid step.
fn nudge(app: &mut App, v: &mut View, dir: f64) {
    let map = tempo(app);
    let which = selected(app);
    let step = timeline::grid(&v.tl, &map, 0.0).max(0.25) * dir;
    edit(app, v, "Move block", "moved", |s, sc| {
        let Some(t) = s.timeline_mut(sc) else { return };
        for i in &which {
            if let Some(b) = t.blocks.get_mut(*i) {
                b.at = (b.at + step).max(0.0);
            }
        }
    });
}

/// What is being asked, as dialogs.
pub(crate) fn dialogs(ctx: &Context, app: &mut App, v: &mut View) {
    match &v.ask {
        Some(Ask::Silence { at, beats }) => silence(ctx, app, v, *at, *beats),
        Some(Ask::DeleteSong(name)) => {
            let name = name.clone();
            let lists = app.setlists_with(&name);
            let body = match lists.as_slice() {
                [] => format!("Deletes songs/{name}."),
                [one] => format!("It's in the setlist {one} and will be taken out of it."),
                many => format!("It's in the setlists {} and will be taken out of them.", list_names(many)),
            };
            confirm(ctx, v, &name, &body, |v| {
                app.delete_song(&name);
                say(v, format!("Deleted {name}"));
            });
        }
        Some(Ask::Adopt(p)) => adopt(ctx, app, v, p.clone()),
        Some(Ask::DeleteClip(rel)) => {
            let rel = rel.clone();
            let songs_using = app.clip_songs(&rel);
            let body = match songs_using.as_slice() {
                [] => "No song uses it.".to_string(),
                many => format!("Its blocks in {} go too.", list_names(many)),
            };
            let name = songs::stem(&rel);
            confirm(ctx, v, &name, &body, |v| match app.delete_clip(&rel) {
                Ok(()) => say(v, format!("Deleted {name}")),
                Err(e) => app.message = Some(e),
            });
        }
        None => {}
    }
}

/// Clips of another song's folder: a copy for this song, or nothing.
fn adopt(ctx: &Context, app: &mut App, v: &mut View, mut p: Placing) {
    let song = app.ui.open.clone().unwrap_or_default();
    let clips = app.foreign_clips(&song, &p.blocks);
    let names: Vec<String> = clips.iter().map(|c| songs::stem(c)).collect();
    let mut owners: Vec<String> = clips.iter().filter_map(|c| clip_song(c)).map(String::from).collect();
    owners.dedup();
    let (verb, yes) = if clips.len() == 1 { ("belongs", "Make a copy") } else { ("belong", "Make copies") };
    let mut answer = None;
    let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(18);
    let modal = egui::Modal::new(egui::Id::unique("adopt_clips")).frame(frame).show(ctx, |ui| {
        let keys = widgets::Confirm::read(ui, "adopt");
        ui.set_width(380.0);
        ui.spacing_mut().item_spacing.y = 10.0;
        ui.label(theme::t(format!("Copy into {song}?"), 16.0, 650.0));
        let body = format!("{} {verb} to {}.", list_names(&names), list_names(&owners));
        ui.add(egui::Label::new(theme::t(body, 13.5, 400.0).color(theme::text2())).wrap());
        ui.add_space(4.0);
        ui.horizontal(|ui| answer = keys.buttons_as(ui, yes, false));
    });
    if modal.should_close() && answer.is_none() {
        answer = Some(false);
    }
    match answer {
        Some(true) => {
            v.ask = None;
            match app.adopt_clips(&song, &mut p.blocks) {
                Ok(()) => {
                    put(app, v, p);
                    say(v, format!("Copied {} into {song}", list_names(&names)));
                }
                Err(e) => app.message = Some(e),
            }
        }
        Some(false) => v.ask = None,
        None => {}
    }
}

/// "Delete X?" with Cancel and Delete: the same dialog as a patch's.
fn confirm(ctx: &Context, v: &mut View, name: &str, body: &str, go: impl FnOnce(&mut View)) {
    let mut answer = None;
    let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(18);
    let modal = egui::Modal::new(egui::Id::unique("delete_file")).frame(frame).show(ctx, |ui| {
        let keys = widgets::Confirm::read(ui, name);
        ui.set_width(380.0);
        ui.spacing_mut().item_spacing.y = 10.0;
        ui.label(theme::t(format!("Delete {name}?"), 16.0, 650.0));
        ui.add(egui::Label::new(theme::t(body, 13.5, 400.0).color(theme::text2())).wrap());
        ui.add_space(4.0);
        ui.horizontal(|ui| answer = keys.buttons(ui, "Delete"));
    });
    if modal.should_close() && answer.is_none() {
        answer = Some(false);
    }
    match answer {
        Some(true) => {
            v.ask = None;
            go(v);
        }
        Some(false) => v.ask = None,
        None => {}
    }
}

/// Insert silence with no time selection: how much?
fn silence(ctx: &Context, app: &mut App, v: &mut View, at: f64, mut beats: f64) {
    let map = tempo(app);
    let bar = bar_len(map.sig_at(at));
    let (mut go, mut cancel) = (false, false);
    let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(14);
    let modal = egui::Modal::new(egui::Id::unique("insert_silence")).frame(frame).show(ctx, |ui| {
        ui.set_width(312.0);
        ui.spacing_mut().item_spacing.y = 10.0;
        ui.label(theme::t(format!("Insert silence at bar {}", map.bar_beat(at + 1e-9).0), 14.0, 600.0));
        ui.horizontal(|ui| {
            let bars = (beats / bar).round();
            let text = if bars == 1.0 { "1 bar".to_string() } else { format!("{bars:.0} bars") };
            beats = f64::from(widgets::whole(ui, bars as i32, 1, 1..=9999, &text, 120.0)) * bar;
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                go = widgets::button(ui, widgets::Look::Secondary, None, "Insert", 30.0).clicked();
                cancel = widgets::button(ui, widgets::Look::Secondary, None, "Cancel", 30.0).clicked();
            });
        });
    });
    go |= ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
    if go {
        v.ask = None;
        edit(app, v, "Insert silence", "inserted", |s, sc| s.insert_time(sc, at, beats));
    } else if cancel || modal.should_close() {
        v.ask = None;
    } else {
        v.ask = Some(Ask::Silence { at, beats });
    }
}

/// A quick action: label, icon, command, enabled.
pub(crate) type Quick = (&'static str, Option<Icon>, Cmd, bool);

/// The quick actions of the blocks selected.
pub(crate) fn quick_blocks(app: &App) -> Vec<Quick> {
    let song = app.ui.open.as_ref().and_then(|s| app.project.songs.get(s));
    let beat = app.engine.shared().beat();
    let scene = app.ui.scene.as_deref();
    let can_split = song.is_some_and(|s| selected(app).iter().any(|i| s.can_split(scene, *i, beat)));
    vec![
        ("Cut", None, Cmd::Cut, true),
        ("Copy", None, Cmd::Copy, true),
        ("Duplicate", None, Cmd::Duplicate, true),
        ("Delete", None, Cmd::Delete, true),
        ("Split", Some(Icon::Split), Cmd::Split, can_split),
    ]
}

/// The quick actions of the time selection.
pub(crate) fn quick_range() -> Vec<Quick> {
    vec![
        ("Delete", None, Cmd::Delete, true),
        ("Delete time", None, Cmd::DeleteTime, true),
        ("Duplicate", None, Cmd::Duplicate, true),
        ("Loop", None, Cmd::LoopRange, true),
    ]
}
