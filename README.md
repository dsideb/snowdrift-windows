# Snowdrift for Windows

A successor to the classic xsnow for Windows 10 and 11: falling snow with wind
over the desktop, and later snow piling on windows and Santa crossing the
screens. It is the Windows sibling of
[snowdrift-gnome](https://github.com/dsideb/snowdrift-gnome) and follows the
same behaviour, written natively in Rust on Win32 and Direct3D 11.

Status: MVP. Snow with wind on every monitor, drawn on the GPU in a
click-through overlay. A tray icon (click it for the settings, right-click for
Pause snow and Quit), a settings window whose changes apply at once, start with
Windows, and an installer. The snow pauses on a monitor where a fullscreen
window is in front, and everywhere on battery (can be switched off). Snow
piles up along the bottom of each monitor, behind the taskbar, and the wind
reshapes it and blows spindrift off it. Snow also settles on top of windows
and crumbles off when they move, resize, minimise or close. The snow falls
behind windows by default, or with its front layers in front of them, and
Santa's sleigh crosses the screens every few minutes. The settings window
has six tabs in the Windows 10 style, light or dark, with every setting of
the GNOME extension.
See [docs/PLAN.md](docs/PLAN.md), [docs/m1-snow.md](docs/m1-snow.md),
[docs/m4-bottom-pile.md](docs/m4-bottom-pile.md),
[docs/m4-window-piles.md](docs/m4-window-piles.md),
[docs/m5-santa-layers.md](docs/m5-santa-layers.md) and
[docs/m6-settings.md](docs/m6-settings.md).

## Install

Run `snowdrift-setup-<version>.exe` (built by `scripts\package.ps1`, see below).
It installs for the current user only, with no administrator prompt, into
`%LOCALAPPDATA%\Programs\Snowdrift`, and can start Snowdrift at sign-in.
Settings are kept in `%APPDATA%\Snowdrift\settings.ini` and survive
reinstalling or uninstalling. Presets saved on the Presets tab are kept at the
end of the same file, one `[preset]` section each (a name, then the usual keys
for everything but the Application tab).

## Command-line options

For measuring. Tuning flags override the saved settings for that run only, and
nothing is saved while they are in use.

```powershell
snowdrift.exe --stats                 # frame, CPU and GPU stats every 10 s in this terminal
snowdrift.exe --divisor 1             # draw every refresh (default 2: half the refresh rate)
snowdrift.exe --sway 0.5 --density 0.8 --wind 120 --gusts 6
snowdrift.exe --pile-growth 50        # piles grow fast (to see them); --no-pile: none
```

## Develop

Needs the Rust stable MSVC toolchain and the Visual Studio Build Tools with the
C++ workload (for the linker and the Windows SDK).

```powershell
cargo test --lib       # unit tests for src/core (also runs on Linux/macOS)
cargo run              # debug build, with a console for logs
cargo build --release  # optimised build, no console: target\release\snowdrift.exe
cargo clippy -- -D warnings
cargo fmt --check
scripts\package.ps1   # release build + icon + installer in dist\ (needs Inno Setup 6)
```

| Path | What lives there |
| --- | --- |
| `src/core/` | Pure logic ported from snowdrift-gnome's `src/core/` (wind, snow layers, frame stats), unit-tested |
| `src/shaders/` | HLSL, compiled at startup with the system's `d3dcompiler_47.dll` |
| `src/gpu.rs` | Direct3D 11 device, shaders, constant buffer, DirectComposition device |
| `src/overlay.rs` | Per monitor: the topmost overlay and the desktop layer under the icons, click-through, each with its swap chain |
| `src/app.rs` | Frame loop, shared wind and snow field, fullscreen pause, stats |
| `src/tray.rs` | Tray icon and menu |
| `src/settings_window.rs` | Settings window (Win32 controls in tabs, custom drawn), changes apply live |
| `src/ui_draw.rs` | Light and dark palettes, accent colour, GDI+ shapes for the settings window |
| `src/store.rs` | Live settings, `settings.ini`, the start-with-Windows registry value |
| `src/core/settings.rs`, `src/core/icon.rs` | Settings file format; the snowflake icon, drawn in code |
| `assets/` | Santa's sprite sheet (from snowdrift-gnome), embedded in the exe |
| `installer/`, `scripts/` | Inno Setup script and the packaging script |

The `build` workflow on GitHub runs the same checks on a Windows runner. It only
runs when started by hand from the Actions tab.

## Licence

GPL-3.0-or-later. See [LICENSE](LICENSE).
