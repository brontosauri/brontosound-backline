# Brontosound Backline

The backline for musicians who play live: keyboard patches, backing tracks, MIDI clips,
scenes and setlists, checked before the show and hands-off on stage.

- **Soundcheck**: keyboards, audio interface, outputs, plug-ins and clips are checked against
  the setlist, with what to fix in plain words; then go live.
- **Patches**: chains of instruments and effects, with layers and keyboard splits. Pick the
  few settings that matter as *controls* and put them on a virtual control surface. Decent
  Sampler and SFZ libraries play natively.
- **Songs**: a timeline of blocks (patch changes, audio clips, MIDI clips, tempo, scenes), edited
  like in a DAW, by mouse or touch. Scenes are reusable pieces of a song: edit a verse once, every
  verse follows.
- **Stage mode**: big, readable, driven by Space, arrows, foot switches or surface buttons.
- **AI**: an MCP server lets an assistant read and edit the project and drive the app.

## Run

```sh
sudo apt install libasound2-dev pkg-config     # Linux
cargo run --release -p backline                # opens the demo project the first time
cargo run --release -p backline -- ~/Band      # a project folder
```

Web: `cd apps/backline-web && trunk serve --release`.

## Docs

[Index](docs/index.md) · [Concepts](docs/guide/concepts.md) · [Song editor](docs/guide/song-editor.md) · [Project format](docs/reference/project-format.md) ·
[Architecture](docs/development/architecture.md) · [MCP](docs/reference/mcp.md) · [Decent Sampler](docs/instruments/decent-sampler.md) · [SFZ](docs/instruments/sfz.md) ·
[Releasing](docs/development/releasing.md) · [Roadmap](docs/development/roadmap.md)

## License

GPL-3.0-or-later ([LICENSE](LICENSE)). [vendor/soundcraft/](vendor/soundcraft/README.md) is
Soundcraft's code, MIT OR Apache-2.0.
