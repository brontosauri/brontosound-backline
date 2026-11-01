# Brontosound Backline

The backline for musicians who play live: instrument presets, backing tracks, MIDI clips,
scenes and setlists, checked before the show and hands-off on stage.

- **Home**: a pre-show checklist. Controllers, audio interface, outputs, plugins and clips are
  checked against the setlist; when everything is green, go live.
- **Instruments**: presets are chains of instruments and effects, with layers and keyboard
  splits. Pick the few parameters that matter as *controls* and map them onto a virtual
  control surface.
- **Songs**: a timeline of blocks (preset changes, audio clips, MIDI clips, tempo, scenes).
  Scenes are reusable pieces of a song: edit a verse once, every verse follows.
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

[Concepts](docs/concepts.md) · [Project format](docs/project-format.md) ·
[Architecture](docs/architecture.md) · [MCP](docs/mcp.md) · [Roadmap](docs/roadmap.md)
