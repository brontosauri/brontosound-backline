//! The project document. A project is a folder of JSON files plus audio and MIDI clips; this
//! crate maps the folder to Rust types and back (see `docs/reference/project-format.md`).

pub mod brand;
mod edit;
mod migrate;
mod preset;
mod project;
mod settings;
mod song;
mod surface;

pub use preset::{
    Control, Curve, Layer, Preset, Slot, SlotKind, Target, find_mut, parent_mut, path_to, walk, walk_mut,
};
pub use project::{Doc, Meta, Note, Project, Setlist, write_atomic};
pub use settings::{AudioBus, AudioSettings, Controller, Link, MidiBus, MidiCtl, MidiOut, MidiSource, Settings, Share};
pub use song::{
    AudioBlock, Block, BlockKind, BlockRef, Fade, Flat, MidiBlock, Overlap, PresetBlock, Song, TempoBlock, TempoMap,
    TempoPoint, TempoUse, Timeline, Warp, WarpMarker, WarpMode, bar_len, flatten,
};
pub use surface::{Element, ElementKind, Surface, builtin_surfaces};

/// Bus name that means "every MIDI input".
pub const ALL_INPUTS: &str = "All";
/// Default audio output bus.
pub const MASTER: &str = "Master";
/// Default surface for preset controls.
pub const GENERIC_SURFACE: &str = "Generic";

/// Whether `name` can be a file name: not empty, no path separators, no leading dot.
pub fn valid_name(name: &str) -> bool {
    !name.trim().is_empty()
        && name.len() <= 120
        && !name.starts_with('.')
        && !name.chars().any(|c| matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control())
}

/// The first of `base`, `base 2`, `base 3`... that `taken` rejects.
pub fn unique_name(base: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(base) {
        return base.to_string();
    }
    (2..).map(|i| format!("{base} {i}")).find(|n| !taken(n)).unwrap_or_else(|| base.to_string())
}
