# Navi's Mods

Client-side quality-of-life mods for [Horizon](https://github.com/horizon-rust/horizon), by Navitank.

| Mod | What it does | Kind |
|---|---|---|
| [Navi's Shulker Tooltips](navis_shulker_tooltips) | See inside shulker boxes in their tooltip: merged or slot view, tinted | native (mod API only, no mixins) |
| [Navi's Hotbar Keys](navis_hotbar_keys) | The key bound to each hotbar slot, on the slot | native (mod API only, no mixins) |
| [Navi's Camera](navis_camera) | Zoom, camera distance, detached camera, custom perspectives, cinematic, smoothing | native (mod API only, no mixins) |
| [Navi's Voice Chat](navis_voice_chat) | Proximity voice chat that works with Simple Voice Chat servers | native (mod API only, no mixins) |

Each folder is its own mod project with its own `horizon-mod.toml`. Build one with `cargo horizon-mod build` (native)
or `cargo horizon-mod build --wasm` (wasm) from inside its folder. Releases are tagged `<mod id>-v<version>` and published to the
[Horizon mod registry](https://github.com/horizon-rust/horizon-mods).

All mods are MIT licensed, original code, and copy no code, assets or text from other mods.

## Releasing

Push a tag named `<mod id>-v<version>` (for example `navis_shulker_tooltips-v0.1.0`). The
[release workflow](.github/workflows/release.yml) builds that mod (native when its `horizon-mod.toml` has a `[native]` table, else wasm), checks it, and
publishes `<mod id>-<version>.hmod` as a GitHub release with its SHA-256 in the notes. The tag's version must match the
mod's `horizon-mod.toml`.
