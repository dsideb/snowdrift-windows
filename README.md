# Snowdrift for Windows

A successor to the classic xsnow for Windows 10 and 11: falling snow with wind
over the desktop, and later snow piling on windows and Santa crossing the
screens. It is the Windows sibling of
[snowdrift-gnome](https://github.com/dsideb/snowdrift-gnome) and follows the
same behaviour, written natively in Rust on Win32 and Direct3D 11.

Status: milestone 1. Snow with wind on every monitor, drawn on the GPU in a
click-through overlay; it pauses on a monitor where a fullscreen window is in
front. A tray icon with Quit. No settings window yet. See
[docs/PLAN.md](docs/PLAN.md) and [docs/m1-snow.md](docs/m1-snow.md).

## Options (until the settings window exists)

```powershell
snowdrift.exe --stats                 # frame, CPU and GPU stats every 10 s in this terminal
snowdrift.exe --divisor 1             # draw every refresh (default 2: half the refresh rate)
snowdrift.exe --quality fast          # 1 cell per pixel per layer instead of 2x2
snowdrift.exe --layers 2 --density 0.8 --wind 120 --gusts 6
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
```

| Path | What lives there |
| --- | --- |
| `src/core/` | Pure logic ported from snowdrift-gnome's `src/core/` (wind, snow layers, frame stats), unit-tested |
| `src/shaders/` | HLSL, compiled at startup with the system's `d3dcompiler_47.dll` |
| `src/gpu.rs` | Direct3D 11 device, shaders, constant buffer, DirectComposition device |
| `src/overlay.rs` | One click-through topmost window and swap chain per monitor |
| `src/app.rs` | Frame loop, shared wind and snow field, fullscreen pause, stats |
| `src/tray.rs` | Tray icon and menu |

The `build` workflow on GitHub runs the same checks on a Windows runner. It only
runs when started by hand from the Actions tab.

## Licence

GPL-3.0-or-later. See [LICENSE](LICENSE).
