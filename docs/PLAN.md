# Plan: Snowdrift for Windows

Agreed 2026-12-04. MVP target: 12 December 2026.

## Stack

Rust (stable, MSVC toolchain) with the official `windows` crate for Win32,
Direct3D 11, DXGI and DirectComposition. Shaders in HLSL, compiled at build
time. Settings window in plain Win32 controls. Inno Setup installer.

The overlay is one topmost, click-through window per monitor, drawn by
Direct3D 11 into a DirectComposition visual with premultiplied alpha, so the
GPU does the drawing and the desktop stays usable underneath.

## Steps

1. **Toolchain and skeleton.** Rust and the Build Tools on the dev PC
   (Windows 10, two monitors). Cargo project, tray icon with Quit, single
   instance, per-monitor DPI awareness. Manual build workflow on GitHub.
2. **Snow and wind over the desktop.** Overlay per monitor, flakes on the GPU,
   wind with gusts ported from snowdrift-gnome. Frame time and CPU/GPU logging
   from the start; target close to 0% CPU; pause behind fullscreen apps.
3. **Settings and installer (MVP).** Settings window (flake count, size, speed,
   wind) with live changes, start with Windows, Inno Setup installer.
4. **Features one at a time.** Piles at the screen bottom, snow on window tops,
   front and back layers, Santa with the snowdrift-gnome sprites. Each is a
   milestone with its own doc and has to keep the performance numbers.

## Progress of step 4

- 4a bottom piles and spindrift: [m4-bottom-pile.md](m4-bottom-pile.md).
- 4b snow on window tops, crumbling: [m4-window-piles.md](m4-window-piles.md).
- 4c Santa, and snow behind windows (front and back layers):
  [m5-santa-layers.md](m5-santa-layers.md).
- 4d settings window in tabs, light and dark, and the rest of the GNOME
  settings: [m6-settings.md](m6-settings.md).
- Still open: pile persistence, GPU power, screen-reader check.
