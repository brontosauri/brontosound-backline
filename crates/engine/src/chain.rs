//! Device chains on the audio thread.

use crate::meter::Tap;
use backline_devices::{MAX_EVENTS, MidiEvent, MidiFx, Plugin, Transport, sort_events};

pub(crate) const MAX_BLOCK: usize = 512;
pub(crate) const CHANNELS: usize = 2;

pub(crate) enum Node {
    Audio {
        plugin: Box<dyn Plugin>,
        instrument: bool,
        bypass: bool,
    },
    Midi {
        fx: Box<dyn MidiFx>,
        bypass: bool,
    },
    Layers {
        layers: Vec<Layer>,
        midi_out: bool,
    },
    /// Measures the signal here; not a device.
    Tap(Box<Tap>),
}

pub(crate) struct Layer {
    pub(crate) keys: [u8; 2],
    pub(crate) gain: f32,
    pub(crate) chain: Chain,
    pub(crate) buf: Vec<Vec<f32>>,
    pub(crate) events: Vec<MidiEvent>,
}

impl Layer {
    pub(crate) fn new(keys: [u8; 2], gain: f32, chain: Chain) -> Self {
        Self { keys, gain, chain, buf: buffer(), events: Vec::with_capacity(MAX_EVENTS) }
    }
}

pub(crate) fn buffer() -> Vec<Vec<f32>> {
    vec![vec![0.0; MAX_BLOCK]; CHANNELS]
}

#[derive(Default)]
pub(crate) struct Chain {
    pub(crate) nodes: Vec<Node>,
}

fn is_note(e: &MidiEvent) -> bool {
    matches!(e.msg[0] & 0xF0, 0x80 | 0x90 | 0xA0)
}

impl Chain {
    /// Runs the chain over `io` (audio in/out) and `events` (MIDI in/out).
    pub(crate) fn process(&mut self, io: &mut [Vec<f32>], frames: usize, events: &mut Vec<MidiEvent>, t: &Transport) {
        for node in &mut self.nodes {
            match node {
                Node::Tap(tap) => tap.measure(io, frames, events),
                Node::Midi { fx, bypass } => {
                    if !*bypass {
                        fx.process(events, frames, t);
                    }
                }
                Node::Audio { plugin, instrument: true, bypass } => {
                    plugin.set_transport(t);
                    for e in events.iter() {
                        let at = e.offset as usize;
                        match e.msg[0] & 0xF0 {
                            0x90 if e.msg[2] > 0 => plugin.note_on(at, e.msg[1], e.msg[2]),
                            0x80 | 0x90 => plugin.note_off(at, e.msg[1]),
                            _ => plugin.midi(at, e.msg),
                        }
                    }
                    events.clear();
                    plugin.process(io, frames);
                    if *bypass {
                        clear(io, frames);
                    }
                }
                Node::Audio { plugin, bypass, .. } => {
                    if !*bypass {
                        plugin.set_transport(t);
                        plugin.process(io, frames);
                    }
                }
                Node::Layers { layers, midi_out } => {
                    for layer in layers.iter_mut() {
                        layer.events.clear();
                        let [lo, hi] = layer.keys;
                        layer.events.extend(events.iter().filter(|e| !is_note(e) || (lo..=hi).contains(&e.msg[1])));
                        for (dst, src) in layer.buf.iter_mut().zip(io.iter()) {
                            copy(dst, src, frames);
                        }
                        layer.chain.process(&mut layer.buf, frames, &mut layer.events, t);
                    }
                    if *midi_out {
                        events.clear();
                        for layer in layers.iter() {
                            let room = events.capacity().saturating_sub(events.len());
                            events.extend(layer.events.iter().take(room));
                        }
                        sort_events(events);
                    } else {
                        clear(io, frames);
                        for layer in layers.iter() {
                            for (dst, src) in io.iter_mut().zip(layer.buf.iter()) {
                                for (d, s) in dst.iter_mut().zip(src.iter()).take(frames) {
                                    *d += s * layer.gain;
                                }
                            }
                        }
                        events.clear();
                    }
                }
            }
        }
    }

    /// The `n`th device, depth first.
    fn nth(&mut self, n: usize) -> Option<&mut Node> {
        let mut i = n;
        self.find(&mut i)
    }

    fn find(&mut self, i: &mut usize) -> Option<&mut Node> {
        for node in &mut self.nodes {
            if let Node::Layers { layers, .. } = node {
                for l in layers {
                    if let Some(found) = l.chain.find(i) {
                        return Some(found);
                    }
                }
                continue;
            }
            if matches!(node, Node::Tap(_)) {
                continue;
            }
            if *i == 0 {
                return Some(node);
            }
            *i -= 1;
        }
        None
    }

    pub(crate) fn set_param(&mut self, device: usize, id: &str, value: f32) {
        match self.nth(device) {
            Some(Node::Audio { plugin, .. }) => _ = plugin.set_param(id, value),
            Some(Node::Midi { fx, .. }) => _ = fx.set_param(id, value),
            _ => {}
        }
    }

    #[cfg(test)]
    pub(crate) fn param(&mut self, device: usize, id: &str) -> Option<f32> {
        match self.nth(device)? {
            Node::Audio { plugin, .. } => plugin.param(id),
            _ => None,
        }
    }

    pub(crate) fn set_bypass(&mut self, device: usize, on: bool) {
        if let Some(Node::Audio { bypass, .. } | Node::Midi { bypass, .. }) = self.nth(device) {
            *bypass = on;
        }
    }

    /// Releases every note (all-notes-off to every instrument).
    pub(crate) fn notes_off(&mut self) {
        for node in &mut self.nodes {
            match node {
                Node::Audio { plugin, instrument: true, .. } => plugin.all_notes_off(),
                Node::Layers { layers, .. } => layers.iter_mut().for_each(|l| l.chain.notes_off()),
                _ => {}
            }
        }
    }
}

pub(crate) fn clear(io: &mut [Vec<f32>], frames: usize) {
    for ch in io {
        ch.iter_mut().take(frames).for_each(|x| *x = 0.0);
    }
}

fn copy(dst: &mut [f32], src: &[f32], frames: usize) {
    for (d, s) in dst.iter_mut().zip(src.iter()).take(frames) {
        *d = *s;
    }
}
