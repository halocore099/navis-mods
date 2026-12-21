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

A version that has no release yet is published when it reaches `main`: the [release workflow](.github/workflows/release.yml) builds each such mod (native when its `horizon-mod.toml` has a `[native]` table, else wasm), checks it, tags it `<mod id>-v<version>` and publishes `<mod id>-<version>.hmod` as a GitHub release, with its SHA-256 and the registry's `[[versions]]` record in the notes. Pushing a tag named `<mod id>-v<version>` (for example `navis_shulker_tooltips-v0.1.0`) still releases that mod; the tag's version must match the mod's `horizon-mod.toml`.

## Horizon updates

Horizon publishes a new Nightly every week. Most of them need nothing from these mods: they use only the mod API, and each package's `uses.json` lets the launcher build it for every Nightly where nothing it uses has changed.

The [`horizon-nightly` workflow](.github/workflows/horizon-nightly.yml) checks every mod each Monday with [`tools/horizon-nightly.mjs`](tools/horizon-nightly.mjs) (the mods are listed in [`horizon-nightly.json`](horizon-nightly.json)). When mods no longer fit the Nightly, or their `Cargo.lock` no longer agrees with the game's (Navi's Voice Chat uses the game's own audio crates, so its lock follows the game's), it opens one pull request that moves them there: pin, `=` pins of crates the game also uses, lock, patch version, built and checked packages. If a mod's code no longer compiles against the new build, the pull request is a draft with the compiler errors and the API changes behind them. Merging it publishes the new versions.

The same by hand, with Node 18 or newer and `cargo` and `cargo-horizon-mod` on `PATH`:

| Command | What it does |
|---|---|
| `node tools/horizon-nightly.mjs status` | Whether each mod fits the current Nightly and its lock agrees with the game's |
| `node tools/horizon-nightly.mjs update [--mod <id>]` | Moves the mods that need it to the Nightly |
| `node tools/horizon-nightly.mjs install [--mod <id>]` | Copies the built packages into Horizon's `horizon-native-mods` folder |

Once per repository: turn on Actions (a fork starts with scheduled workflows off) and, under Settings, Actions, General, allow GitHub Actions to create pull requests.
