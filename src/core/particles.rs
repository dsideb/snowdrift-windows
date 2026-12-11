//! The falling snow, both styles, drawn as one small quad per flake
//! (src/shaders/snow.hlsl `vs_particle` / `ps_particle`).
//!
//! Classic: solid round dots over a continuous depth, smaller, fainter and
//! slower farther back (GNOME's layer values, snowfield::classic). Each
//! sways from side to side at its own slow pace, its fall speed pulsing a
//! little, and takes up wind changes with a short lag. The motion is a
//! closed-form function of time: no flake carries state.
//!
//! Realistic: flakes in 3D seen through a camera lens, drawn as soft splats.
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
//! light when it spreads, so small and blurred flakes are faint. Flake
//! sizes, fall speeds and masses come from measured snowflake data (HABITS);
//! the camera, lens and exposure were tuned by eye against recordings of
//! real snow (streak length and width, opacity, speed on screen).

/// Camera: the viewer sits 65 cm from a 96 dpi screen, so the focal length
/// in logical px is 0.65 m / (25.4 mm / 96).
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
/// Fitted to the streaks' length and width in reference recordings. With
/// FALL 0.7 it is 1/80 s scaled by 1/0.7, so streaks keep the length and
/// light they had when FALL was 1.0.
pub const EXPOSURE: f64 = 1.0 / 80.0 / 0.7;
/// Light of a flake (opacity it would have as a sharp disc), fitted
/// together with EXPOSURE, DEPTH_POWER and RADIANCE.
pub const OPACITY: f64 = 0.92;
/// A soft flake fills only this much of its disc, about what its outline
/// covers (core::flake_shapes); big, sharp, slow flakes show the outline.
/// Measured on reference recordings over a test pattern.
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
/// ±15 %). Real light snow falls at about 1 m/s; that looked a bit fast
/// on a desktop, and with the eddy wander added 0.7 reads best.
pub const FALL: f64 = 0.7;
/// Sway: amplitude FLUTTER × diameter, about FLUTTER_HZ turns a second
/// (fewer for big flakes).
pub const FLUTTER: f64 = 2.6;
pub const FLUTTER_HZ: f64 = 0.8;
/// Drift in the air's eddies: every flake also wanders sideways up to
/// WANDER m as it falls through eddies about WANDER_SCALE m tall, so the
/// flakes swing left and right as in turbulent air. On screen at most
/// WANDER_PX logical px, so a flake never wanders across the repeating
/// area's edge (MARGIN).
pub const WANDER: f64 = 0.08;
pub const WANDER_SCALE: f64 = 2.0;
pub const WANDER_PX: f64 = 72.0;
/// Depth spread: flakes are uniform in z^DEPTH_POWER out to their farthest
/// depth. 3 is uniform in volume, as real snow is. 2.5 (more flakes in the
/// middle distance) was tried and looked less natural.
pub const DEPTH_POWER: f64 = 3.0;
/// Near flakes are rarer: only NEAR_KEEP of them at Z_NEAR, all of them from
/// NEAR_FULL m. With all of them, too many big flakes crossed the front.
pub const NEAR_KEEP: f64 = 0.3;
pub const NEAR_FULL: f64 = 2.5;
/// Depth bins: flakes are spread over this many depths (even in 1/depth).
pub const BINS: usize = 64;
use super::snowfield::{SnowParams, Style, classic, sanitize};

/// Size quantiles the shader picks a flake's diameter from.
pub const SIZE_STEPS: usize = 16;
const SIZE_VECS: usize = (SIZE_STEPS + 1).div_ceil(4);
/// Flakes drawn at most (all monitors share one set).
pub const MAX_FLAKES: f64 = 262144.0;
/// The repeating area reaches this far (logical px) past every side of the
/// desktop, so a flake's streak or blur leaves the screen before it wraps.
pub const MARGIN: f64 = 128.0;
/// Classic's front fall speed (px/s): the wind's px/s are relative to it,
/// so Realistic snow slants like Classic's.
const CLASSIC_FRONT_FALL: f64 = classic::FALL_FRONT;
/// Classic sway: sideways speed (cos φ + SWAY_HARMONIC_WEIGHT ·
/// cos(SWAY_HARMONIC · φ)) × A px/s, with A from SWAY_FAR (random in the
/// range, farthest flakes) plus SWAY_DEPTH × depth, scaled by the Sway
/// setting, and φ turning at SWAY_RATE rad/s (random per flake). The fall
/// speed pulses by ± SWAY_FLUTTER at SWAY_FLUTTER_RATE × φ.
pub const SWAY_FAR: (f64, f64) = (4.0, 9.0);
pub const SWAY_DEPTH: f64 = 10.0;
pub const SWAY_RATE: (f64, f64) = (0.5, 1.4);
pub const SWAY_HARMONIC: f64 = 2.3;
pub const SWAY_HARMONIC_WEIGHT: f64 = 0.3;
pub const SWAY_FLUTTER: f64 = 0.12;
pub const SWAY_FLUTTER_RATE: f64 = 1.3;
/// The sway's clock wraps here (s): every rate is a whole number of turns
/// of SWAY_PERIOD / 10, so φ, 2.3 φ and 1.3 φ all wrap unseen.
pub const SWAY_PERIOD: f64 = 640.0;
/// Classic flakes take up a change of the wind over about 1 / WIND_FOLLOW s.
pub const WIND_FOLLOW: f64 = 1.2;

/// Spawn history: the amount (flakes per million px) of the snow that
/// entered the repeating area's top in each of the last HISTORY slots of
/// SLOT seconds of fall at fall speed 100 % (the history runs slower or
/// faster with the Fall speed setting). A flake's age, in the same units,
/// is its height in the area over its bin's speed at 100 %, so it does not
/// change when the fall speed does (when it did, flakes already falling
/// blinked in and out on a speed change). A change of the amount only
/// changes the snow that enters after it; what is already falling stays
/// until it leaves at the bottom.
pub const HISTORY: usize = 2048;
pub const SLOT: f64 = 0.1;
/// Classic draws this share of Realistic's flakes. Realistic's count
/// includes many faint, far flakes; Classic's dots are all solid, so it
/// needs far fewer for the same impression (tuned by eye; 0.2, the share
/// Realistic shows above 3 % opacity, looked too dense).
pub const CLASSIC_SHARE: f64 = 0.1125;
/// Realistic's faint-flake cut (peak opacity) at the ends of the Faint
/// distant snow setting: 100 % draws every flake down to FAINT_ALL, 0 % skips
/// those under FAINT_NONE. Most Realistic flakes are faint and far, so this
/// trades their pixel fill (most of its GPU work) for thinner far snow.
pub const FAINT_ALL: f64 = 0.003;
pub const FAINT_NONE: f64 = 0.05;

/// The peak opacity under which Realistic flakes are skipped, for a Faint
/// distant snow setting `v` (0..1), on a log scale: the default 25 % gives
/// about 0.025, where an Intel N150 with two 1920 x 1200 screens spent half
/// the GPU power of 100 % (1.00 -> 0.52 W) and the densest preset kept 30 fps.
pub fn faint_cut(v: f64) -> f32 {
    let v = if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.25
    };
    (FAINT_ALL * (FAINT_NONE / FAINT_ALL).powf(1.0 - v)) as f32
}

/// The density whose flake budget sets the smallest flake drawn (S_MIN):
/// the default amount, where the look was tuned.
const REFERENCE_DENSITY: f64 = 0.25;

/// Snow crystal types: share of the flakes, diameter range (mm), slope of
/// the exponential size spectrum (1/mm), mass (mg) = a·D^b and terminal
/// velocity (m/s) = a·D^b with D in mm (light snowfall, after measured
/// snowflake data).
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

/// Snowfall (mm/h of water) for a density setting: light 0.45, moderate
/// 1.2, heavy 3.2 mm/h.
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
/// view, where flakes that drift in from the sides come from.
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
    /// Per depth bin: x and y offset (logical px, wrapped to the area's size), unused x2.
    pub bin: [[f32; 4]; BINS],
    /// Per depth bin: velocity px/s (x, y down), depth m (Classic: the depth
    /// whose fall it matches, which sets the eddies' size), depth 0 far .. 1 near.
    pub vel: [[f32; 4]; BINS],
    /// Classic, per depth bin: flake diameter (logical px), opacity, Sway
    /// setting, unused.
    pub look: [[f32; 4]; BINS],
    /// Repeating area: left, top, width, height (logical px).
    pub area: [f32; 4],
    /// Spawn history: newest slot, its age (s at fall speed 100 %), area in
    /// million px, fall speed multiplier.
    pub count: [f32; 4],
    /// Size quantiles, m, 4 per float4.
    pub size: [[f32; 4]; SIZE_VECS],
    /// Smallest flake drawn (px), farthest depth (m), Classic (1) or
    /// Realistic (0), size multiplier.
    pub cam: [f32; 4],
    /// Spawn history ring (see HISTORY), flakes per million px, 4 per float4.
    pub hist: [[f32; 4]; HISTORY / 4],
    /// Classic sway clock (s, wrapped at SWAY_PERIOD), Snow opacity (0..1),
    /// flakes drawn (set by the GPU upload), Realistic's faint-flake cut
    /// (faint_cut).
    pub motion: [f32; 4],
}

impl Default for ParticleUniforms {
    fn default() -> Self {
        Self {
            bin: [[0.0; 4]; BINS],
            vel: [[0.0; 4]; BINS],
            look: [[0.0; 4]; BINS],
            area: [0.0, 0.0, 1.0, 1.0],
            count: [0.0; 4],
            size: [[0.0; 4]; SIZE_VECS],
            cam: [1.0, 10.0, 0.0, 1.0],
            hist: [[0.0; 4]; HISTORY / 4],
            motion: [0.0; 4],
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

/// Classic's depth (0 far .. 1 near) of bin `b`: bins split it evenly.
fn bin_t(b: usize) -> f64 {
    (b as f64 + 0.5) / BINS as f64
}

/// Flakes per million px of screen for a style and amount (0..1).
pub fn style_per_mpx(style: Style, density: f64) -> f64 {
    match style {
        _ if density <= 0.0 => 0.0,
        Style::Classic => CLASSIC_SHARE * flakes_per_mpx(density),
        Style::Realistic => flakes_per_mpx(density),
    }
}

/// Per-frame state of the falling snow.
pub struct Particles {
    /// None until the first set_params.
    style: Option<Style>,
    /// Flakes per million px of screen now (what enters at the top).
    n: f64,
    fall_speed: f64,
    size: f64,
    sway: f64,
    /// Snow opacity setting, 0..1.
    opacity: f64,
    /// Faint distant snow setting, 0..1.
    faint: f64,
    off_x: [f64; BINS],
    off_y: [f64; BINS],
    /// Sideways speed per bin (px/s): Classic's lags the wind.
    drift: [f64; BINS],
    /// Classic sway clock, s, wrapped at SWAY_PERIOD.
    sway_time: f64,
    /// Spawn history ring: amounts per slot, the newest slot, and how long
    /// (s) it has run.
    hist: Box<[f32; HISTORY]>,
    head: usize,
    slot_age: f64,
    /// Seconds since the amount last changed (or startup).
    since_change: f64,
    /// Repeating area: left, top, width, height (logical px).
    area: [f64; 4],
    /// Top and bottom of the desktop, logical px.
    span: (f64, f64),
    /// The area in million px.
    mpx: f64,
    startup_front: Option<f64>,
    uniforms: Box<ParticleUniforms>,
}

impl Particles {
    pub fn new(seed: u32) -> Self {
        let pop = population();
        let mut p = Self {
            style: None,
            n: 0.0,
            fall_speed: 1.0,
            size: 1.0,
            sway: 0.0,
            opacity: 1.0,
            faint: 0.25,
            off_x: [0.0; BINS],
            off_y: [0.0; BINS],
            drift: [0.0; BINS],
            sway_time: 0.0,
            hist: Box::new([0.0; HISTORY]),
            head: 0,
            slot_age: 0.0,
            since_change: f64::MAX,
            area: [0.0; 4],
            span: (0.0, 1080.0),
            mpx: 0.0,
            startup_front: None,
            uniforms: Box::default(),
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

    /// New settings. A new amount only changes the snow that enters from
    /// now on; after a style change the other snow is simply there.
    pub fn set_params(&mut self, p: SnowParams) {
        let p = sanitize(p);
        let n = style_per_mpx(p.style, p.density);
        if self.style != Some(p.style) {
            self.hist.fill(n as f32);
            self.startup_front = None;
            self.since_change = f64::MAX;
        } else if (n - self.n).abs() > 1e-12 {
            self.hist[self.head] = n as f32;
            self.since_change = 0.0;
        }
        self.style = Some(p.style);
        self.n = n;
        self.fall_speed = p.fall_speed;
        self.size = p.size;
        self.sway = p.sway;
        self.opacity = p.opacity;
        self.faint = p.faint;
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
        self.area = area;
        self.span = (top, bottom);
        self.mpx = area[2] * area[3] / 1.0e6;
        for b in 0..BINS {
            self.off_x[b] = wrap(self.off_x[b], area[2]);
            self.off_y[b] = wrap(self.off_y[b], area[3]);
        }
        self.fill();
    }

    /// Instances to draw this frame (0: nothing): enough for the most snow
    /// still falling.
    pub fn instances(&self) -> u32 {
        let most = self.hist.iter().fold(0.0f32, |m, &v| m.max(v));
        (f64::from(most) * self.mpx).min(MAX_FLAKES) as u32
    }

    /// Startup: the screen starts empty and the snow falls in from the top.
    /// Near flakes fall faster on screen, so they arrive first.
    pub fn fall_in(&mut self) {
        self.hist.fill(0.0);
        self.hist[self.head] = self.n as f32;
        self.since_change = 0.0;
        self.startup_front = (self.n > 0.0).then_some(self.span.0);
        self.fill();
    }

    /// See SnowField::snow_reached: here the front of the snow one notices
    /// most (Realistic: the flakes in focus; Classic: the nearest).
    pub fn snow_reached(&self, y: f64) -> bool {
        self.startup_front.is_none_or(|f| f >= y)
    }

    /// True while snow from before the last amount change is still falling.
    #[cfg(test)]
    pub fn falling_in(&self) -> bool {
        let slowest = (0..BINS)
            .map(|b| self.velocity(b, 0.0).1)
            .fold(f64::MAX, f64::min);
        self.since_change < (self.area[3] + crate::core::snowfield::FALL_BAND) / slowest.max(1e-3)
    }

    fn velocity(&self, b: usize, wind: f64) -> (f64, f64) {
        if self.style != Some(Style::Realistic) {
            use classic::*;
            let t = bin_t(b);
            let fall = lerp(FALL_BACK, FALL_FRONT, t)
                * self.fall_speed
                * lerp(0.95, 1.05, bin_hash(b, 101));
            return (wind * lerp(WIND_BACK, WIND_FRONT, t), fall);
        }
        let z = bin_depth(b);
        let fall = FALL * self.fall_speed * lerp(0.85, 1.15, bin_hash(b, 101));
        let wind_m = wind / CLASSIC_FRONT_FALL * FALL * lerp(0.85, 1.15, bin_hash(b, 202));
        (FOCAL * wind_m / z, FOCAL * fall / z)
    }

    /// Advances by `dt` seconds; `wind` in px/s as Classic's nearest flakes feel it.
    pub fn step(&mut self, dt: f64, wind: f64) {
        if dt.is_nan() || dt <= 0.0 {
            return;
        }
        let end = self.span.1 + crate::core::snowfield::FALL_BAND + MARGIN;
        let lead = match self.style {
            Some(Style::Realistic) => focus_bin(),
            _ => BINS - 1,
        };
        let classic = self.style != Some(Style::Realistic);
        let follow = (WIND_FOLLOW * dt).min(1.0);
        for b in 0..BINS {
            let (target, vy) = self.velocity(b, wind);
            let vx = if classic {
                self.drift[b] + (target - self.drift[b]) * follow
            } else {
                target
            };
            self.drift[b] = vx;
            self.off_x[b] = wrap(self.off_x[b] + vx * dt, self.area[2]);
            self.off_y[b] = wrap(self.off_y[b] + vy * dt, self.area[3]);
            self.uniforms.vel[b][0] = vx as f32;
            self.uniforms.vel[b][1] = vy as f32;
        }
        self.sway_time = wrap(self.sway_time + dt, SWAY_PERIOD);
        // New slots of the spawn history take the amount now.
        self.slot_age += dt * self.fall_speed;
        let mut new_slots = 0;
        while self.slot_age >= SLOT {
            self.slot_age -= SLOT;
            new_slots += 1;
            if new_slots > HISTORY {
                self.slot_age %= SLOT;
                break;
            }
            self.head = (self.head + 1) % HISTORY;
            self.hist[self.head] = self.n as f32;
        }
        self.since_change = (self.since_change + dt).min(f64::MAX / 2.0);
        if let Some(f) = self.startup_front {
            let f = f + self.velocity(lead, wind).1 * dt;
            self.startup_front = (f <= end).then_some(f);
        }
        self.fill();
    }

    pub fn uniforms(&self) -> &ParticleUniforms {
        &self.uniforms
    }

    fn fill(&mut self) {
        let classic = self.style != Some(Style::Realistic);
        let u = &mut *self.uniforms;
        for b in 0..BINS {
            u.bin[b] = [self.off_x[b] as f32, self.off_y[b] as f32, 0.0, 0.0];
            let t = bin_t(b);
            if classic {
                use classic::*;
                // The depth at which Realistic's flakes fall this fast (unused
                // by Classic's own sway; kept meaningful).
                let fall = lerp(FALL_BACK, FALL_FRONT, t);
                u.vel[b][2] = (FOCAL * FALL / fall) as f32;
                u.look[b] = [
                    (lerp(SIZE_BACK, SIZE_FRONT, t) * self.size) as f32,
                    lerp(ALPHA_BACK, ALPHA_FRONT, t) as f32,
                    self.sway as f32,
                    0.0,
                ];
            } else {
                u.vel[b][2] = bin_depth(b) as f32;
            }
            u.vel[b][3] = t as f32;
        }
        if self.uniforms_need_velocity() {
            for b in 0..BINS {
                let (vx, vy) = self.velocity(b, 0.0);
                self.uniforms.vel[b][0] = vx as f32;
                self.uniforms.vel[b][1] = vy as f32;
            }
        }
        let u = &mut *self.uniforms;
        u.cam[2] = if classic { 1.0 } else { 0.0 };
        u.cam[3] = self.size as f32;
        u.area = self.area.map(|v| v as f32);
        u.motion = [
            self.sway_time as f32,
            self.opacity as f32,
            0.0,
            faint_cut(self.faint),
        ];
        u.count = [
            self.head as f32,
            self.slot_age as f32,
            self.mpx as f32,
            self.fall_speed as f32,
        ];
        for (k, v) in self.hist.iter().enumerate() {
            u.hist[k / 4][k % 4] = *v;
        }
    }

    /// Before the first step the shader has no fall speeds (it needs them
    /// for the flakes' ages).
    fn uniforms_need_velocity(&self) -> bool {
        self.uniforms.vel.iter().all(|v| v[1] == 0.0)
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

    fn realistic(density: f64) -> SnowParams {
        SnowParams {
            density,
            style: Style::Realistic,
            ..Default::default()
        }
    }

    fn on(density: f64) -> Particles {
        let mut p = Particles::new(1);
        p.set_area(0.0, 0.0, 3840.0, 1200.0);
        p.set_params(realistic(density));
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
    }

    #[test]
    fn startup_falls_in_and_ends() {
        let mut p = on(0.5);
        p.fall_in();
        assert!(p.falling_in());
        assert!(!p.snow_reached(600.0));
        // Only the newest slot has snow.
        assert_eq!(
            p.uniforms()
                .hist
                .iter()
                .flatten()
                .filter(|&&v| v > 0.0)
                .count(),
            1
        );
        for _ in 0..2400 {
            p.step(0.05, 20.0);
        }
        assert!(!p.falling_in());
        assert!(p.snow_reached(f64::MAX));
        assert!(p.instances() > 0);
    }

    #[test]
    fn amount_change_only_changes_new_snow() {
        let mut p = on(0.5);
        let before = p.instances();
        let head = p.uniforms().count[0] as usize;
        let old = p.uniforms().hist[head / 4][head % 4];
        p.set_params(realistic(0.8));
        // Snow already falling keeps its amount; the newest slot takes the
        // new one, and every slot after it.
        let u = p.uniforms();
        let prev = (head + HISTORY - 1) % HISTORY;
        assert_eq!(u.hist[prev / 4][prev % 4], old);
        assert!(u.hist[head / 4][head % 4] > old);
        assert!(p.instances() > before);
        assert!(p.falling_in());
        p.step(0.25, 0.0);
        let h = p.uniforms().count[0] as usize;
        assert_ne!(h, head);
        assert!(p.uniforms().hist[h / 4][h % 4] > old);
        // Less snow: the draw keeps enough instances for what still falls.
        p.set_params(realistic(0.1));
        assert!(p.instances() > before);
    }

    #[test]
    fn wind_slants_like_classic() {
        let p = on(0.5);
        let (vx, vy) = p.velocity(10, CLASSIC_FRONT_FALL);
        let ratio = vx / vy;
        assert!(ratio > 0.7 && ratio < 1.4, "{ratio}");
    }

    #[test]
    fn classic_keeps_its_old_count_and_look() {
        let mut p = Particles::new(1);
        p.set_area(0.0, 0.0, 1920.0, 1080.0);
        p.set_params(SnowParams::default());
        // CLASSIC_SHARE of Realistic's flakes, over the area with its margins.
        let n = f64::from(p.instances());
        let want =
            CLASSIC_SHARE * flakes_per_mpx(0.5) * (1920.0 + 2.0 * MARGIN) * (1080.0 + 2.0 * MARGIN)
                / 1.0e6;
        assert!((n - want).abs() <= 1.0, "{n} {want}");
        let u = p.uniforms();
        assert_eq!(u.cam[2], 1.0);
        let (back, front) = (u.look[0], u.look[BINS - 1]);
        assert!(back[0] > 2.0 && back[0] < 2.1 && front[0] > 6.9 && front[0] < 7.0);
        assert!(back[1] < front[1]);
        assert_eq!(front[2], 1.0);
        // Fall speeds 28 .. 85 px/s, front first.
        let (_, vb) = p.velocity(0, 0.0);
        let (wx, vf) = p.velocity(BINS - 1, 100.0);
        assert!(vb < 30.0 && vf > 80.0 && wx > 95.0, "{vb} {vf} {wx}");
        // Size scales the flakes, not their count.
        p.set_params(SnowParams {
            size: 2.0,
            ..Default::default()
        });
        assert_eq!(f64::from(p.instances()), n);
        assert!(p.uniforms().look[BINS - 1][0] > 13.8);
        assert!(!p.falling_in());
    }

    #[test]
    fn history_runs_with_the_fall_speed() {
        let mut p = on(0.5);
        let head = p.uniforms().count[0];
        p.set_params(SnowParams {
            fall_speed: 0.5,
            ..realistic(0.5)
        });
        // Half speed: 0.15 s is 0.075 s of fall at 100 %, not a new slot yet.
        p.step(0.15, 0.0);
        assert_eq!(p.uniforms().count[0], head);
        assert_eq!(p.uniforms().count[3], 0.5);
        p.step(0.1, 0.0);
        assert_ne!(p.uniforms().count[0], head);
    }

    #[test]
    fn classic_takes_up_the_wind_with_a_lag() {
        let mut p = Particles::new(1);
        p.set_area(0.0, 0.0, 1920.0, 1080.0);
        p.set_params(SnowParams::default());
        p.step(0.1, 100.0);
        let early = p.uniforms().vel[BINS - 1][0];
        assert!(early > 5.0 && early < 20.0, "{early}");
        for _ in 0..100 {
            p.step(0.1, 100.0);
        }
        let late = p.uniforms().vel[BINS - 1][0];
        assert!(late > 95.0, "{late}");
        // The sway clock wraps where every sway rate makes whole turns.
        assert!((0.0..SWAY_PERIOD as f32).contains(&p.uniforms().motion[0]));
    }

    #[test]
    fn faint_cut_ends_and_default() {
        assert!((faint_cut(1.0) - FAINT_ALL as f32).abs() < 1e-6);
        assert!((faint_cut(0.0) - FAINT_NONE as f32).abs() < 1e-6);
        assert!((faint_cut(0.25) - 0.025).abs() < 0.001);
        assert_eq!(faint_cut(f64::NAN), faint_cut(0.25));
    }
}
