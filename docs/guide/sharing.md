# Sharing the Live page

Band members open the Live page on a phone or tablet and drive it: play, pause, cue a song, jump to
a scene. No app to install: it is a web page, a *remote*.

Turn it on with **Share** on the Live page, or in Settings → Sharing. Backline shows an address, its
QR code and a PIN.

## Two ways in

| | Reaches | Needs | Remotes open |
|---|---|---|---|
| This network | Devices on the same network as this computer (a router, a phone's hotspot). | No internet. | `http://<this computer>:7707`, PIN |
| Brontosound | Devices that can open the band's Brontosound: anywhere, when it is on the internet. | Linking, and a way to that server. | `https://<band>/backline` |

Both work at once; Backline says under each address whom it is for. Click an address to copy it,
PIN included. Through Brontosound, band members sign in as usual; switch to **Anyone with the PIN**
to let others in.

To link: Settings → Brontosound, type the server's address, **Link**. The browser opens a page
there; sign in and confirm, checking that it shows the same code as Backline. One Backline is the
band's live one at a time: starting a second takes over, and the first says so and offers
**Take back**.

## What a remote shows

Next to the Silence button, how it reaches Backline:

- **Direct**: device to device. A few milliseconds.
- **Relay**: through Brontosound, when the devices cannot reach each other. Slower by the trip to
  the server and back; the number says how much.
- **Offline**: Backline is out of reach. The remote goes on following the song by itself from
  what it last received, and its buttons are off until it is back. If someone paused or jumped
  meanwhile, it finds out when it reconnects.

A jump made while playing waits for the next beat, bar or scene (**Snap to**), so a few
milliseconds of network never put it out of time.

## When the network fails

Backline plays on: nothing in it waits for a network. Remotes on this network do not need the
internet. Remotes that came through Brontosound keep their direct path if Brontosound goes away.
A tap that cannot be delivered now is dropped, never played late.

## Good to know

- On this network the page is plain HTTP: the PIN keeps strangers out, it is not encryption. On a
  network you do not trust, use Brontosound: everything on that way is encrypted.
- A firewall must let the port in (TCP, and UDP for the direct path of Brontosound remotes).
- Guest networks and some hotspots keep devices apart. Then only Brontosound works, relayed.
