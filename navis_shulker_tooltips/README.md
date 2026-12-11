# Navi's Shulker Tooltips

See what a shulker box holds right in its tooltip. Part of **Navi's Mods** for [Horizon](https://github.com/horizon-rust/horizon).

- **Always on, no key needed.** Hover a filled shulker box to see a preview inside the normal tooltip. The game lays
  it out with the other lines, so it never covers the tooltip, other mods' lines or a server's lore.
- **Merged view** (default): identical stacks are added up and sorted largest first, so a box of 27 stacks of
  cobblestone reads as one icon marked `1.7k`.
- **Hold Shift** for the box's real slot layout. Settings can swap the two views, or show the preview only while Shift is held.
- **Tinted** in the box's dye colour, with a `used/27 slots · items` line under it.
- Replaces vanilla's short "Item x64 … and N more" list (a setting keeps it).

## Safety

- Client-side only; works on any server.
- Reads only the hovered stack's own `minecraft:container` component, which the server already sends.
- No network access, no files, no mixins. It ships as a **sandboxed WebAssembly** `.hmod`, so it runs without native-code access.

## Build

```sh
cargo horizon-mod build --wasm
cargo horizon-mod check target/horizon-mod/navis_shulker_tooltips.hmod
```

## Licence

MIT. Original code written for Horizon: it copies no code, textures or text from any other mod.
