//! The snow: one shared wind and snow field, one overlay per monitor, frame
//! pacing, pausing behind fullscreen windows, and the optional frame stats.
//!
//! The snow field is shared by all monitors and each overlay draws the part of
//! it under its own monitor, so flakes cross from one screen to the next
//! without a seam (where the monitors touch).

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use snowdrift::core::frame_stats::{FrameStats, format_summary};
use snowdrift::core::rng::Rng;
use snowdrift::core::snowfield::{Quality, SnowField, SnowParams, expected_flakes};
use snowdrift::core::wind::{Wind, WindParams};
use windows::Win32::Foundation::{FILETIME, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dxgi::{DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONULL, MONITORINFO,
    MonitorFromWindow,
};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Shell::{
    QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetForegroundWindow, GetWindowRect, IsWindowVisible,
};
use windows::core::{BOOL, Result};

use crate::gpu::{Gpu, SnowConstants};
use crate::overlay::{Monitor, Overlay};

/// Set by the tray window when monitors change; the loop rebuilds the overlays.
pub static DISPLAYS_CHANGED: AtomicBool = AtomicBool::new(false);

const STATS_PERIOD: Duration = Duration::from_secs(10);
const PAUSE_CHECK_PERIOD: Duration = Duration::from_millis(500);

/// Startup options. Until the settings window exists (milestone 3) these come
/// from the command line; see `Options::from_args`.
#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub snow: SnowParams,
    pub wind: WindParams,
    /// Draw every Nth refresh: 1 = refresh rate, 2 = half (default), up to 4.
    pub frame_divisor: u32,
    /// Print frame, CPU and GPU stats every 10 s.
    pub stats: bool,
    pub color: [f32; 3],
}

impl Default for Options {
    fn default() -> Self {
        Self {
            snow: SnowParams::default(),
            wind: WindParams::default(),
            frame_divisor: 2,
            stats: false,
            color: [1.0, 1.0, 1.0],
        }
    }
}

impl Options {
    /// `--stats --divisor N --quality smooth|fast --layers N --density X
    ///  --wind X --gusts X`
    pub fn from_args() -> Self {
        let mut o = Self::default();
        let args: Vec<String> = std::env::args().skip(1).collect();
        let mut it = args.iter();
        while let Some(a) = it.next() {
            let mut num = || it.next().and_then(|v| v.parse::<f64>().ok());
            match a.as_str() {
                "--stats" => o.stats = true,
                "--divisor" => {
                    if let Some(v) = num() {
                        o.frame_divisor = (v as u32).clamp(1, 4);
                    }
                }
                "--quality" => {
                    o.snow.quality = match it.next().map(String::as_str) {
                        Some("fast") => Quality::Fast,
                        _ => Quality::Smooth,
                    }
                }
                "--layers" => {
                    if let Some(v) = num() {
                        o.snow.layers = v as usize;
                    }
                }
                "--density" => {
                    if let Some(v) = num() {
                        o.snow.density = v;
                    }
                }
                "--wind" => {
                    if let Some(v) = num() {
                        o.wind.strength = v;
                    }
                }
                "--gusts" => {
                    if let Some(v) = num() {
                        o.wind.gusts_per_minute = v;
                    }
                }
                other => crate::log(&format!("unknown option {other}")),
            }
        }
        o
    }
}

pub struct App {
    options: Options,
    gpu: Gpu,
    overlays: Vec<Overlay>,
    stats: Vec<FrameStats>,
    last_frame: Vec<Option<Instant>>,
    wind: Wind,
    field: SnowField,
    start: Instant,
    field_time: f64,
    last_pause_check: Instant,
    last_stats: Instant,
    cpu_at_last_stats: u64,
}

impl App {
    pub fn new(options: Options) -> Result<Self> {
        let gpu = Gpu::new(options.snow.quality)?;
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos())
            ^ std::process::id();
        let now = Instant::now();
        let mut app = Self {
            options,
            gpu,
            overlays: Vec::new(),
            stats: Vec::new(),
            last_frame: Vec::new(),
            wind: Wind::new(options.wind, Rng::new(seed)),
            field: SnowField::new(options.snow, seed % 1000),
            start: now,
            field_time: 0.0,
            last_pause_check: now,
            last_stats: now,
            cpu_at_last_stats: process_cpu_100ns(),
        };
        app.build_overlays()?;
        Ok(app)
    }

    fn build_overlays(&mut self) -> Result<()> {
        self.overlays.clear();
        for m in monitors() {
            let r = m.rect;
            crate::log(&format!(
                "monitor {}: {}x{} at {},{}, scale {:.2}, ~{:.0} flakes",
                self.overlays.len(),
                r.right - r.left,
                r.bottom - r.top,
                r.left,
                r.top,
                m.scale,
                expected_flakes(
                    self.field.layers(),
                    f64::from(r.right - r.left) / f64::from(m.scale),
                    f64::from(r.bottom - r.top) / f64::from(m.scale),
                )
            ));
            self.overlays
                .push(Overlay::new(&self.gpu, m, self.options.stats)?);
        }
        self.stats = self
            .overlays
            .iter()
            .map(|_| FrameStats::new(8192))
            .collect();
        self.last_frame = vec![None; self.overlays.len()];
        Ok(())
    }

    /// Rebuilds everything after a GPU reset or a monitor change.
    fn rebuild(&mut self, new_device: bool) -> Result<()> {
        self.overlays.clear();
        if new_device {
            self.gpu = Gpu::new(self.options.snow.quality)?;
        }
        self.build_overlays()
    }

    /// Handles to wait on, and the overlay index each belongs to.
    pub fn wait_handles(
        &self,
        out: &mut Vec<windows::Win32::Foundation::HANDLE>,
        idx: &mut Vec<usize>,
    ) {
        out.clear();
        idx.clear();
        for (i, o) in self.overlays.iter().enumerate() {
            if o.visible {
                out.push(o.waitable());
                idx.push(i);
            }
        }
    }

    /// Draws one frame on overlay `i` (its swap chain is ready for one).
    pub fn frame(&mut self, i: usize) -> Result<()> {
        let t0 = Instant::now();
        let now = t0.duration_since(self.start).as_secs_f64();

        self.wind.advance_to(now);
        let dt = now - self.field_time;
        if dt > 0.0 {
            // A long stall (sleep, paused) resumes smoothly instead of jumping.
            self.field.step(dt.min(0.25), self.wind.speed());
            self.field_time = now;
        }

        let o = &mut self.overlays[i];
        let r = o.monitor.rect;
        let scale = o.monitor.scale;
        let constants = SnowConstants::new(
            self.field.uniforms(),
            self.options.color,
            [r.left as f32 / scale, r.top as f32 / scale],
            scale,
        );
        let result = o.render(&self.gpu, &constants, self.options.frame_divisor);

        if self.options.stats {
            let work = t0.elapsed().as_secs_f64() * 1e6;
            if let Some(prev) = self.last_frame[i] {
                let interval = t0.duration_since(prev).as_secs_f64() * 1e6;
                self.stats[i].record(interval, work);
            }
            let stats = &mut self.stats[i];
            o.collect_gpu_times(&self.gpu, &mut |us| stats.record_gpu(us));
        }
        self.last_frame[i] = Some(t0);

        if let Err(e) = result {
            if e.code() == DXGI_ERROR_DEVICE_REMOVED || e.code() == DXGI_ERROR_DEVICE_RESET {
                crate::log(&format!("GPU device lost ({e}), recreating"));
                return self.rebuild(true);
            }
            return Err(e);
        }
        Ok(())
    }

    /// Periodic work between frames: monitor changes, pausing, stats.
    pub fn housekeeping(&mut self) -> Result<()> {
        if DISPLAYS_CHANGED.swap(false, Ordering::Relaxed) {
            crate::log("displays changed, rebuilding overlays");
            self.rebuild(false)?;
        }
        let now = Instant::now();
        if now.duration_since(self.last_pause_check) >= PAUSE_CHECK_PERIOD {
            self.last_pause_check = now;
            self.update_pause();
        }
        if self.options.stats && now.duration_since(self.last_stats) >= STATS_PERIOD {
            self.print_stats(now);
        }
        Ok(())
    }

    /// Hides the snow on a monitor where a fullscreen window (game, video,
    /// presentation) is in front, and everywhere during exclusive fullscreen
    /// Direct3D or presentation mode.
    fn update_pause(&mut self) {
        let global = unsafe {
            matches!(
                SHQueryUserNotificationState(),
                Ok(s) if s == QUNS_RUNNING_D3D_FULL_SCREEN || s == QUNS_PRESENTATION_MODE
            )
        };
        let fullscreen_on = if global { None } else { fullscreen_monitor() };
        for (i, o) in self.overlays.iter_mut().enumerate() {
            let paused = global || fullscreen_on == Some(o.monitor.handle);
            if paused == o.visible {
                crate::log(&format!(
                    "monitor {i}: {}",
                    if paused {
                        "paused (fullscreen window)"
                    } else {
                        "resumed"
                    }
                ));
                o.set_visible(!paused);
                self.last_frame[i] = None;
            }
        }
    }

    fn print_stats(&mut self, now: Instant) {
        let wall = now.duration_since(self.last_stats).as_secs_f64();
        let cpu = process_cpu_100ns();
        let cpu_pct = (cpu - self.cpu_at_last_stats) as f64 / 1e7 / wall * 100.0;
        self.cpu_at_last_stats = cpu;
        self.last_stats = now;
        crate::log(&format!(
            "process CPU {cpu_pct:.2}% of one core over {wall:.0} s, wind {:+.0} px/s{}",
            self.wind.speed(),
            if self.wind.gusting() { " (gust)" } else { "" }
        ));
        for (i, s) in self.stats.iter_mut().enumerate() {
            crate::log(&format_summary(&format!("  monitor {i}"), &s.summary()));
            s.reset();
        }
    }
}

fn monitors() -> Vec<Monitor> {
    unsafe extern "system" fn collect(h: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
        unsafe {
            let list = &mut *(data.0 as *mut Vec<Monitor>);
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(h, &mut info).as_bool() {
                let (mut dx, mut dy) = (96u32, 96u32);
                let _ = GetDpiForMonitor(h, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
                list.push(Monitor {
                    handle: h,
                    rect: info.rcMonitor,
                    scale: dx as f32 / 96.0,
                });
            }
            BOOL(1)
        }
    }
    let mut list: Vec<Monitor> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(collect),
            LPARAM(&mut list as *mut _ as isize),
        );
    }
    list
}

/// The monitor that the foreground window fills completely, if any.
fn fullscreen_monitor() -> Option<HMONITOR> {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_invalid() || !IsWindowVisible(fg).as_bool() || is_shell_window(fg) {
            return None;
        }
        let mut wr = RECT::default();
        GetWindowRect(fg, &mut wr).ok()?;
        let mon = MonitorFromWindow(fg, MONITOR_DEFAULTTONULL);
        if mon.is_invalid() {
            return None;
        }
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(mon, &mut info).as_bool() {
            return None;
        }
        let m = info.rcMonitor;
        let covers =
            wr.left <= m.left && wr.top <= m.top && wr.right >= m.right && wr.bottom >= m.bottom;
        covers.then_some(mon)
    }
}

/// The desktop and the taskbar can be foreground and cover the screen.
fn is_shell_window(hwnd: HWND) -> bool {
    let mut buf = [0u16; 64];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    let class = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
    matches!(
        class.as_str(),
        "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
    )
}

/// User + kernel CPU time of this process, in 100 ns units.
fn process_cpu_100ns() -> u64 {
    let mut c = FILETIME::default();
    let mut e = FILETIME::default();
    let mut k = FILETIME::default();
    let mut u = FILETIME::default();
    unsafe {
        if GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u).is_err() {
            return 0;
        }
    }
    let t = |f: FILETIME| (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime);
    t(k) + t(u)
}
