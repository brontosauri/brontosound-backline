# Roadmap

Not done yet, roughly by value on stage:

- Hold/loop the current scene until cued (vamping), and jump to a scene from a surface.
- Keep sustained notes ringing across a preset change (now they are released).
- Warp: transient-aware grains (Beats) and a phase vocoder (Complex); today every mode that keeps
  pitch is overlapping grains of a different size.
- External MIDI-effect plugins (CLAP note effects).
- Running plugins out of process, so a crashing plugin cannot stop the show.
- Web: opening and saving projects (zip), Web MIDI. Today it plays the demo in memory.
- Decent Sampler: envelope modulators, glide, note sequences, the phaser, wavetable and FM
  oscillators.
- SFZ: `<effect>` sections (ARIA's effect plug-ins), flex envelopes and SFZ 2 LFOs, loop
  crossfades, tempo opcodes, the remaining generators, Scala tunings; a closer match of filters
  while their cutoff moves.
- Files: a preview level.
- Key ranges from the keyboard (Tab to an end, arrows); keys where two layers overlap in both colors.
- Packaging (AppImage, Flatpak, macOS, Windows installers, iOS, Android). Only Linux has been run
  so far; macOS and Windows build untested. The UI is ready for phones only in the Songs section,
  and not designed for them yet.
