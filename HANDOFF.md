# Handoff: Navi's Mods for Horizon

A briefing for a local Claude Code agent picking this work up from a cloud session. The local agent can do what the
cloud session couldn't: run the game, read its logs, push tags and make GitHub releases. If an MCP server for the
game or launcher is connected, use it to check things in the game directly instead of asking the user.

## Goal

The user (Navitank, GitHub `halocore099`, numeric id `25587727`) wants a line of polished client-side mods for
[Horizon](https://github.com/horizon-rust/horizon) (Minecraft Java 26.3 rewritten in Rust), branded **"Navi's …"**,
published to the registry [horizon-rust/horizon-mods](https://github.com/horizon-rust/horizon-mods). Planned:

1. **Navi's Shulker Tooltips**: built, released, **not yet working in game** (see "Open problem").
2. A minimap / world map in the style of Xaero's. Several already exist in the registry; the user says they are
   badly ported. Will probably need to be a **native** mod (persistent tile cache, waypoint files).
3. A voice chat client for the Simple Voice Chat protocol. One exists (`voice_chat` by JKearnsl); the user wants a
   better one. Must be **native** (UDP, microphone).
4. Others later.

Rules from the registry's `MOD-POLICY.md`: original code only, never another mod's name, code, textures or text;
credit any mod whose look or design is followed; no Mojang data; MIT licence. Features that change gameplay or
input are off by default, with a multiplayer warning on the mod's page.

## Repository: `halocore099/navis-mods`

```
README.md                          mod list and release instructions
.github/workflows/release.yml      builds and releases a mod when its tag is pushed
navis_shulker_tooltips/            the mod (its own Cargo project and horizon-mod.toml)
  src/lib.rs                       hooks, item part, drawing
  src/layout.rs                    pure layout maths + unit tests
  assets/navis_shulker_tooltips/lang/en_us.json
  icon.png                         original 256x256 pixel art
registry/navis_shulker_tooltips.toml + .png   the entry and icon for horizon-mods (not submitted yet)
docs/shulker_preview_mockup.png    mock-up of the intended panel look
```

### Build and check one mod

```bash
cd navis_shulker_tooltips
cargo horizon-mod build --wasm
cargo horizon-mod check target/horizon-mod/navis_shulker_tooltips.hmod
cargo test && cargo clippy --all-targets -- -D warnings
```

- Install the tool once, at the registry checker's revision:
  `cargo install --locked --git https://github.com/horizon-rust/horizon --rev 11cd4438f756aa5ed1fb90802dfde0cf7a9e38be cargo-horizon-mod`
- The SDK is pinned in `Cargo.toml` (`[package.metadata.horizon] sdk = "f1bb66f353cf67f2aa4665293fc75c8d91186fc7"`,
  Nightly 2026-11-22). The tool fetches it into `.horizon/sdk/` (gitignored). It needs Rust **1.99.1** with the
  `wasm32-unknown-unknown` target and `rust-src`; don't add a `rust-toolchain.toml`.
- `cargo test` / `clippy` need `.horizon/sdk/` to exist, so run one `cargo horizon-mod` command first.

### Release

A version without a release is published when it reaches `main`: the release workflow runs
`tools/horizon-nightly.mjs release`, which builds and checks each such mod, tags it `<mod id>-v<version>` and
publishes `<id>-<version>.hmod` with its SHA-256 and the registry's `[[versions]]` record in the release notes.
Pushing a tag `<mod id>-v<version>` (version must equal `horizon-mod.toml`'s) still releases that mod. A published
file never changes: bump the version for any change (`horizon-mod.toml` and `Cargo.toml`). CI's file hash differs
from a local build's, so the registry entry's `sha256` must be the **released** file's.

The weekly `horizon-nightly` workflow moves mods to a new Horizon Nightly only when one stops fitting it or its
`Cargo.lock` stops agreeing with the game's, and opens a pull request for that (see the README).

Releases so far: `navis_shulker_tooltips-v0.1.0` (sha256 `0b28e20b…3627ea`) and `-v0.1.1`
(sha256 `37c03008…d818b5`). The registry entry in `registry/` still names 0.1.0 and its hash: update its
`[[versions]]` to the release that finally works.

## Navi's Shulker Tooltips: design

- Sandboxed **WebAssembly** mod (`kind = "mod"`, `side = "client"`, `capabilities = ["registries"]`, which every mod
  declares). No native code, mixins, network or files.
- `register`: two settings (`show`: Always / Shift only; `color`: box colour / plain), an `ItemPart`
  (`#[mod_api::horizon_part]`) on all 17 shulker box items, and a log line
  `Navi's Shulker Tooltips loaded: previews for 17 shulker box items`.
- `render_tooltip_gather_components` (a `Hooks` method): for a shulker box, reads the stack's `minecraft:container`
  component, removes vanilla's "64 x Oak Log … and N more..." lines, and inserts a `TooltipElement::Image` with
  `TooltipImageSource::ItemPart(stack)` right under the name, plus a "Contains N stack(s)" line and key hints when
  no preview is shown.
- `ItemPart::tooltip_component_draw` draws the image: a vanilla-style container panel (black outline, bevels,
  `#C6C6C6` face, sunken 18px slots, 7px inset) tinted by the box's dye, then items with
  `gui_draw_item_with` (merged counts like `1.7k`).
- Look and keys follow [ShulkerBoxTooltip](https://github.com/MisterPeModder/ShulkerBoxTooltip) (MIT), which is
  credited in the README and registry entry. Differences: the preview is always on by default, and Shift shows
  the slot layout. Its "Shift only" setting matches ShulkerBoxTooltip (Shift merged, Alt+Shift full).

## Open problem: nothing shows in game

The user installed the mod. Hovering a shulker box shows only vanilla's tooltip ("Shulker Box / 64 x Oak Log /
64 x Oak Planks"): no panel, and vanilla's lines are not removed. That means **neither hook is running**, so the mod
is most likely not loaded or not enabled. Diagnose in this order:

1. **Is it on?** A mod copied in by hand is off until `horizon-mods.txt` (beside `options.txt`) has
   `mod.navis_shulker_tooltips:true`. The title screen's **Mods** screen shows each mod: off, loaded, or a red
   reason it could not load.
2. **One copy only** in the instance's `horizon-mods/` (0.1.1, not also 0.1.0).
3. **Game log**: look for the "loaded" line above, or a refusal naming `navis_shulker_tooltips`. A wasm mod is
   refused when a call it makes changed in the player's game build (it was built against Nightly 2026-11-22,
   `f1bb66f`). If refused, move the pin to the player's build with `cargo horizon-mod update --horizon <sha>` (or
   `nightly`), rebuild and release a new version.
4. **If it loads but still shows nothing**: compare with
   [Universal Viewer](https://github.com/Aiken1609/uni-viewer), a *native* mod that uses the same two hooks and
   works. If only native works, the mod can switch to native by adding to `horizon-mod.toml`:
   ```toml
   [native]
   game = "26.3"
   horizon = "<build sha>"
   mixins = "e59da9094f0c2fdda6c627fe9eff22dec6a906f0"
   ```
   and removing the `sdk` pin from `Cargo.toml` (see `horizon-mod-template`'s README). The registry entry's `kind`
   becomes `"native-mod"`, and the release workflow would need a native build path.

Verified in Horizon's source (rev `11cd443`): the survival inventory's tooltip goes through
`crates/horizon-client/src/game/blocks/stations/tooltip.rs` `draw_stack_tooltip_with`, which fires
`render_tooltip_gather_components`. Both hooks are marked `"wasm": true` in the SDK's `surface.json`. Vanilla's
container lines come from `crates/horizon-client/src/item_tooltip.rs` `container_lines` as plain text, not
translation keys.

If a game-driving tool is available: Horizon has `horizon-ctl` (see the horizon repo's `CLAUDE.md` and
`docs/horizon-ctl-commands.md`) for launching a world offscreen, sending keys and taking screenshots. Keep any game
run isolated (`HORIZON_HOME` and friends in a temp dir), as that file says.

## Submitting to the registry (after it works in game)

1. Update `registry/navis_shulker_tooltips.toml`: the working version's `[[versions]]` record (version, `published`
   date, `file`, `sha256` from the release, `changelog`).
2. Fork horizon-rust/horizon-mods; add it as `mods/navis_shulker_tooltips.toml` and the icon as
   `icons/navis_shulker_tooltips.png`.
3. Open the pull request with the release download link in its description:
   `https://github.com/halocore099/navis-mods/releases/download/navis_shulker_tooltips-v<version>/navis_shulker_tooltips-<version>.hmod`.
   Follow the registry's `.github/PULL_REQUEST_TEMPLATE.md`. The `stage` workflow fetches the file; a reviewer merges.

## Useful references

- Modding book: `horizon/docs/modding/src` (client hooks: `how-to/client/*.md`, especially `hud-drawing.md`,
  `client-effects.md`, `screens.md`).
- API source: inside `.horizon/sdk/api/crates/horizon-mod-vocab/` (`generated/mod_api_generated.rs` has every hook
  and event struct; `src/host/draw.rs` has `DrawContext`).
- Settings: `SettingSpec::choice(key, label, options, default).tooltip(..)`, read with `host.setting_choice(key)`.
- Text colour per part: set `text.style.color = Some("gold".into())` and give the element colour `u32::MAX`.
- Logging: the `log` crate (`log::info!`), already a dependency.

## Working notes

- Commit as `halocore099 <25587727+halocore099@users.noreply.github.com>`.
- Confirm with the user before pushing tags, making releases or opening pull requests on other repos.
- The cloud session could push branches but not tags or releases; that's why the release workflow exists. Locally,
  `gh release` works too, but keep using tags so CI builds the file.
