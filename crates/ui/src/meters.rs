//! Signal meters: what the engine's taps saw, smoothed for the eye. A MIDI meter shows note
//! velocity and lights for any message; an audio meter shows left and right (RMS solid, peak
//! lighter, a held peak tick) from −60 to 0 dB.

use crate::theme;
use backline_engine::Level;
use egui::{Color32, Rect, Response, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use std::collections::HashMap;

/// How long a MIDI bar takes to fall, and how long a peak tick holds, in seconds.
const FALL: f64 = 0.3;
const HOLD: f64 = 1.5;
/// How long the MIDI light stays on after a message.
const LIGHT: f64 = 0.12;
/// Audio bars fall this much of the scale per second.
const DROP: f32 = 1.2;

/// One tap, smoothed.
#[derive(Clone, Copy, Default)]
pub(crate) struct Smooth {
    velocity: u8,
    /// When `velocity` arrived.
    hit: f64,
    held: u8,
    light: f64,
    /// −60..0 dB as 0..1.
    peak: [f32; 2],
    rms: [f32; 2],
    hold: [(f32, f64); 2],
    /// Over 0 dB, until clicked (the output only).
    pub(crate) over: bool,
    /// The last peak, in dB, for the hover text.
    db: (f32, f32),
}

/// −60..0 dB as 0..1.
fn scale(x: f32) -> f32 {
    if x <= 0.0 || !x.is_finite() { 0.0 } else { ((20.0 * x.log10() + 60.0) / 60.0).clamp(0.0, 1.0) }
}

fn db(x: f32) -> f32 {
    if x > 0.0 && x.is_finite() { 20.0 * x.log10() } else { f32::NEG_INFINITY }
}

/// The taps of the patch being edited, and every patch's output for the strip.
#[derive(Default)]
pub(crate) struct Meters {
    taps: HashMap<String, Smooth>,
    /// The instance the taps belong to.
    key: String,
    tiles: HashMap<String, (f32, f64)>,
    now: f64,
}

impl Meters {
    /// Folds in what the engine measured since the last frame.
    pub(crate) fn update(&mut self, now: f64, key: &str, levels: Vec<(String, Level)>, out: &str) {
        if self.key != key {
            self.taps.clear();
            key.clone_into(&mut self.key);
        }
        let dt = (now - self.now).clamp(0.0, 0.25) as f32;
        self.now = now;
        for (tap, l) in levels {
            let s = self.taps.entry(tap.clone()).or_default();
            if l.midi {
                s.light = now;
            }
            if l.velocity > 0 {
                (s.velocity, s.hit) = (l.velocity, now);
            }
            s.held = l.held;
            for ch in 0..2 {
                let (p, r) = (scale(l.peak[ch]), scale(l.rms[ch]));
                s.peak[ch] = p.max(s.peak[ch] - DROP * dt);
                s.rms[ch] = r.max(s.rms[ch] - DROP * dt);
                if p >= s.hold[ch].0 || now - s.hold[ch].1 > HOLD {
                    s.hold[ch] = (p, now);
                }
            }
            let peak = l.peak[0].max(l.peak[1]);
            if peak > 0.0 || l.rms[0] > 0.0 {
                s.db = (db(peak), db(l.rms[0].max(l.rms[1])));
            }
            if tap == out && peak >= 1.0 {
                s.over = true;
            }
        }
    }

    /// A patch's output level for its tile, 0..1.
    pub(crate) fn tile(&mut self, name: &str, peak: f32) -> f32 {
        let now = self.now;
        let e = self.tiles.entry(name.to_string()).or_insert((0.0, now));
        let dt = (now - e.1).clamp(0.0, 0.25) as f32;
        e.0 = scale(peak).max(e.0 - DROP * dt);
        e.1 = now;
        e.0
    }

    pub(crate) fn get(&self, tap: &str) -> Smooth {
        self.taps.get(tap).copied().unwrap_or_default()
    }

    pub(crate) fn clear_over(&mut self, tap: &str) {
        if let Some(s) = self.taps.get_mut(tap) {
            s.over = false;
        }
    }

    /// The MIDI bar, 0..1: the last velocity falling to the highest one held.
    fn midi_bar(&self, s: &Smooth) -> f32 {
        let t = ((self.now - s.hit) / FALL).clamp(0.0, 1.0) as f32;
        let held = f32::from(s.held) / 127.0;
        (f32::from(s.velocity) / 127.0 * (1.0 - t)).max(held)
    }
}

pub(crate) const WIDTH: f32 = 18.0;
pub(crate) const HEIGHT: f32 = 44.0;

/// A meter for what a cable carries. `out`: it is the output, where the over light lives.
pub(crate) fn meter(ui: &mut Ui, m: &mut Meters, tap: &str, midi: bool, out: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(WIDTH, HEIGHT), Sense::click());
    let s = m.get(tap);
    if out && s.over && resp.clicked() {
        m.clear_over(tap);
    }
    paint(ui.painter(), rect, m, &s, midi, out);
    let text = if midi {
        if s.velocity == 0 && s.held == 0 {
            "No notes".to_string()
        } else if s.held > 0 {
            format!("Velocity {} · notes held up to {}", s.velocity, s.held)
        } else {
            format!("Velocity {}", s.velocity)
        }
    } else if s.db.0.is_finite() {
        format!("Peak {:.1} dB · RMS {:.0} dB", s.db.0, s.db.1.max(-99.0)).replace('-', "−")
    } else {
        "Silent".to_string()
    };
    let text = if out && s.over { format!("Over 0 dB: click to clear. {text}") } else { text };
    resp.on_hover_text(text)
}

fn paint(p: &egui::Painter, rect: Rect, m: &Meters, s: &Smooth, midi: bool, out: bool) {
    p.rect(rect, 6.0, theme::field(), Stroke::new(1.0, theme::edge()), StrokeKind::Inside);
    let led = Rect::from_center_size(pos2(rect.center().x, rect.top() + 6.0), vec2(6.0, 4.0));
    let lit = if midi {
        (m.now - s.light < LIGHT).then_some(theme::midi().color)
    } else {
        (out && s.over).then_some(theme::problem())
    };
    p.rect_filled(led, 2.0, lit.unwrap_or(theme::hover()));
    let bars =
        Rect::from_min_max(pos2(rect.left() + 4.0, led.bottom() + 3.0), pos2(rect.right() - 4.0, rect.bottom() - 4.0));
    let fill = |r: Rect, t: f32, c: Color32| {
        let top = r.bottom() - r.height() * t.clamp(0.0, 1.0);
        p.rect_filled(Rect::from_min_max(pos2(r.left(), top), r.max), 0.0, c);
    };
    if midi {
        let r = Rect::from_center_size(bars.center(), vec2(6.0, bars.height()));
        p.rect_filled(r, 2.0, theme::hover());
        fill(r, m.midi_bar(s), theme::midi().color);
        return;
    }
    for ch in 0..2 {
        let x = bars.center().x + if ch == 0 { -5.0 } else { 1.0 };
        let r = Rect::from_min_size(pos2(x, bars.top()), vec2(4.0, bars.height()));
        p.rect_filled(r, 2.0, theme::hover());
        fill(r, s.peak[ch], theme::audio().color.gamma_multiply(0.45));
        fill(r, s.rms[ch], theme::audio().color);
        let (h, _) = s.hold[ch];
        if h > 0.0 {
            let y = r.bottom() - r.height() * h;
            p.rect_filled(Rect::from_min_max(pos2(r.left(), y - 1.0), pos2(r.right(), y + 1.0)), 0.0, theme::text1());
        }
    }
}

/// A patch tile's 3px output line.
pub(crate) fn line(p: &egui::Painter, rect: Rect, level: f32, color: Color32) {
    if level > 0.0 {
        let r = Rect::from_min_size(pos2(rect.left(), rect.bottom() - 3.0), vec2(rect.width() * level, 3.0));
        p.rect_filled(r, 0.0, color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn midi_falls_to_what_is_held_and_over_waits_for_a_click() {
        let mut m = Meters::default();
        let note = Level { velocity: 100, held: 0, midi: true, ..Default::default() };
        m.update(1.0, "preset/A", vec![("".into(), note)], "out");
        assert!((m.midi_bar(&m.get("")) - 100.0 / 127.0).abs() < 1e-3);
        m.update(1.5, "preset/A", vec![("".into(), Level::default())], "out");
        assert_eq!(m.midi_bar(&m.get("")), 0.0, "fallen after 300 ms");
        let held = Level { held: 64, ..Default::default() };
        m.update(2.0, "preset/A", vec![("".into(), held)], "out");
        assert!((m.midi_bar(&m.get("")) - 64.0 / 127.0).abs() < 1e-3, "rests at the held velocity");

        let loud = Level { peak: [1.2, 0.5], rms: [0.5, 0.2], ..Default::default() };
        m.update(2.1, "preset/A", vec![("out".into(), loud), ("mid".into(), loud)], "out");
        assert!(m.get("out").over && !m.get("mid").over, "only the output goes over");
        m.update(5.0, "preset/A", vec![("out".into(), Level::default())], "out");
        assert!(m.get("out").over, "until clicked");
        m.clear_over("out");
        assert!(!m.get("out").over);
        m.update(5.1, "preset/B", Vec::new(), "out");
        assert_eq!(m.get("").velocity, 0, "another patch starts clean");
    }
}
