# MCP server

The Model Context Protocol server lets an AI assistant work on the project ([concepts](../guide/concepts.md)).

```sh
# The running app: the assistant sees and drives what the musician sees.
claude mcp add --transport http brontosound-backline http://127.0.0.1:7700/mcp

# Headless, no window (add --audio to hear play_notes).
claude mcp add brontosound-backline -- backline mcp ~/Band
```

The HTTP endpoint listens on 127.0.0.1 only; the port and on/off switch are in Settings.

## Tools

| Tool | Does |
|---|---|
| `get_state` | Project overview, UI state (page, selection), transport, live presets, readiness. |
| `list_files` | Documents, clips, files that fail to parse. |
| `read_file` | A document's JSON, a MIDI clip's notes, or an audio clip's length and tempo. |
| `write_file` | Create or replace a document, or a MIDI clip's notes. Validated, applied live, saved. |
| `delete_file` | Delete a document. |
| `list_devices` | Built-in and scanned devices, and sampler presets (Decent Sampler, SFZ), by kind. |
| `describe_device` | Parameter ids, ranges, defaults, units, choices. |
| `set_param` | One parameter of one device, live. |
| `play_notes` | Play notes through a preset so the musician hears it. |
| `ui` | Navigate: page, preset, device, song, scene, blocks, time selection, loop, setlist, surface; stage snap and lock. |
| `edit_timeline` | What the song editor's menus do: split, delete a range, delete, insert or duplicate time, group, ungroup, make unique. |
| `import_song` | Copy a song from another folder with what it needs, and open it. |
| `transport` | play, stop, seek, jump at the next beat/bar/scene, cancel it, cue a song or scene. |
| `health` | The pre-show checklist with fixes. |
| `history` | Undo or redo. |
| `share` | [Sharing the Live page](../guide/sharing.md): on/off, PIN, Brontosound link; returns addresses and who is connected. |
| `scan_plugins` | Scan for installed plugins. |

Documents are the files of [project-format.md](project-format.md); edit them by reading, changing
and writing the whole JSON. Agents may also edit the files directly: the app reloads them.
