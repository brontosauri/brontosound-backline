//! Colors and style.

use backline_devices::Kind;
use backline_model::BlockKind;
use egui::{Color32, CornerRadius, Stroke, Visuals};

pub const BG: Color32 = Color32::from_rgb(0x14, 0x16, 0x1a);
pub const PANEL: Color32 = Color32::from_rgb(0x1b, 0x1e, 0x24);
pub const CARD: Color32 = Color32::from_rgb(0x24, 0x28, 0x30);
pub const LINE: Color32 = Color32::from_rgb(0x34, 0x39, 0x44);
pub const TEXT: Color32 = Color32::from_rgb(0xe6, 0xe8, 0xec);
pub const MUTED: Color32 = Color32::from_rgb(0x8a, 0x93, 0xa3);
pub const ACCENT: Color32 = Color32::from_rgb(0xff, 0x8a, 0x3d);
pub const OK: Color32 = Color32::from_rgb(0x3e, 0xcf, 0x8e);
pub const BAD: Color32 = Color32::from_rgb(0xff, 0x5d, 0x5d);
pub const INSTRUMENT: Color32 = Color32::from_rgb(0x5a, 0xa9, 0xff);
pub const MIDI_FX: Color32 = Color32::from_rgb(0xc3, 0x8b, 0xff);
pub const AUDIO_FX: Color32 = Color32::from_rgb(0x3e, 0xcf, 0x8e);
pub const TEMPO: Color32 = Color32::from_rgb(0xff, 0xd1, 0x66);

pub fn kind(kind: Option<Kind>) -> Color32 {
    match kind {
        Some(Kind::Instrument) => INSTRUMENT,
        Some(Kind::MidiEffect) => MIDI_FX,
        Some(Kind::AudioEffect) => AUDIO_FX,
        None => MUTED,
    }
}

pub fn block(kind: &BlockKind) -> Color32 {
    match kind {
        BlockKind::Preset(_) => ACCENT,
        BlockKind::Audio(_) => AUDIO_FX,
        BlockKind::Midi(_) => MIDI_FX,
        BlockKind::Tempo(_) => TEMPO,
        BlockKind::Scene(_) => INSTRUMENT,
    }
}

pub fn status(ok: bool) -> Color32 {
    if ok { OK } else { BAD }
}

pub fn install(ctx: &egui::Context) {
    let mut v = Visuals::dark();
    v.panel_fill = PANEL;
    v.window_fill = PANEL;
    v.extreme_bg_color = BG;
    v.faint_bg_color = CARD;
    v.selection.bg_fill = ACCENT.gamma_multiply(0.45);
    v.selection.stroke = Stroke::new(1.0, ACCENT);
    v.hyperlink_color = ACCENT;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
    v.widgets.inactive.bg_fill = CARD;
    v.widgets.inactive.weak_bg_fill = CARD;
    for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = CornerRadius::same(5);
    }
    ctx.set_visuals(v);
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = egui::vec2(8.0, 6.0);
        s.spacing.button_padding = egui::vec2(8.0, 4.0);
    });
}
