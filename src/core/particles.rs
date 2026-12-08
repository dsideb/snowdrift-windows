//! The Realistic snow style: flakes in 3D seen through a camera lens, drawn
//! as soft splats (one small quad per flake, src/shaders/snow.hlsl
//! `vs_particle` / `ps_particle`).
//!
//! There is still no per-flake data: the vertex shader derives each flake
//! from its instance number (hashes give its size, depth, place and sway),
//! and the CPU only keeps, per depth bin, how far the snow at that depth has
//! drifted and fallen on screen. Flakes at one depth move together, so a bin's
//! offset (logical px, wrapped to the repeating area) places all of them.
//!
//! The look follows a camera: flakes are uniform in the 3D volume in front
//! of it (many far, few near), their image size is focal × size / depth,
//! out-of-focus flakes spread into a circle of confusion (thin lens), a moving
//! flake smears into a streak over the exposure time, and each flake keeps its
//! light when it spreads, so small and blurred flakes are faint. Tuned
//! against SnowPane's look at its lowest density with a gentle wind
//! (Nicolas's reference frames, 2026-12-08). Only the technique is shared:
//! none of its code or data is used.

/// Focal length, logical px: the same on every monitor, so a flake looks the
/// same size whichever monitor it falls on (about 57° vertical view on a
/// 1200 px tall screen).
pub const FOCAL: f64 = 1100.0;
/// Nearest flake, m from the eye.
pub const Z_NEAR: f64 = 0.3;
/// Flake diameter range, m (most flakes small).
pub const D_MIN: f64 = 0.002;
pub const D_MAX: f64 = 0.007;
/// Each flake exists out to where it would look this small (px): farther, it
/// is not worth drawing. So small flakes stay near, big ones reach farther.
pub const S_MIN: f64 = 0.8;
/// Farthest flake, m: where the biggest flake is S_MIN px.
pub const Z_FAR: f64 = D_MAX * FOCAL / S_MIN;
/// Lens: distance in focus (m) and aperture (m). Nearer and farther flakes
/// are out of focus.
pub const FOCUS: f64 = 2.0;
pub const APERTURE: f64 = 0.012;
/// Smallest blur (px, Gaussian sigma): even a sharp flake is a soft dot.
pub const MIN_SIGMA: f64 = 1.2;
/// Shutter time, s: a flake's streak is the path it covers in this time.
pub const EXPOSURE: f64 = 0.012;
/// Light of a flake (opacity it would have as a sharp disc).
pub const OPACITY: f64 = 1.2;
/// Out-of-focus near flakes keep up to this much more light (bright bokeh).
pub const RADIANCE: f64 = 2.0;
/// Aerial perspective: far flakes lose up to FOG_LOSS of their light, with
/// FOG_DIST m the scale.
pub const FOG_DIST: f64 = 6.0;
pub const FOG_LOSS: f64 = 0.45;
/// No pixel of a flake is more opaque than this: flakes stay see-through.
pub const MAX_OPACITY: f64 = 0.85;
/// Fall speed in the air, m/s, at fall-speed 1.
pub const FALL: f64 = 1.0;
/// Sideways sway of a flake, m (each flake 0.5 to 1.5 times this).
pub const FLUTTER: f64 = 0.02;
/// Flakes per m³ at density 1 (density^1.5 below that). SnowPane's lowest
/// density is about density 0.25 here.
pub const N_MAX: f64 = 200.0;
/// Depth bins: flakes are spread over this many depths (even in 1/depth).
pub const BINS: usize = 64;
/// Size quantiles the shader picks a flake's diameter from.
pub const SIZE_STEPS: usize = 16;
const SIZE_VECS: usize = (SIZE_STEPS + 1).div_ceil(4);
/// Flakes drawn at most (all monitors share one set).
pub const MAX_FLAKES: f64 = 131072.0;
/// The repeating area reaches this far (logical px) past every side of the
/// desktop, so a flake's streak or blur leaves the screen before it wraps.
pub const MARGIN: f64 = 96.0;
/// Classic's front layer fall speed (px/s, snowfield FALL_FRONT): the wind's
/// px/s are relative to it, so Realistic snow slants like Classic's.
const CLASSIC_FRONT_FALL: f64 = 85.0;
/// A front that is not in use: below everything.
const MARK_OFF: f64 = 1.0e9;

/// `cbuffer Particles` in snow.hlsl.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ParticleUniforms {
    /// Per depth bin: x and y offset (logical px, wrapped to the area's size),
    /// desktop y of the older and newer front of snow falling in.
    pub bin: [[f32; 4]; BINS],
    /// Per depth bin: velocity px/s (x, y down), depth m, depth slot (0 far .. 1 near).
    pub vel: [[f32; 4]; BINS],
    /// Repeating area: left, top, width, height (logical px).
    pub area: [f32; 4],
    /// Flakes drawn: now, below front a, below front b; layers (1..4).
    pub count: [f32; 4],
    /// Size quantiles, m, 4 per float4.
    pub size: [[f32; 4]; SIZE_VECS],
}

impl Default for ParticleUniforms {
    fn default() -> Self {
        Self {
            bin: [[0.0; 4]; BINS],
            vel: [[0.0; 4]; BINS],
            area: [0.0, 0.0, 1.0, 1.0],
            count: [0.0, 0.0, 0.0, 1.0],
            size: [[0.0; 4]; SIZE_VECS],
        }
    }
}

const _: () = assert!(size_of::<ParticleUniforms>() <= 65536);

/// A flake's farthest depth, m: where it would look S_MIN px.
fn z_max(d: f64) -> f64 {
    (d * FOCAL / S_MIN).min(Z_FAR)
}

/// The size distribution most flakes are drawn from: d = lerp(D_MIN, D_MAX, u²).
fn base_size(u: f64) -> f64 {
    D_MIN + (D_MAX - D_MIN) * u * u
}

/// Size quantiles for instances, and the mean of z_max³ − Z_NEAR³ over the
/// base distribution. Bigger flakes are seen farther, so more instances are
/// big ones: an instance's size is weighted by its volume.
fn size_table() -> ([f64; SIZE_STEPS + 1], f64) {
    const N: usize = 4096;
    let w: Vec<(f64, f64)> = (0..N)
        .map(|i| {
            let d = base_size((i as f64 + 0.5) / N as f64);
            (d, z_max(d).powi(3) - Z_NEAR.powi(3))
        })
        .collect();
    let total: f64 = w.iter().map(|v| v.1).sum();
    let mut table = [D_MIN; SIZE_STEPS + 1];
    let mut acc = 0.0;
    let mut k = 1;
    for &(d, v) in &w {
        acc += v;
        while k < SIZE_STEPS && acc >= total * k as f64 / SIZE_STEPS as f64 {
            table[k] = d;
            k += 1;
        }
    }
    table[SIZE_STEPS] = D_MAX;
    (table, total / N as f64)
}

/// Depth (m) of bin `b`: bins are even in 1/depth, nearest last.
pub fn bin_depth(b: usize) -> f64 {
    let t = (b as f64 + 0.5) / BINS as f64;
    1.0 / lerp(1.0 / Z_FAR, 1.0 / Z_NEAR, t)
}

/// Small per-bin variety (0..1), so neighbouring depths do not fall in step.
fn bin_hash(b: usize, salt: u32) -> f64 {
    let mut x = (b as u32).wrapping_mul(0x9E37_79B9) ^ salt.wrapping_mul(0x85EB_CA6B);
    x ^= x >> 16;
    x = x.wrapping_mul(0x7FEB_352D);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846C_A68B);
    x ^= x >> 16;
    f64::from(x) / f64::from(u32::MAX)
}

/// Flakes per m³ for a density setting (0..1).
pub fn flakes_per_m3(density: f64) -> f64 {
    N_MAX * density.clamp(0.0, 1.0).powf(1.5)
}

/// Per-frame state of the Realistic snow.
pub struct Particles {
    on: bool,
    /// Flakes per m³ now.
    n: f64,
    fall_speed: f64,
    layers: usize,
    off_x: [f64; BINS],
    off_y: [f64; BINS],
    /// Fronts of snow falling in, per bin (desktop y, logical px), and the
    /// flake counts below them (shared by all bins).
    mark_a: [f64; BINS],
    mark_b: [f64; BINS],
    count_a: f64,
    count_b: f64,
    /// Repeating area: left, top, width, height (logical px).
    area: [f64; 4],
    /// Top and bottom of the desktop, logical px.
    span: (f64, f64),
    /// Instances per (flake per m³) over the area.
    per_n: f64,
    mean_volume: f64,
    startup_front: Option<f64>,
    uniforms: ParticleUniforms,
}

impl Particles {
    pub fn new(seed: u32) -> Self {
        let (table, mean_volume) = size_table();
        let mut p = Self {
            on: false,
            n: 0.0,
            fall_speed: 1.0,
            layers: 4,
            off_x: [0.0; BINS],
            off_y: [0.0; BINS],
            mark_a: [MARK_OFF; BINS],
            mark_b: [MARK_OFF; BINS],
            count_a: 0.0,
            count_b: 0.0,
            area: [0.0; 4],
            span: (0.0, 1080.0),
            per_n: 0.0,
            mean_volume,
            startup_front: None,
            uniforms: ParticleUniforms::default(),
        };
        for (k, d) in table.iter().enumerate() {
            p.uniforms.size[k / 4][k % 4] = *d as f32;
        }
        for b in 0..BINS {
            p.off_x[b] = bin_hash(b, seed.wrapping_add(11)) * 4096.0;
            p.off_y[b] = bin_hash(b, seed.wrapping_add(23)) * 4096.0;
        }
        p.set_area(0.0, 0.0, 1920.0, 1080.0);
        p
    }

    /// Realistic on or off, its density (0..1), fall speed multiplier and
    /// the number of layers the depths are split into (which go in front of
    /// windows or under Santa: core::layers). A density change falls in from
    /// the top, like Classic's.
    pub fn set_params(&mut self, on: bool, density: f64, fall_speed: f64, layers: usize) {
        let n = if on { flakes_per_m3(density) } else { 0.0 };
        if self.on && on && (n - self.n).abs() > 1e-12 {
            self.push_front(self.count(self.n));
        } else if !on || !self.on {
            self.clear_fronts();
        }
        self.on = on;
        self.n = n;
        self.fall_speed = fall_speed.clamp(0.1, 5.0);
        self.layers = layers.clamp(1, 4);
        self.fill();
    }

    /// The desktop, logical px. The repeating area covers it with MARGIN to
    /// spare on every side.
    pub fn set_area(&mut self, left: f64, top: f64, right: f64, bottom: f64) {
        if !(left.is_finite() && top.is_finite() && right > left && bottom > top) {
            return;
        }
        let area = [
            left - MARGIN,
            top - MARGIN,
            right - left + 2.0 * MARGIN,
            bottom - top + 2.0 * MARGIN,
        ];
        if area != self.area {
            // Other flakes now: no fall-in across the change.
            self.clear_fronts();
        }
        self.area = area;
        self.span = (top, bottom);
        let m2 = area[2] * area[3] / (FOCAL * FOCAL);
        self.per_n = m2 * self.mean_volume / 3.0;
        for b in 0..BINS {
            self.off_x[b] = wrap(self.off_x[b], area[2]);
            self.off_y[b] = wrap(self.off_y[b], area[3]);
        }
        self.fill();
    }

    /// Instances for `n` flakes per m³.
    fn count(&self, n: f64) -> f64 {
        (n * self.per_n).min(MAX_FLAKES).floor()
    }

    /// Instances to draw this frame (0: nothing).
    pub fn instances(&self) -> u32 {
        let c = self.uniforms.count;
        c[0].max(c[1]).max(c[2]) as u32
    }

    /// Startup: the screen starts empty and the snow falls in from the top.
    /// Near flakes fall faster on screen, so they arrive first.
    pub fn fall_in(&mut self) {
        self.clear_fronts();
        self.push_front(0.0);
        self.startup_front = self.on.then_some(self.span.0);
        self.fill();
    }

    /// See SnowField::snow_reached: here the front of the flakes in focus,
    /// the snow one notices most.
    pub fn snow_reached(&self, y: f64) -> bool {
        self.startup_front.is_none_or(|f| f >= y)
    }

    pub fn falling_in(&self) -> bool {
        self.mark_a.iter().any(|&m| m < MARK_OFF)
    }

    fn clear_fronts(&mut self) {
        self.mark_a = [MARK_OFF; BINS];
        self.mark_b = [MARK_OFF; BINS];
        self.startup_front = None;
    }

    /// A new front at the top of every bin; below it `count` flakes stay.
    fn push_front(&mut self, count: f64) {
        let top = self.span.0;
        let a_on = self.mark_a.iter().any(|&m| m < MARK_OFF);
        let b_on = self.mark_b.iter().any(|&m| m < MARK_OFF);
        if !a_on {
            self.mark_a = [top; BINS];
            self.count_a = count;
        } else if !b_on {
            self.mark_b = [top; BINS];
            self.count_b = count;
        } else {
            self.mark_a = self.mark_b;
            self.count_a = self.count_b;
            self.mark_b = [top; BINS];
            self.count_b = count;
        }
    }

    fn velocity(&self, b: usize, wind: f64) -> (f64, f64) {
        let z = bin_depth(b);
        let fall = FALL * self.fall_speed * lerp(0.85, 1.15, bin_hash(b, 101));
        let wind_m = wind / CLASSIC_FRONT_FALL * FALL * lerp(0.85, 1.15, bin_hash(b, 202));
        (FOCAL * wind_m / z, FOCAL * fall / z)
    }

    /// Advances by `dt` seconds; `wind` in px/s as Classic's front layer feels it.
    pub fn step(&mut self, dt: f64, wind: f64) {
        if dt.is_nan() || dt <= 0.0 {
            return;
        }
        let end = self.span.1 + crate::core::snowfield::FALL_BAND + MARGIN;
        let focus_bin = focus_bin();
        for b in 0..BINS {
            let (vx, vy) = self.velocity(b, wind);
            self.off_x[b] = wrap(self.off_x[b] + vx * dt, self.area[2]);
            self.off_y[b] = wrap(self.off_y[b] + vy * dt, self.area[3]);
            if self.mark_a[b] < MARK_OFF {
                self.mark_a[b] += vy * dt;
            }
            if self.mark_b[b] < MARK_OFF {
                self.mark_b[b] += vy * dt;
            }
            self.uniforms.vel[b][0] = vx as f32;
            self.uniforms.vel[b][1] = vy as f32;
        }
        // A front is done once past the bottom in every bin (a bin's front
        // past the bottom changes nothing on screen, so it just goes on).
        if self.mark_a[0] < MARK_OFF && self.mark_a.iter().all(|&m| m > end) {
            self.mark_a = self.mark_b;
            self.count_a = self.count_b;
            self.mark_b = [MARK_OFF; BINS];
        }
        if let Some(f) = self.startup_front {
            let f = f + self.velocity(focus_bin, wind).1 * dt;
            self.startup_front = (f <= end).then_some(f);
        }
        self.fill();
    }

    pub fn uniforms(&self) -> &ParticleUniforms {
        &self.uniforms
    }

    fn fill(&mut self) {
        let now = if self.on { self.count(self.n) } else { 0.0 };
        let u = &mut self.uniforms;
        for b in 0..BINS {
            u.bin[b] = [
                self.off_x[b] as f32,
                self.off_y[b] as f32,
                self.mark_a[b] as f32,
                self.mark_b[b] as f32,
            ];
            u.vel[b][2] = bin_depth(b) as f32;
            u.vel[b][3] = ((b as f64 + 0.5) / BINS as f64) as f32;
        }
        u.area = self.area.map(|v| v as f32);
        let a_on = self.mark_a.iter().any(|&m| m < MARK_OFF);
        let b_on = self.mark_b.iter().any(|&m| m < MARK_OFF);
        u.count = [
            now as f32,
            if a_on { self.count_a as f32 } else { 0.0 },
            if b_on { self.count_b as f32 } else { 0.0 },
            self.layers as f32,
        ];
    }
}

/// The bin nearest the focus distance.
fn focus_bin() -> usize {
    let t = (1.0 / FOCUS - 1.0 / Z_FAR) / (1.0 / Z_NEAR - 1.0 / Z_FAR);
    ((t * BINS as f64) as usize).min(BINS - 1)
}

fn wrap(value: f64, period: f64) -> f64 {
    let r = value % period;
    if r < 0.0 { r + period } else { r }
}

fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on(density: f64) -> Particles {
        let mut p = Particles::new(1);
        p.set_area(0.0, 0.0, 3840.0, 1200.0);
        p.set_params(true, density, 1.0, 4);
        p
    }

    #[test]
    fn size_table_is_sorted_and_spans_the_range() {
        let (t, mean) = size_table();
        assert!(t.windows(2).all(|w| w[0] <= w[1]));
        assert_eq!(t[0], D_MIN);
        assert_eq!(t[SIZE_STEPS], D_MAX);
        // Bigger flakes are seen farther, so instances lean to big sizes.
        assert!(t[SIZE_STEPS / 2] > base_size(0.5));
        assert!(mean > 0.0);
    }

    #[test]
    fn bins_go_from_far_to_near() {
        assert!(bin_depth(0) < Z_FAR && bin_depth(0) > bin_depth(1));
        assert!(bin_depth(BINS - 1) > Z_NEAR);
        let f = bin_depth(focus_bin());
        assert!((f - FOCUS).abs() < 0.2, "{f}");
    }

    #[test]
    fn counts_follow_density_and_stay_bounded() {
        let low = on(0.25).instances();
        let mid = on(0.5).instances();
        let full = on(1.0).instances();
        assert!(low > 1000 && low < mid && mid < full, "{low} {mid} {full}");
        assert!(f64::from(full) <= MAX_FLAKES);
        assert_eq!(on(0.0).instances(), 0);
        let mut p = on(0.5);
        p.set_params(false, 0.5, 1.0, 4);
        assert_eq!(p.instances(), 0);
    }

    #[test]
    fn startup_falls_in_and_ends() {
        let mut p = on(0.5);
        p.fall_in();
        assert!(p.falling_in());
        assert!(!p.snow_reached(600.0));
        assert_eq!(p.uniforms().count[1], 0.0);
        for _ in 0..600 {
            p.step(0.05, 20.0);
        }
        assert!(!p.falling_in());
        assert!(p.snow_reached(f64::MAX));
        assert!(p.uniforms().count[0] > 0.0);
    }

    #[test]
    fn density_change_keeps_old_count_below_the_front() {
        let mut p = on(0.5);
        let before = p.uniforms().count[0];
        p.set_params(true, 0.8, 1.0, 4);
        let u = p.uniforms();
        assert_eq!(u.count[1], before);
        assert!(u.count[0] > before);
        assert_eq!(u.bin[0][2], 0.0);
        // Near bins fall faster.
        p.step(0.1, 0.0);
        let u = p.uniforms();
        assert!(u.bin[BINS - 1][2] > u.bin[0][2]);
        assert!(p.instances() as f32 >= u.count[0]);
    }

    #[test]
    fn wind_slants_like_classic() {
        let p = on(0.5);
        let (vx, vy) = p.velocity(10, CLASSIC_FRONT_FALL);
        let ratio = vx / vy;
        assert!(ratio > 0.7 && ratio < 1.4, "{ratio}");
    }
}
