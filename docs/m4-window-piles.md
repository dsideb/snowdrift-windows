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
  stays put (`src/core/side_resize.rs`, port of GNOME's `sideResize.ts`).
  On a shrink the falling snow starts inside the window, under the new
  rounded end, with what that end gives up, so no gap shows between the
  snow left on top and the border (Windows only, since 0.6.2). A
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
- **Drawing** (`src/ledge_window.rs`, `src/shaders/ledge.hlsl`): each
  ledge has its own small click-through window (window width × deepest snow),
  stacked right above the window it lies on, as GNOME stacks an actor above
  each window. Windows above it then hide it exactly, in the same
  composition, with no lag when another window is dragged over it. It is
  owned by that window (0.9.1), so when the window comes to the front
  Windows raises the snow with it in the same frame (restacking it at the
  next snow frame showed the window bare for a couple of frames). An owner
  in another thread shares its input queue with the owned window's thread,
  so each snow window has a small thread of its own that only pumps
  messages, and the snow thread moves it with asynchronous calls only: a
  hung app holds up nothing but its own snow window. If Windows refuses the
  owner (an elevated app), the window has none. If a snow window can't be
  made at all, that one window stays bare and the others go on (0.9.2; up to
  0.9.1 the failure cleared every snow window each frame, so with Task
  Manager open all window snow flickered). The reason is logged.
  Windows also refuses to stack it right below an elevated app's window
  (Access denied); it then goes below the next window up (0.9.3). It is still
  re-stacked each frame if something came between, and redrawn only when its
  snow changes or eases in after a pile step. When its window moves, the
  window event hook moves it (snow riding along) or hides it (snow crumbling
  off) at once, not at the next frame.
- **System windows hold no snow** (0.9.7, Nicolas 2026-12-06: their snow
  crumbled only sometimes; better none than a flaky one). They still hide
  the snow behind them. `wintrack::is_system_window`: shell pop-ups that are a
  `Windows.UI.Core.CoreWindow` of their own (Start, search, Action Center,
  flyouts) and the task view / Alt+Tab frames; and windows of processes
  with a higher integrity level than snowdrift's (elevated apps such as
  Task Manager, Registry Editor, admin consoles) or whose level can't be
  read (protected processes), since Windows won't let a snow window be
  owned by or stacked under them. The rights check runs once per window.
- **Cloaked windows** (0.9.7): a cloaked window keeps its snow (another
  virtual desktop, or on its way there), except a Store app's frame
  (`ApplicationFrameWindow`) that no longer hosts its app (no
  `Windows.UI.Core.CoreWindow` child) and is not on another desktop
  (`IVirtualDesktopManager`): that one was closed, and its snow crumbles.
  Closing a Store app (Settings, Calculator) often only cloaks its frame, so
  up to 0.9.6 its snow crumbled only sometimes. The desktop check alone is
  not enough: a desktop switch cloaks the windows it takes away a moment
  before the new desktop counts as current, so quick switches read as
  closing (a 0.6 s wait wasn't enough either).
- **Virtual desktops** (0.9.7): a window on another desktop keeps its snow
  window, not just its snow. Windows cloaks an owned window with its owner
  and slides it with it in the desktop switch animation, so the snow leaves
  and comes back with its window (up to 0.9.6 the snow window was closed at
  the switch and made again on return: the window slid in bare and its snow
  showed a few frames later). If Windows hasn't cloaked it 0.5 s after its
  window, it is hidden instead. Unowned ones still close.
- **Overhang** (Windows only): the snow hangs over the window's top edge by
  up to 4 px (at most a third of the snow above) and past its left and right
  ends by up to 4 px (at most half the snow's height there), shaded
  underneath, both varying slowly (value noise over x and time, redrawn ten
  times a second). (Up to 0.5.5 the topmost
  overlay drew all ledges and hid them under rectangles from the last window
  scan; a dragged window is shown 40–70 ms ahead of such a scan, so snow
  showed over its edges.)
- **Falling snow** is still drawn by the topmost overlay, hidden under the
  windows above the one it fell from (rectangles from the last scan; a
  dragged window's area is extended 60 ms ahead, `src/core/drag.rs`).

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
