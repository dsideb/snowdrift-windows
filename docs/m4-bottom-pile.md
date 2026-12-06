# Step 4a: snow piles at the screen bottom

Port of snowdrift-gnome's bottom pile (`src/core/heightmap.ts` and the pile
part of `src/shaders/snow.frag.glsl` and `src/shell/monitor.ts`).

## How it works

- **Heightmap** (`src/core/heightmap.rs`): 256 height samples per monitor,
  stepped every 2 s on the snow thread. Each step deposits snow (rate from the
  current snow settings × growth, tapering at the depth limit, with a dune
  pattern and jitter), lets the wind move loose surface snow downwind, erodes
  crests and windward slopes above 45 px/s of wind into the lee, limits slopes
  to about 35°, and melts. Unit-tested on Linux, same numbers as GNOME.
- **Blending** (`src/core/bottom_pile.rs`): the GPU gets two rows of heights,
  before and after the last step, and eases between them over the 2 s, so the
  pile never jumps. It is uploaded only when some sample moved 0.5 px or more:
  a few small uploads a minute, nothing per frame.
- **Drawing** (`src/shaders/snow.hlsl`): the same full-screen pass that draws
  the flakes draws the pile. Pixels above the tallest sample skip the pile
  code, so it costs nothing outside a thin band at the bottom. Flakes end where
  they reach the pile. Bluish-white body, a lit band under the surface, a 1 px
  soft edge measured across the slope.
- **Ground**: the pile rests on the bottom edge of the screen, behind the
  taskbar, which shows over it (Nicolas, 2026-12-05). A first version rested
  the pile on top of the taskbar (the work area): the taskbar's translucency
  then showed windows instead of snow, and with auto-hide the pile jumped
  instead of following the taskbar.
- **Stacking** (`src/stacking.rs`): the overlays and the taskbar are both
  topmost windows. Every 0.5 s the app checks the topmost z-order and, if an
  overlay is above a taskbar or the hidden-icons pop-up, moves the overlays
  right under the lowest of them. Ordinary windows stay under the falling
  snow.
- **Behind windows** (0.7.0, Nicolas 2026-12-05): windows and desktop icons
  go over the pile. The pile and its spindrift are drawn in their own window
  per monitor, the pile layer (`src/overlay.rs`): a click-through strip
  along the bottom edge, as tall as the deepest pile plus the highest haze.
  It is a child of the desktop's wallpaper window (`src/desktop.rs`: Progman
  is sent 0x052C to split the wallpaper from the icons, as wallpaper apps
  do), so it sits over the wallpaper, under the icons and every window, and
  stays with the desktop on Show desktop. If Explorer restarts the layers are
  rebuilt; where the desktop cannot be split they fall back to top-level
  windows kept right above the desktop (`stacking::keep_above_desktop`).
  Tried first and dropped: masking the pile with the scanned window
  rectangles (they lag a moving window and left a gap), then a top-level
  window above the desktop (over the icons, and hidden by Show desktop).
  The same shader draws both, picked by `u_pass`. The pile layer is redrawn
  only while the pile changes or eases in, or the spindrift blows. Flakes in
  the overlay still end where they reach the pile, except over windows,
  where they fall on in front.
- **Seams**: where two monitors meet with the same bottom edge, the piles
  run on: snow the wind blows past the edge lands on the next monitor's pile
  instead of drifting up against the edge (the GNOME wall ramp looked like an
  odd slant in the middle of the desk). Snow that was rolling along the
  surface lands on the neighbour's end; snow the wind had lifted stays in
  the air over the neighbour's pile, as if the two were one (0.9.5).
  Before each step, the slope limit also acts across the seam of two
  running monitors (`Heightmap::join`), so there is no hard drop there
  (Nicolas 2026-12-06); a paused monitor's pile stays as it is.
- **Natural drift shapes** (0.9.5, Nicolas 2026-12-06: the pile's ends made
  a flat shelf at the deepest-snow setting and a ruler-straight 27° slope).
  Snow blown against a screen edge now forms a drift that decays
  exponentially away from the edge, with a top that eases into the maximum
  instead of being cut flat, and a light smoothing where it meets the pile.
  Snow handed in from a neighbour thins out exponentially too. GNOME still
  has the straight ramp.
- **Floor** (`pile-min-depth`, Windows only): snow that is always there under
  the pile, so it can show above the taskbar from the start. The heightmap
  grows on top of it, up to the deepest-snow setting in all.
- **Maximised windows** (0.7.0, Nicolas 2026-12-05): a monitor whose front
  application window (always-on-top ones aside) is maximised or covers the
  whole monitor is paused like under a fullscreen window: its overlay is
  hidden and its frame loop stops. Checked on every window change, so it
  follows maximise and restore at once; the pause waits for snow crumbling
  off windows to finish falling. Maximised or minimised, a window's snow
  crumbles off (or, with crumbling off, just goes) and it comes back bare.
- A paused monitor (maximised or fullscreen window, tray pause, battery) keeps its pile as
  it is: no growth, no melting. Piles carry over a monitor change when the
  monitor keeps its width; they start empty at each launch.

## Settings

New "Snow piles" group, saved under the GNOME key names:

| Key | Default | Settings window range |
|---|---|---|
| `pile-bottom` | on | checkbox |
| `pile-max-depth` | 96 px (GNOME: 48; a Windows 10 taskbar covers 40) | 4–200 (file: 4–400) |
| `pile-min-depth` | 0 px | 0–200 (file: 0–400), never above the maximum |
| `pile-growth` | 4× | 0–20 (file: 0–50) |
| `pile-melt-rate` | 1 px/min | 0–20 (file: 0–60) |
| `pile-erosion` | 2× | 0–10 |
| `spindrift` | 1 (100 %) | 0–300 % |

`--stats` adds a line every 10 s: pile steps, uploads, the slowest step in µs
and each monitor's pile height.

## Spindrift

Port of GNOME's spindrift (`src/core/spindrift.rs`, `xs_spindrift` in the
shader): above 45 px/s of wind, bright streams of snow blow off the crests and
windward slopes, with a soft haze around them. The CPU only turns the wind
into four floats per frame (strength with inertia, two scrolling noise
offsets, height gain); the rest is drawn in the same pass, only in a band at
the bottom while it blows. It is added light, so it brightens and never hides
what is under it. One setting, `spindrift` (0–300 %, default 100 %); the
streams' and haze's look uses the GNOME schema defaults. The noise is in
desktop coordinates, so streams run on across monitors.

## Slopes

Windows port only (Nicolas, 2026-12-05: wind erosion left perfectly straight
slopes). The slope limit varies along the pile, between 65 % and 100 % of the
35° maximum: smoothly with the dune pattern, plus a little per sample. Slopes
still form but bend and step instead of ruling a straight line.

## Not ported yet

- Saving piles across restarts.

## Checks

- `cargo test --lib`: heightmap and blending tests (37 in all).
- `cargo clippy --target x86_64-pc-windows-msvc --all-targets -D warnings`.

## Results on the test PC (2026-12-05)

GTX 1070 Ti, i7-4770K, two 1920x1200 monitors at 59 Hz, release build.

**Pile test** (`--stats --pile-growth 50`, 75 s): the shader compiled, and a
wavy pile formed along the bottom of both monitors, resting on the taskbar.
It reached the 48 px cap within 10 s and held there. Each heightmap step took
at most 92 µs on the CPU. Uploads fell from 10 to 3 per 10 s once the pile
settled. Both monitors held 30 fps with no dropped frames (one in 75 s on one
monitor).

**Power** (`scripts/perf.ps1`, 30 s per phase, nvidia-smi):

| Phase | Process CPU % of one core | GPU W | GPU MHz | GPU load % |
|---|---|---|---|---|
| idle (no snow) | 0 | 19.0 | 767 | 2 |
| default (piles on) | 5.68 | 16.8 | 630 | 26 |
| no pile | 4.95 | 17.3 | 634 | 26 |
| empty (present only) | 4.53 | 15.8 | 630 | 17 |
| fast | 4.27 | 16.2 | 634 | 18 |
| divisor 3 | 3.44 | 16.5 | 630 | 19 |
| divisor 4 | 2.19 | 15.9 | 630 | 15 |
| render-scale 0.5 | 4.58 | 15.9 | 630 | 15 |
| fast + scale 0.5 + /3 | 3.18 | 23.8 | 882 | 6 |

Idle with nothing running, measured at the end: 12.7 W, 607 MHz.

- The pile costs no measurable GPU power: default and no pile are within
  noise of each other.
- The GPU now stays at its low clock (630 MHz) while snow runs, about 4 W
  above idle. The M1 finding (held at 1607 MHz, +25-30 W) did not repeat. It
  was most likely caused by other GPU work on the PC at the time.
- The cheaper settings save at most about 1 W, so the defaults stay as they
  are. The first and last phases (19 W idle, 23.8 W at 882 MHz with 6% load)
  look like the GPU clocking up for something else, not Snowdrift.
