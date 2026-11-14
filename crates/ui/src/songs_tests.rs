//! The Songs page, driven with real pointer and key events.

use crate::{Services, Shell};
use backline_app::{App, Page};
use backline_engine::Engine;
use backline_model::{Block, BlockKind, MidiBlock, PresetBlock, Settings, Song, TempoBlock, TempoPoint, Timeline};
use egui::{CursorIcon, Key, Modifiers, PointerButton, Pos2, Rect, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use std::cell::Cell;
use std::sync::{Arc, Mutex};

type Shared = Arc<Mutex<App>>;

/// What the last frame showed that isn't in the project.
#[derive(Clone, Copy, Default)]
struct Seen {
    heard: Option<u8>,
    spot: Option<f64>,
    x: f32,
    zoom: f32,
    cursor: CursorIcon,
    /// The MIDI clip editor's time selection, zoom and scroll.
    range: Option<(f64, f64)>,
    clip_view: (f32, f32),
}

thread_local! {
    static SEEN: Cell<Seen> = Cell::default();
    /// The file selected in Files.
    static FILE: std::cell::RefCell<Option<std::path::PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// Where the lanes start on a 1400 wide window with Files open, and how they measure.
const LEFT: f32 = 221.0;
const PAD: f32 = 14.0;
const PX: f32 = 12.0;
const TOP: f32 = 188.0;
const RULER: f32 = 40.0;
const LANE: f32 = 72.0;

fn beat_x(beat: f32) -> f32 {
    LEFT + PAD + beat * PX
}

fn lane_y(row: f32) -> f32 {
    TOP + RULER + row * LANE + LANE / 2.0
}

fn setup(test: &str, song: Option<&str>, touch: bool) -> (Shared, Harness<'static>) {
    let dir = std::env::temp_dir().join(format!("backline-songs-{test}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    backline_app::demo::write(&dir).unwrap();
    let settings = Settings::default();
    let mut app = App::open(&dir, settings.clone(), Engine::offline(&settings)).unwrap();
    app.ui.page = Page::Songs;
    if let Some(s) = song {
        app.open_song(s);
    }
    let app = Arc::new(Mutex::new(app));
    let services = Services { touch, ..Default::default() };
    let mut shell = Shell::new(Arc::clone(&app), services);
    let builder = Harness::builder().with_size([1400.0, 900.0]).with_step_dt(1.0 / 60.0);
    let mut h = builder.with_accessibility_check(false).build_ui(move |ui| {
        crate::install(ui.ctx());
        shell.ui(ui);
        let (tl, heard, range) = (&shell.view.tl, shell.view.midi.heard(), shell.view.midi.range());
        let cursor = ui.ctx().output(|o| o.cursor_icon);
        let clip_view = shell.view.midi.view();
        SEEN.set(Seen { heard, spot: tl.spot.map(|s| s.beat), x: tl.x, zoom: tl.zoom, cursor, range, clip_view });
        FILE.set(shell.view.file.clone());
    });
    h.run_steps(4);
    (app, h)
}

/// The song in the tests below holds just `blocks`.
fn with_blocks(app: &Shared, h: &mut Harness, blocks: Vec<Block>) {
    let mut a = app.lock().unwrap();
    let name = a.ui.open.clone().unwrap();
    a.project.songs.get_mut(&name).unwrap().main.blocks = blocks;
    a.commit("Test");
    drop(a);
    h.run_steps(3);
}

/// Goes through `f` with the left or middle button down, from `from` to `to`.
fn hold(h: &mut Harness, button: PointerButton, from: Pos2, to: Pos2, f: impl FnOnce(&mut Harness)) {
    let modifiers = Modifiers::NONE;
    h.hover_at(from);
    h.run_steps(2);
    h.event(egui::Event::PointerButton { pos: from, button, pressed: true, modifiers });
    h.run_steps(1);
    for k in 1..=6 {
        h.hover_at(from + (to - from) * (k as f32 / 6.0));
        h.run_steps(1);
    }
    f(h);
    h.event(egui::Event::PointerButton { pos: to, button, pressed: false, modifiers });
    h.run_steps(3);
}

fn song(app: &Shared) -> Song {
    let a = app.lock().unwrap();
    a.project.songs.get(a.ui.open.as_ref().unwrap()).unwrap().clone()
}

fn blocks(app: &Shared) -> Vec<usize> {
    app.lock().unwrap().ui.blocks.clone()
}

fn press(h: &mut Harness, at: Pos2, modifiers: Modifiers, button: PointerButton) {
    for pressed in [true, false] {
        h.event_modifiers(egui::Event::PointerButton { pos: at, button, pressed, modifiers }, modifiers);
    }
}

fn click_with(h: &mut Harness, at: Pos2, modifiers: Modifiers) {
    h.hover_at(at);
    h.run_steps(2);
    press(h, at, modifiers, PointerButton::Primary);
    h.run_steps(4);
}

fn click(h: &mut Harness, at: Pos2) {
    click_with(h, at, Modifiers::NONE);
}

fn double_click(h: &mut Harness, at: Pos2) {
    h.hover_at(at);
    // Clicks closer to the last ones would make a triple click.
    h.run_steps(30);
    for _ in 0..2 {
        press(h, at, Modifiers::NONE, PointerButton::Primary);
        h.run_steps(1);
    }
    h.run_steps(4);
}

fn drag(h: &mut Harness, from: Pos2, to: Pos2) {
    h.hover_at(from);
    h.run_steps(1);
    h.drag_at(from);
    h.run_steps(1);
    for k in 1..=6 {
        h.hover_at(from + (to - from) * (k as f32 / 6.0));
        h.run_steps(1);
    }
    h.drop_at(to);
    h.run_steps(3);
}

fn menu(h: &mut Harness, at: Pos2) {
    h.hover_at(at);
    h.run_steps(2);
    press(h, at, Modifiers::NONE, PointerButton::Secondary);
    h.run_steps(4);
}

/// A row of Files: the lowest of what has that name.
fn file_row(h: &Harness, name: &str) -> Rect {
    let mut all: Vec<Rect> = h.query_all_by_label(name).map(|n| n.rect()).collect();
    all.sort_by(|a, b| a.top().total_cmp(&b.top()));
    *all.last().unwrap()
}

/// Waits for the audio thread (a timer here) to take what it was told.
fn settle(h: &mut Harness) {
    std::thread::sleep(std::time::Duration::from_millis(60));
    h.run_steps(2);
}

fn pick(h: &mut Harness, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(4);
}

fn has(h: &Harness, label: &str) -> bool {
    h.query_all_by_label(label).next().is_some()
}

fn key(h: &mut Harness, m: Modifiers, k: Key) {
    h.key_press_modifiers(m, k);
    h.run_steps(3);
}

#[test]
fn songs_open_empty_and_the_transport_lives_here() {
    let (app, mut h) = setup("blank", None, false);
    assert!(has(&h, "New song"));
    assert!(!has(&h, "Play"), "no transport without a song");
    let folder = file_row(&h, "Songs").center();
    click(&mut h, folder);
    let ballad = file_row(&h, "Ballad").center();
    double_click(&mut h, ballad);
    assert_eq!(app.lock().unwrap().ui.open.as_deref(), Some("Ballad"));
    assert!(has(&h, "Play"));
}

#[test]
fn tab_switches_songs_and_patches_and_each_stays_as_it_was() {
    let (app, mut h) = setup("tab", Some("Night Drive"), false);
    click(&mut h, pos2(beat_x(4.0), lane_y(1.0)));
    let selected = blocks(&app);
    assert_eq!(selected.len(), 1);
    h.key_press(Key::Tab);
    h.run_steps(3);
    assert_eq!(app.lock().unwrap().ui.page, Page::Instruments);
    assert!(!has(&h, "Back to start"), "the transport stays in Songs");
    h.key_press(Key::Tab);
    h.run_steps(3);
    let a = app.lock().unwrap();
    assert_eq!(a.ui.page, Page::Songs);
    assert_eq!(a.ui.open.as_deref(), Some("Night Drive"));
    assert_eq!(a.ui.blocks, selected);
}

#[test]
fn clicks_select_as_ableton_does() {
    let (app, mut h) = setup("select", Some("Night Drive"), false);
    let verse = pos2(beat_x(8.0), lane_y(1.0));
    let chorus = pos2(beat_x(24.0), lane_y(1.0));
    click(&mut h, verse);
    let first = blocks(&app);
    assert_eq!(first.len(), 1);
    click_with(&mut h, chorus, Modifiers::COMMAND);
    assert_eq!(blocks(&app).len(), 2, "Ctrl+click adds");
    click_with(&mut h, chorus, Modifiers::COMMAND);
    assert_eq!(blocks(&app), first, "and removes");
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(3);
    assert_eq!(blocks(&app).len(), song(&app).main.blocks.len());
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(blocks(&app).is_empty());
}

#[test]
fn a_drag_on_empty_space_draws_a_selection_rectangle() {
    let (app, mut h) = setup("marquee", Some("Night Drive"), false);
    drag(&mut h, pos2(beat_x(20.0), lane_y(2.0)), pos2(beat_x(38.0), lane_y(1.2)));
    assert_eq!(blocks(&app).len(), 2, "CHORUS and VERSE");
}

#[test]
fn dragging_a_block_moves_it_and_snaps() {
    let (app, mut h) = setup("move", Some("Night Drive"), false);
    let before = song(&app);
    let i = before.main.blocks.iter().position(|b| matches!(b.kind, BlockKind::Audio(_))).unwrap();
    drag(&mut h, pos2(beat_x(20.0), lane_y(3.0)), pos2(beat_x(24.1), lane_y(3.0)));
    assert_eq!(song(&app).main.blocks.get(i).unwrap().at, 4.0);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run_steps(3);
    assert_eq!(song(&app), before);
}

#[test]
fn tempo_changes_stop_against_each_other_seen_or_not() {
    let (app, mut h) = setup("stop", Some("Night Drive"), false);
    let i = {
        let mut a = app.lock().unwrap();
        let s = a.project.songs.get_mut("Night Drive").unwrap();
        s.main.blocks.push(Block::new(2, 40.0, 0.0, BlockKind::Tempo(TempoBlock::default())));
        a.commit("Add tempo");
        a.project.songs.get("Night Drive").unwrap().main.blocks.len() - 1
    };
    h.run_steps(3);
    // Past the curve's start: it stops one beat before it.
    drag(&mut h, pos2(beat_x(40.5), lane_y(2.0) - 20.0), pos2(beat_x(60.5), lane_y(2.0) - 20.0));
    assert_eq!(song(&app).main.blocks.get(i).unwrap().at, 55.0);
    assert!(song(&app).overlaps().is_empty());
    // Past its end it jumps free.
    drag(&mut h, pos2(beat_x(55.5), lane_y(2.0) - 20.0), pos2(beat_x(70.5), lane_y(2.0) - 20.0));
    assert_eq!(song(&app).main.blocks.get(i).unwrap().at, 70.0);
}

#[test]
fn right_clicks_open_the_menu_of_what_is_there() {
    let (app, mut h) = setup("menus", Some("Night Drive"), false);
    menu(&mut h, pos2(beat_x(30.0), lane_y(4.0)));
    for row in ["Add tempo change", "Add MIDI clip", "Insert silence…", "Select all"] {
        assert!(has(&h, row), "{row}");
    }
    pick(&mut h, "Add tempo change");
    assert_eq!(song(&app).main.blocks.last().unwrap().at, 30.0);
    let playhead = 2.0;
    app.lock().unwrap().engine.seek(playhead);
    settle(&mut h);
    menu(&mut h, pos2(beat_x(10.0), lane_y(3.0)));
    assert!(has(&h, "Split at playhead"), "a clip's menu leads with Split");
    assert!(has(&h, "Show in Files"));
    pick(&mut h, "Copy");
    assert!(app.lock().unwrap().ui.blocks.len() == 1);
}

#[test]
fn split_needs_the_playhead_inside_and_cuts_there() {
    let (app, mut h) = setup("split", Some("Night Drive"), false);
    let before = song(&app).main.blocks.len();
    click(&mut h, pos2(beat_x(62.0), lane_y(1.0) + 10.0));
    app.lock().unwrap().engine.seek(52.0);
    settle(&mut h);
    key(&mut h, Modifiers::COMMAND, Key::E);
    let s = song(&app);
    assert_eq!(s.main.blocks.len(), before + 1);
    let right = s.main.blocks.last().unwrap();
    assert_eq!((right.at, right.offset), (52.0, 4.0));
}

#[test]
fn a_time_selection_is_dragged_on_the_ruler_and_deleted() {
    let (app, mut h) = setup("range", Some("Night Drive"), false);
    let y = TOP + 10.0;
    drag(&mut h, pos2(beat_x(4.0), y), pos2(beat_x(8.0), y));
    assert_eq!(app.lock().unwrap().ui.range, Some((4.0, 8.0)));
    settle(&mut h);
    assert_eq!(app.lock().unwrap().engine.shared().beat(), 4.0, "the playhead goes to its start");
    let backing = |s: &Song| s.main.blocks.iter().filter(|b| matches!(b.kind, BlockKind::Audio(_))).count();
    assert_eq!(backing(&song(&app)), 1);
    h.key_press(Key::Delete);
    h.run_steps(3);
    assert_eq!(backing(&song(&app)), 2, "cut at the edges");
    assert_eq!(song(&app).len(None), 68.0, "the bars stay");
    key(&mut h, Modifiers::COMMAND | Modifiers::SHIFT, Key::Delete);
    assert_eq!(song(&app).len(None), 64.0, "Delete time takes them");
}

#[test]
fn group_to_scene_keeps_what_plays_and_names_it() {
    let (app, mut h) = setup("group", Some("Night Drive"), false);
    click(&mut h, pos2(beat_x(8.0), lane_y(1.0)));
    key(&mut h, Modifiers::COMMAND, Key::G);
    let s = song(&app);
    assert_eq!(s.scenes.len(), 3);
    assert!(s.scenes.contains_key("Scene 3"));
}

#[test]
fn opening_a_tempo_mark_selects_that_change() {
    let (app, mut h) = setup("mark", Some("Night Drive"), false);
    click(&mut h, pos2(beat_x(1.0), TOP + 30.0));
    let a = app.lock().unwrap();
    let t = a.project.songs.get("Night Drive").unwrap();
    let i = *a.ui.blocks.first().unwrap();
    assert!(matches!(t.main.blocks.get(i).unwrap().kind, BlockKind::Tempo(_)));
}

#[test]
fn notes_are_added_edited_and_undone() {
    let (app, mut h) = setup("notes", Some("Opening"), false);
    let rel = "clips/chords.mid";
    click(&mut h, pos2(beat_x(4.0), lane_y(2.0)));
    h.run_steps(4);
    assert_eq!(app.lock().unwrap().project.notes.get(rel).map(Vec::len), Some(12));
    let draw = h.get_by_label("Draw").rect();
    let right = pos2(draw.right() + 400.0, draw.bottom() + 150.0);
    double_click(&mut h, right);
    assert_eq!(app.lock().unwrap().project.notes.get(rel).map(Vec::len), Some(13), "a double-click adds a note");
    h.key_press(Key::Delete);
    h.run_steps(3);
    assert_eq!(app.lock().unwrap().project.notes.get(rel).map(Vec::len), Some(12), "Del removes it");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run_steps(3);
    assert_eq!(app.lock().unwrap().project.notes.get(rel).map(Vec::len), Some(13));
}

#[test]
fn files_menu_renames_and_deletes_songs() {
    let (app, mut h) = setup("files", Some("Opening"), false);
    let folder = file_row(&h, "Songs").center();
    click(&mut h, folder);
    let ballad = file_row(&h, "Ballad").center();
    menu(&mut h, ballad);
    assert!(has(&h, "Show in folder"));
    pick(&mut h, "Delete");
    assert!(app.lock().unwrap().project.songs.contains_key("Ballad"), "it asks first");
    let delete = h.query_all_by_label("Delete").last().unwrap().rect();
    click(&mut h, delete.center());
    assert!(!app.lock().unwrap().project.songs.contains_key("Ballad"));
    assert!(has(&h, "Undo"));
}

#[test]
fn touch_tap_selects_a_second_tap_offers_actions_long_press_opens_the_menu() {
    let (app, mut h) = setup("touch", Some("Night Drive"), true);
    let lane = 84.0;
    // A hold, on an empty stretch of lane 2.
    let spot = pos2(beat_x(30.0), TOP + RULER + 2.0 * lane + lane / 2.0);
    h.hover_at(spot);
    h.run_steps(1);
    h.drag_at(spot);
    h.run_steps(40);
    assert!(has(&h, "Add tempo change"), "a long-press is a right-click");
    h.drop_at(spot);
    h.run_steps(3);
    key(&mut h, Modifiers::NONE, Key::Escape);
    let at = pos2(beat_x(20.0), TOP + RULER + 3.0 * lane + lane / 2.0);
    click(&mut h, at);
    assert_eq!(blocks(&app).len(), 1);
    click(&mut h, at);
    assert!(has(&h, "Delete") && has(&h, "Split"), "quick actions");
    pick(&mut h, "Duplicate");
    assert_eq!(blocks(&app).len(), 1);
    assert!(SEEN.get().x > 0.0, "the view goes to the copy, past the edge");
}

#[test]
fn touch_drags_on_empty_space_scroll() {
    let (app, mut h) = setup("scroll", Some("Night Drive"), true);
    let lane = 84.0;
    let y = TOP + RULER + 4.0 * lane + lane / 2.0;
    drag(&mut h, pos2(600.0, y), pos2(400.0, y));
    assert!(blocks(&app).is_empty());
    assert!(app.lock().unwrap().ui.range.is_none());
}

#[test]
fn a_finger_lifted_keeps_the_move() {
    let (app, mut h) = setup("lift", Some("Night Drive"), true);
    let lane = 84.0;
    let i = song(&app).main.blocks.iter().position(|b| matches!(b.kind, BlockKind::Audio(_))).unwrap();
    let at = pos2(beat_x(20.0), TOP + RULER + 3.0 * lane + lane / 2.0);
    click(&mut h, at);
    assert_eq!(blocks(&app), [i]);
    let to = at + egui::vec2(4.0 * PX, 0.0);
    h.hover_at(at);
    h.run_steps(1);
    h.drag_at(at);
    h.run_steps(1);
    for k in 1..=6 {
        h.hover_at(at + (to - at) * (k as f32 / 6.0));
        h.run_steps(1);
    }
    // On a touch screen the release comes with the pointer gone.
    h.drop_at(to);
    h.event(egui::Event::PointerGone);
    h.run_steps(3);
    assert_eq!(song(&app).main.blocks.get(i).unwrap().at, 4.0);
}

#[test]
fn a_scene_loops_past_its_length_only_with_the_flag() {
    let (app, mut h) = setup("loop_scene", Some("Night Drive"), false);
    let inner = vec![Block::new(0, 0.0, 2.0, BlockKind::Midi(MidiBlock::default()))];
    app.lock()
        .unwrap()
        .project
        .songs
        .get_mut("Night Drive")
        .unwrap()
        .scenes
        .insert("Riff".into(), Timeline { length: Some(8.0), blocks: inner, ..Default::default() });
    with_blocks(&app, &mut h, vec![Block::new(0, 8.0, 0.0, BlockKind::Scene("Riff".into()))]);
    let y = lane_y(0.0);
    let right = |song: &Song| {
        let b = song.main.blocks.first().unwrap();
        b.at + song.block_len(b)
    };
    drag(&mut h, pos2(beat_x(16.0) - 3.0, y), pos2(beat_x(32.0), y));
    assert_eq!(right(&song(&app)), 16.0, "stops at the scene's end");
    menu(&mut h, pos2(beat_x(12.0), y));
    h.get_by_role_and_label(egui::Role::MenuItem, "Loop").click();
    h.run_steps(4);
    assert!(song(&app).scenes.get("Riff").unwrap().looped);
    drag(&mut h, pos2(beat_x(16.0) - 3.0, y), pos2(beat_x(32.0), y));
    assert_eq!(right(&song(&app)), 32.0, "repeats");
    let flat = backline_model::flatten(&song(&app), None).unwrap();
    assert_eq!(flat.iter().map(|f| f.at).collect::<Vec<_>>(), [8.0, 16.0, 24.0]);
}

#[test]
fn a_scene_block_is_sized_from_its_editor_and_past_the_scene_length() {
    let (app, mut h) = setup("size_scene", Some("Night Drive"), false);
    let inner = vec![Block::new(0, 12.0, 4.0, BlockKind::Midi(MidiBlock::default()))];
    let riff = Timeline { length: Some(8.0), blocks: inner, ..Default::default() };
    app.lock().unwrap().project.songs.get_mut("Night Drive").unwrap().scenes.insert("Riff".into(), riff);
    with_blocks(&app, &mut h, vec![Block::new(0, 0.0, 0.0, BlockKind::Scene("Riff".into()))]);
    let len = |app: &Shared| {
        let s = song(app);
        s.block_len(s.main.blocks.first().unwrap())
    };
    assert_eq!(len(&app), 16.0, "what lies past its length counts");
    click(&mut h, pos2(beat_x(8.0), lane_y(0.0)));
    let field = h.get_by_label("4 bars").rect().center();
    click(&mut h, field);
    h.event(egui::Event::Text("3".into()));
    h.run_steps(2);
    key(&mut h, Modifiers::NONE, Key::Enter);
    assert_eq!(len(&app), 12.0);
    assert_eq!(song(&app).scenes.get("Riff").unwrap().length, Some(8.0), "the scene stays as it was");
}

#[test]
fn a_tempo_resize_stops_right_before_the_next_change() {
    let (app, mut h) = setup("tempo_stop", Some("Night Drive"), false);
    let point = |at: f64| TempoPoint { at, bpm: 100.0, ..Default::default() };
    let curve = TempoBlock { points: vec![point(0.0), point(8.0)] };
    with_blocks(
        &app,
        &mut h,
        vec![
            Block::new(0, 0.0, 0.0, BlockKind::Tempo(curve)),
            Block::new(1, 16.0, 0.0, BlockKind::Tempo(TempoBlock::default())),
        ],
    );
    let y = lane_y(0.0);
    let from = pos2(beat_x(8.0) - 3.0, y);
    hold(&mut h, PointerButton::Primary, from, pos2(beat_x(24.0), y), |h| {
        h.run_steps(1);
        assert_eq!(SEEN.get().cursor, CursorIcon::ResizeHorizontal);
    });
    let s = song(&app);
    assert_eq!(s.block_len(s.main.blocks.first().unwrap()), 16.0);
    assert!(s.overlaps().is_empty());
}

#[test]
fn trimming_keeps_the_resize_cursor() {
    let (app, mut h) = setup("cursor", Some("Night Drive"), false);
    let midi = BlockKind::Midi(MidiBlock { looped: true, ..Default::default() });
    with_blocks(&app, &mut h, vec![Block::new(0, 0.0, 8.0, midi)]);
    let y = lane_y(0.0);
    hold(&mut h, PointerButton::Primary, pos2(beat_x(8.0) - 3.0, y), pos2(beat_x(16.0), y), |h| {
        h.run_steps(1);
        assert_eq!(SEEN.get().cursor, CursorIcon::ResizeHorizontal);
    });
    assert_eq!(song(&app).main.blocks.first().unwrap().len, 16.0);
}

#[test]
fn control_page_keys_walk_the_tabs() {
    let (app, mut h) = setup("tabs", Some("Night Drive"), false);
    let scene = |app: &Shared| app.lock().unwrap().ui.scene.clone();
    key(&mut h, Modifiers::COMMAND, Key::PageDown);
    assert_eq!(scene(&app).as_deref(), Some("CHORUS"));
    key(&mut h, Modifiers::COMMAND, Key::PageDown);
    assert_eq!(scene(&app).as_deref(), Some("VERSE"));
    key(&mut h, Modifiers::COMMAND, Key::PageDown);
    assert_eq!(scene(&app), None, "around");
    key(&mut h, Modifiers::COMMAND, Key::PageUp);
    assert_eq!(scene(&app).as_deref(), Some("VERSE"));
}

#[test]
fn the_middle_button_drags_the_view_without_touching_blocks() {
    let (app, mut h) = setup("pan", Some("Night Drive"), false);
    let before = song(&app);
    let y = lane_y(1.0);
    hold(&mut h, PointerButton::Middle, pos2(700.0, y), pos2(500.0, y), |h| {
        h.run_steps(1);
        assert_eq!(SEEN.get().cursor, CursorIcon::Grabbing);
    });
    assert_eq!(SEEN.get().x, 200.0);
    assert_eq!(song(&app), before);
    assert!(blocks(&app).is_empty());
}

#[test]
fn a_right_click_marks_where_a_block_would_land() {
    let (_, mut h) = setup("spot", Some("Night Drive"), false);
    menu(&mut h, pos2(beat_x(40.3), lane_y(2.0)));
    assert_eq!(SEEN.get().spot, Some(40.0));
    key(&mut h, Modifiers::NONE, Key::Escape);
    assert_eq!(SEEN.get().spot, None);
}

#[test]
fn a_submenu_stays_where_it_opened() {
    let (_, mut h) = setup("submenu", Some("Night Drive"), false);
    menu(&mut h, pos2(beat_x(40.0), lane_y(2.0)));
    let row = h.get_by_label("Add audio clip").rect().center();
    h.hover_at(row);
    h.run_steps(3);
    let inner = h.get_by_role_and_label(egui::Role::MenuItem, "Night Drive backing.wav").rect();
    h.hover_at(inner.center());
    h.run_steps(3);
    assert_eq!(h.get_by_role_and_label(egui::Role::MenuItem, "Night Drive backing.wav").rect(), inner);
}

#[test]
fn a_submenu_closes_when_the_pointer_leaves_it() {
    let (_, mut h) = setup("submenu_leave", Some("Night Drive"), false);
    let sub = |h: &Harness| h.query_by_role_and_label(egui::Role::MenuItem, "riser.wav").is_some();
    menu(&mut h, pos2(beat_x(40.0), lane_y(2.0)));
    let row = h.get_by_label("Add audio clip").rect().center();
    h.hover_at(row);
    h.run_steps(3);
    assert!(sub(&h));
    let inner = h.get_by_label("Select all").rect().center();
    h.hover_at(inner);
    h.run_steps(3);
    assert!(sub(&h), "the way to it can cross other rows");
    h.run_steps(20);
    assert!(!sub(&h), "another row closes it");
    assert!(has(&h, "Select all"), "the menu stays");
    h.hover_at(row);
    h.run_steps(3);
    assert!(sub(&h));
    h.hover_at(pos2(300.0, 300.0));
    h.run_steps(24);
    assert!(!sub(&h), "so does leaving the menu");
}

#[test]
fn number_boxes_type_on_click() {
    let (app, mut h) = setup("number", Some("Opening"), false);
    let bpm = |app: &Shared| match &song(app).main.blocks.first().unwrap().kind {
        BlockKind::Tempo(t) => t.points.first().unwrap().bpm,
        _ => 0.0,
    };
    click(&mut h, pos2(beat_x(2.0), lane_y(0.0) - 20.0));
    let field = h.get_by_label("120 bpm").rect().center();
    click(&mut h, field);
    h.event(egui::Event::Text("133 bpm".into()));
    h.run_steps(2);
    key(&mut h, Modifiers::NONE, Key::Enter);
    assert_eq!(bpm(&app), 133.0, "what's there is selected, so typing replaces it");
    assert!(has(&h, "133 bpm"));
    click(&mut h, field);
    h.event(egui::Event::Text("90".into()));
    h.run_steps(2);
    key(&mut h, Modifiers::NONE, Key::Escape);
    assert_eq!(bpm(&app), 133.0, "Esc cancels");
    click(&mut h, field);
    h.event(egui::Event::Text("fast".into()));
    h.run_steps(2);
    key(&mut h, Modifiers::NONE, Key::Enter);
    assert_eq!(bpm(&app), 133.0, "not a number");
    click(&mut h, field);
    h.event(egui::Event::Text("9000".into()));
    h.run_steps(2);
    key(&mut h, Modifiers::NONE, Key::Enter);
    assert_eq!(bpm(&app), 400.0, "clamped");
    assert!(blocks(&app).len() == 1, "keys typed reach the field, not the timeline");
}

/// Opens the chords of Opening and gives a place on its piano, `down` from the top of the keys.
fn piano(h: &mut Harness, down: f32) -> Pos2 {
    click(h, pos2(beat_x(4.0), lane_y(2.0)));
    h.run_steps(4);
    let draw = h.get_by_label("Draw").rect();
    pos2(draw.left(), draw.center().y + 50.0 + down)
}

#[test]
fn piano_keys_sound_while_held() {
    let (_, mut h) = setup("keys", Some("Opening"), false);
    let at = piano(&mut h, 40.0);
    assert_eq!(SEEN.get().heard, None);
    hold(&mut h, PointerButton::Primary, at, at + vec2(0.0, 24.0), |h| {
        h.run_steps(1);
        assert!(SEEN.get().heard.is_some());
    });
    assert_eq!(SEEN.get().heard, None, "a key ends with the press");
}

#[test]
fn a_note_added_clicked_or_moved_sounds_unless_preview_is_off() {
    let (_, mut h) = setup("audition", Some("Opening"), false);
    piano(&mut h, 0.0);
    let draw = h.get_by_label("Draw").rect();
    let spot = pos2(draw.right() + 400.0, draw.bottom() + 150.0);
    double_click(&mut h, spot);
    let added = SEEN.get().heard;
    assert!(added.is_some(), "adding plays it");
    h.run_steps(30);
    assert_eq!(SEEN.get().heard, None);
    let moved = spot - vec2(0.0, 24.0);
    hold(&mut h, PointerButton::Primary, spot, moved, |h| {
        h.run_steps(1);
        assert_eq!(SEEN.get().heard, added.map(|p| p + 2), "moving plays the new pitch");
    });
    h.run_steps(30);
    assert_eq!(SEEN.get().heard, None);
    pick(&mut h, "Preview");
    hold(&mut h, PointerButton::Primary, moved, moved, |h| {
        h.run_steps(1);
        assert_eq!(SEEN.get().heard, None);
    });
}

#[test]
fn clips_in_files_preview_on_click_and_stop_on_the_next() {
    let (_, mut h) = setup("clip_preview", Some("Night Drive"), false);
    assert!(has(&h, "Nothing playing"));
    let folder = file_row(&h, "Clips").center();
    click(&mut h, folder);
    let row = file_row(&h, "Night Drive backing.wav").center();
    click(&mut h, row);
    assert!(has(&h, "Playing"));
    click(&mut h, row);
    assert!(!has(&h, "Playing"), "the next click stops it");
    let row = file_row(&h, "chords.mid").center();
    click(&mut h, row);
    assert!(has(&h, "Playing"));
}

#[test]
fn a_long_patch_name_stays_inside_the_editor() {
    let (app, mut h) = setup("long_patch", Some("Night Drive"), false);
    let name = "A Very Long Name For A Fender Rhodes";
    {
        let mut a = app.lock().unwrap();
        let p = a.project.presets.get("Juno Pad").cloned().unwrap();
        a.project.presets.insert(name.into(), p);
    }
    let change = BlockKind::Preset(PresetBlock { name: name.into(), ..Default::default() });
    with_blocks(&app, &mut h, vec![Block::new(0, 8.0, 0.0, change)]);
    click(&mut h, pos2(beat_x(8.0) + 20.0, lane_y(0.0) - 20.0));
    for width in [1400.0, 2000.0, 2600.0] {
        h.set_size(vec2(width, 900.0));
        h.run_steps(6);
        let edit = h.get_by_label("Edit patch").rect();
        let sends = h.get_by_label("Master").rect();
        // The ⋯ button and the padding are right of Edit patch.
        assert!(sends.right() <= edit.right() + 45.0, "at {width}: {sends:?} past {edit:?}");
    }
}

#[test]
fn the_patch_box_opens_a_menu_and_swaps() {
    let (app, mut h) = setup("patch_box", Some("Night Drive"), false);
    // Files would show the patches too.
    key(&mut h, Modifiers::COMMAND | Modifiers::ALT, Key::B);
    let change = BlockKind::Preset(PresetBlock { name: "Piano + Lead".into(), ..Default::default() });
    with_blocks(&app, &mut h, vec![Block::new(0, 8.0, 0.0, change)]);
    click(&mut h, pos2(beat_x(8.0) + 20.0, lane_y(0.0) - 20.0));
    assert_eq!(blocks(&app), [0]);
    assert!(!has(&h, "Replace Piano + Lead"));
    // Files selects the patch too: the card is the one left of it.
    let card = h.query_all_by_label("Piano + Lead").map(|n| n.rect()).find(|r| r.height() > 30.0 && r.right() < 1000.0);
    let card = card.unwrap();
    let body = card.center() + vec2(0.0, 30.0);
    click(&mut h, body);
    assert!(!has(&h, "Remove"), "a left click opens nothing");
    menu(&mut h, body);
    assert!(has(&h, "Remove"));
    let swap = h.get_by_label("Swap").rect().center();
    h.hover_at(swap);
    h.run_steps(3);
    pick(&mut h, "Stage Piano");
    let s = song(&app);
    assert!(matches!(&s.main.blocks.first().unwrap().kind, BlockKind::Preset(p) if p.name == "Stage Piano"));
    let title = h.query_all_by_label("Stage Piano").map(|n| n.rect()).find(|r| r.height() > 30.0 && r.right() < 1000.0);
    let title = title.unwrap();
    click(&mut h, title.center());
    pick(&mut h, "Juno Pad");
    let s = song(&app);
    assert!(matches!(&s.main.blocks.first().unwrap().kind, BlockKind::Preset(p) if p.name == "Juno Pad"));
}

fn playhead(app: &Shared) -> f64 {
    app.lock().unwrap().engine.shared().beat()
}

#[test]
fn each_timeline_keeps_its_zoom() {
    let (_, mut h) = setup("views", Some("Night Drive"), false);
    key(&mut h, Modifiers::NONE, Key::Equals);
    assert_eq!(SEEN.get().zoom, 15.0);
    key(&mut h, Modifiers::COMMAND, Key::PageDown);
    assert_eq!(SEEN.get().zoom, 12.0, "a scene seen first starts as a song does");
    key(&mut h, Modifiers::COMMAND, Key::PageUp);
    assert_eq!(SEEN.get().zoom, 15.0);
}

#[test]
fn arrows_move_the_playhead_once_the_ruler_was_clicked() {
    let (app, mut h) = setup("arrows", Some("Night Drive"), false);
    let fill = pos2(beat_x(64.0) + 20.0, lane_y(2.0));
    click(&mut h, fill);
    assert_eq!(blocks(&app), [6]);
    click(&mut h, pos2(beat_x(8.0), TOP + 10.0));
    settle(&mut h);
    assert_eq!(playhead(&app), 8.0);
    key(&mut h, Modifiers::NONE, Key::ArrowRight);
    settle(&mut h);
    assert_eq!(playhead(&app), 9.0);
    key(&mut h, Modifiers::NONE, Key::ArrowLeft);
    key(&mut h, Modifiers::NONE, Key::ArrowLeft);
    settle(&mut h);
    assert_eq!(playhead(&app), 7.0);
    assert_eq!(song(&app).main.blocks[6].at, 64.0, "the block stays");
    click(&mut h, fill);
    key(&mut h, Modifiers::NONE, Key::ArrowRight);
    assert_eq!(song(&app).main.blocks[6].at, 65.0, "a block clicked last moves");
}

#[test]
fn stopping_goes_back_to_where_play_started() {
    let (app, mut h) = setup("last_start", Some("Night Drive"), false);
    click(&mut h, pos2(beat_x(8.0), TOP + 10.0));
    key(&mut h, Modifiers::NONE, Key::Space);
    std::thread::sleep(std::time::Duration::from_millis(250));
    h.run_steps(2);
    assert!(playhead(&app) > 8.0);
    key(&mut h, Modifiers::NONE, Key::Space);
    settle(&mut h);
    assert_eq!(playhead(&app), 8.0);
}

#[test]
fn a_shift_drag_copies() {
    let (app, mut h) = setup("shift_copy", Some("Night Drive"), false);
    let n = song(&app).main.blocks.len();
    h.event(egui::Event::ModifiersChanged(Modifiers::SHIFT));
    drag(&mut h, pos2(beat_x(64.0) + 20.0, lane_y(2.0)), pos2(beat_x(72.0) + 20.0, lane_y(2.0)));
    h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(2);
    let s = song(&app);
    assert_eq!(s.main.blocks.len(), n + 1);
    assert_eq!((s.main.blocks[6].at, s.main.blocks[n].at), (64.0, 72.0));
    assert_eq!(blocks(&app), [n], "the copy is selected");
}

#[test]
fn duplicate_unique_gives_the_copy_notes_of_its_own() {
    let (app, mut h) = setup("unique", Some("Night Drive"), false);
    let fill = pos2(beat_x(64.0) + 20.0, lane_y(2.0));
    menu(&mut h, fill);
    assert!(has(&h, "Duplicate linked") && has(&h, "Make unique"));
    pick(&mut h, "Duplicate unique");
    let s = song(&app);
    let file = |i: usize| match &s.main.blocks[i].kind {
        BlockKind::Midi(m) => m.file.clone(),
        _ => String::new(),
    };
    assert_eq!(file(6), "clips/fill.mid");
    assert_eq!(file(8), "songs/Night Drive/fill.mid", "a copy in the song's folder");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run_steps(3);
    assert_eq!(song(&app).main.blocks.len(), 8, "one undo step");
}

#[test]
fn a_new_scene_has_its_name_selected() {
    let (app, mut h) = setup("scene_name", Some("Night Drive"), false);
    pick(&mut h, "New scene");
    h.event(egui::Event::Text("BRIDGE".into()));
    h.run_steps(2);
    key(&mut h, Modifiers::NONE, Key::Enter);
    assert!(song(&app).scenes.contains_key("BRIDGE"), "{:?}", song(&app).scenes.keys().collect::<Vec<_>>());
}

#[test]
fn files_follows_the_selection() {
    let (app, mut h) = setup("follow", Some("Night Drive"), false);
    let root = app.lock().unwrap().project.root.clone();
    click(&mut h, pos2(beat_x(64.0) + 20.0, lane_y(2.0)));
    assert_eq!(FILE.with_borrow(Clone::clone), Some(root.join("clips/fill.mid")));
    key(&mut h, Modifiers::NONE, Key::Escape);
    assert_eq!(FILE.with_borrow(Clone::clone), None);
    menu(&mut h, pos2(beat_x(40.0), lane_y(4.0)));
    pick(&mut h, "Add MIDI clip");
    assert_eq!(FILE.with_borrow(Clone::clone), Some(root.join("songs/Night Drive/MIDI clip.mid")));
    assert!(has(&h, "MIDI clip.mid"), "its song shows it");
}

#[test]
fn a_clip_of_another_song_comes_in_as_a_copy() {
    let (app, mut h) = setup("adopt", Some("Night Drive"), false);
    {
        let mut a = app.lock().unwrap();
        let rel = a.new_midi_clip("Opening");
        let midi = MidiBlock { file: rel, ..Default::default() };
        a.project.songs.get_mut("Opening").unwrap().main.blocks.push(Block::new(3, 0.0, 4.0, BlockKind::Midi(midi)));
        a.commit("Test");
    }
    h.run_steps(2);
    let folder = file_row(&h, "Songs").center();
    click(&mut h, folder);
    let song_row = file_row(&h, "Opening");
    click(&mut h, pos2(song_row.left() + 45.0, song_row.center().y));
    let clip = file_row(&h, "MIDI clip.mid");
    drag(&mut h, clip.center(), pos2(beat_x(40.0), lane_y(4.0)));
    assert!(has(&h, "Copy into Night Drive?"));
    pick(&mut h, "Make a copy");
    let s = song(&app);
    let last = s.main.blocks.last().unwrap();
    assert!(matches!(&last.kind, BlockKind::Midi(m) if m.file == "songs/Night Drive/MIDI clip.mid"));
}

#[test]
fn the_clip_editor_selects_time_on_its_ruler_and_moves_the_playhead() {
    let (app, mut h) = setup("clip_range", Some("Opening"), false);
    let rel = "clips/chords.mid";
    click(&mut h, pos2(beat_x(4.0), lane_y(2.0)));
    let notes = |app: &Shared| app.lock().unwrap().project.notes.get(rel).map_or(0, Vec::len);
    assert_eq!(notes(&app), 12);
    let draw = h.get_by_label("Draw").rect();
    let ruler = draw.center().y + 37.0;
    let left = draw.left() - 12.0 + 44.0;
    // The clip, 8 beats, fills the width.
    let width = 1400.0 - 16.0 - 340.0 - 16.0 - 1.0 - left;
    let x = |beat: f32| left + beat * width / 8.0;
    click(&mut h, pos2(x(2.0), ruler));
    settle(&mut h);
    assert_eq!(playhead(&app), 2.0, "the song's playhead");
    drag(&mut h, pos2(x(4.0), ruler), pos2(x(8.0), ruler));
    assert_eq!(SEEN.get().range, Some((4.0, 8.0)));
    key(&mut h, Modifiers::NONE, Key::Delete);
    assert!(notes(&app) < 12, "the time's notes go");
    key(&mut h, Modifiers::COMMAND, Key::Z);
    drag(&mut h, pos2(x(2.0), ruler), pos2(x(6.0), ruler));
    key(&mut h, Modifiers::COMMAND, Key::E);
    let s = song(&app);
    let cuts: Vec<(f64, f64)> =
        s.main.blocks.iter().filter(|b| matches!(b.kind, BlockKind::Midi(_))).map(|b| (b.at, b.len)).collect();
    assert_eq!(cuts, [(0.0, 2.0), (2.0, 4.0), (6.0, 2.0)], "split at the edges");
}

#[test]
fn notes_copied_paste_into_another_clip() {
    let (app, mut h) = setup("note_paste", Some("Opening"), false);
    let other = app.lock().unwrap().new_midi_clip("Opening");
    let mut b = song(&app).main.blocks;
    b.push(Block::new(3, 8.0, 4.0, BlockKind::Midi(MidiBlock { file: other.clone(), ..Default::default() })));
    with_blocks(&app, &mut h, b);
    click(&mut h, pos2(beat_x(4.0), lane_y(2.0)));
    let draw = h.get_by_label("Draw").rect();
    let notes = pos2(draw.right() + 400.0, draw.bottom() + 150.0);
    click(&mut h, notes);
    key(&mut h, Modifiers::COMMAND, Key::A);
    key(&mut h, Modifiers::COMMAND, Key::C);
    click(&mut h, pos2(beat_x(10.0), lane_y(3.0)));
    click(&mut h, notes);
    key(&mut h, Modifiers::COMMAND, Key::V);
    assert_eq!(app.lock().unwrap().project.notes.get(&other).map(Vec::len), Some(12));
}

#[test]
fn a_clip_is_renamed_from_its_title() {
    let (app, mut h) = setup("clip_rename", Some("Opening"), false);
    click(&mut h, pos2(beat_x(4.0), lane_y(2.0)));
    let title = h.query_all_by_label("chords.mid").map(|n| n.rect()).find(|r| r.right() < 1000.0).unwrap();
    click(&mut h, title.center());
    h.event(egui::Event::Text("Pads".into()));
    h.run_steps(2);
    key(&mut h, Modifiers::NONE, Key::Enter);
    let s = song(&app);
    assert!(s.main.blocks.iter().any(|b| matches!(&b.kind, BlockKind::Midi(m) if m.file == "clips/Pads.mid")));
    assert!(app.lock().unwrap().project.root.join("clips/Pads.mid").exists());
}

#[test]
fn the_clip_editor_zooms_around_the_pointer() {
    let (_, mut h) = setup("clip_zoom", Some("Opening"), false);
    click(&mut h, pos2(beat_x(4.0), lane_y(2.0)));
    let draw = h.get_by_label("Draw").rect();
    let left = draw.left() - 12.0 + 44.0;
    let at = pos2(left + 300.0, draw.bottom() + 150.0);
    h.hover_at(at);
    h.run_steps(2);
    let (z0, x0) = SEEN.get().clip_view;
    h.event(egui::Event::Zoom(2.0));
    h.run_steps(2);
    let (z1, x1) = SEEN.get().clip_view;
    assert_eq!(z1, z0 * 2.0);
    // The beat under the pointer stays there.
    assert!(((at.x - left + x0) / z0 - (at.x - left + x1) / z1).abs() < 0.5, "{x0} {x1}");
}

#[test]
fn files_says_where_a_clip_plays_and_goes_there() {
    let (app, mut h) = setup("uses", Some("Night Drive"), false);
    let folder = file_row(&h, "Clips").center();
    click(&mut h, folder);
    let riser = file_row(&h, "riser.wav").center();
    click(&mut h, riser);
    assert!(has(&h, "Night Drive · VERSE · bar 4"));
    pick(&mut h, "Night Drive · VERSE · bar 4");
    let a = app.lock().unwrap();
    assert_eq!((a.ui.scene.as_deref(), a.ui.blocks.as_slice()), (Some("VERSE"), [2].as_slice()));
}

#[test]
fn a_long_list_of_places_ends_in_more() {
    let (app, mut h) = setup("uses_more", Some("Night Drive"), false);
    let fill = |at: f64| {
        Block::new(0, at, 4.0, BlockKind::Midi(MidiBlock { file: "clips/fill.mid".into(), ..Default::default() }))
    };
    with_blocks(&app, &mut h, (0..5).map(|k| fill(f64::from(k) * 8.0)).collect());
    let folder = file_row(&h, "Clips").center();
    click(&mut h, folder);
    let row = file_row(&h, "fill.mid").center();
    click(&mut h, row);
    assert!(has(&h, "Night Drive · bar 5") && !has(&h, "Night Drive · bar 7"));
    pick(&mut h, "2 more");
    assert!(has(&h, "Night Drive · bar 9"));
    pick(&mut h, "Less");
    assert!(!has(&h, "Night Drive · bar 9"));
}

#[test]
fn a_clip_no_block_plays_is_unused() {
    let (app, mut h) = setup("unused", Some("Night Drive"), false);
    let rel = app.lock().unwrap().new_midi_clip("Night Drive");
    assert!(!app.lock().unwrap().used_clips().contains(&rel));
    let folder = file_row(&h, "Songs").center();
    click(&mut h, folder);
    let song_row = file_row(&h, "Night Drive");
    click(&mut h, pos2(song_row.left() + 45.0, song_row.center().y));
    let clip = file_row(&h, "MIDI clip.mid").center();
    click(&mut h, clip);
    assert!(has(&h, "Unused") && !has(&h, "Used in"));
}

#[test]
fn the_live_page_switches_light_and_dark_too() {
    let (app, mut h) = setup("live_light", Some("Night Drive"), false);
    app.lock().unwrap().set_page(Page::Stage);
    h.run_steps(3);
    pick(&mut h, "Light mode");
    let a = app.lock().unwrap();
    assert!(a.settings.light);
    assert_eq!(a.ui.page, Page::Stage, "the show goes on");
    drop(a);
    pick(&mut h, "Dark mode");
    assert!(!app.lock().unwrap().settings.light);
}
