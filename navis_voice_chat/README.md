# Navi's Voice Chat

Proximity voice chat for [Horizon](https://github.com/horizon-rust/horizon) that works with **Simple Voice Chat**
servers. Part of **Navi's Mods**. Join a server that runs Simple Voice Chat (2.6 or 2.7) and talk to the players
there, whether they use Simple Voice Chat or this mod.

| | Default key | |
|---|---|---|
| Push to talk | hold **Z** | Sends your voice while held. Switch to voice activation in the settings. |
| Whisper | (unbound) | Push to talk at whisper range. |
| Mute | **M** | Stops sending your voice. |
| Deafen | **N** | Voice off: you neither hear nor are heard. |
| Voice panel | **J** | Three tabs: **Voice**, **Players** and **Groups** (below). |

The panel's tabs:

- **Voice**: push to talk or voice activation, the noise filter, a live microphone meter with the voice-activation
  threshold on it, microphone gain, voice volume, and the microphone and speaker devices. Not on a server, it runs a
  microphone test.
- **Players**: everyone on the server's voice chat with their head, a volume slider (0 to 200 %) and a mute button.
  Your choices are kept for each player across servers and restarts.
- **Groups**: make a group (name, optional password, and type: *normal*, *open* or *isolated*) or join one; in a
  group, its members and a Leave button. Group members hear each other wherever they are.

Also:

- **Noise filter** (on by default): removes steady background noise (fans, keyboards, hum) from your microphone before
  it is sent, with [nnnoiseless](https://crates.io/crates/nnnoiseless), a Rust port of Xiph's RNNoise.
- Nearby players' voices come from where they stand: left or right of you, fading with distance.
- Bottom left shows your voice state (on, talking, muted, deafened, connecting); top left shows who is talking, each
  with their face.
- **Faces:** a player near you (loaded in your world) shows their real face, drawn by the game as it shows them,
  helmet included. Anyone farther away shows a plain face: on the Horizon build this targets a mod has no other way to a
  player's skin. *Real faces nearby* in the settings turns this off.
- Every key is under Options → Controls; every setting is also in Mods → Navi's Voice Chat → Config.

## Network and privacy

On a server with Simple Voice Chat, the mod asks the server for voice chat over the game connection, then exchanges
encrypted voice (AES-128-GCM) with **that server's voice port** over UDP, as the server's secret says. Your microphone
is sent only while push to talk is held or, with voice activation, while you are louder than the threshold; never while
muted or deafened. In single player and on servers without voice chat it sends nothing.

It connects to nothing else.

## How it works

- The voice protocol (versions 20 and 21) is implemented from its description; no code of Simple Voice Chat is used.
- Sound devices are opened with the same audio crate and version the game uses; Opus is
  [rusty-opus](https://crates.io/crates/rusty-opus), the pure-Rust codec the game's own lock carries. Nothing of the
  game is patched (no mixins), so the mod keeps working across Horizon builds.
- It ships as a **native** `.hmod` (Rust source the launcher compiles on your computer).

Not yet: volume categories (plugin sounds), recording.

## Build

```sh
cargo horizon-mod build
cargo horizon-mod check target/horizon-mod/navis_voice_chat.hmod
```

`Cargo.lock` must keep every crate the game also uses at the game's exact version (the launcher refuses a mod that
moves one): it was seeded from the game's own lock at `11cd443`.

## Licence

MIT. Original code and icon written for Horizon. Works with servers running
[Simple Voice Chat](https://github.com/henkelmax/simple-voice-chat) by henkelmax; this mod is not affiliated with it and
copies no code, textures or text from it.
