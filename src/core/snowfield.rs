//! Everything the snow shader needs that changes per frame or per setting.
//! Port of snowdrift-gnome's `src/core/snowfield.ts`; keep the two in step.
//!
//! The shader (src/shaders/snow.hlsl) draws up to MAX_LAYERS depth layers;
//! each layer is a grid of square cells with at most one flake per cell. Per
//! frame the CPU only advances each layer's grid offset (fall + wind drift).
//!
//! Offsets are in cell units and wrapped modulo CELL_PERIOD. The shader hashes
//! cell ids modulo the same period, so the pattern is exactly periodic and the
//! wrap is invisible; floats stay small. Time wraps the same way: every
//! flake's wobble frequency is a whole number of turns per TIME_PERIOD.

/// Shader compile-time constants, injected as `#define XS_<NAME>`.
pub const CELL_PERIOD: f64 = 1024.0;
pub const TIME_PERIOD: f64 = 64.0;
pub const RADIUS: f64 = 0.16;
pub const WOBBLE: f64 = 0.12;
pub const WOBBLE_TURNS_MIN: f64 = 20.0;
pub const WOBBLE_TURNS_MAX: f64 = 48.0;
/// Share of cells whose flake is placed at random instead of by the shader's
/// ordered-dither pattern: 0 = as even as possible, 1 = plain random (the
/// look before 0.9.8, with clumps and gaps). A little keeps some natural
/// clumping (Nicolas, 2026-12-07).
pub const SPACING_RANDOM: f64 = 0.3;
/// Height (logical px) of the loose band at the front of snow falling in:
/// each flake joins up to this far behind the front, so the front is ragged.
pub const FALL_BAND: f64 = 90.0;
/// At startup each layer starts falling in this many seconds after the
/// one in front of it began, front layer first, all at their normal speed
/// (Nicolas, 2026-12-08: a faster first fall did not look right).
pub const STARTUP_DELAYS: [f64; MAX_LAYERS] = [0.0, 3.0, 6.0, 8.0];
/// A marker that is not in use: below every row.
const MARK_OFF: f64 = 1.0e9;

pub const MAX_LAYERS: usize = 4;

use super::particles::Particles;

/// The look of the falling snow.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Style {
    /// Round flakes, as on GNOME.
    #[default]
    Classic,
    /// A camera's view of snow in 3D: soft, see-through flakes, streaked by
    /// their motion, blurred out of focus near and far (core::particles).
    /// Drawn as one small quad per flake instead of Classic's layers.
    Realistic,
}

/// Neighbourhood the shader searches per layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quality {
    /// Flakes anywhere in their cell, may overlap neighbours (the shader checks
    /// the 2x2 cells nearest the pixel, which is exact for this flake size).
    Smooth,
    /// Own cell only: about 9x less pixel work, slightly more regular grid.
    Fast,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SnowParams {
    /// 0..1. 1 = about one flake per (DENSITY_SPACING px)² per layer.
    pub density: f64,
    /// Flake diameter range in logical px, back layer to front layer.
    pub size_min: f64,
    pub size_max: f64,
    /// Fall speed multiplier, 1 = default.
    pub fall_speed: f64,
    /// Number of depth layers, 1..MAX_LAYERS.
    pub layers: usize,
    pub quality: Quality,
    pub style: Style,
}

impl Default for SnowParams {
    fn default() -> Self {
        Self {
            density: 0.5,
            size_min: 2.0,
            size_max: 7.0,
            fall_speed: 1.0,
            layers: 4,
            quality: Quality::Smooth,
            style: Style::Classic,
        }
    }
}

const DENSITY_SPACING: f64 = 48.0;
const FALL_BACK: f64 = 28.0;
const FALL_FRONT: f64 = 85.0;
const WIND_BACK: f64 = 0.35;
const WIND_FRONT: f64 = 1.0;
const ALPHA_BACK: f64 = 0.45;
const ALPHA_FRONT: f64 = 0.95;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layer {
    /// Cell size, logical px.
    pub cell: f64,
    /// Probability that a cell holds a flake.
    pub probability: f64,
    /// Fall speed, px/s.
    pub fall: f64,
    /// Share of the wind speed this layer moves with.
    pub wind_share: f64,
    pub alpha: f64,
    /// Snow this layer adds to a flat pile, px of height per second (see
    /// heightmap::snowfall_rate). Realistic keeps Classic's layers for this
    /// (not drawn), so piles grow at the same pace with either look.
    pub flux: f64,
}

/// Clamps and normalises user-supplied parameters. Never panics.
pub fn sanitize(p: SnowParams) -> SnowParams {
    let d = SnowParams::default();
    let finite = |v: f64, dv: f64| if v.is_finite() { v } else { dv };
    let mut size_min = finite(p.size_min, d.size_min).clamp(1.0, 40.0);
    let mut size_max = finite(p.size_max, d.size_max).clamp(1.0, 40.0);
    if size_min > size_max {
        std::mem::swap(&mut size_min, &mut size_max);
    }
    SnowParams {
        density: finite(p.density, d.density).clamp(0.0, 1.0),
        size_min,
        size_max,
        fall_speed: finite(p.fall_speed, d.fall_speed).clamp(0.1, 5.0),
        layers: p.layers.clamp(1, MAX_LAYERS),
        quality: p.quality,
        style: p.style,
    }
}

/// Per-layer constants for a parameter set, back layer first.
pub fn build_layers(params: SnowParams) -> Vec<Layer> {
    let p = sanitize(params);
    let depth = |i: usize| {
        if p.layers == 1 {
            1.0
        } else {
            i as f64 / (p.layers - 1) as f64
        }
    };
    (0..p.layers)
        .map(|i| {
            let depth = depth(i);
            let diameter = lerp(p.size_min, p.size_max, depth);
            let cell = diameter / (2.0 * RADIUS);
            let probability = (p.density * (cell / DENSITY_SPACING).powi(2)).clamp(0.0, 1.0);
            let fall = lerp(FALL_BACK, FALL_FRONT, depth) * p.fall_speed;
            let r = 0.8 * RADIUS;
            Layer {
                cell,
                probability,
                fall,
                wind_share: lerp(WIND_BACK, WIND_FRONT, depth),
                alpha: lerp(ALPHA_BACK, ALPHA_FRONT, depth),
                flux: probability * fall * std::f64::consts::PI * r * r,
            }
        })
        .collect()
}

/// Expected number of flakes on a width × height (logical px) area.
pub fn expected_flakes(layers: &[Layer], width: f64, height: f64) -> f64 {
    layers
        .iter()
        .map(|l| width * height / (l.cell * l.cell) * l.probability)
        .sum()
}

/// Per-layer values packed back (index 0) to front, as the shader reads them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Uniforms {
    pub cell: [f32; 4],
    pub prob: [f32; 4],
    pub alpha: [f32; 4],
    pub off_x: [f32; 4],
    pub off_y: [f32; 4],
    pub time: f32,
    /// Fall-in (see SnowField): desktop y (logical px) of the older and newer
    /// fronts, and the flake probability below each (1e9: none).
    pub mark_a: [f32; 4],
    pub mark_b: [f32; 4],
    pub prob_a: [f32; 4],
    pub prob_b: [f32; 4],
}

/// Per-frame state of the snow: layer offsets and wrapped time.
///
/// Fall-in: when a layer's density changes (or at startup, from none), the
/// new density only applies to snow that enters from the top afterwards.
/// Each layer keeps up to two fronts (markers), the desktop y where the
/// newest snow at that change has got to; they fall with the layer, so a
/// flake keeps the density of the snow it came in with and nothing changes
/// on screen. Rows below the older front (a) have prob_a, rows between the
/// fronts prob_b, rows above both the layer's current probability. The
/// shader only needs the two y values and two probabilities per layer.
pub struct SnowField {
    layers: Vec<Layer>,
    off_x: [f64; MAX_LAYERS],
    off_y: [f64; MAX_LAYERS],
    time: f64,
    mark_a: [f64; MAX_LAYERS],
    mark_b: [f64; MAX_LAYERS],
    prob_a: [f64; MAX_LAYERS],
    prob_b: [f64; MAX_LAYERS],
    /// Top and bottom of the desktop the snow covers, logical px.
    span: (f64, f64),
    /// Startup: desktop y the front layer's first snow has reached (None:
    /// not starting up). Snow lies on windows and piles only once it got there.
    startup_front: Option<f64>,
    uniforms: Uniforms,
    /// Realistic style: the layers are not drawn, the particles are.
    realistic: bool,
    particles: Particles,
}

impl SnowField {
    /// `seed` starts each monitor at a different place in the pattern.
    pub fn new(params: SnowParams, seed: u32) -> Self {
        let mut f = Self {
            layers: Vec::new(),
            off_x: [0.0; MAX_LAYERS],
            off_y: [0.0; MAX_LAYERS],
            time: 0.0,
            mark_a: [MARK_OFF; MAX_LAYERS],
            mark_b: [MARK_OFF; MAX_LAYERS],
            prob_a: [0.0; MAX_LAYERS],
            prob_b: [0.0; MAX_LAYERS],
            span: (0.0, 1080.0),
            startup_front: None,
            uniforms: Uniforms::default(),
            realistic: false,
            particles: Particles::new(seed),
        };
        let s = f64::from(seed);
        for i in 0..MAX_LAYERS {
            let i_f = i as f64;
            f.off_x[i] = wrap((s * 97.0 + i_f * 211.0) % CELL_PERIOD, CELL_PERIOD);
            f.off_y[i] = wrap((s * 53.0 + i_f * 89.0) % CELL_PERIOD, CELL_PERIOD);
        }
        f.set_params(params);
        f
    }

    /// New parameters. A layer whose flake size stays the same changes
    /// density by falling in from the top; one whose size changed is a new
    /// grid and changes at once.
    pub fn set_params(&mut self, params: SnowParams) {
        let p = sanitize(params);
        let was_realistic = self.realistic;
        self.realistic = p.style == Style::Realistic;
        self.particles
            .set_params(self.realistic, p.density, p.fall_speed, p.layers);
        let old: Vec<Layer> = if was_realistic == self.realistic {
            std::mem::take(&mut self.layers)
        } else {
            // Another style: its snow is simply there (no fall-in).
            self.layers.clear();
            Vec::new()
        };
        self.layers = build_layers(params);
        for i in 0..MAX_LAYERS {
            let l = self.layers.get(i).copied();
            let before = old.get(i);
            match (before, l.as_ref()) {
                (Some(b), Some(n)) if (b.cell - n.cell).abs() < 1e-9 => {
                    if (b.probability - n.probability).abs() > 1e-12 {
                        self.push_front(i, b.probability);
                    }
                }
                // A layer that was off comes in from the top.
                (None, Some(_)) if !old.is_empty() => self.push_front(i, 0.0),
                _ => {
                    self.mark_a[i] = MARK_OFF;
                    self.mark_b[i] = MARK_OFF;
                }
            }
            // Unused layers get cell 0, which the shader skips.
            self.uniforms.cell[i] = l.map_or(0.0, |l| l.cell as f32);
            self.uniforms.prob[i] = l.map_or(0.0, |l| l.probability as f32);
            self.uniforms.alpha[i] = l.map_or(0.0, |l| l.alpha as f32);
            // Realistic: the layers only feed the piles; the particles draw.
            if self.realistic {
                self.uniforms.cell[i] = 0.0;
            }
        }
        self.fill();
    }

    /// The desktop the snow covers, logical px (top, bottom): fronts start
    /// at its top and end once past its bottom.
    pub fn set_span(&mut self, top: f64, bottom: f64) {
        if top.is_finite() && bottom.is_finite() && bottom > top {
            self.span = (top, bottom);
        }
    }

    /// The whole desktop, logical px: the span, and the area the Realistic
    /// flakes repeat over.
    pub fn set_area(&mut self, left: f64, top: f64, right: f64, bottom: f64) {
        self.set_span(top, bottom);
        self.particles.set_area(left, top, right, bottom);
    }

    /// The Realistic snow (core::particles).
    pub fn particles(&self) -> &Particles {
        &self.particles
    }

    /// Startup: the screen starts empty and the snow falls in from the top,
    /// one layer after the other (STARTUP_DELAYS, front layer first). A
    /// later layer's front starts above the top by the distance it falls in
    /// its delay, so it reaches the top that much later.
    pub fn fall_in(&mut self) {
        let n = self.layers.len();
        for i in 0..n {
            self.mark_a[i] = MARK_OFF;
            self.mark_b[i] = MARK_OFF;
            self.push_front(i, 0.0);
            let delay = STARTUP_DELAYS[n - 1 - i];
            self.mark_a[i] -= self.layers[i].fall * delay;
        }
        self.startup_front = (n > 0).then_some(self.span.0);
        self.particles.fall_in();
        self.fill();
    }

    /// False while, at startup, the front layer's first snow has not yet
    /// fallen to desktop y `y` (logical px): nothing can have landed there.
    /// `f64::MAX`: true once it is past the bottom of every screen.
    pub fn snow_reached(&self, y: f64) -> bool {
        if self.realistic {
            return self.particles.snow_reached(y);
        }
        self.startup_front.is_none_or(|f| f >= y)
    }

    /// A new front at the top for layer `i`; below it the layer keeps
    /// `prob`. With two fronts already, the older one is dropped (the rows
    /// below it take the next density at once).
    fn push_front(&mut self, i: usize, prob: f64) {
        let top = self.span.0;
        if self.mark_a[i] >= MARK_OFF {
            self.mark_a[i] = top;
            self.prob_a[i] = prob;
        } else if self.mark_b[i] >= MARK_OFF {
            self.mark_b[i] = top;
            self.prob_b[i] = prob;
        } else {
            self.mark_a[i] = self.mark_b[i];
            self.prob_a[i] = self.prob_b[i];
            self.mark_b[i] = top;
            self.prob_b[i] = prob;
        }
    }

    /// True while some snow is still falling in.
    pub fn falling_in(&self) -> bool {
        if self.realistic {
            return self.particles.falling_in();
        }
        self.mark_a.iter().any(|&m| m < MARK_OFF)
    }

    pub fn layers(&self) -> &[Layer] {
        &self.layers
    }

    /// Advances by `dt` seconds with the given wind speed (px/s, front layer).
    pub fn step(&mut self, dt: f64, wind: f64) {
        if dt.is_nan() || dt <= 0.0 {
            return;
        }
        let end = self.span.1 + FALL_BAND;
        if let (Some(f), Some(front)) = (self.startup_front, self.layers.last()) {
            let f = f + front.fall * dt;
            self.startup_front = (f <= end).then_some(f);
        }
        for (i, l) in self.layers.iter().enumerate() {
            self.off_x[i] = wrap(
                self.off_x[i] + wind * l.wind_share * dt / l.cell,
                CELL_PERIOD,
            );
            let down = l.fall * dt;
            self.off_y[i] = wrap(self.off_y[i] + down / l.cell, CELL_PERIOD);
            // The fronts fall with the snow; one past the bottom is done.
            if self.mark_a[i] < MARK_OFF {
                self.mark_a[i] += down;
            }
            if self.mark_b[i] < MARK_OFF {
                self.mark_b[i] += down;
            }
            if self.mark_a[i] < MARK_OFF && self.mark_a[i] > end {
                self.mark_a[i] = self.mark_b[i];
                self.prob_a[i] = self.prob_b[i];
                self.mark_b[i] = MARK_OFF;
            }
        }
        self.time = wrap(self.time + dt, TIME_PERIOD);
        self.particles.step(dt, wind);
        self.fill();
    }

    pub fn uniforms(&self) -> &Uniforms {
        &self.uniforms
    }

    fn fill(&mut self) {
        for i in 0..MAX_LAYERS {
            self.uniforms.off_x[i] = self.off_x[i] as f32;
            self.uniforms.off_y[i] = self.off_y[i] as f32;
            self.uniforms.mark_a[i] = self.mark_a[i] as f32;
            self.uniforms.mark_b[i] = self.mark_b[i] as f32;
            self.uniforms.prob_a[i] = self.prob_a[i] as f32;
            self.uniforms.prob_b[i] = self.prob_b[i] as f32;
        }
        self.uniforms.time = self.time as f32;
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
    fn default_layers_match_gnome() {
        let l = build_layers(SnowParams::default());
        assert_eq!(l.len(), 4);
        // Back layer: 2 px flakes; front: 7 px.
        assert!((l[0].cell - 2.0 / 0.32).abs() < 1e-9);
        assert!((l[3].cell - 7.0 / 0.32).abs() < 1e-9);
        assert_eq!(l[0].fall, FALL_BACK);
        assert_eq!(l[3].fall, FALL_FRONT);
        assert_eq!(l[3].wind_share, 1.0);
    }

    #[test]
    fn sanitize_fixes_bad_input() {
        let p = sanitize(SnowParams {
            density: f64::NAN,
            size_min: 30.0,
            size_max: 3.0,
            fall_speed: 100.0,
            layers: 9,
            quality: Quality::Fast,
            style: Style::Realistic,
        });
        assert_eq!(p.density, 0.5);
        assert_eq!((p.size_min, p.size_max), (3.0, 30.0));
        assert_eq!(p.fall_speed, 5.0);
        assert_eq!(p.layers, 4);
    }

    #[test]
    fn unused_layers_are_off() {
        let f = SnowField::new(
            SnowParams {
                layers: 2,
                ..Default::default()
            },
            1,
        );
        assert_eq!(f.uniforms().cell[2], 0.0);
        assert_eq!(f.uniforms().cell[3], 0.0);
        assert!(f.uniforms().cell[1] > 0.0);
    }

    #[test]
    fn offsets_move_with_fall_and_wind_and_stay_wrapped() {
        let mut f = SnowField::new(SnowParams::default(), 0);
        let y0 = f.uniforms().off_y[3];
        let x0 = f.uniforms().off_x[3];
        f.step(1.0, 40.0);
        let l = f.layers()[3];
        assert!((f64::from(f.uniforms().off_y[3] - y0) - l.fall / l.cell).abs() < 1e-3);
        assert!((f64::from(f.uniforms().off_x[3] - x0) - 40.0 / l.cell).abs() < 1e-3);
        for _ in 0..100_000 {
            f.step(0.5, -300.0);
        }
        for i in 0..4 {
            assert!((0.0..CELL_PERIOD as f32).contains(&f.uniforms().off_x[i]));
            assert!((0.0..CELL_PERIOD as f32).contains(&f.uniforms().off_y[i]));
        }
        assert!((0.0..TIME_PERIOD as f32).contains(&f.uniforms().time));
    }

    #[test]
    fn flake_count_on_a_1080p_screen() {
        let n = expected_flakes(&build_layers(SnowParams::default()), 1920.0, 1080.0);
        // density 0.5 at 48 px spacing: 4 layers × 1920·1080/48² × 0.5 = 1800.
        assert!((n - 1800.0).abs() < 1.0, "{n}");
    }

    fn screen_field() -> SnowField {
        let mut f = SnowField::new(SnowParams::default(), 3);
        f.set_span(0.0, 1200.0);
        f
    }

    #[test]
    fn startup_starts_layers_one_after_the_other() {
        let mut f = screen_field();
        f.fall_in();
        assert!(f.falling_in());
        assert_eq!(f.uniforms().prob_a, [0.0; 4]);
        // Front layer at the top now; the back layer 8 s of its fall above it.
        assert_eq!(f.mark_a[3], 0.0);
        assert!((f.mark_a[0] + 8.0 * FALL_BACK).abs() < 1e-9);
        assert!(f.snow_reached(0.0) && !f.snow_reached(100.0));
        // 3 s in, the second layer from the front reaches the top.
        for _ in 0..180 {
            f.step(1.0 / 60.0, 0.0);
        }
        assert!(f.mark_a[2].abs() < 1e-6, "{}", f.mark_a[2]);
        assert!((f.mark_a[3] - 3.0 * FALL_FRONT).abs() < 1e-6);
        assert!(f.snow_reached(3.0 * FALL_FRONT - 1.0) && !f.snow_reached(3.0 * FALL_FRONT + 1.0));
        // Normal speeds: the back layer needs 8 s + (1200 + band) / 28 px/s.
        for _ in 0..(60 * 60) {
            f.step(1.0 / 60.0, 0.0);
        }
        assert!(!f.falling_in());
        assert_eq!(f.uniforms().mark_a, [MARK_OFF as f32; 4]);
        assert!(f.snow_reached(1.0e6));
    }

    #[test]
    fn fewer_layers_use_the_first_delays() {
        let mut f = SnowField::new(
            SnowParams {
                layers: 2,
                ..Default::default()
            },
            1,
        );
        f.set_span(0.0, 1200.0);
        f.fall_in();
        let back = f.layers()[0].fall;
        assert_eq!(f.mark_a[1], 0.0);
        assert!((f.mark_a[0] + 3.0 * back).abs() < 1e-9);
    }

    #[test]
    fn density_change_falls_in_and_keeps_the_old_density_below() {
        let mut f = screen_field();
        let old = f.layers()[3].probability;
        f.set_params(SnowParams {
            density: 0.9,
            ..Default::default()
        });
        assert!(f.falling_in());
        assert_eq!(f.mark_a[3], 0.0);
        assert!((f.prob_a[3] - old).abs() < 1e-12);
        f.step(1.0, 0.0);
        assert!((f.mark_a[3] - FALL_FRONT).abs() < 1e-9);
        // A second change starts a second front; a third drops the oldest.
        f.set_params(SnowParams {
            density: 0.2,
            ..Default::default()
        });
        assert_eq!(f.mark_b[3], 0.0);
        f.step(1.0, 0.0);
        f.set_params(SnowParams {
            density: 0.6,
            ..Default::default()
        });
        assert!((f.mark_a[3] - FALL_FRONT).abs() < 1e-9);
        assert_eq!(f.mark_b[3], 0.0);
    }

    #[test]
    fn size_change_is_immediate_and_other_changes_keep_fronts() {
        let mut f = screen_field();
        f.set_params(SnowParams {
            size_max: 12.0,
            ..Default::default()
        });
        assert!(!f.falling_in());
        f.set_params(SnowParams {
            size_max: 12.0,
            fall_speed: 2.0,
            ..Default::default()
        });
        assert!(!f.falling_in());
    }

    #[test]
    fn realistic_hides_the_layers_but_keeps_pile_growth() {
        let realistic = SnowParams {
            style: Style::Realistic,
            ..Default::default()
        };
        let mut f = SnowField::new(SnowParams::default(), 0);
        let classic = f.layers().to_vec();
        assert_eq!(f.particles().instances(), 0);
        f.set_params(realistic);
        assert_eq!(f.layers(), &classic[..]);
        assert_eq!(f.uniforms().cell, [0.0; 4]);
        assert!(f.particles().instances() > 0);
        // Switching style does not fall in; startup does, with the particles.
        assert!(!f.falling_in());
        f.fall_in();
        assert!(f.falling_in());
        assert!(!f.snow_reached(500.0));
        f.set_params(SnowParams::default());
        assert!(f.uniforms().cell[0] > 0.0);
        assert_eq!(f.particles().instances(), 0);
    }
}
