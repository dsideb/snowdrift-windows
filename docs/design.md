# Snowdrift for Windows: design

A tour of how Snowdrift works, why it is built this way, and where each part
lives, for whoever extends it next. The last sections list what was tried and
dropped, so the same ground is not covered twice.

Snowdrift started as a Windows port of
[snowdrift-gnome](https://github.com/dsideb/snowdrift-gnome), a GNOME Shell
extension, and is now the leading version. It is a rewrite, not shared code:
much of `src/core` began as a file-by-file port of the GNOME code, and many
settings kept GNOME's key names and defaults. The two are no longer kept in
step. The GNOME extension is a backport that takes what GNOME Shell and
mutter allow, so a change here need not be mirrored there, and a module that
says "port of snowdrift-gnome's ..." only records where it came from.

## Principles

These came out of the work so far and hold everywhere:

1. **Never guess window shapes.** Anything that must look like it sits behind
   or on a window is drawn in a real window placed at the right spot in the
   z-order, so Windows (DWM) hides it exactly, in the same composition, with
   no lag. Masking snow with window rectangles from a scan always lags a
   moving window by a frame or more, and it shows.
2. **Power is the cost that matters.** The app runs all day. CPU time per frame
   and GPU milliseconds are tiny and noisy; what counts is whether the GPU
   stays at its idle clock. Draw at half the refresh rate by default, draw
   nothing that has not changed, and stop entirely when nothing shows.
3. **No per-flake state.** The falling snow is a closed-form function of
   time: the GPU derives every flake from its instance number; the CPU only
   keeps a few offsets per depth. Up to 262,144 flakes cost no CPU per flake.
4. **Pure logic in `src/core`, unit-tested on any OS.** No Windows calls
   there. The Windows modules wire it to the system and the GPU.
5. **Settings never break.** Reading the settings file never fails: unknown
   keys and bad values are ignored, everything is clamped, and a file from
   another version always loads.
6. **Standard controls, custom paint.** The settings window uses stock Win32
   controls for keyboard and screen-reader behaviour, and paints them to look
   like Windows 10.

## Code layout

| Path | What lives there |
| --- | --- |
| `src/main.rs` | Entry point: single instance, DPI awareness, the UI thread's message loop, the snow thread, logging |
| `src/app.rs` | The snow thread's state: settings applied live, wind, snow field, piles, window snow, Santa, pausing, the frame for each monitor, stats |
| `src/gpu.rs` | Direct3D 11 device, shader compilation, constant buffers, Santa's texture, flake shape tiles, the DirectComposition device |
| `src/overlay.rs` | Per monitor: the topmost overlay and the desktop layer, each a click-through window with a composition swap chain |
| `src/desktop.rs` | Finding the wallpaper window, to put the desktop layer between the wallpaper and the icons |
| `src/stacking.rs` | Keeping the overlays under the taskbars, and fallback desktop layers just above the desktop |
| `src/wintrack.rs` | WinEvent hooks and the list of windows on screen (frames, z-order, which hold snow, which fill a monitor) |
| `src/ledge_window.rs` | The small window that draws the snow lying on one app window, stacked right above it |
| `src/shaders/snow.hlsl` | Falling flakes, bottom pile, spindrift, Santa, snow crumbling off windows |
| `src/shaders/ledge.hlsl` | The snow lying on one window |
| `src/tray.rs` | Notification-area icon and menu |
| `src/crash.rs` | Crash reports: panic hook, fault handler, minidumps |
| `src/update.rs` | The daily check for a newer GitHub release (WinHTTP) |
| `src/store.rs` | The live settings shared between threads, `settings.ini`, the Run registry value |
| `src/piles_file.rs` | `piles.txt`: the piles kept between runs, and which saved window snow still applies |
| `src/settings_window.rs` | The settings window: tabs, rows, presets, custom draw, keyboard |
| `src/settings_window/uia.rs` | UI Automation providers so Narrator reads the custom controls correctly |
| `src/dropdown.rs` | The open list of a drop-down, drawn as Windows 10 Settings does |
| `src/ui_draw.rs` | Light and dark palettes, accent colour, GDI+ shapes, preset icons |
| `src/winicon.rs` | HICONs from the icon drawn in `core::icon` |
| `src/core/particles.rs` | Falling snow, both styles: camera, flake sizes, depth bins, sway, spawn history |
| `src/core/snowfield.rs` | Snow settings, style enum, Classic's look by depth, the snowfall that feeds the piles |
| `src/core/flake_shapes.rs` | Procedural outlines of big, sharp Realistic flakes |
| `src/core/layers.rs` | Which depths each window draws: in front of windows, behind them, over or under Santa |
| `src/core/wind.rs` | Wind: random process plus gusts |
| `src/core/update.rs` | Release versions, GitHub's answer, the update check's state |
| `src/core/heightmap.rs` | 1D snow pile physics: deposit, wind transport, erosion, slope limit, melt, seams |
| `src/core/bottom_pile.rs` | A monitor's pile as the GPU sees it, eased between steps |
| `src/core/spindrift.rs` | Wind to the four floats the spindrift shader needs |
| `src/core/ledges.rs` | Which windows get snow, and each one's pile |
| `src/core/pile_state.rs` | The saved piles and their text format, and the piles of displays that went away |
| `src/core/pause.rs` | Why the snow is paused, for the tray tooltip |
| `src/core/retry.rs` | When to try again after an error on the snow thread |
| `src/core/text_file.rs` | Reading a settings file in any encoding |
| `src/core/startup.rs` | Task Manager's choice for "Start with Windows" |
| `src/core/spans.rs` | Where a window's top edge is open to the sky |
| `src/core/side_resize.rs` | Snow on a window resized from one side |
| `src/core/falls.rs` | Snow crumbling off a window: timing and geometry |
| `src/core/drag.rs` | A dragged window's area as an occluder for the crumbling snow |
| `src/core/santa.rs` | Santa's sprite sheet and flights |
| `src/core/settings.rs` | The settings model, file format, presets, built-in presets |
| `src/core/frame_stats.rs`, `rng.rs`, `icon.rs` | Frame statistics, seeded random numbers, the app icon drawn in code |
| `assets/santa-sleigh.png` | Santa's sprite sheet (8 frames, 445 x 132), embedded in the exe |
| `installer/`, `scripts/` | Inno Setup script, packaging script, power measurement script |

## Threads and the frame loop

- **UI thread** (`main.rs`): the tray icon and the settings window. It only
  edits the settings (`store::update`).
- **Snow thread** (`main.rs: snow_thread`, `App`): owns the GPU, every snow
  window and the simulation. It sleeps in `MsgWaitForMultipleObjectsEx` on
  the swap chains' frame-latency waitables and its own message queue: no
  timer and no busy loop. The frame rate is the refresh rate divided by the
  "Frame rate" setting (default 2), set through `Present`'s sync interval.
  When a waitable signals, `App::frame(i)` draws monitor `i`. Between
  frames, `App::housekeeping` picks up changed settings, saves them 0.8 s
  after the last change, checks the pauses and stacking every 0.5 s and steps
  the piles every 2 s.
- **One small thread per window-snow window** (`ledge_window.rs`), which only
  pumps messages. See "Snow on windows" for why.

One wind and one snow field serve all monitors. Each monitor draws its part
of the shared field in desktop coordinates, so flakes, wind, spindrift and
Santa cross between monitors without a seam. Time steps are capped at 0.25 s
so a stall (sleep, pause) resumes smoothly. A lost GPU device is recreated.

## Windows and the z-order

Everything is drawn into click-through, never-activated windows with no
redirection bitmap (`WS_EX_NOREDIRECTIONBITMAP | LAYERED | TRANSPARENT |
NOACTIVATE`); each holds one DirectComposition visual with a flip-model swap
chain in premultiplied alpha, so DWM blends the snow over the desktop on the
GPU. Bottom to top:

| Z-order | Window | What it draws |
| --- | --- | --- |
| 1 | Wallpaper | |
| 2 | **Desktop layer**, one per monitor (`overlay.rs`, "pile layer" in the code) | falling snow that is behind windows, Santa, the snow in front of Santa, the bottom pile and spindrift |
| 3 | Desktop icons | |
| 4 | Each app window, with its **window-snow window** right above it (`ledge_window.rs`) | snow lying on that window |
| 5 | **Overlay**, one per monitor, topmost, under the taskbars | falling snow in front of windows, snow crumbling off windows |
| 6 | Taskbars and their pop-ups | |

- **The desktop layer** is a child of the wallpaper window. Sent the
  undocumented message `0x052C`, Explorer's Progman splits the wallpaper
  into a WorkerW of its own behind the icons, as wallpaper apps rely on
  (`desktop.rs`; on Windows 11 24H2 the WorkerW is a child of Progman). A
  child there shows over the wallpaper, under the icons and every window,
  and stays put on Show desktop. If Explorer restarts, the layers are
  rebuilt. If the desktop cannot be split, they fall back to top-level
  windows kept right above the desktop (`stacking::keep_above_desktop`);
  as Explorer may still be starting (just after a restart), a fallen-back
  layer tries to get into the desktop again every 3 s for two minutes. The
  layer covers the whole monitor while it has falling snow or Santa, and
  shrinks to a strip along the bottom for the pile otherwise.
- **The overlay** and the taskbar are both topmost; Windows reorders topmost
  windows as they activate, so every 0.5 s `stacking::keep_below_taskbar`
  moves the overlays right under the lowest taskbar window if needed. The
  pile rests on the screen's bottom edge behind the taskbar.
- **Frame pacing.** One swap chain per monitor paces the frames: the desktop
  layer's while it draws falling snow, else the overlay's. The other one
  presents only when it has something new, and is waited on with a zero
  timeout before each `Present` (a waitable presented but never waited on
  piles up signals and later runs its monitor unpaced, starving the others).
  Never skip `Present` after a waitable signalled: it then never signals
  again.

## Falling snow

`core::particles` and `xs_flake`, `cs_flakes`, `vs_flake` / `ps_particle`
in `snow.hlsl`. Both styles are instanced quads, one per flake, with no
vertex data. The GPU hashes the instance number into the flake's size,
depth, position and sway phase (`xs_flake`). Each draw first runs a compute
pass that places every flake once and appends the ones on this window to a
buffer; the vertex shader then draws only those, 4 vertices each, with the
count taken from the buffer (`DrawInstancedIndirect`). Without feature level
11, `vs_particle` places each flake again for each of its 6 vertices, for
every flake of the whole desktop on every monitor. The CPU keeps 96
depth bins; per bin it sends how far the snow at that depth has drifted and fallen (wrapped to a repeating area 128 px larger
than the desktop on every side), its screen velocity and, for Classic, its
diameter and opacity. All flakes in a bin move together; per-flake sway and
wander are closed-form functions of time added in the shader.

- **Amount.** The amount setting maps to a snowfall in mm/h of water (light
  0.45, moderate 1.2, heavy 3.2), then to flakes per m³ through measured
  snowflake mass and fall speed by type (aggregates, rimed, dendrites,
  graupel; `HABITS`), then to flakes per million screen px, capped by a
  budget. Classic draws `CLASSIC_SHARE` of Realistic's count: Realistic's
  includes many faint, far flakes; Classic's are all solid.
- **Spawn history.** A ring of 2048 slots of 0.1 s records the amount that
  entered at the top. A flake's age is its height in the area over its bin's
  fall speed at 100 %, so a change of amount only affects new snow (what is
  falling stays until it leaves), and a change of fall speed does not
  shuffle flakes in and out. At startup the screen is empty and the snow
  falls in from the top with a ragged front (`FALL_BAND`); window snow waits
  until the first snow has reached the bottom of the screens.
- **Classic**: solid round dots, 2 to 7 px, fainter and slower with depth
  (28 to 85 px/s, GNOME's layer values made continuous). Each sways at its
  own slow pace with a harmonic, its fall pulsing slightly, and takes up wind
  changes with a short lag (`SWAY_*`, `WIND_FOLLOW`). The Sway setting
  scales the sway.
- **Realistic**: a camera 65 cm from a 96 dpi screen looking into a volume of
  snow. Flakes are uniform in volume out to where they would be smaller than
  the smallest drawn size; image size is focal × size / depth; a thin lens
  focused at 3 m blurs near and far flakes (circle of confusion); each flake
  smears into a streak over the exposure; and a flake keeps its light as it
  spreads, so small and blurred flakes are faint. Near flakes are thinned so
  big ones are rare, far ones lose light to fog, and flakes drift in eddies.
  Big, sharp, slow flakes draw a procedural lacy outline
  (`core::flake_shapes`: 32 tiles of 128 px with mips, made at startup) and
  blurred ones a soft uneven spot. All constants are at the top of
  `particles.rs`, with what each one was tuned against.
- **Depth split** (`core::layers`). Every flake has a depth from 0 (far) to 1
  (near). "Snow falls: In front of windows" draws the nearest "Amount of
  coverage" of the depth in the overlay and the rest in the desktop layer.
  The desktop layer draws its depths in two ranges, under and over Santa
  ("Snow in front of Santa"), so moving either split costs nothing.
- **Opacity** multiplies the falling flakes only, not piles or window snow.

## Wind

`core::wind`, a port of GNOME's: an Ornstein-Uhlenbeck process wandering
around a slowly drifting prevailing direction, plus Poisson-timed gusts with
a sin² envelope, mostly blowing the same way. `advance_to` takes absolute
time, so any monitor's frame can step it. The result is px/s for the nearest
Classic flakes; each depth and style scales it.

## Bottom pile and spindrift

- **Heightmap** (`core::heightmap`, port of GNOME's): 256 samples per
  monitor, stepped every 2 s on the snow thread. Each step deposits snow
  (from the snowfall, through `pile_layers` so both styles grow piles at the
  same pace) over a dune pattern with jitter; the wind moves loose surface
  snow downwind and, above 45 px/s, erodes crests and windward slopes into the
  lee; a sand-pile slope limit keeps it under about 35°; and it melts.
  Windows-only refinements: the slope limit varies along the pile (65-100 %
  of the maximum) so slopes bend instead of ruling straight lines; a
  display whose scale, resolution or orientation changes keeps its pile,
  stretched to the new width (same samples, heights in logical px); snow
  blown against a screen edge forms a drift that decays exponentially from
  the edge with a rounded top; and a step never allocates.
- **Seams.** Where two monitors meet with the same bottom edge, snow blown
  past the edge lands on the neighbour's pile (rolling snow at its end,
  airborne snow over it), and the slope limit acts across the seam
  (`Heightmap::join`), so the two piles read as one.
- **Floor** (`pile-min-depth`, Windows only): snow always there under the
  pile, so it shows above the taskbar from the start.
- **Blending** (`core::bottom_pile`): the GPU gets the heights before and
  after the last step and eases between them over 2 s. Heights are uploaded
  only when a sample moved 0.5 px or more: a few small uploads a minute.
- **Drawing**: the same pass that draws Santa (`ps_main`) draws the pile in
  the desktop layer. Each window is cleared first and `ps_main` runs only
  inside scissor rectangles: the strip from the tallest sample (plus the
  spindrift's height) down, Santa's rectangle, and in the overlay the whole
  window while snow crumbles (`gpu::main_regions`). The overlay's flakes end where they reach the pile, except over
  windows.
- **Spindrift** (`core::spindrift`, port of GNOME's): above 45 px/s of wind,
  bright streams and a haze blow off crests and windward slopes. The CPU
  turns the wind into four floats a frame (strength with inertia, two
  scrolling noise offsets, height gain); the shader draws it as added light
  in a band at the bottom, with noise in desktop coordinates so it runs on
  across monitors.
- A paused monitor's pile stays as it is. A display that goes away
  (unplugged, asleep, taken out of "Snow on") leaves its pile in
  `App::kept_piles`, by display number, and gets that one back when it
  returns, stretched if its width changed. A display never takes another
  one's pile. Piles are also kept between runs (see "Piles across restarts").

## Snow on windows

- **Window tracking** (`wintrack.rs`). WinEvent hooks on the snow thread
  (foreground, move/size, minimise, show/hide, create/destroy, reorder,
  location change, cloak/uncloak) mark the window list dirty; the snow thread
  enumerates windows again at most once a frame, plus once per pile step.
  Frames come from DWM's extended frame bounds. Windows that do not count:
  invisible, minimised, shell windows, and see-through overlays
  (click-through, or layered and always on top: screen recorder frames,
  annotation tools), which neither hold nor hide snow.
- **Which windows hold snow**: visible, not minimised, not maximised, not
  cloaked on this desktop, unowned or app windows, not tool or no-activate
  windows, at least 120 x 60 px, and not system windows: shell pop-ups that
  are CoreWindows of their own (Start, search, flyouts), task view and
  Alt+Tab, and windows of processes at a higher integrity level (elevated
  apps), since Windows won't let a snow window be owned by or stacked under
  those. Every visible window still hides what is below it.
- **Ledges** (`core::ledges`, `core::spans`). The 16 topmost holders get a
  64-sample heightmap with open ends (snow falls off the sides), stepped with
  the bottom piles. Snow lands only where the top edge is open to the sky:
  not under another window and inside a monitor's work area.
- **Window-snow windows** (`ledge_window.rs`, `ledge.hlsl`). Each ledge is
  drawn in its own small window (window width × deepest snow) **owned by**
  the app window it lies on. Windows keeps an owned window above its owner
  and raises both together in the same frame. A cross-thread owner shares
  its input queue with the owned window's thread, so each snow window has a
  thread of its own that only pumps messages, and the snow thread only uses
  asynchronous calls on it: a hung app can only hold up its own snow
  window, and the snow thread for at most half a second while one is made
  (`CREATE_WAIT`; the window is then made unowned). If ownership is refused, the window is unowned and restacked each
  frame; if one snow window fails, only that window stays bare. It redraws
  only when its snow changes, eases in after a step, or its overhang
  (up to 4 px over the edge and the ends, varying slowly) moves.
- **Crumbling** (`core::falls`, `xs_falls` in `snow.hlsl`). When a window
  moves, or is maximised, minimised or closed, its snow lets go: the CPU
  keeps a frozen copy and sends its age each frame for 1.6 s; the shader
  cuts it into cells that let go at random moments and drop as powder and
  chunks with gravity, wind and the window's own speed. Up to 32 falls per
  monitor, newest first. Falls are drawn in the overlay, hidden under the
  windows above the one they fell from (rectangles from the last scan,
  extended ahead of a dragged window by `core::drag` because Windows shows a
  dragged window 40-70 ms ahead of the overlay). With "Crumble when windows
  move" off, the snow rides along with a moved window instead (moved from the
  hook, not at the next frame). A window comes back bare after a maximise
  or minimise.
- **Side resizes** (`core::side_resize`, port of GNOME's): resized from one
  side, only the snow over the part that is gone falls, starting inside the
  window under the new rounded end; growing crumbles a little at the old end.
- **Virtual desktops.** A window on another desktop keeps its snow window:
  Windows cloaks owned windows with their owner and slides them along in the
  switch animation. A Store app's frame (`ApplicationFrameWindow`) that no
  longer hosts its app and is not on another desktop
  (`IVirtualDesktopManager`) was closed, and its snow crumbles. Known gap:
  a Store app can still lose its snow across a desktop switch.

## Piles across restarts

`core::pile_state`, `piles_file.rs`, `App::save_piles`. The bottom piles
and the snow on windows are written to `%LOCALAPPDATA%\Snowdrift\piles.txt`
(per user and per PC, apart from `settings.ini`, since it changes all the
time): on quit, as Windows signs out or shuts down (the tray window's
`WM_ENDSESSION` waits up to 2 s for the snow thread), before ending on an
error, and every 5 minutes if anything changed. Heights in 0.1 px steps, empty piles left out; a few KB.
- **Bottom piles** come back on the same `\\.\DISPLAYn` at the same width
  in logical px; otherwise that monitor starts bare. Piles of displays not
  shown now stay in the file for when they are.
- **Clear snow piles** (Snow piles tab button, tray menu item, both only
  while bottom piles are on) sets `piles_file::CLEAR_NOW`; the snow thread
  empties every bottom pile with `BottomPile::melt_away` (one 2 s blend down
  to the "Shallowest snow" floor), forgets the piles of displays not
  connected now, and writes the file at once. Window snow is left alone.
- **Window snow** comes back only on a window that is still open, in the
  same Windows session (boot time from the clock and `GetTickCount64`), with
  the same handle, process id and frame. A window that moved or resized
  while the app was off starts bare; so does every window after a restart
  of Windows. Saved snow for a window on another virtual desktop waits until
  it shows.
- A run with tuning flags neither restores nor saves piles.

## Santa

`core::santa` (port of GNOME's), `App::step_santa`, `xs_santa` in
`snow.hlsl`. A flight every interval ± 50 %, at a random height in the top
6-40 % of a monitor's work area, in a straight line with a gentle bob across
every side-by-side monitor whose work area holds that height, left to right
or mirrored, at a random size between "Smallest" and "Largest Santa", pushed
by the wind. He moves on the snow's frames (no extra frames) and is drawn in
each desktop layer he touches with one texture lookup per pixel inside his
rectangle (premultiplied sprite sheet with mips, sampled within the current
frame so the next never bleeds in). A flight never starts over a paused
monitor. "Santa flies over" (`santa-monitors`) takes the same choices as
"Snow on" (`all`, `primary`, display numbers); if none of the monitors it
names has snow, he flies over the ones that do. Switching him on sends him
off within 3 s.

## Pausing and power

- A monitor pauses (its windows hidden, its frame loop stopped) when its
  front app window is maximised or covers it, after any crumbling has fallen.
  All monitors pause when paused from the tray, on battery (optional), while
  Windows animations are off (optional), and during exclusive full-screen
  Direct3D or presentation mode (`SHQueryUserNotificationState`). Checked on
  window changes and every 0.5 s. While no monitor shows snow, the tray
  tooltip says why (`core/pause.rs`): "Snowdrift (paused on battery)".
- In the default placement (all snow behind windows) the overlay draws and
  presents nothing while no snow crumbles. Window snow and pile uploads
  happen only on change.
- Measured on a GTX 1070 Ti with two 1920 x 1200 monitors at 30 fps: the GPU
  stays at its idle clock, a few watts above idle, for either style; the
  pile costs nothing measurable; cheaper settings (frame divisor 3 or 4,
  half render scale) saved at most about 1 W. GPU timestamp queries proved
  unreliable (they include other work between the two queries); use power
  readings (`scripts\perf.ps1`, `nvidia-smi`) instead. `scripts\bench.ps1`
  measures fixed scenes (`--preset`, `--seed`), and compares tuning flags
  on them (`-Variants`), with Windows' per-process GPU engine counters, which
  also work on Intel, and separates Snowdrift's load from DWM's.
- On an Intel N150 (two 1920 x 1080 monitors, 0.14.0) Task Manager showed
  about 35 % GPU for Classic and 60 % for Realistic, up to 80 % in strong
  wind. 0.14.1 cut the work with no visual change: each flake placed once
  per draw instead of once per vertex and only on its own monitor, a clear
  instead of a full-screen pass, and at most 8 texture taps (was 24) along
  a sharp flake's streak, with a slightly softer mip when they are spaced
  more than 2 px apart. "Render scale" (`--render-scale`) only scales the
  overlay; the desktop layer always draws at full size.
- Realistic's "Far distance" (Snow tab, Realistic only, 50 to 200 %, kept
  per style and in presets; a log-scale slider with 100 % in the middle)
  says how far into the snow one sees: the depth within which 90 % of the
  drawn flakes lie, over 9.8 m at 100 %. It works by skipping flakes whose
  peak opacity is under a cut (`particles::far_limits`, passed in
  `u_pt_motion.w`; `--faint-cut X` overrides it), so big flakes stay visible
  farther than small ones: 200 % draws every flake down to 0.3 % opacity
  (as up to 0.14.1), 100 % skips those under about 2.5 %, 68 % those under
  5 %. Below 68 % the cut no longer thins the snow, so flakes also end at a
  depth (`u_pt_range`), fading out over its last 20 %. The pairs of Far
  distance and cut were found by running the shader's opacity sums over the
  flake population. The 2.5 % cut halved Realistic's GPU power on the N150
  (Snug at home 1.00 to 0.52 W) and Blizzard hygge went from 25 to 30 fps
  (2.55 to 1.43 W); GPU work rises about with the flakes drawn: 1.5x at
  115 %, 4x at 200 %.
- Realistic's "Flake rotation" (Snow tab, Realistic only, 0 to 200 %,
  default 50 %, kept per style and in presets): each flake spins on its own
  axis, either way, at 30 to 100 % of a third of a turn a second at 100 %
  (`particles::SPIN_*`, `u_pt_spin.x`), in real time whatever the Fall
  speed. The rate is a whole number of turns per time period, so nothing
  jumps when the clock wraps. Only outlined flakes (big, sharp, slow) and
  near blurred discs show it (the disc's uneven rim is turned, not
  reseeded); the spin is added to the angle the pixel shader already
  applies, so it costs a few operations per flake in the compute pass and
  nothing per pixel.
- Realistic's "Near distance" (Snow tab, Realistic only, 50 to 200 %, log
  slider with 100 % in the middle, kept per style and in presets) sets how
  close the nearest flakes come: 100 % = 1.05 m (`Z_NEAR`). The flakes and
  the 96 depth bins reach from 0.525 m (`Z_MIN`), whatever the setting, and
  the shader skips flakes nearer than it (`u_pt_range.z`), so a change never
  moves the flakes at other depths. Near flakes are still thinned: 30 % at
  the near distance, all from 2.4 times it (`u_pt_range.w`). Fog and focus
  stay as they are. By simulation, Realistic's pixel work is about +10 % at
  50 % (biggest flakes about 100 px) and -20 % at 200 %.
- "Amount of snow" (1 to 100 %) sets the flake count as count(old 80 %) x
  amount^1.5 (`particles::flakes_per_mpx`), so the lower part of the slider
  is very light snow and the defaults sit near the middle (51 % Realistic,
  53 % Classic). The snowfall curve underneath (mm/h, flake budget) is the
  one the look was tuned on; piles take its snowfall rate where it draws
  as many flakes (`amount_snowfall_rate`), and less, down to none, below
  its least snow. "Fall speed" is 1 to 200 %; at startup window snow waits
  for the first snow to reach the screens' bottom, at most 60 s
  (`STARTUP_WAIT_MAX`).

## Settings

- **Model** (`core::settings`). `Settings` holds everything; `sanitized()`
  clamps it. Each snow style keeps its own Snow tab values
  (`StyleSettings`: amount, size, opacity, fall speed, sway, placement,
  coverage, far distance, near distance, flake rotation); the live values are the current style's, and switching style
  stores them and restores the other's. Defaults differ from GNOME's where
  Windows needed it (deeper pile because of the taskbar, wind, Santa sizes,
  spindrift opacity) and are pinned by a unit test.
- **File**: `%APPDATA%\Snowdrift\settings.ini`, `key = value` lines,
  style keys prefixed `classic-` / `realistic-`. Keys follow GNOME's names
  where the setting exists there. If the file has keys the app no longer
  saves, it is rewritten at startup. `settings-version` says which format
  wrote it: a file from a newer version is not rewritten at startup, and is
  kept as a backup (below) before a change is saved over it. Version 2 (0.17) renamed the keys whose scale changed and reads
  the old ones as aliases, converted: `{style}-density` to `{style}-amount`
  (same flake count, at most 100 %) and `{style}-faint-snow` to
  `{style}-far-distance` (same opacity cut); a new key wins over its alias.
  Saved presets convert the same way. Values out of range clamp to the
  nearest limit (fall speeds above 200 % become 200 %). Other removed keys
  are not migrated.
- **Reading and saving** (`store.rs`). Only a missing file means a first run.
  One that something else holds is tried again for 2 s; UTF-16 and ANSI files
  are read too (`core::text_file`). Before the app saves over a file it could
  not read in full, or that changed since it last read or wrote it, it copies
  that file to `settings.ini.bak`, and saves nothing if the copy fails. Saves
  are 0.8 s after the last change, on quit, as Windows signs out and before
  ending on an error; one lock keeps the two threads' writes apart, and the
  new file is flushed to disk before it replaces the old one. In a run with
  tuning flags the live settings are never written: saving a preset then
  writes the settings the file already had.
- **Presets**: each saved preset is a `[preset]` section after the
  settings, with a `name` and the usual keys for everything except the
  Application tab (frame rate, pauses, theme, logging, update check) and the tray pause.
  Applying a preset keeps those. The sections are written in the list's
  order, so reordering the list reorders the file. The four built-ins are
  in code (`BuiltIn::settings`), each as preset text in the file format:
  Silent Night (sparse Classic snow in a steady breeze), Snug at home (close
  to the defaults, Realistic), Snowed in (few big, slow Realistic flakes,
  light wind) and Blizzard hygge (the most Realistic snow, big, in strong
  gusts, Far distance 80 %, Near distance 70 %).
- **Live**: the UI thread calls `store::update`, which flags a change; the
  snow thread applies only what changed (`App::apply`), and recreates the
  overlays only when the monitors or the stats setting change.

## Settings window

`settings_window.rs`. Seven tabs: Presets, Snow, Wind, Spindrift, Snow piles,
Santa, Application. Each tab is a list of `Row`s (toggle, slider with number
box, combo, heading, note, push button) with `get`/`set` closures over `Settings`, so a
new setting is usually one row plus the model. "Reset to defaults" resets the
tab shown. Layout is in 96-DPI units, rebuilt when the window changes monitor
scale or the theme, accent, monitors or system fonts change. Windows' text
size (Accessibility > Text size) grows the fonts but not the DPI, so the
layout uses the window's DPI times the message font's growth over 12 px.
Where the window would then be larger than the screen's work area, everything
in it shrinks to fit (`fit_factor`, down to 60 %).

- Tabs are auto radio buttons, switches are check boxes, sliders are
  trackbars with a borderless edit beside them, drop-downs are owner-drawn
  combo boxes, all painted by custom draw (`NM_CUSTOMDRAW`) with GDI+ shapes
  (`ui_draw.rs`). Number boxes apply on Enter or focus loss and clamp; paired
  min/max values push each other. Focus outlines show only after keyboard
  use.
- A drop-down's open list is our own popup (`dropdown.rs`), laid over the
  field with the chosen item on top, as in Windows 10 Settings. It never
  takes the focus; it captures the mouse and gets keys from the message loop.
- Theme: Same as system, Light or Dark; accent from the user's DWM accent
  colour; dark title bar via `DWMWA_USE_IMMERSIVE_DARK_MODE`.
- **Narrator** (`uia.rs`): trackbars, tabs, switches and drop-downs answer
  `WM_GETOBJECT` with UI Automation providers of their own, because the
  stock ones read wrongly (a slider as a percentage, tabs as unselected radio
  buttons) and dynamic annotation can't override values or patterns. A
  custom provider replaces the stock one entirely, so it must give the
  control type, name where the window text isn't it, its value or state, and
  raise its own change events. The open list announces items with UIA
  notifications.
- **Presets tab**: four large buttons for the built-ins (icons drawn in
  `ui_draw.rs`: window pane, warm drink, snowed-in house, logs and fire),
  square, each with a one-line blurb in a tooltip (`BuiltIn::blurb`,
  also the tile's Narrator description), then the custom list with Load (also double-click), Save as new, Save,
  Rename (also F2, edited in place) and Delete (also the Delete key, after a
  confirmation). Loading shows a one-line confirmation; there is no "active
  preset" state.
- **Reordering custom presets**: press on a row and move past the system
  drag distance; an accent line shows the gap it will drop into, and the
  list scrolls at its top and bottom edges. Letting go inside the list moves
  it (saved at once, `move_to_gap`); outside the list, Esc or losing the
  mouse capture leaves it. While dragging, the list's own selection tracking
  is skipped. Alt+Up and Alt+Down move the selected preset from the
  keyboard. Each move says 'Preset "X" has been moved.' on the status line,
  which Narrator reads.
- **Version**: the Application tab shows "Snowdrift <version>" in gray at
  its bottom right, from `CARGO_PKG_VERSION`.
- Gotchas found the hard way: GDI+ anti-aliased shapes bleed half a pixel
  past whole-pixel edges, so custom thumbs stay inside the rect the trackbar
  repaints; invalidate trackbars without erasing (it flashes); don't send
  `CB_SETCURSEL` unless the index changed (the combo blinks); don't pass
  mouse move/leave to the themed combo (it repaints itself).

## Application shell

- **Tray** (`tray.rs`): a hidden top-level window (not message-only, so it
  gets `TaskbarCreated` and re-adds the icon after Explorer restarts). At
  sign-in the taskbar may not be ready: adding the icon is tried again every
  2 s, and the snow runs meanwhile. Click:
  settings; right-click: Settings, Pause snow, Clear snow piles (while bottom
  piles are on), Quit (and "Download Snowdrift
  x.y.z…" once a newer release is known). It also relays `WM_DISPLAYCHANGE`
  and work area changes (a taskbar moved or hides itself) to the snow thread.
- **Single instance**: a named mutex; a second start asks the running one to
  open its settings and exits. The process sets the AppUserModelID
  `dsideb.Snowdrift`, the same as the Start menu shortcut.
- **Start with Windows**: `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`,
  written by the installer's task and the Application tab's switch. The switch
  also reads `Explorer\StartupApproved\Run`, where Windows notes an entry
  turned off in Task Manager (`core::startup`), and clears that note when used.
- **Installer** (`installer/snowdrift.iss`, built by `scripts\package.ps1`):
  Inno Setup, per user, no admin, version from `Cargo.toml`. The icon is
  drawn in code (`core::icon`) and written to `snowdrift.ico` by
  `snowdrift.exe --write-icon` during packaging, so there is no binary icon
  to keep in step. `snowdrift.manifest` (themed controls, per-monitor DPI v2,
  Windows 10+) is embedded by `build.rs`.
- **Errors on the snow thread** (`App::recover`, `core::retry`): most often
  the GPU device is gone, after a driver update or reset. The app lets go of
  its windows, keeps the piles, and rebuilds everything on a new device after
  0.25 s, then less and less often up to every 5 s, as a driver can take a
  while to come back. After 2 minutes of failures in a row it saves the
  settings and piles, removes the tray icon and ends with a message. A display
  change also makes a new device when the graphics cards or drivers changed
  (`Gpu::out_of_date`).
- **Logging**: `crate::log` goes to stderr (the console in debug builds, or
  the starting terminal with `--stats`), and to
  `%LOCALAPPDATA%\Snowdrift\snowdrift.log` while "Log frame statistics" is
  on. Stats every 10 s: fps, dropped frames, CPU per frame, process CPU, pile
  steps and uploads.
- **Crash reports** (`crash.rs`): a panic hook (the release build aborts on
  a panic) and an unhandled-exception filter write `crash-<time>.txt`
  (version, Windows build, thread, message, backtrace) and a small minidump
  to `%LOCALAPPDATA%\Snowdrift\crashes`, keep the five newest, and offer to
  open the folder. The release profile keeps line tables in `snowdrift.pdb`,
  which the installer ships next to the exe, so the backtrace names
  functions and lines on the user's PC.
- **Update check** (`update.rs`, `core::update`): a thread asks
  `api.github.com/repos/dsideb/snowdrift-windows/releases/latest` with
  WinHTTP at most once a day (first a minute after start, then hourly
  rechecks of whether a day has passed), only while "Check GitHub for a new
  version once a day" is on. Drafts and pre-releases are not "latest". The
  answer is kept in `%LOCALAPPDATA%\Snowdrift\update.txt`. A newer version
  shows in the tray tooltip and menu and on the Application tab's version
  line, with one notification per version. Nothing is downloaded or
  installed: the menu opens the release page. The request is anonymous, so
  it only sees releases while the repository is public; for a private
  repository GitHub answers 404, read as "no release yet".
- **Releases**: the `build` workflow, run by hand with "Make a draft
  release", builds the installer and attaches it to a draft release
  `v<version>` on the commit built. Publishing the draft is what makes
  installed copies offer it, so bump the version in `Cargo.toml` first.
- **Shaders** are compiled at startup with the system's `d3dcompiler_47.dll`
  (shader model 4.0, feature level 10_0 and up; the pass that places the
  flakes needs 5.0 and feature level 11_0). The app prepends `#define`s
  generated from the Rust constants, so the two never disagree.

## Checks

- `cargo test`: the unit tests of `src/core` (piles, ledges, falls, side
  resizes, Santa, wind, layers, particles, settings and presets) run on any
  OS; those of the settings window only on Windows.
- `cargo clippy --target x86_64-pc-windows-msvc --all-targets -- -D warnings`
  and `cargo fmt --check` check the Windows code from any OS.
- HLSL can be syntax-checked off Windows with glslang's HLSL front end
  (`glslangValidator -D -V -e <entry> -S frag|vert -D<defines> file`), but
  only a run on Windows really compiles it.
- Everything else needs a run on a PC: layering against real windows, the
  taskbar and the desktop; Narrator; both themes; two monitors.

## What was tried and dropped

Short, so the same ideas are not tried again without a new reason.

**Layering**
- *Masking the pile and window snow with scanned window rectangles* in one
  topmost overlay. A dragged window is shown 40-70 ms ahead of any scan, so
  the snow lagged or left a gap; tweaks (covering the window's recent path,
  leading it by 35-60 ms, drawing at full rate while dragging) each made
  something else worse. Replaced by real windows in the z-order (principle 1).
- *A top-level pile window just above the desktop*: it drew over the desktop
  icons and vanished on Show desktop. Replaced by the child of the wallpaper
  window (kept only as a fallback).
- *The pile resting on the work area* (on top of the taskbar): the
  taskbar's translucency showed windows instead of snow, and with auto-hide
  the pile jumped. It now rests on the screen bottom, behind the taskbar.
- *Restacking window-snow windows from the snow thread* each frame: a window
  brought forward showed bare for a couple of frames. Replaced by ownership.
- *Clearing every window-snow window when one failed* (for example under an
  elevated app): all window snow flickered. Failures are now per window.
- *Closing window-snow windows on a virtual desktop switch*: windows slid in
  bare. They are now kept and cloaked with their owner. Treating any cloaked
  window as "another desktop" or waiting 0.6 s to decide both misread fast
  switches; the Store-frame check replaced them.
- *Snow on system and elevated windows*: Windows refuses ownership and
  stacking there, so their snow crumbled only sometimes. They hold none now.

**Falling snow**
- *Classic as a per-pixel cell grid*, ported from GNOME: four depth layers,
  each a grid of cells with at most one flake, with a Fast quality (one cell
  per pixel) and a Smooth one (2 x 2 or 3 x 3 cells, for flakes crossing
  cell edges). Smooth cost 8-10 times the GPU time of Fast and was dropped;
  then Classic moved to the particle renderer, which gives each flake its
  own sway for less pixel work. The "layers" and "layers over windows"
  settings became the continuous "Amount of coverage".
- *Speeding up the snow at startup* to fill the screen: rejected; the snow
  falls in from the top at its normal speed.
- *Changing the amount by adding or removing falling flakes*, with fake
  fronts to hide it: flakes popped. Replaced by the spawn history.
- *Flake age from the current fall speed*: a speed change shuffled flakes
  in and out. Ages are now in seconds of fall at 100 %.
- *Realistic depth spread uniform in z^2.5* (more middle-distance flakes):
  looked less natural than uniform in volume (z^3).
- *Classic moving at Realistic's camera speeds* (54-573 px/s): it lost what
  makes Classic distinct. It keeps 28-85 px/s.
- *Realistic at 1.0-1.1 m/s* (real light snow): felt too fast on a
  desktop; 0.7 m/s with eddy wander reads better.
- *Soft round spots for big Realistic flakes*: read as blobs. Sharp flakes
  now show procedural outlines. Tiles that reached their edge showed grey
  squares in small mips (clamp sampler), so tiles fade out radially.

**Piles**
- *A straight wall ramp* (GNOME's) where wind drives snow against a screen
  edge: a flat shelf at the maximum and a ruler-straight 27° line. Replaced
  by an exponential drift. Between two monitors the ramp also looked like an
  odd slant in the middle of the desk: replaced by joining the piles.
- *A constant slope limit*: perfectly straight eroded slopes. Now varies.

**Settings and accessibility**
- *Migrating every old settings key*: only the keys that version 2 renamed
  are converted (see Settings). Older ones are ignored and the file is
  rewritten without them.
- *`IAccPropServices` annotations for slider values and control types*: UI
  Automation ignores annotated values and patterns. Replaced by providers.
- *The native drop-down list*: could not be themed to match Windows 10
  Settings. Replaced by our own popup over a stock combo box.

**Measuring**
- *GPU milliseconds from timestamp queries* as the cost metric: they swung
  tenfold between identical runs. Power and clock are the metric. An early
  reading of a GPU held at a high clock (+25-30 W) did not reproduce and was
  traced to other GPU work on the machine.

## Not done yet

- Store apps can lose their window snow across a virtual desktop switch.
