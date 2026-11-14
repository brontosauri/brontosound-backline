//! Notes of MIDI clips: reading and writing `.mid` files, and the edits on them (Soundcraft's
//! where it has them).

use backline_model::Note;
use soundcraft_midi::ops::{self, DurationOp, QuantizeOptions, VelocityOp};
use soundcraft_midi::{PPQ, Sequence, Smf, SmfTrack};
use std::path::Path;

fn ppq() -> f64 {
    f64::from(PPQ)
}

fn from_midi(n: &soundcraft_midi::Note) -> Note {
    Note {
        start: n.start as f64 / ppq(),
        len: n.length as f64 / ppq(),
        pitch: n.pitch & 127,
        velocity: n.velocity.clamp(1, 127),
        channel: n.channel & 15,
    }
}

fn to_midi(n: &Note) -> soundcraft_midi::Note {
    soundcraft_midi::Note {
        pitch: n.pitch & 127,
        velocity: n.velocity.clamp(1, 127),
        release_velocity: 64,
        channel: n.channel & 15,
        start: (n.start.max(0.0) * ppq()).round() as i64,
        length: ((n.len * ppq()).round() as i64).max(1),
    }
}

/// Runs a Soundcraft edit over notes.
fn through(notes: &mut [Note], edit: impl FnOnce(&mut [soundcraft_midi::Note])) {
    let mut midi: Vec<soundcraft_midi::Note> = notes.iter().map(to_midi).collect();
    edit(&mut midi);
    for (n, m) in notes.iter_mut().zip(&midi) {
        *n = from_midi(m);
    }
}

fn read_smf(path: &Path) -> Result<Smf, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    soundcraft_midi::read_smf(&bytes).map_err(|e| format!("{}: {e}", path.display()))
}

/// Every note of a `.mid` file, sorted by start.
pub fn read_notes(path: &Path) -> Result<Vec<Note>, String> {
    let smf = read_smf(path)?;
    let mut notes: Vec<Note> = smf.tracks.iter().flat_map(|t| t.sequence.notes.iter().map(from_midi)).collect();
    notes.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.pitch.cmp(&b.pitch)));
    Ok(notes)
}

/// Puts `notes` in a `.mid` file; what else the file holds (controllers, meters) stays. Writes
/// nothing when it already holds them.
pub fn write_notes(path: &Path, notes: &[Note]) -> Result<(), String> {
    let mut smf = read_smf(path).unwrap_or_default();
    smf.format = 1;
    let sorted = |ns: &[soundcraft_midi::Note]| {
        let mut v: Vec<soundcraft_midi::Note> = ns.to_vec();
        v.sort_by_key(|n| (n.start, n.pitch, n.channel, n.length));
        v
    };
    let wanted: Vec<soundcraft_midi::Note> = notes.iter().map(to_midi).collect();
    let held: Vec<soundcraft_midi::Note> = smf.tracks.iter().flat_map(|t| t.sequence.notes.clone()).collect();
    if path.exists() && sorted(&wanted) == sorted(&held) {
        return Ok(());
    }
    for t in &mut smf.tracks {
        t.sequence.notes.clear();
    }
    let mut sequence = match smf.tracks.first_mut() {
        Some(t) => std::mem::take(&mut t.sequence),
        None => Sequence::default(),
    };
    sequence.notes = wanted;
    sequence.sort();
    match smf.tracks.first_mut() {
        Some(t) => t.sequence = sequence,
        None => smf.tracks.push(SmfTrack { name: String::new(), sequence }),
    }
    let bytes = soundcraft_midi::write_smf(&smf).map_err(|e| e.to_string())?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(path, bytes).map_err(|e| e.to_string())
}

/// Quantize settings; the editor keeps the last ones.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Quantize {
    /// Grid in beats.
    pub grid: f64,
    /// 0..1, how far notes move.
    pub amount: f32,
    pub starts: bool,
    pub ends: bool,
}

impl Default for Quantize {
    fn default() -> Self {
        Self { grid: 0.25, amount: 1.0, starts: true, ends: false }
    }
}

pub fn quantize(notes: &mut [Note], q: &Quantize) {
    if q.starts {
        let opts = QuantizeOptions {
            grid_ticks: (q.grid * ppq()).round() as i64,
            strength: q.amount.clamp(0.0, 1.0),
            quantize_ends: q.ends,
            ..Default::default()
        };
        through(notes, |n| ops::quantize(n, &opts));
    } else if q.ends && q.grid > 0.0 {
        for n in notes {
            let end = n.start + n.len;
            let to = (end / q.grid).round() * q.grid;
            n.len = (n.len + (to - end) * f64::from(q.amount.clamp(0.0, 1.0))).max(q.grid / 16.0);
        }
    }
}

/// Random timing and velocity. `amount` 0..1: 1 moves notes up to half a 1/16 and velocities by 24.
pub fn humanize(notes: &mut [Note], amount: f32, seed: u64) {
    let amount = amount.clamp(0.0, 1.0);
    let opts = QuantizeOptions { strength: 0.0, random: amount, ..Default::default() };
    through(notes, |n| {
        ops::quantize_with_seed(n, &opts, seed);
        ops::change_velocity_with_seed(n, VelocityOp::Humanize((24.0 * amount) as u8), seed ^ 0x5851);
    });
}

/// Each note lasts until the next one starts.
pub fn legato(notes: &mut [Note]) {
    through(notes, |n| ops::change_duration(n, DurationOp::Legato { gap: 0 }));
}

pub fn set_velocity(notes: &mut [Note], velocity: u8) {
    through(notes, |n| ops::change_velocity(n, VelocityOp::Set(velocity)));
}

pub fn randomize_velocity(notes: &mut [Note], amount: u8, seed: u64) {
    through(notes, |n| ops::change_velocity_with_seed(n, VelocityOp::Humanize(amount), seed));
}

/// Plays backwards: notes mirror within the time they span.
pub fn reverse(notes: &mut [Note]) {
    let start = notes.iter().map(|n| n.start).fold(f64::INFINITY, f64::min);
    let end = notes.iter().map(|n| n.start + n.len).fold(f64::NEG_INFINITY, f64::max);
    for n in notes {
        n.start = start + end - (n.start + n.len);
    }
}

/// Upside down: pitches mirror within the range they span.
pub fn invert(notes: &mut [Note]) {
    let lo = notes.iter().map(|n| n.pitch).min().unwrap_or(0);
    let hi = notes.iter().map(|n| n.pitch).max().unwrap_or(0);
    for n in notes {
        n.pitch = hi - (n.pitch - lo);
    }
}

/// What of `notes` sounds in `a..z`, from `a`: notes across an edge are cut there.
pub fn slice(notes: &[Note], a: f64, z: f64) -> Vec<Note> {
    let mut out = Vec::new();
    for n in notes {
        let (s, e) = (n.start.max(a), (n.start + n.len).min(z));
        if e - s > 1e-9 {
            out.push(Note { start: s - a, len: e - s, ..*n });
        }
    }
    out
}

/// `notes` with `a..z` silent: notes across an edge keep what's outside.
pub fn clear(notes: &[Note], a: f64, z: f64) -> Vec<Note> {
    let mut out = Vec::new();
    for n in notes {
        let end = n.start + n.len;
        if n.start < a - 1e-9 {
            out.push(Note { len: end.min(a) - n.start, ..*n });
        }
        if end > z + 1e-9 {
            let s = n.start.max(z);
            out.push(Note { start: s, len: end - s, ..*n });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(start: f64, len: f64, pitch: u8) -> Note {
        Note { start, len, pitch, velocity: 100, channel: 0 }
    }

    #[test]
    fn notes_round_trip_through_a_file() {
        let path = std::env::temp_dir().join(format!("backline-notes-{}.mid", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let notes = vec![note(0.0, 1.0, 60), note(1.5, 0.25, 64)];
        write_notes(&path, &notes).unwrap();
        assert_eq!(read_notes(&path).unwrap(), notes);
        // Untouched notes don't rewrite the file.
        let before = std::fs::metadata(&path).unwrap().modified().unwrap();
        write_notes(&path, &notes).unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().modified().unwrap(), before);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn edits() {
        let mut n = vec![note(0.1, 0.25, 60), note(1.06, 0.25, 62), note(2.0, 0.5, 70)];
        quantize(&mut n, &Quantize::default());
        assert_eq!(n.iter().map(|x| x.start).collect::<Vec<_>>(), [0.0, 1.0, 2.0]);
        legato(&mut n);
        assert_eq!(n.first().map(|x| x.len), Some(1.0));
        invert(&mut n);
        assert_eq!(n.iter().map(|x| x.pitch).collect::<Vec<_>>(), [70, 68, 60]);
        reverse(&mut n);
        assert_eq!(n.first().map(|x| x.start), Some(1.5));
        set_velocity(&mut n, 40);
        assert!(n.iter().all(|x| x.velocity == 40));
    }

    #[test]
    fn a_stretch_is_copied_and_cleared_cutting_across_its_edges() {
        let n = vec![note(0.0, 2.0, 60), note(2.5, 0.5, 62), note(3.5, 1.0, 64), note(6.0, 1.0, 65)];
        assert_eq!(slice(&n, 1.0, 4.0), [note(0.0, 1.0, 60), note(1.5, 0.5, 62), note(2.5, 0.5, 64)]);
        assert_eq!(clear(&n, 1.0, 4.0), [note(0.0, 1.0, 60), note(4.0, 0.5, 64), note(6.0, 1.0, 65)]);
    }

    #[test]
    fn half_quantize_moves_half_way() {
        let mut n = vec![note(0.1, 0.25, 60)];
        quantize(&mut n, &Quantize { amount: 0.5, ..Default::default() });
        assert!((n.first().unwrap().start - 0.05).abs() < 1e-3);
    }
}
