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
/// Nearest flake, m from the eye, at Near distance 100 %.
pub const Z_NEAR: f64 = 1.05;
/// Near distance setting's range (× Z_NEAR).
pub const NEAR_RANGE: (f64, f64) = (0.5, 2.0);
/// The flakes and depth bins reach this near (m), the nearest Near distance;
/// the setting skips the flakes nearer than it, so changing it never moves
/// the flakes at other depths.
pub const Z_MIN: f64 = Z_NEAR * NEAR_RANGE.0;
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
/// Spin (Flake rotation): at 100 % each flake turns on its own axis at up to
/// SPIN_TURNS turns a second (SPIN_LOW of that for the slowest), either way,
/// in real time whatever the Fall speed. Only outlined flakes (big, sharp,
/// slow) and blurred near discs show it; small soft dots look the same at
/// any angle. Rates are whole turns per time period, so the clock wraps
/// unseen.
pub const SPIN_TURNS: f64 = 1.0 / 3.0;
pub const SPIN_LOW: f64 = 0.3;
pub const ROTATION_RANGE: (f64, f64) = (0.0, 2.0);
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
/// Near flakes are rarer: only NEAR_KEEP of them at the near distance (Z_NEAR
/// at 100 %), all of them from NEAR_FULL m (scaled with the near distance).
/// With all of them, too many big flakes crossed the front.
pub const NEAR_KEEP: f64 = 0.3;
pub const NEAR_FULL: f64 = 2.5;
/// Depth bins: flakes are spread over this many depths (even in 1/depth).
pub const BINS: usize = 96;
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

/// At startup, what waits for the snow to reach a height (snow_reached:
/// window snow) waits at most this long (s), as at a very low fall speed
/// the snow could take many minutes to reach the screens' bottom.
pub const STARTUP_WAIT_MAX: f64 = 60.0;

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
/// Realistic's faint-flake cut (peak opacity) at the ends of its log scale
/// (faint_cut): FAINT_ALL draws every flake, FAINT_NONE skips all but the
/// brightest. Most Realistic flakes are faint and far, so this trades their
/// pixel fill (most of its GPU work) for thinner far snow.
pub const FAINT_ALL: f64 = 0.003;
pub const FAINT_NONE: f64 = 0.05;

/// The peak opacity under which Realistic flakes are skipped, for a point
/// `v` (0..1) on the cut's log scale: 0.25 gives about 0.025, where an Intel
/// N150 with two 1920 x 1200 screens spent half the GPU power of 1 (1.00 ->
/// 0.52 W) and the densest preset kept 30 fps.
pub fn faint_cut(v: f64) -> f32 {
    let v = if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.25
    };
    (FAINT_ALL * (FAINT_NONE / FAINT_ALL).powf(1.0 - v)) as f32
}

/// Far distance (Realistic): how far into the snow one sees, 1 = the
/// designed look. Its value is the depth within which 90 % of the drawn
/// flakes lie, over FAR_Z90 m (that depth at 1). Pairs of (far distance,
/// point on faint_cut's scale), found by running the shader's opacity sums
/// over the flake population at the default amount and size; in between
/// they are interpolated. At FAR_ALL every flake is drawn.
const FAR_TABLE: [(f64, f64); 6] = [
    (0.68, 0.0),
    (0.8, 0.1),
    (1.0, 0.25),
    (1.15, 0.35),
    (1.44, 0.5),
    (2.0, 1.0),
];
pub const FAR_RANGE: (f64, f64) = (0.5, 2.0);
pub const FAR_Z90: f64 = 9.8;
/// Below the table's nearest entry the opacity cut stops thinning (only big
/// bright flakes are left), so flakes also end at a depth: FAR_Z90 × far /
/// FAR_CAP_SHARE m, fading out over the last FAR_FADE of it.
const FAR_CAP_SHARE: f64 = 0.85;
pub const FAR_FADE: f64 = 0.2;

fn table_lerp(x: f64, pairs: impl Iterator<Item = (f64, f64)> + Clone) -> f64 {
    let mut prev: Option<(f64, f64)> = None;
    for (a, b) in pairs.clone() {
        if x <= a {
            return match prev {
                None => b,
                Some((pa, pb)) => lerp(pb, b, (x - pa) / (a - pa)),
            };
        }
        prev = Some((a, b));
    }
    prev.map_or(0.0, |p| p.1)
}

/// Far distance for the old Faint distant snow setting (0..1; settings
/// files before version 2).
pub fn far_from_faint(v: f64) -> f64 {
    let v = if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.25
    };
    table_lerp(v, FAR_TABLE.iter().map(|&(f, v)| (v, f)))
}

/// Realistic's faint-flake cut (peak opacity) and farthest depth (m, 0 =
/// none) for a Far distance.
pub fn far_limits(far: f64) -> (f32, f32) {
    let far = if far.is_finite() {
        far.clamp(FAR_RANGE.0, FAR_RANGE.1)
    } else {
        1.0
    };
    let nearest = FAR_TABLE[0].0;
    if far >= nearest {
        (faint_cut(table_lerp(far, FAR_TABLE.iter().copied())), 0.0)
    } else {
        (FAINT_NONE as f32, (FAR_Z90 * far / FAR_CAP_SHARE) as f32)
    }
}

/// Amount of snow, 0..1, sets the flake count as count(AMOUNT_TOP) ×
/// amount^AMOUNT_POWER, where count() is the snowfall curve below at its
/// own (pre-version-2) density scale. The power gives the lower part of the
/// slider to light snow and puts the default near the middle.
pub const AMOUNT_TOP: f64 = 0.8;
pub const AMOUNT_POWER: f64 = 1.5;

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
/// depth (m), the size quantiles (m) and the mean of z_max³ − Z_MIN³.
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

/// Mean of z_max³ − near³ over the spectrum.
fn mean_volume(s_min: f64, near: f64) -> f64 {
    let mut v = 0.0;
    spectrum(|_, d, w| v += w * (z_max(d, s_min).max(near).powi(3) - near.powi(3)));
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
            // Tuned with flakes from Z_NEAR; the few nearer ones are extra.
            if per_mpx(n, mean_volume(s_min, Z_NEAR)) * SPAWN_MARGIN <= budget {
                break;
            }
            s_min *= 1.12;
        }
        // Instances by size: each size weighted by the volume it is seen in.
        let mut w: Vec<(f64, f64)> = Vec::new();
        spectrum(|_, d, share| {
            w.push((
                d,
                share * (z_max(d, s_min).max(Z_MIN).powi(3) - Z_MIN.powi(3)),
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
            mean_volume: mean_volume(s_min, Z_MIN),
        }
    }
}

/// Flakes per million px of screen for a density (0..1) on the snowfall
/// curve: the snowfall's flakes, at most the density's budget.
fn density_per_mpx(density: f64) -> f64 {
    if density <= 0.0 {
        return 0.0;
    }
    let pop = population();
    per_mpx(flakes_per_m3(snowfall_rate(density)), pop.mean_volume)
        .min(budget_per_mpx(density) / SPAWN_MARGIN)
}

/// Flakes per million px of screen for an Amount of snow (0..1).
pub fn flakes_per_mpx(amount: f64) -> f64 {
    if amount.is_nan() || amount <= 0.0 {
        return 0.0;
    }
    density_per_mpx(AMOUNT_TOP) * amount.min(1.0).powf(AMOUNT_POWER)
}

/// The Amount of snow that draws as many flakes as the old Amount of snow
/// `density` did (settings files before version 2), at most 1.
pub fn amount_from_density(density: f64) -> f64 {
    if !density.is_finite() {
        return amount_from_density(0.25);
    }
    let n = density_per_mpx(density.clamp(0.0, 1.0));
    (n / density_per_mpx(AMOUNT_TOP))
        .powf(1.0 / AMOUNT_POWER)
        .min(1.0)
}

/// Snowfall (mm/h of water) that piles take for an Amount of snow: the old
/// curve's rate where it draws as many flakes, so piles grow as they did;
/// below the old curve's least snow it falls in step with the count, to 0.
pub fn amount_snowfall_rate(amount: f64) -> f64 {
    let n = flakes_per_mpx(amount);
    let least = density_per_mpx(1e-9);
    if n <= least {
        return snowfall_rate(0.0) * n / least;
    }
    // The old density with that count (the count only grows with it).
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..50 {
        let mid = 0.5 * (lo + hi);
        if density_per_mpx(mid) < n {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    snowfall_rate(0.5 * (lo + hi))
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
    /// (far_limits).
    pub motion: [f32; 4],
    /// Realistic's farthest depth (m, 0 = none; far_limits), the share of it
    /// over which flakes fade out, the nearest depth (m; Near distance) and
    /// the depth from which no near flake is thinned out (NEAR_FULL scaled).
    pub range: [f32; 4],
    /// Flake rotation setting (0..2), unused x3.
    pub spin: [f32; 4],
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
            range: [0.0; 4],
            spin: [0.0; 4],
        }
    }
}

const _: () = assert!(size_of::<ParticleUniforms>() <= 65536);

/// Depth (m) of bin `b`: bins are even in 1/depth, nearest last.
pub fn bin_depth(b: usize) -> f64 {
    let t = (b as f64 + 0.5) / BINS as f64;
    1.0 / lerp(1.0 / population().z_far, 1.0 / Z_MIN, t)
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

/// Flakes per million px of screen for a style and Amount of snow (0..1).
pub fn style_per_mpx(style: Style, amount: f64) -> f64 {
    match style {
        Style::Classic => CLASSIC_SHARE * flakes_per_mpx(amount),
        Style::Realistic => flakes_per_mpx(amount),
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
    /// Far distance setting (FAR_RANGE).
    far: f64,
    /// Near distance setting (NEAR_RANGE).
    near: f64,
    /// Flake rotation setting (ROTATION_RANGE).
    rotation: f64,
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
    /// Seconds since the snow started falling in.
    startup_age: f64,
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
            far: 1.0,
            near: 1.0,
            rotation: 0.5,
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
            startup_age: 0.0,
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
        let n = style_per_mpx(p.style, p.amount);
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
        self.far = p.far;
        self.near = p.near;
        self.rotation = p.rotation;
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
        self.startup_age = 0.0;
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
            self.startup_age += dt;
            self.startup_front = (f <= end && self.startup_age < STARTUP_WAIT_MAX).then_some(f);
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
        let (cut, cap) = far_limits(self.far);
        u.motion = [self.sway_time as f32, self.opacity as f32, 0.0, cut];
        let near = Z_NEAR * self.near.clamp(NEAR_RANGE.0, NEAR_RANGE.1);
        u.range = [
            cap,
            FAR_FADE as f32,
            near as f32,
            (NEAR_FULL / Z_NEAR * near) as f32,
        ];
        u.spin = [
            self.rotation.clamp(ROTATION_RANGE.0, ROTATION_RANGE.1) as f32,
            0.0,
            0.0,
            0.0,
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
    let t = (1.0 / FOCUS - 1.0 / z_far) / (1.0 / Z_MIN - 1.0 / z_far);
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

    fn realistic(amount: f64) -> SnowParams {
        SnowParams {
            amount,
            style: Style::Realistic,
            ..Default::default()
        }
    }

    fn on(amount: f64) -> Particles {
        let mut p = Particles::new(1);
        p.set_area(0.0, 0.0, 3840.0, 1200.0);
        p.set_params(realistic(amount));
        p
    }

    #[test]
    fn population_matches_the_reference_budget() {
        let pop = population();
        assert!(pop.table.windows(2).all(|w| w[0] <= w[1]));
        assert!(pop.s_min >= 0.55 && pop.s_min < 5.0, "{}", pop.s_min);
        assert!(pop.z_far > FOCUS && pop.z_far <= Z_CAP);
        // At the reference density the snowfall fills its budget.
        let r = density_per_mpx(REFERENCE_DENSITY);
        assert!(
            (r * SPAWN_MARGIN - budget_per_mpx(REFERENCE_DENSITY)).abs() / r < 0.2,
            "{r}"
        );
        assert!(density_per_mpx(0.1) < r && r < density_per_mpx(0.6));
    }

    #[test]
    fn bins_go_from_far_to_near() {
        assert!(bin_depth(0) < population().z_far && bin_depth(0) > bin_depth(1));
        assert!(bin_depth(BINS - 1) > Z_MIN && bin_depth(BINS - 1) < Z_MIN * 1.05);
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
        let want = CLASSIC_SHARE
            * flakes_per_mpx(SnowParams::default().amount)
            * (1920.0 + 2.0 * MARGIN)
            * (1080.0 + 2.0 * MARGIN)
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

    #[test]
    fn far_distance_keeps_the_old_faint_snow_looks() {
        // Old Faint distant snow values convert to a Far distance that cuts
        // exactly where they did.
        for (v, far) in [
            (0.0, 0.68),
            (0.1, 0.8),
            (0.25, 1.0),
            (0.35, 1.15),
            (0.5, 1.44),
            (1.0, 2.0),
        ] {
            assert!((far_from_faint(v) - far).abs() < 1e-9, "{v}");
            assert_eq!(far_limits(far), (faint_cut(v), 0.0));
        }
        let mid = far_from_faint(0.3);
        assert!(mid > 1.0 && mid < 1.15);
        assert!((far_limits(mid).0 - faint_cut(0.3)).abs() < 1e-6);
        assert_eq!(far_from_faint(f64::NAN), 1.0);
        // Nearer than the table: the strongest cut and a depth limit.
        let (cut, cap) = far_limits(0.5);
        assert_eq!(cut, FAINT_NONE as f32);
        assert!(cap > 5.0 && cap < 6.5, "{cap}");
        assert!(far_limits(0.6).1 > cap);
        assert_eq!(far_limits(9.0), far_limits(FAR_RANGE.1));
        assert_eq!(far_limits(f64::NAN), far_limits(1.0));
    }

    #[test]
    fn amount_keeps_old_counts_and_reaches_zero() {
        // The old amounts the defaults and presets used keep their counts.
        for d in [0.13, 0.2, 0.25, 0.26, 0.45, 0.8] {
            let a = amount_from_density(d);
            assert!(
                (flakes_per_mpx(a) / density_per_mpx(d) - 1.0).abs() < 1e-9,
                "{d}"
            );
        }
        assert!((amount_from_density(0.25) - 0.51).abs() < 0.01);
        assert_eq!(amount_from_density(0.88), 1.0);
        assert_eq!(amount_from_density(1.0), 1.0);
        assert_eq!(flakes_per_mpx(1.0), density_per_mpx(AMOUNT_TOP));
        assert!(flakes_per_mpx(0.01) < 50.0 && flakes_per_mpx(0.01) > 0.0);
        assert_eq!(flakes_per_mpx(0.0), 0.0);
        assert_eq!(flakes_per_mpx(f64::NAN), 0.0);
        // Piles take the old snowfall where the count is the old one, and
        // less, down to none, below the old curve's least snow.
        for d in [0.13, 0.25, 0.5, 0.8] {
            let r = amount_snowfall_rate(amount_from_density(d));
            assert!((r / snowfall_rate(d) - 1.0).abs() < 1e-6, "{d} {r}");
        }
        assert_eq!(amount_snowfall_rate(0.0), 0.0);
        let low = amount_snowfall_rate(0.05);
        assert!(low > 0.0 && low < snowfall_rate(0.0));
    }

    #[test]
    fn startup_wait_ends_at_a_very_low_fall_speed() {
        let mut p = Particles::new(1);
        p.set_area(0.0, 0.0, 1920.0, 1080.0);
        p.set_params(SnowParams {
            fall_speed: 0.01,
            ..realistic(0.5)
        });
        p.fall_in();
        for _ in 0..590 {
            p.step(0.1, 0.0);
        }
        assert!(!p.snow_reached(1000.0));
        for _ in 0..20 {
            p.step(0.1, 0.0);
        }
        assert!(p.snow_reached(f64::MAX));
    }

    #[test]
    fn near_distance_sets_the_nearest_flakes() {
        let mut p = on(0.5);
        let r = p.uniforms().range;
        assert!((r[2] as f64 - Z_NEAR).abs() < 1e-6 && (r[3] as f64 - NEAR_FULL).abs() < 1e-6);
        let before = p.instances();
        p.set_params(SnowParams {
            near: 2.0,
            ..realistic(0.5)
        });
        let r = p.uniforms().range;
        assert!((r[2] as f64 - 2.0 * Z_NEAR).abs() < 1e-6);
        assert!((r[3] as f64 - 2.0 * NEAR_FULL).abs() < 1e-5);
        // The flakes at other depths stay: same instances, same bins.
        assert_eq!(p.instances(), before);
        p.set_params(SnowParams {
            near: 0.1,
            ..realistic(0.5)
        });
        assert!((p.uniforms().range[2] as f64 - Z_MIN).abs() < 1e-6);
        // Bins reach the nearest setting.
        assert!(bin_depth(BINS - 1) < Z_NEAR * NEAR_RANGE.0 * 1.05);
    }

    #[test]
    fn rotation_reaches_the_shader() {
        let mut p = on(0.5);
        assert_eq!(p.uniforms().spin[0], 0.5);
        p.set_params(SnowParams {
            rotation: 1.5,
            ..realistic(0.5)
        });
        assert_eq!(p.uniforms().spin[0], 1.5);
    }
}
