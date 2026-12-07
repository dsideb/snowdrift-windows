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

pub const MAX_LAYERS: usize = 4;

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
    }
}

/// Per-layer constants for a parameter set, back layer first.
pub fn build_layers(params: SnowParams) -> Vec<Layer> {
    let p = sanitize(params);
    (0..p.layers)
        .map(|i| {
            let depth = if p.layers == 1 {
                1.0
            } else {
                i as f64 / (p.layers - 1) as f64
            };
            let diameter = lerp(p.size_min, p.size_max, depth);
            let cell = diameter / (2.0 * RADIUS);
            Layer {
                cell,
                probability: (p.density * (cell / DENSITY_SPACING).powi(2)).clamp(0.0, 1.0),
                fall: lerp(FALL_BACK, FALL_FRONT, depth) * p.fall_speed,
                wind_share: lerp(WIND_BACK, WIND_FRONT, depth),
                alpha: lerp(ALPHA_BACK, ALPHA_FRONT, depth),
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
}

/// Per-frame state of one monitor's snow: layer offsets and wrapped time.
pub struct SnowField {
    layers: Vec<Layer>,
    off_x: [f64; MAX_LAYERS],
    off_y: [f64; MAX_LAYERS],
    time: f64,
    uniforms: Uniforms,
}

impl SnowField {
    /// `seed` starts each monitor at a different place in the pattern.
    pub fn new(params: SnowParams, seed: u32) -> Self {
        let mut f = Self {
            layers: Vec::new(),
            off_x: [0.0; MAX_LAYERS],
            off_y: [0.0; MAX_LAYERS],
            time: 0.0,
            uniforms: Uniforms::default(),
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

    pub fn set_params(&mut self, params: SnowParams) {
        self.layers = build_layers(params);
        for i in 0..MAX_LAYERS {
            let l = self.layers.get(i);
            // Unused layers get cell 0, which the shader skips.
            self.uniforms.cell[i] = l.map_or(0.0, |l| l.cell as f32);
            self.uniforms.prob[i] = l.map_or(0.0, |l| l.probability as f32);
            self.uniforms.alpha[i] = l.map_or(0.0, |l| l.alpha as f32);
        }
        self.fill();
    }

    pub fn layers(&self) -> &[Layer] {
        &self.layers
    }

    /// Advances by `dt` seconds with the given wind speed (px/s, front layer).
    pub fn step(&mut self, dt: f64, wind: f64) {
        if dt.is_nan() || dt <= 0.0 {
            return;
        }
        for (i, l) in self.layers.iter().enumerate() {
            self.off_x[i] = wrap(
                self.off_x[i] + wind * l.wind_share * dt / l.cell,
                CELL_PERIOD,
            );
            self.off_y[i] = wrap(self.off_y[i] + l.fall * dt / l.cell, CELL_PERIOD);
        }
        self.time = wrap(self.time + dt, TIME_PERIOD);
        self.fill();
    }

    pub fn uniforms(&self) -> &Uniforms {
        &self.uniforms
    }

    fn fill(&mut self) {
        for i in 0..MAX_LAYERS {
            self.uniforms.off_x[i] = self.off_x[i] as f32;
            self.uniforms.off_y[i] = self.off_y[i] as f32;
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
}
