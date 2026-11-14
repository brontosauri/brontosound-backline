# Brontosound Backline

A live-performance rig for musicians: presets, songs, scenes, setlists, surfaces. Rust, egui,
desktop (Linux first) and web. The name lives in `crates/model/src/brand.rs`; rebranding means
editing that file.

## Writing (this matters)

**Be as concise as you can be.** Every extra word costs the reader time. Say the thing
once, then stop — no restating the task back, no summarising what the diff already shows,
no caveats nobody asked for. This applies to chat replies, commit messages, docs and this
file.

**Make complicated things simple, never simple things complicated.** There is no merit in
making a simple concept sound hard; that is what consultants without real skills do, and
everybody rightly hates it. Be an engineer: straightforward, simple, on point. Pick examples and
names that can't be confused with each other.

In-depth explanation goes in [docs/](docs/index.md), not in README or chat — and short there too.

Communication is short and explicit: no consultant or tech-bro slang; define the concepts you
mention. Don't bloat docs, don't bloat code: take the simplest path. If less code does the same,
cut the code.

## Docs ([index](docs/index.md))

- [docs/guide/concepts.md](docs/guide/concepts.md) — what presets, controls, surfaces, buses, blocks and scenes are.
- [docs/guide/song-editor.md](docs/guide/song-editor.md) — the Songs section: gestures, shortcuts, tempo rules, touch.
- [docs/guide/sharing.md](docs/guide/sharing.md) — the Live page on phones and tablets: this network, Brontosound, offline.
- [docs/reference/share.md](docs/reference/share.md) — how remotes reach Backline (mailbox, WebRTC) and the messages.
- [docs/reference/project-format.md](docs/reference/project-format.md) — the project folder, file by file.
- [docs/development/architecture.md](docs/development/architecture.md) — crates, threads, real-time rules, plugin hosting.
- [docs/reference/mcp.md](docs/reference/mcp.md) — the MCP server for AI agents.
- [docs/instruments/decent-sampler.md](docs/instruments/decent-sampler.md) — Decent Sampler presets: use, ids, what plays, how it matches.
- [docs/instruments/sfz.md](docs/instruments/sfz.md) — SFZ instruments (the ARIA engine): use, ids, locked libraries, what plays, how it matches.
- [docs/development/releasing.md](docs/development/releasing.md) — versions, the release command, licences.
- [docs/development/roadmap.md](docs/development/roadmap.md) — what is missing.

## Rules

- Live first: on stage the app must not crash, glitch or surprise. No `unwrap`/`expect`/`panic`
  outside tests (workspace lints deny them); no `unsafe`. Input from files, MIDI and agents is
  hostile: `get()` not `[i]`, clamp numbers.
- The audio thread (`crates/engine/src/process.rs`) never blocks and does not allocate in steady
  state. It talks to the UI only through bounded channels and atomics.
- Everything is a file: user data lives in the project folder as JSON an LLM can read and write.
  Machine-specific bindings (ports, channels) live in settings, never in the project.
- Nothing waits for a network: sharing ([docs/reference/share.md](docs/reference/share.md)) runs on
  its own threads, and only its hub thread locks the app, briefly.
- The UI is thin: pages edit `app.project`, then call `app.commit(label)`. Anything the UI can
  do, an agent can do through MCP.
- The UI explains nothing: no captions, hints or how-to text. If it needs explaining, the design
  failed; fix the design.
- Soundcraft (`github.com/storytold/soundcraft`, vendored unmodified in `vendor/soundcraft/`)
  provides DSP effects, plugin hosts, audio and MIDI file I/O. Prefer reusing it over writing our
  own. No git dependencies: a clone must build offline once crates.io deps are fetched.
- Licence: GPL-3.0-or-later. Dependencies must be GPL-3.0 compatible (MIT, Apache-2.0, BSD,
  MPL-2.0, ...).
- Commit messages are Conventional Commits (`feat(scope): ...`, `fix: ...`): releases are cut
  from them.

## Commands

```sh
cargo run --release -p backline                 # the app (last project, else the demo)
cargo run -p backline -- mcp PROJECT            # MCP over stdio, no window
cargo test --workspace                          # tests never touch your settings
cargo clippy --workspace --all-targets && cargo fmt --all
cargo check -p backline-web --target wasm32-unknown-unknown
cz bump                                         # release: version, CHANGELOG.md, commit, tag
cargo run -p backline-ui --example shot -- OUT_DIR home "instruments:Juno Pad:synth" "songs:Night Drive:VERSE:1,2"
```

The `shot` example renders pages offscreen to PNG: look at the result after UI changes.
`SHOT_SIZE=1166x806 SHOT_TOUCH=1` renders the tablet layout; `SHOT_CLICK=Share` clicks a label first;
`SHOT_LIGHT=1` renders light mode, `SHOT_FRAME=1` the desktop window frame.
Linux needs `libasound2-dev`, `pkg-config` and a C compiler (AWS-LC, the cryptography behind sharing).
