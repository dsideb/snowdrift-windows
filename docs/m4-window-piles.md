# Step 4b: snow on window tops

Port of the lying part of snowdrift-gnome's window piles
(`src/shell/windowPiles.ts`, `src/core/spans.ts`, `src/shaders/ledge.frag.glsl`).

## How it works

- **Window tracking** (`src/wintrack.rs`): WinEvent hooks on the snow thread
  (foreground, move/size, minimise, create/destroy/show/hide/reorder,
  location change of top-level windows, cloak/uncloak) mark the window list
  out of date; the snow thread then enumerates the windows again, at most
  once a frame, plus once per pile step as a safety net. No polling while
  nothing changes. Frames come from DWM's extended frame bounds (without the
  invisible resize borders).
- **Which windows hold snow**: visible, not minimised, not cloaked, unowned
  (or app windows), not tool or no-activate windows, not maximised, at least
  120 x 60 px. Every visible window still hides the ones below it. The
  desktop and taskbars are ignored; Snowdrift's own settings window hides
  snow but holds none.
- **Ledges** (`src/core/ledges.rs`): the topmost 16 holders get a heightmap
  (64 samples, open ends: snow falls off the sides). Snow only lands where the
  top edge is open to the sky (`src/core/spans.rs`): not under another window
  and inside a monitor's work area. Steps with the bottom piles every 2 s and
  blends on the GPU between steps. A window that moves or changes width loses
  its snow; minimised or closed, its ledge goes. A window on another virtual
  desktop keeps its snow until it is back.
- **Drawing**: in the same pass as the flakes and the bottom pile. Each
  overlay gets the ledges over its monitor and up to 32 window rectangles,
  top first; a ledge pixel is dropped where a window stacked above the
  ledge's own window covers it. GNOME instead stacks one actor per ledge right
  above its window; here a single topmost overlay draws everything.

## Settings

| Key | Default | Settings window |
|---|---|---|
| `pile-windows` | on | "Snow piles up on top of windows" |
| `pile-window-max-depth` | 18 px | "Deepest on windows", 4–100 |
| `pile-window-erosion` | 2× | file only, 0–10 |

Growth and melting are shared with the bottom pile, as in GNOME.

## Not ported yet

- The snow crumbling off when a window moves, resizes, minimises or closes
  (GNOME's falling clumps); here it just goes. Next.
- Side resizes keeping the rest of the snow.
