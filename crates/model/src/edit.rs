//! Edits of a song's timelines: split, time, paste, scenes. The UI and MCP call these, then commit.

use crate::song::EPS;
use crate::{Block, BlockKind, Fade, Song, TempoMap, Timeline, unique_name, valid_name};

/// A row and the time a block takes there; flags claim a beat.
type Span = (u32, f64, f64);

impl Song {
    /// `b` cut at `beat`; `None` unless it is strictly inside something with length.
    fn parts(&self, map: &TempoMap, b: &Block, beat: f64) -> Option<(Block, Block)> {
        let len = self.block_len(b);
        if beat <= b.at + EPS || beat >= b.at + len - EPS {
            return None;
        }
        let d = beat - b.at;
        let (mut left, mut right) = (b.clone(), b.clone());
        right.at = beat;
        match &b.kind {
            BlockKind::Preset(_) => return None,
            BlockKind::Tempo(t) => {
                left.kind = BlockKind::Tempo(t.slice(0.0, d));
                right.kind = BlockKind::Tempo(t.slice(d, f64::INFINITY));
                return Some((left, right));
            }
            BlockKind::Audio(a) => {
                right.offset = b.offset + a.file_seconds(map, b.offset, b.at, beat);
                if let BlockKind::Audio(x) = &mut left.kind {
                    x.fade_out = Fade::default();
                }
                if let BlockKind::Audio(x) = &mut right.kind {
                    x.fade_in = Fade::default();
                }
            }
            BlockKind::Midi(_) | BlockKind::Scene(_) => right.offset = b.offset + d,
        }
        left.len = d;
        right.len = len - d;
        Some((left, right))
    }

    /// Whether block `i` can be cut at `beat`.
    pub fn can_split(&self, scene: Option<&str>, i: usize, beat: f64) -> bool {
        let map = self.tempo_map(scene).unwrap_or_default();
        let b = self.timeline(scene).and_then(|t| t.blocks.get(i));
        b.is_some_and(|b| self.parts(&map, b, beat).is_some())
    }

    /// Cuts blocks `which` at `beat`. Returns the indices of the right parts.
    pub fn split(&mut self, scene: Option<&str>, which: &[usize], beat: f64) -> Vec<usize> {
        let map = self.tempo_map(scene).unwrap_or_default();
        let Some(t) = self.timeline(scene) else { return Vec::new() };
        let cut: Vec<(usize, Block, Block)> =
            which.iter().filter_map(|&i| self.parts(&map, t.blocks.get(i)?, beat).map(|(l, r)| (i, l, r))).collect();
        let Some(t) = self.timeline_mut(scene) else { return Vec::new() };
        let mut added = Vec::with_capacity(cut.len());
        for (i, left, right) in cut {
            if let Some(b) = t.blocks.get_mut(i) {
                *b = left;
            }
            t.blocks.push(right);
            added.push(t.blocks.len() - 1);
        }
        added
    }

    fn split_all(&mut self, scene: Option<&str>, beat: f64) {
        let n = self.timeline(scene).map_or(0, |t| t.blocks.len());
        self.split(scene, &(0..n).collect::<Vec<_>>(), beat);
    }

    /// Cuts what crosses `a` and `z`: indices of the blocks that now start inside.
    fn isolate(&mut self, scene: Option<&str>, a: f64, z: f64) -> Vec<usize> {
        self.split_all(scene, a);
        self.split_all(scene, z);
        let Some(t) = self.timeline(scene) else { return Vec::new() };
        let inside = |b: &Block| b.at >= a - EPS && b.at < z - EPS;
        t.blocks.iter().enumerate().filter(|(_, b)| inside(b)).map(|(i, _)| i).collect()
    }

    /// Removes blocks `which`.
    pub fn remove_blocks(&mut self, scene: Option<&str>, which: &[usize]) {
        let Some(t) = self.timeline_mut(scene) else { return };
        let mut i = 0;
        t.blocks.retain(|_| {
            i += 1;
            !which.contains(&(i - 1))
        });
    }

    /// Clears `a..z`: blocks are cut at the edges and what's inside goes; the time stays.
    pub fn delete_range(&mut self, scene: Option<&str>, a: f64, z: f64) {
        let inside = self.isolate(scene, a, z);
        self.remove_blocks(scene, &inside);
    }

    /// Removes the time `a..z`: what follows moves back.
    pub fn delete_time(&mut self, scene: Option<&str>, a: f64, z: f64) {
        self.delete_range(scene, a, z);
        if let Some(t) = self.timeline_mut(scene) {
            shift(t, z, a - z);
        }
    }

    /// Opens `len` beats at `at`: what follows moves later, cut there if it crosses.
    pub fn insert_time(&mut self, scene: Option<&str>, at: f64, len: f64) {
        self.split_all(scene, at);
        if let Some(t) = self.timeline_mut(scene) {
            shift(t, at, len);
        }
    }

    /// What plays in `a..z`, cut at the edges, starting at beat 0.
    pub fn extract(&self, scene: Option<&str>, a: f64, z: f64) -> Vec<Block> {
        let mut copy = self.clone();
        let inside = copy.isolate(scene, a, z);
        let Some(t) = copy.timeline(scene) else { return Vec::new() };
        inside.iter().filter_map(|i| t.blocks.get(*i)).map(|b| Block { at: b.at - a, ..b.clone() }).collect()
    }

    fn spans(&self, t: &Timeline) -> Vec<Span> {
        t.blocks.iter().map(|b| (b.row, b.at, b.at + self.block_len(b).max(1.0))).collect()
    }

    /// Adds `blocks` (`at` relative to the first beat) at `at`. With `row`, the topmost goes there;
    /// each moves down to the first row with room. Returns their indices.
    pub fn paste(&mut self, scene: Option<&str>, blocks: &[Block], at: f64, row: Option<u32>) -> Vec<usize> {
        let top = blocks.iter().map(|b| b.row).min().unwrap_or(0);
        let lens: Vec<f64> = blocks.iter().map(|b| self.block_len(b).max(1.0)).collect();
        let mut spans = self.timeline(scene).map(|t| self.spans(t)).unwrap_or_default();
        let Some(t) = self.timeline_mut(scene) else { return Vec::new() };
        let mut added = Vec::with_capacity(blocks.len());
        for (b, len) in blocks.iter().zip(lens) {
            let start = at + b.at;
            let wanted = row.map_or(b.row, |r| r + b.row - top);
            let free = |r: &u32| !spans.iter().any(|s| s.0 == *r && s.1 < start + len - EPS && start < s.2 - EPS);
            let row = (wanted..64).find(free).unwrap_or(wanted);
            spans.push((row, start, start + len));
            t.blocks.push(Block { at: start, row, ..b.clone() });
            t.rows = t.rows.max(row + 1);
            added.push(t.blocks.len() - 1);
        }
        added
    }

    /// Opens `len` beats at `at` and pastes `blocks` into them.
    pub fn paste_time(&mut self, scene: Option<&str>, blocks: &[Block], len: f64, at: f64) -> Vec<usize> {
        self.insert_time(scene, at, len);
        self.paste(scene, blocks, at, None)
    }

    /// A copy of `a..z` right after it; what follows moves later.
    pub fn duplicate_time(&mut self, scene: Option<&str>, a: f64, z: f64) -> Vec<usize> {
        let blocks = self.extract(scene, a, z);
        self.paste_time(scene, &blocks, z - a, z)
    }

    /// Makes scene `name` of the blocks `which` over `start..end`, replaced by one use of it.
    fn group_span(&mut self, scene: Option<&str>, which: &[usize], span: (f64, f64), name: &str) -> Option<usize> {
        let (start, end) = span;
        let t = self.timeline(scene)?;
        let picked: Vec<&Block> = which.iter().filter_map(|i| t.blocks.get(*i)).collect();
        let top = picked.iter().map(|b| b.row).min()?;
        let blocks: Vec<Block> =
            picked.iter().map(|b| Block { at: b.at - start, row: b.row - top, ..(*b).clone() }).collect();
        let rows = blocks.iter().map(|b| b.row + 1).max().unwrap_or(1).max(4);
        let scene_t = Timeline { rows, length: Some(end - start), blocks, ..Default::default() };
        self.scenes.insert(name.to_string(), scene_t);
        self.remove_blocks(scene, which);
        let t = self.timeline_mut(scene)?;
        t.blocks.push(Block::new(top, start, 0.0, BlockKind::Scene(name.to_string())));
        Some(t.blocks.len() - 1)
    }

    /// Blocks `which` become scene `name`, replaced by one use of it. Returns its index.
    pub fn group(&mut self, scene: Option<&str>, which: &[usize], name: &str) -> Option<usize> {
        let t = self.timeline(scene)?;
        let picked = || which.iter().filter_map(|i| t.blocks.get(*i));
        let start = picked().map(|b| b.at).fold(f64::INFINITY, f64::min);
        let end = picked().map(|b| b.at + self.block_len(b)).fold(f64::NEG_INFINITY, f64::max);
        self.group_span(scene, which, (start, end), name)
    }

    /// What is in `a..z`, cut at the edges, becomes scene `name`.
    pub fn group_range(&mut self, scene: Option<&str>, a: f64, z: f64, name: &str) -> Option<usize> {
        let inside = self.isolate(scene, a, z);
        self.group_span(scene, &inside, (a, z), name)
    }

    /// The next free "Scene 3".
    pub fn next_scene_name(&self) -> String {
        unique_name(&format!("Scene {}", self.scenes.len() + 1), |n| self.scenes.contains_key(n))
    }

    /// Use `i` of a scene becomes the blocks it plays. Rows open up under its own, so nothing lands
    /// on anything. Returns their indices.
    pub fn ungroup(&mut self, scene: Option<&str>, i: usize) -> Vec<usize> {
        let Some(b) = self.timeline(scene).and_then(|t| t.blocks.get(i)).cloned() else { return Vec::new() };
        let BlockKind::Scene(name) = &b.kind else { return Vec::new() };
        let inner = self.passes(name, b.offset, self.block_len(&b));
        let extra = inner.iter().map(|x| x.row).max().unwrap_or(0);
        let Some(t) = self.timeline_mut(scene) else { return Vec::new() };
        t.blocks.remove(i);
        for o in t.blocks.iter_mut().filter(|o| o.row > b.row) {
            o.row += extra;
        }
        t.rows += extra;
        let first = t.blocks.len();
        t.blocks.extend(inner.into_iter().map(|x| Block { at: x.at + b.at, row: x.row + b.row, ..x }));
        (first..t.blocks.len()).collect()
    }

    /// What a use of scene `name` plays: `len` beats from `offset`, pass after pass when it loops.
    fn passes(&self, name: &str, offset: f64, len: f64) -> Vec<Block> {
        let period = self.len(Some(name));
        if !self.scenes.get(name).is_some_and(|t| t.looped) || period <= 0.0 {
            return self.extract(Some(name), offset, offset + len);
        }
        let mut out = Vec::new();
        let (mut done, mut pos) = (0.0, offset % period);
        while done < len - EPS {
            let take = (period - pos).min(len - done);
            let part = self.extract(Some(name), pos, pos + take);
            out.extend(part.into_iter().map(|b| Block { at: b.at + done, ..b }));
            done += take;
            pos = 0.0;
        }
        out
    }

    /// Use `i` of a scene gets a copy of its own. Returns the copy's name.
    pub fn make_unique(&mut self, scene: Option<&str>, i: usize) -> Option<String> {
        let BlockKind::Scene(name) = &self.timeline(scene)?.blocks.get(i)?.kind else { return None };
        let new = self.duplicate_scene(&name.clone())?;
        let b = self.timeline_mut(scene)?.blocks.get_mut(i)?;
        b.kind = BlockKind::Scene(new.clone());
        Some(new)
    }

    /// A copy of scene `name`, no use of it yet.
    pub fn duplicate_scene(&mut self, name: &str) -> Option<String> {
        let copy = self.scenes.get(name)?.clone();
        let new = unique_name(name, |n| self.scenes.contains_key(n));
        self.scenes.insert(new.clone(), copy);
        Some(new)
    }

    fn timelines_mut(&mut self) -> impl Iterator<Item = &mut Timeline> {
        std::iter::once(&mut self.main).chain(self.scenes.values_mut())
    }

    /// Renames a scene everywhere.
    pub fn rename_scene(&mut self, old: &str, new: &str) -> Result<(), String> {
        if !valid_name(new) || self.scenes.contains_key(new) {
            return Err(format!("There is already a scene called {new}"));
        }
        let t = self.scenes.remove(old).ok_or_else(|| format!("no scene `{old}`"))?;
        self.scenes.insert(new.to_string(), t);
        for b in self.timelines_mut().flat_map(|t| &mut t.blocks) {
            if b.kind == BlockKind::Scene(old.to_string()) {
                b.kind = BlockKind::Scene(new.to_string());
            }
        }
        Ok(())
    }

    /// Removes a scene and its uses.
    pub fn remove_scene(&mut self, name: &str) {
        self.scenes.remove(name);
        for t in self.timelines_mut() {
            t.blocks.retain(|b| b.kind != BlockKind::Scene(name.to_string()));
        }
    }

    /// Where scene `name` starts in the song, every use, in beats.
    pub fn scene_starts(&self, name: &str) -> Vec<f64> {
        fn walk(song: &Song, t: &Timeline, origin: f64, name: &str, depth: usize, out: &mut Vec<f64>) {
            if depth > 16 {
                return;
            }
            for b in &t.blocks {
                if let BlockKind::Scene(s) = &b.kind {
                    let at = origin + b.at;
                    if s == name {
                        out.push(at);
                    } else if let Some(inner) = song.scenes.get(s) {
                        walk(song, inner, at - b.offset, name, depth + 1, out);
                    }
                }
            }
        }
        let mut out = Vec::new();
        walk(self, &self.main, 0.0, name, 0, &mut out);
        out.sort_by(f64::total_cmp);
        out
    }

    /// Timelines using clip `file`, by name; `None` is the main scene.
    pub fn file_users(&self, file: &str) -> Vec<Option<String>> {
        let uses = |t: &Timeline| {
            t.blocks.iter().any(|b| match &b.kind {
                BlockKind::Audio(a) => a.file == file,
                BlockKind::Midi(m) => m.file == file,
                _ => false,
            })
        };
        let mut out: Vec<Option<String>> = Vec::new();
        if uses(&self.main) {
            out.push(None);
        }
        out.extend(self.scenes.iter().filter(|(_, t)| uses(t)).map(|(n, _)| Some(n.clone())));
        out
    }
}

fn shift(t: &mut Timeline, from: f64, by: f64) {
    for b in t.blocks.iter_mut().filter(|b| b.at >= from - EPS) {
        b.at = (b.at + by).max(0.0);
    }
    if let Some(l) = &mut t.length
        && *l > from - EPS
    {
        *l = (*l + by).max(0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AudioBlock, MidiBlock, PresetBlock, TempoBlock, TempoPoint};

    fn midi(row: u32, at: f64, len: f64) -> Block {
        Block::new(row, at, len, BlockKind::Midi(MidiBlock { looped: true, ..Default::default() }))
    }

    fn flag(row: u32, at: f64) -> Block {
        Block::new(row, at, 0.0, BlockKind::Preset(PresetBlock::default()))
    }

    fn curve(at: f64) -> Block {
        let points = [(0.0, 100.0), (8.0, 60.0)].map(|(at, bpm)| TempoPoint { at, bpm, ..Default::default() });
        Block::new(0, at, 0.0, BlockKind::Tempo(TempoBlock { points: points.to_vec() }))
    }

    fn song(blocks: Vec<Block>) -> Song {
        Song { main: Timeline { blocks, ..Default::default() }, ..Default::default() }
    }

    fn spans(s: &Song) -> Vec<(f64, f64, f64)> {
        let mut v: Vec<_> = s.main.blocks.iter().map(|b| (b.at, s.block_len(b), b.offset)).collect();
        v.sort_by(|a, b| a.0.total_cmp(&b.0));
        v
    }

    #[test]
    fn splitting_keeps_what_plays() {
        let mut s = song(vec![midi(0, 4.0, 8.0), flag(1, 6.0), curve(16.0)]);
        assert!(s.can_split(None, 0, 6.0));
        assert!(!s.can_split(None, 0, 4.0), "on an edge");
        assert!(!s.can_split(None, 1, 6.0), "instant");
        assert_eq!(s.split(None, &[0, 1], 6.0), [3]);
        assert_eq!(spans(&s).first(), Some(&(4.0, 2.0, 0.0)));
        assert!(spans(&s).contains(&(6.0, 6.0, 2.0)));
        s.split(None, &[2], 20.0);
        let t: Vec<&TempoBlock> = s
            .main
            .blocks
            .iter()
            .filter_map(|b| match &b.kind {
                BlockKind::Tempo(t) => Some(t),
                _ => None,
            })
            .collect();
        assert_eq!(t.first().map(|t| t.points.last().map(|p| p.bpm)), Some(Some(80.0)));
        assert_eq!(t.get(1).map(|t| t.points.first().map(|p| p.bpm)), Some(Some(80.0)));
    }

    #[test]
    fn audio_splits_in_file_seconds() {
        let map = TempoMap::default();
        let a = AudioBlock {
            fade_in: Fade { len: 1.0, bend: 0.0 },
            fade_out: Fade { len: 1.0, bend: 0.0 },
            ..Default::default()
        };
        let s = song(vec![Block::new(0, 0.0, 8.0, BlockKind::Audio(a))]);
        let (left, right) = s.parts(&map, s.main.blocks.first().unwrap(), 4.0).unwrap();
        assert_eq!(right.offset, 2.0, "4 beats at 120 bpm");
        assert!(matches!(&left.kind, BlockKind::Audio(x) if x.fade_out.len == 0.0 && x.fade_in.len == 1.0));
        assert!(matches!(&right.kind, BlockKind::Audio(x) if x.fade_in.len == 0.0 && x.fade_out.len == 1.0));
    }

    #[test]
    fn deleting_a_range_clears_it_and_keeps_the_bars() {
        let mut s = song(vec![midi(0, 0.0, 16.0), flag(1, 6.0), midi(2, 7.0, 1.0), flag(1, 12.0)]);
        s.delete_range(None, 4.0, 8.0);
        assert_eq!(spans(&s), [(0.0, 4.0, 0.0), (8.0, 8.0, 8.0), (12.0, 0.0, 0.0)]);
    }

    #[test]
    fn deleting_time_pulls_the_rest_back_and_inserting_pushes_it() {
        let mut s = song(vec![midi(0, 0.0, 16.0), flag(1, 20.0)]);
        s.delete_time(None, 4.0, 8.0);
        assert_eq!(spans(&s), [(0.0, 4.0, 0.0), (4.0, 8.0, 8.0), (16.0, 0.0, 0.0)]);
        s.insert_time(None, 2.0, 4.0);
        assert_eq!(spans(&s), [(0.0, 2.0, 0.0), (6.0, 2.0, 2.0), (8.0, 8.0, 8.0), (20.0, 0.0, 0.0)]);
    }

    #[test]
    fn duplicating_time_repeats_it() {
        let mut s = song(vec![midi(0, 0.0, 8.0), flag(1, 8.0)]);
        s.duplicate_time(None, 0.0, 4.0);
        assert_eq!(spans(&s), [(0.0, 4.0, 0.0), (4.0, 4.0, 0.0), (8.0, 4.0, 4.0), (12.0, 0.0, 0.0)]);
    }

    #[test]
    fn paste_finds_room_on_the_lanes() {
        let mut s = song(vec![midi(0, 0.0, 8.0)]);
        let added = s.paste(None, &[midi(0, 0.0, 4.0)], 2.0, Some(0));
        let b = s.main.blocks.get(*added.first().unwrap()).unwrap();
        assert_eq!((b.at, b.row), (2.0, 1));
    }

    #[test]
    fn grouping_makes_a_scene_of_what_is_selected() {
        let mut s = song(vec![midi(1, 4.0, 4.0), flag(2, 6.0), flag(0, 0.0)]);
        let use_at = s.group(None, &[0, 1], "A").unwrap();
        assert_eq!(s.main.blocks.len(), 2);
        let b = s.main.blocks.get(use_at).unwrap();
        assert_eq!((b.at, b.row, s.block_len(b)), (4.0, 1, 4.0));
        let inner = s.scenes.get("A").unwrap();
        assert_eq!(inner.blocks.iter().map(|b| (b.at, b.row)).collect::<Vec<_>>(), [(0.0, 0), (2.0, 1)]);
        // Ungrouped, they are back, and what was below is pushed down.
        s.main.blocks.push(midi(2, 0.0, 4.0));
        let back = s.ungroup(None, use_at);
        assert_eq!(back.len(), 2);
        assert!(s.main.blocks.iter().any(|b| b.at == 4.0 && b.row == 1));
        assert!(s.main.blocks.iter().any(|b| b.at == 6.0 && b.row == 2));
        assert!(s.main.blocks.iter().any(|b| b.at == 0.0 && b.row == 3), "{:?}", s.main.blocks);
    }

    #[test]
    fn a_range_groups_cut_at_its_edges() {
        let mut s = song(vec![midi(0, 0.0, 16.0)]);
        let i = s.group_range(None, 4.0, 8.0, "A").unwrap();
        assert_eq!(s.block_len(s.main.blocks.get(i).unwrap()), 4.0);
        assert_eq!(s.main.blocks.len(), 3);
        assert_eq!(s.len(None), 16.0);
        assert_eq!(s.scenes.get("A").unwrap().blocks.first().unwrap().offset, 4.0);
    }

    #[test]
    fn a_looping_use_ungroups_into_what_it_plays() {
        let mut s = song(vec![Block::new(0, 8.0, 10.0, BlockKind::Scene("A".into()))]);
        let inner = vec![midi(0, 0.0, 2.0)];
        s.scenes.insert("A".into(), Timeline { length: Some(4.0), looped: true, blocks: inner, ..Default::default() });
        s.ungroup(None, 0);
        assert_eq!(spans(&s).iter().map(|x| x.0).collect::<Vec<_>>(), [8.0, 12.0, 16.0]);
    }

    #[test]
    fn scene_uses_rename_and_go_unique() {
        let mut s = song(vec![
            Block::new(0, 0.0, 0.0, BlockKind::Scene("A".into())),
            Block::new(0, 8.0, 0.0, BlockKind::Scene("A".into())),
        ]);
        s.scenes.insert("A".into(), Timeline { length: Some(8.0), ..Default::default() });
        assert_eq!(s.scene_starts("A"), [0.0, 8.0]);
        assert_eq!(s.make_unique(None, 1).as_deref(), Some("A 2"));
        assert_eq!(s.scene_starts("A"), [0.0]);
        s.rename_scene("A", "B").unwrap();
        assert_eq!(s.main.blocks.first().unwrap().kind, BlockKind::Scene("B".into()));
        assert!(s.rename_scene("B", "A 2").is_err());
        s.remove_scene("B");
        assert_eq!(s.main.blocks.len(), 1);
    }
}
