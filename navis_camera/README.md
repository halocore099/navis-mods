# Navi's Camera

Six camera tools for the client. Part of **Navi's Mods** for [Horizon](https://github.com/horizon-rust/horizon).

| Tool | Default key | What it does |
|---|---|---|
| Zoom | hold **C** | Zooms in (4× to start) and slows the mouse to match. Scroll while holding to zoom from 1.5× to 50×; it eases in and out. |
| Camera distance | hold **Left Alt** + scroll | In third person, moves the camera in or out, up to *Max camera distance* (8 blocks unless you raise it). |
| Detached camera | **V** | Freezes the camera where it is while you keep playing; press again to come back. **Off until you turn it on in the settings.** |
| Custom perspectives | **F6**, **F7** | Two cameras of your own around you: distance, height, side, turn and tilt sliders. Over the shoulder and a front portrait to start. Kept out of walls; scroll with the distance key to move them. F5 leaves them. |
| Cinematic camera | **F8** | The game's smooth turning, with its own mouse sensitivity slider. |
| Movement smoothing | (setting) | Eases the camera's position as you move, from 0 (off) to heavy. |
| Settings panel | **K** | A tab per tool over the running game, previewing each change live (below). |

## Settings panel

Press **K** in game for the camera's own panel: a vanilla-style window on the right of the screen with a tab per tool
(Zoom, Distance, View 1, View 2, Cinema). The game keeps running behind it and the camera previews the open tab, so
dragging a slider shows its effect at once: the Zoom tab zooms, the Distance tab switches to third person, the View
tabs show that perspective. **Peek** hides the panel to look at the result, **Reset tab** puts the tab back to its
defaults, and **Done**, Escape or K close it. Values are kept when you let go of a slider.

Every key can be changed under Options → Controls, and every setting is also in Mods → Navi's Camera → Config.
Values changed with the scroll wheel are kept there too.

## Multiplayer

A detached camera and a far third-person camera can see around corners, and some servers don't allow that. Both are
limited by default: the detached camera is off and cameras stay within 8 blocks. **Check a server's rules before
turning the detached camera on or raising *Max camera distance*.**

## Safety

- Client-side only. It moves the picture and changes how fast the mouse turns; where you stand, aim and which
  chunks load stay the game's.
- No network access, no files beyond its own settings, no mixins: it uses the portable mod API only.
- It ships as a **native** `.hmod` (Rust source the launcher compiles on your computer against the Horizon build you
  play), so one release keeps working across Nightlies.

## Build

```sh
cargo horizon-mod build
cargo horizon-mod check target/horizon-mod/navis_camera.hmod
```

## Licence

MIT. Original code and icon written for Horizon. The set of tools is inspired by
[Camera Utils](https://github.com/henkelmax/camera-utils) by henkelmax; this mod copies no code, textures or text from
it or any other mod, and is not affiliated with it.
