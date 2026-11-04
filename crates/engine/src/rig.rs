//! From the document to live objects (UI thread): resolves chains, checks MIDI/audio flow,
//! and instantiates devices.

use crate::chain::{CHANNELS, Chain, Layer, MAX_BLOCK, Node};
use crate::meter::{Meter, Tap};
use backline_devices::{self as dev, Device, Kind, PluginEditor, PluginStateReader};
use backline_model::{Project, Slot, SlotKind};
use std::collections::BTreeMap;
use std::sync::Arc;

/// A resolved chain node: what to build, before building it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Spec {
    Device(Dev),
    Layers {
        layers: Vec<LayerSpec>,
        midi_out: bool,
    },
    /// A meter. Named by where it sits: after slot `id`, at the end of layer `k` of rack
    /// `id` (`id/k`), or at the chain's input (`""`).
    Tap(String),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Dev {
    /// Document key that holds the slot (`preset/<name>`, ...) and the slot id.
    pub(crate) owner: String,
    pub(crate) slot: String,
    pub(crate) plugin: String,
    pub(crate) kind: Kind,
    pub(crate) params: BTreeMap<String, f32>,
    pub(crate) state: Option<String>,
    pub(crate) bypass: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LayerSpec {
    pub(crate) keys: [u8; 2],
    pub(crate) gain: f32,
    pub(crate) nodes: Vec<Spec>,
}

/// What a chain takes and gives: `(midi_in, midi_out)`; `None` for an empty chain.
pub type Flow = Option<(bool, bool)>;

fn flow_name(midi: bool) -> &'static str {
    if midi { "MIDI" } else { "audio" }
}

/// Drops the taps of an inlined preset: they name its slots, not the owner's.
fn untap(nodes: &mut Vec<Spec>) {
    nodes.retain(|n| !matches!(n, Spec::Tap(_)));
    for n in nodes {
        if let Spec::Layers { layers, .. } = n {
            layers.iter_mut().for_each(|l| untap(&mut l.nodes));
        }
    }
}

/// Resolves `slots` (inlining preset references) and checks that each slot gets what it takes.
/// A tap follows each slot.
pub(crate) fn resolve(
    project: &Project,
    owner: &str,
    slots: &[Slot],
    stack: &mut Vec<String>,
) -> Result<(Vec<Spec>, Flow), String> {
    let mut nodes = Vec::new();
    let mut flow: Flow = None;
    for s in slots {
        let (mut sub, sflow) = match &s.kind {
            SlotKind::Device { plugin, params, state } => {
                let kind = dev::kind(plugin).ok_or_else(|| format!("unknown device `{plugin}` in `{}`", s.id))?;
                let f = match kind {
                    Kind::Instrument => (true, false),
                    Kind::MidiEffect => (true, true),
                    Kind::AudioEffect => (false, false),
                };
                let d = Dev {
                    owner: owner.into(),
                    slot: s.id.clone(),
                    plugin: plugin.clone(),
                    kind,
                    params: params.clone(),
                    state: state.clone(),
                    bypass: s.bypass,
                };
                (vec![Spec::Device(d)], Some(f))
            }
            SlotKind::Layers { layers } => {
                let mut specs = Vec::new();
                let mut lflow: Flow = None;
                for (k, l) in layers.iter().enumerate() {
                    let (mut n, f) = resolve(project, owner, &l.chain, stack)?;
                    n.push(Spec::Tap(format!("{}/{k}", s.id)));
                    if let Some(f) = f {
                        if lflow.is_some_and(|x| x != f) {
                            return Err(format!("layers of `{}` mix different inputs or outputs", s.id));
                        }
                        lflow = Some(f);
                    }
                    let gain = if l.mute { 0.0 } else { db_gain(l.volume_db) };
                    specs.push(LayerSpec { keys: l.keys, gain, nodes: n });
                }
                (vec![Spec::Layers { layers: specs, midi_out: lflow.is_some_and(|f| f.1) }], lflow)
            }
            SlotKind::Preset { preset } => {
                if stack.contains(preset) {
                    return Err(format!("preset `{preset}` contains itself"));
                }
                let p = project.presets.get(preset).ok_or_else(|| format!("no preset `{preset}`"))?;
                stack.push(preset.clone());
                let r = resolve(project, &format!("preset/{preset}"), &p.chain, stack);
                stack.pop();
                let (mut nodes, f) = r?;
                untap(&mut nodes);
                (nodes, f)
            }
            SlotKind::Chain { chain, .. } => resolve(project, owner, chain, stack)?,
        };
        if let (Some((_, out)), Some((sin, _))) = (flow, sflow)
            && out != sin
        {
            return Err(format!("`{}` takes {} but gets {}", s.id, flow_name(sin), flow_name(out)));
        }
        flow = match (flow, sflow) {
            (Some((i, _)), Some((_, o))) => Some((i, o)),
            (f, None) | (None, f) => f,
        };
        nodes.append(&mut sub);
        nodes.push(Spec::Tap(s.id.clone()));
    }
    Ok((nodes, flow))
}

pub(crate) fn db_gain(db: f32) -> f32 {
    if db.is_finite() { 10f32.powf(db.clamp(-144.0, 24.0) / 20.0) } else { 1.0 }
}

/// Same devices in the same places (parameter values and bypass may differ).
pub(crate) fn same_shape(a: &[Spec], b: &[Spec]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(x, y)| match (x, y) {
            (Spec::Device(d), Spec::Device(e)) => d.plugin == e.plugin && d.owner == e.owner && d.slot == e.slot,
            (Spec::Tap(a), Spec::Tap(b)) => a == b,
            (Spec::Layers { layers: l, midi_out: m }, Spec::Layers { layers: k, midi_out: n }) => {
                m == n
                    && l.len() == k.len()
                    && l.iter()
                        .zip(k)
                        .all(|(p, q)| p.keys == q.keys && p.gain == q.gain && same_shape(&p.nodes, &q.nodes))
            }
            _ => false,
        })
}

/// Devices depth-first: the order [`crate::chain::Chain`] numbers them in.
pub(crate) fn devices(nodes: &[Spec]) -> Vec<&Dev> {
    let mut out = Vec::new();
    for n in nodes {
        match n {
            Spec::Device(d) => out.push(d),
            Spec::Layers { layers, .. } => layers.iter().for_each(|l| out.extend(devices(&l.nodes))),
            Spec::Tap(_) => {}
        }
    }
    out
}

/// UI-thread handles of one device instance.
pub(crate) struct Handles {
    pub(crate) editor: Option<Box<dyn PluginEditor>>,
    pub(crate) state: Option<Box<dyn PluginStateReader>>,
}

/// Creates the devices. `handles` gets one entry per device, depth first; `taps` each meter.
pub(crate) fn instantiate(
    nodes: &[Spec],
    sr: f32,
    handles: &mut Vec<Handles>,
    taps: &mut Vec<(String, Arc<Meter>)>,
) -> Result<Chain, String> {
    let mut chain = Chain::default();
    for n in nodes {
        match n {
            Spec::Device(d) => {
                let node = match dev::create(&d.plugin, sr, MAX_BLOCK, CHANNELS)? {
                    Device::Audio(mut p) => {
                        for (k, v) in &d.params {
                            p.set_param(k, *v);
                        }
                        if let Some(bytes) = d.state.as_deref().and_then(decode64)
                            && !p.load_state(&bytes)
                        {
                            log::warn!("{}: `{}` refused its stored state", d.owner, d.slot);
                        }
                        handles.push(Handles { editor: p.editor(), state: p.state_reader() });
                        Node::Audio { plugin: p, instrument: d.kind == Kind::Instrument, bypass: d.bypass }
                    }
                    Device::Midi(mut fx) => {
                        for (k, v) in &d.params {
                            fx.set_param(k, *v);
                        }
                        handles.push(Handles { editor: None, state: None });
                        Node::Midi { fx, bypass: d.bypass }
                    }
                };
                chain.nodes.push(node);
            }
            Spec::Layers { layers, midi_out } => {
                let mut built = Vec::new();
                for l in layers {
                    built.push(Layer::new(l.keys, l.gain, instantiate(&l.nodes, sr, handles, taps)?));
                }
                chain.nodes.push(Node::Layers { layers: built, midi_out: *midi_out });
            }
            Spec::Tap(key) => {
                let meter = Arc::new(Meter::default());
                taps.push((key.clone(), Arc::clone(&meter)));
                chain.nodes.push(Node::Tap(Box::new(Tap::new(meter))));
            }
        }
    }
    Ok(chain)
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub(crate) fn encode64(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = c.iter().enumerate().fold(0u32, |n, (i, b)| n | u32::from(*b) << (16 - 8 * i));
        for i in 0..4 {
            let ch =
                if i <= c.len() { B64.get((n >> (18 - 6 * i) & 63) as usize).copied().unwrap_or(b'=') } else { b'=' };
            out.push(char::from(ch));
        }
    }
    out
}

pub(crate) fn decode64(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    let (mut acc, mut bits) = (0u32, 0);
    for c in s.bytes().filter(|c| !c.is_ascii_whitespace() && *c != b'=') {
        let v = B64.iter().position(|b| *b == c)? as u32;
        acc = acc << 6 | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use backline_model::{Layer, Preset};

    #[test]
    fn base64_round_trips() {
        for data in [&b""[..], b"a", b"ab", b"abc", b"\x00\xff\x10binary state"] {
            assert_eq!(decode64(&encode64(data)).unwrap(), data);
        }
        assert_eq!(encode64(b"Man"), "TWFu");
    }

    #[test]
    fn flow_rules() {
        let mut p = Project::new("/tmp".into());
        let check = |p: &Project, chain: Vec<Slot>| resolve(p, "x", &chain, &mut Vec::new()).map(|r| r.1);
        assert_eq!(
            check(
                &p,
                vec![
                    Slot::device("a", "arpeggiator"),
                    Slot::device("s", "mono_synth"),
                    Slot::device("r", "room_reverb")
                ]
            ),
            Ok(Some((true, false)))
        );
        assert!(check(&p, vec![Slot::device("r", "room_reverb"), Slot::device("s", "mono_synth")]).is_err());
        assert_eq!(check(&p, vec![Slot::device("r", "maximizer")]), Ok(Some((false, false))));

        let layers = |a: &str, b: &str| Slot {
            id: "rack".into(),
            bypass: false,
            kind: SlotKind::Layers {
                layers: vec![
                    Layer { chain: vec![Slot::device("1", a)], ..Default::default() },
                    Layer { chain: vec![Slot::device("2", b)], ..Default::default() },
                ],
            },
        };
        assert_eq!(check(&p, vec![layers("stage_piano", "mono_synth")]), Ok(Some((true, false))));
        assert!(check(&p, vec![layers("stage_piano", "arpeggiator")]).is_err());

        let mut pad = Preset::default();
        pad.chain.push(Slot { id: "me".into(), bypass: false, kind: SlotKind::Preset { preset: "Pad".into() } });
        p.presets.insert("Pad".into(), pad);
        let pad = p.presets.get("Pad").unwrap().chain.clone();
        assert!(check(&p, pad).unwrap_err().contains("itself"));
    }
}
