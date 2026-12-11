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
| Settings panel | **J** | Activation, a live microphone meter with the voice-activation threshold on it, microphone gain, voice volume, and the microphone and speaker devices. Not on a server, it runs a microphone test. |

- Nearby players' voices come from where they stand: left or right of you, fading with distance.
- Bottom left shows your voice state (on, talking, muted, deafened, connecting); top left shows who is talking.
- Every key is under Options → Controls; every setting is also in Mods → Navi's Voice Chat → Config.

## Network and privacy

On a server with Simple Voice Chat, the mod asks the server for voice chat over the game connection, then exchanges
encrypted voice (AES-128-GCM) with **that server's voice port** over UDP, as the server's secret says. Your microphone
is sent only while push to talk is held or, with voice activation, while you are louder than the threshold; never while
muted or deafened. It connects to nothing else. In single player and on servers without voice chat it sends nothing.

## How it works

- The voice protocol (versions 20 and 21) is implemented from its description; no code of Simple Voice Chat is used.
- Sound devices are opened with the same audio crate and version the game uses; Opus is
  [rusty-opus](https://crates.io/crates/rusty-opus), the pure-Rust codec the game's own lock carries. Nothing of the
  game is patched (no mixins), so the mod keeps working across Horizon builds.
- It ships as a **native** `.hmod` (Rust source the launcher compiles on your computer).

Not yet: groups (0.2), per-player volume, volume categories.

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
