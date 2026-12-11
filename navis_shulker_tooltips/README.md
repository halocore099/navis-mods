# Navi's Shulker Tooltips

See what a shulker box holds right in its tooltip. Part of **Navi's Mods** for [Horizon](https://github.com/horizon-rust/horizon).

- **Always on, no key needed.** Hover a filled shulker box to see its contents inside the normal tooltip, drawn as a
  vanilla-style container panel (grey face, bevelled edges, sunken slots) tinted in the box's dye colour.
- **Merged view** by default: identical stacks are added up and sorted largest first, so a box of 27 stacks of
  cobblestone reads as one icon marked `1.7k`. **Hold Shift** for the box's real 9×3 slot layout.
- A setting shows the preview only while Shift is held instead (Alt+Shift for the slot layout), with a
  "Contains N stack(s)" line and key hints until then; another turns the box colour off.
- Replaces vanilla's "64 x Oak Log … and N more…" text list.

## Safety

- Client-side only; works on any server.
- Reads only the hovered stack's own `minecraft:container` component, which the server already sends.
- No network access, no files, no mixins: it uses the portable mod API only.
- It ships as a **native** `.hmod` (Rust source the launcher compiles on your computer against the Horizon build you
  play), so one release keeps working across Nightlies. A sandboxed WebAssembly build only loads on the exact Nightly
  its SDK came from.

## Build

```sh
cargo horizon-mod build
cargo horizon-mod check target/horizon-mod/navis_shulker_tooltips.hmod
```

## Licence

MIT. Original code written for Horizon. The panel style is inspired by [ShulkerBoxTooltip](https://github.com/MisterPeModder/ShulkerBoxTooltip) (MIT) by MisterPeModder; this mod copies no code, textures or text from it or any other mod, and is not affiliated with it.
