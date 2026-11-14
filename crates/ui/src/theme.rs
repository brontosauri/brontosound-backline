//! The design system: colors, type and shapes. Dark by default: it is used on dark stages. Light
//! matches Brontosound.

use backline_devices::Kind;
use backline_model::BlockKind;
use egui::epaint::text::VariationCoords;
use egui::text::{LayoutJob, TextFormat, TextWrapping};
use egui::{
    Align2, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, FontTweak, Galley, Margin, Painter,
    Pos2, Rect, RichText, Shadow, Stroke, Visuals,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

const fn hex(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

/// Light colors are on; else dark. [`apply`] sets this every frame.
static LIGHT: AtomicBool = AtomicBool::new(false);

pub fn light() -> bool {
    LIGHT.load(Ordering::Relaxed)
}

/// `dark` or `light`, as the colors are now.
pub fn pick(dark: u32, light: u32) -> Color32 {
    hex(if self::light() { light } else { dark })
}

/// One function per color: its dark and its light value.
macro_rules! palette {
    ($($(#[$doc:meta])* $name:ident $dark:literal $light:literal)*) => {
        $($(#[$doc])* pub fn $name() -> Color32 { pick($dark, $light) })*
    };
}

palette! {
    // Surfaces. Dark: darkest to lightest, fields sink below the panel. Light: white panels on grey.
    field 0x0F131A 0xF7F8FA
    ground 0x151922 0xEEF0F3
    /// The strip the timeline's tabs sit on.
    ground_deep 0x13171F 0xE7EAEE
    panel 0x1C202A 0xFFFFFF
    card 0x252A35 0xF3F4F6
    hover 0x2F343F 0xE5E7EB
    line 0x353B46 0xD1D5DB
    /// Panel borders and dividers.
    edge 0x282E39 0xE2E4E8
    raised 0x2B303B 0xEAECEF
    raised_hover 0x363D4B 0xE1E4E8
    ghost_hover 0x282D39 0xE9EBEE
    /// Dashed drop zones, empty knob rings.
    dash 0x434A5A 0xC9CED6
    /// Dashed outlines that must stand out: what pick mode can pick.
    dash_strong 0x52586A 0x9CA3AF
    /// Neutral value fills (sliders, faders).
    value 0x8992A5 0x6B7280
    field_hover 0x474D5C 0x9CA3AF
    nav_hover 0x202531 0xE4E7EB
    /// Timeline: labelled bars, other bars, beats.
    ruler_major 0x414858 0xC4C9D1
    grid_bar 0x20252F 0xECEEF1
    grid_beat 0x1D212A 0xF3F4F6
    /// Menus: their fill and border, the second line of a row.
    menu 0x272C38 0xFFFFFF
    menu_line 0x3B4150 0xD1D5DB
    detail 0xA4ADBD 0x5F6673
    menu_hover 0x313744 0xF3F4F6
    menu_selected 0x373D4C 0xE5E7EB
    key_white 0xE4E7ED 0xFFFFFF
    key_black 0x20242D 0x2B2F38
    key_edge 0x9FA6B3 0xC8CDD4
    key_label 0x575F6E 0x6B7280

    text1 0xECEFF4 0x111827
    text2 0xB3BBC9 0x4B5563
    text3 0x939BAC 0x5F6673
    /// Handles, played songs.
    faint 0x6A7286 0x9CA3AF

    /// The one main action, the selection, and anything mapped to hardware.
    accent 0xFF7D44 0xEB4F27
    accent_hover 0xFF9563 0xD9441E
    accent_fill 0x552615 0xFFE9E2
    accent_edge 0x9A4422 0xF2A48F
    accent_text 0xFFAC7E 0xB93F1F
    on_accent 0x1D0D07 0xFFFFFF
    ready 0x61DA92 0x15803D
    ready_fill 0x1B412A 0xDCFCE7
    problem 0xF66C6D 0xC81E1E
    problem_fill 0x542525 0xFDE8E8
    problem_edge 0x6B3036 0xF8B4B4
    problem_text 0xFF9C9C 0xB91C1C
    problem_light 0xFFD2D2 0x771D1D

    /// The Live page: dividers, the setlist, the footer, keyboard cards, buttons, beats not lit,
    /// scenes played and to come, the song playing in the setlist, the Live pill and its light.
    stage_line 0x20242E 0xE2E4E8
    stage_side 0x141821 0xEEF0F3
    stage_foot 0x11151D 0xE7EAEE
    stage_box 0x171B24 0xFFFFFF
    stage_box_edge 0x232733 0xE2E4E8
    stage_button 0x232733 0xE5E7EB
    stage_button_hover 0x313747 0xD9DCE1
    stage_beat_off 0x282C37 0xDDE1E6
    stage_past 0x171C25 0xF3F4F6
    stage_played 0x798292 0x9CA3AF
    stage_upcoming 0x222B42 0xE3E8F4
    stage_now 0x232737 0xE5E7EB
    live_fill 0x4A1F25 0xFDE8E8
    live_light 0xFF5D5D 0xDC2626

    /// The top bar: charcoal in light mode, like Brontosound's.
    header 0x151922 0x33302D
    header_hover 0x252A35 0x4A4642
    header_rule 0x282E39 0x57534E
    on_header 0xECEFF4 0xFFFFFF
    on_header_muted 0x939BAC 0xD6D3D1
}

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

const fn signal(color: u32, fill: u32, tile: u32, edge: u32, text: u32) -> Signal {
    Signal { color: hex(color), fill: hex(fill), tile: hex(tile), edge: hex(edge), text: hex(text) }
}

pub fn instrument() -> Signal {
    match light() {
        false => signal(0xC39DEE, 0x4B3860, 0x392C47, 0x6E5596, 0xDCC6FA),
        true => signal(0x885CB4, 0xEADCFB, 0xF4ECFF, 0xC4A6E8, 0x5B3587),
    }
}
pub fn audio() -> Signal {
    match light() {
        false => signal(0x51CADE, 0x0E4B54, 0x11393F, 0x1C6672, 0xA6E6F0),
        true => signal(0x00879D, 0xC5EFF7, 0xDCF6FB, 0x7DCCDA, 0x005865),
    }
}
pub fn midi() -> Signal {
    match light() {
        false => signal(0xF18DB5, 0x5F3244, 0x472834, 0x7A4560, 0xF7B9D2),
        true => signal(0xB44879, 0xFFDAE8, 0xFFE9F1, 0xE8A9C0, 0x802650),
    }
}
pub fn scene() -> Signal {
    match light() {
        false => signal(0x85ABF0, 0x2D4268, 0x25334C, 0x44609A, 0xCFDDFA),
        true => signal(0x4A72BD, 0xD6E7FF, 0xE6F1FF, 0xA2BEF2, 0x224993),
    }
}
pub fn tempo() -> Signal {
    Signal {
        color: text2(),
        fill: hover(),
        tile: hover(),
        edge: pick(0x474D5E, 0xC4C9D1),
        text: pick(0xCED7E0, 0x374151),
    }
}

pub fn kind(kind: Option<Kind>) -> Signal {
    match kind {
        Some(Kind::MidiEffect) => midi(),
        Some(Kind::AudioEffect) => audio(),
        _ => instrument(),
    }
}

pub fn block(kind: &BlockKind) -> Signal {
    match kind {
        BlockKind::Preset(_) => instrument(),
        BlockKind::Audio(_) => audio(),
        BlockKind::Midi(_) => midi(),
        BlockKind::Tempo(_) => tempo(),
        BlockKind::Scene(_) => scene(),
    }
}

pub fn status(ok: bool) -> Color32 {
    if ok { ready() } else { problem() }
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
    style(ctx);
}

/// Switches between dark and light colors; cheap when nothing changes.
pub fn apply(ctx: &egui::Context, light: bool) {
    if LIGHT.swap(light, Ordering::Relaxed) != light {
        style(ctx);
    }
}

/// egui's own colors and spacing, from the palette.
fn style(ctx: &egui::Context) {
    ctx.set_theme(if light() { egui::Theme::Light } else { egui::Theme::Dark });
    let mut v = if light() { Visuals::light() } else { Visuals::dark() };
    v.panel_fill = ground();
    v.window_fill = menu();
    v.window_stroke = Stroke::new(1.0, menu_line());
    v.window_corner_radius = CornerRadius::same(10);
    v.menu_corner_radius = CornerRadius::same(10);
    let shadow = Shadow {
        offset: [0, 14],
        blur: 32,
        spread: 0,
        color: Color32::from_black_alpha(if light() { 40 } else { 140 }),
    };
    v.popup_shadow = shadow;
    v.window_shadow = shadow;
    v.extreme_bg_color = field();
    v.text_edit_bg_color = Some(field());
    v.faint_bg_color = card();
    v.code_bg_color = field();
    v.selection.bg_fill = accent_fill();
    v.selection.stroke = Stroke::new(1.0, accent());
    v.hyperlink_color = accent_text();
    v.warn_fg_color = accent();
    v.error_fg_color = problem();
    v.override_text_color = None;
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = panel();
    w.noninteractive.weak_bg_fill = panel();
    w.noninteractive.bg_stroke = Stroke::new(1.0, edge());
    w.noninteractive.fg_stroke = Stroke::new(1.0, text1());
    for (s, fill) in [
        (&mut w.inactive, raised()),
        (&mut w.hovered, raised_hover()),
        (&mut w.active, hover()),
        (&mut w.open, hover()),
    ] {
        s.bg_fill = fill;
        s.weak_bg_fill = fill;
        s.bg_stroke = Stroke::NONE;
        s.fg_stroke = Stroke::new(1.5, text1());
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
