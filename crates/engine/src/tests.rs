//! The audio thread, driven offline.

use super::*;
use crate::chain::Chain;
use backline_model::TempoMap;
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
    let chain = instantiate(&nodes, 48_000.0, &mut Vec::new()).unwrap();
    Box::new(Instance::new(chain, true, Arc::default()))
}

/// An instance with no devices that sends its MIDI to output port 0.
fn midi_thru() -> Box<Instance> {
    let mut i = Instance::new(Chain::default(), true, Arc::default());
    i.midi_out = Some(0);
    Box::new(i)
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
    h.tx.send(Msg::Slot { bus: 0, channel: None, inst: Some(0) }).unwrap();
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
    let preset = |at: f64, inst| Item { at, len: 0.0, kind: ItemKind::Preset { bus: 0, channel: None, inst } };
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
    let preset = |at: f64, inst| Item { at, len: 0.0, kind: ItemKind::Preset { bus: 0, channel: None, inst } };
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

#[test]
fn surface_controls_drive_params() {
    let mut h = harness();
    h.tx.send(Msg::Instance(0, Some(piano()))).unwrap();
    h.tx.send(Msg::Slot { bus: 0, channel: None, inst: Some(0) }).unwrap();
    let control = ControlRt {
        sources: vec![(0, MidiCtl { channel: 1, number: 74, note: false })],
        targets: vec![TargetRt { device: 0, param: "brightness", min: 0.0, max: 100.0, curve: Curve::Linear }],
    };
    h.tx.send(Msg::Controls(0, vec![control])).unwrap();
    render(&mut h, 64);
    h.midi_in.send((0, [0xB0, 74, 127])).unwrap();
    render(&mut h, 64);
    assert!(h.events.try_iter().any(|e| e == Event::Control { inst: 0, control: 0, value: 1.0 }));
}
