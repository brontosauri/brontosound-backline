# Architecture

## Crates

| Crate | Role |
|---|---|
| `backline-model` | The document: types, JSON files, scenes, tempo map. No audio. |
| `backline-devices` | One registry for every device: our instruments and MIDI effects, Soundcraft's effects, external plugins. |
| `backline-engine` | Realtime engine: chains, sequencer, audio (cpal) and MIDI (midir) I/O. |
| `backline-app` | The app without UI: undo, autosave, file watching, health checks, demo project, MCP server. |
| `backline-ui` | The egui UI. `theme.rs` is the design system: colors, shapes, Archivo (`fonts/`, OFL). |
| `apps/backline` | Desktop binary and CLI (`mcp`, `demo`). |
| `apps/backline-web` | WebAssembly build. |

Each crate depends only on crates above it in this table. From Soundcraft (git dependency):
`soundcraft-dsp` (effects, the `Plugin` trait), `soundcraft-clap-host`, `-vst3-host`, `-au-host`,
`-audio-io` (audio files), `-midi` (MIDI files).

## Data flow

1. The UI (or MCP) edits `app.project` and calls `app.commit(label)`: undo snapshot, autosave
   timer, `engine.sync`.
2. `Engine::sync` resolves every preset and player into a spec (devices depth-first) and diffs it
   with the running one: changed values become parameter messages; a new or moved device
   rebuilds that instance only. Instances are built on the UI thread and moved to the audio
   thread.
3. Every preset is a live instance for its editor, plus one per input that preset blocks play it
   from, so a preset change on stage is instant and inputs never share notes, knobs or outputs.
   An instance processes only while it plays or rings out (a few seconds of tail), so idle
   instances cost nothing.
4. The song (with scenes expanded) becomes a list of timed items. The audio thread plays it:
   preset blocks switch what each input bus feeds, clips render into their player instances.

## Threads

- **UI**: owns `App` behind a mutex shared with the MCP HTTP thread.
- **Audio**: cpal callback running `Process` (`crates/engine/src/process.rs`). It receives
  messages through bounded channels, sends replaced objects back to be freed on the UI thread,
  publishes position and tempo through atomics, and the level at each meter tap (`meter.rs`: a tap after every
  slot, read by the UI with `Engine::levels`). No locks are waited on, no allocation in steady
  state. Without an audio device a timer thread runs it silently, so MIDI and the transport
  still work.
- **MIDI in**: midir callbacks push messages to the audio thread. **MIDI out**: a thread sends
  what MIDI players produce.
- **Decent Sampler disk** (`ds-disk`): loads sample heads and streams the rest into each
  voice's ring buffer; voices and the thread share only atomics. It also builds convolution
  engines, which the audio thread swaps in through a lock it never waits on.

## Plugins

Plugins load in-process through Soundcraft's hosts; a plugin that crashes takes the app down.
The UI's generic knobs work for every plugin. A plugin's own window:

| Format | Platforms | Own window |
|---|---|---|
| CLAP | Linux, macOS, Windows | floating windows; embedded-only editors on Windows |
| VST3 | Linux, macOS, Windows | macOS, Windows |
| AU | macOS | macOS |

Scanning loads every binary, so it runs on a background thread when asked for. On the web only
built-in devices exist and projects live in memory.
