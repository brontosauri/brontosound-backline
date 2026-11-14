# Project format

A project is a folder ([concepts](../guide/concepts.md)). Each document is one pretty-printed JSON file named after the thing it
holds; renaming the file renames the thing. Clips (WAV, AIFF, FLAC, MP3, OGG, MIDI) can be
anywhere in the folder and are referenced by project-relative path. The app writes changes
within a second and picks up files edited outside it every two seconds. A file that fails to
parse is reported and never overwritten.

```text
project.json                     {"default_setlist": "Tonight", "patches": ["Stage Piano", "Juno Pad"]}
presets/<name>.json              Preset
songs/<song>/song.json           the song's main scene (Timeline)
songs/<song>/<scene>.scene.json  a scene (Timeline)
songs/<song>/...                 clips only that song plays
setlists/<name>.json             {"songs": ["Opening", "Night Drive"]}
surfaces/<name>.json             custom Surface
clips/...                        clips any song plays
```

Renaming a song moves the clips of its folder; duplicating it copies them. Deleting it leaves them
on disk, so undo finds them.

Missing fields take their defaults. Types: `crates/model/src`.

## Preset

```json
{
  "volume_db": 0.0, "mute": false, "surface": "Generic",
  "chain": [
    {"id": "synth", "plugin": "subtractive_synth", "params": {"cutoff": 1400.0}},
    {"id": "split", "layers": [
      {"name": "Low", "keys": [0, 59], "chain": [{"id": "piano", "preset": "Stage Piano"}]},
      {"name": "High", "keys": [60, 127], "volume_db": -3.0, "chain": [{"id": "mono", "plugin": "mono_synth"}]}
    ]},
    {"id": "reverb", "plugin": "plate_reverb", "bypass": true}
  ],
  "controls": [
    {"name": "Brightness", "element": "K1", "targets": [
      {"device": "synth", "param": "cutoff", "min": 300.0, "max": 8000.0, "curve": "exponential"}
    ]}
  ]
}
```

`patches` in `project.json` is the show order of the Patches strip; patches it leaves out follow
by name. `"drums": true` makes MIDI clips show one row per drum instead of piano keys.

A slot has an `id` (unique in the preset) and one of `plugin` (+ `params`, `state`), `layers`,
`preset` (a reference to another preset) or `chain` (a *patch block*: a copy of a patch's chain,
`name` saying which patch it was copied from). Param values are in the device's units (Hz, ms, dB...); `describe_device` (MCP) lists
them. `state` is an external plugin's opaque state, base64. Plugin ids: built-ins by name
(`mono_synth`), external ones as `clap:<id>`, `vst3:<class id>`, `au:<type>:<sub>:<maker>`,
Decent Sampler presets as `ds:<path>` and SFZ files as `sfz:<path>`, relative to the project or a library folder.

## Timeline (song and scene)

```json
{
  "rows": 4,
  "blocks": [
    {"row": 0, "at": 0.0, "tempo": {"points": [{"at": 0.0, "bpm": 96.0, "sig": [4, 4], "curve": "linear"}]}},
    {"row": 1, "at": 0.0, "preset": {"name": "Juno Pad", "input": "All", "output": "Master"}},
    {"row": 2, "at": 0.0, "len": 16.0, "midi": {"file": "clips/beat.mid", "patch": "808 Kit", "output": "Master", "transpose": 0, "loop": true}},
    {"row": 3, "at": 12.0, "len": 4.0, "off": true, "audio": {"file": "clips/riser.wav", "patch": "Limiter", "output": "Master", "gain_db": 0.0, "loop": false}},
    {"row": 1, "at": 16.0, "scene": "CHORUS"},
    {"row": 1, "at": 32.0, "len": 8.0, "offset": 8.0, "scene": "CHORUS"}
  ]
}
```

`at` and `len` are beats. Preset and tempo blocks compute their own length; a scene use has `len`
only when trimmed. `offset` is where a block starts inside what it plays: beats of a scene or MIDI
clip, seconds of an audio file (from its end when reversed). `"off": true` deactivates a block. A
clip without `patch` goes straight to `output`: an audio bus, or a MIDI output bus for notes and for
patches that end in MIDI. A preset block can add `"channel": 1..16`. A timeline can add `"length"`:
the least it lasts. A scene can add `"loop": true`: `length` is then the loop, and a use longer than it repeats it. `song.json` carries `"source"` when the song was copied from another folder (a
hash of that version: the same one opens the copy instead of copying again).

Optional clip fields, shown with their defaults off:

```json
{"audio": {"transpose": 2, "detune": -5, "reverse": true,
  "fade_in": {"len": 2.0, "bend": 0.5}, "fade_out": {"len": 4.0},
  "warp": {"on": true, "mode": "complex", "bpm": 96.0, "markers": [{"at": 20.0, "beat": 32.0}]}}}
{"midi": {"loop_len": 8.0}}
```

Fade lengths are beats; `bend` runs from −1 to 1. Warp modes: `beats`, `tones`, `complex`,
`repitch`. A marker pins second `at` of the file to `beat` from its start. Notes stay in the
`.mid` file.

Projects from before patches on clips have `audio-players/` and `midi-players/`. They turn into
patches as they load, and the folders go with the next save: the Default player's limiter becomes
the `Limiter` patch; a MIDI player with only an instrument becomes that patch.

## Surface

```json
{"elements": [{"id": "K1", "kind": "knob", "x": 0, "y": 0}, {"id": "F1", "kind": "fader", "x": 0, "y": 1}]}
```

Kinds: `knob`, `fader` (one cell wide, three tall), `button`, `pad`. Built-ins:
`crates/model/surfaces/`.

## Settings (per machine, not in the project)

`~/.config/brontosound-backline/settings.json` (macOS: `~/Library/Application Support/…`,
Windows: `%APPDATA%\…`; `BACKLINE_SETTINGS` overrides the path, empty disables it):

```json
{
  "audio": {"host": null, "output": null, "input": null, "sample_rate": null, "buffer": 256},
  "outputs": [{"name": "Master", "channels": [0, 1]}, {"name": "In-ear", "channels": [2]}],
  "audio_inputs": [{"name": "Mic", "channels": [0]}],
  "inputs": [{"name": "Keys", "sources": [{"port": "V61", "channel": 1}]}],
  "midi_outputs": [{"name": "MIDI Out", "port": "UM-ONE"}],
  "controllers": [{"port": "V61", "surface": "Generic", "map": {"K1": {"channel": 1, "number": 20}}}],
  "plugin_folders": [], "library_folders": [], "mcp_port": 7700
}
```

Channels here are 0-based; the UI shows them 1-based. Port names match by substring.
