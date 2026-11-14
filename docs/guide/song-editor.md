# Song editor

Part of the [concepts](concepts.md).

The Songs section: a transport, scene tabs, a timeline and the editor of what's selected. Ableton's
gestures and keys, where it has them.

## Files

Songs open from Files: double-click or Enter. The page starts empty each session. Sections behave
like tabs: leaving one and coming back finds it as it was, Files too. Tab switches Songs and
Patches. Files selects what the timeline selects: one clip, scene or patch change.

A song in Files opens like a folder onto its scenes and the clips in its folder. Those clips are
the song's own: dragged into another song, they come in as a copy, after asking. Clips holds the
clips every song can play, such as count-ins and risers; Move to Clips puts a song's clip there. New
MIDI clips, unique copies and files dropped in from outside the project go into the song's folder.
A clip of the project no block plays is tagged Unused. Selected, a clip lists under Files where it
plays, the first three, then "more"; a click on one opens it there.

A song in a folder added to Files is read-only. Opening it copies it into the project with its
clips and the patches the project lacks. A patch with the same name and other content comes in as
"Rhodes 2". The same version opens the copy it already made.

## Selecting

| Do | To |
|---|---|
| Click, Ctrl+click, Shift+click | Select, add or remove, first to last on the lanes between |
| Drag on empty space | Selection rectangle |
| Drag a block | Move all that's selected. Alt: no snap. Ctrl or Shift: a copy |
| Drag a block's edge | Trim it; a scene use too, so it plays part of its scene, or repeats it if the scene loops |
| Right-click | Menu: of the selection, of that block, of the time selection, of the spot, marked with a line |
| Middle-drag | Scroll, on the timeline and in a MIDI clip |
| Click on the ruler | Playhead; ← → then move it a grid step |
| Drag on the ruler | Time selection over every lane; the playhead goes to its start |

On macOS, Cmd replaces Ctrl, and for dragging Cmd means no snap and Option a copy.

Each scene keeps its own zoom and scroll. With Play from Last start, stopping puts the playhead back
where play started. Duplicate and Paste scroll to what they added.

## Time selection

| Action | What happens |
|---|---|
| Delete | Blocks are cut at the edges and what's inside goes; the bars stay |
| Delete time | The bars go, what follows moves back |
| Insert silence | What follows moves later; blocks crossing the spot are cut |
| Duplicate time | A copy right after it; what follows moves later |
| Group to scene | It becomes a new scene, replaced by one use of it |

## Tempo

Two changes overlap when they share time: a curve from its first to its last point, an instant
change one beat. Touching is fine. The check runs on the whole song with scenes expanded, so it
counts changes you can't see.

- Dragging stops against another change; past it, it jumps free. Resizing stops right before it.
- Paste and Duplicate that would overlap don't happen.
- An overlap already in the files shows on both, and counts in Soundcheck. It plays as: the change
  that starts later takes over where it starts.

## Shortcuts

| Keys | Do |
|---|---|
| Tab | Songs, Patches |
| Ctrl+PageUp, Ctrl+PageDown | Tab before, tab after |
| Ctrl+Alt+B, Ctrl+F, Ctrl+Alt+3 | Files, search Files, block editor |
| Space, Shift+Space, Home | Play or stop, play on, to the start |
| Ctrl+L | Loop the time selection |
| Ctrl+X, C, V, Del | Cut, copy, paste, delete |
| Ctrl+D, Ctrl+Alt+D | Duplicate linked (a copy plays the same notes or scene), duplicate unique |
| Ctrl+A, Esc | Select all, clear |
| Ctrl+E | Split at the playhead, or the time selection's edges |
| Ctrl+G, Ctrl+Shift+G | Group to scene, ungroup |
| Ctrl+R, Enter | Rename a scene or clip, open a scene |
| 0 | Deactivate |
| Ctrl+Shift+M | Add an empty MIDI clip |
| ← → | Nudge by a grid step; the playhead after a click on the ruler, or with nothing selected |
| Ctrl+I | Insert silence |
| Ctrl+Shift+X, V, D, Del | Cut, paste, duplicate, delete time |
| Ctrl+1, Ctrl+2, Ctrl+3, Ctrl+4 | Narrower grid, wider grid, triplets, snap on or off |
| +, −, Z, X | Zoom in, out, to the selection, back |

In a MIDI clip: B draws, double-click adds or deletes a note, Alt+drag changes velocity, arrows move
notes (Shift+↑ ↓ an octave, Shift+← → length), Ctrl+U quantizes, Ctrl+Shift+U opens its settings.
Piano keys and drum names play while pressed. Clicking, adding or moving a note plays it, unless the
headphones are off.

The clip editor shows the whole clip and dims what the block doesn't play; a block picked anew
fills the width with what plays. Click its name to rename the file. On its ruler a click moves the
song's playhead, a drag selects time: Ctrl+X, C and Del act on what sounds in it, cutting notes at
its edges, and Ctrl+E splits the block there. Paste goes to the time selection, else the playhead
in the clip, else after the last note; copied notes stay copied as other clips open. Ctrl+wheel and
pinches zoom around the pointer.

A panel too low for a clip's editor scrolls.

## Clip tempo

An audio clip learns its tempo when it lands, and again on Detect. How strongly sound starts is
measured every 5 ms in three bands, then compared with itself at every beat length from 60 to 200
bpm; the length where it agrees over eight beats wins, leaning towards 120. A clip that is 1 to 32
bars at that tempo takes it from its length exactly. Without clear beats the length alone decides,
nearest the song's tempo; failing that, the song's tempo. 87 and 174 can't be told apart: ÷2 and ×2.

## Preview

A click on a clip in Files plays it: audio out of Master, MIDI through the patch it has in a song,
else the first instrument. The next click stops it, and so does starting the song. It doesn't start
while the song plays.

## Touch

| Mouse | Touch |
|---|---|
| Click, double-click | Tap, double-tap |
| Right-click | Long-press |
| Click a selected block | Tap it again: quick actions |
| Drag a block | Drag it if selected; else long-press, then drag |
| Ctrl+click, rectangle | Select on, then tap or drag; or hold one block and tap others |
| Drag an edge | Its grab handle |
| Wheel | One finger on empty space |
| Ctrl+wheel | Pinch, on the timeline and in a MIDI clip |

A trackpad pinch zooms on macOS and in the browser. On Linux the window toolkit (winit) doesn't
report one; Ctrl+wheel does the same.
