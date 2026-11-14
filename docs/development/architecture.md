# Architecture

## Crates

| Crate | Role |
|---|---|
| `backline-model` | The document: types, JSON files, scenes, tempo map, timeline edits. No audio. |
| `backline-devices` | One registry for every device: our instruments and MIDI effects, the sampler, Soundcraft's effects, external plugins. |
| `backline-engine` | Realtime engine: chains, sequencer, audio (cpal) and MIDI (midir) I/O, note edits. |
| `backline-app` | The app without UI: undo, autosave, file watching, health checks, demo project, MCP server, sharing. |
| `backline-ui` | The egui UI. `theme.rs` is the design system: colors (dark and light, one function each), shapes, Archivo (`fonts/`, OFL). `window.rs` draws the desktop window's frame. |
| `apps/backline` | Desktop binary and CLI (`mcp`, `demo`). |
| `apps/backline-web` | WebAssembly build. |

Each crate depends only on crates above it in this table. From Soundcraft, vendored in
[vendor/soundcraft/](../../vendor/soundcraft/README.md): `soundcraft-dsp` (effects, the `Plugin`
trait), `soundcraft-clap-host`, `-vst3-host`, `-au-host`, `-audio-io` (audio files), `-midi` (MIDI
files).

## Sampler

`crates/devices/src/sampler/` plays sample libraries. One module per format, each faithful to its
reference player and holding everything that shapes its sound:

| Module | Format | Reference |
|---|---|---|
| `decent/` | Decent Sampler `.dspreset` | Decent Sampler 1.40 ([decent-sampler.md](../instruments/decent-sampler.md)) |
| `sfz/` | SFZ `.sfz` | Plogue Sforzando 1.982, the ARIA engine ([sfz.md](../instruments/sfz.md)) |

Engines share only what cannot change a sound: the registry (`mod.rs`: library folders, ids,
listing, parsed presets) and sample reading (`disk.rs`, `flac.rs`, `archive.rs`). A new format is
a new module plus its entries in `Format`.

## Data flow

1. The UI (or MCP) edits `app.project` and calls `app.commit(label)`: undo snapshot, autosave
   timer, `engine.sync`.
2. `Engine::sync` resolves every preset into a spec (devices depth-first) and diffs it
   with the running one: changed values become parameter messages; a new or moved device
   rebuilds that instance only. Instances are built on the UI thread and moved to the audio
   thread.
3. Every preset is a live instance for its editor, plus one per input that preset blocks play it
   from and one per output that clips play it to, so a preset change on stage is instant and inputs
   never share notes, knobs or outputs.
   An instance processes only while it plays or rings out (a few seconds of tail), so idle
   instances cost nothing.
4. The song (with scenes expanded) becomes a list of timed items. The audio thread plays it:
   preset blocks switch what each input bus feeds, clips render into their instances.

Timeline edits (`crates/model/src/edit.rs`) are pure functions on a `Song`: the UI and MCP run them
on a copy, which replaces the song unless a rule says no. Edited notes are part of the document
(`Project::notes`), so undo reaches them; save writes them to their `.mid` files.

Warp keeps pitch with overlapping grains read around the place the tempo asks for. It works from
the position alone, so it follows tempo curves and seeks, allocates nothing, and changes nothing
where the tempo is the file's own.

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
- **Sampler disk** (`sampler-disk`): loads sample heads and streams the rest into each
  voice's ring buffer; voices and the thread share only atomics. It also builds Decent Sampler's
  convolution engines, which the audio thread swaps in through a lock it never waits on.

- **Sharing** (`share`, when on; [share.md](../reference/share.md)): the hub thread sends remotes the
  show and the transport and runs their commands; it is the only one of these that locks `App`.
  Around it: the web server for this network (`share-lan`), two threads that talk to Brontosound
  (`share-link-pull`, `share-link-push`), and one for WebRTC (`share-rtc`) with a reader per network
  socket. They pass messages over channels, so a slow network holds up nothing else.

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

## Screens and fingers

`View::fit` says how the window lays out: narrow (under 1240 wide, an icon rail, Files over the page)
and touch (bigger targets, no hover). The timeline has one pointer state machine: a press turns into
a gesture once it moves or holds, so mouse and fingers differ only in which gesture it becomes. The
web build gets this today; iOS and Android still need packaging.
