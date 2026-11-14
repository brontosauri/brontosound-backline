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

/// The song whose folder holds clip `rel` (project-relative): only that song plays it. `None`: a
/// clip any song can play, like those in `clips/`.
pub fn clip_song(rel: &str) -> Option<&str> {
    let (song, file) = rel.strip_prefix("songs/")?.split_once('/')?;
    (!song.is_empty() && !file.is_empty()).then_some(song)
}

/// The folder of song `name`, project-relative.
pub fn song_dir(name: &str) -> String {
    format!("songs/{name}")
}

/// The first of `base`, `base 2`, `base 3`... that `taken` rejects.
pub fn unique_name(base: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(base) {
        return base.to_string();
    }
    (2..).map(|i| format!("{base} {i}")).find(|n| !taken(n)).unwrap_or_else(|| base.to_string())
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_clip_in_a_song_folder_is_that_songs() {
        assert_eq!(super::clip_song("songs/Night Drive/riser.wav"), Some("Night Drive"));
        assert_eq!(super::clip_song("songs/Night Drive/takes/a.wav"), Some("Night Drive"));
        assert_eq!(super::clip_song("clips/riser.wav"), None);
        assert_eq!(super::clip_song("songs/riser.wav"), None);
    }
}
