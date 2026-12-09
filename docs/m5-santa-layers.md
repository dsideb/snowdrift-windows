# Step 4c: Santa, and snow behind windows

> Historical plan. Since 0.12 the snow settings are per style (`classic-*`,
> `realistic-*`: `snow-placement`, `coverage`, ...) and `santa-front-snow`
> became `santa-snow-in-front` (0..1). The old keys are no longer read;
> see `src/core/settings.rs` for the current ones.

Port of snowdrift-gnome's Santa (`src/core/santa.ts`, [santa.md](https://github.com/dsideb/snowdrift-gnome/blob/main/docs/santa.md))
and of its snow placement (`snow-placement`, `layers-over-windows`,
[layers.md](https://github.com/dsideb/snowdrift-gnome/blob/main/docs/layers.md)).
Agreed with Nicolas on 2026-12-05: every GNOME setting and behaviour as is;
Santa flies behind windows and the front snow layer, in front of layers 2-4,
behind every snow pile; the default placement is `desktop`, as on GNOME.

## Where everything is drawn

Bottom to top, with no window shape guessed anywhere: each part sits in a
real window at its place in the z-order, and Windows hides what is covered.

| Layer | Window | What |
| --- | --- | --- |
| 1 | Wallpaper | |
| 2 | **Desktop layer** (`src/overlay.rs`), a child of the wallpaper window, under the icons | the snow layers that fall behind windows, Santa, the front layer (when it is behind windows), the bottom pile and its spindrift, in that order |
| 3 | Desktop icons | |
| 4 | Each app window, and right above it its window-top snow (`src/ledge_window.rs`) | |
| 5 | **Overlay**, topmost | the snow layers that fall in front of windows, the snow crumbling off windows |

- `snow-placement = desktop` (default): every snow layer is in the desktop
  layer, so the snow falls behind every window and desktop icon, and seems
  to land on window tops.
- `snow-placement = above-windows`: the front `layers-over-windows` layers
  (default 1) go in the overlay, in front of windows; the others stay behind.
- Santa is always in the desktop layer, under the front snow layer
  (`santa-front-snow`, default on; off: under no snow) and over the others.
  When the front layer is in the overlay it is over him anyway.
- Without falling snow behind windows and without Santa, the desktop layer
  shrinks back to the strip along the bottom that the pile needs.

The split is `src/core/layers.rs` (unit-tested), from GNOME's `frontMask()`
and `santaLayerMasks()`.

### Frames and power

The desktop layer covers the whole monitor when it draws falling snow or Santa.
One swap chain paces the frames (the snow thread waits on it): the desktop
layer while it has falling snow, else the overlay. The other one presents
without waiting, and only when it has something to show. So in the default
desktop placement the topmost overlay draws nothing and is not presented
while no snow crumbles off a window; in `above-windows` placement both
present every frame. GNOME's partial redraw of the uncovered desktop is not
needed: DWM only composes what shows. Nothing was measured yet.

## Santa

As on GNOME: a flight every 2.5-7.5 min at the default 5 min, at a random
height in the top 6-40 % of a monitor's work area, across every
side-by-side monitor whose work area holds that height, left to right or
mirrored, 1 to 1.5 times the sheet's 1x size (223 x 66 logical px), 90 px/s
at size 1 in calm air, sped up or slowed by the wind (`santa-wind`). Switching
him on sends him off within 3 s (handy for testing).

| Piece | Where |
| --- | --- |
| Flights, poses, timing | `src/core/santa.rs` (unit-tested) |
| Sprite sheet | `assets/santa-sleigh.png` (from snowdrift-gnome, 8 frames of 445 x 132 at 10 fps), embedded in the exe, decoded once with the `png` crate, premultiplied, uploaded as a mipmapped texture (`src/gpu.rs`) |
| Drawing | `xs_santa()` in `src/shaders/snow.hlsl`, in the desktop layer's pass: one texture lookup per pixel inside his rectangle, none elsewhere |
| Wiring | `App::step_santa()`, `App::santa_in()` in `src/app.rs` |

- He moves once a frame (on the first monitor drawn), on the snow's frames,
  so he never adds frames. Between flights nothing runs.
- A flight never starts over a paused monitor (maximised or fullscreen
  window). Under a window maximised during his flight he simply goes on
  behind it.
- The size and speed in px follow the scale of the monitor he starts on.
- `santa-monitors`: `all` or `primary` (GNOME also takes connector names).

## Settings

New keys in `settings.ini`, same names and defaults as GNOME:

| Key | Default |
| --- | --- |
| `snow-placement` | `desktop` (or `above-windows`) |
| `layers-over-windows` | `1` (0-4, `above-windows` only) |
| `santa-enabled` | `true` |
| `santa-interval` | `5` (minutes, 0.1-240) |
| `santa-speed` | `180` (px/s at size 2) |
| `santa-wind` | `0.25` |
| `santa-size-min`, `santa-size-max` | `1`, `1.5` |
| `santa-front-snow` | `true` |
| `santa-monitors` | `all` (or `primary`) |

`snow-layers` is read as `layers`, the Windows name.

The settings window now has two columns (Snow, Wind, Behaviour | Snow piles,
Santa): about 650 logical px tall instead of 720, so it fits a 768 px screen at
100 % scale (not at 125 %). Its sliders and drop-down lists carry their
label as their accessible name (`IAccPropServices::SetHwndPropStr`), for
screen readers. Not yet checked with Narrator.

## Not checked yet

0.8.1: switching the placement froze one monitor and made the other stutter.
The swap chain that does not pace the frames presented without ever being
waited on, so its waitable piled up signals; once it became the pacer its
monitor drew unpaced and starved the other one (the wait returns the first
signalled handle). Now that swap chain is waited on with a zero timeout
before each Present, and skips the frame when it has no room.

Written in the cloud: the Rust builds for Windows and passes clippy, and the
shader compiles with glslang's HLSL front end, but nothing has run on a PC yet.
To check on the PC:

1. Default settings: snow behind windows and icons; window tops still catch it.
2. Settings > Santa: switch him off and on: he flies within 3 s, behind
   windows, behind the nearest flakes and the pile, in front of the others.
3. Snow falls: "Front layers in front of windows", layers over windows 1-4.
4. Narrator on the settings window: each slider reads its label.
