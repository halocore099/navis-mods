# Navi's Mods

Client-side quality-of-life mods for [Horizon](https://github.com/horizon-rust/horizon), by Navitank.

| Mod | What it does | Kind |
|---|---|---|
| [Navi's Shulker Tooltips](navis_shulker_tooltips) | See inside shulker boxes in their tooltip: merged or slot view, tinted | sandboxed wasm |

Each folder is its own mod project with its own `horizon-mod.toml`. Build one with `cargo horizon-mod build --wasm`
from inside its folder. Releases are tagged `<mod id>-v<version>` and published to the
[Horizon mod registry](https://github.com/horizon-rust/horizon-mods).

All mods are MIT licensed, original code, and copy no code, assets or text from other mods.
