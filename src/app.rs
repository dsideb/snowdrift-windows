//! The snow: one shared wind and snow field, one overlay per monitor, frame
//! pacing, pausing behind fullscreen windows, and the optional frame stats.
//!
//! The snow field is shared by all monitors and each overlay draws the part of
//! it under its own monitor, so flakes cross from one screen to the next
//! without a seam (where the monitors touch).

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use snowdrift::core::bottom_pile::BottomPile;
use snowdrift::core::drag::Drag;
use snowdrift::core::falls::{Fall, FallStart, MAX_FALLS};
use snowdrift::core::frame_stats::{FrameStats, format_summary};
use snowdrift::core::heightmap::{PILE_STEP_SECONDS, snowfall_rate};
use snowdrift::core::layers::{LayerMasks, Split, layer_masks};
use snowdrift::core::ledges::{Ledges, WindowInfo};
use snowdrift::core::particles::{self, style_per_mpx};
use snowdrift::core::pause::{PauseReason, PauseState};
use snowdrift::core::pile_state::{KeptPiles, SavedMonitor, SavedPiles, SavedWindow, worth_saving};
use snowdrift::core::retry::Retry;
use snowdrift::core::rng::Rng;
use snowdrift::core::santa::{Area, Pose, SANTA_SHEET, Santa};
use snowdrift::core::settings::{BuiltIn, Settings};
use snowdrift::core::snowfield::{SnowField, Style};
use snowdrift::core::spans::Rect;
use snowdrift::core::spindrift::{MAX_INTENSITY, Spindrift};
use snowdrift::core::wind::Wind;
use windows::Win32::Foundation::{FILETIME, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplayMonitors, EnumDisplaySettingsW, GetMonitorInfoW,
    HDC, HMONITOR, MONITOR_DEFAULTTONULL, MONITORINFO, MONITORINFOEXW, MonitorFromWindow,
};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Shell::{
    QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetForegroundWindow, GetWindowRect, IsWindowVisible, MONITORINFOF_PRIMARY,
    SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};
use windows::core::{BOOL, Result};

use crate::gpu::{
    FallConstants, Gpu, LIP, LedgeConstants, LedgeWindowConstants, MAX_OCCLUDERS, SIDE_OVERHANG,
    SnowConstants,
};

/// The overhang of the snow on windows changes slowly: redrawn this often, s.
const OVERHANG_REDRAW: f64 = 0.1;
use crate::ledge_window::LedgeWindow;
use crate::overlay::{Monitor, Overlay};

/// Set by the tray window (UI thread) when monitors change; the snow thread
/// rebuilds the overlays.
pub static DISPLAYS_CHANGED: AtomicBool = AtomicBool::new(false);

/// Set by the tray window when a taskbar or app bar moved, or started or
/// stopped hiding itself; the snow thread reads the work areas again.
pub static WORK_AREA_CHANGED: AtomicBool = AtomicBool::new(false);

const STATS_PERIOD: Duration = Duration::from_secs(10);
const PAUSE_CHECK_PERIOD: Duration = Duration::from_millis(500);
/// How often a pile layer outside the desktop tries to get back in.
const DESKTOP_RETRY_PERIOD: Duration = Duration::from_secs(3);
/// About two minutes of tries.
const DESKTOP_RETRIES: u32 = 40;
/// The piles are saved this often (if they changed), on quit and as Windows
/// signs out, so a crash or power cut loses little.
const PILE_SAVE_PERIOD: Duration = Duration::from_secs(300);

/// Command-line options. Tuning flags override the saved settings for this
/// run only (they are never saved), for measuring.
#[derive(Clone, Debug)]
pub struct Options {
    pub settings: Settings,
    /// Print frame, CPU and GPU stats every 10 s.
    pub stats: bool,
    /// False when a tuning flag was given.
    pub save: bool,
    /// `--write-icon <path>`: write snowdrift.ico and exit (used by packaging).
    pub write_icon: Option<std::path::PathBuf>,
    /// `--settings`: open the settings window at start.
    pub open_settings: bool,
    /// `--render-scale X` (0.25..1): draw at X times the monitor resolution.
    pub render_scale: f32,
    /// `--empty`: draw no flakes (measures the cost of presenting alone).
    pub empty: bool,
    /// `--seed N`: the same snow, wind, piles and Santa on every run (benchmarks).
    pub seed: Option<u32>,
    /// `--faint-cut X`: Realistic flakes fainter than this peak opacity are
    /// not drawn, in place of the Far distance setting's cut, to compare values.
    pub faint_cut: Option<f32>,
    /// `--wind-log`: a line a second with the wind and spindrift, so a
    /// benchmark can line GPU samples up with the gusts.
    pub wind_log: bool,
}

impl Options {
    /// `--stats --preset NAME --seed N --divisor N --style classic|realistic
    ///  --sway X --rotation X --amount X --density X --wind X --gusts X --wind-randomness X
    ///  --pile-growth X --no-pile --no-santa --wind-log
    ///  --faint-cut X --settings
    ///  --write-icon PATH`.
    /// Flags apply in order, so put `--preset` first.
    pub fn from_args(saved: Settings) -> Self {
        let mut o = Self {
            settings: saved,
            stats: false,
            save: true,
            write_icon: None,
            open_settings: false,
            render_scale: 1.0,
            empty: false,
            seed: None,
            faint_cut: None,
            wind_log: false,
        };
        let s = &mut o.settings;
        let args: Vec<String> = std::env::args().skip(1).collect();
        let mut it = args.iter();
        while let Some(a) = it.next() {
            let mut num = || it.next().and_then(|v| v.parse::<f64>().ok());
            match a.as_str() {
                "--stats" => o.stats = true,
                "--settings" => o.open_settings = true,
                "--empty" => {
                    o.empty = true;
                    o.save = false;
                }
                "--render-scale" => {
                    if let Some(v) = num() {
                        o.render_scale = (v as f32).clamp(0.25, 1.0);
                        o.save = false;
                    }
                }
                "--write-icon" => o.write_icon = it.next().map(Into::into),
                "--divisor" => {
                    if let Some(v) = num() {
                        s.frame_divisor = v as u32;
                        o.save = false;
                    }
                }
                "--style" => {
                    s.snow.style = match it.next().map(String::as_str) {
                        Some("realistic") => Style::Realistic,
                        _ => Style::Classic,
                    };
                    o.save = false;
                }
                "--sway" => {
                    if let Some(v) = num() {
                        s.snow.sway = v;
                        o.save = false;
                    }
                }
                "--rotation" => {
                    if let Some(v) = num() {
                        s.snow.rotation = v;
                        o.save = false;
                    }
                }
                "--amount" => {
                    if let Some(v) = num() {
                        s.snow.amount = v;
                        o.save = false;
                    }
                }
                // The Amount of snow on its old (before 0.17) scale.
                "--density" => {
                    if let Some(v) = num() {
                        s.snow.amount = particles::amount_from_density(v);
                        o.save = false;
                    }
                }
                "--wind" => {
                    if let Some(v) = num() {
                        s.wind.strength = v;
                        o.save = false;
                    }
                }
                "--pile-growth" => {
                    if let Some(v) = num() {
                        s.pile.params.growth = v;
                        o.save = false;
                    }
                }
                "--no-pile" => {
                    s.pile.bottom = false;
                    o.save = false;
                }
                "--preset" => {
                    // A built-in preset by name, spaces or dashes, any case:
                    // "Snug at home", snug-at-home. Unpaused, for benchmarks.
                    let want = it.next().map(|v| v.to_lowercase().replace('-', " "));
                    match BuiltIn::ALL
                        .into_iter()
                        .find(|b| Some(b.name().to_lowercase()) == want)
                    {
                        Some(b) => {
                            s.apply_preset(&b.settings());
                            s.paused = false;
                        }
                        None => crate::log(&format!("unknown preset {want:?}")),
                    }
                    o.save = false;
                }
                "--seed" => {
                    o.seed = num().map(|v| v as u32);
                    o.save = false;
                }
                "--wind-randomness" => {
                    if let Some(v) = num() {
                        s.wind.randomness = v;
                        o.save = false;
                    }
                }
                "--wind-log" => o.wind_log = true,
                "--faint-cut" => {
                    if let Some(v) = num() {
                        o.faint_cut = Some((v as f32).clamp(0.0, 0.5));
                        o.save = false;
                    }
                }
                "--no-santa" => {
                    s.santa.enabled = false;
                    o.save = false;
                }
                "--gusts" => {
                    if let Some(v) = num() {
                        s.wind.gusts_per_minute = v;
                        o.save = false;
                    }
                }
                other => crate::log(&format!("unknown option {other}")),
            }
        }
        o.settings = o.settings.sanitized();
        o
    }
}

pub struct App {
    settings: Settings,
    render_scale: f32,
    empty: bool,
    /// Frame stats on: `--stats`, or the debug-stats setting.
    stats_on: bool,
    /// Started with `--stats` (always on, printed to the console).
    stats_arg: bool,
    /// `--wind-log`, and when it last wrote.
    wind_log: bool,
    last_wind_log: Instant,
    /// False in a run with tuning flags: the piles are not saved.
    save: bool,
    /// After an error (a lost GPU device above all): when to rebuild. Until
    /// then there are no overlays and nothing is drawn.
    down_until: Option<Instant>,
    retry: Retry,
    on_battery: bool,
    /// Windows animations were off at the last pause check.
    animations_off: bool,
    gpu: Gpu,
    overlays: Vec<Overlay>,
    stats: Vec<FrameStats>,
    last_frame: Vec<Option<Instant>>,
    wind: Wind,
    field: SnowField,
    start: Instant,
    field_time: f64,
    last_pause_check: Instant,
    /// Last try to move pile layers that fell back to ordinary windows into
    /// the desktop (Explorer was not ready yet, e.g. just after a restart).
    last_desktop_retry: Instant,
    /// Tries left before giving up (a desktop that is not Explorer's).
    desktop_retries: u32,
    last_stats: Instant,
    cpu_at_last_stats: u64,
    seed: u32,
    /// Each overlay's bottom pile (None: piles off).
    piles: Vec<Option<BottomPile>>,
    /// Each overlay's neighbours (left, right): monitors that continue the
    /// screen there with the same bottom edge, so the pile runs on.
    neighbours: Vec<[Option<usize>; 2]>,
    /// Snow streaming off the piles in strong wind (shared, like the wind).
    drift: Spindrift,
    /// Window event hooks: snow on windows, the bottom pile behind windows,
    /// pausing under maximised windows. Unhooked when the app is dropped.
    _hooks: crate::wintrack::Hooks,
    /// Monitors whose front window is maximised or fills them (from the last scan).
    filled: Vec<HMONITOR>,
    /// Per overlay: the spindrift was on at the pile layer's last draw.
    pile_layer_drift_on: Vec<bool>,
    /// Which snow layers the overlays and the desktop layers draw.
    masks: LayerMasks,
    /// Santa, while santa-enabled is on and his sprite loaded.
    santa: Option<Santa>,
    /// Where he is now (physical px, virtual screen), if in the sky.
    santa_pose: Option<Pose>,
    /// Field time of his last step.
    santa_time: f64,
    /// Per overlay: Santa was in its desktop layer at its last draw.
    santa_drawn: Vec<bool>,
    /// Snow on window tops.
    ledges: Ledges,
    /// The windows on screen at the last scan, bottom first.
    windows: Vec<WindowInfo>,
    /// Bumped whenever what the overlays draw of the ledges changes.
    ledge_version: u64,
    /// The window being dragged, for drawing it where it is about to be.
    drag: Option<Drag>,
    /// Each ledge's own window, stacked right above the window it lies on.
    ledge_windows: Vec<(u64, LedgeWindow)>,
    /// Windows whose snow window could not be made or placed: no snow drawn
    /// on them (instead of all snow windows failing every frame) until they
    /// go away.
    ledge_failed: Vec<u64>,
    /// Snow crumbling off windows.
    falls: Vec<Fall>,
    /// Falls started since the last stats line.
    crumbled: u32,
    /// Snowfall under the current snow settings, px of pile height per second.
    pile_rate: f64,
    last_pile_step: Instant,
    pile_steps: u32,
    pile_uploads: u32,
    pile_work_max_us: f64,
    /// The piles of displays that went away while the app runs, and, during
    /// a rebuild, of all of them.
    kept_piles: KeptPiles<BottomPile>,
    /// Bottom piles saved by an earlier run on displays not shown since.
    saved_piles: Vec<SavedMonitor>,
    /// When the piles were last saved, and what was written.
    last_pile_save: Instant,
    last_piles: Option<SavedPiles>,
}

impl App {
    pub fn new(options: Options) -> Result<Self> {
        let settings = options.settings;
        let gpu = Gpu::new(options.faint_cut)?;
        // A run with tuning flags neither saves nor restores the piles.
        let saved = if options.save {
            crate::piles_file::load()
        } else {
            None
        }
        .unwrap_or_default();
        let seed = options.seed.unwrap_or_else(|| {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.subsec_nanos())
                ^ std::process::id()
        });
        let now = Instant::now();
        let mut app = Self {
            settings,
            render_scale: options.render_scale,
            empty: options.empty,
            stats_on: options.stats || settings.debug_stats,
            stats_arg: options.stats,
            wind_log: options.wind_log,
            last_wind_log: now,
            save: options.save,
            down_until: None,
            retry: Retry::default(),
            on_battery: false,
            animations_off: false,
            gpu,
            overlays: Vec::new(),
            stats: Vec::new(),
            last_frame: Vec::new(),
            wind: Wind::new(settings.wind, Rng::new(seed)),
            field: SnowField::new(settings.snow, seed % 1000),
            start: now,
            field_time: 0.0,
            last_pause_check: now,
            last_desktop_retry: now,
            desktop_retries: DESKTOP_RETRIES,
            last_stats: now,
            cpu_at_last_stats: process_cpu_100ns(),
            seed,
            piles: Vec::new(),
            neighbours: Vec::new(),
            drift: Spindrift::default(),
            _hooks: crate::wintrack::Hooks::install(),
            filled: Vec::new(),
            pile_layer_drift_on: Vec::new(),
            masks: LayerMasks::default(),
            santa: None,
            santa_pose: None,
            santa_time: 0.0,
            santa_drawn: Vec::new(),
            ledges: {
                let mut l = Ledges::new(settings.pile.window_params(), seed);
                l.set_follow(!settings.pile.window_crumble);
                l
            },
            windows: Vec::new(),
            ledge_version: 0,
            drag: None,
            ledge_windows: Vec::new(),
            ledge_failed: Vec::new(),
            falls: Vec::new(),
            crumbled: 0,
            pile_rate: 0.0,
            last_pile_step: now,
            pile_steps: 0,
            pile_uploads: 0,
            pile_work_max_us: 0.0,
            kept_piles: KeptPiles::default(),
            saved_piles: saved.monitors,
            last_pile_save: now,
            last_piles: None,
        };
        app.ledges.restore(
            saved
                .windows
                .into_iter()
                .map(|w| (w.id, w.rect, w.heights))
                .collect(),
        );
        app.pile_rate = snowfall_rate(app.field.layers());
        app.masks = masks_for(&settings);
        app.sync_santa(false);
        app.build_overlays()?;
        // The screen starts empty and the snow falls in from the top.
        app.field.fall_in();
        Ok(app)
    }

    fn build_overlays(&mut self) -> Result<()> {
        self.release_overlays();
        let all = monitors();
        let chosen = self.settings.monitors;
        let mut shown: Vec<Monitor> = Vec::new();
        let mut rest: Vec<Monitor> = Vec::new();
        for m in all {
            if chosen.includes(m.number, m.primary) {
                shown.push(m);
            } else {
                rest.push(m);
            }
        }
        if shown.is_empty() {
            // The chosen monitors are not connected: snow everywhere rather than nowhere.
            crate::log(&format!(
                "no connected monitor matches enabled-on-monitors = {}, using all",
                chosen.to_text()
            ));
            shown = rest;
        } else {
            for m in &rest {
                crate::log(&format!(
                    "display {}: no snow (enabled-on-monitors)",
                    m.number
                ));
            }
        }
        for m in shown {
            let r = m.rect;
            crate::log(&format!(
                "monitor {}: {}x{} at {},{}, scale {:.2}, ~{:.0} flakes",
                self.overlays.len(),
                r.right - r.left,
                r.bottom - r.top,
                r.left,
                r.top,
                m.scale,
                style_per_mpx(self.settings.snow.style, self.settings.snow.amount)
                    * f64::from(r.right - r.left)
                    * f64::from(r.bottom - r.top)
                    / f64::from(m.scale * m.scale)
                    / 1.0e6
            ));
            let i = self.overlays.len();
            let width = f64::from(m.logical_size().0);
            let number = m.number;
            // Made first: if it fails, the pile stays with the kept ones.
            let overlay = Overlay::new(&self.gpu, m, self.stats_on, self.render_scale)?;
            let pile = self.pile_for(i, number, width);
            self.piles.push(pile);
            self.overlays.push(overlay);
        }
        // Snow falling in starts at the top of the highest monitor and ends
        // past the bottom of the lowest.
        let (left, top, right, bottom) = self.overlays.iter().fold(
            (f64::MAX, f64::MAX, f64::MIN, f64::MIN),
            |(l, t, r, b), o| {
                let s = f64::from(o.monitor.scale);
                (
                    l.min(f64::from(o.rect.left) / s),
                    t.min(f64::from(o.rect.top) / s),
                    r.max(f64::from(o.rect.right) / s),
                    b.max(f64::from(o.rect.bottom) / s),
                )
            },
        );
        self.field.set_area(left, top, right, bottom);
        self.neighbours = neighbours(&self.overlays);
        self.apply_seams();
        self.update_pile_layers()?;
        self.stats = self
            .overlays
            .iter()
            .map(|_| FrameStats::new(8192))
            .collect();
        self.last_frame = vec![None; self.overlays.len()];
        self.pile_layer_drift_on = vec![false; self.overlays.len()];
        self.santa_drawn = vec![false; self.overlays.len()];
        Ok(())
    }

    /// Drops every overlay and window-snow window. Their piles are kept by
    /// display number, for when that display is shown again.
    fn release_overlays(&mut self) {
        for (o, pile) in self.overlays.drain(..).zip(self.piles.drain(..)) {
            if let Some(p) = pile {
                self.kept_piles.put(o.monitor.number, p);
            }
        }
        self.neighbours.clear();
        self.ledge_windows.clear();
        // A window that failed may do better with the new device.
        self.ledge_failed.clear();
    }

    /// The pile for display `number`, `width` logical px wide: its own from
    /// before (a monitor change, a GPU reset, unplugged for a while), else
    /// the one the last run saved at this width, else a new one. At a new
    /// scale, resolution or orientation the heights are stretched to the new
    /// width (a pile has the same number of samples at any width).
    fn pile_for(&mut self, index: usize, number: u32, width: f64) -> Option<BottomPile> {
        let kept = self.kept_piles.take(number);
        let saved = self
            .saved_piles
            .iter()
            .position(|m| m.number == number)
            .map(|k| self.saved_piles.swap_remove(k));
        let mut new = self.new_pile(index, width)?;
        match (kept, saved) {
            (Some(mut p), _) if (p.width() - width).abs() < 0.5 => {
                // The settings may have changed while it was away.
                let s = self.settings.pile;
                p.set_params(s.params, s.min_depth);
                p.mark_dirty();
                return Some(p);
            }
            (Some(p), _) => {
                new.load(p.heights());
            }
            (None, Some(m)) if m.fits(width) => {
                new.load(&m.heights);
            }
            _ => {}
        }
        Some(new)
    }

    fn new_pile(&self, index: usize, width: f64) -> Option<BottomPile> {
        let p = self.settings.pile;
        p.bottom.then(|| {
            let seed = self
                .seed
                .wrapping_add(index as u32)
                .wrapping_mul(0x9e37_79b9);
            BottomPile::new(width, p.params, p.min_depth, Rng::new(seed))
        })
    }

    /// Starts or stops Santa to match the settings; `soon`: he was just
    /// switched on, so he flies within a few seconds.
    fn sync_santa(&mut self, soon: bool) {
        let s = self.settings.santa;
        if !s.enabled || !self.gpu.has_santa() {
            self.santa = None;
            self.santa_pose = None;
            return;
        }
        match &mut self.santa {
            Some(santa) => santa.set_params(s.params),
            None => {
                self.santa = Some(Santa::new(s.params, self.seed ^ 0x5a17_a000, soon));
                self.santa_time = self.field_time;
            }
        }
    }

    /// Moves Santa (once a frame), starting a flight over the monitors that
    /// are not paused when one is due.
    fn step_santa(&mut self, now: f64) {
        let Some(santa) = &mut self.santa else {
            return;
        };
        let dt = (now - self.santa_time).clamp(0.0, 0.25);
        self.santa_time = now;
        let chosen = self.settings.santa.monitors;
        let areas: Vec<Area> = if santa.flying() || santa.wait() <= dt {
            let visible = || self.overlays.iter().filter(|o| o.visible);
            // None of his monitors has snow: he flies over the ones that do.
            let any = visible().any(|o| chosen.includes(o.monitor.number, o.monitor.primary));
            visible()
                .filter(|o| !any || chosen.includes(o.monitor.number, o.monitor.primary))
                .map(|o| Area {
                    rect: rect(o.monitor.work),
                    scale: f64::from(o.monitor.scale),
                })
                .collect()
        } else {
            Vec::new()
        };
        let was_flying = santa.flying();
        // The wind as the front snow layer feels it (logical px/s).
        self.santa_pose = santa.step(dt, self.wind.speed(), &areas);
        if santa.flying() && !was_flying {
            crate::log("Santa takes off");
        }
    }

    /// Santa's rectangle in a desktop layer at `layer` (physical px), in its
    /// logical px, and his frame constants; None when he is not over it.
    fn santa_in(&self, layer: RECT, scale: f32) -> Option<([f32; 4], [f32; 4])> {
        let p = self.santa_pose?;
        if p.x >= layer.right
            || p.x + p.width <= layer.left
            || p.y >= layer.bottom
            || p.y + p.height <= layer.top
        {
            return None;
        }
        let rect = [
            (p.x - layer.left) as f32 / scale,
            (p.y - layer.top) as f32 / scale,
            p.width as f32 / scale,
            p.height as f32 / scale,
        ];
        // Sheet px per drawn px: above 1 the mipmaps keep him smooth.
        let lod = (SANTA_SHEET.frame_width as f32 / p.width.max(1) as f32)
            .log2()
            .max(0.0);
        let frame = [
            p.frame as f32,
            SANTA_SHEET.frames as f32,
            if p.mirrored { 1.0 } else { 0.0 },
            lod,
        ];
        Some((rect, frame))
    }

    /// Gives each monitor a pile layer tall enough for the deepest pile and
    /// its highest spindrift, or none while piles are off.
    fn update_pile_layers(&mut self) -> Result<()> {
        let p = self.settings.pile;
        let logical = if p.bottom {
            p.params.max_depth.max(p.min_depth)
                + 2.0
                + f64::from(p.haze.height_max.max(p.streams.height_max)) * MAX_INTENSITY.sqrt()
                + 2.0
        } else {
            0.0
        };
        // Falling snow behind windows or Santa: the whole monitor.
        let full = self.masks.any_desk() || self.santa.is_some();
        for o in &mut self.overlays {
            let height = if full {
                o.monitor.rect.bottom - o.monitor.rect.top
            } else {
                (logical * f64::from(o.monitor.scale)).ceil() as i32
            };
            o.set_pile_layer(&self.gpu, height)?;
            o.set_pacer(self.masks.any_desk());
        }
        crate::stacking::keep_above_desktop(
            self.overlays
                .iter()
                .filter_map(|o| o.pile_layer.as_ref())
                .filter(|l| !l.in_desktop)
                .map(|l| l.hwnd()),
        );
        Ok(())
    }

    /// Applies the pile settings to every monitor.
    fn apply_pile(&mut self) {
        let p = self.settings.pile;
        if !p.bottom {
            self.kept_piles.clear();
        }
        for i in 0..self.overlays.len() {
            if !p.bottom {
                self.piles[i] = None;
            } else if let Some(pile) = &mut self.piles[i] {
                pile.set_params(p.params, p.min_depth);
            } else {
                let width = f64::from(self.overlays[i].monitor.logical_size().0);
                self.piles[i] = self.new_pile(i, width);
            }
        }
        self.apply_seams();
    }

    fn apply_seams(&mut self) {
        for (pile, n) in self.piles.iter_mut().zip(&self.neighbours) {
            if let Some(pile) = pile {
                pile.set_seams(n[0].is_some(), n[1].is_some());
            }
        }
    }

    /// Steps every visible monitor's pile (every PILE_STEP_SECONDS). Paused
    /// monitors keep their pile as it is: no growth, no melting.
    fn step_piles(&mut self) {
        let t0 = Instant::now();
        let time = self.field.uniforms().time;
        let wind = self.wind.speed();
        // Piles of running monitors that meet run on into each other: no
        // hard drop at the seam (it shows from this step on).
        for i in 0..self.piles.len() {
            let Some(j) = self.neighbours[i][1] else {
                continue;
            };
            if i == j || !self.overlays[i].visible || !self.overlays[j].visible {
                continue;
            }
            let (left, right) = if i < j {
                let (a, b) = self.piles.split_at_mut(j);
                (&mut a[i], &mut b[0])
            } else {
                let (a, b) = self.piles.split_at_mut(i);
                (&mut b[0], &mut a[j])
            };
            if let (Some(left), Some(right)) = (left, right) {
                BottomPile::join(left, right);
            }
        }
        for (o, pile) in self.overlays.iter().zip(&mut self.piles) {
            // At startup a pile grows once the first snow got down to it.
            let ground = f64::from(o.rect.bottom) / f64::from(o.monitor.scale);
            if let Some(pile) = pile
                && o.visible
                && self.field.snow_reached(ground)
            {
                pile.step(PILE_STEP_SECONDS, self.pile_rate, wind, time);
                self.pile_steps += 1;
            }
        }
        // Snow blown past a seam lands on the neighbour's pile.
        for i in 0..self.piles.len() {
            let Some(spill) = self.piles[i].as_mut().map(BottomPile::take_spill) else {
                continue;
            };
            for (side, volume) in spill.into_iter().enumerate() {
                if let Some(j) = self.neighbours[i][side]
                    && let Some(next) = &mut self.piles[j]
                {
                    next.receive(1 - side, volume);
                }
            }
        }
        if self.overlays.iter().any(|o| o.visible) {
            // At startup windows get snow once the first snow reached the
            // bottom of the screens.
            if self.settings.pile.windows && self.field.snow_reached(f64::MAX) {
                self.ledges.step(
                    PILE_STEP_SECONDS,
                    self.pile_rate,
                    wind,
                    time,
                    crate::wintrack::grabbed(),
                );
            }
            // Safety net for changes no event announced.
            crate::wintrack::mark_dirty();
        }
        self.pile_work_max_us = self.pile_work_max_us.max(t0.elapsed().as_secs_f64() * 1e6);
    }

    /// Scans the windows again if they changed, and notes ledge changes for
    /// upload. True when the monitors to pause under a maximised window changed.
    fn refresh_windows(&mut self) -> bool {
        let mut filled_changed = false;
        if crate::wintrack::take_dirty() {
            let monitors: Vec<(RECT, f32)> = self
                .overlays
                .iter()
                .map(|o| (o.monitor.rect, o.monitor.scale))
                .collect();
            let scale_at = |x: i32, y: i32| {
                monitors
                    .iter()
                    .find(|(r, _)| x >= r.left && x < r.right && y >= r.top && y < r.bottom)
                    .map_or(1.0, |m| m.1)
            };
            let snap = crate::wintrack::snapshot(&scale_at);
            let sky: Vec<Rect> = self.overlays.iter().map(|o| rect(o.monitor.work)).collect();
            let hidden = snap.hidden;
            if self.settings.pile.windows {
                self.ledges
                    .update(&snap.windows, &sky, |id| hidden.contains(&id));
                let falls = self.ledges.take_falls();
                if !falls.is_empty() {
                    self.start_falls(falls, &snap.windows);
                }
            }
            if snap.filled != self.filled {
                self.filled = snap.filled;
                filled_changed = true;
            }
            if snap.windows != self.windows {
                self.windows = snap.windows;
                self.ledge_version += 1;
            }
            self.track_drag();
        }
        if self.drag.is_some() {
            // Drawn ahead of the last scan: new data every frame while it lasts.
            self.ledge_version += 1;
        }
        let mut changed = false;
        for l in self.ledges.iter_mut() {
            changed |= l.pile.take_dirty();
        }
        if changed {
            self.ledge_version += 1;
        }
        filled_changed
    }

    /// Keeps each ledge's own window in place right above its window, and
    /// redraws the ones whose snow changed or is easing in. Fails only when
    /// the GPU device is lost: anything else leaves one window bare.
    fn draw_ledge_windows(&mut self) -> Result<()> {
        if !self.settings.pile.windows {
            self.ledge_windows.clear();
            return Ok(());
        }
        let time = self.field.uniforms().time;
        let now = self.start.elapsed().as_secs_f64();
        let follow = !self.settings.pile.window_crumble;
        let depth = self.settings.pile.window_max_depth.ceil() as f32 + 2.0;
        let version = self.ledge_version;
        let mut keep: Vec<(u64, LedgeWindow)> = Vec::with_capacity(self.ledges.len());
        let mut old = std::mem::take(&mut self.ledge_windows);
        let ledges = &self.ledges;
        self.ledge_failed
            .retain(|id| ledges.iter().any(|l| l.id == *id));
        for l in self.ledges.iter() {
            let top = l.pile.top();
            if l.parked {
                // On another virtual desktop: its snow window stays with it.
                if let Some(k) = old.iter().position(|(id, _)| *id == l.id) {
                    let (id, mut w) = old.swap_remove(k);
                    if w.park(now) {
                        keep.push((id, w));
                    }
                }
                continue;
            }
            if top <= 0.0
                || l.pile.peak() <= snowdrift::core::ledges::EMPTY
                || self.ledge_failed.contains(&l.id)
            {
                continue;
            }
            let scale = l.scale.max(0.1);
            let height = (depth * scale).ceil() as i32;
            // Room for the snow overhanging the ends and the top edge.
            let pad_x = (SIDE_OVERHANG * scale).ceil() as i32 + 1;
            let pad_y = (LIP * scale).ceil() as i32 + 1;
            let rect = Rect {
                x: l.rect.x - pad_x,
                y: l.rect.y - height,
                width: l.rect.width + 2 * pad_x,
                height: height + pad_y,
            };
            let owner = HWND(l.id as usize as *mut std::ffi::c_void);
            // One window's failure (an elevated app refusing a step) leaves
            // it bare; the others go on.
            let w = match old.iter().position(|(id, _)| *id == l.id) {
                Some(k) => Ok(old.swap_remove(k).1),
                None => LedgeWindow::new(&self.gpu, rect, owner),
            };
            let w = w.and_then(|mut w| {
                w.parked_at = None;
                w.place(&self.gpu, owner, l.rect, rect, follow)?;
                Ok(w)
            });
            let mut w = match w {
                Ok(w) => w,
                Err(e) => {
                    if self.gpu.lost() {
                        return Err(e);
                    }
                    crate::log(&format!("window snow: none on window {:#x}: {e}", l.id));
                    self.ledge_failed.push(l.id);
                    continue;
                }
            };
            let progress = l.pile.blend_progress(time);
            let blending = progress < 1.0;
            // Redrawn when the snow changed, while it eases in, and a few
            // times a second for the slowly changing overhang.
            let stale = match w.drawn {
                Some((v, b, at)) => v != version || b || now - at >= OVERHANG_REDRAW,
                None => true,
            };
            if blending || stale {
                let geom = [
                    l.rect.width as f32 / scale,
                    height as f32 / scale,
                    scale,
                    top,
                ];
                let pad = [
                    pad_x as f32 / scale,
                    pad_y as f32 / scale,
                    (now % 4096.0) as f32,
                    (l.id % 997) as f32,
                ];
                let c =
                    LedgeWindowConstants::new(geom, progress, pad, l.pile.target(), l.pile.prev());
                if let Err(e) = w.draw(&self.gpu, &c) {
                    if self.gpu.lost() {
                        return Err(e);
                    }
                    crate::log(&format!("window snow: not drawn on {:#x}: {e}", l.id));
                    self.ledge_failed.push(l.id);
                    continue;
                }
                w.drawn = Some((version, blending, now));
            }
            keep.push((l.id, w));
        }
        // The rest (gone, parked, bare) go with `old`.
        drop(old);
        self.ledge_windows = keep;
        Ok(())
    }

    /// Follows the window being dragged with the mouse (see core/drag.rs).
    fn track_drag(&mut self) {
        let now = self.start.elapsed().as_secs_f64();
        let found = crate::wintrack::grabbed()
            .and_then(|id| self.windows.iter().find(|w| w.id == id))
            .map(|w| (w.id, w.rect));
        match (found, &mut self.drag) {
            (None, None) => {}
            (None, Some(_)) => {
                // Let go: draw it where it is.
                self.drag = None;
                self.ledge_version += 1;
            }
            (Some((id, r)), Some(d)) if d.id == id => d.seen(r, now),
            (Some((id, r)), _) => self.drag = Some(Drag::new(id, r, now)),
        }
    }

    /// Where window `id` may be on screen at `now`, for hiding the snow
    /// under it: more than its frame while it is dragged (see core/drag.rs).
    fn cover_rect(&self, id: u64, r: Rect, now: f64) -> Rect {
        match &self.drag {
            Some(d) if d.id == id => d.cover(now),
            _ => r,
        }
    }

    /// Starts the snow that let go falling (unless crumbling is off: then it
    /// just goes). `now_on_screen`: the windows after the change, bottom first.
    fn start_falls(&mut self, starts: Vec<FallStart>, now_on_screen: &[WindowInfo]) {
        if !self.settings.pile.window_crumble {
            return;
        }
        let now = self.start.elapsed().as_secs_f64();
        let wind = self.wind.speed() as f32;
        for start in starts {
            // Windows above it hide its snow: those above the window now, or,
            // when it is gone, those that were above it.
            let above = |list: &[WindowInfo]| -> Option<Vec<u64>> {
                let i = list.iter().position(|w| w.id == start.id)?;
                Some(list[i + 1..].iter().rev().map(|w| w.id).collect())
            };
            let above = above(now_on_screen)
                .or_else(|| above(&self.windows))
                .unwrap_or_default();
            if let Some(last) = self.falls.iter_mut().rev().find(|f| f.start.id == start.id)
                && last.merge(&start, now)
            {
                continue;
            }
            if self.falls.len() >= MAX_FALLS * 2 {
                // A long live resize: drop the oldest, nearly gone by now.
                self.falls.remove(0);
            }
            self.seed = self
                .seed
                .wrapping_mul(1_664_525)
                .wrapping_add(1_013_904_223);
            self.falls.push(Fall {
                start,
                time: now,
                wind,
                push: [0.0, 0.0],
                seed: (self.seed >> 8) as f32 % 997.0,
                above,
            });
            self.crumbled += 1;
        }
    }

    /// Moves the falls on to `now` (s): ends finished ones, measures the
    /// windows' push once.
    fn advance_falls(&mut self, now: f64) {
        self.falls.retain(|f| !f.done(now));
        let windows = &self.windows;
        for f in &mut self.falls {
            if f.start.moved_to.is_some() {
                let pos = windows
                    .iter()
                    .find(|w| w.id == f.start.id)
                    .map(|w| (w.rect.x, w.rect.y));
                f.measure_push(now, pos);
            }
        }
    }

    /// What overlay `o` draws of the falling snow at `now`, or None when
    /// nothing falls there and nothing did at the last upload.
    fn fall_constants(&self, o: &Overlay, now: f64) -> Option<Box<FallConstants>> {
        let (r, scale) = (o.rect, o.monitor.scale);
        let m = rect(o.monitor.rect);
        let mut c = FallConstants::empty();
        let mut n = 0;
        // Newest first: when there are too many, the oldest are nearly gone.
        for f in self.falls.iter().rev() {
            if n >= MAX_FALLS {
                break;
            }
            let s = f.start.scale.max(0.1);
            let b = f.bounds();
            // Its whole area, physical px, against this monitor.
            let area = Rect {
                x: f.start.rect.x + (b[0] * s).floor() as i32,
                y: f.start.rect.y + (b[1] * s).floor() as i32,
                width: ((b[2] - b[0]) * s).ceil() as i32 + 1,
                height: ((b[3] - b[1]) * s).ceil() as i32 + 1,
            };
            if !overlaps(area, m) {
                continue;
            }
            // Its sizes in this monitor's logical px (they differ only when
            // the monitors' scales do).
            let k = s / scale;
            let left = (f.start.rect.x - r.left) as f32 / scale;
            let edge = (f.start.rect.y - r.top) as f32 / scale;
            c.geom[n] = [left, edge, f.start.rect.width as f32 / scale, f.start.top];
            c.motion[n] = [f.age(now) as f32, f.wind, f.push[0], f.push[1]];
            let above = f
                .above
                .iter()
                .filter_map(|id| o.occ_ids.iter().position(|o| o == id))
                .max()
                .map_or(0, |i| i + 1);
            let above = o
                .occ_ids
                .iter()
                .position(|&id| id == f.start.id)
                .unwrap_or(above);
            c.info[n] = [f.start.hold, f.seed, above as f32, f.zone()];
            c.bounds[n] = b.map(|v| v * k);
            c.set_heights(n, &f.start.heights);
            n += 1;
        }
        if n == 0 && o.falls_shown == 0 {
            return None;
        }
        c.count[0] = n as f32;
        Some(c)
    }

    /// The windows that can hide the snow falling in overlay `o`, in its
    /// logical px and by id, top first. (The snow on window tops is drawn in
    /// its own windows: ledge_window.rs.)
    fn ledge_constants(&self, o: &Overlay, now: f64) -> (Box<LedgeConstants>, Vec<u64>) {
        let mut c = LedgeConstants::empty();
        let (r, scale) = (o.rect, o.monitor.scale);
        let m = rect(o.monitor.rect);
        let local = |x: i32, y: i32| ((x - r.left) as f32 / scale, (y - r.top) as f32 / scale);
        let mut occ: Vec<u64> = Vec::new();
        for w in self.windows.iter().rev() {
            if occ.len() >= MAX_OCCLUDERS {
                break;
            }
            // A dragged window hides snow everywhere it may be on screen.
            let wr = self.cover_rect(w.id, w.rect, now);
            if !overlaps(wr, m) {
                continue;
            }
            let (x, y) = local(wr.x, wr.y);
            c.occ[occ.len()] = [x, y, wr.width as f32 / scale, wr.height as f32 / scale];
            occ.push(w.id);
        }
        c.count[1] = occ.len() as f32;
        (c, occ)
    }

    /// Rebuilds everything after an error or a monitor change, on a new GPU
    /// device when asked for or when the current one is out of date.
    fn rebuild(&mut self, new_device: bool) -> Result<()> {
        self.release_overlays();
        if new_device || self.gpu.out_of_date() {
            self.gpu = Gpu::new(self.gpu.faint_cut)?;
        }
        self.build_overlays()
    }

    /// `housekeeping` or `frame` failed. Nearly always the GPU device is
    /// gone: a driver update or reset, or a display change at a bad moment.
    /// Lets go of it all, and `housekeeping` rebuilds after a while; the
    /// driver can take many seconds to come back. Fails with `e` once this
    /// has gone on for too long.
    pub fn recover(&mut self, e: windows::core::Error) -> Result<()> {
        let Some(wait) = self.retry.failed(self.start.elapsed().as_secs_f64()) else {
            return Err(e);
        };
        crate::log(&format!(
            "{} ({e}), rebuilding in {wait} s",
            if self.gpu.lost() {
                "GPU device lost"
            } else {
                "error"
            }
        ));
        self.release_overlays();
        self.down_until = Some(Instant::now() + Duration::from_secs_f64(wait));
        Ok(())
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
            let pile = self.settings.pile;
            let intensity = if pile.bottom { pile.spindrift } else { 0.0 };
            self.drift.step(dt.min(0.25), self.wind.speed(), intensity);
            self.field_time = now;
        }

        // A window was maximised or restored: (un)pause after this frame. It
        // has to be drawn and presented now that its swap chain signalled,
        // or that swap chain never signals again and the overlay freezes.
        let filled_changed = self.refresh_windows();
        if self.overlays[i].ledge_version != self.ledge_version {
            let (data, occ) = self.ledge_constants(&self.overlays[i], now);
            self.gpu
                .upload_ledges(&self.overlays[i].ledge_buffer, &data);
            self.overlays[i].ledge_version = self.ledge_version;
            self.overlays[i].occ_ids = occ;
        }
        // Once a frame: on the first monitor that draws.
        if self.overlays.iter().position(|o| o.visible) == Some(i) {
            self.draw_ledge_windows()?;
            self.step_santa(now);
        }
        self.advance_falls(now);
        if let Some(data) = self.fall_constants(&self.overlays[i], now) {
            self.gpu.upload_falls(&self.overlays[i].fall_buffer, &data);
            self.overlays[i].falls_shown = data.count[0] as usize;
        }

        let santa = self.overlays[i]
            .pile_layer
            .as_ref()
            .and_then(|l| self.santa_in(l.rect, self.overlays[i].monitor.scale));
        let flakes = if self.empty {
            0
        } else {
            self.field.particles().instances()
        };
        self.gpu
            .upload_particles(self.field.particles().uniforms(), flakes)?;
        let o = &mut self.overlays[i];
        let r = o.rect;
        let scale = o.monitor.scale;
        let mut constants = SnowConstants::new(
            self.field.uniforms(),
            [1.0, 1.0, 1.0],
            [r.left as f32 / scale, r.top as f32 / scale],
            scale * o.render_scale,
        );
        // The window's size: the pile's bottom is the window's bottom.
        constants.res = [
            (r.right - r.left) as f32 / scale,
            (r.bottom - r.top) as f32 / scale,
        ];
        let mut pile_uploaded = false;
        if let Some(pile) = &mut self.piles[i] {
            if pile.take_dirty() {
                self.gpu
                    .upload_pile(&o.pile_buffer, pile.target(), pile.prev());
                self.pile_uploads += 1;
                pile_uploaded = true;
            }
            constants.pile_geom[1] = pile.top();
            constants.drift = self.drift.uniform();
            constants.haze_size = self.drift.haze_size();
            constants.stream = self.settings.pile.streams.uniform();
            constants.haze = self.settings.pile.haze.uniform();
            constants.pile_geom[2] = pile.blend_start();
        }
        // The overlay: the layers in front of windows and the falls. When the
        // desktop layer paces the frames it draws only while it shows
        // something, and once more to clear.
        constants.split = self.masks.overlay.uniform();
        let overlay_content = self.masks.any_overlay() || o.falls_shown > 0;
        let mut result = Ok(());
        if !o.layer_paces() || overlay_content || o.overlay_drawn {
            result = match o.render(&self.gpu, &constants, self.settings.frame_divisor) {
                Ok(true) => {
                    o.overlay_drawn = overlay_content;
                    Ok(())
                }
                Ok(false) => Ok(()),
                Err(e) => Err(e),
            };
        }
        // The desktop layer: every frame while it has falling snow (then it
        // paces the frames) or Santa, else only while the pile changes.
        if result.is_ok()
            && let Some(layer) = &o.pile_layer
        {
            let pile = self.piles[i].as_ref();
            let moving = pile.is_some_and(|p| {
                pile_uploaded || self.drift.active() || p.blend_progress(constants.time) < 1.0
            }) || layer.stale
                || layer.pacer
                || santa.is_some()
                || self.santa_drawn[i];
            if moving || self.pile_layer_drift_on[i] {
                let mut pc = constants;
                pc.pass = 1.0;
                // The desktop layer draws at full size (no render scale).
                pc.scale = scale;
                pc.origin = [
                    layer.rect.left as f32 / scale,
                    layer.rect.top as f32 / scale,
                ];
                pc.res[1] = (layer.rect.bottom - layer.rect.top) as f32 / scale;
                pc.split = if self.empty {
                    Split::NONE.uniform()
                } else {
                    self.masks.desk.uniform()
                };
                if let Some((r, f)) = santa {
                    pc.santa_rect = r;
                    pc.santa_frame = f;
                }
                result = o.render_pile(&self.gpu, &pc, self.settings.frame_divisor);
                self.santa_drawn[i] = santa.is_some();
            }
            // One more draw after the spindrift stops, to clear it.
            self.pile_layer_drift_on[i] = self.drift.active();
        }

        if self.stats_on {
            let work = t0.elapsed().as_secs_f64() * 1e6;
            if let Some(prev) = self.last_frame[i] {
                let interval = t0.duration_since(prev).as_secs_f64() * 1e6;
                self.stats[i].record(interval, work);
            }
            let stats = &mut self.stats[i];
            o.collect_gpu_times(&self.gpu, &mut |us| stats.record_gpu(us));
        }
        self.last_frame[i] = Some(t0);

        if filled_changed {
            self.update_pause();
        }
        result
    }

    /// Periodic work between frames: monitor changes, pausing, stats.
    pub fn housekeeping(&mut self) -> Result<()> {
        crate::store::save_if_due();
        if crate::piles_file::CLEAR_NOW.swap(false, Ordering::Relaxed) {
            self.clear_bottom_piles();
        }
        if crate::piles_file::SAVE_NOW.load(Ordering::Relaxed) {
            self.save_piles();
            crate::piles_file::SAVE_NOW.store(false, Ordering::Relaxed);
        }
        if let Some(t) = self.down_until {
            if Instant::now() < t {
                return Ok(());
            }
            self.rebuild(true)?;
            self.down_until = None;
            crate::log("rebuilt after an error");
        }
        if crate::store::take_changed() {
            self.apply(crate::store::current())?;
        }
        if DISPLAYS_CHANGED.swap(false, Ordering::Relaxed) {
            crate::log("displays changed, rebuilding overlays");
            self.rebuild(false)?;
        }
        if WORK_AREA_CHANGED.swap(false, Ordering::Relaxed) {
            self.update_work_areas();
        }
        let now = Instant::now();
        if now.duration_since(self.last_pause_check) >= PAUSE_CHECK_PERIOD {
            self.last_pause_check = now;
            self.update_pause();
            crate::stacking::keep_below_taskbar(self.overlays.iter().map(|o| o.hwnd));
            // Explorer restarted: the pile windows in the desktop went with it.
            if self
                .overlays
                .iter()
                .any(|o| o.pile_layer.as_ref().is_some_and(|l| !l.alive()))
            {
                crate::log("pile windows gone (Explorer restarted?), rebuilding them");
                self.desktop_retries = DESKTOP_RETRIES;
                self.update_pile_layers()?;
            }
            // A layer that had to fall back to a window above the desktop
            // (Explorer still starting up after a restart) would stay in
            // front of the icons: move it into the desktop once it is ready.
            if self.desktop_retries > 0
                && now.duration_since(self.last_desktop_retry) >= DESKTOP_RETRY_PERIOD
                && self
                    .overlays
                    .iter()
                    .any(|o| o.pile_layer.as_ref().is_some_and(|l| !l.in_desktop))
            {
                self.last_desktop_retry = now;
                self.desktop_retries -= 1;
                if crate::desktop::wallpaper_host().is_some() {
                    crate::log("wallpaper window found, moving the pile windows into it");
                    for o in &mut self.overlays {
                        if o.pile_layer.as_ref().is_some_and(|l| !l.in_desktop) {
                            o.pile_layer = None;
                        }
                    }
                    self.update_pile_layers()?;
                }
            }
            crate::stacking::keep_above_desktop(
                self.overlays
                    .iter()
                    .filter(|o| o.visible)
                    .filter_map(|o| o.pile_layer.as_ref())
                    .filter(|l| !l.in_desktop)
                    .map(|l| l.hwnd()),
            );
        }
        if now.duration_since(self.last_pile_save) >= PILE_SAVE_PERIOD {
            self.save_piles();
        }
        if now.duration_since(self.last_pile_step).as_secs_f64() >= PILE_STEP_SECONDS {
            self.last_pile_step = now;
            self.step_piles();
        }
        if self.stats_on && now.duration_since(self.last_stats) >= STATS_PERIOD {
            self.print_stats(now);
        }
        if self.wind_log && now.duration_since(self.last_wind_log) >= Duration::from_secs(1) {
            self.last_wind_log = now;
            let d = self.drift.uniform();
            crate::log(&format!(
                "wind t={:.1} speed={:+.0} gust={} spindrift={:.2}",
                now.duration_since(self.start).as_secs_f64(),
                self.wind.speed(),
                u8::from(self.wind.gusting()),
                d[0].abs()
            ));
        }
        Ok(())
    }

    /// The taskbar moved, or started or stopped hiding itself: window snow
    /// and Santa keep to the new work areas.
    fn update_work_areas(&mut self) {
        let now = monitors();
        for o in &mut self.overlays {
            if let Some(m) = now.iter().find(|m| m.handle == o.monitor.handle) {
                o.monitor.work = m.work;
            }
        }
        crate::wintrack::mark_dirty();
    }

    /// Applies changed settings live.
    fn apply(&mut self, s: Settings) -> Result<()> {
        let old = self.settings;
        self.settings = s;
        if s.snow != old.snow {
            self.field.set_params(s.snow);
            self.pile_rate = snowfall_rate(self.field.layers());
        }
        if s.pile != old.pile {
            self.apply_pile();
            if s.pile.windows != old.pile.windows {
                self.ledges.clear();
                self.falls.clear();
                // Scan again so the ledges start from the windows on screen.
                crate::wintrack::mark_dirty();
            }
            if !s.pile.window_crumble {
                self.falls.clear();
            }
            self.ledges.set_params(s.pile.window_params());
            self.ledges.set_follow(!s.pile.window_crumble);
            self.ledge_version += 1;
        }
        if s.wind != old.wind {
            self.wind.set_params(s.wind);
        }
        if s.santa != old.santa {
            self.sync_santa(s.santa.enabled && !old.santa.enabled);
        }
        let masks = masks_for(&s);
        let new_layers =
            s.pile != old.pile || masks != self.masks || s.santa.enabled != old.santa.enabled;
        self.masks = masks;
        if s.debug_stats != old.debug_stats {
            crate::set_log_file(s.debug_stats);
        }
        // The GPU's part comes last: if it fails, the rest is applied and the
        // rebuild after the error makes the layers from it.
        let stats_on = self.stats_arg || s.debug_stats;
        if s.monitors != old.monitors || stats_on != self.stats_on {
            // The overlays take the monitor list and GPU timing when made.
            self.stats_on = stats_on;
            crate::log(&format!("snow on monitors: {}", s.monitors.to_text()));
            self.rebuild(false)?;
        } else if new_layers {
            self.update_pile_layers()?;
        }
        if s.paused != old.paused
            || s.pause_on_battery != old.pause_on_battery
            || s.pause_without_animations != old.pause_without_animations
        {
            self.update_pause();
        }
        Ok(())
    }

    /// Saves the settings changed since the last save, and the piles (on
    /// quit, and before ending on an error).
    pub fn flush(&mut self) {
        crate::store::save_pending();
        self.save_piles();
    }

    /// "Clear snow piles": every monitor's bottom pile melts away (window
    /// snow stays), the saved piles of displays not connected now go too,
    /// and the file is written at once so a restart cannot bring them back.
    fn clear_bottom_piles(&mut self) {
        let time = self.field.uniforms().time;
        for pile in self.piles.iter_mut().flatten() {
            pile.melt_away(time);
        }
        self.kept_piles.clear();
        self.saved_piles.clear();
        crate::log("bottom piles cleared");
        self.save_piles();
    }

    /// Writes the piles for the next run, if they changed since the last write.
    fn save_piles(&mut self) {
        self.last_pile_save = Instant::now();
        if !self.save {
            return;
        }
        let mut saved = SavedPiles {
            boot: crate::piles_file::boot_time(),
            ..Default::default()
        };
        let shown = (self.overlays.iter())
            .zip(&self.piles)
            .filter_map(|(o, p)| Some((o.monitor.number, p.as_ref()?)));
        let kept = self.kept_piles.iter().map(|(n, p)| (*n, p));
        for (number, p) in shown.chain(kept) {
            if number > 0 && worth_saving(p.heights()) {
                saved.monitors.push(SavedMonitor {
                    number,
                    width: p.width().round() as u32,
                    heights: p.heights().to_vec(),
                });
            }
        }
        saved.monitors.extend(self.saved_piles.iter().cloned());
        for l in self.ledges.iter() {
            if worth_saving(l.pile.heights()) {
                let pid = crate::piles_file::window_pid(l.id);
                if pid != 0 {
                    saved.windows.push(SavedWindow {
                        id: l.id,
                        pid,
                        rect: l.rect,
                        heights: l.pile.heights().to_vec(),
                    });
                }
            }
        }
        for (id, rect, heights) in self.ledges.pending() {
            let pid = crate::piles_file::window_pid(*id);
            if pid != 0 {
                saved.windows.push(SavedWindow {
                    id: *id,
                    pid,
                    rect: *rect,
                    heights: heights.clone(),
                });
            }
        }
        // The boot time wobbles by a second: compare without it.
        let same = self
            .last_piles
            .as_ref()
            .is_some_and(|l| l.monitors == saved.monitors && l.windows == saved.windows);
        if !same {
            crate::piles_file::save(&saved.to_text());
            self.last_piles = Some(saved);
        }
    }

    /// Hides the snow everywhere when paused from the tray or on battery (if
    /// set), on a monitor whose front window is maximised or fullscreen
    /// (game, video, presentation), and everywhere during exclusive
    /// fullscreen Direct3D or presentation mode. A hidden overlay draws
    /// nothing and its frame loop stops.
    fn update_pause(&mut self) {
        // No frame runs while every monitor is paused: scan here too, so a
        // window restored from maximised brings the snow back.
        self.refresh_windows();
        let battery = on_battery();
        if battery != self.on_battery {
            self.on_battery = battery;
            crate::log(if battery {
                "on battery"
            } else {
                "on mains power"
            });
        }
        let animations_off = animations_off();
        if animations_off != self.animations_off {
            self.animations_off = animations_off;
            crate::log(if animations_off {
                "Windows animations off"
            } else {
                "Windows animations on"
            });
        }
        let reason = PauseReason::of(PauseState {
            user: self.settings.paused,
            battery: self.settings.pause_on_battery && battery,
            animations_off: self.settings.pause_without_animations && animations_off,
            game: unsafe {
                matches!(
                    SHQueryUserNotificationState(),
                    Ok(s) if s == QUNS_RUNNING_D3D_FULL_SCREEN || s == QUNS_PRESENTATION_MODE
                )
            },
        });
        let global = reason.is_some();
        let fullscreen_on = if global { None } else { fullscreen_monitor() };
        // Snow crumbling off a window that was just maximised shows first:
        // the pause waits until it has fallen (checked every 0.5 s).
        let crumbling = !self.falls.is_empty();
        for (i, o) in self.overlays.iter_mut().enumerate() {
            let paused = global
                || fullscreen_on == Some(o.monitor.handle)
                || (!crumbling && self.filled.contains(&o.monitor.handle));
            if paused == o.visible {
                crate::log(&format!(
                    "monitor {i}: {}",
                    if paused {
                        reason.unwrap_or(PauseReason::Windows).text()
                    } else {
                        "resumed"
                    }
                ));
                o.set_visible(!paused);
                self.last_frame[i] = None;
            }
        }
        let covered = !self.overlays.is_empty() && self.overlays.iter().all(|o| !o.visible);
        crate::tray::set_pause_reason(reason.or(covered.then_some(PauseReason::Windows)));
        if global {
            // Paused: the snow on windows goes too (back on the next frame).
            self.ledge_windows.clear();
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
        if self.piles.iter().any(Option::is_some) {
            let peaks: Vec<String> = self
                .piles
                .iter()
                .map(|p| {
                    p.as_ref()
                        .map_or("off".into(), |p| format!("{:.1}", p.top()))
                })
                .collect();
            crate::log(&format!(
                "  piles: {} steps, {} uploads, step max {:.0} µs, top px [{}], {} window ledges, {} windows, {} crumbled, {} falling",
                self.pile_steps,
                self.pile_uploads,
                self.pile_work_max_us,
                peaks.join(", "),
                self.ledges.len(),
                self.windows.len(),
                self.crumbled,
                self.falls.len()
            ));
            self.crumbled = 0;
            self.pile_steps = 0;
            self.pile_uploads = 0;
            self.pile_work_max_us = 0.0;
        }
    }
}

/// The layer split for these settings.
fn masks_for(s: &Settings) -> LayerMasks {
    layer_masks(s.placement, s.coverage, s.santa.front_snow)
}

fn rect(r: RECT) -> Rect {
    Rect {
        x: r.left,
        y: r.top,
        width: r.right - r.left,
        height: r.bottom - r.top,
    }
}

fn overlaps(a: Rect, b: Rect) -> bool {
    a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom()
}

/// For each overlay, the overlay whose monitor touches its left and right
/// edges with the same bottom edge, if any.
fn neighbours(overlays: &[Overlay]) -> Vec<[Option<usize>; 2]> {
    let rects: Vec<RECT> = overlays.iter().map(|o| o.monitor.rect).collect();
    rects
        .iter()
        .map(|a| {
            let find = |touches: &dyn Fn(&RECT) -> bool| {
                rects
                    .iter()
                    .position(|b| b.bottom == a.bottom && touches(b))
            };
            [
                find(&|b: &RECT| b.right == a.left),
                find(&|b: &RECT| b.left == a.right),
            ]
        })
        .collect()
}

/// The connected monitors, in Windows' order.
pub fn monitors() -> Vec<Monitor> {
    unsafe extern "system" fn collect(h: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
        unsafe {
            let list = &mut *(data.0 as *mut Vec<Monitor>);
            let mut info = MONITORINFOEXW::default();
            info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
            if GetMonitorInfoW(h, &mut info as *mut _ as *mut MONITORINFO).as_bool() {
                let (mut dx, mut dy) = (96u32, 96u32);
                let _ = GetDpiForMonitor(h, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
                let mut mode = DEVMODEW {
                    dmSize: size_of::<DEVMODEW>() as u16,
                    ..Default::default()
                };
                let hz = if EnumDisplaySettingsW(
                    windows::core::PCWSTR(info.szDevice.as_ptr()),
                    ENUM_CURRENT_SETTINGS,
                    &mut mode,
                )
                .as_bool()
                {
                    mode.dmDisplayFrequency
                } else {
                    0
                };
                let m = &info.monitorInfo;
                list.push(Monitor {
                    handle: h,
                    rect: m.rcMonitor,
                    work: m.rcWork,
                    scale: dx as f32 / 96.0,
                    number: display_number(&info.szDevice),
                    primary: m.dwFlags & MONITORINFOF_PRIMARY != 0,
                    // 0 and 1 mean "the hardware default".
                    hz: if hz > 1 { hz } else { 0 },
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

/// The n of a `\\.\DISPLAYn` device name; 0 if it is not one.
fn display_number(device: &[u16]) -> u32 {
    let len = device.iter().position(|&c| c == 0).unwrap_or(device.len());
    let name = String::from_utf16_lossy(&device[..len]);
    name.strip_prefix("\\\\.\\DISPLAY")
        .and_then(|n| n.parse().ok())
        .unwrap_or(0)
}

/// True while "Show animations in Windows" is off.
fn animations_off() -> bool {
    let mut on = windows::core::BOOL(1);
    unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some(&mut on as *mut _ as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok()
            && !on.as_bool()
    }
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

/// True when the system runs on battery (false on desktops and when unknown).
fn on_battery() -> bool {
    let mut st = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut st).is_ok() && st.ACLineStatus == 0 }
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
