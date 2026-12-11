# Navi's Hotbar Keys

See which key picks each hotbar slot, right on the slot. Part of **Navi's Mods** for [Horizon](https://github.com/horizon-rust/horizon).

- Each hotbar slot shows the key its **Hotbar Slot** binding uses, as the game names it, shortened to fit:
  `1`, `M4` (mouse button 4), `LSH` (left Shift), `N7` (keypad 7).
- Short names use the game's own text; longer ones a crisp 3 × 5 pixel font, so every label stays inside its slot.
- Settings (Mods → Navi's Hotbar Keys → Config): label every slot or **only changed keys** (the ones not on 1 to 9),
  the **top-left or top-right** corner (the bottom corners stay free for the item count), and the label size.

## Safety

- Client-side only; works on any server.
- Reads only your own key bindings and draws on the HUD. Nothing that changes gameplay or input.
- No network access, no files, no mixins: it uses the portable mod API only.
- It ships as a **native** `.hmod` (Rust source the launcher compiles on your computer against the Horizon build you
  play), so one release keeps working across Nightlies.

## Build

```sh
cargo horizon-mod build
cargo horizon-mod check target/horizon-mod/navis_hotbar_keys.hmod
```

## Licence

MIT. Original code and pixel font written for Horizon. The idea of labelling hotbar slots with their keys is inspired by
[KeyOverlay](https://github.com/IseyitThe/KeyOverlay) by IseyitThe; this mod copies no code, textures or text from it or
any other mod, and is not affiliated with it.
