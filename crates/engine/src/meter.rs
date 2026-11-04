//! Signal meters: taps in a chain that the audio thread measures and the UI reads.

use backline_devices::MidiEvent;
use std::sync::atomic::{AtomicU32, Ordering};

/// What one tap saw, shared with the UI.
#[derive(Default)]
pub(crate) struct Meter {
    /// Highest |sample| per channel since the last read.
    peak: [AtomicU32; 2],
    /// Highest block mean square per channel since the last read.
    square: [AtomicU32; 2],
    /// Highest note-on velocity since the last read.
    velocity: AtomicU32,
    /// Highest velocity of the notes held now.
    held: AtomicU32,
    /// MIDI messages since the last read.
    messages: AtomicU32,
}

/// What a tap saw since it was last read.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Level {
    /// Left and right, linear.
    pub peak: [f32; 2],
    pub rms: [f32; 2],
    /// Highest note-on velocity (0: none).
    pub velocity: u8,
    /// Highest velocity of the notes still held.
    pub held: u8,
    /// Any MIDI message went by.
    pub midi: bool,
}

impl Meter {
    pub(crate) fn read(&self) -> Level {
        let take = |a: &AtomicU32| f32::from_bits(a.swap(0, Ordering::Relaxed));
        let [pl, pr] = &self.peak;
        let [sl, sr] = &self.square;
        Level {
            peak: [take(pl), take(pr)],
            rms: [take(sl).max(0.0).sqrt(), take(sr).max(0.0).sqrt()],
            velocity: self.velocity.swap(0, Ordering::Relaxed).min(127) as u8,
            held: self.held.load(Ordering::Relaxed).min(127) as u8,
            midi: self.messages.swap(0, Ordering::Relaxed) > 0,
        }
    }
}

/// Keeps the larger of what is stored and `v` (one writer: the audio thread).
fn raise(a: &AtomicU32, v: f32) {
    let old = f32::from_bits(a.load(Ordering::Relaxed));
    if v > old || !old.is_finite() {
        a.store(v.to_bits(), Ordering::Relaxed);
    }
}

/// A tap on the audio thread: its meter and the notes held where it sits.
pub(crate) struct Tap {
    pub(crate) meter: std::sync::Arc<Meter>,
    held: [u8; 128],
}

impl Tap {
    pub(crate) fn new(meter: std::sync::Arc<Meter>) -> Self {
        Self { meter, held: [0; 128] }
    }

    pub(crate) fn measure(&mut self, io: &[Vec<f32>], frames: usize, events: &[MidiEvent]) {
        let m = &self.meter;
        for (ch, (peak, square)) in io.iter().zip(m.peak.iter().zip(m.square.iter())) {
            let (mut p, mut s) = (0.0f32, 0.0f32);
            for x in ch.iter().take(frames) {
                p = p.max(x.abs());
                s += x * x;
            }
            raise(peak, p);
            raise(square, s / frames.max(1) as f32);
        }
        if events.is_empty() {
            return;
        }
        m.messages.fetch_add(events.len() as u32, Ordering::Relaxed);
        let mut notes = false;
        for e in events {
            let [status, note, vel] = e.msg;
            match status & 0xF0 {
                0x80 | 0x90 => {
                    let on = status & 0xF0 == 0x90 && vel > 0;
                    if on && u32::from(vel) > m.velocity.load(Ordering::Relaxed) {
                        m.velocity.store(u32::from(vel), Ordering::Relaxed);
                    }
                    if let Some(h) = self.held.get_mut(usize::from(note & 0x7F)) {
                        *h = if on { vel } else { 0 };
                    }
                    notes = true;
                }
                0xB0 if note == 123 => {
                    self.held = [0; 128];
                    notes = true;
                }
                _ => {}
            }
        }
        if notes {
            let held = self.held.iter().copied().max().unwrap_or(0);
            m.held.store(u32::from(held), Ordering::Relaxed);
        }
    }
}
