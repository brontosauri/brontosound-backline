# Decent Sampler instruments

Backline plays Decent Sampler presets itself: no plug-in, the same libraries on every platform.

## Use

Add the folder that holds your libraries in Settings (library folders). Its `.dspreset` files,
plain or inside `.dslibrary` archives and `.dsbundle` folders, show under that folder in the
browser's Files: click one to hear it, drag it onto a patch to play it. The preset's knobs,
buttons and menus are the device's parameters.

A preset sounds as in Decent Sampler, effects included: libraries build their sound with them
(Helsinki's EQ and compressor, Vibrid's reverb, delay and auto-pan).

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
sample start and end; tags, tag volumes and polyphony, choke groups; sustain pedal.

Oscillators: `pluck1`, `sine`, `saw`, `square`, `triangle`, `white_noise`. Effects, on the
instrument and on groups: `lowpass`, `lowpass_4pl`, `lowpass_1pl`, `highpass`, `bandpass`,
`notch`, `peak`, `low_shelf`, `high_shelf`, `reverb`, `delay`, `chorus`, `gain`, `compressor`,
`wave_folder`, `wave_shaper`, `bit_crusher`, `convolution`. Global LFOs (`modBehavior="set"`).
Bindings from controls, MIDI controllers, key switches and LFOs to volumes, tuning, pan,
envelopes, velocity tracking, group and tag on/off, oscillator settings and effect settings
(including switching impulse responses).

Not played: envelope modulators, glide, note sequences and the arpeggiator, MPE, output buses,
the `phaser` effect, and wavetable, harmonic, formant and FM oscillators.

## Matching Decent Sampler

Measured against Decent Sampler 1.40.1 (Linux VST3), rendering the same presets: Helsinki's full
chain and Vibrid's layers match within 1% in level (correlation 0.98 to 0.999); the pluck
oscillator matches sample for sample. What it does:

| | |
|---|---|
| Signal path | Each voice is halved. Groups with effects run them, then their volume (for oscillators, before). The instrument runs its effects, then `<groups>` volume, then JUCE's limiter: 4:1 over -10 dB, 1000:1 over -3.75 dB, +3.75 dB, clipped at full scale. |
| Voices | 100; a note past them cuts the oldest, held or not. |
| Pan | Equal power, per channel: left × cos, right × sin of (pan + 100) / 200 × 90°. The instrument's pan (-1..1) adds to each voice's. |
| Velocity | JUCE's MIDI-to-MPE value v (v × 128 / 16383 up to 64). Gain 1 - t + t·v (`ampVelTrack` t). Zones match ⌊127·v⌋: velocity 1 plays no zone starting at 1. |
| Volume | `0.5` is linear, `-6dB` decibels; multiplies across `<groups>`, `<group>`, `<sample>` and `modVolume`. Other attributes: the innermost wins. |
| Defaults | attack 0, sustain 1, release 0.5 s (oscillators: 0), root note 48 (not the file's), pitch bend ±2. |
| Envelope | Each stage ends on time. Curve c blends a line with E(x) = 0.918·(e^-4.697x − e^-4.697)/(1 − e^-4.697) + 0.082·(1 − x); attack defaults to -100, decay and release to 100. |
| Pitch | Linear interpolation. `tuning` in semitones; note names only in `rootNote`, C3 = 60. |
| Loops | Points from attributes or the file loop without `loopEnabled`; `loopEnd` and `end` inclusive. Crossfade fades the frames before the loop end into those before the loop start; equal power unless `linear`. |
| Round robin | One counter for every note-on; default length is the highest `seqPosition` in the instrument. |
| Release samples | Use the note-on's velocity; under the sustain pedal they wait for it to lift. |
| Controls | A control acts once it is set: its `value` is not applied at load, so a preset whose knobs disagree with its XML plays the XML (Real Rotor Organ is silent until Drive or Dist moves). Bindings map the control's travel (`linear`, `table`) or pass it as is. |
| `pluck1` | A 4096-frame delay line of sr/f frames, read with cubic Lagrange interpolation, through g·(x + a·x₋₁)/(1 + a) with a = 0.05 + 0.95·damping and g = (0.93 + 0.0699·damping)^0.375, fed back × 0.9995. A note writes a 128-frame burst (1.5 periods at most): `pluckType` blends a triangle (0) with fading noise (1), scaled by velocity. |
| Waves | Unit sine, square and triangle; the saw falls from π/2 to -π/2. |
| LFOs | Restart at every note-on; their value, ±`modAmount`, drives bindings over -1..1. |
| Filters | RBJ biquads: low/high/band-pass take `resonance` (band-pass peaks at it), notch, peak and shelves take `q` (default 0.707) and a linear `gain`. `lowpass_4pl` is two-pole too; `lowpass_1pl` is y += (1 − e^(-2πf/sr))·(x − y). |
| Reverb | JUCE's Freeverb: dry × 1.002, wet × 1.5·`wetLevel`; `dryLevel` ignored; room 0.7 by default. An attribute present but unreadable (`damping=""`) is 0. |
| Delay | Left repeats `stereoOffset`/2 before `delayTime`, right as much after (default offset -0.02); `feedback` per repeat; dry at full level. |
| Chorus | Left reads 14.14 ms × (1 + depth·sin), right 10 ms × (1 − depth·sin) at 10/9 the rate; `mix` crossfades. |
| Compressor | Stereo-linked peak follower, time constants = `attack`/`release` ms; `inputGain` before, `outputGain` after, dB. |
| Distortion | Wave shaper: `outputLevel`·tanh(`drive`·x). Folder: `drive`·x reflected once off ±`threshold`, ÷ `drive`. Crusher: steps of 2^(1 − `bitDepth`), a new frame each `sampleRateReduction` frames. |
| Convolution | A quarter of the plain convolution, no latency, no normalizing; channels pair up (mono responses serve both). Other rates resample with JUCE's Lagrange interpolator, scaled by the rate ratio. |

To measure again, Decent Sampler's VST3 needs a host with more than 16 output buses (it has 17);
its state is the preset XML (`VC2!`, length, XML) with `_samplePath` set to the preset's folder.
