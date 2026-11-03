//! Sound chains, shared by patches and players: devices as cards joined by cables (dashed pink
//! carries MIDI, solid teal carries audio), drop zones, and the selected device's settings.

use crate::icons::{self, Icon};
use crate::theme::{self, Signal};
use crate::widgets;
use crate::{Drag, theme::INSTRUMENT};
use backline_devices::{Kind, Unit};
use backline_engine::Flow;
use backline_model::{Control, Curve, Layer, Project, Slot, SlotKind, Target, find_mut, unique_name, walk};
use egui::{Align, Align2, Color32, Layout, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};

/// What the user asked for besides editing the chain.
#[derive(Default)]
pub(crate) struct Out {
    pub(crate) changed: bool,
    /// Open a referenced patch.
    pub(crate) open_preset: Option<String>,
    /// Open this device's own window.
    pub(crate) open_editor: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Op {
    Left,
    Right,
    Remove,
}

/// Colors of a rack's layers, in order.
pub(crate) const LAYERS: [Color32; 4] = [
    Color32::from_rgb(0xE2, 0xCF, 0xFF),
    Color32::from_rgb(0x9B, 0x7B, 0xE6),
    Color32::from_rgb(0xC3, 0x9D, 0xEE),
    Color32::from_rgb(0x7C, 0x5B, 0xC9),
];

pub(crate) fn layer_color(i: usize) -> Color32 {
    LAYERS.get(i % LAYERS.len()).copied().unwrap_or(theme::INSTRUMENT.color)
}

/// A slot's name and color.
pub(crate) fn label(s: &Slot) -> (String, Signal) {
    match &s.kind {
        SlotKind::Device { plugin, .. } => (
            backline_devices::info(plugin).map_or_else(|| plugin.clone(), |i| i.name.to_string()),
            theme::kind(backline_devices::kind(plugin)),
        ),
        SlotKind::Layers { .. } => ("Layers".into(), INSTRUMENT),
        SlotKind::Preset { preset } => (preset.clone(), INSTRUMENT),
    }
}

/// A patch's icon and colors, by what it takes and gives: an instrument (MIDI to audio), MIDI
/// effects (MIDI to MIDI) or audio effects (audio to audio).
pub(crate) fn patch_look(project: &Project, name: &str) -> (Icon, Signal) {
    match backline_engine::preset_flow(project, name) {
        Some((true, true)) => (Icon::Midi, theme::MIDI),
        Some((false, false)) => (Icon::Audio, theme::AUDIO),
        _ => (Icon::Keyboard, INSTRUMENT),
    }
}

fn icon(s: &Slot) -> Icon {
    match &s.kind {
        SlotKind::Device { plugin, .. } => match backline_devices::kind(plugin) {
            Some(Kind::AudioEffect) => Icon::Audio,
            Some(Kind::MidiEffect) => Icon::Midi,
            _ => Icon::Keyboard,
        },
        _ => Icon::Keyboard,
    }
}

/// The signal after `s` is still MIDI when it was MIDI before and `s` is a MIDI effect.
fn midi_after(s: &Slot, midi: bool) -> bool {
    match &s.kind {
        SlotKind::Device { plugin, .. } => midi && backline_devices::kind(plugin) == Some(Kind::MidiEffect),
        _ => false,
    }
}

pub(crate) fn slot_ids(chain: &[Slot]) -> Vec<String> {
    let mut ids = Vec::new();
    walk(chain, &mut |s| ids.push(s.id.clone()));
    ids
}

fn slot_for(drag: &Drag, ids: &mut Vec<String>) -> Option<Slot> {
    let (base, kind) = match drag {
        Drag::Device(id) => (
            backline_devices::info(id).map_or(id.as_str(), |i| i.short_name).to_lowercase(),
            SlotKind::Device { plugin: id.clone(), params: Default::default(), state: None },
        ),
        Drag::Preset(name) => (name.to_lowercase(), SlotKind::Preset { preset: name.clone() }),
        _ => return None,
    };
    let base: String = base.chars().map(|c| if c.is_alphanumeric() { c } else { '_' }).collect();
    let id = unique_name(&base, |n| ids.iter().any(|i| i == n));
    ids.push(id.clone());
    Some(Slot { id, bypass: false, kind })
}

/// Moves or removes the slot `id`, wherever it is in the chain.
pub(crate) fn apply(chain: &mut Vec<Slot>, id: &str, op: Op) -> bool {
    if let Some(i) = chain.iter().position(|s| s.id == id) {
        match op {
            Op::Remove => _ = chain.remove(i),
            Op::Left if i > 0 => chain.swap(i - 1, i),
            Op::Right if i + 1 < chain.len() => chain.swap(i, i + 1),
            _ => return false,
        }
        return true;
    }
    chain.iter_mut().any(|s| match &mut s.kind {
        SlotKind::Layers { layers } => layers.iter_mut().any(|l| apply(&mut l.chain, id, op)),
        _ => false,
    })
}

/// A cable `width` long through the middle of a `height` tall space.
fn cable(ui: &mut Ui, width: f32, height: f32, midi: bool) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let y = rect.center().y;
    widgets::cable(ui.painter(), pos2(rect.left(), y), pos2(rect.right(), y), midi);
}

/// A round end of a chain (where the signal comes in or goes out), its name below.
fn node(ui: &mut Ui, width: f32, height: f32, r: f32, icon: Icon, sig: Signal, text: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    let p = ui.painter();
    let c = rect.center();
    p.circle_filled(c, r, if resp.hovered() { sig.edge } else { sig.tile });
    icons::paint(p, Rect::from_center_size(c, Vec2::splat(r * 0.95)), icon, sig.color);
    let at = pos2(c.x, c.y + r + 6.0);
    theme::text_max(p, at, Align2::CENTER_TOP, text, 12.0, 400.0, theme::TEXT2, width + 10.0);
    resp
}

/// What each slot of a patch takes and gives, and where the thing being dragged may go.
/// Worked out from the project before the chain is borrowed for editing.
#[derive(Default)]
pub(crate) struct Fits {
    flows: Vec<Flow>,
    /// The dragged device or patch: its name and flow, `Err` when it fits nowhere.
    drag: Option<(String, Result<Flow, String>)>,
}

impl Fits {
    pub(crate) fn new(project: &Project, owner: &str, chain: &[Slot], drag: Option<&Drag>) -> Self {
        let flows = chain.iter().map(|s| backline_engine::slot_flow(project, owner, s).ok().flatten()).collect();
        let drag = drag
            .and_then(|d| slot_for(d, &mut Vec::new()))
            .map(|slot| (label(&slot).0, backline_engine::slot_flow(project, owner, &slot)));
        Self { flows, drag }
    }

    /// What the patch takes and gives; MIDI to audio when it is empty.
    fn ends(&self) -> (bool, bool) {
        let first = self.flows.iter().find_map(|f| *f).is_none_or(|f| f.0);
        let last = self.flows.iter().rev().find_map(|f| *f).is_some_and(|f| f.1);
        (first, last)
    }

    /// Whether the signal on the cable before slot `i` (`i` = len: after the last) is MIDI.
    fn midi_at(&self, i: usize) -> bool {
        self.flows.get(..i).unwrap_or_default().iter().rev().find_map(|f| *f).map_or(self.ends().0, |f| f.1)
    }

    /// Whether the dragged thing can go on the cable before slot `i`: it takes what comes in
    /// and gives what the next slot takes. The patch's own ends follow the chain.
    fn edge(&self, i: usize) -> bool {
        let Some((_, Ok(flow))) = &self.drag else { return false };
        let Some((takes, gives)) = *flow else { return true };
        let before = self.flows.get(..i).unwrap_or_default().iter().rev().find_map(|f| *f);
        let after = self.flows.get(i..).unwrap_or_default().iter().find_map(|f| *f);
        before.is_none_or(|f| f.1 == takes) && after.is_none_or(|f| f.0 == gives)
    }

    /// The dragged instrument's name, when dropping it on `slot` (the `i`th) layers them.
    fn stacks(&self, i: usize, slot: &Slot) -> Option<&str> {
        const INSTRUMENT: Option<(bool, bool)> = Some((true, false));
        let Some((name, Ok(INSTRUMENT))) = &self.drag else { return None };
        let flow = self.flows.get(i).copied().flatten();
        let fits = match slot.kind {
            SlotKind::Layers { .. } => flow.is_none() || flow == INSTRUMENT,
            _ => flow == INSTRUMENT,
        };
        fits.then_some(name.as_str())
    }
}

/// A cable that takes drops: while something is dragged over it, a plus where it fits, a
/// no-entry sign where it doesn't. Returns what was dropped where it fits.
fn edge(ui: &mut Ui, width: f32, height: f32, midi: bool, fits: bool) -> Option<std::sync::Arc<Drag>> {
    let (rect, resp) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let c = rect.center();
    let p = ui.painter();
    widgets::cable(p, pos2(rect.left(), c.y), pos2(rect.right(), c.y), midi);
    resp.dnd_hover_payload::<Drag>()?;
    if fits {
        p.circle_filled(c, 11.0, theme::ACCENT);
        icons::paint(p, Rect::from_center_size(c, Vec2::splat(14.0)), Icon::Plus, theme::ON_ACCENT);
        resp.dnd_release_payload::<Drag>()
    } else {
        p.circle(c, 11.0, theme::PROBLEM_FILL, Stroke::new(1.5, theme::PROBLEM));
        p.rect_filled(Rect::from_center_size(c, vec2(12.0, 3.0)), 1.0, theme::PROBLEM);
        None
    }
}

/// The patch's chain, from its input to its output. Devices drop on the cables (or, while the
/// chain is empty, on the drop zone); an instrument dropped on an instrument layers them.
/// `featured` are (device, param) pairs worth a knob on the card: the ones the patch's
/// controls drive.
pub(crate) fn row(
    ui: &mut Ui,
    chain: &mut Vec<Slot>,
    selected: &mut Option<String>,
    out: &mut Out,
    fits: &Fits,
    featured: &[(String, String)],
) {
    let mut ids = slot_ids(chain);
    let (midi_in, midi_out) = fits.ends();
    let height = chain
        .iter()
        .map(|s| match &s.kind {
            SlotKind::Layers { layers } => 54.0 + 37.0 * layers.len() as f32,
            _ => 150.0,
        })
        .fold(150.0f32, f32::max);
    // Wide enough for the device's name beside its icon and switch.
    let widths: Vec<f32> = chain
        .iter()
        .map(|s| match s.kind {
            SlotKind::Layers { .. } => 300.0,
            _ => (theme::galley(ui.painter(), &label(s).0, 13.5, 650.0, f32::INFINITY).size().x + 92.0)
                .clamp(156.0, 220.0),
        })
        .collect();
    let empty = chain.is_empty();
    let fixed = 48.0 + 56.0 + widths.iter().sum::<f32>() + if empty { 96.0 } else { 0.0 };
    let cables = if empty { 2.0 } else { (chain.len() + 1) as f32 };
    let cable_w = ((ui.available_width() - fixed) / cables).max(32.0);
    let mut op = None;
    let mut insert = None;
    egui::ScrollArea::horizontal().id_salt("chain").show(ui, |ui| {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let (icon, sig, text) = if midi_in {
                (Icon::Keyboard, theme::MIDI, "MIDI in")
            } else {
                (Icon::Audio, theme::AUDIO, "Audio in")
            };
            node(ui, 48.0, height, 21.0, icon, sig, text);
            if empty {
                cable(ui, cable_w, height, midi_in);
                let r = widgets::drop_zone(ui, vec2(96.0, height), "Drop a device");
                if fits.edge(0)
                    && let Some(d) = r.dnd_release_payload::<Drag>()
                {
                    insert = Some((0, d));
                }
                cable(ui, cable_w, height, midi_in);
            } else {
                let n = chain.len();
                for (i, slot) in chain.iter_mut().enumerate() {
                    if let Some(d) = edge(ui, cable_w, height, fits.midi_at(i), fits.edge(i)) {
                        insert = Some((i, d));
                    }
                    let w = widths.get(i).copied().unwrap_or(176.0);
                    let stack = fits.stacks(i, slot);
                    if let Some(o) = card(ui, slot, i, n, w, height, selected, out, featured, &mut ids, stack) {
                        op = Some((slot.id.clone(), o));
                    }
                }
                if let Some(d) = edge(ui, cable_w, height, midi_out, fits.edge(n)) {
                    insert = Some((n, d));
                }
            }
            let (icon, sig, text) = if midi_out {
                (Icon::Midi, theme::MIDI, "MIDI out")
            } else {
                (Icon::Speaker, theme::AUDIO, "Audio out")
            };
            node(ui, 56.0, height, 21.0, icon, sig, text);
        });
    });
    if let Some((i, d)) = insert
        && let Some(slot) = slot_for(&d, &mut ids)
    {
        *selected = Some(slot.id.clone());
        chain.insert(i.min(chain.len()), slot);
        out.changed = true;
    }
    if let Some((id, o)) = op {
        out.changed |= apply(chain, &id, o);
    }
}

/// Layers `new` with `slot`: into the rack's first empty layer or a new one, or `slot` and
/// `new` become a rack of two layers.
fn stack(slot: &mut Slot, new: Slot, ids: &mut Vec<String>) {
    if let SlotKind::Layers { layers } = &mut slot.kind {
        match layers.iter_mut().find(|l| l.chain.is_empty()) {
            Some(l) => l.chain.push(new),
            None => {
                let name = format!("Layer {}", layers.len() + 1);
                layers.push(Layer { name, chain: vec![new], ..Default::default() });
            }
        }
        return;
    }
    let id = unique_name("layers", |n| ids.iter().any(|i| i == n));
    ids.push(id.clone());
    let old = std::mem::replace(slot, Slot { id, bypass: false, kind: SlotKind::Layers { layers: Vec::new() } });
    if let SlotKind::Layers { layers } = &mut slot.kind {
        layers.push(Layer { name: "Layer 1".into(), chain: vec![old], ..Default::default() });
        layers.push(Layer { name: "Layer 2".into(), chain: vec![new], ..Default::default() });
    }
}

/// A rack's layer on its card. `new`: where a dropped instrument would go.
struct Row {
    name: String,
    plays: String,
    keys: String,
    new: bool,
}

impl Row {
    fn of(l: &Layer) -> Self {
        let keys = format!("{} to {}", widgets::note_name(l.keys[0]), widgets::note_name(l.keys[1]));
        Row {
            name: l.name.clone(),
            plays: l.chain.first().map_or("Empty".to_string(), |s| label(s).0),
            keys,
            new: false,
        }
    }
}

fn layer_rows(p: &egui::Painter, body: Rect, rows: &[Row], hovered: Option<usize>) {
    for (k, row) in rows.iter().enumerate() {
        let r = Rect::from_min_size(pos2(body.left(), body.top() + 37.0 * k as f32), vec2(body.width(), 30.0));
        let fill = if hovered == Some(k) { theme::RAISED_HOVER } else { theme::HOVER };
        let stroke = if row.new { Stroke::new(1.5, theme::ACCENT) } else { Stroke::NONE };
        p.rect(r, 8.0, fill, stroke, StrokeKind::Inside);
        p.rect_filled(
            Rect::from_center_size(pos2(r.left() + 15.0, r.center().y), Vec2::splat(10.0)),
            3.0,
            layer_color(k),
        );
        let at = pos2(r.left() + 28.0, r.center().y);
        let name = theme::text_max(p, at, Align2::LEFT_CENTER, &row.name, 13.5, 600.0, theme::TEXT, 80.0);
        // Key ranges only where they leave room for what the layer plays.
        let end = if r.width() >= 240.0 {
            let at = pos2(r.right() - 10.0, r.center().y);
            theme::text(p, at, Align2::RIGHT_CENTER, &row.keys, 12.5, 400.0, theme::TEXT2).left()
        } else {
            r.right()
        };
        let max = end - name.right() - 16.0;
        let color = if row.new { theme::ACCENT_TEXT } else { theme::TEXT3 };
        theme::text_max(
            p,
            pos2(name.right() + 8.0, r.center().y),
            Align2::LEFT_CENTER,
            &row.plays,
            12.5,
            400.0,
            color,
            max,
        );
    }
}

/// A device's card; returns a move or remove asked for from its menu.
#[allow(clippy::too_many_arguments)]
fn card(
    ui: &mut Ui,
    slot: &mut Slot,
    i: usize,
    n: usize,
    width: f32,
    height: f32,
    selected: &mut Option<String>,
    out: &mut Out,
    featured: &[(String, String)],
    ids: &mut Vec<String>,
    stacks: Option<&str>,
) -> Option<Op> {
    let (rect, resp) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    let is_sel = selected.as_deref() == Some(slot.id.as_str());
    let p = &ui.painter().clone();
    let layering = stacks.filter(|_| resp.dnd_hover_payload::<Drag>().is_some());
    let stroke =
        if is_sel || layering.is_some() { Stroke::new(1.5, theme::ACCENT) } else { Stroke::new(1.0, theme::CARD) };
    p.rect(rect, 12.0, theme::CARD, stroke, StrokeKind::Inside);
    if let Some(new) = layering {
        // What dropping here makes: a rack with the dragged instrument as a layer.
        let full = Row::of(&Layer::default()).keys;
        let rows = match &slot.kind {
            SlotKind::Layers { layers } => {
                let mut rows: Vec<Row> = layers.iter().map(Row::of).collect();
                match layers.iter().position(|l| l.chain.is_empty()).and_then(|k| rows.get_mut(k)) {
                    Some(r) => (r.plays, r.new) = (new.to_string(), true),
                    None => {
                        let name = format!("Layer {}", rows.len() + 1);
                        rows.push(Row { name, plays: new.to_string(), keys: full, new: true });
                    }
                }
                rows
            }
            _ => vec![
                Row { name: "Layer 1".into(), plays: label(slot).0, keys: full.clone(), new: false },
                Row { name: "Layer 2".into(), plays: new.to_string(), keys: full, new: true },
            ],
        };
        let head = Rect::from_min_size(rect.min + vec2(12.0, 11.0), vec2(width - 24.0, 24.0));
        widgets::paint_tile(
            p,
            Rect::from_min_size(head.min, Vec2::splat(24.0)),
            Icon::Keyboard,
            INSTRUMENT.tile,
            INSTRUMENT.color,
        );
        let at = pos2(head.left() + 32.0, head.center().y);
        theme::text_max(p, at, Align2::LEFT_CENTER, "Layers", 13.5, 650.0, theme::TEXT, width - 92.0);
        let body = Rect::from_min_max(
            pos2(rect.left() + 12.0, head.bottom() + 7.0),
            pos2(rect.right() - 12.0, rect.bottom() - 12.0),
        );
        layer_rows(&p.with_clip_rect(body), body, &rows, None);
        if let Some(new) = resp.dnd_release_payload::<Drag>().and_then(|d| slot_for(&d, ids)) {
            stack(slot, new, ids);
            *selected = Some(slot.id.clone());
            out.changed = true;
        }
        return None;
    }
    let (name, sig) = label(slot);
    let head = Rect::from_min_size(rect.min + vec2(12.0, 11.0), vec2(width - 24.0, 24.0));
    widgets::paint_tile(p, Rect::from_min_size(head.min, Vec2::splat(24.0)), icon(slot), sig.tile, sig.color);
    theme::text_max(
        p,
        pos2(head.left() + 32.0, head.center().y),
        Align2::LEFT_CENTER,
        &name,
        13.5,
        650.0,
        theme::TEXT,
        width - 92.0,
    );
    let mut on = !slot.bypass;
    widgets::region(ui, head, |ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let tip = if on { "On: click to bypass" } else { "Bypassed: click to turn on" };
            if widgets::switch_small(ui, &mut on, tip).changed() {
                slot.bypass = !on;
                out.changed = true;
            }
        });
    });
    let body = Rect::from_min_max(
        pos2(rect.left() + 12.0, head.bottom() + 7.0),
        pos2(rect.right() - 12.0, rect.bottom() - 12.0),
    );
    let id = slot.id.clone();
    match &mut slot.kind {
        SlotKind::Device { plugin, params, .. } => {
            if let Some(info) = backline_devices::info(plugin) {
                let mut shown: Vec<&backline_devices::ParamInfo> =
                    featured.iter().filter(|(d, _)| *d == id).filter_map(|(_, p)| info.param(p)).collect();
                shown.dedup_by(|a, b| a.id == b.id);
                if shown.is_empty() {
                    shown = info.params.iter().filter(|p| !matches!(p.unit, Unit::Choice)).take(2).collect();
                }
                widgets::region(ui, body, |ui| {
                    ui.horizontal_centered(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        for info in shown.iter().take(2) {
                            let mut v = params.get(info.id).copied().unwrap_or(info.default);
                            if widgets::knob_small(ui, &mut v, info, sig.color).changed() {
                                params.insert(info.id.to_string(), v);
                                out.changed = true;
                            }
                        }
                    });
                });
            } else {
                theme::text_max(
                    p,
                    body.left_top(),
                    Align2::LEFT_TOP,
                    "Not installed here",
                    12.5,
                    400.0,
                    theme::PROBLEM,
                    body.width(),
                );
            }
        }
        SlotKind::Layers { layers } => {
            let mut hovered = None;
            for k in 0..layers.len() {
                let r = Rect::from_min_size(pos2(body.left(), body.top() + 37.0 * k as f32), vec2(body.width(), 30.0));
                let lr = ui.interact(r, ui.scope_id().with(("layer", &id, k)), Sense::click());
                if lr.hovered() {
                    hovered = Some(k);
                }
                if lr.clicked() {
                    *selected = Some(id.clone());
                }
            }
            let rows: Vec<Row> = layers.iter().map(Row::of).collect();
            layer_rows(p, body, &rows, hovered);
        }
        SlotKind::Preset { preset } => {
            theme::text(p, body.left_top(), Align2::LEFT_TOP, "Patch inside this one", 12.5, 400.0, theme::TEXT3);
            let at =
                Rect::from_min_size(pos2(body.left() - 8.0, body.bottom() - 30.0), vec2(body.width() + 16.0, 30.0));
            let preset = preset.clone();
            widgets::region(ui, at, |ui| {
                if widgets::ghost(ui, Some(Icon::Right), "Open it").clicked() {
                    out.open_preset = Some(preset);
                }
            });
        }
    }
    let mut op = None;
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if resp.clicked() {
        *selected = Some(slot.id.clone());
    }
    resp.context_menu(|ui| op = menu(ui, slot, i, n, out));
    op
}

/// Move, remove, open: what a device's menu offers.
fn menu(ui: &mut Ui, slot: &Slot, i: usize, n: usize, out: &mut Out) -> Option<Op> {
    let mut op = None;
    if let SlotKind::Device { plugin, .. } = &slot.kind
        && backline_devices::is_external(plugin)
        && widgets::action(ui, Icon::Surface, "Open the plug-in's window").clicked()
    {
        out.open_editor = Some(slot.id.clone());
    }
    if i > 0 && widgets::action(ui, Icon::Left, "Move left").clicked() {
        op = Some(Op::Left);
    }
    if i + 1 < n && widgets::action(ui, Icon::Right, "Move right").clicked() {
        op = Some(Op::Right);
    }
    if widgets::danger(ui, Icon::Trash, "Remove").clicked() {
        op = Some(Op::Remove);
    }
    op
}

/// The selected slot's settings: a device's knobs, a rack's layers, or where a nested patch
/// lives. Right-click a knob to drive it from a control. Returns a move or remove.
pub(crate) fn params(
    ui: &mut Ui,
    slot: &mut Slot,
    controls: Option<&mut Vec<Control>>,
    selected: &mut Option<String>,
    out: &mut Out,
    ids: &mut Vec<String>,
) -> Option<Op> {
    let (name, sig) = label(slot);
    let mut op = None;
    ui.horizontal(|ui| {
        widgets::tile(ui, icon(slot), sig.tile, sig.color, 28.0);
        ui.label(theme::t(&name, 16.0, 650.0));
        if let SlotKind::Device { plugin, .. } = &slot.kind {
            let detail = backline_devices::external()
                .into_iter()
                .find(|e| &e.id == plugin)
                .map_or("Built in".to_string(), |e| format!("{} {}", e.vendor, e.format));
            widgets::label(ui, &detail);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if widgets::ghost(ui, Some(Icon::Trash), "Remove").clicked() {
                op = Some(Op::Remove);
            }
            if widgets::icon_button(ui, Icon::Right, "Move right").clicked() {
                op = Some(Op::Right);
            }
            if widgets::icon_button(ui, Icon::Left, "Move left").clicked() {
                op = Some(Op::Left);
            }
            if let SlotKind::Device { plugin, .. } = &slot.kind
                && backline_devices::is_external(plugin)
                && widgets::secondary(ui, None, "Open its window").clicked()
            {
                out.open_editor = Some(slot.id.clone());
            }
        });
    });
    ui.add_space(6.0);
    let id = slot.id.clone();
    match &mut slot.kind {
        SlotKind::Device { plugin, params, .. } => {
            let Some(info) = backline_devices::info(plugin) else {
                ui.label(
                    theme::t(format!("{plugin} isn't installed on this computer."), 14.0, 400.0).color(theme::PROBLEM),
                );
                return op;
            };
            if info.params.is_empty() {
                widgets::hint(ui, "Nothing to set.");
            }
            let mut controls = controls;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 10.0);
                for p in info.params.iter().take(256) {
                    let mut v = params.get(p.id).copied().unwrap_or(p.default);
                    let r = widgets::knob(ui, &mut v, p, sig.color);
                    if r.changed() {
                        if (v - p.default).abs() < f32::EPSILON {
                            params.remove(p.id);
                        } else {
                            params.insert(p.id.to_string(), v);
                        }
                        out.changed = true;
                    }
                    if let Some(controls) = controls.as_deref_mut() {
                        r.context_menu(|ui| {
                            widgets::label(ui, "Drive it from a control");
                            let target = Target {
                                device: id.clone(),
                                param: p.id.into(),
                                min: p.min,
                                max: p.max,
                                curve: Curve::Linear,
                            };
                            for c in controls.iter_mut() {
                                if widgets::item(ui, false, &c.name).clicked() {
                                    c.targets.push(target.clone());
                                    out.changed = true;
                                }
                            }
                            if widgets::action(ui, Icon::Plus, "New control").clicked() {
                                controls.push(Control { name: p.name.into(), element: None, targets: vec![target] });
                                out.changed = true;
                            }
                        });
                    }
                }
            });
            if controls.is_some() {
                widgets::hint(ui, "Right-click a knob to put it on a control.");
            }
        }
        SlotKind::Layers { layers } => layer_editor(ui, layers, selected, out, ids),
        SlotKind::Preset { preset } => {
            widgets::hint(ui, &format!("This plays the patch {preset}. Change its sound there."));
            if widgets::secondary(ui, Some(Icon::Right), &format!("Open {preset}")).clicked() {
                out.open_preset = Some(preset.clone());
            }
        }
    }
    op
}

/// A rack's layers: name, key range, level, and each layer's own chain.
fn layer_editor(
    ui: &mut Ui,
    layers: &mut Vec<Layer>,
    selected: &mut Option<String>,
    out: &mut Out,
    ids: &mut Vec<String>,
) {
    let mut remove = None;
    for (k, l) in layers.iter_mut().enumerate() {
        widgets::card().inner_margin(egui::Margin::symmetric(12, 10)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let (r, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
                ui.painter().rect_filled(r, 3.0, layer_color(k));
                out.changed |= widgets::inline_field(ui, &mut l.name, 110.0).changed();
                widgets::label(ui, "Keys");
                let d = widgets::stepper(ui, &widgets::note_name(l.keys[0]), 92.0);
                l.keys[0] = (i32::from(l.keys[0]) + d).clamp(0, i32::from(l.keys[1])) as u8;
                out.changed |= d != 0;
                widgets::label(ui, "to");
                let d = widgets::stepper(ui, &widgets::note_name(l.keys[1]), 92.0);
                l.keys[1] = (i32::from(l.keys[1]) + d).clamp(i32::from(l.keys[0]), 127) as u8;
                out.changed |= d != 0;
                widgets::label(ui, "Level");
                let mut t = (l.volume_db + 60.0) / 72.0;
                if widgets::slider(ui, &mut t, 90.0).changed() {
                    l.volume_db = (t * 72.0 - 60.0).round();
                    out.changed = true;
                }
                ui.label(theme::t(format!("{:.0} dB", l.volume_db), 12.5, 400.0).color(theme::TEXT3));
                let (icon, tip) =
                    if l.mute { (Icon::Mute, "Muted: click to hear it") } else { (Icon::Speaker, "Mute this layer") };
                let color = if l.mute { theme::PROBLEM } else { theme::TEXT3 };
                if widgets::icon_button_sized(ui, icon, tip, 28.0, color).clicked() {
                    l.mute = !l.mute;
                    out.changed = true;
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if widgets::icon_button(ui, Icon::Close, "Remove this layer").clicked() {
                        remove = Some(k);
                    }
                });
            });
            ui.add_space(6.0);
            egui::ScrollArea::horizontal().id_salt(("layer_chain", k)).show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    cards(ui, &mut l.chain, ids, selected, "Drop a device", true, out);
                });
            });
        });
        ui.add_space(4.0);
    }
    if let Some(k) = remove {
        layers.remove(k);
        out.changed = true;
    }
    if widgets::ghost(ui, Some(Icon::Plus), "Add a layer").clicked() {
        layers.push(Layer { name: format!("Layer {}", layers.len() + 1), ..Default::default() });
        out.changed = true;
    }
}

/// Small cards for a chain (players, layers), then a drop zone. Clicking a card selects it.
fn cards(
    ui: &mut Ui,
    chain: &mut Vec<Slot>,
    ids: &mut Vec<String>,
    selected: &mut Option<String>,
    drop: &str,
    midi: bool,
    out: &mut Out,
) {
    let mut op = None;
    let n = chain.len();
    let mut flow = midi;
    for (i, slot) in chain.iter_mut().enumerate() {
        if i > 0 {
            cable(ui, 18.0, 76.0, flow);
        }
        let (rect, resp) = ui.allocate_exact_size(vec2(124.0, 76.0), Sense::click());
        let is_sel = selected.as_deref() == Some(slot.id.as_str());
        let (name, sig) = label(slot);
        let p = ui.painter();
        let fill = if resp.hovered() { theme::HOVER } else { theme::CARD };
        let stroke = if is_sel { Stroke::new(1.5, theme::ACCENT) } else { Stroke::new(1.0, fill) };
        p.rect(rect, 10.0, fill, stroke, StrokeKind::Inside);
        let fade = if slot.bypass { 0.45 } else { 1.0 };
        let tile = Rect::from_min_size(rect.min + vec2(10.0, 10.0), Vec2::splat(22.0));
        widgets::paint_tile(p, tile, icon(slot), sig.tile, sig.color.gamma_multiply(fade));
        let at = pos2(tile.right() + 7.0, tile.center().y);
        theme::text_max(
            p,
            at,
            Align2::LEFT_CENTER,
            &name,
            13.0,
            650.0,
            theme::TEXT.gamma_multiply(fade),
            rect.right() - at.x - 8.0,
        );
        let summary = if slot.bypass { "Off".to_string() } else { summary(slot) };
        let at = pos2(rect.left() + 10.0, rect.bottom() - 10.0);
        theme::text_max(p, at, Align2::LEFT_BOTTOM, &summary, 12.0, 400.0, theme::TEXT3, rect.width() - 20.0);
        if resp.clicked() {
            *selected = if is_sel { None } else { Some(slot.id.clone()) };
        }
        resp.on_hover_cursor(egui::CursorIcon::PointingHand).context_menu(|ui| {
            let text = if slot.bypass { "Turn on" } else { "Turn off" };
            if widgets::action(ui, Icon::Speaker, text).clicked() {
                slot.bypass = !slot.bypass;
                out.changed = true;
            }
            if let Some(o) = menu(ui, slot, i, n, out) {
                op = Some((slot.id.clone(), o));
            }
        });
        flow = midi_after(slot, flow);
    }
    if n > 0 {
        cable(ui, 18.0, 76.0, flow);
    }
    let r = widgets::drop_zone(ui, vec2(96.0, 76.0), drop);
    if let Some(d) = r.dnd_release_payload::<Drag>() {
        let fits = match &*d {
            Drag::Device(id) => {
                let kind = backline_devices::kind(id);
                if midi {
                    kind == Some(Kind::MidiEffect)
                } else {
                    kind == Some(Kind::AudioEffect) || drop == "Drop a device"
                }
            }
            Drag::Preset(_) => drop == "Drop a device",
            _ => false,
        };
        if fits && let Some(slot) = slot_for(&d, ids) {
            *selected = Some(slot.id.clone());
            chain.push(slot);
            out.changed = true;
        }
    }
    if let Some((id, o)) = op {
        out.changed |= apply(chain, &id, o);
    }
}

/// A device's first setting, in words: "Ceiling −1.0 dB".
fn summary(s: &Slot) -> String {
    match &s.kind {
        SlotKind::Device { plugin, params, .. } => backline_devices::info(plugin)
            .and_then(|i| i.params.first())
            .map(|p| format!("{} {}", p.name, p.format(params.get(p.id).copied().unwrap_or(p.default))))
            .unwrap_or_default(),
        SlotKind::Preset { .. } => "Patch".into(),
        SlotKind::Layers { layers } => format!("{} layers", layers.len()),
    }
}

/// How a player's chain ends.
pub(crate) enum End<'a> {
    /// Audio out to one of `options`.
    Output(&'a mut String, &'a [String]),
    /// A patch that plays the notes (then audio out), or none (then a MIDI output).
    Instrument {
        instrument: &'a mut Option<String>,
        presets: &'a [String],
        output: &'a mut String,
        audio: &'a [String],
        midi: &'a [String],
    },
}

/// A player's chain, compact: effects, then where the sound goes. Clicking an effect shows its
/// knobs below. True when something changed.
pub(crate) fn small(ui: &mut Ui, key: &str, chain: &mut Vec<Slot>, drop: &str, midi: bool, end: End) -> bool {
    let sel_id = egui::Id::unique(("player_selection", key));
    let mut sel: Option<String> = ui.data(|d| d.get_temp(sel_id)).unwrap_or(None);
    let mut ids = slot_ids(chain);
    let mut out = Out::default();
    egui::ScrollArea::horizontal().id_salt(("player_chain", key)).show(ui, |ui| {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            cards(ui, chain, &mut ids, &mut sel, drop, midi, &mut out);
            match end {
                End::Output(output, options) => {
                    cable(ui, 24.0, 76.0, midi);
                    out.changed |= output_node(ui, output, options, false);
                }
                End::Instrument { instrument, presets, output, audio, midi: outs } => {
                    cable(ui, 24.0, 76.0, true);
                    out.changed |= instrument_card(ui, instrument, presets);
                    let sound = instrument.is_some();
                    cable(ui, 24.0, 76.0, !sound);
                    let options = if sound { audio } else { outs };
                    out.changed |= output_node(ui, output, options, !sound);
                }
            }
        });
    });
    if let Some(id) = sel.clone()
        && let Some(slot) = find_mut(chain, &id)
        && let SlotKind::Device { plugin, params, .. } = &mut slot.kind
        && let Some(info) = backline_devices::info(plugin)
    {
        let color = theme::kind(backline_devices::kind(plugin)).color;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(4.0, 8.0);
            for p in info.params.iter().take(64) {
                let mut v = params.get(p.id).copied().unwrap_or(p.default);
                if widgets::knob(ui, &mut v, p, color).changed() {
                    params.insert(p.id.to_string(), v);
                    out.changed = true;
                }
            }
        });
    }
    ui.data_mut(|d| d.insert_temp(sel_id, sel));
    out.changed
}

fn output_node(ui: &mut Ui, output: &mut String, options: &[String], midi: bool) -> bool {
    let (icon, sig) = if midi { (Icon::Midi, theme::MIDI) } else { (Icon::Speaker, theme::AUDIO) };
    let text = if output.is_empty() { "Pick one" } else { output.as_str() };
    let resp = node(ui, 64.0, 76.0, 19.0, icon, sig, text)
        .on_hover_text("Where the sound goes")
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let mut changed = false;
    egui::Popup::menu(&resp).width(200.0).show(|ui| {
        for o in options {
            if widgets::item(ui, o == output, o).clicked() {
                *output = o.clone();
                changed = true;
            }
        }
        if options.is_empty() {
            widgets::hint(ui, "Set up outputs in Settings.");
        }
    });
    changed
}

fn instrument_card(ui: &mut Ui, instrument: &mut Option<String>, presets: &[String]) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(124.0, 76.0), Sense::click());
    let p = ui.painter();
    match instrument.as_deref() {
        Some(name) => {
            p.rect_filled(rect, 10.0, if resp.hovered() { theme::HOVER } else { theme::CARD });
            let tile = Rect::from_min_size(rect.min + vec2(10.0, 10.0), Vec2::splat(22.0));
            widgets::paint_tile(p, tile, Icon::Keyboard, INSTRUMENT.tile, INSTRUMENT.color);
            let at = pos2(tile.right() + 7.0, tile.center().y);
            theme::text_max(p, at, Align2::LEFT_CENTER, name, 13.0, 650.0, theme::TEXT, rect.right() - at.x - 8.0);
            theme::text(
                p,
                pos2(rect.left() + 10.0, rect.bottom() - 10.0),
                Align2::LEFT_BOTTOM,
                "Patch",
                12.0,
                400.0,
                theme::TEXT3,
            );
        }
        None => {
            widgets::dashed(p, rect.shrink(0.75), 10.0, theme::DASH);
            theme::text(p, rect.center(), Align2::CENTER_CENTER, "No instrument", 12.5, 400.0, theme::TEXT3);
        }
    }
    let resp = resp.on_hover_text("The patch that plays these notes").on_hover_cursor(egui::CursorIcon::PointingHand);
    let mut changed = false;
    egui::Popup::menu(&resp).width(220.0).show(|ui| {
        for n in presets {
            if widgets::item(ui, instrument.as_ref() == Some(n), n).clicked() {
                *instrument = Some(n.clone());
                changed = true;
            }
        }
        ui.separator();
        if widgets::item(ui, instrument.is_none(), "No instrument: send MIDI out").clicked() {
            *instrument = None;
            changed = true;
        }
    });
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use backline_model::Preset;

    fn fits(chain: &[&str], drag: Drag) -> Fits {
        let mut project = Project::new("/tmp".into());
        project.presets.insert("Me".into(), Preset::default());
        let chain: Vec<Slot> = chain.iter().map(|p| Slot::device(p, p)).collect();
        Fits::new(&project, "Me", &chain, Some(&drag))
    }

    #[test]
    fn devices_go_where_they_get_what_they_take() {
        let dev = |id: &str| Drag::Device(id.into());
        let edges = |f: &Fits, n: usize| (0..=n).map(|i| f.edge(i)).collect::<Vec<_>>();
        assert_eq!(edges(&fits(&[], dev("room_reverb")), 0), [true]);
        assert_eq!(edges(&fits(&["mono_synth"], dev("velocity")), 1), [true, false]);
        assert_eq!(edges(&fits(&["mono_synth"], dev("room_reverb")), 1), [false, true]);
        assert_eq!(edges(&fits(&["mono_synth"], dev("stage_piano")), 1), [false, false]);
        // The patch's ends follow the chain: an instrument can lead an audio patch.
        assert_eq!(edges(&fits(&["room_reverb"], dev("stage_piano")), 1), [true, false]);
        assert_eq!(edges(&fits(&["velocity"], dev("stage_piano")), 1), [false, true]);
        assert_eq!(edges(&fits(&["mono_synth"], Drag::Preset("Me".into())), 1), [false, false]);
    }

    #[test]
    fn instruments_stack_on_instruments() {
        let f = fits(&["mono_synth", "room_reverb"], Drag::Device("stage_piano".into()));
        let synth = Slot::device("s", "mono_synth");
        assert_eq!(f.stacks(0, &synth), Some("Stage Piano"));
        assert_eq!(f.stacks(1, &Slot::device("r", "room_reverb")), None);
        assert_eq!(fits(&["mono_synth"], Drag::Device("velocity".into())).stacks(0, &synth), None);

        let mut ids = vec!["s".to_string()];
        let mut slot = synth.clone();
        stack(&mut slot, Slot::device("p", "stage_piano"), &mut ids);
        let SlotKind::Layers { layers } = &slot.kind else { panic!("not a rack") };
        assert_eq!(layers.iter().map(|l| (l.keys, l.chain.len())).collect::<Vec<_>>(), [([0, 127], 1), ([0, 127], 1)]);
        assert_eq!(layers.first().and_then(|l| l.chain.first()), Some(&synth));
    }
}
