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
- **Which windows count** (`src/wintrack.rs`): visible, not minimised, not
  shell windows. See-through overlays (click-through, or layered and always
  on top: screen recorders' frames such as ScreenToGif's, capture and
  annotation tools) are ignored: they neither hold snow nor hide it.
- **Ledges** (`src/core/ledges.rs`): the topmost 16 holders get a heightmap
  (64 samples, open ends: snow falls off the sides). Snow only lands where the
  top edge is open to the sky (`src/core/spans.rs`): not under another window
  and inside a monitor's work area. Steps with the bottom piles every 2 s and
  blends on the GPU between steps. A window that moves loses its snow, which
  crumbles off; minimised or closed, its ledge goes and the snow falls too.
  Resized from the left or right edge only, just the snow over the part that
  is gone falls, or a small band at the old edge when it grows; the rest
  stays put (`src/core/side_resize.rs`, port of GNOME's `sideResize.ts`). A
  window being dragged gets no new snow until it is let go. A window on
  another virtual desktop keeps its snow until it is back.
- **Crumbling** (`src/core/falls.rs`, `xs_falls` in `snow.hlsl`): port of the
  crumbling mode of GNOME's `ledge.frag.glsl`. The CPU keeps a frozen copy of
  the snow that let go and sends its age each frame for 1.6 s; the shader cuts
  it into cells that let go at random moments and drop as powder and chunks,
  with gravity, the wind and the window's own speed (measured 20 ms after the
  snow let go). Up to 32 falls per monitor at once, newest first (the
  small falls of a live resize join up when 50 ms apart or less); windows above the one it
  fell from hide it.
- **Dragging** (`src/core/drag.rs`): the overlay draws from the last window
  scan, and Windows shows a dragged window ahead of the overlay's frame (on
  the test PC ~40-70 ms: snow on the window below reached ~10 px into the
  dragged window's leading edge). So while a window is dragged it hides the
  snow under where it was scanned and 60 ms ahead at its current speed, plus
  3 px. (0.5.1 also drew at full frame rate, 0.5.2 also hid the last 0.1 s of
  its path: both worse.)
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
| `pile-window-crumble` | on | "Crumble when windows move" (off: the snow rides along with a moved window; Windows-only, GNOME's just drops it) |

Growth and melting are shared with the bottom pile, as in GNOME.

## Not ported yet

- Saving the snow on windows across restarts (GNOME keeps it for windows
  that are still there).
