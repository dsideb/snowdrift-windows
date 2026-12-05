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
- **Ground**: the pile rests on the taskbar (the monitor's work area), re-read
  every 0.5 s, so moving the taskbar or switching auto-hide moves it.
- A paused monitor (fullscreen window, tray pause, battery) keeps its pile as
  it is: no growth, no melting. Piles carry over a monitor change when the
  monitor keeps its width; they start empty at each launch.

## Settings

New "Snow piles" group, saved under the GNOME key names:

| Key | Default | Settings window range |
|---|---|---|
| `pile-bottom` | on | checkbox |
| `pile-max-depth` | 48 px | 4–200 (file: 4–400) |
| `pile-growth` | 4× | 0–20 (file: 0–50) |
| `pile-melt-rate` | 1 px/min | 0–20 (file: 0–60) |
| `pile-erosion` | 2× | 0–10 |

`--stats` adds a line every 10 s: pile steps, uploads, the slowest step in µs
and each monitor's pile height.

## Not ported yet

- Spindrift (the snow streaming off crests in strong wind), drawn on the GPU in
  GNOME: next, as its own change.
- Saving piles across restarts.

## Checks

- `cargo test --lib`: heightmap and blending tests (37 in all).
- `cargo clippy --target x86_64-pc-windows-msvc --all-targets -D warnings`.
- Not yet run on the PC: the shader compiles at startup there, so the first run
  is also the shader check.
