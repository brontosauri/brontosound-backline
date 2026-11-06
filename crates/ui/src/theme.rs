//! The design system: colors, type and shapes. Dark by default: it is used on dark stages.

use backline_devices::Kind;
use backline_model::BlockKind;
use egui::epaint::text::VariationCoords;
use egui::text::{LayoutJob, TextFormat, TextWrapping};
use egui::{
    Align2, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, FontTweak, Galley, Margin, Painter,
    Pos2, Rect, RichText, Shadow, Stroke, Visuals,
};
use std::sync::Arc;

const fn hex(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

// Surfaces, darkest to lightest. Fields sink below the panel; buttons rise above it.
pub const FIELD: Color32 = hex(0x11121B);
pub const GROUND: Color32 = hex(0x181823);
/// The strip the timeline's tabs sit on.
pub const GROUND_DEEP: Color32 = hex(0x161620);
pub const PANEL: Color32 = hex(0x1F1F2B);
pub const CARD: Color32 = hex(0x282936);
pub const HOVER: Color32 = hex(0x323341);
pub const LINE: Color32 = hex(0x383948);
/// Panel borders and dividers.
pub const EDGE: Color32 = hex(0x2C2C3A);
pub const RAISED: Color32 = hex(0x2E2F3D);
pub const RAISED_HOVER: Color32 = hex(0x3A3B4D);
pub const GHOST_HOVER: Color32 = hex(0x2B2C3A);
/// Dashed drop zones, empty knob rings.
pub const DASH: Color32 = hex(0x46485C);
/// Dashed outlines that must stand out: what pick mode can pick.
pub const DASH_STRONG: Color32 = hex(0x55566C);
/// Neutral value fills (sliders, faders).
pub const VALUE: Color32 = hex(0x8E90A8);
pub const FIELD_HOVER: Color32 = hex(0x4A4B5E);
pub const NAV_HOVER: Color32 = hex(0x232432);
/// Timeline: labelled bars, other bars, beats.
pub const RULER_MAJOR: Color32 = hex(0x44465A);
pub const GRID_BAR: Color32 = hex(0x262633);
pub const GRID_BEAT: Color32 = hex(0x20202B);
/// Menus: their fill and border, the second line of a row.
pub const MENU: Color32 = hex(0x2A2B39);
pub const MENU_LINE: Color32 = hex(0x3E3F52);
pub const DETAIL: Color32 = hex(0xA9ABBF);
pub const MENU_HOVER: Color32 = hex(0x343546);
pub const MENU_SELECTED: Color32 = hex(0x3A3B4E);
pub const KEY_WHITE: Color32 = hex(0xE6E6EE);
pub const KEY_BLACK: Color32 = hex(0x23232E);
pub const KEY_EDGE: Color32 = hex(0xA3A4B5);
pub const KEY_LABEL: Color32 = hex(0x5C5D70);

pub const TEXT: Color32 = hex(0xEDEEF5);
pub const TEXT2: Color32 = hex(0xB7B9CB);
pub const TEXT3: Color32 = hex(0x9899AE);
/// Handles, played songs.
pub const FAINT: Color32 = hex(0x6F7088);

/// The one main action, the selection, and anything mapped to hardware.
pub const ACCENT: Color32 = hex(0xFCA942);
pub const ACCENT_HOVER: Color32 = hex(0xFFB95E);
pub const ACCENT_FILL: Color32 = hex(0x55350D);
pub const ACCENT_EDGE: Color32 = hex(0x9A6420);
pub const ACCENT_TEXT: Color32 = hex(0xFFC469);
pub const ON_ACCENT: Color32 = hex(0x1E1405);
pub const READY: Color32 = hex(0x61DA92);
pub const READY_FILL: Color32 = hex(0x1B412A);
pub const PROBLEM: Color32 = hex(0xF66C6D);
pub const PROBLEM_FILL: Color32 = hex(0x542525);
pub const PROBLEM_EDGE: Color32 = hex(0x6B3036);
pub const PROBLEM_TEXT: Color32 = hex(0xFF9C9C);
pub const PROBLEM_LIGHT: Color32 = hex(0xFFD2D2);

/// One color family per kind of thing, the same on every screen.
#[derive(Clone, Copy, PartialEq)]
pub struct Signal {
    /// Icons, cables, poles.
    pub color: Color32,
    /// Blocks and flags.
    pub fill: Color32,
    /// Icon tiles and chips.
    pub tile: Color32,
    /// Block borders.
    pub edge: Color32,
    /// Text on tiles, notes inside clips.
    pub text: Color32,
}

pub const INSTRUMENT: Signal =
    Signal { color: hex(0xC39DEE), fill: hex(0x4B3860), tile: hex(0x392C47), edge: hex(0x6E5596), text: hex(0xDCC6FA) };
pub const AUDIO: Signal =
    Signal { color: hex(0x51CADE), fill: hex(0x0E4B54), tile: hex(0x11393F), edge: hex(0x1C6672), text: hex(0xA6E6F0) };
pub const MIDI: Signal =
    Signal { color: hex(0xF18DB5), fill: hex(0x5F3244), tile: hex(0x472834), edge: hex(0x7A4560), text: hex(0xF7B9D2) };
pub const SCENE: Signal =
    Signal { color: hex(0x85ABF0), fill: hex(0x2D4268), tile: hex(0x25334C), edge: hex(0x44609A), text: hex(0xCFDDFA) };
pub const TEMPO: Signal = Signal { color: TEXT2, fill: HOVER, tile: HOVER, edge: hex(0x4A4B60), text: hex(0xD3D5E2) };

pub fn kind(kind: Option<Kind>) -> Signal {
    match kind {
        Some(Kind::MidiEffect) => MIDI,
        Some(Kind::AudioEffect) => AUDIO,
        _ => INSTRUMENT,
    }
}

pub fn block(kind: &BlockKind) -> Signal {
    match kind {
        BlockKind::Preset(_) => INSTRUMENT,
        BlockKind::Audio(_) => AUDIO,
        BlockKind::Midi(_) => MIDI,
        BlockKind::Tempo(_) => TEMPO,
        BlockKind::Scene(_) => SCENE,
    }
}

pub fn status(ok: bool) -> Color32 {
    if ok { READY } else { PROBLEM }
}

/// Archivo, variable in weight (`wght` 100–900) and width (`wdth` 62–125).
const ARCHIVO: &[u8] = include_bytes!("../fonts/Archivo.ttf");
/// Button text: Archivo at weight 600.
const SEMIBOLD: &str = "semibold";

fn coords(weight: f32, width: f32) -> VariationCoords {
    VariationCoords::new([(b"wght", weight), (b"wdth", width)])
}

/// Text at `size` points and `weight` (400 regular, 600 semibold, 800 extra bold).
pub fn t(text: impl Into<String>, size: f32, weight: f32) -> RichText {
    RichText::new(text).size(size).variation(b"wght", weight)
}

/// Like [`t`], narrower: `width` 100 is normal, 72 condensed. For titles.
pub fn tw(text: impl Into<String>, size: f32, weight: f32, width: f32) -> RichText {
    t(text, size, weight).variation(b"wdth", width)
}

/// Lays out one line for the painter, truncated with "…" at `max_width`. The color is the
/// placeholder: pass the real one to [`Painter::galley`].
pub fn galley(p: &Painter, text: &str, size: f32, weight: f32, max_width: f32) -> Arc<Galley> {
    galley_w(p, text, size, weight, 100.0, max_width)
}

pub fn galley_w(p: &Painter, text: &str, size: f32, weight: f32, width: f32, max_width: f32) -> Arc<Galley> {
    let format = TextFormat {
        font_id: FontId::proportional(size),
        color: Color32::PLACEHOLDER,
        coords: coords(weight, width),
        ..Default::default()
    };
    let mut job = LayoutJob::single_section(text.to_owned(), format);
    job.wrap = TextWrapping::truncate_at_width(max_width.max(1.0));
    p.layout_job(job)
}

/// Lays out text wrapped at `max_width`, left-aligned, for the painter (placeholder color).
pub fn galley_left(p: &Painter, text: &str, size: f32, weight: f32, max_width: f32) -> Arc<Galley> {
    let format = TextFormat {
        font_id: FontId::proportional(size),
        color: Color32::PLACEHOLDER,
        coords: coords(weight, 100.0),
        ..Default::default()
    };
    let mut job = LayoutJob::single_section(text.to_owned(), format);
    job.wrap.max_width = max_width.max(1.0);
    p.layout_job(job)
}

/// Lays out text wrapped at `max_width`, for the painter (placeholder color).
pub fn galley_wrap(p: &Painter, text: &str, size: f32, weight: f32, max_width: f32) -> Arc<Galley> {
    let format = TextFormat {
        font_id: FontId::proportional(size),
        color: Color32::PLACEHOLDER,
        coords: coords(weight, 100.0),
        ..Default::default()
    };
    let mut job = LayoutJob::single_section(text.to_owned(), format);
    job.wrap.max_width = max_width.max(1.0);
    job.halign = egui::Align::Center;
    p.layout_job(job)
}

/// Paints `parts` (text, size, weight, color) left to right on one baseline; returns the
/// right edge.
pub fn baseline(p: &Painter, left: f32, baseline: f32, parts: &[(String, f32, f32, Color32)]) -> f32 {
    let mut x = left;
    for (text, size, weight, color) in parts {
        let g = galley(p, text, *size, *weight, f32::INFINITY);
        let base = g.rows.first().and_then(|r| r.row.glyphs.first().map(|gl| r.pos.y + gl.pos.y)).unwrap_or(size * 0.8);
        let w = g.size().x;
        p.galley(egui::pos2(x, baseline - base), g, *color);
        x += w;
    }
    x
}

/// Semibold text for fields that edit names.
pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(SEMIBOLD.into()))
}

/// Paints one line of text anchored at `pos`; returns where it went.
pub fn text(p: &Painter, pos: Pos2, anchor: Align2, text: &str, size: f32, weight: f32, color: Color32) -> Rect {
    text_max(p, pos, anchor, text, size, weight, color, f32::INFINITY)
}

/// [`text`], truncated at `max_width`.
#[allow(clippy::too_many_arguments)]
pub fn text_max(
    p: &Painter,
    pos: Pos2,
    anchor: Align2,
    text: &str,
    size: f32,
    weight: f32,
    color: Color32,
    max_width: f32,
) -> Rect {
    let g = galley(p, text, size, weight, max_width);
    let rect = anchor.anchor_size(pos, g.size());
    p.galley(rect.min, g, color);
    rect
}

fn fonts() -> FontDefinitions {
    let mut f = FontDefinitions::default();
    let archivo = |weight: f32| {
        Arc::new(
            FontData::from_static(ARCHIVO).tweak(FontTweak { coords: coords(weight, 100.0), ..Default::default() }),
        )
    };
    f.font_data.insert("archivo".into(), archivo(400.0));
    f.font_data.insert("archivo-semibold".into(), archivo(600.0));
    // egui's own fonts stay behind Archivo for symbols it lacks.
    let fallback = f.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    f.families.insert(FontFamily::Proportional, [vec!["archivo".into()], fallback.clone()].concat());
    f.families.insert(FontFamily::Name(SEMIBOLD.into()), [vec!["archivo-semibold".into()], fallback].concat());
    f
}

pub fn install(ctx: &egui::Context) {
    ctx.set_fonts(fonts());
    ctx.set_theme(egui::Theme::Dark);
    let mut v = Visuals::dark();
    v.panel_fill = GROUND;
    v.window_fill = hex(0x2A2B39);
    v.window_stroke = Stroke::new(1.0, hex(0x3E3F52));
    v.window_corner_radius = CornerRadius::same(10);
    v.menu_corner_radius = CornerRadius::same(10);
    let shadow = Shadow { offset: [0, 14], blur: 32, spread: 0, color: Color32::from_black_alpha(140) };
    v.popup_shadow = shadow;
    v.window_shadow = shadow;
    v.extreme_bg_color = FIELD;
    v.text_edit_bg_color = Some(FIELD);
    v.faint_bg_color = CARD;
    v.code_bg_color = FIELD;
    v.selection.bg_fill = ACCENT_FILL;
    v.selection.stroke = Stroke::new(1.0, ACCENT);
    v.hyperlink_color = ACCENT_TEXT;
    v.warn_fg_color = ACCENT;
    v.error_fg_color = PROBLEM;
    v.override_text_color = None;
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = PANEL;
    w.noninteractive.weak_bg_fill = PANEL;
    w.noninteractive.bg_stroke = Stroke::new(1.0, EDGE);
    w.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
    for (s, fill) in
        [(&mut w.inactive, RAISED), (&mut w.hovered, RAISED_HOVER), (&mut w.active, HOVER), (&mut w.open, HOVER)]
    {
        s.bg_fill = fill;
        s.weak_bg_fill = fill;
        s.bg_stroke = Stroke::NONE;
        s.fg_stroke = Stroke::new(1.5, TEXT);
        s.corner_radius = CornerRadius::same(8);
        s.expansion = 0.0;
    }
    w.noninteractive.corner_radius = CornerRadius::same(8);
    ctx.all_styles_mut(|s| {
        s.visuals = v.clone();
        s.spacing.item_spacing = egui::vec2(8.0, 6.0);
        s.spacing.button_padding = egui::vec2(12.0, 6.0);
        s.spacing.menu_margin = Margin::same(6);
        s.spacing.interact_size.y = 30.0;
        s.interaction.selectable_labels = false;
        use egui::TextStyle as T;
        s.text_styles = [
            (T::Small, FontId::proportional(12.0)),
            (T::Body, FontId::proportional(14.0)),
            (T::Button, FontId::new(13.5, FontFamily::Name(SEMIBOLD.into()))),
            (T::Heading, FontId::new(16.0, FontFamily::Name(SEMIBOLD.into()))),
            (T::Monospace, FontId::monospace(13.0)),
        ]
        .into();
    });
}
