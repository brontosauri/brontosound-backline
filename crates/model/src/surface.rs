//! Virtual control surfaces: layouts of knobs, faders, buttons and pads that preset controls
//! bind to. Physical controllers map onto them in the settings.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Surface {
    pub elements: Vec<Element>,
}

/// One control. `x`, `y` are grid cells; a fader is one cell wide and three tall.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Element {
    pub id: String,
    pub kind: ElementKind,
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ElementKind {
    Knob,
    Fader,
    Button,
    Pad,
}

impl ElementKind {
    pub const ALL: [ElementKind; 4] = [ElementKind::Knob, ElementKind::Fader, ElementKind::Button, ElementKind::Pad];

    /// Width and height in grid cells.
    pub fn size(self) -> (f32, f32) {
        match self {
            ElementKind::Fader => (1.0, 3.0),
            _ => (1.0, 1.0),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ElementKind::Knob => "Knob",
            ElementKind::Fader => "Fader",
            ElementKind::Button => "Button",
            ElementKind::Pad => "Pad",
        }
    }
}

impl Surface {
    pub fn element(&self, id: &str) -> Option<&Element> {
        self.elements.iter().find(|e| e.id == id)
    }

    /// Grid size in cells.
    pub fn size(&self) -> (f32, f32) {
        self.elements.iter().fold((1.0, 1.0), |(w, h), e| {
            let (ew, eh) = e.kind.size();
            (w.max(e.x + ew), h.max(e.y + eh))
        })
    }
}

/// Layouts shipped with the app (`crates/model/surfaces/*.json`), by name. Layouts
/// approximate the hardware for reference; no vendor artwork.
pub fn builtin_surfaces() -> BTreeMap<String, Surface> {
    [
        (crate::GENERIC_SURFACE, include_str!("../surfaces/Generic.json")),
        ("Akai MPK Mini", include_str!("../surfaces/Akai MPK Mini.json")),
        ("Alesis V61", include_str!("../surfaces/Alesis V61.json")),
        ("Arturia KeyLab 61", include_str!("../surfaces/Arturia KeyLab 61.json")),
        ("M-Audio Oxygen 49", include_str!("../surfaces/M-Audio Oxygen 49.json")),
        ("Novation Launchkey 49", include_str!("../surfaces/Novation Launchkey 49.json")),
    ]
    .into_iter()
    .filter_map(|(name, json)| Some((name.to_string(), serde_json::from_str(json).ok()?)))
    .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn builtins_parse_with_unique_ids() {
        let all = super::builtin_surfaces();
        assert_eq!(all.len(), 6);
        for (name, s) in all {
            let mut ids: Vec<_> = s.elements.iter().map(|e| &e.id).collect();
            ids.sort();
            ids.dedup();
            assert_eq!(ids.len(), s.elements.len(), "{name}");
        }
    }
}
