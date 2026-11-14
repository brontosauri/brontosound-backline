# Concepts

**Project**: a folder for one band: its presets, songs, setlists and clips ([files](../reference/project-format.md)).

**Device**: one processor in a chain. Three kinds, as in Ableton Live:

| Kind | Takes | Gives |
|---|---|---|
| Instrument | MIDI | audio |
| MIDI effect | MIDI | MIDI |
| Audio effect | audio | audio |

Built-in instruments: Mono Synth (three oscillators, ladder filter), 808 Kit (synthesized drum
machine on the General MIDI drum map), Stage Piano (additive piano), plus Soundcraft's
Subtractive Synth, Drum Synth and Sampler. Decent Sampler presets and SFZ files in your library folders play as
instruments too ([Decent Sampler](../instruments/decent-sampler.md), [SFZ](../instruments/sfz.md)). Built-in MIDI effects: Transpose, Velocity, Chord,
Arpeggiator. Audio effects come from Soundcraft (EQ, dynamics, reverbs, delays, modulation...).
External plugins: CLAP, VST3, Audio Units.

**Preset** (a *patch* in the app): a chain of devices with a volume, a mute and controls. A patch
that takes MIDI says whether its notes are piano keys or drums: MIDI clips show one or the other.
The chain decides what it takes and gives: MIDI to audio (with an instrument: a keyboard sound), MIDI
to MIDI (MIDI effects only, e.g. to play a hardware synth) or audio to audio (audio effects only,
e.g. a vocal chain on a mic input). Patch changes in songs pick where it plays from and to.
A device can only go where it gets what it takes; dropping an instrument on an instrument replaces it
or layers them. Everything dropped is a copy.
A chain slot can be:
- a device;
- a **rack**: layers that play in parallel. MIDI layers can have key ranges (a split);
- a **patch block**: a copy of another patch's chain, as one block;
- another **preset**, inlined by reference (no cycles).

A **meter** sits on every cable of a patch: on MIDI, the velocity of the last note and a light for
any message; on audio, left and right level from −60 to 0 dB, and at the output an over light.

**Library**: patch files outside `presets/`, anywhere in the project folder or in folders added
to Files, and sampler presets (Decent Sampler, SFZ). A click plays one; a double-click (or Enter) copies it into
the show and opens the copy, as does dragging it onto the patch strip. The library itself is
never changed.

**Control**: a knob the musician cares about, e.g. "Brightness". It drives one or more device
parameters, each with its own range and curve (linear, exponential, logarithmic, S).

**Surface**: a virtual control layout (knobs, faders, buttons, pads). A preset binds its
controls to elements of one surface. Built-ins: Generic, Akai MPK Mini, Alesis V61, Arturia
KeyLab 61, M-Audio Oxygen 49, Novation Launchkey 49. Elements named `play`, `stop`, `prev`,
`next` drive the transport and the setlist.

**Controller**: a physical MIDI device, mapped (in settings) onto a surface by MIDI learn. Map
each controller once per machine; every preset on that surface then works with it. The home
keyboard and the stage keyboard can both map onto Generic.

**Bus**: a name for hardware, defined per machine in settings. Output buses group interface
outputs (`Master` = 1+2, `In-ear` = 3). MIDI input buses group ports and channels (`Keys` = the
Alesis, channel 1). `All` means every MIDI input. Projects use names only, so they travel.

**Song**: a timeline of **blocks** on free rows (rows only let blocks overlap). Time is in beats
(quarter notes). Blocks:
- **Preset** (*patch change*): instant. Switches what one input bus plays, and sends it to an
  output bus (a MIDI output bus for a preset that ends in MIDI); other inputs keep theirs. Each
  input plays its own copy of the preset: two keyboards on the same preset share no notes, knobs
  or outputs, and a keyboard's knobs move only its own copy. Every patch change puts the knobs
  back at the preset's saved values.
- **Audio clip**, **MIDI clip**: a file played through one patch, or None, to an output. Chains
  of effects are built as patches. Clips can loop, and start anywhere in their file (*offset*).
  Audio clips fade, reverse, and shift pitch; warped, they follow the song's tempo. Notes live in
  the `.mid` file: clips sharing a file share its notes until one is made unique. A song's folder
  holds the clips only it plays; `clips/` those any song plays.
- **Tempo**: bpm and time signature. One point is an instant change, a flag; more points move the
  tempo along a curve, a block. Any lane, and inside scenes. A change holds until the next one;
  before the first, 120 bpm 4/4. Two changes may not share time ([rules](song-editor.md#tempo)).
- **Scene**: plays a scene. Trimmed, it plays part of it: what the scene set before that point
  (patch, tempo) still counts. Longer than the scene, it repeats it if the scene loops.

Any block can be deactivated: it stays on the timeline and doesn't play.

**Scene**: a named timeline inside a song, used as a block. Edit it once; every use follows. Like a
MIDI clip it can loop: each use has its own length, the loop's length is the scene's.
Scenes nest but cannot contain themselves; the song's main scene cannot be nested. Opening a
scene plays it alone, at the song's tempo where it is first used.

**Setlist**: songs in show order. The default one opens with the project. **Stage mode** plays
the setlist with big, simple controls. Clicking its song map moves the playhead there; while
playing, the move waits for the next beat, bar or scene (*snap*) so the band stays in time. Lock
makes the song map ignore clicks. Its sun or moon switches light and dark mode, as on every page.
