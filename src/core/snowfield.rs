//! The falling snow's settings and per-frame state. Both snow styles are
//! drawn by the particle renderer (core::particles: one small quad per
//! flake, no per-flake data); this module keeps the settings, the wrapped
//! shader time and the snowfall the piles grow from.
//!
//! Classic used to be a port of snowdrift-gnome's cell layers
//! (`snowfield.ts`); it is now the same round dots drawn as particles over
//! a continuous depth, which gives every flake its own sway for less pixel
//! work.

/// Time wraps here (s); every periodic motion makes a whole number of turns
/// per period, so the wrap is invisible and floats stay small.
pub const TIME_PERIOD: f64 = 64.0;
/// Height (logical px) of the loose band at the front of snow falling in:
/// each flake joins up to this far behind the front, so the front is ragged.
pub const FALL_BAND: f64 = 90.0;

use super::particles::Particles;

/// The look of the falling snow.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Style {
    /// Solid round dots, smaller, fainter and slower with depth, as on GNOME.
    #[default]
    Classic,
    /// A camera's view of snow in 3D: soft, see-through flakes, streaked by
    /// their motion, blurred out of focus near and far (core::particles).
    Realistic,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SnowParams {
    /// Amount of snow, 0..1, for both styles: the flake count rises as
    /// amount^1.5 (particles::flakes_per_mpx), 1 = heavy snow.
    pub amount: f64,
    /// Flake size multiplier, 1 = default (Classic 2 to 7 px).
    pub size: f64,
    /// Fall speed multiplier, 1 = default.
    pub fall_speed: f64,
    /// Classic: sway as a share of the designed sway, 0..2 (core::particles SWAY_*).
    pub sway: f64,
    /// How opaque the falling flakes are, 0..1 (1 = as designed). Piles and
    /// window snow are not changed.
    pub opacity: f64,
    /// Realistic: Far distance, how far into the snow one sees (0.5..2, 1 =
    /// as designed; core::particles::far_limits). 2 draws every flake.
    pub far: f64,
    /// Realistic: Near distance, how close the nearest flakes come (0.5..2,
    /// × particles::Z_NEAR, 1 = as designed).
    pub near: f64,
    /// Realistic: Flake rotation, 0..2 (particles::SPIN_TURNS at 1).
    pub rotation: f64,
    pub style: Style,
}

impl Default for SnowParams {
    fn default() -> Self {
        Self {
            amount: 0.8,
            size: 1.0,
            fall_speed: 1.0,
            sway: 1.0,
            opacity: 1.0,
            far: 1.0,
            near: 1.0,
            rotation: 0.5,
            style: Style::Classic,
        }
    }
}

/// Clamps and normalises user-supplied parameters. Never panics.
pub fn sanitize(p: SnowParams) -> SnowParams {
    let d = SnowParams::default();
    let finite = |v: f64, dv: f64| if v.is_finite() { v } else { dv };
    SnowParams {
        amount: finite(p.amount, d.amount).clamp(0.0, 1.0),
        size: finite(p.size, d.size).clamp(0.25, 3.0),
        fall_speed: finite(p.fall_speed, d.fall_speed).clamp(0.01, 5.0),
        sway: finite(p.sway, d.sway).clamp(0.0, 2.0),
        opacity: finite(p.opacity, d.opacity).clamp(0.0, 1.0),
        far: finite(p.far, d.far)
            .clamp(super::particles::FAR_RANGE.0, super::particles::FAR_RANGE.1),
        near: finite(p.near, d.near).clamp(
            super::particles::NEAR_RANGE.0,
            super::particles::NEAR_RANGE.1,
        ),
        rotation: finite(p.rotation, d.rotation).clamp(
            super::particles::ROTATION_RANGE.0,
            super::particles::ROTATION_RANGE.1,
        ),
        style: p.style,
    }
}

/// Snow a band of depth adds to a flat pile (see heightmap::snowfall_rate).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layer {
    /// Px of pile height per second.
    pub flux: f64,
}

/// Classic's look at depth `t` (0 = farthest, 1 = nearest), size 1: flake
/// diameter (logical px; each flake is 0.6..1 of it), opacity, fall speed
/// (px/s) and share of the wind. GNOME's layer values, now continuous.
pub mod classic {
    pub const SIZE_BACK: f64 = 2.0;
    pub const SIZE_FRONT: f64 = 7.0;
    pub const ALPHA_BACK: f64 = 0.45;
    pub const ALPHA_FRONT: f64 = 0.95;
    pub const FALL_BACK: f64 = 28.0;
    pub const FALL_FRONT: f64 = 85.0;
    pub const WIND_BACK: f64 = 0.35;
    pub const WIND_FRONT: f64 = 1.0;
    /// Flakes per million px at 1 mm/h of snowfall: 50 % (1.2 mm/h) draws
    /// what the old cell layers drew (4 layers of density 0.5 / 48²).
    pub const PER_MPX_PER_RATE: f64 = 4.0 * 0.5 / (48.0 * 48.0) * 1.0e6 / 1.2;
}

/// The snow that falls on the piles for an amount and fall speed, as four
/// bands of depth: the flakes' area × fall speed. Both styles use it, so
/// piles grow at the same pace with either look. (The flake area keeps the
/// default size: the pile grows with the amount, not with the size setting.)
pub fn pile_layers(params: SnowParams) -> Vec<Layer> {
    use classic::*;
    let p = sanitize(params);
    let per_px = super::particles::amount_snowfall_rate(p.amount) * PER_MPX_PER_RATE * 1.0e-6 / 4.0;
    (0..4)
        .map(|i| {
            let t = i as f64 / 3.0;
            // Mean flake radius: 0.8 × half the band's diameter.
            let r = 0.4 * lerp(SIZE_BACK, SIZE_FRONT, t);
            let fall = lerp(FALL_BACK, FALL_FRONT, t) * p.fall_speed;
            Layer {
                flux: per_px * fall * std::f64::consts::PI * r * r,
            }
        })
        .collect()
}

/// Per-frame values the shaders read besides the particles'.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Uniforms {
    pub time: f32,
}

/// Per-frame state of the snow: the particles and the wrapped time.
pub struct SnowField {
    params: SnowParams,
    layers: Vec<Layer>,
    time: f64,
    uniforms: Uniforms,
    particles: Particles,
}

impl SnowField {
    /// `seed` starts the snow at a different place in the pattern.
    pub fn new(params: SnowParams, seed: u32) -> Self {
        let mut f = Self {
            params: sanitize(params),
            layers: Vec::new(),
            time: 0.0,
            uniforms: Uniforms::default(),
            particles: Particles::new(seed),
        };
        f.set_params(params);
        f
    }

    /// New parameters. An amount change falls in from the top; a style
    /// change is simply there.
    pub fn set_params(&mut self, params: SnowParams) {
        let p = sanitize(params);
        self.params = p;
        self.particles.set_params(p);
        self.layers = pile_layers(p);
    }

    /// The whole desktop, logical px: the area the flakes repeat over, and
    /// where fronts of snow falling in start and end.
    pub fn set_area(&mut self, left: f64, top: f64, right: f64, bottom: f64) {
        self.particles.set_area(left, top, right, bottom);
    }

    pub fn particles(&self) -> &Particles {
        &self.particles
    }

    /// Startup: the screen starts empty and the snow falls in from the top.
    pub fn fall_in(&mut self) {
        self.particles.fall_in();
    }

    /// False while, at startup, the first snow has not yet fallen to desktop
    /// y `y` (logical px): nothing can have landed there. `f64::MAX`: true
    /// once it is past the bottom of every screen.
    pub fn snow_reached(&self, y: f64) -> bool {
        self.particles.snow_reached(y)
    }

    /// True while some snow is still falling in.
    #[cfg(test)]
    pub fn falling_in(&self) -> bool {
        self.particles.falling_in()
    }

    /// The snowfall as bands of depth, for the piles.
    pub fn layers(&self) -> &[Layer] {
        &self.layers
    }

    /// Advances by `dt` seconds with the given wind speed (px/s, as the
    /// nearest Classic flakes feel it).
    pub fn step(&mut self, dt: f64, wind: f64) {
        if dt.is_nan() || dt <= 0.0 {
            return;
        }
        self.time = wrap(self.time + dt, TIME_PERIOD);
        self.uniforms.time = self.time as f32;
        self.particles.step(dt, wind);
    }

    pub fn uniforms(&self) -> &Uniforms {
        &self.uniforms
    }
}

pub fn wrap(value: f64, period: f64) -> f64 {
    let r = value % period;
    if r < 0.0 { r + period } else { r }
}

fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_fixes_bad_input() {
        let p = sanitize(SnowParams {
            amount: f64::NAN,
            size: 30.0,
            fall_speed: 100.0,
            sway: -1.0,
            opacity: 2.0,
            far: -3.0,
            near: 9.0,
            rotation: 5.0,
            style: Style::Realistic,
        });
        assert_eq!(p.amount, 0.8);
        assert_eq!(p.size, 3.0);
        assert_eq!(p.fall_speed, 5.0);
        assert_eq!(p.sway, 0.0);
        assert_eq!(p.opacity, 1.0);
        assert_eq!(p.far, 0.5);
        assert_eq!(p.near, 2.0);
        assert_eq!(p.rotation, 2.0);
    }

    #[test]
    fn pile_snowfall_follows_amount_and_speed_not_style_or_size() {
        let rate = |p: SnowParams| -> f64 { pile_layers(p).iter().map(|l| l.flux).sum() };
        let d = SnowParams::default();
        let base = rate(d);
        assert!(base > 0.0);
        assert!(rate(SnowParams { amount: 0.2, ..d }) < 0.25 * base);
        assert!(
            (rate(SnowParams {
                fall_speed: 2.0,
                ..d
            }) - 2.0 * base)
                .abs()
                < 1e-12
        );
        assert_eq!(rate(SnowParams { size: 2.0, ..d }), base);
        assert_eq!(
            rate(SnowParams {
                style: Style::Realistic,
                ..d
            }),
            base
        );
    }

    #[test]
    fn time_stays_wrapped() {
        let mut f = SnowField::new(SnowParams::default(), 0);
        for _ in 0..1000 {
            f.step(0.5, -300.0);
        }
        assert!((0.0..TIME_PERIOD as f32).contains(&f.uniforms().time));
    }

    #[test]
    fn style_switch_keeps_pile_growth_and_startup_falls_in() {
        let mut f = SnowField::new(SnowParams::default(), 0);
        f.set_area(0.0, 0.0, 1920.0, 1200.0);
        let classic = f.layers().to_vec();
        assert!(f.particles().instances() > 0);
        f.set_params(SnowParams {
            style: Style::Realistic,
            ..Default::default()
        });
        assert_eq!(f.layers(), &classic[..]);
        assert!(!f.falling_in());
        f.fall_in();
        assert!(f.falling_in());
        assert!(!f.snow_reached(500.0));
    }
}
