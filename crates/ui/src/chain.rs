//! Sound chains, shared by patches and players: devices as blocks joined by cables (pink carries
//! MIDI, cyan carries audio) with a meter on each, where dragged devices and patches drop, and
//! what is selected in a chain: a device's knobs, a rack's layers or a patch block's own chain,
//! each opening below the chain that holds it.

use crate::icons::{self, Icon};
use crate::meters::{self, Meters};
use crate::theme::{self, INSTRUMENT, Signal};
use crate::{Drag, widgets};
use backline_devices::{Kind, ParamInfo, Unit};
use backline_engine::Flow;
use backline_model::{
    Control, Curve, Layer, Preset, Project, Slot, SlotKind, Target, find_mut, parent_mut, path_to, unique_name, walk,
    walk_mut,
};
use egui::{
    Align, Align2, Color32, Frame, Layout, Margin, Rect, Response, Sense, Shape, Stroke, StrokeKind, Ui, UiBuilder,
    Vec2, pos2, vec2,
};
use std::collections::HashMap;

/// What the user asked for besides editing the chain.
#[derive(Default)]
pub(crate) struct Out {
    pub(crate) changed: bool,
    /// Open a referenced patch.
    pub(crate) open_preset: Option<String>,
    /// Open this device's own window.
    pub(crate) open_editor: Option<String>,
    /// Move or remove a slot.
    pub(crate) op: Option<(String, Op)>,
    /// A knob clicked in pick mode: (device, param).
    pub(crate) picked: Option<(String, String)>,
    /// A knob's menu put it on a control (`None`: a new control named after the knob).
    pub(crate) to_control: Option<(Option<usize>, Target, String)>,
    /// Save a patch block to the library: its name and chain.
    pub(crate) save: Option<(String, Vec<Slot>)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Op {
    Left,
    Right,
    Remove,
}

/// A patch control as a chain sees it: what it turns and where it sits on the surface.
pub(crate) struct Ctl {
    pub(crate) name: String,
    pub(crate) element: Option<String>,
    pub(crate) params: Vec<(String, String)>,
}

/// What a patch chain needs while it is drawn.
pub(crate) struct Ctx<'a> {
    pub(crate) fits: &'a Fits,
    pub(crate) controls: &'a [Ctl],
    /// The control under the pointer: the knobs it turns light up.
    pub(crate) hot: Option<usize>,
    /// The control picking settings: what it can take is outlined, a click adds or removes it.
    pub(crate) pick: Option<usize>,
    /// Map mode: the surface element waiting for a setting (a click puts it there).
    pub(crate) map: Option<String>,
    /// Settings shown at a live value instead of their own: a control being tried.
    pub(crate) live: Vec<((String, String), f32)>,
    pub(crate) meters: Option<&'a mut Meters>,
    pub(crate) selected: &'a mut Option<String>,
    /// The selected layer: (rack, index).
    pub(crate) layer: &'a mut Option<(String, usize)>,
    pub(crate) out: &'a mut Out,
    /// Every slot id in the patch, for new unique ones.
    pub(crate) ids: Vec<String>,
    /// There is a library folder to save patch blocks to.
    pub(crate) library: bool,
}

impl Ctx<'_> {
    fn turns(&self, control: Option<usize>, dev: &str, param: &str) -> bool {
        control.and_then(|c| self.controls.get(c)).is_some_and(|c| c.params.iter().any(|(d, p)| d == dev && p == param))
    }

    /// The surface element of the control that turns this knob.
    fn chip(&self, dev: &str, param: &str) -> Option<&str> {
        self.controls
            .iter()
            .filter(|c| c.params.iter().any(|(d, p)| d == dev && p == param))
            .find_map(|c| c.element.as_deref())
    }

    fn featured(&self, dev: &str) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for (d, p) in self.controls.iter().flat_map(|c| c.params.iter()) {
            if d == dev && !out.contains(p) {
                out.push(p.clone());
            }
        }
        out
    }

    fn select(&mut self, id: &str) {
        *self.selected = Some(id.to_string());
        *self.layer = None;
    }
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
        SlotKind::Chain { name, chain } => (name.clone(), look_of(flow_of(chain)).1),
    }
}

/// What a chain of devices takes and gives, from its devices' kinds.
fn flow_of(chain: &[Slot]) -> Flow {
    let mut kinds = Vec::new();
    walk(chain, &mut |s| kinds.extend(s.plugin().and_then(backline_devices::kind)));
    if kinds.contains(&Kind::Instrument) {
        Some((true, false))
    } else {
        kinds.first().map(|k| if *k == Kind::MidiEffect { (true, true) } else { (false, false) })
    }
}

/// The icon and colors of what takes and gives `flow`: an instrument (MIDI to audio), MIDI
/// effects (MIDI to MIDI) or audio effects (audio to audio).
fn look_of(flow: Flow) -> (Icon, Signal) {
    match flow {
        Some((true, true)) => (Icon::Midi, theme::MIDI),
        Some((false, false)) => (Icon::Audio, theme::AUDIO),
        _ => (Icon::Keyboard, INSTRUMENT),
    }
}

/// A patch's icon and colors, by what it takes and gives.
pub(crate) fn patch_look(project: &Project, name: &str) -> (Icon, Signal) {
    look_of(backline_engine::preset_flow(project, name))
}

/// A patch file's icon and colors, by its devices.
pub(crate) fn preset_look(p: &Preset) -> (Icon, Signal) {
    look_of(flow_of(&p.chain))
}

fn icon(s: &Slot) -> Icon {
    match &s.kind {
        SlotKind::Device { plugin, .. } => match backline_devices::kind(plugin) {
            Some(Kind::AudioEffect) => Icon::Audio,
            Some(Kind::MidiEffect) => Icon::Midi,
            _ => Icon::Keyboard,
        },
        SlotKind::Chain { chain, .. } => look_of(flow_of(chain)).0,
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

fn new_id(base: &str, ids: &mut Vec<String>) -> String {
    let base: String = base.to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { '_' }).collect();
    let id = unique_name(&base, |n| ids.iter().any(|i| i == n));
    ids.push(id.clone());
    id
}

/// Gives every slot in `slots` an id not in `ids`.
fn adopt(mut slots: Vec<Slot>, ids: &mut Vec<String>) -> Vec<Slot> {
    walk_mut(&mut slots, &mut |s| s.id = new_id(&s.id, ids));
    slots
}

pub(crate) fn device_slot(plugin: &str) -> Slot {
    let base = backline_devices::info(plugin).map_or(plugin, |i| i.short_name);
    Slot {
        id: base.into(),
        bypass: false,
        kind: SlotKind::Device { plugin: plugin.into(), params: Default::default(), state: None },
    }
}

/// A patch file in a library folder.
pub(crate) fn read_patch(path: &str) -> Option<Preset> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

/// Something dragged onto a chain.
pub(crate) struct Dropped {
    pub(crate) name: String,
    /// The device, or the patch's chain.
    devices: Vec<Slot>,
    flow: Result<Flow, String>,
}

impl Dropped {
    fn of(project: &Project, owner: &str, drag: &Drag) -> Option<Self> {
        let (name, devices) = match drag {
            Drag::Device(id) => {
                (backline_devices::info(id).map_or_else(|| id.clone(), |i| i.name.to_string()), vec![device_slot(id)])
            }
            Drag::Preset(n) => (n.clone(), project.presets.get(n)?.chain.clone()),
            Drag::PatchFile(path) => {
                let stem = std::path::Path::new(path).file_stem()?.to_string_lossy().into_owned();
                (stem, read_patch(path)?.chain)
            }
            _ => return None,
        };
        if devices.is_empty() {
            return None;
        }
        // As a patch block, so a patch that holds the one being edited is caught.
        let block = Slot {
            id: String::new(),
            bypass: false,
            kind: SlotKind::Chain { name: name.clone(), chain: devices.clone() },
        };
        let flow = backline_engine::slot_flow(project, owner, &block);
        Some(Self { name, devices, flow })
    }

    /// What goes on a cable: the one device, or a patch block holding the patch's devices.
    fn block(&self, ids: &mut Vec<String>) -> Slot {
        match self.devices.as_slice() {
            [one] => adopt(vec![one.clone()], ids).remove(0),
            _ => Slot {
                id: new_id(&self.name, ids),
                bypass: false,
                kind: SlotKind::Chain { name: self.name.clone(), chain: adopt(self.devices.clone(), ids) },
            },
        }
    }

    /// What goes in a layer or an empty patch: the devices themselves.
    fn chain(&self, ids: &mut Vec<String>) -> Vec<Slot> {
        adopt(self.devices.clone(), ids)
    }

    fn flow(&self) -> Option<(bool, bool)> {
        self.flow.clone().ok().flatten()
    }
}

/// Where a dragged thing can land on a block.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Lands {
    /// An instrument on an instrument: replace it or layer with it.
    Instrument,
    /// An effect on the same kind of effect: replace it.
    Same,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Zone {
    Replace,
    Layer,
    ReplaceLayer(usize),
    AddLayer,
}

/// What each slot of a patch takes and gives, and what is being dragged. Worked out from the
/// project before the chain is borrowed for editing.
#[derive(Default)]
pub(crate) struct Fits {
    flows: HashMap<String, Flow>,
    pub(crate) drag: Option<Dropped>,
}

const INSTRUMENT_FLOW: Option<(bool, bool)> = Some((true, false));

fn signal(midi: bool) -> &'static str {
    if midi { "MIDI" } else { "audio" }
}

impl Fits {
    pub(crate) fn new(project: &Project, owner: &str, chain: &[Slot], drag: Option<&Drag>) -> Self {
        let mut flows = HashMap::new();
        walk(chain, &mut |s| {
            flows.insert(s.id.clone(), backline_engine::slot_flow(project, owner, s).ok().flatten());
        });
        Self { flows, drag: drag.and_then(|d| Dropped::of(project, owner, d)) }
    }

    fn flow(&self, id: &str) -> Flow {
        self.flows.get(id).copied().flatten()
    }

    fn flows(&self, chain: &[Slot]) -> Vec<Flow> {
        chain.iter().map(|s| self.flow(&s.id)).collect()
    }

    /// What a top-level chain takes and gives; MIDI to audio when it is empty.
    fn ends(&self, chain: &[Slot]) -> (bool, bool) {
        let flows = self.flows(chain);
        let first = flows.iter().find_map(|f| *f).is_none_or(|f| f.0);
        let last = flows.iter().rev().find_map(|f| *f).is_some_and(|f| f.1);
        (first, last)
    }

    /// The signal on the cable before slot `i` (`i` = len: after the last). `fixed`: what a
    /// nested chain must take and give.
    fn midi_at(&self, chain: &[Slot], i: usize, fixed: Option<(bool, bool)>) -> bool {
        let flows = self.flows(chain);
        let before = flows.get(..i).unwrap_or_default().iter().rev().find_map(|f| *f).map(|f| f.1);
        before.or(fixed.map(|f| f.0)).unwrap_or_else(|| self.ends(chain).0)
    }

    /// What the cable before slot `i` carries in and must carry on: `None` where the patch's
    /// own ends follow the chain.
    fn around(&self, chain: &[Slot], i: usize, fixed: Option<(bool, bool)>) -> (Option<bool>, Option<bool>) {
        let flows = self.flows(chain);
        let before = flows.get(..i).unwrap_or_default().iter().rev().find_map(|f| *f).map(|f| f.1);
        let after = flows.get(i..).unwrap_or_default().iter().find_map(|f| *f).map(|f| f.0);
        (before.or(fixed.map(|f| f.0)), after.or(fixed.map(|f| f.1)))
    }

    /// Whether the dragged thing can go on the cable before slot `i`: it takes what comes in
    /// and gives what comes next.
    fn edge(&self, chain: &[Slot], i: usize, fixed: Option<(bool, bool)>) -> bool {
        let Some(Dropped { flow: Ok(flow), .. }) = &self.drag else { return false };
        let Some((takes, gives)) = *flow else { return true };
        let (before, after) = self.around(chain, i, fixed);
        before.is_none_or(|b| b == takes) && after.is_none_or(|a| a == gives)
    }

    /// Why the dragged thing can't go on the cable before slot `i`.
    fn why(&self, chain: &[Slot], i: usize, fixed: Option<(bool, bool)>) -> String {
        let Some(d) = &self.drag else { return String::new() };
        let Ok(flow) = &d.flow else { return widgets::sentence(d.flow.as_ref().err().map_or("", |e| e.as_str())) };
        let Some((takes, gives)) = *flow else { return String::new() };
        let (before, after) = self.around(chain, i, fixed);
        match (before, after) {
            (Some(b), _) if b != takes => {
                format!("{} takes {}, this cable carries {}.", d.name, signal(takes), signal(b))
            }
            (_, Some(a)) => format!("{} gives {}, what comes next takes {}.", d.name, signal(gives), signal(a)),
            _ => String::new(),
        }
    }

    fn lands(&self, slot: &Slot) -> Option<Lands> {
        let dropped = self.drag.as_ref()?.flow()?;
        let flow = self.flow(&slot.id);
        if dropped == (true, false)
            && (flow == INSTRUMENT_FLOW || matches!(slot.kind, SlotKind::Layers { .. } if flow.is_none()))
        {
            Some(Lands::Instrument)
        } else if Some(dropped) == flow && matches!(slot.kind, SlotKind::Device { .. } | SlotKind::Chain { .. }) {
            Some(Lands::Same)
        } else {
            None
        }
    }
}

/// Moves or removes the slot `id`, wherever it is in the chain.
pub(crate) fn apply(chain: &mut Vec<Slot>, id: &str, op: Op) -> bool {
    let Some((c, i)) = parent_mut(chain, id) else { return false };
    match op {
        Op::Remove => _ = c.remove(i),
        Op::Left if i > 0 => c.swap(i - 1, i),
        Op::Right if i + 1 < c.len() => c.swap(i, i + 1),
        _ => return false,
    }
    true
}

/// Layers `new` (named `name`) with `slot`: a new layer of the rack, or `slot` and `new` become a
/// rack of two layers on all keys.
fn stack(slot: &mut Slot, name: &str, new: Vec<Slot>, ids: &mut Vec<String>) {
    if let SlotKind::Layers { layers } = &mut slot.kind {
        layers.push(Layer { name: name.into(), chain: new, ..Default::default() });
        return;
    }
    let id = new_id("layers", ids);
    let old_name = label(slot).0;
    let old = std::mem::replace(slot, Slot { id, bypass: false, kind: SlotKind::Layers { layers: Vec::new() } });
    if let SlotKind::Layers { layers } = &mut slot.kind {
        layers.push(Layer { name: old_name, chain: vec![old], ..Default::default() });
        layers.push(Layer { name: name.into(), chain: new, ..Default::default() });
    }
}

/// A cable `width` long through the middle of a `height` tall space.
fn cable(ui: &mut Ui, width: f32, height: f32, midi: bool) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let y = rect.center().y;
    widgets::cable(ui.painter(), pos2(rect.left(), y), pos2(rect.right(), y), midi);
}

/// A round end of a chain (where the signal comes in or goes out), its name below.
fn node(
    ui: &mut Ui,
    width: f32,
    height: f32,
    r: f32,
    (icon, sig): (Icon, Signal),
    text: &str,
    detail: &str,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    let p = ui.painter();
    let c = rect.center();
    p.circle_filled(c, r, if resp.hovered() { sig.edge } else { sig.tile });
    icons::paint(p, Rect::from_center_size(c, Vec2::splat(r * 0.9)), icon, sig.color);
    let at = pos2(c.x, c.y + r + 6.0);
    let t = theme::text_max(p, at, Align2::CENTER_TOP, text, 12.5, 400.0, theme::TEXT2, width + 40.0);
    if !detail.is_empty() {
        theme::text_max(
            p,
            pos2(c.x, t.bottom() + 1.0),
            Align2::CENTER_TOP,
            detail,
            12.0,
            400.0,
            theme::TEXT3,
            width + 40.0,
        );
    }
    resp
}

/// Where a chain starts and ends.
struct Ends {
    input: (&'static str, String),
    output: (&'static str, String),
    /// What a nested chain must take and give; `None`: the patch's own ends follow the chain.
    fixed: Option<(bool, bool)>,
    /// The meters on the first and last cable.
    taps: (String, String),
    /// The patch's own chain (the over light lives on its last meter).
    top: bool,
}

/// A patch's chain from its input to its output, then what is selected in it. `input` and
/// `output` say where it plays from and to.
pub(crate) fn patch(ui: &mut Ui, chain: &mut Vec<Slot>, cx: &mut Ctx, input: &str, output: &str) {
    let (midi_in, midi_out) = cx.fits.ends(chain);
    let ends = Ends {
        input: (if midi_in { "MIDI in" } else { "Audio in" }, if midi_in { input.into() } else { String::new() }),
        output: (if midi_out { "MIDI out" } else { "Audio out" }, output.into()),
        fixed: None,
        taps: (String::new(), chain.last().map(|s| s.id.clone()).unwrap_or_default()),
        top: true,
    };
    egui::ScrollArea::horizontal().id_salt("chain").show(ui, |ui| row(ui, chain, cx, &ends));
    let Some(sel) = cx.selected.clone() else { return };
    let Some(mut trail) = path_to(chain, &sel) else {
        *cx.selected = None;
        return;
    };
    trail.push(sel);
    let Some(head) = trail.first().cloned() else { return };
    let i = chain.iter().position(|s| s.id == head).unwrap_or(0);
    let near = neighbours(chain, i);
    let before = if i == 0 { String::new() } else { chain.get(i - 1).map(|s| s.id.clone()).unwrap_or_default() };
    let Some(slot) = chain.get_mut(i) else { return };
    let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(line, 0.0, theme::EDGE);
    ui.add_space(10.0);
    panel(ui, slot, trail.get(1..).unwrap_or_default(), cx, 0, near, &before, &[]);
}

/// The ids before and after slot `i`.
fn neighbours(chain: &[Slot], i: usize) -> (Option<String>, Option<String>) {
    let at = |k: usize| chain.get(k).map(|s| s.id.clone());
    (i.checked_sub(1).and_then(at), at(i + 1))
}

/// The size of a block in a chain.
fn block_size(s: &Slot, cx: &Ctx) -> Vec2 {
    match &s.kind {
        SlotKind::Layers { layers } => {
            let adding = cx.fits.lands(s) == Some(Lands::Instrument);
            vec2(240.0, 52.0 + 37.0 * (layers.len() + usize::from(adding)) as f32)
        }
        SlotKind::Device { plugin, .. } => {
            let knobs = shown(plugin, &cx.featured(&s.id)).len();
            vec2(if knobs <= 1 { 118.0 } else { 156.0 }, 122.0)
        }
        _ => vec2(156.0, 122.0),
    }
}

/// The knobs a device's block shows: the ones controls turn, else its first two.
fn shown(plugin: &str, featured: &[String]) -> Vec<&'static ParamInfo> {
    let Some(info) = backline_devices::info(plugin) else { return Vec::new() };
    let mut out: Vec<&ParamInfo> = featured.iter().filter_map(|p| info.param(p)).take(2).collect();
    for p in info.params.iter().filter(|p| !matches!(p.unit, Unit::Choice)) {
        if out.len() < 2 && !out.iter().any(|o| o.id == p.id) {
            out.push(p);
        }
    }
    out
}

const GAP_MIN: f32 = 36.0;

/// One chain, from its input to its output: blocks, and between them cables with meters where
/// dragged things drop.
fn row(ui: &mut Ui, chain: &mut Vec<Slot>, cx: &mut Ctx, ends: &Ends) {
    let fits = cx.fits;
    let dragging = fits.drag.is_some() && egui::DragAndDrop::has_any_payload(ui.ctx());
    let n = chain.len();
    let r = if ends.top { 22.0 } else { 18.0 };
    let node_w = 2.0 * r + 34.0;
    let sizes: Vec<Vec2> = chain.iter().map(|s| block_size(s, cx)).collect();
    let h = sizes.iter().map(|s| s.y).fold(if n == 0 { 76.0 } else { 0.0 }, f32::max);
    let fixed_w = 2.0 * node_w + sizes.iter().map(|s| s.x).sum::<f32>() + if n == 0 { 96.0 } else { 0.0 };
    let gaps = if n == 0 { 2.0 } else { (n + 1) as f32 };
    let gap_w = ((ui.available_width() - fixed_w) / gaps).max(GAP_MIN);
    let labels = if ends.top { 42.0 } else { 36.0 };
    let (rect, bg) = ui.allocate_exact_size(vec2(fixed_w + gap_w * gaps, h + labels), Sense::click());
    if bg.clicked() {
        *cx.selected = None;
        *cx.layer = None;
    }
    let mut row = ui.new_child(UiBuilder::new().max_rect(rect).layout(Layout::left_to_right(Align::Min)));
    let ui = &mut row;
    ui.spacing_mut().item_spacing.x = 0.0;
    let (midi_in, midi_out) = (fits.midi_at(chain, 0, ends.fixed), fits.midi_at(chain, n, ends.fixed));
    let (icon, sig) = if midi_in { (Icon::Midi, theme::MIDI) } else { (Icon::Audio, theme::AUDIO) };
    node(ui, node_w, h, r, (icon, sig), ends.input.0, &ends.input.1);
    let mut insert: Option<(usize, Vec<Slot>)> = None;
    let mut op = None;
    if n == 0 {
        cable(ui, gap_w, h, midi_in);
        let r = widgets::drop_zone(ui, vec2(96.0, h), "Drop a device");
        if fits.edge(chain, 0, ends.fixed)
            && let Some(d) = &fits.drag
            && r.dnd_release_payload::<Drag>().is_some()
        {
            insert = Some((0, d.chain(&mut cx.ids)));
        }
        cable(ui, gap_w, h, midi_in);
    } else {
        for i in 0..=n {
            let midi = fits.midi_at(chain, i, ends.fixed);
            let tap = match i {
                0 => ends.taps.0.clone(),
                _ if i == n => ends.taps.1.clone(),
                _ => chain.get(i - 1).map(|s| s.id.clone()).unwrap_or_default(),
            };
            let state = dragging.then(|| {
                let ok = fits.edge(chain, i, ends.fixed);
                (ok, if ok { String::new() } else { fits.why(chain, i, ends.fixed) })
            });
            if gap(ui, gap_w, h, midi, &tap, ends.top && i == n, cx, state)
                && let Some(d) = &fits.drag
            {
                insert = Some((i, vec![d.block(&mut cx.ids)]));
            }
            let Some(slot) = chain.get_mut(i) else { continue };
            let size = sizes.get(i).copied().unwrap_or(vec2(156.0, h));
            if let Some(o) = block(ui, slot, size, h, i, n, cx) {
                op = Some((slot.id.clone(), o));
            }
        }
    }
    let (icon, sig) = if midi_out { (Icon::Midi, theme::MIDI) } else { (Icon::Speaker, theme::AUDIO) };
    node(ui, node_w, h, r, (icon, sig), ends.output.0, &ends.output.1);
    if let Some((i, slots)) = insert {
        if let Some(first) = slots.first() {
            cx.select(&first.id);
        }
        let at = i.min(chain.len());
        chain.splice(at..at, slots);
        cx.out.changed = true;
    }
    if let Some((id, o)) = op {
        cx.out.changed |= apply(chain, &id, o);
    }
}

/// The space between two blocks: a cable with a meter on it. While something is dragged, a
/// plus where it fits (true when dropped there), the cable dimmed where it doesn't, saying why.
#[allow(clippy::too_many_arguments)]
fn gap(
    ui: &mut Ui,
    w: f32,
    h: f32,
    midi: bool,
    tap: &str,
    out: bool,
    cx: &mut Ctx,
    drag: Option<(bool, String)>,
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    let c = rect.center();
    let p = ui.painter().clone();
    let color = if midi { theme::MIDI.color } else { theme::AUDIO.color };
    let line = |p: &egui::Painter, a: f32, b: f32, color: Color32| {
        p.line_segment([pos2(a, c.y), pos2(b, c.y)], Stroke::new(2.0, color))
    };
    match drag {
        Some((true, _)) => {
            line(&p, rect.left(), rect.right(), color);
            let over = resp.dnd_hover_payload::<Drag>().is_some();
            if over {
                p.circle_filled(c, 12.0, theme::ACCENT);
            } else {
                p.circle_filled(c, 12.0, theme::FIELD);
                p.circle_stroke(c, 11.0, Stroke::new(1.5, theme::ACCENT));
            }
            icons::paint(
                &p,
                Rect::from_center_size(c, Vec2::splat(14.0)),
                Icon::Plus,
                if over { theme::ON_ACCENT } else { theme::ACCENT },
            );
            resp.dnd_release_payload::<Drag>().is_some()
        }
        Some((false, why)) => {
            line(&p, rect.left(), rect.right(), color.gamma_multiply(0.3));
            if resp.contains_pointer() && !why.is_empty() {
                p.circle(c, 11.0, theme::PROBLEM_FILL, Stroke::new(1.5, theme::PROBLEM));
                p.rect_filled(Rect::from_center_size(c, vec2(12.0, 3.0)), 1.0, theme::PROBLEM);
                egui::Tooltip::always_open(ui.ctx().clone(), ui.layer_id(), resp.id, egui::PopupAnchor::Pointer)
                    .show(|ui| ui.label(format!("{why} Nothing changes if you let go here.")));
            }
            false
        }
        None => {
            let m = Rect::from_center_size(c, vec2(meters::WIDTH, meters::HEIGHT));
            line(&p, rect.left(), m.left(), color);
            line(&p, m.right(), rect.right(), color);
            if let Some(levels) = cx.meters.as_deref_mut() {
                widgets::region(ui, m, |ui| meters::meter(ui, levels, tap, midi, out));
            }
            false
        }
    }
}

/// A rack's layer on its block. `new`: where a dropped instrument would go.
struct Row {
    name: String,
    plays: String,
    keys: String,
}

impl Row {
    fn of(l: &Layer) -> Self {
        let keys = format!("{} to {}", widgets::note_name(l.keys[0]), widgets::note_name(l.keys[1]));
        let plays = match l.chain.as_slice() {
            [] => "Empty".into(),
            [one] => label(one).0,
            many => format!("{} devices", many.len()),
        };
        Row { name: l.name.clone(), plays, keys }
    }
}

fn layer_rows(p: &egui::Painter, body: Rect, rows: &[Row], hovered: Option<usize>, open: Option<usize>) {
    for (k, row) in rows.iter().enumerate() {
        let r = Rect::from_min_size(pos2(body.left(), body.top() + 37.0 * k as f32), vec2(body.width(), 30.0));
        let fill = if hovered == Some(k) { theme::RAISED_HOVER } else { theme::HOVER };
        let stroke = if open == Some(k) { Stroke::new(1.5, theme::ACCENT) } else { Stroke::NONE };
        p.rect(r, 8.0, fill, stroke, StrokeKind::Inside);
        p.rect_filled(
            Rect::from_center_size(pos2(r.left() + 15.0, r.center().y), Vec2::splat(10.0)),
            3.0,
            layer_color(k),
        );
        let at = pos2(r.left() + 28.0, r.center().y);
        let name = theme::text_max(p, at, Align2::LEFT_CENTER, &row.name, 13.5, 600.0, theme::TEXT, 80.0);
        let at = pos2(r.right() - 10.0, r.center().y);
        let end = theme::text(p, at, Align2::RIGHT_CENTER, &row.keys, 12.0, 400.0, theme::TEXT2).left();
        let max = end - name.right() - 16.0;
        theme::text_max(
            p,
            pos2(name.right() + 8.0, r.center().y),
            Align2::LEFT_CENTER,
            &row.plays,
            12.0,
            400.0,
            theme::TEXT3,
            max,
        );
    }
}

/// A block in a chain; returns a move or remove asked for from its menu.
fn block(ui: &mut Ui, slot: &mut Slot, size: Vec2, h: f32, i: usize, n: usize, cx: &mut Ctx) -> Option<Op> {
    let (cell, _) = ui.allocate_exact_size(vec2(size.x, h), Sense::hover());
    let rect = Rect::from_center_size(cell.center(), size);
    let resp = ui.interact(rect, ui.scope_id().with(("block", &slot.id)), Sense::click());
    let is_sel = cx.selected.as_deref() == Some(slot.id.as_str()) && cx.layer.is_none();
    let p = ui.painter().clone();
    let stroke = if is_sel { Stroke::new(2.0, theme::ACCENT) } else { Stroke::new(1.0, theme::CARD) };
    p.rect(rect, 12.0, theme::CARD, stroke, StrokeKind::Inside);
    let (name, sig) = label(slot);
    let fade = if slot.bypass { 0.45 } else { 1.0 };
    let head = Rect::from_min_size(rect.min + vec2(12.0, 11.0), vec2(size.x - 22.0, 22.0));
    widgets::paint_tile(
        &p,
        Rect::from_min_size(head.min, Vec2::splat(22.0)),
        icon(slot),
        sig.tile,
        sig.color.gamma_multiply(fade),
    );
    let switch_w = if matches!(slot.kind, SlotKind::Device { .. }) { 34.0 } else { 0.0 };
    let at = pos2(head.left() + 30.0, head.center().y);
    theme::text_max(
        &p,
        at,
        Align2::LEFT_CENTER,
        &name,
        13.5,
        600.0,
        theme::TEXT.gamma_multiply(fade),
        head.width() - 30.0 - switch_w,
    );
    let body = Rect::from_min_max(
        pos2(rect.left() + 10.0, head.bottom() + 8.0),
        pos2(rect.right() - 10.0, rect.bottom() - 10.0),
    );
    let id = slot.id.clone();
    let mut open_layer = None;
    match &mut slot.kind {
        SlotKind::Device { plugin, params, .. } => {
            let mut on = !slot.bypass;
            widgets::region(ui, head, |ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let tip = if on { "On: click to bypass" } else { "Bypassed: click to turn on" };
                    if widgets::switch_small(ui, &mut on, tip).changed() {
                        slot.bypass = !on;
                        cx.out.changed = true;
                    }
                });
            });
            let knobs = shown(plugin, &cx.featured(&id));
            if knobs.is_empty() && backline_devices::info(plugin).is_none() {
                theme::text_max(
                    &p,
                    body.left_top(),
                    Align2::LEFT_TOP,
                    "Not installed here",
                    12.5,
                    400.0,
                    theme::PROBLEM,
                    body.width(),
                );
            }
            let color = sig.color.gamma_multiply(fade);
            widgets::region(ui, body, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let pad = (body.width() - knobs.len() as f32 * 64.0 - 4.0).max(0.0) / 2.0;
                    ui.add_space(pad);
                    for info in knobs {
                        knob_cell(ui, params, info, color, true, &id, &name, cx);
                    }
                });
            });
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
                    open_layer = Some(k);
                }
            }
            let open = cx.layer.as_ref().filter(|(r, _)| *r == id).map(|(_, k)| *k);
            let rows: Vec<Row> = layers.iter().map(Row::of).collect();
            layer_rows(&p, body, &rows, hovered, open);
        }
        SlotKind::Chain { chain, .. } => {
            let count = match chain.len() {
                1 => "1 device".to_string(),
                k => format!("{k} devices"),
            };
            theme::text(&p, body.left_top(), Align2::LEFT_TOP, &count, 12.5, 400.0, theme::TEXT3);
            let mut x = body.left();
            for s in chain.iter().take(6) {
                let (_, sig) = label(s);
                let t = Rect::from_min_size(pos2(x, body.bottom() - 22.0), Vec2::splat(22.0));
                widgets::paint_tile(&p, t, icon(s), sig.tile, sig.color);
                x += 26.0;
            }
        }
        SlotKind::Preset { preset } => {
            theme::text(&p, body.left_top(), Align2::LEFT_TOP, "Patch inside this one", 12.5, 400.0, theme::TEXT3);
            let at =
                Rect::from_min_size(pos2(body.left() - 8.0, body.bottom() - 30.0), vec2(body.width() + 16.0, 30.0));
            let preset = preset.clone();
            widgets::region(ui, at, |ui| {
                if widgets::ghost(ui, Some(Icon::Right), "Open it").clicked() {
                    cx.out.open_preset = Some(preset);
                }
            });
        }
    }
    if let Some(k) = open_layer {
        let again = *cx.layer == Some((id.clone(), k));
        *cx.selected = Some(id.clone());
        *cx.layer = (!again).then(|| (id.clone(), k));
    }
    drops(ui, slot, rect, cx);
    let mut op = None;
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, is_sel, &name));
    if resp.clicked() {
        cx.select(&id);
    }
    resp.context_menu(|ui| op = menu(ui, slot, i, n, cx.out));
    op
}

/// Drop zones over a block while something that lands on it is dragged: replace it, layer with
/// it; on a rack, replace it all, replace one layer or add one.
fn drops(ui: &mut Ui, slot: &mut Slot, rect: Rect, cx: &mut Ctx) {
    let fits = cx.fits;
    let Some(lands) = fits.lands(slot) else { return };
    let Some(d) = &fits.drag else { return };
    if !egui::DragAndDrop::has_any_payload(ui.ctx()) || !ui.rect_contains_pointer(rect) {
        return;
    }
    let name = label(slot).0;
    let inner = rect.shrink(6.0);
    let mut zones: Vec<(Rect, Zone, String)> = Vec::new();
    match (&slot.kind, lands) {
        (SlotKind::Layers { layers }, Lands::Instrument) => {
            let top = Rect::from_min_max(inner.min, pos2(inner.right(), rect.top() + 38.0));
            zones.push((top, Zone::Replace, "Replace all layers".into()));
            for (k, l) in layers.iter().enumerate() {
                let y = rect.top() + 41.0 + 37.0 * k as f32;
                let r = Rect::from_min_max(pos2(inner.left(), y), pos2(inner.right(), y + 34.0));
                zones.push((r, Zone::ReplaceLayer(k), format!("Replace {}", l.name)));
            }
            let y = rect.top() + 41.0 + 37.0 * layers.len() as f32;
            zones.push((Rect::from_min_max(pos2(inner.left(), y), inner.max), Zone::AddLayer, "Add a layer".into()));
        }
        (_, Lands::Instrument) => {
            let split = inner.top() + inner.height() * 0.4;
            zones.push((
                Rect::from_min_max(inner.min, pos2(inner.right(), split - 2.0)),
                Zone::Replace,
                format!("Replace {name}"),
            ));
            zones.push((
                Rect::from_min_max(pos2(inner.left(), split + 2.0), inner.max),
                Zone::Layer,
                "Layer with it".into(),
            ));
        }
        (_, Lands::Same) => zones.push((inner, Zone::Replace, format!("Replace {name}"))),
    }
    let p = ui.painter().clone();
    p.rect_filled(rect, 12.0, theme::CARD.gamma_multiply(0.75));
    let mut dropped = None;
    for (j, (r, zone, text)) in zones.iter().enumerate() {
        let z = ui.interact(*r, ui.scope_id().with(("zone", &slot.id, j)), Sense::hover());
        let over = z.dnd_hover_payload::<Drag>().is_some();
        if over {
            p.rect(*r, 9.0, theme::ACCENT_FILL, Stroke::new(1.5, theme::ACCENT), StrokeKind::Inside);
        } else {
            widgets::dashed(&p, r.shrink(0.75), 9.0, theme::DASH);
        }
        let color = if over { theme::ACCENT_TEXT } else { theme::TEXT2 };
        theme::text_max(&p, r.center(), Align2::CENTER_CENTER, text, 12.5, 600.0, color, r.width() - 12.0);
        if z.dnd_release_payload::<Drag>().is_some() {
            dropped = Some(*zone);
        }
    }
    let Some(zone) = dropped else { return };
    match zone {
        Zone::Replace => {
            let new = d.block(&mut cx.ids);
            cx.select(&new.id);
            *slot = new;
        }
        Zone::Layer => {
            let chain = d.chain(&mut cx.ids);
            stack(slot, &d.name, chain, &mut cx.ids);
            cx.select(&slot.id);
        }
        Zone::ReplaceLayer(k) => {
            let chain = d.chain(&mut cx.ids);
            if let SlotKind::Layers { layers } = &mut slot.kind
                && let Some(l) = layers.get_mut(k)
            {
                l.chain = chain;
                *cx.layer = Some((slot.id.clone(), k));
                *cx.selected = Some(slot.id.clone());
            }
        }
        Zone::AddLayer => {
            let chain = d.chain(&mut cx.ids);
            stack(slot, &d.name, chain, &mut cx.ids);
            if let SlotKind::Layers { layers } = &slot.kind {
                *cx.layer = Some((slot.id.clone(), layers.len().saturating_sub(1)));
                *cx.selected = Some(slot.id.clone());
            }
        }
    }
    cx.out.changed = true;
}

/// Move, remove, open: what a block's menu offers.
fn menu(ui: &mut Ui, slot: &mut Slot, i: usize, n: usize, out: &mut Out) -> Option<Op> {
    ui.set_width(220.0);
    let mut op = None;
    if let SlotKind::Device { plugin, .. } = &slot.kind
        && backline_devices::is_external(plugin)
        && widgets::action(ui, Icon::Surface, "Open the plug-in's window").clicked()
    {
        out.open_editor = Some(slot.id.clone());
    }
    let text = if slot.bypass { "Turn on" } else { "Turn off" };
    if widgets::action(ui, Icon::Speaker, text).clicked() {
        slot.bypass = !slot.bypass;
        out.changed = true;
    }
    if i > 0 && widgets::action(ui, Icon::Left, "Move left").clicked() {
        op = Some(Op::Left);
    }
    if i + 1 < n && widgets::action(ui, Icon::Right, "Move right").clicked() {
        op = Some(Op::Right);
    }
    if widgets::action_key(ui, Icon::Trash, "Remove", "Del", true).clicked() {
        op = Some(Op::Remove);
    }
    op
}

/// One knob of a device: lit when the hovered control turns it, outlined in pick mode, the
/// hardware chip of its control below it (`small`: on a block, without the chip). Right-click
/// puts it on a control.
#[allow(clippy::too_many_arguments)]
fn knob_cell(
    ui: &mut Ui,
    params: &mut std::collections::BTreeMap<String, f32>,
    info: &ParamInfo,
    color: Color32,
    small: bool,
    dev: &str,
    dev_name: &str,
    cx: &mut Ctx,
) {
    let bg = ui.painter().add(Shape::Noop);
    let lit = cx.turns(cx.hot, dev, info.id);
    let on_element = cx.map.as_deref().is_some_and(|el| {
        cx.controls
            .iter()
            .any(|c| c.element.as_deref() == Some(el) && c.params.iter().any(|(d, p)| d == dev && p == info.id))
    });
    let picked = cx.turns(cx.pick, dev, info.id) || on_element;
    let chip = if small { None } else { cx.chip(dev, info.id).map(String::from) };
    let name_color = if lit { theme::ACCENT_TEXT } else { theme::TEXT3 };
    let size = match (matches!(info.unit, Unit::Choice) && !info.choices.is_empty(), small) {
        (true, _) => vec2(124.0, 88.0),
        (false, true) => vec2(60.0, 76.0),
        (false, false) => vec2(72.0, 88.0),
    } + vec2(
        0.0,
        if chip.is_some() {
            28.0
        } else if small {
            0.0
        } else {
            4.0
        },
    );
    // Allocated at its size, so a row of knobs wraps.
    let cell = ui.allocate_ui_with_layout(size, Layout::top_down(Align::Min), |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let live = cx.live.iter().find(|((d, p), _)| d == dev && p == info.id).map(|(_, x)| *x);
        let mut v = live.or_else(|| params.get(info.id).copied()).unwrap_or(info.default);
        let r = widgets::knob_named(ui, &mut v, info, color, small, name_color);
        if r.changed() && cx.pick.is_none() && cx.map.is_none() {
            if (v - info.default).abs() < f32::EPSILON {
                params.remove(info.id);
            } else {
                params.insert(info.id.to_string(), v);
            }
            cx.out.changed = true;
        }
        if let Some(chip) = &chip {
            ui.horizontal(|ui| {
                let g = theme::galley(ui.painter(), chip, 11.0, 650.0, 80.0);
                ui.add_space(((ui.available_width().min(r.rect.width()) - g.size().x - 12.0) / 2.0).max(0.0));
                widgets::chip(ui, chip, theme::ACCENT_FILL, theme::ACCENT_TEXT);
            });
            ui.add_space(6.0);
        } else if !small {
            ui.add_space(4.0);
        }
        r
    });
    let (r, cell) = (cell.inner, cell.response.rect.expand(2.0));
    let p = ui.painter();
    if cx.pick.is_some() || cx.map.is_some() {
        if picked {
            p.set(bg, Shape::rect_filled(cell, 10.0, theme::ACCENT_FILL));
            p.rect_stroke(cell, 10.0, Stroke::new(1.5, theme::ACCENT_EDGE), StrokeKind::Inside);
        } else {
            widgets::dashed(p, cell.shrink(0.75), 10.0, theme::DASH_STRONG);
        }
        if r.hovered() {
            p.rect_stroke(cell, 10.0, Stroke::new(1.5, theme::ACCENT), StrokeKind::Inside);
        }
        let control = cx.pick.and_then(|c| cx.controls.get(c)).map(|c| c.name.clone()).unwrap_or_default();
        let tip = match (&cx.map, picked) {
            (Some(el), _) => format!("Put {} on {el}", info.name),
            (None, true) => format!("Take {} out of {control}", info.name),
            (None, false) => format!("Add {} to {control}", info.name),
        };
        let r = r.on_hover_text(tip);
        if r.clicked() {
            cx.out.picked = Some((dev.to_string(), info.id.to_string()));
        }
        return;
    }
    if lit {
        p.set(bg, Shape::rect_filled(cell, 10.0, theme::ACCENT_FILL));
        p.rect_stroke(cell, 10.0, Stroke::new(1.5, theme::ACCENT_EDGE), StrokeKind::Inside);
    }
    r.context_menu(|ui| knob_menu(ui, params, info, dev, dev_name, cx));
}

/// A knob's menu: put it on a control, start a control with it, reset it.
fn knob_menu(
    ui: &mut Ui,
    params: &mut std::collections::BTreeMap<String, f32>,
    info: &ParamInfo,
    dev: &str,
    dev_name: &str,
    cx: &mut Ctx,
) {
    ui.set_width(240.0);
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.add_space(10.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.label(theme::t(info.name, 13.5, 650.0));
            widgets::label(ui, dev_name);
        });
    });
    ui.add_space(4.0);
    let target =
        Target { device: dev.into(), param: info.id.into(), min: info.min, max: info.max, curve: Curve::Linear };
    for (k, c) in cx.controls.iter().enumerate() {
        if c.params.iter().any(|(d, p)| d == dev && p == info.id) {
            continue;
        }
        let r = widgets::action(ui, Icon::Plus, &format!("Add to {}", c.name));
        if let Some(el) = &c.element {
            let g = theme::galley(ui.painter(), el, 11.0, 650.0, 80.0);
            let chip = Rect::from_min_size(
                pos2(r.rect.right() - 10.0 - g.size().x - 12.0, r.rect.center().y - 9.0),
                vec2(g.size().x + 12.0, 18.0),
            );
            ui.painter().rect_filled(chip, 6.0, theme::ACCENT_FILL);
            ui.painter().galley(chip.center() - g.size() / 2.0, g, theme::ACCENT_TEXT);
        }
        if r.clicked() {
            cx.out.to_control = Some((Some(k), target.clone(), info.name.into()));
        }
    }
    if widgets::action(ui, Icon::Plus, "New control with it").clicked() {
        cx.out.to_control = Some((None, target, info.name.into()));
    }
    if widgets::action(ui, Icon::Refresh, &format!("Reset to {}", info.format(info.default))).clicked() {
        params.remove(info.id);
        cx.out.changed = true;
    }
}

/// An inset for a nested chain; wells alternate ground and panel as they nest.
fn well<R>(ui: &mut Ui, depth: usize, add: impl FnOnce(&mut Ui) -> R) -> R {
    let fill = if depth % 2 == 1 { theme::GROUND } else { theme::PANEL };
    Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0, theme::EDGE))
        .corner_radius(12)
        .inner_margin(Margin { left: 14, right: 14, top: 12, bottom: 12 })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// "Remove" with its key, as a ghost button.
fn remove_button(ui: &mut Ui) -> Response {
    let g = theme::galley(ui.painter(), "Remove", 13.5, 600.0, 200.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(g.size().x + 76.0, 30.0), Sense::click());
    let p = ui.painter();
    let hot = resp.hovered();
    if hot {
        p.rect_filled(rect, 8.0, theme::GHOST_HOVER);
    }
    let fg = if hot { theme::TEXT } else { theme::TEXT2 };
    icons::paint(
        p,
        Rect::from_min_size(pos2(rect.left() + 10.0, rect.center().y - 8.0), Vec2::splat(16.0)),
        Icon::Trash,
        fg,
    );
    p.galley(pos2(rect.left() + 33.0, rect.center().y - g.size().y / 2.0), g, fg);
    widgets::kbd(p, pos2(rect.right() - 8.0, rect.center().y), Align2::RIGHT_CENTER, "Del");
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Remove"));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// What is selected in a chain, below it: a device's knobs, a rack's layers, a patch block's
/// chain. `rest`: the way down to the selection inside `slot`. `near`: the slots beside it;
/// `before`: the meter on the cable into it.
#[allow(clippy::too_many_arguments)]
fn panel(
    ui: &mut Ui,
    slot: &mut Slot,
    rest: &[String],
    cx: &mut Ctx,
    depth: usize,
    near: (Option<String>, Option<String>),
    before: &str,
    crumbs: &[(String, String)],
) {
    let (name, sig) = label(slot);
    let id = slot.id.clone();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        widgets::tile(ui, icon(slot), sig.tile, sig.color, 32.0);
        ui.label(theme::t(&name, 16.0, 650.0));
        let detail = match &slot.kind {
            SlotKind::Device { plugin, .. } => backline_devices::entry_of(plugin)
                .map_or("Built in".to_string(), |e| format!("{} {}", e.vendor, e.format)),
            SlotKind::Chain { chain, .. } => format!("Patch block, {} devices", chain.len()),
            _ => String::new(),
        };
        widgets::label(ui, &detail);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if remove_button(ui).clicked() {
                cx.out.op = Some((id.clone(), Op::Remove));
            }
            ui.add_enabled_ui(near.1.is_some(), |ui| {
                if widgets::icon_button_sized(ui, Icon::Right, "Next device", 32.0, theme::TEXT2).clicked()
                    && let Some(n) = &near.1
                {
                    cx.select(n);
                }
            });
            ui.add_enabled_ui(near.0.is_some(), |ui| {
                if widgets::icon_button_sized(ui, Icon::Left, "Previous device", 32.0, theme::TEXT2).clicked()
                    && let Some(n) = &near.0
                {
                    cx.select(n);
                }
            });
            if let SlotKind::Device { plugin, .. } = &slot.kind
                && backline_devices::is_external(plugin)
                && widgets::secondary(ui, None, "Open its window").clicked()
            {
                cx.out.open_editor = Some(id.clone());
            }
        });
    });
    ui.add_space(8.0);
    let mut crumbs = crumbs.to_vec();
    crumbs.push((id.clone(), name.clone()));
    match &mut slot.kind {
        SlotKind::Device { plugin, params, .. } => {
            let Some(info) = backline_devices::info(plugin) else {
                ui.label(
                    theme::t(format!("{plugin} isn't installed on this computer."), 14.0, 400.0).color(theme::PROBLEM),
                );
                return;
            };
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
                for p in info.params.iter().take(256) {
                    knob_cell(ui, params, p, sig.color, false, &id, &name, cx);
                }
            });
            ui.add_space(4.0);
        }
        SlotKind::Layers { layers } => {
            let fixed = cx.fits.flow(&id);
            let open =
                rest.first().and_then(|next| layers.iter().position(|l| l.chain.iter().any(|s| contains(s, next))));
            let open = cx.layer.as_ref().filter(|(r, _)| *r == id).map(|(_, k)| *k).or(open);
            let mut remove = None;
            let chosen = cx.layer.as_ref().filter(|(r, _)| *r == id).map(|(_, k)| *k);
            for (k, l) in layers.iter_mut().enumerate() {
                match layer_row(ui, l, k, open == Some(k), chosen == Some(k), cx.out) {
                    Some(true) => {
                        let again = *cx.layer == Some((id.clone(), k));
                        *cx.selected = Some(id.clone());
                        *cx.layer = (!again).then(|| (id.clone(), k));
                    }
                    Some(false) => remove = Some(k),
                    None => {}
                }
                if open == Some(k) {
                    let keys = format!("{} to {}", widgets::note_name(l.keys[0]), widgets::note_name(l.keys[1]));
                    let ends = Ends {
                        input: ("Layer in", keys),
                        output: ("Layer out", format!("to {name}")),
                        fixed,
                        taps: (before.to_string(), format!("{id}/{k}")),
                        top: false,
                    };
                    let mut crumbs = crumbs.clone();
                    crumbs.push((id.clone(), l.name.clone()));
                    well(ui, depth + 1, |ui| nested(ui, &mut l.chain, rest, cx, depth + 1, &ends, &crumbs));
                }
                ui.add_space(4.0);
            }
            if let Some(k) = remove {
                layers.remove(k);
                *cx.layer = None;
                cx.out.changed = true;
            }
            if widgets::ghost(ui, Some(Icon::Plus), "Add a layer").clicked() {
                layers.push(Layer { name: format!("Layer {}", layers.len() + 1), ..Default::default() });
                cx.out.changed = true;
            }
        }
        SlotKind::Chain { name: from, chain } => {
            let ends = Ends {
                input: ("In", String::new()),
                output: ("Out", String::new()),
                fixed: cx.fits.flow(&id),
                taps: (before.to_string(), id.clone()),
                top: false,
            };
            let from = from.clone();
            well(ui, depth + 1, |ui| {
                ui.horizontal(|ui| {
                    widgets::label(ui, &format!("A copy of {from}. Changes stay here."));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_enabled_ui(cx.library, |ui| {
                            if widgets::button(ui, widgets::Look::Secondary, Some(Icon::Star), "Save to library", 30.0)
                                .clicked()
                            {
                                cx.out.save = Some((from.clone(), chain.clone()));
                            }
                        });
                    });
                });
                ui.add_space(6.0);
                nested(ui, chain, rest, cx, depth + 1, &ends, &crumbs);
            });
        }
        SlotKind::Preset { preset } => {
            widgets::hint(ui, &format!("This plays the patch {preset}. Change its sound there."));
            if widgets::secondary(ui, Some(Icon::Right), &format!("Open {preset}")).clicked() {
                cx.out.open_preset = Some(preset.clone());
            }
        }
    }
}

fn contains(s: &Slot, id: &str) -> bool {
    let mut found = false;
    walk(std::slice::from_ref(s), &mut |x| found |= x.id == id);
    found
}

/// A chain inside a well: where it is (deeper levels), its blocks, then what is selected in it.
fn nested(
    ui: &mut Ui,
    chain: &mut Vec<Slot>,
    rest: &[String],
    cx: &mut Ctx,
    depth: usize,
    ends: &Ends,
    crumbs: &[(String, String)],
) {
    if depth >= 2 {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for (k, (id, name)) in crumbs.iter().enumerate() {
                if k > 0 {
                    widgets::label(ui, "›");
                }
                let r = ui.add(egui::Label::new(theme::t(name, 12.5, 500.0).color(theme::TEXT2)).sense(Sense::click()));
                if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    cx.select(id);
                }
            }
        });
    }
    egui::ScrollArea::horizontal().id_salt(("nested", &ends.taps.1)).show(ui, |ui| row(ui, chain, cx, ends));
    let Some(next) = rest.first() else { return };
    let Some(i) = chain.iter().position(|s| contains(s, next)) else { return };
    let near = neighbours(chain, i);
    let before = if i == 0 { ends.taps.0.clone() } else { chain.get(i - 1).map(|s| s.id.clone()).unwrap_or_default() };
    if let Some(slot) = chain.get_mut(i) {
        let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
        ui.painter().rect_filled(line, 0.0, theme::EDGE);
        ui.add_space(10.0);
        let rest = if slot.id == *next { rest.get(1..).unwrap_or_default() } else { rest };
        panel(ui, slot, rest, cx, depth, near, &before, crumbs);
    }
}

/// A rack's layer: its name, key range and level. `open`: its chain shows below; `selected`:
/// Del removes it. `Some(true)`: clicked, `Some(false)`: remove it.
fn layer_row(ui: &mut Ui, l: &mut Layer, k: usize, open: bool, selected: bool, out: &mut Out) -> Option<bool> {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::click());
    let p = ui.painter();
    let fill = if resp.hovered() { theme::RAISED_HOVER } else { theme::CARD };
    let stroke = if selected {
        Stroke::new(2.0, theme::ACCENT)
    } else if open {
        Stroke::new(1.0, theme::FIELD_HOVER)
    } else {
        Stroke::NONE
    };
    p.rect(rect, 10.0, fill, stroke, StrokeKind::Inside);
    let mut act = resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked().then_some(true);
    let mut child = ui.new_child(
        UiBuilder::new().max_rect(rect.shrink2(vec2(12.0, 6.0))).layout(Layout::left_to_right(Align::Center)),
    );
    let ui = &mut child;
    ui.spacing_mut().item_spacing.x = 10.0;
    let (r, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
    icons::paint(ui.painter(), r, if open { Icon::Down } else { Icon::Right }, theme::TEXT3);
    let (r, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
    ui.painter().rect_filled(r, 3.0, layer_color(k));
    out.changed |= widgets::inline_field(ui, &mut l.name, 140.0).changed();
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
    let db = if l.volume_db < -0.5 { format!("−{:.0} dB", -l.volume_db) } else { format!("{:.0} dB", l.volume_db) };
    ui.label(theme::t(db, 12.5, 400.0).color(theme::TEXT3));
    let (icon, tip) = if l.mute { (Icon::Mute, "Muted: click to hear it") } else { (Icon::Speaker, "Mute this layer") };
    let color = if l.mute { theme::PROBLEM } else { theme::TEXT3 };
    if widgets::icon_button_sized(ui, icon, tip, 28.0, color).clicked() {
        l.mute = !l.mute;
        out.changed = true;
    }
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        if widgets::icon_button(ui, Icon::Close, "Remove this layer").clicked() {
            act = Some(false);
        }
    });
    act
}

/// Small cards for a chain (players), then a drop zone. Clicking a card selects it.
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
                if midi { kind == Some(Kind::MidiEffect) } else { kind == Some(Kind::AudioEffect) }
            }
            _ => false,
        };
        if let (true, Drag::Device(plugin)) = (fits, &*d) {
            let slot = adopt(vec![device_slot(plugin)], ids).remove(0);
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
        SlotKind::Chain { chain, .. } => format!("{} devices", chain.len()),
    }
}

/// Puts `target` on control `to` (`None`: a new control named `name`).
pub(crate) fn add_target(controls: &mut Vec<Control>, to: Option<usize>, target: Target, name: &str) {
    match to.and_then(|c| controls.get_mut(c)) {
        Some(c) => c.targets.push(target),
        None => controls.push(Control { name: name.into(), element: None, targets: vec![target] }),
    }
}

/// Adds the setting to control `c`, or takes it out when it is there.
pub(crate) fn toggle_target(chain: &mut [Slot], controls: &mut [Control], c: usize, dev: &str, param: &str) {
    let Some(control) = controls.get_mut(c) else { return };
    if let Some(i) = control.targets.iter().position(|t| t.device == dev && t.param == param) {
        control.targets.remove(i);
        return;
    }
    let plugin = find_mut(chain, dev).and_then(|s| s.plugin().map(String::from)).unwrap_or_default();
    if let Some(p) = backline_devices::info(&plugin).and_then(|i| i.param(param)) {
        control.targets.push(Target {
            device: dev.into(),
            param: param.into(),
            min: p.min,
            max: p.max,
            curve: Curve::Linear,
        });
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
    let resp = node(ui, 64.0, 76.0, 19.0, (icon, sig), text, "")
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

    fn project() -> Project {
        let mut project = Project::new("/tmp".into());
        project.presets.insert("Me".into(), Preset::default());
        let fx = Preset {
            chain: vec![Slot::device("chorus", "chorus"), Slot::device("verb", "plate_reverb")],
            ..Default::default()
        };
        project.presets.insert("Vocal".into(), fx);
        project
    }

    fn fits(chain: &[&str], drag: Drag) -> (Vec<Slot>, Fits) {
        let chain: Vec<Slot> = chain.iter().map(|p| Slot::device(p, p)).collect();
        let f = Fits::new(&project(), "Me", &chain, Some(&drag));
        (chain, f)
    }

    #[test]
    fn devices_go_where_they_get_what_they_take() {
        let dev = |id: &str| Drag::Device(id.into());
        let edges = |(c, f): (Vec<Slot>, Fits)| (0..=c.len()).map(|i| f.edge(&c, i, None)).collect::<Vec<_>>();
        assert_eq!(edges(fits(&[], dev("room_reverb"))), [true]);
        assert_eq!(edges(fits(&["mono_synth"], dev("velocity"))), [true, false]);
        assert_eq!(edges(fits(&["mono_synth"], dev("room_reverb"))), [false, true]);
        assert_eq!(edges(fits(&["mono_synth"], dev("stage_piano"))), [false, false]);
        // The patch's ends follow the chain: an instrument can lead an audio patch.
        assert_eq!(edges(fits(&["room_reverb"], dev("stage_piano"))), [true, false]);
        assert_eq!(edges(fits(&["velocity"], dev("stage_piano"))), [false, true]);
        // A nested chain has fixed ends: an instrument rack's layer gives audio.
        let (c, f) = fits(&["stage_piano"], dev("velocity"));
        assert_eq!((f.edge(&c, 0, Some((true, false))), f.edge(&c, 1, Some((true, false)))), (true, false));
        let (c, f) = fits(&["room_reverb"], dev("stage_piano"));
        assert!(f.why(&c, 1, None).contains("takes MIDI"), "{}", f.why(&c, 1, None));
    }

    #[test]
    fn patches_drop_as_copies() {
        let (c, f) = fits(&["mono_synth"], Drag::Preset("Vocal".into()));
        assert!(f.edge(&c, 1, None));
        let mut ids = slot_ids(&c);
        let Some(d) = &f.drag else { panic!("no drop") };
        let block = d.block(&mut ids);
        assert!(matches!(&block.kind, SlotKind::Chain { name, chain } if name == "Vocal" && chain.len() == 2));
        let again = d.block(&mut ids);
        assert_ne!(slot_ids(std::slice::from_ref(&block)), slot_ids(std::slice::from_ref(&again)), "ids stay unique");
        // A patch can't hold itself.
        let (_, f) = fits(&["mono_synth"], Drag::Preset("Me".into()));
        assert!(f.drag.is_none(), "an empty patch drops nothing");
    }

    #[test]
    fn instruments_land_on_instruments() {
        let (_, f) = fits(&["mono_synth", "room_reverb"], Drag::Device("stage_piano".into()));
        assert!(f.lands(&Slot::device("mono_synth", "mono_synth")) == Some(Lands::Instrument));
        assert!(f.lands(&Slot::device("room_reverb", "room_reverb")).is_none());
        let (_, f) = fits(&["mono_synth", "room_reverb"], Drag::Device("plate_reverb".into()));
        assert!(f.lands(&Slot::device("room_reverb", "room_reverb")) == Some(Lands::Same));

        let mut ids = vec!["s".to_string()];
        let synth = Slot::device("s", "mono_synth");
        let mut slot = synth.clone();
        stack(&mut slot, "Stage Piano", vec![Slot::device("p", "stage_piano")], &mut ids);
        let SlotKind::Layers { layers } = &slot.kind else { panic!("not a rack") };
        let names: Vec<&str> = layers.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, ["Mono Synth", "Stage Piano"]);
        assert_eq!(layers.iter().map(|l| l.keys).collect::<Vec<_>>(), [[0, 127], [0, 127]]);
        assert_eq!(layers.first().and_then(|l| l.chain.first()), Some(&synth));
    }

    #[test]
    fn nested_slots_move_and_go() {
        let rack = Slot {
            id: "rack".into(),
            bypass: false,
            kind: SlotKind::Layers {
                layers: vec![Layer {
                    chain: vec![Slot::device("a", "velocity"), Slot::device("b", "stage_piano")],
                    ..Default::default()
                }],
            },
        };
        let mut chain = vec![rack];
        assert!(apply(&mut chain, "b", Op::Left));
        assert!(apply(&mut chain, "a", Op::Remove));
        assert_eq!(slot_ids(&chain), ["rack", "b"]);
        assert!(!apply(&mut chain, "b", Op::Left));
    }
}
