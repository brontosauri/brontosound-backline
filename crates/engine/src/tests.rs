//! The audio thread, driven offline.

use super::*;
use crate::chain::Chain;
use backline_model::{Curve, TempoMap};
use std::sync::mpsc::Receiver;

struct Harness {
    p: Process,
    tx: SyncSender<Msg>,
    events: Receiver<Event>,
    midi_in: SyncSender<(usize, [u8; 3])>,
    midi_out: Receiver<(usize, [u8; 3])>,
    shared: Arc<Shared>,
    _garbage: Receiver<Garbage>,
}

fn harness() -> Harness {
    let (tx, msgs) = sync_channel(QUEUE);
    let (ev_tx, events) = sync_channel(QUEUE);
    let (g_tx, garbage) = sync_channel(QUEUE);
    let (midi_tx, midi_in) = sync_channel(QUEUE);
    let (out_tx, midi_out) = sync_channel(QUEUE);
    let shared = Arc::new(Shared::default());
    let ports = Ports { msgs, events: ev_tx, garbage: g_tx, midi_in, midi_out: out_tx, shared: Arc::clone(&shared) };
    let mut p = Process::new(ports);
    p.configure(48_000.0, 2, None);
    Harness { p, tx, events, midi_in: midi_tx, midi_out, shared, _garbage: garbage }
}

fn piano() -> Box<Instance> {
    let nodes = vec![Spec::Device(Dev {
        owner: "preset/Piano".into(),
        slot: "piano".into(),
        plugin: "stage_piano".into(),
        kind: backline_devices::Kind::Instrument,
        params: BTreeMap::new(),
        state: None,
        bypass: false,
    })];
    let chain = instantiate(&nodes, 48_000.0, &mut Vec::new(), &mut Vec::new()).unwrap();
    Box::new(Instance::new(chain, true, false, Route::audio([0, 1]), Arc::default()))
}

#[test]
fn taps_measure_midi_before_and_audio_after() {
    let mut p = backline_model::Project::new("/tmp".into());
    let mut preset = backline_model::Preset::default();
    preset.chain.push(backline_model::Slot::device("piano", "stage_piano"));
    p.presets.insert("Piano".into(), preset.clone());
    let (mut nodes, _) = crate::rig::resolve(&p, "preset/Piano", &preset.chain, &mut Vec::new()).unwrap();
    nodes.insert(0, Spec::Tap(String::new()));
    let mut taps = Vec::new();
    let mut chain = instantiate(&nodes, 48_000.0, &mut Vec::new(), &mut taps).unwrap();
    assert_eq!(taps.iter().map(|t| t.0.as_str()).collect::<Vec<_>>(), ["", "piano"]);
    let mut io = crate::chain::buffer();
    let mut events = Vec::with_capacity(backline_devices::MAX_EVENTS);
    events.push(backline_devices::MidiEvent { offset: 0, msg: [0x90, 60, 96] });
    let t = backline_devices::Transport::default();
    for _ in 0..8 {
        chain.process(&mut io, 256, &mut events, &t);
    }
    let level = |k: &str| taps.iter().find(|t| t.0 == k).map(|t| t.1.read()).unwrap();
    let input = level("");
    assert_eq!((input.velocity, input.held, input.midi), (96, 96, true));
    let out = level("piano");
    assert!(out.peak[0] > 0.0 && out.rms[0] > 0.0 && !out.midi, "{out:?}");
    assert_eq!(level("piano").peak, [0.0, 0.0], "a read resets the peaks");
}

/// An instance with no devices that sends its MIDI to output port 0.
fn midi_thru() -> Box<Instance> {
    Box::new(Instance::new(Chain::default(), true, true, Route::midi(0), Arc::default()))
}

/// A preset block at `at` that plays `inst` from `bus` to outputs 1+2.
fn preset_item(at: f64, bus: usize, inst: usize) -> Item {
    Item { at, len: 0.0, kind: ItemKind::Preset { bus, channel: None, inst, route: Route::audio([0, 1]) } }
}

/// Plays a song of `items` from the start (stopped).
fn song(h: &mut Harness, items: Vec<Item>) {
    h.tx.send(Msg::Song(Some(Box::new(SongRt { tempo: TempoMap::default(), items, len: 16.0 })))).unwrap();
    h.tx.send(Msg::Seek(0.0)).unwrap();
}

fn render(h: &mut Harness, frames: usize) -> f32 {
    let mut buf = vec![0.0f32; frames * 2];
    h.p.render(&mut buf, 2);
    buf.iter().fold(0.0f32, |m, x| m.max(x.abs()))
}

#[test]
fn live_midi_reaches_the_slot_preset() {
    let mut h = harness();
    h.tx.send(Msg::Instance(0, Some(piano()))).unwrap();
    song(&mut h, vec![preset_item(0.0, 0, 0)]);
    assert_eq!(render(&mut h, 512), 0.0);
    h.midi_in.send((0, [0x90, 60, 100])).unwrap();
    let peak = (0..10).map(|_| render(&mut h, 512)).fold(0.0, f32::max);
    assert!(peak > 0.01, "{peak}");
    let events: Vec<Event> = h.events.try_iter().collect();
    assert!(events.contains(&Event::Midi { port: 0, msg: [0x90, 60, 100] }));
}

#[test]
fn notes_sent_by_the_ui_sound() {
    let mut h = harness();
    h.tx.send(Msg::Instance(0, Some(piano()))).unwrap();
    h.tx.send(Msg::Midi { inst: 0, msg: [0x90, 60, 100] }).unwrap();
    let peak = (0..10).map(|_| render(&mut h, 512)).fold(0.0, f32::max);
    assert!(peak > 0.01, "{peak}");
}

#[test]
fn preset_blocks_switch_inputs_on_time() {
    let mut h = harness();
    h.tx.send(Msg::Instance(0, Some(piano()))).unwrap();
    h.tx.send(Msg::Instance(1, Some(piano()))).unwrap();
    let preset = |at: f64, inst| preset_item(at, 0, inst);
    let song = SongRt { tempo: TempoMap::default(), items: vec![preset(0.0, 0), preset(4.0, 1)], len: 8.0 };
    h.tx.send(Msg::Song(Some(Box::new(song)))).unwrap();
    h.tx.send(Msg::Seek(0.0)).unwrap();
    render(&mut h, 64);
    assert!(h.events.try_iter().any(|e| e == Event::Slot { bus: 0, inst: Some(0) }));
    h.tx.send(Msg::Play).unwrap();
    // 4 beats at 120 bpm = 2 s = 96000 frames.
    for _ in 0..(96_000 / 512 - 2) {
        render(&mut h, 512);
    }
    assert!(!h.events.try_iter().any(|e| matches!(e, Event::Slot { inst: Some(1), .. })));
    for _ in 0..4 {
        render(&mut h, 512);
    }
    assert!(h.events.try_iter().any(|e| e == Event::Slot { bus: 0, inst: Some(1) }));
    // The song ends at beat 8.
    for _ in 0..200 {
        render(&mut h, 512);
    }
    assert!(h.events.try_iter().any(|e| e == Event::Ended));
}

#[test]
fn waiting_jumps_land_on_the_beat() {
    let mut h = harness();
    h.tx.send(Msg::Instance(0, Some(piano()))).unwrap();
    h.tx.send(Msg::Instance(1, Some(piano()))).unwrap();
    let preset = |at: f64, inst| preset_item(at, 0, inst);
    let song = SongRt { tempo: TempoMap::default(), items: vec![preset(0.0, 0), preset(16.0, 1)], len: 32.0 };
    h.tx.send(Msg::Song(Some(Box::new(song)))).unwrap();
    h.tx.send(Msg::Play).unwrap();
    h.tx.send(Msg::Jump(Some((16.0, 4.0)))).unwrap();
    render(&mut h, 480);
    assert_eq!(h.shared.jump(), Some((16.0, 4.0)));
    // Beat 4 is 96000 frames in; 4800 frames later the playhead is 0.2 beats past 16.
    for _ in 1..210 {
        render(&mut h, 480);
    }
    assert!((h.shared.beat() - 16.2).abs() < 1e-9, "{}", h.shared.beat());
    assert_eq!(h.shared.jump(), None);
    assert!(h.events.try_iter().any(|e| e == Event::Slot { bus: 0, inst: Some(1) }));
    // Stopping makes a waiting jump at once.
    h.tx.send(Msg::Jump(Some((4.0, 20.0)))).unwrap();
    h.tx.send(Msg::Stop).unwrap();
    render(&mut h, 64);
    assert_eq!(h.shared.beat(), 4.0);
}

#[test]
fn looped_midi_clips_repeat() {
    let mut h = harness();
    h.tx.send(Msg::Instance(0, Some(midi_thru()))).unwrap();
    let clip = Arc::new(MidiClip { events: vec![(0.0, [0x90, 36, 100]), (0.5, [0x80, 36, 0])], beats: 0.5 });
    let item = Item { at: 0.0, len: 4.0, kind: ItemKind::Midi { clip, inst: 0, transpose: 12, loop_len: Some(1.0) } };
    h.tx.send(Msg::Song(Some(Box::new(SongRt { tempo: TempoMap::default(), items: vec![item], len: 4.0 })))).unwrap();
    h.tx.send(Msg::Play).unwrap();
    for _ in 0..(96_000 / 512 + 2) {
        render(&mut h, 512);
    }
    let ons: Vec<_> = h.midi_out.try_iter().filter(|(_, m)| m[0] == 0x90).collect();
    assert_eq!(ons.len(), 4);
    assert!(ons.iter().all(|(_, m)| m[1] == 48));
}

fn cutoff_control(ports: &[usize]) -> ControlRt {
    let target = TargetRt { device: 0, param: "brightness", min: 0.0, max: 100.0, curve: Curve::Linear, saved: 50.0 };
    let sources = ports.iter().map(|p| (*p, MidiCtl { channel: 1, number: 74, note: false })).collect();
    ControlRt { sources, targets: vec![target] }
}

#[test]
fn surface_controls_drive_params() {
    let mut h = harness();
    h.tx.send(Msg::Instance(0, Some(piano()))).unwrap();
    h.tx.send(Msg::Controls(0, vec![cutoff_control(&[0])])).unwrap();
    song(&mut h, vec![preset_item(0.0, 0, 0)]);
    render(&mut h, 64);
    h.midi_in.send((0, [0xB0, 74, 127])).unwrap();
    render(&mut h, 64);
    assert!(h.events.try_iter().any(|e| e == Event::Control { inst: 0, control: 0, value: 1.0 }));
}

#[test]
fn controls_turn_from_the_screen() {
    let mut h = harness();
    h.tx.send(Msg::Instance(0, Some(piano()))).unwrap();
    h.tx.send(Msg::Controls(0, vec![cutoff_control(&[])])).unwrap();
    h.tx.send(Msg::Turn { inst: 0, control: 0, travel: 0.25 }).unwrap();
    render(&mut h, 64);
    assert_eq!(h.p.param(0, 0, "brightness"), Some(25.0));
    assert!(h.events.try_iter().any(|e| e == Event::Control { inst: 0, control: 0, value: 0.25 }));
}

#[test]
fn knobs_move_their_inputs_copy_until_its_next_preset_block() {
    let mut h = harness();
    // Port 0 plays bus 1, port 1 plays bus 2; each bus has its own copy of the same preset.
    let routing = Routing { hears: vec![vec![0, 0xFFFF, 0], vec![0, 0, 0xFFFF]], ..Default::default() };
    h.tx.send(Msg::Routing(Box::new(routing))).unwrap();
    for i in 0..2 {
        h.tx.send(Msg::Instance(i, Some(piano()))).unwrap();
        h.tx.send(Msg::Controls(i, vec![cutoff_control(&[0, 1])])).unwrap();
    }
    song(&mut h, vec![preset_item(0.0, 1, 0), preset_item(0.0, 2, 1), preset_item(4.0, 1, 0)]);
    h.tx.send(Msg::Play).unwrap();
    render(&mut h, 512);
    assert_eq!((h.p.param(0, 0, "brightness"), h.p.param(1, 0, "brightness")), (Some(50.0), Some(50.0)));
    h.midi_in.send((1, [0xB0, 74, 127])).unwrap();
    h.midi_in.send((0, [0xB0, 74, 0])).unwrap();
    render(&mut h, 512);
    assert_eq!((h.p.param(0, 0, "brightness"), h.p.param(1, 0, "brightness")), (Some(0.0), Some(100.0)));
    // The preset block at beat 4 resets bus 1's copy; bus 2's keeps its knob.
    for _ in 0..(96_000 / 512) {
        render(&mut h, 512);
    }
    assert_eq!((h.p.param(0, 0, "brightness"), h.p.param(1, 0, "brightness")), (Some(50.0), Some(100.0)));
}

/// Peak of each output channel.
fn peaks(h: &mut Harness, channels: usize, blocks: usize) -> Vec<f32> {
    let mut out = vec![0.0f32; channels];
    let mut buf = vec![0.0f32; 512 * channels];
    for _ in 0..blocks {
        h.p.render(&mut buf, channels);
        for frame in buf.chunks(channels) {
            for (o, s) in out.iter_mut().zip(frame) {
                *o = o.max(s.abs());
            }
        }
    }
    out
}

#[test]
fn preset_blocks_route_their_preset() {
    let mut h = harness();
    h.p.configure(48_000.0, 4, None);
    h.tx.send(Msg::Instance(0, Some(piano()))).unwrap();
    h.tx.send(Msg::Instance(1, Some(midi_thru()))).unwrap();
    let item =
        |at: f64, inst, route| Item { at, len: 0.0, kind: ItemKind::Preset { bus: 0, channel: None, inst, route } };
    let items = vec![item(0.0, 0, Route::audio([2, 3])), item(4.0, 1, Route::midi(5))];
    h.tx.send(Msg::Song(Some(Box::new(SongRt { tempo: TempoMap::default(), items, len: 8.0 })))).unwrap();
    h.tx.send(Msg::Seek(0.0)).unwrap();
    render(&mut h, 64);
    h.midi_in.send((0, [0x90, 60, 100])).unwrap();
    let p = peaks(&mut h, 4, 10);
    assert!(p[0] == 0.0 && p[1] == 0.0 && p[2] > 0.01, "{p:?}");
    // A rebuilt instance keeps the block's route.
    h.tx.send(Msg::Instance(0, Some(piano()))).unwrap();
    h.midi_in.send((0, [0x90, 64, 100])).unwrap();
    let p = peaks(&mut h, 4, 10);
    assert!(p[0] == 0.0 && p[2] > 0.01, "{p:?}");
    // The same input switches to a preset that ends in MIDI, played to its block's port.
    h.tx.send(Msg::Seek(4.0)).unwrap();
    render(&mut h, 64);
    h.midi_in.send((0, [0x90, 62, 100])).unwrap();
    render(&mut h, 64);
    assert!(h.midi_out.try_iter().any(|m| m == (5, [0x90, 62, 100])));
}
