# Milestone 1 report: snow and wind over the desktop

Status: **works on the dev PC** (2026-12-05). Snow on both monitors, click-through,
never takes focus, pauses behind fullscreen windows.

Dev PC: Windows 10, GTX 1070 Ti, i7-4770K, two 1920×1200 monitors at 59 Hz, 100 % scale.

## What was built

| Piece | Where | Notes |
| --- | --- | --- |
| Wind | `src/core/wind.rs` | Port of snowdrift-gnome `wind.ts`: two nested Ornstein–Uhlenbeck processes plus Poisson-timed gusts with a sin² envelope. |
| Snow layers | `src/core/snowfield.rs` | Port of `snowfield.ts`: up to 4 depth layers, per-layer cell size, probability, fall speed, wind share, opacity; offsets wrapped at 1024 cells. |
| Frame stats | `src/core/frame_stats.rs` | Port of `frameStats.ts`, plus GPU time per draw. |
| Shader | `src/shaders/snow.hlsl` | The flake part of `snow.frag.glsl` in HLSL (shader model 4.0), compiled at startup by `d3dcompiler_47.dll`. Smooth quality checks the 2×2 cells nearest the pixel (exact for this flake size; GNOME checks 3×3). |
| Overlay | `src/overlay.rs` | Per monitor: a `WS_EX_NOREDIRECTIONBITMAP | LAYERED | TRANSPARENT | TOPMOST | TOOLWINDOW | NOACTIVATE` popup whose only content is a DirectComposition visual holding a flip-model swap chain with premultiplied alpha. |
| Frame loop | `src/main.rs`, `src/app.rs` | One thread sleeps in `MsgWaitForMultipleObjectsEx` on each swap chain's frame-latency waitable object and the message queue. No timer, no busy loop. Frame rate = refresh / divisor via `Present`'s sync interval (default 2). |
| Shared field | `src/app.rs` | One wind and one snow field for all monitors; each overlay draws its part, so flakes cross between monitors without a seam. |
| Pause | `src/app.rs` | Every 0.5 s: a monitor whose foreground window covers it completely stops drawing and hides its overlay; exclusive fullscreen Direct3D or presentation mode pauses all. |

## Results, first run (2026-12-04, before the 2×2 change)

| Run | fps | Process CPU | CPU per frame | GPU per draw | Dropped |
| --- | --- | --- | --- | --- | --- |
| smooth (3×3), divisor 2 | 30.0 | 3.3–8.3 % of one core | 0.19–0.47 ms | 1.8–9.1 ms mean | 0–1 per 10 s |
| smooth (3×3), divisor 1 | 60.0 | 4.5–7.5 % | 0.13–0.45 ms | 3.2–4.8 ms | 1 in 30 s |
| fast, divisor 2 | 30.0 | 5.8–5.9 % | 0.19–0.53 ms | 0.4–1.4 ms | 0 |

About 2,000 flakes per monitor; working set 32–35 MB.

- **CPU is not the issue.** Our frame work is well under 0.5 ms; going from 30 to 60
  fps barely changed process CPU.
- **Smooth costs 8–10× the GPU time of fast.** Part of that is the 9 cells per layer
  (cut to 4 by the 2×2 change); part is likely the GPU staying at low clocks under
  such a light load, which stretches the measured times. See the next run.

## Results after the 2×2 change (2026-12-05)

| Run | fps | Process CPU | CPU per frame | GPU per draw | Dropped |
| --- | --- | --- | --- | --- | --- |
| smooth (2×2), divisor 2, 45 s | 30.0 | 1.4–3.9 % | 0.10–0.26 ms | 0.8–6.6 ms mean | 0 |
| fast, divisor 2, 25 s | 30.0 | 0.9–2.2 % | 0.11–0.21 ms | 0.3–3.8 ms mean | 0 |

nvidia-smi during a smooth run: graphics clock steady at 1607 MHz (max 1911), GPU
use 7–8 %, power 36–41 W, against 291 MHz and 11.5 W idle just before.

- **CPU halved** against the first run (1.5 s of CPU over 45 s), and nothing dropped.
- **The GPU ms figure is not a reliable measure.** The same build gave 0.8 ms and
  6.6 ms within ten minutes, and fast quality swung from 0.3 to 3.8 ms with no code
  change. The timestamps include time the GPU spends on other work (DWM, the
  browser in front) between our two queries. Low clocks are not the cause.
- **Power is the number to watch.** Keeping a full-screen animation going holds the
  GPU in a high power state: about +25–30 W on this card, at 7–8 % use. For an app
  that runs all day this matters more than milliseconds. Not all of it may be ours
  (the GPU was also seen at 1607 MHz idle once, probably the browser), so measure
  it again with nothing else open. Levers to try: lower frame rate, fast quality,
  drawing only the rows that have flakes, and smaller swap chains.
