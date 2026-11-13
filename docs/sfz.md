# SFZ instruments

Backline plays SFZ files itself, as Plogue Sforzando does. Sforzando's engine, ARIA, extends
SFZ 1 and 2; today's SFZ libraries are written for it, so ARIA is the reference, not the
specification.

## Use

Add the folder that holds your libraries in Settings (library folders). Its `.sfz` files show
under that folder in the browser's Files: click one to hear it, drag it onto a patch to play it.
A library with an ARIA bank file (`*.bank.xml`) shows the programs the bank lists, not the files
they include; the bank's `$sample_dir` and other defines apply.

The device's parameters are the MIDI controllers the file names (`label_ccN`), sets (`set_ccN`)
or listens to, 0 to 127, as on Sforzando's Controls page.

## Ids

`sfz:` plus the file's path, relative to the project folder or a library folder:
`sfz:jRhodes3d/jRhodes3d-st.sfz`. Letter case and `\` in paths are forgiven.

## Locked libraries

Libraries sold for Sforzando and ARIA Player can be encrypted. They show with a lock and do not
load: "Only unencrypted libraries can be loaded to the Brontosound sampler". A file is locked
when its text is not readable SFZ or when it plays `.audio` samples (ARIA's encrypted format).
Nothing is decrypted, and how ARIA decrypts was not studied.

## Samples

WAV, AIFF and FLAC stream from disk (the first 32768 frames stay in memory); looped and short
samples, other formats and files of an instrument with `hint_ram_based=1` load whole.

## What it plays

Headers `<control>`, `<global>`, `<master>`, `<group>`, `<region>`, `<curve>`; `#include`,
`#define`, comments. Key, velocity, controller, bend, aftertouch and chance ranges; key switches;
round robins (`seq_*`); `trigger` attack, release, release_key, first, legato; controller
triggers (`on_loccN`). Groups, `off_by`, `off_mode`, `off_time`, `polyphony`, `note_polyphony`,
`rt_decay`, `rt_dead`. `offset`, `end`, `delay`, loops (the file's or the region's;
`loop_continuous`, `loop_sustain`, `one_shot`). Tuning, key and velocity tracking, bend.
Volume, amplitude, pan (both laws), width, velocity curves, key, velocity and controller
crossfades. Two filters (`lpf_1p`, `hpf_1p`, `lpf`/`hpf` 2, 4, 6 pole, `bpf`, `brf`, `apf_1p`,
`peq`, `lsh`, `hsh`), three equalizer bands. Amplitude, filter and pitch envelopes with
velocity and controller modulation, `ampeg_dynamic`; SFZ 1 LFOs. Controller modulation (`_onccN`,
`_curveccN`, `_smoothccN`, `_stepccN`) of volume, amplitude, pan, width, tune, cutoff,
resonance, delay, offset, envelope times, LFO depth and rate; the extended controllers for
bend, aftertouch, velocity, key and chance. Sustain and sostenuto pedals. `*sine`, `*noise`,
`*saw`, `*square`, `*triangle`, `*silence`. Flex envelopes (`egN_*`) and SFZ 2 LFOs (`lfoN_*`)
on volume, amplitude, pan, pitch, cutoff and resonance. `count`, `direction=reverse`,
`offset_mode`, `sw_vel`, `delay_beats`, `lobpm`/`hibpm` (the host's tempo), `bitred` and `decim`
(moved by controllers, as in ARIA). `comb`, `pink` and `spl_2p` play as ARIA's stand-in for
filters it lacks, a band-pass.

Effects (`<effect>`): Plogue's Saturation (`com.Plogue.Saturation`, `.Basic`) and the MDA set
(`com.mda.` Detune, Limiter, Overdrive, RingMod, Delay, DubDelay, Ambience, Degrade, Combo,
Bandisto, Leslie, SubSynth, RezFilter, Dither). CC `param_offset + i` sets parameter `i`; these
controllers are device parameters too.

Not played: `<midi>` sections; the effects `com.Garritan.Ambience`, the Garritan convolvers and
`com.mda.DX10` (a synth), skipped like an unknown effect, as ARIA does: no library at hand uses
them. Sforzando's own reverb send (CC 91, into its Ambience) and its `.ariax` presets
(controller values and that send). `output`, Scala tunings. MIDI channels are not told apart
(`lochan`, `hichan`), as in Sforzando's single slot. `loop_crossfade`, `stop_beats`,
`sync_beats`, `egN_loop` and `lfoN_smooth` change nothing in ARIA, nor here.

## Matching Sforzando

Measured against Sforzando 1.982 (Linux, CLAP), rendering the same files and MIDI, 48 kHz,
512-frame blocks. Difference from Sforzando's output, relative to its level:

| | |
|---|---|
| jRhodes3d (velocity crossfades, pedal, width on the wheel) | −136 dB |
| Piano in 162, without its random alternates (880 regions, streamed FLAC, pedal layers) | −132 dB |
| sforzatron (controller-driven envelopes, filter, tune, pan, curves) | −134 dB |
| Virtuosity Drums basic kit (round robins, chokes, tuning and mic controllers) | −62 dB |
| Levels, pan, width, crossfades, envelopes, interpolation, loops, static filters, pedals, chokes | −120 dB or better |
| Amplitude and pitch LFO | −105 dB, −101 dB |
| Filter moved by an LFO, an envelope, a controller | −91 dB, −100 dB, −81 dB |
| Pitch envelope, bend, generators | −88 dB, −132 dB, −131 dB |
| Flex envelopes, SFZ 2 LFOs | −94 dB or better |
| `count`, `reverse`, tempo opcodes, `bitred`, `decim` | −115 dB or better |
| Saturation, every mode; sforzatron with its drive moving | −131 dB, −133 dB |
| MDA effects | −112 dB or better; Bandisto at its extremes −66 dB |

Not sample for sample: `*noise`, Dither's dither and RezFilter's sample-and-hold LFO are
random. Sforzando's RezFilter starts from uninitialised memory (Backline's from rest; −93 dB or
better from the same start) and at high resonance and maximum runs to infinity, where Backline
restarts it.

What it does, as ARIA does:

| | |
|---|---|
| Time | Events act on a multiple of 4 frames. Between events the engine works in segments of at most 256 frames: controllers, LFOs, pitch and filter envelopes take one value per segment (the one at its end). |
| Mix | Voices are 32-bit, the bus 64-bit. Gains glide in a straight line across a segment; width jumps. |
| Player | Sforzando's own volume, CC 7 at 100 by default, gain (cc/127)², unless the file uses CC 7. Its pan, CC 10, cos/sin with a 3.00 dB make-up (10^(3/20), not √2), only when the file uses neither controller. Both follow in 50 ms. |
| Velocity | (v/127)². `amp_veltrack` t: 1 − t + t·curve; negative t gives t·(1 − curve), inverted. |
| Pan | Left cos, right sin of (pan + 100)/200 · 90°. `balance` and `no_law`: full in the middle, the far side falling in a line. Width scales the side signal, before pan. |
| Envelope | Linear attack. Decay and release are exponentials aimed 90 dB down (shape −ln 10^4.5) that land on time; a decay to sustain s takes decay × (1 − s). Defaults: release 0.03 s, decay 0.004 s. A voice ends once its release is under 3.2·10⁻⁵ at the end of a segment. A stage reads its controllers when it starts. |
| Sample | 4-point Catmull-Rom whatever `sample_quality` says; at its own pitch a sample is copied. No band-limiting. |
| Filters | RBJ biquads, direct form II. α from a bandwidth of 1/(0.707·Q) octaves, Q = 10^(max(resonance, 0.5)/20); default resonance 1 dB. `peq` and `apf_1p` take `resonance` as octaves, shelves as slope. `lpf_1p`: pole (1 − 2f/sr)². Cutoff between 20 Hz and 0.39·sr. A new cutoff is reached in 15 ms, a step every 4 frames. |
| Curves | 0..6: x, 2x−1, 1−x, 1−2x, x², √x, √(1−x); the bipolar ones are 0 at both 63 and 64. `<curve>` points may leave 0..1. `_smoothccN` is a straight ramp of that many ms. |
| Crossfades | Power curves read a 128-point √ table at the nearest point (keys, velocities) or the next one up (controllers). |
| Polyphony | 64 voices. `note_polyphony` needs a `group`. A `*silence` region still turns groups off. |
| Effects | Last, on the output after the player's volume and pan, from the first block on. Their controllers act at the start of a block; at load only the file's `set_ccN` values reach them. Some MDA plug-ins keep 44.1 kHz settings until a parameter changes. |
| Quirks | Of two `sample=` in a header the first plays. `ampeg_start` does nothing. Unknown filter types are `lpf_2p`. |

To measure again: the reverse-engineering folder (outside this repository, see its `README.md`)
renders a MIDI script through the real Sforzando without a window, and
`cargo build --release -p backline-devices --example sampler_render` renders the same script
through Backline.
