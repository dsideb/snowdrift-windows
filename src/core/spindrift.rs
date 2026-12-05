//! The per-frame state behind the spindrift drawn by the snow shader: thin
//! streams of snow the wind blows off the bottom pile's crests while it blows
//! harder than EROSION_THRESHOLD. Port of snowdrift-gnome's
//! src/core/spindrift.ts; keep the two in step.
//!
//! The look is all GPU: this only turns the wind into four floats per frame.
//!   x: signed strength, -1..1 (sign = direction), from the speed of the
//!      airborne snow (the wind's, with inertia), eased in and out so the
//!      streams fade instead of popping;
//!   y, z: how far the streams' noise pattern has moved, in pattern cells,
//!      near the surface (slower) and higher up (faster), wrapped at
//!      DRIFT_PERIOD so floats stay small. Blending the two by height gives a
//!      shear that keeps the streaks changing shape without a time uniform.
//!   w: height gain from the spindrift setting, sqrt(intensity): the streams
//!      rise w times higher and are w² times more opaque (capped at opaque).
//! The pile's shape is changed by the CPU heightmap (heightmap.rs); the
//! spindrift is only the visible part of that transport.

use super::heightmap::EROSION_THRESHOLD;
use super::snowfield::wrap;

/// Width of one noise cell of the streams, px (streaks are long along the wind).
pub const DRIFT_CELL: f64 = 32.0;
/// Noise cell ids repeat every DRIFT_PERIOD cells; the offsets wrap at the same value.
pub const DRIFT_PERIOD: f64 = 256.0;

/// The look of one spindrift layer (bright streams or diffuse haze). Heights
/// are where the layer has faded out above the surface, px, before the gain.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DriftLayer {
    /// Opacity at the densest point, 0..1.
    pub opacity: f32,
    /// Height just past the erosion threshold.
    pub height_min: f32,
    /// Height in a full gale (40 px/s past the threshold).
    pub height_max: f32,
    /// Height of one row of the layer's noise, px: smaller = finer, flatter streaks.
    pub noise_height: f32,
}

impl DriftLayer {
    /// The shader value (u_stream / u_haze).
    pub fn uniform(&self) -> [f32; 4] {
        [
            self.opacity,
            self.height_min,
            self.height_max,
            self.noise_height,
        ]
    }
}

/// The GNOME schema's defaults (tuned by Nicolas on GNOME 40, 2026-11-25).
pub const STREAMS: DriftLayer = DriftLayer {
    opacity: 0.85,
    height_min: 4.0,
    height_max: 18.0,
    noise_height: 15.0,
};
pub const HAZE: DriftLayer = DriftLayer {
    opacity: 0.12,
    height_min: 40.0,
    height_max: 85.0,
    noise_height: 18.0,
};

/// Highest spindrift intensity.
pub const MAX_INTENSITY: f64 = 3.0;
/// Wind above the threshold at which the spindrift reaches full strength, px/s.
const FULL_EXCESS: f64 = 40.0;
/// Inertia (Nicolas, 2026-12-01): the airborne snow does not follow the wind
/// at once. It catches a stronger wind in about a second and keeps blowing for
/// a few seconds after the wind drops. Time constants, s.
const SPEED_UP: f64 = 0.33;
const SPEED_DOWN: f64 = 1.5;
/// Strength (opacity) easing on top of that, so it never pops.
const ATTACK: f64 = 0.25;
const RELEASE: f64 = 0.9;
/// Haze size shrinking after the wind drops: slower than it fades.
const HAZE_SHRINK: f64 = 2.5;
/// Stream speeds near the surface and high up, as shares of the snow speed.
const SLOW: f64 = 0.55;
const FAST: f64 = 1.1;

#[derive(Clone, Debug)]
pub struct Spindrift {
    /// Strength, slow offset, fast offset, height gain.
    uniform: [f32; 4],
    /// Haze size, 0..1: follows the strength up, shrinks behind it.
    haze_size: f32,
    strength: f64,
    /// Speed of the airborne snow, px/s, signed: the wind's, with inertia.
    speed: f64,
    slow: f64,
    fast: f64,
}

impl Default for Spindrift {
    fn default() -> Self {
        Self {
            uniform: [0.0, 0.0, 0.0, 1.0],
            haze_size: 0.0,
            strength: 0.0,
            speed: 0.0,
            slow: 0.0,
            fast: 0.0,
        }
    }
}

impl Spindrift {
    /// The target strength for a wind speed (px/s), -1..1. `intensity` only
    /// switches it off at 0; its size goes to the shader as the height gain.
    pub fn target(wind: f64, intensity: f64) -> f64 {
        let excess = wind.abs() - EROSION_THRESHOLD;
        if excess.is_nan() || excess <= 0.0 || intensity.is_nan() || intensity <= 0.0 {
            return 0.0;
        }
        let s = (excess / FULL_EXCESS).min(1.0);
        if wind > 0.0 { s } else { -s }
    }

    /// True while anything is drawn.
    pub fn active(&self) -> bool {
        self.strength != 0.0
    }

    pub fn snow_speed(&self) -> f64 {
        self.speed
    }

    pub fn uniform(&self) -> [f32; 4] {
        self.uniform
    }

    pub fn haze_size(&self) -> f32 {
        self.haze_size
    }

    /// Advances by `dt` s in a wind of `wind` px/s, at `intensity`
    /// (0..MAX_INTENSITY, 1 = default).
    pub fn step(&mut self, dt: f64, wind: f64, intensity: f64) {
        if dt.is_nan() || dt <= 0.0 {
            return;
        }
        // Picking up: the wind is stronger than the snow and blows the same way
        // (or the snow is still). A wind turning round first slows the snow down.
        let gaining = wind.abs() > self.speed.abs() && wind * self.speed >= 0.0;
        let tau = if gaining { SPEED_UP } else { SPEED_DOWN };
        self.speed = wind + (self.speed - wind) * (-dt / tau).exp();
        let target = Self::target(self.speed, intensity);
        if intensity > 0.0 {
            self.uniform[3] = intensity.min(MAX_INTENSITY).sqrt() as f32;
        }
        let tau = if target.abs() > self.strength.abs() {
            ATTACK
        } else {
            RELEASE
        };
        self.strength = target + (self.strength - target) * (-dt / tau).exp();
        if self.strength.abs() < 0.005 && target == 0.0 {
            self.strength = 0.0;
        }
        let s = self.strength.abs();
        let size = f64::from(self.haze_size);
        self.haze_size = if s == 0.0 {
            0.0
        } else if s >= size {
            s as f32
        } else {
            (s + (size - s) * (-dt / HAZE_SHRINK).exp()) as f32
        };
        if self.strength != 0.0 {
            self.slow = wrap(
                self.slow + self.speed * SLOW * dt / DRIFT_CELL,
                DRIFT_PERIOD,
            );
            self.fast = wrap(
                self.fast + self.speed * FAST * dt / DRIFT_CELL,
                DRIFT_PERIOD,
            );
        }
        self.uniform[0] = self.strength as f32;
        self.uniform[1] = self.slow as f32;
        self.uniform[2] = self.fast as f32;
    }

    pub fn reset(&mut self) {
        self.strength = 0.0;
        self.speed = 0.0;
        self.uniform[0] = 0.0;
        self.haze_size = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: f64 = 1.0 / 30.0;

    fn run(d: &mut Spindrift, seconds: f64, wind: f64, intensity: f64) {
        let mut t = 0.0;
        while t < seconds {
            d.step(FRAME, wind, intensity);
            t += FRAME;
        }
    }

    #[test]
    fn nothing_below_the_threshold_or_when_off() {
        assert_eq!(Spindrift::target(EROSION_THRESHOLD - 1.0, 1.0), 0.0);
        assert_eq!(Spindrift::target(-EROSION_THRESHOLD, 1.0), 0.0);
        assert_eq!(Spindrift::target(500.0, 0.0), 0.0);
        let mut d = Spindrift::default();
        run(&mut d, 5.0, 30.0, 1.0);
        assert!(!d.active());
        assert_eq!(d.uniform(), [0.0, 0.0, 0.0, 1.0]);
        run(&mut d, 5.0, 150.0, 0.0);
        assert!(!d.active());
    }

    #[test]
    fn strength_is_signed_and_capped() {
        assert!(Spindrift::target(EROSION_THRESHOLD + 30.0, 1.0) > 0.4);
        assert!(Spindrift::target(-(EROSION_THRESHOLD + 30.0), 1.0) < -0.4);
        assert_eq!(Spindrift::target(1000.0, 3.0), 1.0);
        assert_eq!(Spindrift::target(1000.0, 0.5), 1.0);
    }

    #[test]
    fn intensity_sets_the_height_gain() {
        let mut d = Spindrift::default();
        run(&mut d, 3.0, 150.0, 1.0);
        assert_eq!(d.uniform()[3], 1.0);
        let strength = d.uniform()[0];
        run(&mut d, FRAME, 150.0, 4.0);
        assert_eq!(d.uniform()[3], 3f32.sqrt());
        assert!((d.uniform()[0] - strength).abs() < 1e-3);
        run(&mut d, FRAME, 150.0, 0.25);
        assert_eq!(d.uniform()[3], 0.5);
    }

    #[test]
    fn fades_in_and_back_out_to_zero() {
        let mut d = Spindrift::default();
        run(&mut d, 0.25, 150.0, 1.0);
        let early = d.uniform()[0];
        run(&mut d, 3.0, 150.0, 1.0);
        assert!(early > 0.0 && early < d.uniform()[0]);
        assert!(d.uniform()[0] > 0.95);
        run(&mut d, 10.0, 10.0, 1.0);
        assert_eq!(d.uniform()[0], 0.0);
        assert!(!d.active());
    }

    #[test]
    fn streams_move_downwind_higher_faster_wrapped() {
        let mut d = Spindrift::default();
        run(&mut d, 2.0, 150.0, 1.0);
        let [_, slow, fast, _] = d.uniform();
        assert!(slow > 0.0 && fast > slow, "{slow} {fast}");
        run(&mut d, 600.0, 150.0, 1.0);
        for v in &d.uniform()[1..3] {
            assert!((0.0..DRIFT_PERIOD as f32).contains(v), "{v}");
        }
    }

    #[test]
    fn inertia_catches_a_gust_and_lingers() {
        let mut d = Spindrift::default();
        run(&mut d, 2.0, 20.0, 1.0);
        run(&mut d, 0.2, 150.0, 1.0);
        assert!(
            d.snow_speed() > 40.0 && d.snow_speed() < 120.0,
            "{}",
            d.snow_speed()
        );
        run(&mut d, 0.8, 150.0, 1.0);
        assert!(d.snow_speed() > 140.0);
        run(&mut d, 1.5, 20.0, 1.0);
        assert!(d.active(), "still blowing 1.5 s after the wind dropped");
        run(&mut d, 8.0, 20.0, 1.0);
        assert!(!d.active());
        assert_eq!(d.haze_size(), 0.0);
    }

    #[test]
    fn a_turning_wind_slows_the_snow_first() {
        let mut d = Spindrift::default();
        run(&mut d, 3.0, 150.0, 1.0);
        run(&mut d, 0.3, -150.0, 1.0);
        assert!(d.snow_speed() > 0.0);
        run(&mut d, 6.0, -150.0, 1.0);
        assert!(d.uniform()[0] < -0.9);
    }

    #[test]
    fn haze_shrinks_more_slowly_than_it_fades() {
        let mut d = Spindrift::default();
        run(&mut d, 3.0, 150.0, 1.0);
        assert!((d.haze_size() - d.uniform()[0].abs()).abs() < 1e-3);
        run(&mut d, 3.0, 20.0, 1.0);
        let s = d.uniform()[0].abs();
        assert!(s > 0.0 && d.haze_size() > s * 1.3, "{} {s}", d.haze_size());
    }
}
