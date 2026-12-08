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
//! light when it spreads, so small and blurred flakes are faint. The camera,
//! lens, flake sizes, fall speeds and density curve use SnowPane's values
//! (read from its app, 2026-12-08) so the look matches it (Nicolas's goal),
//! then checked against frames of SnowPane over a test pattern (speeds,
//! streak sizes, opacity); the code is our own.

/// Camera: the viewer sits 65 cm from a 96 dpi screen, so the focal length
/// in logical px is 0.65 m / (25.4 mm / 96) (SnowPane's camera).
pub const FOCAL: f64 = 0.65 / (0.0254 / 96.0);
/// Nearest flake, m from the eye.
pub const Z_NEAR: f64 = 1.05;
/// No flake farther than this, m.
pub const Z_CAP: f64 = 70.0;
/// Lens: distance in focus (m) and aperture (m). Nearer and farther flakes
/// are out of focus.
pub const FOCUS: f64 = 3.0;
pub const APERTURE: f64 = 0.01;
/// Smallest blur (px, Gaussian sigma): even a sharp flake is a soft dot.
pub const MIN_SIGMA: f64 = 0.8;
/// Shutter time, s. A flake's streak is the path it covers in this time.
/// Fitted to the streaks' length and width in Nicolas's SnowPane frames
/// (2026-12-08; it runs a shutter of half its frame time).
/// With FALL 0.7 it is 1/80 s scaled by 1/0.7, so streaks keep the length
/// and light they had at FALL 1.0.
pub const EXPOSURE: f64 = 1.0 / 80.0 / 0.7;
/// Light of a flake (opacity it would have as a sharp disc): SnowPane's
/// value, which fits its frames again with EXPOSURE, DEPTH_POWER and
/// RADIANCE as they are now.
pub const OPACITY: f64 = 0.92;
/// A soft flake fills only this much of its disc, about what its outline
/// covers (core::flake_shapes); big, sharp, slow flakes show the outline.
/// Measured on Nicolas's pattern frames (2026-12-08).
pub const FILL: f64 = 0.3;
/// Flakes under 1 px look up to this much brighter (irradiation).
pub const SMALL_BOOST: f64 = 1.25;
/// Out-of-focus near flakes keep up to this much more light (bright bokeh).
pub const RADIANCE: f64 = 1.6;
/// Aerial perspective: far flakes lose up to FOG_LOSS of their light, with
/// FOG_DIST m the scale.
pub const FOG_DIST: f64 = 20.0;
pub const FOG_LOSS: f64 = 0.45;
/// No pixel of a flake is more opaque than this: flakes stay see-through.
pub const MAX_OPACITY: f64 = 0.8;
/// Fall speed in the air, m/s, at fall-speed 1 (each depth bin varies it by
/// ±15 %). SnowPane's frames measure 1.1 (median 25 px per frame at 30
/// fps); Nicolas found that a bit fast (2026-12-08), then asked for 70 % of
/// 1.0 as the new 100 % (eddy sway in, 2026-12-08).
pub const FALL: f64 = 0.7;
/// Sway: amplitude FLUTTER × diameter, about FLUTTER_HZ turns a second
/// (fewer for big flakes).
pub const FLUTTER: f64 = 2.6;
pub const FLUTTER_HZ: f64 = 0.8;
/// Drift in the air's eddies: every flake also wanders sideways up to
/// WANDER m as it falls through eddies about WANDER_SCALE m tall (SnowPane
/// moves its flakes with a turbulence field; Nicolas 2026-12-08: its flakes
/// swing left and right more; then 20 % less, same day). On screen at most WANDER_PX logical px, so
/// a flake never wanders across the repeating area's edge (MARGIN).
pub const WANDER: f64 = 0.08;
pub const WANDER_SCALE: f64 = 2.0;
pub const WANDER_PX: f64 = 72.0;
/// Depth spread: flakes are uniform in z^DEPTH_POWER out to their farthest
/// depth. 3 is uniform in volume (real snow); less moves some from far away
/// to the middle distance, so the front flakes are not a layer of their own
/// (Nicolas 2026-12-08).
pub const DEPTH_POWER: f64 = 2.5;
/// Near flakes are rarer: only NEAR_KEEP of them at Z_NEAR, all of them from
/// NEAR_FULL m (Nicolas, 2026-12-08: front flakes too big; matches the count
/// of wide flakes in SnowPane's frames).
pub const NEAR_KEEP: f64 = 0.3;
pub const NEAR_FULL: f64 = 2.5;
/// Depth bins: flakes are spread over this many depths (even in 1/depth).
pub const BINS: usize = 64;
/// Size quantiles the shader picks a flake's diameter from.
pub const SIZE_STEPS: usize = 16;
const SIZE_VECS: usize = (SIZE_STEPS + 1).div_ceil(4);
/// Flakes drawn at most (all monitors share one set).
pub const MAX_FLAKES: f64 = 262144.0;
/// The repeating area reaches this far (logical px) past every side of the
/// desktop, so a flake's streak or blur leaves the screen before it wraps.
pub const MARGIN: f64 = 128.0;
/// Classic's front layer fall speed (px/s, snowfield FALL_FRONT): the wind's
/// px/s are relative to it, so Realistic snow slants like Classic's.
const CLASSIC_FRONT_FALL: f64 = 85.0;
/// A front that is not in use: below everything.
const MARK_OFF: f64 = 1.0e9;
/// The density whose flake budget sets the smallest flake drawn (S_MIN):
/// the look Nicolas matches against SnowPane (2026-12-08).
const REFERENCE_DENSITY: f64 = 0.25;

/// Snow crystal types: share of the flakes, diameter range (mm), slope of
/// the exponential size spectrum (1/mm), mass (mg) = a·D^b and terminal
/// velocity (m/s) = a·D^b with D in mm (light snowfall, after measured
/// snowflake data as SnowPane uses them).
struct Habit {
    share: f64,
    range: (f64, f64),
    lambda: f64,
    mass: (f64, f64),
    fall: (f64, f64),
}

const HABITS: [Habit; 4] = [
    // Aggregates.
    Habit {
        share: 0.78,
        range: (0.4, 22.0),
        lambda: 0.36,
        mass: (0.073, 1.4),
        fall: (0.52, 0.16),
    },
    // Rimed.
    Habit {
        share: 0.10,
        range: (0.4, 10.0),
        lambda: 0.54,
        mass: (0.037, 1.9),
        fall: (0.66, 0.27),
    },
    // Dendrites.
    Habit {
        share: 0.09,
        range: (0.4, 5.0),
        lambda: 1.0 / 1.3,
        mass: (0.0038, 2.0),
        fall: (0.32, 0.25),
    },
    // Graupel.
    Habit {
        share: 0.03,
        range: (0.4, 2.2),
        lambda: 1.25,
        mass: (0.021, 3.0),
        fall: (1.0, 0.5),
    },
];

/// Size spectrum of one type at diameter `d` (mm): truncated exponential.
fn habit_pdf(h: &Habit, d: f64) -> f64 {
    let (a, b) = h.range;
    if d < a || d > b {
        return 0.0;
    }
    h.lambda * (-h.lambda * (d - a)).exp() / (1.0 - (-h.lambda * (b - a)).exp())
}

/// Calls `f(diameter mm, flakes share per mm step × step)` over every type's spectrum.
fn spectrum(mut f: impl FnMut(&Habit, f64, f64)) {
    for h in &HABITS {
        const N: usize = 400;
        let (a, b) = h.range;
        let step = (b - a) / N as f64;
        for i in 0..N {
            let d = a + (i as f64 + 0.5) * step;
            f(h, d, h.share * habit_pdf(h, d) * step);
        }
    }
}

/// Snowfall (mm/h of water) for a density setting, SnowPane's amount curve
/// (light 0.45, moderate 1.2, heavy 3.2 mm/h).
pub fn snowfall_rate(density: f64) -> f64 {
    let s = density.clamp(0.0, 1.0);
    if s <= 0.22 {
        0.08 + (0.45 - 0.08) * s / 0.22
    } else if s <= 0.5 {
        lerp(0.45, 1.2, (s - 0.22) / 0.28)
    } else if s <= 0.85 {
        lerp(1.2, 3.2, (s - 0.5) / 0.35)
    } else {
        lerp(3.2, 4.2, (s - 0.85) / 0.15)
    }
}

/// The budget counts flakes in a volume 10 % wider and 12 % taller than the
/// view (SnowPane spawns them there).
const SPAWN_MARGIN: f64 = 1.1 * 1.12;

/// Most flakes per million px of screen for a density setting.
fn budget_per_mpx(density: f64) -> f64 {
    let s = density.clamp(0.0, 1.0);
    if s <= 0.22 {
        lerp(5000.0, 13000.0, s / 0.22)
    } else if s <= 0.5 {
        lerp(13000.0, 26000.0, (s - 0.22) / 0.28)
    } else if s <= 0.85 {
        lerp(26000.0, 38000.0, (s - 0.5) / 0.35)
    } else {
        lerp(38000.0, 44000.0, (s - 0.85) / 0.15)
    }
}

/// Flakes per m³ in the air for a snowfall (mm/h): the water that falls
/// is flakes × mass × fall speed.
fn flakes_per_m3(rate: f64) -> f64 {
    let mut flux = 0.0;
    spectrum(|h, d, w| flux += w * h.mass.0 * d.powf(h.mass.1) * h.fall.0 * d.powf(h.fall.1));
    rate * 1.0e6 / 3600.0 / flux
}

/// The camera's population: the smallest flake drawn (px), the farthest
/// depth (m), the size quantiles (m) and the mean of z_max³ − Z_NEAR³.
struct Population {
    s_min: f64,
    z_far: f64,
    table: [f64; SIZE_STEPS + 1],
    mean_volume: f64,
}

/// A flake's farthest depth, m: where it would look `s_min` px.
fn z_max(d_mm: f64, s_min: f64) -> f64 {
    (d_mm * 1.0e-3 * FOCAL / s_min).min(Z_CAP)
}

fn mean_volume(s_min: f64) -> f64 {
    let mut v = 0.0;
    spectrum(|_, d, w| v += w * (z_max(d, s_min).max(Z_NEAR).powi(3) - Z_NEAR.powi(3)));
    v
}

/// Flakes per million px of screen for `n` flakes per m³.
fn per_mpx(n: f64, mean_volume: f64) -> f64 {
    n * 1.0e6 / (FOCAL * FOCAL) * mean_volume / 3.0
}

impl Population {
    /// The smallest flake drawn grows until the reference density fits its
    /// budget, so far, tiny flakes give way first.
    fn new() -> Self {
        let n = flakes_per_m3(snowfall_rate(REFERENCE_DENSITY));
        let budget = budget_per_mpx(REFERENCE_DENSITY);
        let mut s_min = 0.55;
        for _ in 0..40 {
            if per_mpx(n, mean_volume(s_min)) * SPAWN_MARGIN <= budget {
                break;
            }
            s_min *= 1.12;
        }
        // Instances by size: each size weighted by the volume it is seen in.
        let mut w: Vec<(f64, f64)> = Vec::new();
        spectrum(|_, d, share| {
            w.push((
                d,
                share * (z_max(d, s_min).max(Z_NEAR).powi(3) - Z_NEAR.powi(3)),
            ))
        });
        w.sort_by(|a, b| a.0.total_cmp(&b.0));
        let total: f64 = w.iter().map(|v| v.1).sum();
        let d_min = w.first().map_or(0.4, |v| v.0);
        let d_max = w.last().map_or(22.0, |v| v.0);
        let mut table = [d_min; SIZE_STEPS + 1];
        let mut acc = 0.0;
        let mut k = 1;
        for &(d, v) in &w {
            acc += v;
            while k < SIZE_STEPS && acc >= total * k as f64 / SIZE_STEPS as f64 {
                table[k] = d;
                k += 1;
            }
        }
        table[SIZE_STEPS] = d_max;
        Self {
            s_min,
            z_far: z_max(d_max, s_min),
            table: table.map(|d| d * 1.0e-3),
            mean_volume: mean_volume(s_min),
        }
    }
}

/// Flakes per million px of screen for a density setting (0..1): the
/// snowfall's flakes, at most the density's budget.
pub fn flakes_per_mpx(density: f64) -> f64 {
    if density <= 0.0 {
        return 0.0;
    }
    let pop = population();
    per_mpx(flakes_per_m3(snowfall_rate(density)), pop.mean_volume)
        .min(budget_per_mpx(density) / SPAWN_MARGIN)
}

fn population() -> &'static Population {
    static POP: std::sync::OnceLock<Population> = std::sync::OnceLock::new();
    POP.get_or_init(Population::new)
}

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
    /// Smallest flake drawn (px), farthest depth (m), unused x2.
    pub cam: [f32; 4],
}

impl Default for ParticleUniforms {
    fn default() -> Self {
        Self {
            bin: [[0.0; 4]; BINS],
            vel: [[0.0; 4]; BINS],
            area: [0.0, 0.0, 1.0, 1.0],
            count: [0.0, 0.0, 0.0, 1.0],
            size: [[0.0; 4]; SIZE_VECS],
            cam: [1.0, 10.0, 0.0, 0.0],
        }
    }
}

const _: () = assert!(size_of::<ParticleUniforms>() <= 65536);

/// Depth (m) of bin `b`: bins are even in 1/depth, nearest last.
pub fn bin_depth(b: usize) -> f64 {
    let t = (b as f64 + 0.5) / BINS as f64;
    1.0 / lerp(1.0 / population().z_far, 1.0 / Z_NEAR, t)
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

/// Per-frame state of the Realistic snow.
pub struct Particles {
    on: bool,
    /// Flakes per million px of screen now.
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
    /// The area in million px.
    mpx: f64,
    startup_front: Option<f64>,
    uniforms: ParticleUniforms,
}

impl Particles {
    pub fn new(seed: u32) -> Self {
        let pop = population();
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
            mpx: 0.0,
            startup_front: None,
            uniforms: ParticleUniforms::default(),
        };
        for (k, d) in pop.table.iter().enumerate() {
            p.uniforms.size[k / 4][k % 4] = *d as f32;
        }
        p.uniforms.cam = [pop.s_min as f32, pop.z_far as f32, 0.0, 0.0];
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
        let n = if on { flakes_per_mpx(density) } else { 0.0 };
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
        self.mpx = area[2] * area[3] / 1.0e6;
        for b in 0..BINS {
            self.off_x[b] = wrap(self.off_x[b], area[2]);
            self.off_y[b] = wrap(self.off_y[b], area[3]);
        }
        self.fill();
    }

    /// Instances for `n` flakes per million px.
    fn count(&self, n: f64) -> f64 {
        (n * self.mpx).min(MAX_FLAKES).floor()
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
    let z_far = population().z_far;
    let t = (1.0 / FOCUS - 1.0 / z_far) / (1.0 / Z_NEAR - 1.0 / z_far);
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
    fn population_matches_the_reference_budget() {
        let pop = population();
        assert!(pop.table.windows(2).all(|w| w[0] <= w[1]));
        assert!(pop.s_min >= 0.55 && pop.s_min < 5.0, "{}", pop.s_min);
        assert!(pop.z_far > FOCUS && pop.z_far <= Z_CAP);
        // At the reference density the snowfall fills its budget.
        let r = flakes_per_mpx(REFERENCE_DENSITY);
        assert!(
            (r * SPAWN_MARGIN - budget_per_mpx(REFERENCE_DENSITY)).abs() / r < 0.2,
            "{r}"
        );
        assert!(flakes_per_mpx(0.1) < r && r < flakes_per_mpx(0.6));
    }

    #[test]
    fn bins_go_from_far_to_near() {
        assert!(bin_depth(0) < population().z_far && bin_depth(0) > bin_depth(1));
        assert!(bin_depth(BINS - 1) > Z_NEAR);
        let f = bin_depth(focus_bin());
        assert!((f - FOCUS).abs() < 0.3, "{f}");
    }

    #[test]
    fn counts_follow_density_and_stay_bounded() {
        let low = on(0.25).instances();
        let mid = on(0.5).instances();
        let full = on(1.0).instances();
        assert!(low > 10000 && low < mid && mid < full, "{low} {mid} {full}");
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
