# Snowdrift for Windows

A successor to the classic xsnow for Windows 10 and 11: falling snow with wind
over the desktop, and later snow piling on windows and Santa crossing the
screens. It is the Windows sibling of
[snowdrift-gnome](https://github.com/dsideb/snowdrift-gnome) and follows the
same behaviour, written natively in Rust on Win32 and Direct3D 11.

Status: milestone 0. A tray icon with a Quit item; no snow yet. See
[docs/PLAN.md](docs/PLAN.md).

## Develop

Needs the Rust stable MSVC toolchain and the Visual Studio Build Tools with the
C++ workload (for the linker and the Windows SDK).

```powershell
cargo run              # debug build, with a console for logs
cargo build --release  # optimised build, no console: target\release\snowdrift.exe
cargo clippy -- -D warnings
cargo fmt --check
```

The `build` workflow on GitHub runs the same checks on a Windows runner. It only
runs when started by hand from the Actions tab.

## Licence

GPL-3.0-or-later. See [LICENSE](LICENSE).
