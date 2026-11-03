# Decent Sampler instruments

Backline plays Decent Sampler presets itself: no plug-in, the same libraries on every platform.

## Use

Add the folder that holds your libraries in Settings (library folders). Its `.dspreset` files,
plain or inside `.dslibrary` archives and `.dsbundle` folders, are instruments in the browser:
drag one onto a patch. The preset's knobs, buttons and menus are the device's parameters.

The instrument plays samples only. A preset's effects (reverb, delay, filters, chorus...) are
left out, and so are controls that only drive them: add Backline's own effects to the chain.

## Ids

`ds:` plus the preset's path, relative to the project folder or a library folder:
`ds:Vibrid Piano/Jangle.dspreset`, `ds:Organ.dslibrary/Organ/Organ.dspreset`. Each machine finds
it in its own library folders, so projects travel. Letter case and `\` in sample paths are
forgiven, for presets made on other systems.

## Samples

The first 32768 frames of each sample stay in memory; the rest streams from disk while a note
plays (WAV, AIFF, FLAC; also from inside `.dslibrary` files when stored uncompressed). Looping
and short samples, compressed archive entries and other formats load whole. A 2.6 GB WAV
library uses about 120 MB, a 1.2 GB FLAC one about 200 MB.

## What it plays

Groups and samples with key, velocity and controller ranges; volume, pan, tuning, key tracking,
pitch bend; ADSR with curves; round robins (`round_robin`, `random`, `true_random`); attack,
release, first and legato triggers; loops with crossfades (attributes or the WAV `smpl` chunk);
sample start and end; tags, tag volumes and polyphony, choke groups; sustain pedal; bindings from
controls, MIDI controllers and key switches to volumes, tuning, pan, envelopes, velocity
tracking and group or tag on/off.

Not played: oscillators, modulators (LFOs, envelopes), glide, note sequences and the arpeggiator,
MPE, output buses, and the plug-in's own output limiter.

## Matching Decent Sampler

Measured against Decent Sampler 1.40.1 (Linux VST3), rendering the same presets: renders of
real libraries match within 0.3% in level (correlation above 0.999) below the plug-in's output
limiter. What it does:

| | |
|---|---|
| Level | Voices sum; output is 0.5 × 1.54 of the mix (its limiter's makeup below -10 dB). |
| Pan | Equal power, per channel: left × cos, right × sin of (pan + 100) / 200 × 90°. |
| Velocity | JUCE's MIDI-to-MPE value v (v × 128 / 16383 up to 64). Gain 1 - t + t·v (`ampVelTrack` t). Zones match ⌊127·v⌋: velocity 1 plays no zone starting at 1. |
| Volume | `0.5` is linear, `-6dB` decibels; multiplies across `<groups>`, `<group>`, `<sample>` and `modVolume`. Other attributes: the innermost wins. |
| Defaults | attack 0, sustain 1, release 0.5 s, root note 48 (not the file's), pitch bend ±2. |
| Envelope | Each stage ends on time. Curve c blends a line with E(x) = 0.918·(e^-4.697x − e^-4.697)/(1 − e^-4.697) + 0.082·(1 − x); attack defaults to -100, decay and release to 100. |
| Pitch | Linear interpolation. `tuning` in semitones; note names only in `rootNote`, C3 = 60. |
| Loops | Points from attributes or the file loop without `loopEnabled`; `loopEnd` and `end` inclusive. Crossfade fades the frames before the loop end into those before the loop start; equal power unless `linear`. |
| Round robin | One counter for every note-on; default length is the highest `seqPosition` in the instrument. |
| Release samples | Use the note-on's velocity; under the sustain pedal they wait for it to lift. |
| Controls | Their `value` is not applied at load. Bindings map the control's travel (`linear`, `table`) or pass it as is. |

To measure again, Decent Sampler's VST3 needs a host with more than 16 output buses (it has 17);
its state is the preset XML (`VC2!`, length, XML) with `_samplePath` set to the preset's folder.
