//! User settings: what the settings window edits and the app applies live.
//! Saved as a small `key = value` text file (`%APPDATA%\Snowdrift\settings.ini`).
//!
//! Reading never fails: unknown keys and bad values are ignored, missing keys
//! keep their defaults, and everything is clamped to its range. So a file from
//! an older or newer version, or one edited by hand, always loads.

use super::heightmap::{PileParams, sanitize_pile};
use super::layers::Placement;
use super::santa::{SantaParams, sanitize_santa};
use super::snowfield::{MAX_LAYERS, Quality, SnowParams, Style, sanitize};
use super::spindrift::{DriftLayer, HAZE, MAX_INTENSITY, STREAMS};
use super::wind::{MAX_RANDOMNESS, WindParams};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub snow: SnowParams,
    pub wind: WindParams,
    pub pile: PileSettings,
    /// Where the falling snow goes: behind windows, or partly in front.
    pub placement: Placement,
    /// AboveWindows placement: how many front layers fall in front of windows (0-4).
    pub layers_over_windows: usize,
    pub santa: SantaSettings,
    /// Draw every Nth refresh: 1 = refresh rate, 2 = half (default), up to MAX_DIVISOR.
    pub frame_divisor: u32,
    /// Hide the snow while running on battery.
    pub pause_on_battery: bool,
    /// Hide the snow while Windows animations are off ("Show animations in
    /// Windows", SPI_GETCLIENTAREAANIMATION). GNOME's `pause-without-animations`.
    pub pause_without_animations: bool,
    /// Which monitors show snow.
    pub monitors: Monitors,
    /// Write frame statistics to the log file every 10 s (GNOME's `debug-stats`).
    pub debug_stats: bool,
    /// Light or dark settings window.
    pub ui_theme: UiTheme,
    /// Snow switched off from the tray menu. Kept across restarts.
    pub paused: bool,
}

pub const MAX_DIVISOR: u32 = 4;

/// The settings window's colours. Windows-only setting (`settings-theme`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiTheme {
    /// Follows "Choose your default app mode" in Windows.
    System,
    Light,
    Dark,
}

/// Which monitors show snow: GNOME's `enabled-on-monitors`, as a bit set.
/// 0 = all monitors; bit 0 = the main monitor; bit n (1..=31) = display n,
/// the n in Windows' `\\.\DISPLAYn` device name. Saved as `all`, or a list such
/// as `primary` or `1, 2`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Monitors(pub u32);

impl Monitors {
    pub const ALL: Monitors = Monitors(0);
    pub const PRIMARY: Monitors = Monitors(1);

    /// Only display `n` (1..=31).
    pub fn display(n: u32) -> Monitors {
        Monitors(if (1..32).contains(&n) { 1 << n } else { 0 })
    }

    pub fn is_all(self) -> bool {
        self.0 == 0
    }

    /// Whether a monitor shows snow: display `number` (0 if unknown), `primary` if it is the main one.
    pub fn includes(self, number: u32, primary: bool) -> bool {
        self.0 == 0
            || (primary && self.0 & 1 != 0)
            || ((1..32).contains(&number) && self.0 & (1 << number) != 0)
    }

    /// Reads `all`, `primary`, display numbers, or a comma or space separated
    /// mix; empty = all. None if any word is not one of these.
    pub fn parse(text: &str) -> Option<Monitors> {
        let mut mask = 0u32;
        for word in text
            .split([',', ' ', ';'])
            .map(str::trim)
            .filter(|w| !w.is_empty())
        {
            match word {
                "all" => return Some(Monitors::ALL),
                "primary" => mask |= 1,
                n => {
                    let n: u32 = n.parse().ok()?;
                    if !(1..32).contains(&n) {
                        return None;
                    }
                    mask |= 1 << n;
                }
            }
        }
        Some(Monitors(mask))
    }

    pub fn to_text(self) -> String {
        if self.0 == 0 {
            return "all".into();
        }
        let mut words = Vec::new();
        if self.0 & 1 != 0 {
            words.push("primary".to_string());
        }
        for n in 1..32 {
            if self.0 & (1 << n) != 0 {
                words.push(n.to_string());
            }
        }
        words.join(", ")
    }
}

/// Which monitors Santa flies over (GNOME's `santa-monitors`, which also
/// takes connector names; here only these two).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SantaMonitors {
    All,
    Primary,
}

/// Santa's sleigh crossing the screens every few minutes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SantaSettings {
    pub enabled: bool,
    pub params: SantaParams,
    /// The front snow layer falls in front of him; false: all the snow behind
    /// the windows is behind him too.
    pub front_snow: bool,
    pub monitors: SantaMonitors,
}

impl Default for SantaSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            params: SantaParams::default(),
            front_snow: true,
            monitors: SantaMonitors::All,
        }
    }
}

/// Snow piling up along the bottom of each monitor (on top of the taskbar).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PileSettings {
    pub bottom: bool,
    pub params: PileParams,
    /// Snow always there under the pile, px (Windows port only: the taskbar
    /// covers the bottom of the pile). The heightmap runs on top of it, up to
    /// `params.max_depth` in all.
    pub min_depth: f64,
    /// How visible the spindrift is (snow streaming off the pile in strong
    /// wind): 0 = none, 1 = default, up to 3.
    pub spindrift: f64,
    /// Snow on top of windows.
    pub windows: bool,
    /// Deepest snow on a window top, px.
    pub window_max_depth: f64,
    /// Wind erosion multiplier on window tops.
    pub window_erosion: f64,
    /// Snow crumbles off moved windows (animated); false: it just goes.
    pub window_crumble: bool,
    /// The look of the spindrift's bright streams (GNOME's `spindrift-streams-*`).
    pub streams: DriftLayer,
    /// The look of the spindrift's diffuse haze (GNOME's `spindrift-haze-*`).
    pub haze: DriftLayer,
}

impl PileSettings {
    /// The heightmap parameters for window tops: their own depth and erosion,
    /// the bottom pile's growth and melt.
    pub fn window_params(&self) -> PileParams {
        sanitize_pile(PileParams {
            max_depth: self.window_max_depth,
            erosion: self.window_erosion,
            ..self.params
        })
    }
}

impl Default for PileSettings {
    /// The GNOME extension's defaults (its schema, not heightmap.ts), except
    /// the depths and melting, which Nicolas set for Windows on 2026-12-05.
    fn default() -> Self {
        Self {
            bottom: true,
            // Deeper than GNOME's 48 px: the pile rests on the screen bottom,
            // and a Windows 10 taskbar covers its first 40 px.
            params: PileParams {
                max_depth: 94.0,
                melt_rate: 2.0,
                growth: 4.0,
                erosion: 2.0,
            },
            min_depth: 14.0,
            spindrift: 1.0,
            windows: true,
            window_max_depth: 26.0,
            window_erosion: 2.0,
            window_crumble: true,
            streams: STREAMS,
            haze: HAZE,
        }
    }
}

impl Default for Settings {
    /// GNOME's defaults, except where Nicolas set Windows ones (2026-12-05):
    /// stronger wind, more gusts, fast flakes, and the pile depths.
    fn default() -> Self {
        Self {
            snow: SnowParams {
                quality: Quality::Fast,
                ..SnowParams::default()
            },
            wind: WindParams {
                strength: 80.0,
                gusts_per_minute: 3.0,
                ..WindParams::default()
            },
            pile: PileSettings::default(),
            placement: Placement::Desktop,
            layers_over_windows: 1,
            santa: SantaSettings::default(),
            frame_divisor: 2,
            pause_on_battery: true,
            pause_without_animations: false,
            monitors: Monitors::ALL,
            debug_stats: false,
            ui_theme: UiTheme::System,
            paused: false,
        }
    }
}

/// Ranges shown by the settings window; values are clamped to them on load.
pub mod range {
    pub const DENSITY: (f64, f64) = (0.05, 1.0);
    pub const SIZE: (f64, f64) = (1.0, 20.0);
    pub const FALL_SPEED: (f64, f64) = (0.2, 3.0);
    pub const WIND_STRENGTH: (f64, f64) = (0.0, 200.0);
    pub const GUSTS: (f64, f64) = (0.0, 10.0);
    pub const PILE_MIN_DEPTH: (f64, f64) = (0.0, 400.0);
    pub const WINDOW_DEPTH: (f64, f64) = (4.0, 100.0);
    pub const GUST_SECONDS: (f64, f64) = (0.5, 20.0);
    pub const DRIFT_HEIGHT: (f32, f32) = (1.0, 200.0);
    pub const DRIFT_NOISE: (f32, f32) = (1.0, 50.0);
}

/// Clamps a spindrift layer to the GNOME schema's ranges, min ≤ max.
fn sanitize_drift(l: DriftLayer, d: DriftLayer) -> DriftLayer {
    let f =
        |v: f32, (lo, hi): (f32, f32), dv: f32| if v.is_finite() { v.clamp(lo, hi) } else { dv };
    let a = f(l.height_min, range::DRIFT_HEIGHT, d.height_min);
    let b = f(l.height_max, range::DRIFT_HEIGHT, d.height_max);
    DriftLayer {
        opacity: f(l.opacity, (0.0, 1.0), d.opacity),
        height_min: a.min(b),
        height_max: a.max(b),
        noise_height: f(l.noise_height, range::DRIFT_NOISE, d.noise_height),
    }
}

impl Settings {
    /// Clamps every value to its range and keeps min ≤ max.
    pub fn sanitized(mut self) -> Self {
        let clamp = |v: f64, (lo, hi): (f64, f64), d: f64| {
            if v.is_finite() { v.clamp(lo, hi) } else { d }
        };
        let d = Settings::default();
        let s = &mut self.snow;
        s.density = clamp(s.density, range::DENSITY, d.snow.density);
        s.size_min = clamp(s.size_min, range::SIZE, d.snow.size_min);
        s.size_max = clamp(s.size_max, range::SIZE, d.snow.size_max);
        s.fall_speed = clamp(s.fall_speed, range::FALL_SPEED, d.snow.fall_speed);
        *s = sanitize(*s);
        let w = &mut self.wind;
        w.strength = clamp(w.strength, range::WIND_STRENGTH, d.wind.strength);
        w.gusts_per_minute = clamp(w.gusts_per_minute, range::GUSTS, d.wind.gusts_per_minute);
        w.gust_seconds = clamp(w.gust_seconds, range::GUST_SECONDS, d.wind.gust_seconds);
        w.randomness = clamp(w.randomness, (0.0, MAX_RANDOMNESS), d.wind.randomness);
        // Bad values fall back to these settings' defaults, not the heightmap's.
        let (pp, dp) = (&mut self.pile.params, d.pile.params);
        for (v, dv) in [
            (&mut pp.max_depth, dp.max_depth),
            (&mut pp.melt_rate, dp.melt_rate),
            (&mut pp.growth, dp.growth),
            (&mut pp.erosion, dp.erosion),
        ] {
            if !v.is_finite() {
                *v = dv;
            }
        }
        self.pile.params = sanitize_pile(self.pile.params);
        self.pile.min_depth = clamp(self.pile.min_depth, range::PILE_MIN_DEPTH, d.pile.min_depth)
            .min(self.pile.params.max_depth);
        self.pile.spindrift = clamp(self.pile.spindrift, (0.0, MAX_INTENSITY), 1.0);
        self.pile.window_max_depth = clamp(
            self.pile.window_max_depth,
            range::WINDOW_DEPTH,
            d.pile.window_max_depth,
        );
        self.pile.window_erosion =
            clamp(self.pile.window_erosion, (0.0, 10.0), d.pile.window_erosion);
        self.pile.streams = sanitize_drift(self.pile.streams, STREAMS);
        self.pile.haze = sanitize_drift(self.pile.haze, HAZE);
        self.layers_over_windows = self.layers_over_windows.min(MAX_LAYERS);
        self.santa.params = sanitize_santa(self.santa.params);
        self.frame_divisor = self.frame_divisor.clamp(1, MAX_DIVISOR);
        self
    }

    pub fn to_text(&self) -> String {
        let s = &self.snow;
        let w = &self.wind;
        let p = &self.pile;
        let sa = &self.santa;
        let placement = match self.placement {
            Placement::Desktop => "desktop",
            Placement::AboveWindows => "above-windows",
        };
        let santa_monitors = match sa.monitors {
            SantaMonitors::All => "all",
            SantaMonitors::Primary => "primary",
        };
        let quality = match s.quality {
            Quality::Smooth => "smooth",
            Quality::Fast => "fast",
        };
        let style = match s.style {
            Style::Classic => "classic",
            Style::Realistic => "realistic",
        };
        let theme = match self.ui_theme {
            UiTheme::System => "system",
            UiTheme::Light => "light",
            UiTheme::Dark => "dark",
        };
        let monitors = self.monitors.to_text();
        let drift = |name: &str, l: &DriftLayer| {
            format!(
                "spindrift-{name}-opacity = {}\n\
                 spindrift-{name}-height-min = {}\n\
                 spindrift-{name}-height-max = {}\n\
                 spindrift-{name}-noise-height = {}\n",
                l.opacity, l.height_min, l.height_max, l.noise_height
            )
        };
        let streams = drift("streams", &p.streams);
        let haze = drift("haze", &p.haze);
        format!(
            "# Snowdrift settings. Edited by the settings window; safe to edit by hand.\n\
             density = {}\n\
             size-min = {}\n\
             size-max = {}\n\
             fall-speed = {}\n\
             layers = {}\n\
             quality = {quality}\n\
             style = {style}\n\
             snow-placement = {placement}\n\
             layers-over-windows = {}\n\
             wind = {}\n\
             wind-strength = {}\n\
             gusts-per-minute = {}\n\
             gust-seconds = {}\n\
             wind-randomness = {}\n\
             pile-bottom = {}\n\
             pile-max-depth = {}\n\
             pile-min-depth = {}\n\
             spindrift = {}\n\
             {streams}\
             {haze}\
             pile-windows = {}\n\
             pile-window-max-depth = {}\n\
             pile-window-erosion = {}\n\
             pile-window-crumble = {}\n\
             pile-melt-rate = {}\n\
             pile-growth = {}\n\
             pile-erosion = {}\n\
             santa-enabled = {}\n\
             santa-interval = {}\n\
             santa-speed = {}\n\
             santa-wind = {}\n\
             santa-size-min = {}\n\
             santa-size-max = {}\n\
             santa-front-snow = {}\n\
             santa-monitors = {santa_monitors}\n\
             frame-divisor = {}\n\
             pause-on-battery = {}\n\
             pause-without-animations = {}\n\
             enabled-on-monitors = {monitors}\n\
             debug-stats = {}\n\
             settings-theme = {theme}\n\
             paused = {}\n",
            s.density,
            s.size_min,
            s.size_max,
            s.fall_speed,
            s.layers,
            self.layers_over_windows,
            w.enabled,
            w.strength,
            w.gusts_per_minute,
            w.gust_seconds,
            w.randomness,
            p.bottom,
            p.params.max_depth,
            p.min_depth,
            p.spindrift,
            p.windows,
            p.window_max_depth,
            p.window_erosion,
            p.window_crumble,
            p.params.melt_rate,
            p.params.growth,
            p.params.erosion,
            sa.enabled,
            sa.params.interval,
            sa.params.speed,
            sa.params.wind,
            sa.params.size_min,
            sa.params.size_max,
            sa.front_snow,
            self.frame_divisor,
            self.pause_on_battery,
            self.pause_without_animations,
            self.debug_stats,
            self.paused,
        )
    }

    pub fn from_text(text: &str) -> Self {
        let mut o = Settings::default();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let (key, value) = (key.trim(), value.trim());
            let num = |v: &str| v.parse::<f64>().ok();
            let flag = |v: &str| match v {
                "true" | "1" | "yes" | "on" => Some(true),
                "false" | "0" | "no" | "off" => Some(false),
                _ => None,
            };
            match key {
                "density" => set(&mut o.snow.density, num(value)),
                "size-min" => set(&mut o.snow.size_min, num(value)),
                "size-max" => set(&mut o.snow.size_max, num(value)),
                "fall-speed" => set(&mut o.snow.fall_speed, num(value)),
                "layers" | "snow-layers" => set(
                    &mut o.snow.layers,
                    value.parse::<usize>().ok().map(|n| n.clamp(1, MAX_LAYERS)),
                ),
                "quality" => match value {
                    "smooth" => o.snow.quality = Quality::Smooth,
                    "fast" => o.snow.quality = Quality::Fast,
                    _ => {}
                },
                "style" => match value {
                    "classic" => o.snow.style = Style::Classic,
                    "realistic" => o.snow.style = Style::Realistic,
                    _ => {}
                },
                "snow-placement" => match value {
                    "desktop" => o.placement = Placement::Desktop,
                    "above-windows" => o.placement = Placement::AboveWindows,
                    _ => {}
                },
                "layers-over-windows" => {
                    set(&mut o.layers_over_windows, value.parse::<usize>().ok())
                }
                "santa-enabled" => set(&mut o.santa.enabled, flag(value)),
                "santa-interval" => set(&mut o.santa.params.interval, num(value)),
                "santa-speed" => set(&mut o.santa.params.speed, num(value)),
                "santa-wind" => set(&mut o.santa.params.wind, num(value)),
                "santa-size-min" => set(&mut o.santa.params.size_min, num(value)),
                "santa-size-max" => set(&mut o.santa.params.size_max, num(value)),
                "santa-front-snow" => set(&mut o.santa.front_snow, flag(value)),
                "santa-monitors" => match value {
                    "all" => o.santa.monitors = SantaMonitors::All,
                    "primary" => o.santa.monitors = SantaMonitors::Primary,
                    _ => {}
                },
                "wind" => set(&mut o.wind.enabled, flag(value)),
                "wind-strength" => set(&mut o.wind.strength, num(value)),
                "gusts-per-minute" => set(&mut o.wind.gusts_per_minute, num(value)),
                "gust-seconds" => set(&mut o.wind.gust_seconds, num(value)),
                "wind-randomness" => set(&mut o.wind.randomness, num(value)),
                "pile-bottom" => set(&mut o.pile.bottom, flag(value)),
                "pile-max-depth" => set(&mut o.pile.params.max_depth, num(value)),
                "pile-min-depth" => set(&mut o.pile.min_depth, num(value)),
                "spindrift" => set(&mut o.pile.spindrift, num(value)),
                "pile-windows" => set(&mut o.pile.windows, flag(value)),
                "pile-window-max-depth" => set(&mut o.pile.window_max_depth, num(value)),
                "pile-window-erosion" => set(&mut o.pile.window_erosion, num(value)),
                "pile-window-crumble" => set(&mut o.pile.window_crumble, flag(value)),
                "pile-melt-rate" => set(&mut o.pile.params.melt_rate, num(value)),
                "pile-growth" => set(&mut o.pile.params.growth, num(value)),
                "pile-erosion" => set(&mut o.pile.params.erosion, num(value)),
                "frame-divisor" => set(&mut o.frame_divisor, value.parse::<u32>().ok()),
                "pause-on-battery" => set(&mut o.pause_on_battery, flag(value)),
                "pause-without-animations" => set(&mut o.pause_without_animations, flag(value)),
                "enabled-on-monitors" => set(&mut o.monitors, Monitors::parse(value)),
                "debug-stats" => set(&mut o.debug_stats, flag(value)),
                "settings-theme" => match value {
                    "system" => o.ui_theme = UiTheme::System,
                    "light" => o.ui_theme = UiTheme::Light,
                    "dark" => o.ui_theme = UiTheme::Dark,
                    _ => {}
                },
                k if k.starts_with("spindrift-") => {
                    let num32 = value.parse::<f32>().ok();
                    let (layer, field) = match k.strip_prefix("spindrift-streams-") {
                        Some(f) => (&mut o.pile.streams, f),
                        None => match k.strip_prefix("spindrift-haze-") {
                            Some(f) => (&mut o.pile.haze, f),
                            None => continue,
                        },
                    };
                    match field {
                        "opacity" => set(&mut layer.opacity, num32),
                        "height-min" => set(&mut layer.height_min, num32),
                        "height-max" => set(&mut layer.height_max, num32),
                        "noise-height" => set(&mut layer.noise_height, num32),
                        _ => {}
                    }
                }
                "paused" => set(&mut o.paused, flag(value)),
                _ => {}
            }
        }
        o.sanitized()
    }
}

fn set<T>(slot: &mut T, value: Option<T>) {
    if let Some(v) = value {
        *slot = v;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let mut s = Settings::default();
        s.snow.density = 0.8;
        s.snow.size_min = 3.0;
        s.snow.size_max = 9.5;
        s.snow.layers = 2;
        s.snow.quality = Quality::Fast;
        s.wind.enabled = false;
        s.wind.strength = 120.0;
        s.frame_divisor = 1;
        s.pile.bottom = false;
        s.pile.params.max_depth = 120.0;
        s.pile.min_depth = 30.0;
        s.pile.spindrift = 2.5;
        s.pile.windows = false;
        s.pile.window_max_depth = 30.0;
        s.pile.window_erosion = 0.5;
        s.pile.window_crumble = false;
        s.pile.params.melt_rate = 0.5;
        s.pile.params.growth = 10.0;
        s.pile.params.erosion = 0.0;
        s.pause_on_battery = false;
        s.paused = true;
        s.placement = Placement::AboveWindows;
        s.layers_over_windows = 3;
        s.santa.enabled = false;
        s.santa.params.interval = 0.5;
        s.santa.params.speed = 300.0;
        s.santa.params.wind = 1.5;
        s.santa.params.size_min = 0.5;
        s.santa.params.size_max = 2.5;
        s.santa.front_snow = false;
        s.santa.monitors = SantaMonitors::Primary;
        s.pile.streams.opacity = 0.5;
        s.pile.streams.height_max = 30.0;
        s.pile.haze.height_min = 10.0;
        s.pile.haze.noise_height = 7.0;
        s.pause_without_animations = true;
        s.debug_stats = true;
        s.monitors = Monitors(1 | 1 << 2);
        s.ui_theme = UiTheme::Dark;
        assert_eq!(Settings::from_text(&s.to_text()), s);
    }

    #[test]
    fn monitor_lists() {
        assert_eq!(Monitors::parse(""), Some(Monitors::ALL));
        assert_eq!(Monitors::parse("all"), Some(Monitors::ALL));
        assert_eq!(Monitors::parse("primary"), Some(Monitors::PRIMARY));
        assert_eq!(Monitors::parse("1, 2"), Some(Monitors(0b110)));
        assert_eq!(Monitors::parse("primary 3"), Some(Monitors(0b1001)));
        assert_eq!(Monitors::parse("0"), None);
        assert_eq!(Monitors::parse("left"), None);
        assert_eq!(Monitors(0b1001).to_text(), "primary, 3");
        assert!(Monitors::ALL.includes(0, false));
        assert!(Monitors::PRIMARY.includes(5, true));
        assert!(!Monitors::PRIMARY.includes(1, false));
        assert!(Monitors::display(2).includes(2, false));
        assert!(!Monitors::display(2).includes(1, true));
    }

    #[test]
    fn windows_defaults() {
        let d = Settings::default();
        assert_eq!(d.wind.strength, 80.0);
        assert_eq!(d.wind.gusts_per_minute, 3.0);
        assert_eq!(d.snow.quality, Quality::Fast);
        assert_eq!(d.pile.params.max_depth, 94.0);
        assert_eq!(d.pile.min_depth, 14.0);
        assert_eq!(d.pile.params.melt_rate, 2.0);
        assert_eq!(d.pile.params.erosion, 2.0);
        assert_eq!(d.pile.window_max_depth, 26.0);
    }

    #[test]
    fn spindrift_heights_are_ordered() {
        let s = Settings::from_text(
            "spindrift-haze-height-min = 150\nspindrift-haze-height-max = 20\nspindrift-streams-opacity = 4\n",
        );
        assert_eq!(
            (s.pile.haze.height_min, s.pile.haze.height_max),
            (20.0, 150.0)
        );
        assert_eq!(s.pile.streams.opacity, 1.0);
    }

    #[test]
    fn defaults_survive_a_round_trip() {
        let d = Settings::default();
        assert_eq!(Settings::from_text(&d.to_text()), d);
    }

    #[test]
    fn empty_or_garbage_gives_defaults() {
        assert_eq!(Settings::from_text(""), Settings::default());
        assert_eq!(
            Settings::from_text("density = lots\n[section]\nnonsense\nunknown = 3\n"),
            Settings::default()
        );
    }

    #[test]
    fn values_are_clamped_and_pairs_ordered() {
        let s = Settings::from_text(
            "density = 9\nsize-min = 15\nsize-max = 4\nlayers = 12\nframe-divisor = 0\nwind-strength = -5\n",
        );
        assert_eq!(s.snow.density, 1.0);
        assert_eq!((s.snow.size_min, s.snow.size_max), (4.0, 15.0));
        assert_eq!(s.snow.layers, 4);
        assert_eq!(s.frame_divisor, 1);
        assert_eq!(s.wind.strength, 0.0);
        let p =
            Settings::from_text("pile-max-depth = 1000\npile-growth = -1\npile-melt-rate = nan\n")
                .pile
                .params;
        assert_eq!(p.max_depth, 400.0);
        assert_eq!(p.growth, 0.0);
        assert_eq!(p.melt_rate, PileSettings::default().params.melt_rate);
    }

    #[test]
    fn tolerates_spacing_and_comments() {
        let s = Settings::from_text("  ; comment\n# other\n  fall-speed=2.5  \r\nwind=off\r\n");
        assert_eq!(s.snow.fall_speed, 2.5);
        assert!(!s.wind.enabled);
    }
}
