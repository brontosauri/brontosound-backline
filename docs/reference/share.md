# Sharing: paths and messages

How a remote (the page of [sharing.md](../guide/sharing.md)) and Backline talk. Code:
`crates/app/src/share/`; the remote is one file, `remote.html`.

## Paths

A remote has up to two paths to Backline and uses them together.

| Path | What | When |
|---|---|---|
| Mailbox | HTTP requests to Backline's own web server (`lan.rs`), or to Brontosound, which passes them on (`link.rs`). | Always. |
| Direct | A WebRTC data channel between the two devices (`rtc.rs`). | Remotes that came through Brontosound, when the devices can reach each other. |

A Brontosound remote starts on the mailbox, so it works at once, and moves to the direct path when
that opens, a second or two later. Every second it pings each path and tells Backline which one
should carry the state. A command goes by every open path; Backline runs each `id` once. So a path
that just died costs neither a tap nor a wait.

### Why these

- **A page served by Brontosound (HTTPS) cannot call a device on the local network over HTTP**:
  browsers block it as mixed content. WebRTC is the one way from an HTTPS page straight to a
  device, and it is encrypted: both ends check each other's certificate fingerprint, which travels
  through Brontosound.
- **Same network**: the browser and Backline exchange their local addresses and connect over them.
  Going out to the public address and back in (hairpinning) is not something to count on: many
  routers drop it.
- **Different networks**: each side learns its public address from a STUN server and both send at
  once (hole punching). It fails when a router gives each destination another port (some mobile
  carriers, corporate networks) or when the network keeps its devices apart (guest Wi-Fi). Then
  the remote stays on the mailbox.
- **The mailbox is long polling**, not WebSocket or server-sent events: it needs nothing from the
  server or the proxies in front of it but plain requests, and each request has a time limit, so a
  dead connection is always noticed. Cost: after an answer, the next message waits for the next
  request, one round trip at most.
- **No TURN server**: Brontosound relaying the messages does the same job without another service
  to deploy.
- Chrome plans to put WebRTC under its local-network permission. Denied, the remote stays on the
  mailbox.

## Messages

JSON objects with a type `t`. The same on every path.

Remote to Backline:

| `t` | Fields | |
|---|---|---|
| `hello` | `me` | Asks for `hi`, `show` and `now`. `me` names the device, whatever id a mailbox gives it. |
| `ping` | `n`, `state` | Answered by `pong` on the same path. `state: true`: send the state by this path. |
| `do` | `id`, `cmd`, ... | A command: `play`, `pause`, `restart`, `cancel` (a waiting jump), `panic`, `cue` (`song`), `jump` (`beat`, `snap`: `off`, `beat`, `bar`, `scene`). Commands say what to reach, never "next" or "toggle", so running one twice changes nothing. |
| `rtc` | `sdp` | A WebRTC offer (mailbox only). |
| `ice` | `candidate` | An address the remote may be reached at. |

Backline to remote:

| `t` | Fields | |
|---|---|---|
| `hi` | `v`, `app`, `ice` | Protocol version; STUN servers for the direct path. |
| `show` | `n`, `project`, `setlist`, `songs`, `song`, `len`, `bars`, `times`, `scenes`, `patches`, `any` | The setlist and the song the transport plays. Sent when it changes. |
| `now` | `n`, `playing`, `beat`, `bpm`, `sig`, `secs`, `jump`, `live` | The transport. Sent when a remote's own guess would be wrong, and once a second. |
| `pong` | `n` | |
| `rtc` | `sdp` | The WebRTC answer, with Backline's addresses. |

`n` grows with every `show` and `now`: a remote drops one older than what it has, which happens
when two paths race.

In `show`: `songs` are `{name, secs, bpm, first, problem}`; `bars` are runs of equal bars
`[first beat, beats per bar, beat unit, bars, number of the first bar]`; `times` are the seconds at
which each bar starts, then at which the song ends; `scenes` are `[name, start, length]`;
`patches` are `[beat, input, patch]`. Beats are quarter notes. With `bars` and `times` a remote
moves the playhead itself between two `now`, and goes on when it hears nothing.

## Mailbox

The same at Backline (`/client?pin=…`) and at Brontosound (`/backline/client`, signed in or with the
PIN cookie).

| Request | Answer |
|---|---|
| `GET` | `{id, next, items}`: takes a seat. |
| `GET ?id=…&after=N` | `{next, items}`: the messages after number `N`. Waits up to 25 s for one. They are kept until a later request confirms them with a higher `after`. |
| `POST ?id=…` `{items}` | Messages for Backline. |

`items` are messages as JSON text. `403`: not allowed in; `410`: the seat is gone, take another;
`429`: too many wrong PINs.

## Brontosound

Linking: Backline makes up a request id, opens `/backline/link?request=<id>` in the browser, and
asks `POST /backline/host/link {request}` every 2 s (404 until the musician confirmed there, then
`{token}`, once). Both show the first six characters of the id as a code to compare.

Backline then signs in with `Authorization: Bearer <token>` and names this run of the app with
`instance`.

| Request to `/backline/host?instance=…` | |
|---|---|
| `PUT` `{public, pin, page}` | Announces: this Backline is the live one. Another one, and its remotes, are dropped. `page` is `remote.html`: Brontosound shows it in a sandboxed frame and never reads the messages. Answer: `{next, ice}`. |
| `GET &after=N` | `{next, items}` like a mailbox. Items: `{c, join: name}`, `{c, leave}`, `{c, m}` (remote `c` said `m`). |
| `POST` `{items: [{c, m}]}` | Messages for remotes. |

`404`: Brontosound has no live Backline (it restarted, or ours was away over 45 s): announce again.
`409`: another Backline took over: stop, until the musician takes back. `401`: unknown token.

Messages that cannot be sent now are dropped, on both sides; once the path is back the state is
sent afresh.
