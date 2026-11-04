//! Instrument presets and clip players: chains of devices.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A chain of devices with a mixer level and surface controls.
///
/// The chain decides what the preset takes and gives: MIDI to audio (an instrument), MIDI to
/// MIDI (MIDI effects only) or audio to audio (audio effects only). Where it plays from and to
/// is set by the song's preset blocks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preset {
    pub volume_db: f32,
    pub mute: bool,
    pub chain: Vec<Slot>,
    pub controls: Vec<Control>,
    /// Virtual surface the controls are bound to.
    pub surface: String,
}

impl Default for Preset {
    fn default() -> Self {
        Self {
            volume_db: 0.0,
            mute: false,
            chain: Vec::new(),
            controls: Vec::new(),
            surface: crate::GENERIC_SURFACE.into(),
        }
    }
}

/// One position in a chain. `id` is unique within the preset (controls refer to it).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Slot {
    pub id: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub bypass: bool,
    #[serde(flatten)]
    pub kind: SlotKind,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SlotKind {
    /// A built-in or external plugin. `params` holds values in the plugin's own units;
    /// missing ones are at their default. `state` is an external plugin's opaque state (base64).
    Device {
        plugin: String,
        #[serde(default)]
        params: BTreeMap<String, f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        state: Option<String>,
    },
    /// Parallel chains (an instrument or effect rack); MIDI layers can split the keyboard.
    Layers { layers: Vec<Layer> },
    /// Another preset's chain, inlined.
    Preset { preset: String },
    /// A copy of a patch's chain, as one block (a *patch block*). `name`: the patch it was copied
    /// from; changing that patch later does not change this copy.
    Chain {
        #[serde(default)]
        name: String,
        chain: Vec<Slot>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Layer {
    pub name: String,
    /// Lowest and highest MIDI note this layer plays (MIDI layers only).
    pub keys: [u8; 2],
    pub volume_db: f32,
    pub mute: bool,
    pub chain: Vec<Slot>,
}

impl Default for Layer {
    fn default() -> Self {
        Self { name: String::new(), keys: [0, 127], volume_db: 0.0, mute: false, chain: Vec::new() }
    }
}

/// A knob the musician cares about, driving one or more device parameters.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Control {
    pub name: String,
    /// Element id on the preset's virtual surface.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub element: Option<String>,
    pub targets: Vec<Target>,
}

/// A device parameter a control drives: control travel 0..1 → `curve` → `min..max`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Target {
    /// Slot id of the device.
    pub device: String,
    pub param: String,
    pub min: f32,
    pub max: f32,
    #[serde(default)]
    pub curve: Curve,
}

impl Target {
    pub fn value(&self, travel: f32) -> f32 {
        self.min + (self.max - self.min) * self.curve.apply(travel)
    }
}

/// Shape of a 0..1 → 0..1 response.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Curve {
    #[default]
    Linear,
    /// Slow start, fast end.
    Exponential,
    /// Fast start, slow end.
    Logarithmic,
    /// Slow at both ends.
    S,
}

impl Curve {
    pub const ALL: [Curve; 4] = [Curve::Linear, Curve::Exponential, Curve::Logarithmic, Curve::S];

    pub fn apply(self, t: f32) -> f32 {
        let t = if t.is_nan() { 0.0 } else { t.clamp(0.0, 1.0) };
        let exp = |t: f32| ((4.0 * t).exp() - 1.0) / (4f32.exp() - 1.0);
        match self {
            Curve::Linear => t,
            Curve::Exponential => exp(t),
            Curve::Logarithmic => 1.0 - exp(1.0 - t),
            Curve::S => t * t * (3.0 - 2.0 * t),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Curve::Linear => "Linear",
            Curve::Exponential => "Exponential",
            Curve::Logarithmic => "Logarithmic",
            Curve::S => "S-curve",
        }
    }
}

/// Plays audio clips through an audio effect chain into an output bus.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioPlayer {
    pub volume_db: f32,
    pub output: String,
    pub chain: Vec<Slot>,
}

impl Default for AudioPlayer {
    fn default() -> Self {
        Self { volume_db: 0.0, output: crate::MASTER.into(), chain: Vec::new() }
    }
}

/// Plays MIDI clips through MIDI effects into an instrument preset (audio out) or, without
/// one, into a MIDI output bus.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MidiPlayer {
    pub volume_db: f32,
    /// MIDI effects only.
    pub chain: Vec<Slot>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instrument: Option<String>,
    /// Audio bus with an instrument, MIDI output bus without.
    pub output: String,
}

impl Default for MidiPlayer {
    fn default() -> Self {
        Self { volume_db: 0.0, chain: Vec::new(), instrument: None, output: crate::MASTER.into() }
    }
}

impl Slot {
    pub fn device(id: &str, plugin: &str) -> Self {
        Slot {
            id: id.into(),
            bypass: false,
            kind: SlotKind::Device { plugin: plugin.into(), params: BTreeMap::new(), state: None },
        }
    }

    pub fn with_params(mut self, values: &[(&str, f32)]) -> Self {
        if let SlotKind::Device { params, .. } = &mut self.kind {
            params.extend(values.iter().map(|(k, v)| ((*k).to_string(), *v)));
        }
        self
    }

    pub fn plugin(&self) -> Option<&str> {
        match &self.kind {
            SlotKind::Device { plugin, .. } => Some(plugin),
            _ => None,
        }
    }

    /// The chains inside this slot: a rack's layers, a patch block's chain.
    pub fn chains(&self) -> Vec<&Vec<Slot>> {
        match &self.kind {
            SlotKind::Layers { layers } => layers.iter().map(|l| &l.chain).collect(),
            SlotKind::Chain { chain, .. } => vec![chain],
            _ => Vec::new(),
        }
    }

    pub fn chains_mut(&mut self) -> Vec<&mut Vec<Slot>> {
        match &mut self.kind {
            SlotKind::Layers { layers } => layers.iter_mut().map(|l| &mut l.chain).collect(),
            SlotKind::Chain { chain, .. } => vec![chain],
            _ => Vec::new(),
        }
    }
}

/// Depth-first walk over every slot in `chain`, layers and patch blocks included.
pub fn walk<'a>(chain: &'a [Slot], f: &mut impl FnMut(&'a Slot)) {
    for slot in chain {
        f(slot);
        for c in slot.chains() {
            walk(c, f);
        }
    }
}

/// Mutable depth-first walk.
pub fn walk_mut(chain: &mut [Slot], f: &mut impl FnMut(&mut Slot)) {
    for slot in chain {
        f(slot);
        for c in slot.chains_mut() {
            walk_mut(c, f);
        }
    }
}

/// Mutable lookup of a slot by id anywhere in `chain`.
pub fn find_mut<'a>(chain: &'a mut [Slot], id: &str) -> Option<&'a mut Slot> {
    for slot in chain {
        if slot.id == id {
            return Some(slot);
        }
        for c in slot.chains_mut() {
            if let Some(s) = find_mut(c, id) {
                return Some(s);
            }
        }
    }
    None
}

/// The chain holding the slot `id`, anywhere in `chain`, and its index there.
pub fn parent_mut<'a>(chain: &'a mut Vec<Slot>, id: &str) -> Option<(&'a mut Vec<Slot>, usize)> {
    if let Some(i) = chain.iter().position(|s| s.id == id) {
        return Some((chain, i));
    }
    chain.iter_mut().flat_map(Slot::chains_mut).find_map(|c| parent_mut(c, id))
}

/// Ids of the slots holding `id`, outermost first; `None` when it isn't in `chain`.
pub fn path_to(chain: &[Slot], id: &str) -> Option<Vec<String>> {
    for s in chain {
        if s.id == id {
            return Some(Vec::new());
        }
        if let Some(mut p) = s.chains().into_iter().find_map(|c| path_to(c, id)) {
            p.insert(0, s.id.clone());
            return Some(p);
        }
    }
    None
}

impl Preset {
    pub fn slot_ids(&self) -> Vec<&str> {
        let mut ids = Vec::new();
        walk(&self.chain, &mut |s| ids.push(s.id.as_str()));
        ids
    }

    /// An id not used by any slot, derived from `base`.
    pub fn new_slot_id(&self, base: &str) -> String {
        let base: String = base.to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { '_' }).collect();
        let ids = self.slot_ids();
        crate::unique_name(&base, |n| ids.contains(&n))
    }

    pub fn slot_mut(&mut self, id: &str) -> Option<&mut Slot> {
        find_mut(&mut self.chain, id)
    }

    pub fn slot(&self, id: &str) -> Option<&Slot> {
        let mut found = None;
        walk(&self.chain, &mut |s| {
            if s.id == id && found.is_none() {
                found = Some(s);
            }
        });
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slot_json_is_flat() {
        let s = Slot::device("piano", "stage_piano").with_params(&[("decay", 3.0)]);
        let j = serde_json::to_string(&s).unwrap();
        assert_eq!(j, r#"{"id":"piano","plugin":"stage_piano","params":{"decay":3.0}}"#);
        assert_eq!(serde_json::from_str::<Slot>(&j).unwrap(), s);
        let l: Slot = serde_json::from_str(r#"{"id":"r","layers":[{"name":"a","chain":[]}]}"#).unwrap();
        assert!(matches!(l.kind, SlotKind::Layers { .. }));
        let p: Slot = serde_json::from_str(r#"{"id":"p","preset":"Pad"}"#).unwrap();
        assert!(matches!(p.kind, SlotKind::Preset { .. }));
        let c: Slot =
            serde_json::from_str(r#"{"id":"c","name":"Pad","chain":[{"id":"r","plugin":"maximizer"}]}"#).unwrap();
        assert!(matches!(&c.kind, SlotKind::Chain { chain, .. } if chain.len() == 1));
    }

    #[test]
    fn paths_reach_nested_slots() {
        let inner = Slot {
            id: "c".into(),
            bypass: false,
            kind: SlotKind::Chain { name: "Pad".into(), chain: vec![Slot::device("r", "maximizer")] },
        };
        let rack = Slot {
            id: "rack".into(),
            bypass: false,
            kind: SlotKind::Layers { layers: vec![Layer { chain: vec![inner], ..Default::default() }] },
        };
        let mut chain = vec![Slot::device("s", "mono_synth"), rack];
        assert_eq!(path_to(&chain, "r"), Some(vec!["rack".to_string(), "c".to_string()]));
        assert_eq!(path_to(&chain, "s"), Some(Vec::new()));
        assert_eq!(path_to(&chain, "x"), None);
        assert_eq!(parent_mut(&mut chain, "r").map(|(c, i)| (c.len(), i)), Some((1, 0)));
    }

    #[test]
    fn curves_hit_the_ends() {
        for c in Curve::ALL {
            assert!(c.apply(0.0).abs() < 1e-6 && (c.apply(1.0) - 1.0).abs() < 1e-6, "{c:?}");
            assert_eq!(c.apply(f32::NAN), 0.0);
        }
        assert!(Curve::Exponential.apply(0.5) < 0.5 && Curve::Logarithmic.apply(0.5) > 0.5);
    }
}
