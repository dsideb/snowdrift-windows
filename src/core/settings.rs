//! User settings: what the settings window edits and the app applies live.
//! Saved as a small `key = value` text file (`%APPDATA%\Snowdrift\settings.ini`).
//!
//! Reading never fails: unknown keys and bad values are ignored, missing keys
//! keep their defaults, and everything is clamped to its range. So a file from
//! an older or newer version, or one edited by hand, always loads.

use super::heightmap::{PileParams, sanitize_pile};
use super::layers::Placement;
use super::particles;
use super::santa::{SantaParams, sanitize_santa};
use super::snowfield::{SnowParams, Style, sanitize};
use super::spindrift::{DriftLayer, HAZE, MAX_INTENSITY, STREAMS};
use super::wind::{MAX_RANDOMNESS, WindParams};

/// Written to every settings file. 2 (0.17): Amount of snow on its new
/// scale (`{style}-amount`, was `{style}-density`) and Far distance (`{style}-
/// far-distance`, was `{style}-faint-snow`); older files' keys still load,
/// converted.
pub const SETTINGS_VERSION: u32 = 2;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub snow: SnowParams,
    pub wind: WindParams,
    pub pile: PileSettings,
    /// Where the falling snow goes: behind windows, or partly in front.
    pub placement: Placement,
    /// AboveWindows placement: the share of the depth, nearest first, that
    /// falls in front of windows (0..1; "Amount of coverage").
    pub coverage: f64,
    /// What each snow style keeps of the Snow tab, by style_index. The
    /// current style's is the live values above (snow, placement,
    /// coverage); sanitized() copies them here.
    pub styles: [StyleSettings; 2],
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
    /// Ask GitHub once a day whether a newer release is out. Windows-only.
    pub check_updates: bool,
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

/// Santa's sleigh crossing the screens every few minutes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SantaSettings {
    pub enabled: bool,
    pub params: SantaParams,
    /// Share of the falling snow's depth, nearest first, that flies in front
    /// of him (0..1): 0 = he is in front of all of it, 1 = behind all of it.
    /// Snow drawn in front of windows is always in front of him too.
    pub front_snow: f64,
    /// Which monitors he flies over (GNOME's `santa-monitors`): the same
    /// choices as `enabled-on-monitors`.
    pub monitors: Monitors,
}

impl Default for SantaSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            // Windows defaults; GNOME's are 100-150 %.
            params: SantaParams {
                size_min: 0.6,
                size_max: 1.1,
                ..SantaParams::default()
            },
            front_snow: crate::core::layers::SANTA_FRONT as f64,
            monitors: Monitors::ALL,
        }
    }
}

/// Snow piling up along the bottom of each monitor (behind the taskbar).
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
    /// the depths and melting, set for Windows.
    fn default() -> Self {
        Self {
            bottom: true,
            // Deeper than GNOME's 48 px: the pile rests on the screen bottom,
            // and a Windows 10 taskbar covers its first 40 px.
            params: PileParams {
                max_depth: 86.0,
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
            // Windows defaults.
            streams: DriftLayer {
                opacity: 0.8,
                ..STREAMS
            },
            haze: DriftLayer {
                opacity: 0.1,
                ..HAZE
            },
        }
    }
}

/// The Snow tab settings each snow style keeps for itself, with defaults
/// of its own: switching style brings back what was
/// set for that style. The monitors are shared.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StyleSettings {
    /// Amount of snow, 0..1 (snowfield::SnowParams::amount).
    pub amount: f64,
    pub size: f64,
    pub fall_speed: f64,
    /// Used by Classic only.
    pub sway: f64,
    pub placement: Placement,
    pub coverage: f64,
    pub opacity: f64,
    /// Far distance (snowfield::SnowParams::far). Used by Realistic only.
    pub far: f64,
    /// Near distance (snowfield::SnowParams::near). Used by Realistic only.
    pub near: f64,
    /// Flake rotation (snowfield::SnowParams::rotation). Used by Realistic only.
    pub rotation: f64,
}

impl StyleSettings {
    /// A style's defaults.
    pub fn defaults(style: Style) -> Self {
        match style {
            Style::Classic => Self {
                amount: 0.53,
                size: 1.0,
                fall_speed: 0.95,
                sway: 1.0,
                placement: Placement::Desktop,
                coverage: 0.25,
                opacity: 1.0,
                far: 1.0,
                near: 1.0,
                rotation: 0.5,
            },
            Style::Realistic => Self {
                amount: 0.51,
                size: 0.9,
                fall_speed: 0.8,
                sway: 1.0,
                placement: Placement::Desktop,
                coverage: 0.25,
                opacity: 1.0,
                far: 1.0,
                near: 1.0,
                rotation: 0.5,
            },
        }
    }
}

/// The slot of a style in Settings::styles.
pub fn style_index(style: Style) -> usize {
    match style {
        Style::Classic => 0,
        Style::Realistic => 1,
    }
}

const STYLES: [Style; 2] = [Style::Classic, Style::Realistic];

fn style_key(style: Style) -> &'static str {
    match style {
        Style::Classic => "classic",
        Style::Realistic => "realistic",
    }
}

impl Default for Settings {
    /// GNOME's defaults, except where Windows has its own: wind, gusts, pile depths, spindrift opacity, Santa's
    /// size and each snow style's defaults.
    fn default() -> Self {
        let mut s = Self {
            snow: SnowParams::default(),
            wind: WindParams {
                strength: 60.0,
                gusts_per_minute: 3.0,
                gust_seconds: 4.0,
                randomness: 1.0,
                ..WindParams::default()
            },
            pile: PileSettings::default(),
            placement: Placement::Desktop,
            coverage: 0.25,
            styles: STYLES.map(StyleSettings::defaults),
            santa: SantaSettings::default(),
            frame_divisor: 2,
            pause_on_battery: true,
            pause_without_animations: false,
            monitors: Monitors::ALL,
            debug_stats: false,
            check_updates: true,
            ui_theme: UiTheme::System,
            paused: false,
        };
        s.load_style(StyleSettings::defaults(s.snow.style));
        s
    }
}

/// Ranges shown by the settings window; values are clamped to them on load.
pub mod range {
    pub const AMOUNT: (f64, f64) = (0.01, 1.0);
    pub const SIZE: (f64, f64) = (0.25, 3.0);
    pub const FALL_SPEED: (f64, f64) = (0.01, 2.0);
    pub const FAR: (f64, f64) = crate::core::particles::FAR_RANGE;
    pub const NEAR: (f64, f64) = crate::core::particles::NEAR_RANGE;
    pub const ROTATION: (f64, f64) = crate::core::particles::ROTATION_RANGE;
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
    /// The current style's Snow tab values, as they are now.
    pub fn style_settings(&self) -> StyleSettings {
        StyleSettings {
            amount: self.snow.amount,
            size: self.snow.size,
            fall_speed: self.snow.fall_speed,
            sway: self.snow.sway,
            placement: self.placement,
            coverage: self.coverage,
            opacity: self.snow.opacity,
            far: self.snow.far,
            near: self.snow.near,
            rotation: self.snow.rotation,
        }
    }

    fn load_style(&mut self, v: StyleSettings) {
        self.snow.amount = v.amount;
        self.snow.size = v.size;
        self.snow.fall_speed = v.fall_speed;
        self.snow.sway = v.sway;
        self.placement = v.placement;
        self.coverage = v.coverage;
        self.snow.opacity = v.opacity;
        self.snow.far = v.far;
        self.snow.near = v.near;
        self.snow.rotation = v.rotation;
    }

    /// Another snow style: the current one keeps its values, the new one's
    /// come back.
    pub fn switch_style(&mut self, style: Style) {
        if style == self.snow.style {
            return;
        }
        self.styles[style_index(self.snow.style)] = self.style_settings();
        self.snow.style = style;
        self.load_style(self.styles[style_index(style)]);
    }

    /// The current style's Snow tab values back to its defaults.
    pub fn reset_style(&mut self) {
        self.load_style(StyleSettings::defaults(self.snow.style));
    }

    /// Clamps every value to its range and keeps min ≤ max.
    pub fn sanitized(mut self) -> Self {
        let clamp = |v: f64, (lo, hi): (f64, f64), d: f64| {
            if v.is_finite() { v.clamp(lo, hi) } else { d }
        };
        let d = Settings::default();
        let s = &mut self.snow;
        s.amount = clamp(s.amount, range::AMOUNT, d.snow.amount);
        s.size = clamp(s.size, range::SIZE, d.snow.size);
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
        self.coverage = clamp(self.coverage, (0.0, 1.0), d.coverage);
        for style in STYLES {
            let dv = StyleSettings::defaults(style);
            let v = &mut self.styles[style_index(style)];
            v.amount = clamp(v.amount, range::AMOUNT, dv.amount);
            v.size = clamp(v.size, range::SIZE, dv.size);
            v.fall_speed = clamp(v.fall_speed, range::FALL_SPEED, dv.fall_speed);
            v.sway = clamp(v.sway, (0.0, 2.0), dv.sway);
            v.coverage = clamp(v.coverage, (0.0, 1.0), dv.coverage);
            v.opacity = clamp(v.opacity, (0.0, 1.0), dv.opacity);
            v.far = clamp(v.far, range::FAR, dv.far);
            v.near = clamp(v.near, range::NEAR, dv.near);
            v.rotation = clamp(v.rotation, range::ROTATION, dv.rotation);
        }
        self.styles[style_index(self.snow.style)] = self.style_settings();
        self.santa.params = sanitize_santa(self.santa.params);
        self.santa.front_snow = clamp(self.santa.front_snow, (0.0, 1.0), d.santa.front_snow);
        self.frame_divisor = self.frame_divisor.clamp(1, MAX_DIVISOR);
        self
    }

    pub fn to_text(&self) -> String {
        let s = &self.snow;
        let w = &self.wind;
        let p = &self.pile;
        let sa = &self.santa;
        let placement_text = |p: Placement| match p {
            Placement::Desktop => "desktop",
            Placement::AboveWindows => "above-windows",
        };
        let styles: String = STYLES
            .iter()
            .map(|&st| {
                let v = if st == s.style {
                    self.style_settings()
                } else {
                    self.styles[style_index(st)]
                };
                let k = style_key(st);
                format!(
                    "{k}-amount = {}\n\
                     {k}-snow-size = {}\n\
                     {k}-fall-speed = {}\n\
                     {k}-sway = {}\n\
                     {k}-snow-placement = {}\n\
                     {k}-coverage = {}\n\
                     {k}-opacity = {}\n\
                     {k}-far-distance = {}\n\
                     {k}-near-distance = {}\n\
                     {k}-rotation = {}\n",
                    v.amount,
                    v.size,
                    v.fall_speed,
                    v.sway,
                    placement_text(v.placement),
                    v.coverage,
                    v.opacity,
                    v.far,
                    v.near,
                    v.rotation
                )
            })
            .collect();
        let santa_monitors = sa.monitors.to_text();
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
            "# Snowdrift settings. Edited by the settings window; safe to edit by hand\n\
             # while Snowdrift is not running.\n\
             settings-version = {SETTINGS_VERSION}\n\
             style = {style}\n\
             {styles}\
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
             santa-snow-in-front = {}\n\
             santa-monitors = {santa_monitors}\n\
             frame-divisor = {}\n\
             pause-on-battery = {}\n\
             pause-without-animations = {}\n\
             enabled-on-monitors = {monitors}\n\
             debug-stats = {}\n\
             check-updates = {}\n\
             settings-theme = {theme}\n\
             paused = {}\n",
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
            self.check_updates,
            self.paused,
        )
    }

    pub fn from_text(text: &str) -> Self {
        let mut o = Settings::default();
        // Per style: Amount of snow and Far distance as read (new keys, then
        // the old keys they replace).
        let mut new_keys: [(Option<f64>, Option<f64>); 2] = [(None, None); 2];
        let mut old_keys: [(Option<f64>, Option<f64>); 2] = [(None, None); 2];
        for line in text.lines() {
            let line = line.trim();
            // The saved presets follow, in sections of their own.
            if line.starts_with('[') {
                break;
            }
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
                "style" => match value {
                    "classic" => o.snow.style = Style::Classic,
                    "realistic" => o.snow.style = Style::Realistic,
                    _ => {}
                },
                _ if let Some((st, field)) = STYLES.iter().find_map(|&st| {
                    key.strip_prefix(style_key(st))
                        .and_then(|r| r.strip_prefix('-'))
                        .map(|f| (st, f))
                }) =>
                {
                    let v = &mut o.styles[style_index(st)];
                    match field {
                        "snow-size" => set(&mut v.size, num(value)),
                        "fall-speed" => set(&mut v.fall_speed, num(value)),
                        "sway" => set(&mut v.sway, num(value)),
                        "snow-placement" => set(&mut v.placement, parse_placement(value)),
                        "coverage" => set(&mut v.coverage, num(value)),
                        "amount" => set(&mut new_keys[style_index(st)].0, num(value).map(Some)),
                        "far-distance" => {
                            set(&mut new_keys[style_index(st)].1, num(value).map(Some))
                        }
                        "opacity" => set(&mut v.opacity, num(value)),
                        "near-distance" => set(&mut v.near, num(value)),
                        "rotation" => set(&mut v.rotation, num(value)),
                        // Keys of settings files before version 2, on their
                        // old scales: a new key wins over them.
                        "density" => set(&mut old_keys[style_index(st)].0, num(value).map(Some)),
                        "faint-snow" => set(&mut old_keys[style_index(st)].1, num(value).map(Some)),
                        _ => {}
                    }
                }
                "santa-enabled" => set(&mut o.santa.enabled, flag(value)),
                "santa-interval" => set(&mut o.santa.params.interval, num(value)),
                "santa-speed" => set(&mut o.santa.params.speed, num(value)),
                "santa-wind" => set(&mut o.santa.params.wind, num(value)),
                "santa-size-min" => set(&mut o.santa.params.size_min, num(value)),
                "santa-size-max" => set(&mut o.santa.params.size_max, num(value)),
                "santa-snow-in-front" => set(&mut o.santa.front_snow, num(value)),
                "santa-monitors" => set(&mut o.santa.monitors, Monitors::parse(value)),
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
                "check-updates" => set(&mut o.check_updates, flag(value)),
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
        for (i, v) in o.styles.iter_mut().enumerate() {
            let (amount, far) = new_keys[i];
            let (density, faint) = old_keys[i];
            if let Some(a) = amount.or(density.map(particles::amount_from_density)) {
                v.amount = a;
            }
            if let Some(f) = far.or(faint.map(particles::far_from_faint)) {
                v.far = f;
            }
        }
        o.load_style(o.styles[style_index(o.snow.style)]);
        o.sanitized()
    }

    /// Whether `text` was written by a newer version of the app, whose
    /// settings this one may not know.
    pub fn is_newer(text: &str) -> bool {
        text.lines()
            .map(str::trim)
            .take_while(|l| !l.starts_with('['))
            .filter_map(|l| l.split_once('='))
            .find(|(k, _)| k.trim() == "settings-version")
            .and_then(|(_, v)| v.trim().parse::<u32>().ok())
            .is_some_and(|v| v > SETTINGS_VERSION)
    }

    /// Whether `text` has keys these settings no longer save (settings
    /// removed in an earlier version), so the file is worth rewriting.
    pub fn has_unknown_keys(text: &str) -> bool {
        let saved = Settings::default().to_text();
        let keys = |t: &str| -> Vec<String> {
            t.lines()
                .map(str::trim)
                .take_while(|l| !l.starts_with('['))
                .filter(|l| !l.starts_with('#') && !l.starts_with(';'))
                .filter_map(|l| l.split_once('=').map(|(k, _)| k.trim().to_string()))
                .collect()
        };
        let known = keys(&saved);
        keys(text).iter().any(|k| !known.contains(k))
    }
}

fn parse_placement(value: &str) -> Option<Placement> {
    match value {
        "desktop" => Some(Placement::Desktop),
        "above-windows" => Some(Placement::AboveWindows),
        _ => None,
    }
}

fn set<T>(slot: &mut T, value: Option<T>) {
    if let Some(v) = value {
        *slot = v;
    }
}

/// The Application tab's keys, and the tray's pause: a preset leaves these
/// alone; a preset covers everything else.
const APP_KEYS: [&str; 7] = [
    "frame-divisor",
    "pause-on-battery",
    "pause-without-animations",
    "debug-stats",
    "check-updates",
    "settings-theme",
    "paused",
];

/// The longest preset name kept, in characters.
pub const PRESET_NAME_MAX: usize = 64;

/// A preset the user saved on the Presets tab.
#[derive(Clone, Debug, PartialEq)]
pub struct Preset {
    pub name: String,
    /// Only what `apply_preset` takes counts; the Application tab's values
    /// are the defaults.
    pub settings: Settings,
}

impl Preset {
    /// A preset of everything in `s` but the Application tab's settings.
    pub fn new(name: &str, s: &Settings) -> Self {
        let mut settings = Settings::default();
        settings.apply_preset(s);
        Preset {
            name: clean_name(name),
            settings,
        }
    }
}

/// Moves item `from` into the gap before item `gap` (`len` = the end), as a
/// drop between two rows does. Returns where it lands, or None when it stays.
pub fn move_to_gap<T>(items: &mut Vec<T>, from: usize, gap: usize) -> Option<usize> {
    if from >= items.len() || gap > items.len() || gap == from || gap == from + 1 {
        return None;
    }
    let to = if gap > from { gap - 1 } else { gap };
    let item = items.remove(from);
    items.insert(to, item);
    Some(to)
}

/// One line, no control characters, trimmed, at most PRESET_NAME_MAX characters.
pub fn clean_name(name: &str) -> String {
    let one_line: String = name
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    one_line
        .trim()
        .chars()
        .take(PRESET_NAME_MAX)
        .collect::<String>()
        .trim()
        .to_string()
}

/// The presets that come with the app, on the Presets tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuiltIn {
    SilentNight,
    SnugAtHome,
    SnowedIn,
    BlizzardHygge,
}

impl BuiltIn {
    pub const ALL: [BuiltIn; 4] = [
        BuiltIn::SilentNight,
        BuiltIn::SnugAtHome,
        BuiltIn::SnowedIn,
        BuiltIn::BlizzardHygge,
    ];

    pub fn name(self) -> &'static str {
        match self {
            BuiltIn::SilentNight => "Silent Night",
            BuiltIn::SnugAtHome => "Snug at home",
            BuiltIn::SnowedIn => "Snowed in",
            BuiltIn::BlizzardHygge => "Blizzard hygge",
        }
    }

    /// One line on what the preset is like: its tile's tooltip.
    pub fn blurb(self) -> &'static str {
        match self {
            BuiltIn::SilentNight => "Classic and calming",
            BuiltIn::SnugAtHome => "Gentle realistic snowfall",
            BuiltIn::SnowedIn => "Soothing big lazy flakes",
            BuiltIn::BlizzardHygge => "Not for low-end PCs",
        }
    }

    /// The preset's text, in the preset file format.
    fn text(self) -> &'static str {
        match self {
            BuiltIn::SilentNight => SILENT_NIGHT,
            BuiltIn::SnugAtHome => SNUG_AT_HOME,
            BuiltIn::SnowedIn => SNOWED_IN,
            BuiltIn::BlizzardHygge => BLIZZARD_HYGGE,
        }
    }

    pub fn settings(self) -> Settings {
        Settings::from_text(self.text())
    }
}

/// "Silent Night": sparse Classic snow swaying in a steady breeze, Santa on.
const SILENT_NIGHT: &str = "\
style = classic\n\
classic-amount = 0.2\n\
classic-snow-size = 1\n\
classic-fall-speed = 1\n\
classic-sway = 1.15\n\
classic-snow-placement = desktop\n\
classic-coverage = 0.25\n\
classic-opacity = 0.95\n\
classic-far-distance = 1\n\
classic-near-distance = 1\n\
classic-rotation = 0.5\n\
realistic-amount = 0.44\n\
realistic-snow-size = 0.9\n\
realistic-fall-speed = 0.3\n\
realistic-sway = 1\n\
realistic-snow-placement = desktop\n\
realistic-coverage = 0.25\n\
realistic-opacity = 1\n\
realistic-far-distance = 1\n\
realistic-near-distance = 1\n\
realistic-rotation = 0.5\n\
wind = true\n\
wind-strength = 70\n\
gusts-per-minute = 4\n\
gust-seconds = 6.5\n\
wind-randomness = 1\n\
pile-bottom = true\n\
pile-max-depth = 86\n\
pile-min-depth = 14\n\
spindrift = 1\n\
spindrift-streams-opacity = 0.8\n\
spindrift-streams-height-min = 4\n\
spindrift-streams-height-max = 18\n\
spindrift-streams-noise-height = 15\n\
spindrift-haze-opacity = 0.1\n\
spindrift-haze-height-min = 40\n\
spindrift-haze-height-max = 85\n\
spindrift-haze-noise-height = 18\n\
pile-windows = true\n\
pile-window-max-depth = 26\n\
pile-window-erosion = 2\n\
pile-window-crumble = true\n\
pile-melt-rate = 2\n\
pile-growth = 6\n\
pile-erosion = 2\n\
santa-enabled = true\n\
santa-interval = 5\n\
santa-speed = 180\n\
santa-wind = 0.25\n\
santa-size-min = 0.75\n\
santa-size-max = 1.1\n\
santa-snow-in-front = 0.5\n\
santa-monitors = all\n\
enabled-on-monitors = all\n\
";

/// "Snug at home": close to the defaults, in the Realistic style, Santa 75-110 %.
const SNUG_AT_HOME: &str = "\
style = realistic\n\
classic-amount = 0.53\n\
classic-snow-size = 1\n\
classic-fall-speed = 0.95\n\
classic-sway = 1\n\
classic-snow-placement = desktop\n\
classic-coverage = 0.25\n\
classic-opacity = 1\n\
classic-far-distance = 1\n\
classic-near-distance = 1\n\
classic-rotation = 0.5\n\
realistic-amount = 0.53\n\
realistic-snow-size = 1\n\
realistic-fall-speed = 0.7\n\
realistic-sway = 1\n\
realistic-snow-placement = desktop\n\
realistic-coverage = 0.25\n\
realistic-opacity = 1\n\
realistic-far-distance = 1.15\n\
realistic-near-distance = 1.19\n\
realistic-rotation = 0.76\n\
wind = true\n\
wind-strength = 60\n\
gusts-per-minute = 3\n\
gust-seconds = 4\n\
wind-randomness = 1\n\
pile-bottom = true\n\
pile-max-depth = 86\n\
pile-min-depth = 14\n\
spindrift = 1\n\
spindrift-streams-opacity = 0.8\n\
spindrift-streams-height-min = 4\n\
spindrift-streams-height-max = 18\n\
spindrift-streams-noise-height = 15\n\
spindrift-haze-opacity = 0.1\n\
spindrift-haze-height-min = 40\n\
spindrift-haze-height-max = 85\n\
spindrift-haze-noise-height = 18\n\
pile-windows = true\n\
pile-window-max-depth = 26\n\
pile-window-erosion = 2\n\
pile-window-crumble = true\n\
pile-melt-rate = 2\n\
pile-growth = 6\n\
pile-erosion = 2\n\
santa-enabled = true\n\
santa-interval = 5\n\
santa-speed = 180\n\
santa-wind = 0.25\n\
santa-size-min = 0.75\n\
santa-size-max = 1.1\n\
santa-snow-in-front = 1\n\
santa-monitors = all\n\
enabled-on-monitors = all\n\
";

/// "Snowed in": few, big, slow Realistic flakes in a light wind, no Santa.
const SNOWED_IN: &str = "\
style = realistic\n\
classic-amount = 0.75\n\
classic-snow-size = 1.4\n\
classic-fall-speed = 0.95\n\
classic-sway = 1\n\
classic-snow-placement = desktop\n\
classic-coverage = 0.25\n\
classic-opacity = 1\n\
classic-far-distance = 1\n\
classic-near-distance = 1\n\
classic-rotation = 0.5\n\
realistic-amount = 0.3\n\
realistic-snow-size = 1.45\n\
realistic-fall-speed = 0.4\n\
realistic-sway = 1\n\
realistic-snow-placement = desktop\n\
realistic-coverage = 0.25\n\
realistic-opacity = 1\n\
realistic-far-distance = 1\n\
realistic-near-distance = 1\n\
realistic-rotation = 0.76\n\
wind = true\n\
wind-strength = 48\n\
gusts-per-minute = 3\n\
gust-seconds = 5\n\
wind-randomness = 0.4\n\
pile-bottom = true\n\
pile-max-depth = 86\n\
pile-min-depth = 14\n\
spindrift = 1\n\
spindrift-streams-opacity = 0.8\n\
spindrift-streams-height-min = 4\n\
spindrift-streams-height-max = 18\n\
spindrift-streams-noise-height = 15\n\
spindrift-haze-opacity = 0.1\n\
spindrift-haze-height-min = 40\n\
spindrift-haze-height-max = 85\n\
spindrift-haze-noise-height = 18\n\
pile-windows = true\n\
pile-window-max-depth = 26\n\
pile-window-erosion = 2\n\
pile-window-crumble = true\n\
pile-melt-rate = 2\n\
pile-growth = 6\n\
pile-erosion = 2\n\
santa-enabled = false\n\
santa-interval = 5\n\
santa-speed = 180\n\
santa-wind = 0.25\n\
santa-size-min = 0.6\n\
santa-size-max = 1.1\n\
santa-snow-in-front = 0.25\n\
santa-monitors = all\n\
enabled-on-monitors = all\n\
";

/// "Blizzard hygge": dense, big Realistic snow in strong, gusty wind, no Santa.
const BLIZZARD_HYGGE: &str = "\
style = realistic\n\
classic-amount = 0.75\n\
classic-snow-size = 1.4\n\
classic-fall-speed = 0.95\n\
classic-sway = 1\n\
classic-snow-placement = desktop\n\
classic-coverage = 0.25\n\
classic-opacity = 1\n\
classic-far-distance = 1\n\
classic-near-distance = 1\n\
classic-rotation = 0.5\n\
realistic-amount = 0.9\n\
realistic-snow-size = 1.44\n\
realistic-fall-speed = 0.8\n\
realistic-sway = 1\n\
realistic-snow-placement = desktop\n\
realistic-coverage = 0.25\n\
realistic-opacity = 1\n\
realistic-far-distance = 0.8\n\
realistic-near-distance = 0.7\n\
realistic-rotation = 0.65\n\
wind = true\n\
wind-strength = 90\n\
gusts-per-minute = 5\n\
gust-seconds = 5\n\
wind-randomness = 0.86\n\
pile-bottom = true\n\
pile-max-depth = 86\n\
pile-min-depth = 14\n\
spindrift = 1\n\
spindrift-streams-opacity = 0.8\n\
spindrift-streams-height-min = 4\n\
spindrift-streams-height-max = 18\n\
spindrift-streams-noise-height = 15\n\
spindrift-haze-opacity = 0.1\n\
spindrift-haze-height-min = 40\n\
spindrift-haze-height-max = 85\n\
spindrift-haze-noise-height = 18\n\
pile-windows = true\n\
pile-window-max-depth = 26\n\
pile-window-erosion = 2\n\
pile-window-crumble = true\n\
pile-melt-rate = 2\n\
pile-growth = 5\n\
pile-erosion = 2\n\
santa-enabled = false\n\
santa-interval = 5\n\
santa-speed = 180\n\
santa-wind = 0.25\n\
santa-size-min = 0.6\n\
santa-size-max = 1.1\n\
santa-snow-in-front = 0.25\n\
santa-monitors = all\n\
enabled-on-monitors = all\n\
";

impl Settings {
    /// Takes everything from `p` except the Application tab's settings
    /// (and the tray's pause), which stay as they are.
    pub fn apply_preset(&mut self, p: &Settings) {
        let keep = *self;
        *self = Settings {
            frame_divisor: keep.frame_divisor,
            pause_on_battery: keep.pause_on_battery,
            pause_without_animations: keep.pause_without_animations,
            debug_stats: keep.debug_stats,
            check_updates: keep.check_updates,
            ui_theme: keep.ui_theme,
            paused: keep.paused,
            ..*p
        };
        *self = self.sanitized();
    }

    /// The lines a preset section keeps: all but the Application tab's keys.
    fn preset_text(&self) -> String {
        self.to_text()
            .lines()
            .filter(|l| !l.starts_with('#'))
            .filter(|l| !APP_KEYS.contains(&line_key(l)))
            .map(|l| format!("{l}\n"))
            .collect()
    }
}

fn line_key(line: &str) -> &str {
    line.split_once('=').map_or("", |(k, _)| k.trim())
}

/// The keys in `text`, comments and blank lines left out.
fn keys_in(text: &str) -> Vec<&str> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with(';'))
        .map(line_key)
        .collect()
}

/// The settings file split into its parts: the settings before the first
/// section, then each section's name and text.
fn sections(text: &str) -> (String, Vec<(String, String)>) {
    let mut main = String::new();
    let mut rest: Vec<(String, String)> = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('[') && t.ends_with(']') {
            rest.push((t[1..t.len() - 1].trim().to_ascii_lowercase(), String::new()));
            continue;
        }
        let part = match rest.last_mut() {
            Some((_, body)) => body,
            None => &mut main,
        };
        part.push_str(line);
        part.push('\n');
    }
    (main, rest)
}

/// Reads the whole settings file: the settings and the saved presets.
/// Sections other than `[preset]` are ignored.
pub fn file_from_text(text: &str) -> (Settings, Vec<Preset>) {
    let (main, rest) = sections(text);
    let settings = Settings::from_text(&main);
    let presets = rest
        .iter()
        .filter(|(name, _)| name == "preset")
        .enumerate()
        .map(|(i, (_, body))| {
            let name = body
                .lines()
                .find(|l| line_key(l) == "name")
                .and_then(|l| l.split_once('='))
                .map(|(_, v)| clean_name(v))
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| format!("Custom preset {}", i + 1));
            Preset::new(&name, &Settings::from_text(body))
        })
        .collect();
    (settings, presets)
}

/// The whole settings file: the settings, then a `[preset]` section for each
/// saved preset, in the list's order.
pub fn file_to_text(s: &Settings, presets: &[Preset]) -> String {
    let mut text = s.to_text();
    for p in presets {
        text.push_str(&format!(
            "\n[preset]\nname = {}\n{}",
            p.name,
            p.settings.preset_text()
        ));
    }
    text
}

/// Whether the file has anything a rewrite would drop: keys the app no
/// longer saves, in the settings or in a preset, or an unknown section.
pub fn file_has_unknown_keys(text: &str) -> bool {
    let (main, rest) = sections(text);
    if Settings::has_unknown_keys(&main) {
        return true;
    }
    let known = Settings::default().preset_text();
    let mut known = keys_in(&known);
    known.push("name");
    rest.iter()
        .any(|(name, body)| name != "preset" || keys_in(body).iter().any(|k| !known.contains(k)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let mut s = Settings::default();
        s.snow.amount = 0.8;
        s.snow.size = 1.5;
        s.snow.sway = 0.6;
        s.snow.opacity = 0.7;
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
        s.coverage = 0.4;
        s.santa.enabled = false;
        s.santa.params.interval = 0.5;
        s.santa.params.speed = 300.0;
        s.santa.params.wind = 1.5;
        s.santa.params.size_min = 0.5;
        s.santa.params.size_max = 2.5;
        s.santa.front_snow = 0.6;
        s.santa.monitors = Monitors::PRIMARY;
        s.pile.streams.opacity = 0.5;
        s.pile.streams.height_max = 30.0;
        s.pile.haze.height_min = 10.0;
        s.pile.haze.noise_height = 7.0;
        s.pause_without_animations = true;
        s.debug_stats = true;
        s.check_updates = false;
        s.monitors = Monitors(1 | 1 << 2);
        s.ui_theme = UiTheme::Dark;
        s.styles[1].size = 2.0;
        s.styles[1].placement = Placement::AboveWindows;
        let s = s.sanitized();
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
    fn old_keys_are_ignored() {
        // Removed settings load as nothing, are dropped on the next save,
        // and mark the file as worth rewriting.
        let old = "quality = smooth\nlayers = 2\ndensity = 0.7\nsanta-front-snow = false\n";
        let s = Settings::from_text(old);
        assert_eq!(s, Settings::default());
        let text = s.to_text();
        assert!(!text.contains("quality") && !text.contains("layers"));
        assert!(Settings::has_unknown_keys(old));
        assert!(!Settings::has_unknown_keys(&text));
        assert!(!Settings::has_unknown_keys(
            "# comment\nclassic-sway = 0.5\n"
        ));
    }

    #[test]
    fn windows_defaults() {
        let d = Settings::default();
        assert_eq!(d.wind.strength, 60.0);
        assert_eq!(d.wind.gusts_per_minute, 3.0);
        assert_eq!(d.pile.params.max_depth, 86.0);
        assert_eq!((d.pile.streams.opacity, d.pile.haze.opacity), (0.8, 0.1));
        assert_eq!(
            (d.santa.params.size_min, d.santa.params.size_max),
            (0.6, 1.1)
        );
        assert_eq!((d.snow.amount, d.snow.fall_speed), (0.53, 0.95));
        let r = StyleSettings::defaults(Style::Realistic);
        assert_eq!(
            (r.amount, r.size, r.fall_speed, r.far),
            (0.51, 0.9, 0.8, 1.0)
        );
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
            "classic-amount = 9\nclassic-fall-speed = 0.001\nclassic-snow-size = 15\nclassic-sway = -1\nclassic-coverage = 2\nframe-divisor = 0\nwind-strength = -5\n",
        );
        assert_eq!(s.snow.amount, 1.0);
        assert_eq!(s.snow.fall_speed, 0.01);
        assert_eq!(s.snow.size, 3.0);
        assert_eq!(s.snow.sway, 0.0);
        assert_eq!(s.coverage, 1.0);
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
        let s =
            Settings::from_text("  ; comment\n# other\n  classic-fall-speed=1.5  \r\nwind=off\r\n");
        assert_eq!(s.snow.fall_speed, 1.5);
        assert!(!s.wind.enabled);
    }

    #[test]
    fn each_style_keeps_its_own_snow_tab() {
        let mut s = Settings::default();
        s.snow.size = 2.0;
        s.placement = Placement::AboveWindows;
        s.snow.amount = 0.8;
        s.switch_style(Style::Realistic);
        assert_eq!(
            s.style_settings(),
            StyleSettings::defaults(Style::Realistic)
        );
        assert_eq!(s.snow.amount, 0.51, "each style has its own amount");
        s.snow.fall_speed = 1.5;
        let s = Settings::from_text(&s.sanitized().to_text());
        assert_eq!(s.snow.fall_speed, 1.5);
        let mut s = s;
        s.switch_style(Style::Classic);
        assert_eq!((s.snow.size, s.placement), (2.0, Placement::AboveWindows));
        assert_eq!(s.snow.amount, 0.8);
        s.reset_style();
        assert_eq!(s.style_settings(), StyleSettings::defaults(Style::Classic));
    }

    #[test]
    fn presets_round_trip_after_the_settings() {
        let s = Settings {
            frame_divisor: 3,
            ..Settings::default()
        };
        let mut p = BuiltIn::BlizzardHygge.settings();
        p.monitors = Monitors::PRIMARY;
        let presets = vec![
            Preset::new("Evening = flurry", &p),
            Preset::new("Calm", &BuiltIn::SilentNight.settings()),
        ];
        let text = file_to_text(&s, &presets);
        let (s2, presets2) = file_from_text(&text);
        assert_eq!(s2, s);
        assert_eq!(presets2, presets);
        assert_eq!(presets2[0].name, "Evening = flurry");
        assert!(!file_has_unknown_keys(&text));
        // The settings never take a preset's values.
        assert_eq!(Settings::from_text(&text), s);
    }

    #[test]
    fn presets_leave_the_application_tab_alone() {
        let mut s = Settings {
            frame_divisor: 1,
            pause_on_battery: false,
            ui_theme: UiTheme::Dark,
            debug_stats: true,
            check_updates: false,
            paused: true,
            ..Settings::default()
        };
        let before = s;
        let p = BuiltIn::BlizzardHygge.settings();
        s.apply_preset(&p);
        assert_eq!(s.frame_divisor, 1);
        assert!(!s.pause_on_battery && s.debug_stats && s.paused);
        assert!(!s.check_updates);
        assert_eq!(s.ui_theme, UiTheme::Dark);
        assert_eq!(s.wind, p.wind);
        assert_eq!(s.snow, p.snow);
        assert_ne!(s, before);
        let text = Preset::new("x", &p).settings.preset_text();
        for k in APP_KEYS {
            assert!(!text.contains(k), "{k}");
        }
        // Every other setting is in a preset.
        let all = Settings::default().to_text();
        assert_eq!(keys_in(&text).len() + APP_KEYS.len(), keys_in(&all).len());
    }

    #[test]
    fn presets_keep_both_styles_and_monitors() {
        let mut p = Settings::default();
        p.switch_style(Style::Realistic);
        p.snow.amount = 0.7;
        p.switch_style(Style::Classic);
        p.snow.amount = 0.1;
        p.monitors = Monitors::display(2);
        p.santa.monitors = Monitors(1 | 1 << 2);
        let p = p.sanitized();
        let text = file_to_text(&Settings::default(), &[Preset::new("Two", &p)]);
        let (_, back) = file_from_text(&text);
        let mut s = Settings::default();
        s.apply_preset(&back[0].settings);
        assert_eq!(s.snow.amount, 0.1);
        assert_eq!(s.monitors, Monitors::display(2));
        assert_eq!(s.santa.monitors, Monitors(1 | 1 << 2));
        s.switch_style(Style::Realistic);
        assert_eq!(s.snow.amount, 0.7);
    }

    #[test]
    fn preset_sections_are_cleaned_on_rewrite() {
        let text = "wind-strength = 70\n\n[preset]\nname = Old\nwind-strength = 90\nquality = smooth\n\n[preset]\nwind = false\n\n[window]\nx = 3\n";
        assert!(file_has_unknown_keys(text));
        let (s, presets) = file_from_text(text);
        assert_eq!(s.wind.strength, 70.0);
        assert_eq!(presets.len(), 2);
        assert_eq!(presets[0].name, "Old");
        assert_eq!(presets[0].settings.wind.strength, 90.0);
        // Missing keys take their defaults.
        assert_eq!(presets[0].settings.pile, Settings::default().pile);
        assert_eq!(presets[1].name, "Custom preset 2");
        assert!(!presets[1].settings.wind.enabled);
        let rewritten = file_to_text(&s, &presets);
        assert!(!file_has_unknown_keys(&rewritten));
        assert!(!rewritten.contains("quality") && !rewritten.contains("[window]"));
    }

    #[test]
    fn knows_a_file_from_a_newer_version() {
        let ours = Settings::default().to_text();
        assert!(!Settings::is_newer(&ours));
        assert!(!Settings::is_newer("style = classic\n"));
        assert!(!Settings::is_newer("settings-version = x\n"));
        assert!(!Settings::is_newer("[preset]\nsettings-version = 99\n"));
        assert!(Settings::is_newer("# hi\nsettings-version = 99\n"));
    }

    #[test]
    fn preset_names_are_one_short_line() {
        assert_eq!(clean_name("  a\nb\tc  "), "a b c");
        assert_eq!(
            clean_name(&"x".repeat(100)).chars().count(),
            PRESET_NAME_MAX
        );
        assert_eq!(clean_name("   "), "");
    }

    #[test]
    fn presets_move_between_rows_and_keep_their_order() {
        let mut v = vec!['a', 'b', 'c', 'd'];
        assert_eq!(move_to_gap(&mut v, 1, 1), None);
        assert_eq!(move_to_gap(&mut v, 1, 2), None);
        assert_eq!(move_to_gap(&mut v, 4, 0), None);
        assert_eq!(move_to_gap(&mut v, 0, 5), None);
        assert_eq!(move_to_gap(&mut v, 0, 4), Some(3));
        assert_eq!(v, ['b', 'c', 'd', 'a']);
        assert_eq!(move_to_gap(&mut v, 3, 0), Some(0));
        assert_eq!(v, ['a', 'b', 'c', 'd']);
        assert_eq!(move_to_gap(&mut v, 2, 1), Some(1));
        assert_eq!(v, ['a', 'c', 'b', 'd']);
        // The file keeps the list's order.
        let mut presets: Vec<Preset> = BuiltIn::ALL
            .iter()
            .map(|b| Preset::new(b.name(), &b.settings()))
            .collect();
        move_to_gap(&mut presets, 3, 0);
        let (_, back) = file_from_text(&file_to_text(&Settings::default(), &presets));
        assert_eq!(back, presets);
        assert_eq!(back[0].name, "Blizzard hygge");
    }

    #[test]
    fn built_ins_match_their_description() {
        let d = Settings::default();
        let realistic = style_index(Style::Realistic);
        let classic = style_index(Style::Classic);
        for b in BuiltIn::ALL {
            let p = b.settings();
            assert_eq!(p, p.sanitized(), "{}", b.name());
            // Every key of the preset text is still read.
            assert!(!Settings::has_unknown_keys(b.text()), "{}", b.name());
            // A preset covers nothing of the Application tab.
            assert_eq!(Preset::new(b.name(), &p).settings, p, "{}", b.name());
        }
        assert_eq!(
            BuiltIn::ALL.map(BuiltIn::name),
            [
                "Silent Night",
                "Snug at home",
                "Snowed in",
                "Blizzard hygge"
            ]
        );

        let calm = BuiltIn::SilentNight.settings();
        assert_eq!(calm.snow.style, Style::Classic);
        assert!(calm.santa.enabled);
        assert_eq!(calm.snow.amount, 0.2);
        assert_eq!(calm.snow.opacity, 0.95);
        assert_eq!(calm.styles[classic].sway, 1.15);
        assert_eq!(calm.wind.gust_seconds, 6.5);

        let snug = BuiltIn::SnugAtHome.settings();
        assert_eq!(snug.snow.style, Style::Realistic);
        assert_eq!(snug.wind, d.wind);
        assert_eq!(snug.pile.params.growth, 6.0);
        assert_eq!(snug.snow.amount, 0.53);
        assert_eq!(snug.snow.far, 1.15);
        assert_eq!(snug.snow.near, 1.19);
        assert_eq!(snug.snow.rotation, 0.76);

        let snowed = BuiltIn::SnowedIn.settings();
        assert_eq!(snowed.snow.style, Style::Realistic);
        assert!(!snowed.santa.enabled);
        assert!(snowed.snow.size > d.styles[realistic].size);
        assert!(snowed.snow.fall_speed < d.styles[realistic].fall_speed);
        assert!(snowed.wind.strength < d.wind.strength);
        assert_eq!(snowed.wind.randomness, 0.4);

        let storm = BuiltIn::BlizzardHygge.settings();
        assert_eq!(storm.snow.style, Style::Realistic);
        assert!(!storm.santa.enabled);
        assert!(storm.wind.gusts_per_minute > d.wind.gusts_per_minute);
        assert!(storm.wind.gust_seconds > d.wind.gust_seconds);
        assert!(storm.wind.strength > d.wind.strength);
        assert!(storm.snow.amount > snug.snow.amount && storm.snow.size > snug.snow.size);
        assert_eq!(storm.snow.amount, 0.9);
        assert_eq!(storm.snow.far, 0.8);
        assert_eq!(storm.snow.near, 0.7);
        assert_eq!(storm.snow.rotation, 0.65);
        assert_eq!(storm.wind.randomness, 0.86);

        for p in [&calm, &snug] {
            let sp = &p.santa.params;
            assert_eq!((sp.size_min, sp.size_max), (0.75, 1.1));
        }
    }

    #[test]
    fn old_files_convert_and_new_keys_win() {
        // A settings file from before version 2: old amount and faint snow
        // keys, a fall speed above the new top.
        let old = "style = realistic\nrealistic-density = 0.26\nrealistic-faint-snow = 0.35\n\
                   realistic-fall-speed = 3\nclassic-density = 0.88\nclassic-faint-snow = 0.1\n";
        let s = Settings::from_text(old);
        assert!((s.snow.amount - 0.53).abs() < 0.005, "{}", s.snow.amount);
        assert!((s.snow.far - 1.15).abs() < 1e-9);
        assert_eq!(s.snow.fall_speed, 2.0);
        let c = s.styles[style_index(Style::Classic)];
        assert_eq!((c.amount, c.far), (1.0, 0.8));
        assert!(Settings::has_unknown_keys(old));
        // Saved again, only the new keys and the version are written.
        let text = s.to_text();
        assert!(text.starts_with("# Snowdrift settings."));
        assert!(text.contains("settings-version = 2\n"));
        assert!(
            text.contains("realistic-amount = ")
                && text.contains("realistic-far-distance = 1.15\n")
        );
        assert!(!text.contains("-density") && !text.contains("faint-snow"));
        assert!(!Settings::has_unknown_keys(&text));
        assert_eq!(Settings::from_text(&text), s);
        // A new key wins over its old one, whichever comes first.
        for t in [
            "realistic-amount = 0.2\nrealistic-density = 0.9\nrealistic-far-distance = 1.5\nrealistic-faint-snow = 0\n",
            "realistic-density = 0.9\nrealistic-amount = 0.2\nrealistic-faint-snow = 0\nrealistic-far-distance = 1.5\n",
        ] {
            let v = Settings::from_text(t).styles[style_index(Style::Realistic)];
            assert_eq!((v.amount, v.far), (0.2, 1.5), "{t}");
        }
        // Out of range: the nearest limit.
        let v = Settings::from_text("realistic-far-distance = 7\nclassic-far-distance = 0\n");
        assert_eq!(v.styles[style_index(Style::Realistic)].far, 2.0);
        assert_eq!(v.styles[style_index(Style::Classic)].far, 0.5);
        let v = Settings::from_text(
            "style = realistic\nrealistic-near-distance = 1.6\nclassic-near-distance = 0.1\n",
        );
        assert_eq!(v.snow.near, 1.6);
        assert_eq!(v.styles[style_index(Style::Classic)].near, 0.5);
        let r = Settings::from_text("realistic-rotation = 1.2\nclassic-rotation = -1\n");
        assert_eq!(r.styles[style_index(Style::Realistic)].rotation, 1.2);
        assert_eq!(r.styles[style_index(Style::Classic)].rotation, 0.0);
        assert_eq!(
            Settings::default().styles[style_index(Style::Realistic)].rotation,
            0.5
        );
        assert_eq!(Settings::from_text(&r.to_text()), r);
        assert!(v.to_text().contains("realistic-near-distance = 1.6\n"));
        assert_eq!(Settings::from_text(&v.to_text()), v);
        // Saved presets convert the same way.
        let file = "wind = true\n\n[preset]\nname = Mine\nstyle = realistic\nrealistic-density = 0.45\nrealistic-faint-snow = 0.25\n";
        let (_, presets) = file_from_text(file);
        let p = &presets[0];
        assert!((p.settings.snow.amount - 0.75).abs() < 0.005);
        assert_eq!(p.settings.snow.far, 1.0);
    }
}
