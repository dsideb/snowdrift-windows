//! User settings: what the settings window edits and the app applies live.
//! Saved as a small `key = value` text file (`%APPDATA%\Snowdrift\settings.ini`).
//!
//! Reading never fails: unknown keys and bad values are ignored, missing keys
//! keep their defaults, and everything is clamped to its range. So a file from
//! an older or newer version, or one edited by hand, always loads.

use super::heightmap::{PileParams, sanitize_pile};
use super::layers::Placement;
use super::santa::{SantaParams, sanitize_santa};
use super::snowfield::{SnowParams, Style, sanitize};
use super::spindrift::{DriftLayer, HAZE, MAX_INTENSITY, STREAMS};
use super::wind::{MAX_RANDOMNESS, WindParams};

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
    /// Share of the falling snow's depth, nearest first, that flies in front
    /// of him (0..1): 0 = he is in front of all of it, 1 = behind all of it.
    /// Snow drawn in front of windows is always in front of him too.
    pub front_snow: f64,
    pub monitors: SantaMonitors,
}

impl Default for SantaSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            // Nicolas's Windows defaults (2026-12-08); GNOME's are 100-150 %.
            params: SantaParams {
                size_min: 0.6,
                size_max: 1.1,
                ..SantaParams::default()
            },
            front_snow: crate::core::layers::SANTA_FRONT as f64,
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
            // Nicolas's Windows defaults (2026-12-08).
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
/// of its own (Nicolas, 2026-12-08): switching style brings back what was
/// set for that style. The monitors are shared.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StyleSettings {
    /// Amount of snow.
    pub density: f64,
    pub size: f64,
    pub fall_speed: f64,
    /// Used by Classic only.
    pub sway: f64,
    pub placement: Placement,
    pub coverage: f64,
    pub opacity: f64,
}

impl StyleSettings {
    /// A style's defaults (Nicolas, 2026-12-08).
    pub fn defaults(style: Style) -> Self {
        match style {
            Style::Classic => Self {
                density: 0.26,
                size: 1.0,
                fall_speed: 0.95,
                sway: 1.0,
                placement: Placement::Desktop,
                coverage: 0.25,
                opacity: 1.0,
            },
            Style::Realistic => Self {
                density: 0.25,
                size: 0.9,
                fall_speed: 0.8,
                sway: 1.0,
                placement: Placement::Desktop,
                coverage: 0.25,
                opacity: 1.0,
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
    /// GNOME's defaults, except where Nicolas set Windows ones (2026-12-05,
    /// 2026-12-08): wind, gusts, pile depths, spindrift opacity, Santa's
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
            ui_theme: UiTheme::System,
            paused: false,
        };
        s.load_style(StyleSettings::defaults(s.snow.style));
        s
    }
}

/// Ranges shown by the settings window; values are clamped to them on load.
pub mod range {
    pub const DENSITY: (f64, f64) = (0.05, 1.0);
    pub const SIZE: (f64, f64) = (0.25, 3.0);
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
    /// The current style's Snow tab values, as they are now.
    pub fn style_settings(&self) -> StyleSettings {
        StyleSettings {
            density: self.snow.density,
            size: self.snow.size,
            fall_speed: self.snow.fall_speed,
            sway: self.snow.sway,
            placement: self.placement,
            coverage: self.coverage,
            opacity: self.snow.opacity,
        }
    }

    fn load_style(&mut self, v: StyleSettings) {
        self.snow.density = v.density;
        self.snow.size = v.size;
        self.snow.fall_speed = v.fall_speed;
        self.snow.sway = v.sway;
        self.placement = v.placement;
        self.coverage = v.coverage;
        self.snow.opacity = v.opacity;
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
        s.density = clamp(s.density, range::DENSITY, d.snow.density);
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
            v.density = clamp(v.density, range::DENSITY, dv.density);
            v.size = clamp(v.size, range::SIZE, dv.size);
            v.fall_speed = clamp(v.fall_speed, range::FALL_SPEED, dv.fall_speed);
            v.sway = clamp(v.sway, (0.0, 2.0), dv.sway);
            v.coverage = clamp(v.coverage, (0.0, 1.0), dv.coverage);
            v.opacity = clamp(v.opacity, (0.0, 1.0), dv.opacity);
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
                    "{k}-density = {}\n\
                     {k}-snow-size = {}\n\
                     {k}-fall-speed = {}\n\
                     {k}-sway = {}\n\
                     {k}-snow-placement = {}\n\
                     {k}-coverage = {}\n\
                     {k}-opacity = {}\n",
                    v.density,
                    v.size,
                    v.fall_speed,
                    v.sway,
                    placement_text(v.placement),
                    v.coverage,
                    v.opacity
                )
            })
            .collect();
        let santa_monitors = match sa.monitors {
            SantaMonitors::All => "all",
            SantaMonitors::Primary => "primary",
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
            self.paused,
        )
    }

    pub fn from_text(text: &str) -> Self {
        let mut o = Settings::default();
        // Before 0.12.0 the Snow tab values were not kept per style: they
        // go to the style the file was saved with, unless it has its own.
        // Per field (size, fall speed, sway, placement, coverage): the old
        // key's value, and which styles had their own.
        let mut legacy_density = None;
        let mut legacy_size = None;
        let mut legacy_fall = None;
        let mut legacy_placement = None;
        let mut legacy_coverage = None;
        let mut legacy_santa_front = None;
        let mut santa_front_known = false;
        let mut own = [[false; 7]; 2];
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
                "density" => legacy_density = num(value),
                "snow-size" => legacy_size = num(value),
                "fall-speed" => legacy_fall = num(value),
                "snow-placement" => legacy_placement = parse_placement(value),
                "coverage" => legacy_coverage = num(value),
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
                    let i = style_index(st);
                    let v = &mut o.styles[i];
                    let (f, known) = match field {
                        "snow-size" => (0, put(&mut v.size, num(value))),
                        "fall-speed" => (1, put(&mut v.fall_speed, num(value))),
                        "sway" => (2, put(&mut v.sway, num(value))),
                        "snow-placement" => (3, put(&mut v.placement, parse_placement(value))),
                        "coverage" => (4, put(&mut v.coverage, num(value))),
                        "density" => (5, put(&mut v.density, num(value))),
                        "opacity" => (6, put(&mut v.opacity, num(value))),
                        _ => (0, false),
                    };
                    own[i][f] |= known;
                }
                "santa-enabled" => set(&mut o.santa.enabled, flag(value)),
                "santa-interval" => set(&mut o.santa.params.interval, num(value)),
                "santa-speed" => set(&mut o.santa.params.speed, num(value)),
                "santa-wind" => set(&mut o.santa.params.wind, num(value)),
                "santa-size-min" => set(&mut o.santa.params.size_min, num(value)),
                "santa-size-max" => set(&mut o.santa.params.size_max, num(value)),
                "santa-snow-in-front" => {
                    set(&mut o.santa.front_snow, num(value));
                    santa_front_known = true;
                }
                // Before 0.12.3: on/off, on = GNOME's front layer of four.
                "santa-front-snow" => {
                    legacy_santa_front = flag(value)
                        .map(|on| if on { crate::core::layers::SANTA_FRONT as f64 } else { 0.0 })
                }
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
        let i = style_index(o.snow.style);
        let v = &mut o.styles[i];
        if !own[i][0] {
            set(&mut v.size, legacy_size);
        }
        if !own[i][1] {
            set(&mut v.fall_speed, legacy_fall);
        }
        if !own[i][3] {
            set(&mut v.placement, legacy_placement);
        }
        if !own[i][4] {
            set(&mut v.coverage, legacy_coverage);
        }
        if !own[i][5] {
            set(&mut v.density, legacy_density);
        }
        if !santa_front_known {
            set(&mut o.santa.front_snow, legacy_santa_front);
        }
        o.load_style(o.styles[i]);
        o.sanitized()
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

/// As set; true when there was a value.
fn put<T>(slot: &mut T, value: Option<T>) -> bool {
    let some = value.is_some();
    set(slot, value);
    some
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let mut s = Settings::default();
        s.snow.density = 0.8;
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
        s.santa.monitors = SantaMonitors::Primary;
        s.pile.streams.opacity = 0.5;
        s.pile.streams.height_max = 30.0;
        s.pile.haze.height_min = 10.0;
        s.pile.haze.noise_height = 7.0;
        s.pause_without_animations = true;
        s.debug_stats = true;
        s.monitors = Monitors(1 | 1 << 2);
        s.ui_theme = UiTheme::Dark;
        s.styles[1].size = 2.0;
        s.styles[1].placement = Placement::AboveWindows;
        let s = s.sanitized();
        assert_eq!(Settings::from_text(&s.to_text()), s);
    }

    #[test]
    fn santa_front_snow_from_the_old_switch() {
        let off = Settings::from_text("santa-front-snow = false\n");
        assert_eq!(off.santa.front_snow, 0.0);
        let on = Settings::from_text("santa-front-snow = true\n");
        assert_eq!(on.santa.front_snow, f64::from(crate::core::layers::SANTA_FRONT));
        let new = Settings::from_text("santa-front-snow = false\nsanta-snow-in-front = 1\n");
        assert_eq!(new.santa.front_snow, 1.0);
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
        // Flake quality went in 0.10.11, layers and flake sizes in 0.11.0;
        // files that still have them load with the defaults.
        let s = Settings::from_text(
            "quality = smooth\nsize-min = 3\nsize-max = 12\nlayers = 2\nlayers-over-windows = 2\ndensity = 0.7\n",
        );
        assert_eq!(s.snow.density, 0.7);
        assert_eq!(s.snow.size, 1.0);
        assert_eq!(s.coverage, 0.25);
        let text = s.to_text();
        assert!(!text.contains("quality") && !text.contains("layers"));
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
        assert_eq!((d.snow.density, d.snow.fall_speed), (0.26, 0.95));
        let r = StyleSettings::defaults(Style::Realistic);
        assert_eq!((r.density, r.size, r.fall_speed), (0.25, 0.9, 0.8));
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
            "density = 9\nsnow-size = 15\nclassic-sway = -1\ncoverage = 2\nframe-divisor = 0\nwind-strength = -5\n",
        );
        assert_eq!(s.snow.density, 1.0);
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
        let s = Settings::from_text("  ; comment\n# other\n  fall-speed=2.5  \r\nwind=off\r\n");
        assert_eq!(s.snow.fall_speed, 2.5);
        assert!(!s.wind.enabled);
    }

    #[test]
    fn each_style_keeps_its_own_snow_tab() {
        let mut s = Settings::default();
        s.snow.size = 2.0;
        s.placement = Placement::AboveWindows;
        s.snow.density = 0.8;
        s.switch_style(Style::Realistic);
        assert_eq!(
            s.style_settings(),
            StyleSettings::defaults(Style::Realistic)
        );
        assert_eq!(s.snow.density, 0.25, "each style has its own amount");
        s.snow.fall_speed = 1.5;
        let s = Settings::from_text(&s.sanitized().to_text());
        assert_eq!(s.snow.fall_speed, 1.5);
        let mut s = s;
        s.switch_style(Style::Classic);
        assert_eq!((s.snow.size, s.placement), (2.0, Placement::AboveWindows));
        assert_eq!(s.snow.density, 0.8);
        s.reset_style();
        assert_eq!(s.style_settings(), StyleSettings::defaults(Style::Classic));
    }

    #[test]
    fn old_snow_tab_keys_go_to_the_saved_style() {
        let s = Settings::from_text(
            "style = realistic\nsnow-size = 1.5\nfall-speed = 0.5\nclassic-sway = 0.3\ncoverage = 0.6\n",
        );
        assert_eq!(s.snow.style, Style::Realistic);
        assert_eq!(
            (s.snow.size, s.snow.fall_speed, s.coverage),
            (1.5, 0.5, 0.6)
        );
        let c = s.styles[style_index(Style::Classic)];
        assert_eq!((c.size, c.sway), (1.0, 0.3));
    }
}
