# Snowdrift for Windows

Falling snow over the Windows 10 and 11 desktop, a modern successor to the
classic xsnow. 

Snow drifts in a gusty wind, piles up along the bottom of the
screens and on top of windows, crumbles off them when they move, and Santa's
sleigh crosses the screens every few minutes.

Snowdrift is a native Windows app written in Rust on Win32, Direct3D 11 and
DirectComposition. It sits in the notification area, draws everything on the
GPU in click-through windows, and keeps the desktop fully usable underneath.
It started as a port of
[snowdrift-gnome](https://github.com/dsideb/snowdrift-gnome) and is now the
leading version of Snowdrift. The GNOME extension is a backport with its own
limitations (it draws inside GNOME Shell's compositor), so the two are
different products: features, settings and defaults are not kept in sync.

A particular care has been given to optimisation of the CPU and GPU load.
In 'classic' snow style mode, CPU usage should be within noise and GPU usage
kept well under control.                                                                

## Features

- **Two snow styles.** 
  - *Classic*:
    Solid round flakes that get smaller,
    fainter and slower with depth, each swaying at its own pace.
  - *Realistic*:
    Snow seen through a camera, with flakes from measured snowflake sizes and
    fall speeds, out-of-focus blur near and far, and motion streaks. Each style
    keeps its own amount, size, opacity, fall speed, sway and placement;
    Realistic also lets you set how close the nearest flakes come (Near
    distance), how far into the snow you see (Far distance) and how much the
    big slow flakes turn as they fall (Flake rotation).
- **Wind** that wanders around a prevailing direction, with random gusts.
  Strength, gusts per minute, gust length and randomness can be set.
- **Snow behind or in front of windows.** By default all of it falls behind
  windows and desktop icons; "In front of windows" brings the nearest share
  of it (Amount of coverage) in front.
- **Snow piles** along the bottom of every monitor, between the wallpaper and
  the desktop icons. They grow with the snowfall, melt, and are reshaped by the
  wind into drifts against the screen edges; piles on side-by-side monitors
  join up. They are still there the next time Snowdrift starts. "Clear snow
  piles" (Snow piles tab, or the tray menu) melts them away on every monitor.
- **Spindrift**: in strong wind, bright streams and a haze of snow blow off the
  pile's crests.
- **Snow on windows.** Snow settles on the top edge of windows where nothing
  covers it, and crumbles off when a window moves, is resized, maximised,
  minimised or closed (or, if you prefer, rides along with it).
- **Santa** crosses the screens every few minutes, behind windows and among
  the falling snow, pushed along by the wind.
- **Presets**: four built-in moods (Silent Night, Snug at home, Snowed in,
  Blizzard hygge) and your own saved presets, which can be loaded, saved,
  renamed, deleted and dragged into any order.
- **Settings window** in the Windows 10 style, light or dark, with seven tabs;
  every change applies at once. Works with the keyboard and Narrator.
- **Multi-monitor** with per-monitor DPI: the snow, the wind and Santa cross
  from one screen to the next. Snow can be limited to the main monitor or one
  display.
- **Stays out of the way.** Click-through, never takes the focus, stays under
  the taskbar. It pauses on a monitor whose front window is maximised or full
  screen, during games and presentations, and on battery (on by default, a
  switch in the Application tab). Point at the tray icon to see why it is
  paused. It draws at half the refresh rate by default and adds only a few
  watts of GPU power.

## Install

Snowdrift needs Windows 10 or 11, 64-bit, and a Direct3D 10 capable GPU.

1. Get `snowdrift-setup-<version>.exe` from the
   [Releases](https://github.com/dsideb/snowdrift-windows/releases) page, or
   build it from this repository with `scripts\package.ps1` (see below).
   It is not code-signed yet, so Windows SmartScreen may warn about it:
   choose "More info", then "Run anyway".
2. Run it. It installs for your user only, with no administrator prompt, into
   `%LOCALAPPDATA%\Programs\Snowdrift`, adds Snowdrift to the Start menu and
   can start it when you sign in.
3. Snowdrift starts in the notification area. Click the snowflake icon for the
   settings; right-click it to pause the snow or quit. Starting Snowdrift
   again from the Start menu also opens the settings.

Settings and saved presets are kept in `%APPDATA%\Snowdrift\settings.ini`,
a plain text file that is safe to edit by hand while Snowdrift is not running;
they survive reinstalling and uninstalling. If Snowdrift finds that file changed
or cannot read all of it, it copies it to `settings.ini.bak` before saving over it. The piles are kept between runs in
`%LOCALAPPDATA%\Snowdrift\piles.txt`; delete it to start bare. Uninstall from
Settings > Apps like any other app.

Once a day Snowdrift asks GitHub whether a newer release is out, and says so
in the notification area; it never downloads or installs anything by
itself. Turn this off on the Application tab. If Snowdrift ever stops after
an error, it saves a report in `%LOCALAPPDATA%\Snowdrift\crashes`: please
attach the newest `crash-….txt` and `.dmp` to an issue.

## Development environment

You need a Windows 10 or 11 PC with:

- [Rust](https://rustup.rs) stable, 1.95 or later, with the MSVC toolchain
  (`stable-x86_64-pc-windows-msvc`), plus `clippy` and `rustfmt`;
- the Visual Studio Build Tools with the "Desktop development with C++"
  workload, for the MSVC linker and the Windows SDK;
- [Inno Setup 6](https://jrsoftware.org/isinfo.php), only to build the
  installer (`winget install JRSoftware.InnoSetup`);
- Git.

```powershell
git clone https://github.com/dsideb/snowdrift-windows
cd snowdrift-windows
cargo run                  # debug build, with a console for the log
cargo test                 # unit tests (those of src/core also run on Linux and macOS)
cargo clippy --all-targets -- -D warnings
cargo fmt --check
cargo build --release      # target\release\snowdrift.exe, no console
scripts\package.ps1        # release build, icon and installer in dist\
```

The platform-independent logic in `src/core` builds and tests on any OS. On
Linux or macOS you can also check the Windows code with
`rustup target add x86_64-pc-windows-msvc` and
`cargo clippy --target x86_64-pc-windows-msvc --all-targets -- -D warnings`;
running it needs Windows. The shaders are compiled when the app starts, so a
shader error shows up on the first run.

Command-line options, for measuring and debugging. Tuning options override the
saved settings for that run only and are never saved.

```powershell
snowdrift.exe --stats                # frame, CPU and GPU stats every 10 s in this terminal
snowdrift.exe --settings             # open the settings window at start
snowdrift.exe --divisor 1            # draw at the refresh rate (default 2: half of it)
snowdrift.exe --style realistic --amount 0.8 --sway 0.5 --wind 120 --gusts 6
snowdrift.exe --preset snowed-in --rotation 2   # Flake rotation 200 % for this run
snowdrift.exe --pile-growth 50       # piles grow fast, to see them; --no-pile for none
snowdrift.exe --empty                # draw no flakes (cost of presenting alone)
snowdrift.exe --render-scale 0.5     # draw the in-front-of-windows layer at half resolution
snowdrift.exe --preset snug-at-home --seed 1234   # a built-in preset (put it first), same snow every run
snowdrift.exe --wind 200 --gusts 0 --wind-randomness 0   # a steady strong wind
snowdrift.exe --no-santa             # no Santa
snowdrift.exe --wind-log             # a line a second: wind speed, gust, spindrift
snowdrift.exe --faint-cut 0.003      # skip Realistic flakes fainter than 0.3 %, in place of Far distance's cut
snowdrift.exe --check-updates-now   # ask GitHub for a newer release at once
snowdrift.exe --crash-test panic     # crash after 5 s (or: fault), to try the crash report
```

`scripts\bench.ps1` is the benchmark: the built-in presets and a strong wind,
repeated, with a fixed seed, and with other tuning flags to compare if you give
any (`-Variants`), alternating. It records GPU load of Snowdrift and of the Desktop Window Manager
from Windows' counters (any GPU), power from `nvidia-smi` or Windows' Energy
Meter counters where present, CPU, fps and dropped frames: every second, with
the wind and gusts (`samples.csv`), and per run as average, 95th percentile and
peak (`results.csv`, `summary.txt`). `scripts\perf.ps1` is the older per-flag sweep (CPU, and GPU power,
clock and load where `nvidia-smi` is available). The `build`
workflow on GitHub runs the same checks on a Windows runner and keeps the exe;
it only runs when started by hand from the Actions tab. Tick "Make a draft
release" there to also attach the installer to a draft release for the
version in `Cargo.toml`, then publish it from the Releases page.

[docs/design.md](docs/design.md) is a tour of how Snowdrift works, how the
code is laid out, and what was tried and dropped along the way. Start there
before changing anything.

## License

Snowdrift is free software under the GNU General Public License, version 3 or
(at your option) any later version, the same license as snowdrift-gnome. See
[LICENSE](LICENSE). Santa's sprite sheet (`assets/santa-sleigh.png`) was drawn
for snowdrift-gnome and is under the same license.
