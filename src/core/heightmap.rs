//! A 1D snow heightmap: the pile at the bottom of each monitor (later also the
//! snow on window tops). Port of snowdrift-gnome's `src/core/heightmap.ts`;
//! keep the two in step.
//!
//! `samples` heights spread evenly over the width. Each step:
//!   1. deposit: snowfall rate × a fixed, smooth dune pattern × a little
//!      per-column jitter, tapering off as the height nears that column's
//!      capacity (the maximum depth, a little lower in the pattern's troughs);
//!   2. wind: some loose surface snow moves one sample downwind. Above
//!      EROSION_THRESHOLD the wind also scours exposed crests and windward
//!      slopes and drops the snow in the sheltered lee, or against the
//!      downwind wall, or off the end of a window top;
//!   3. slope limit (sand-pile style): snow slides from higher to lower
//!      neighbours past the angle of repose. Mass is conserved;
//!   4. melt: a constant loss per second everywhere.
//!
//! The bottom pile has walls at both ends (the screen edges); a window top has
//! open ends. Storage is preallocated; `step()` never allocates. Heights are in
//! logical px; wind and slope work in px, so behaviour does not depend on the
//! sample spacing.

use super::rng::Rng;
use super::snowfield::{Layer, RADIUS};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PileParams {
    /// Highest the pile grows, logical px.
    pub max_depth: f64,
    /// Height lost per minute everywhere, logical px. 0 = no melt.
    pub melt_rate: f64,
    /// Multiplier on how fast the pile grows. 1 = default.
    pub growth: f64,
    /// Multiplier on wind erosion. 0 = off.
    pub erosion: f64,
}

impl Default for PileParams {
    fn default() -> Self {
        Self {
            max_depth: 48.0,
            melt_rate: 1.0,
            growth: 1.0,
            erosion: 1.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edges {
    /// Snow stays in (screen edges).
    Walls,
    /// Snow falls off the ends (window tops).
    Open,
}

/// Height samples for a monitor's bottom pile.
pub const PILE_SAMPLES: usize = 256;
/// Height samples on one window top.
pub const LEDGE_SAMPLES: usize = 64;
/// Seconds between heightmap steps.
pub const PILE_STEP_SECONDS: f64 = 2.0;
/// Spacing at which WIND_TRANSPORT is defined, px.
const REFERENCE_SPACING: f64 = 3.0;
/// Steepest slope (dh/dx) the snow holds before it slides: about 35°.
pub const MAX_SLOPE: f64 = 0.7;
/// Share of the falling snow's volume that stays in the pile (about 6 px a minute by default).
pub const PACKING: f64 = 0.135;
/// Fraction of the loose surface snow moved 3 px downwind per second, per px/s of wind.
pub const WIND_TRANSPORT: f64 = 0.01;
/// Depth of the loose surface snow the wind can move, px.
const LOOSE_DEPTH: f64 = 2.0;
/// Wind speed below which the wind does not scour, px/s at the front layer.
pub const EROSION_THRESHOLD: f64 = 45.0;
const EROSION_RATE: f64 = 0.0006;
const SCOUR_DEPTH: f64 = 6.0;
const SHADOW_SLOPE: f64 = 0.25;
const LEE_CATCH: f64 = 0.5;
const SHELTER_DEPTH: f64 = 4.0;
const SETTLE: f64 = 0.02;
const UPWIND_RAMP: usize = 12;
/// Slope of a drift against the wall where it falls fastest, before the
/// cap rounds its top: MAX_SLOPE, so with the per-pair limits (65-100 % of
/// it) the slope limit trims only the steepest stretches.
const DRIFT_SLOPE: f64 = MAX_SLOPE;
/// A wall drift stops where it would be thinner than this, px.
const DRIFT_TOE: f64 = 0.05;
/// Share of max_depth above which a drift's top is squeezed (soft_cap).
const CAP_KNEE: f64 = 0.7;
/// Tallest wall drift before soft_cap, as a share of max_depth: its top
/// ends up at about 98 % of max_depth, still rounded.
const DRIFT_TOP: f64 = 1.2;
/// Smoothing over a wall drift, each time snow lands on it: share of the
/// difference that each neighbour pair evens out per pass, passes, and how
/// many samples past the drift's toe it reaches.
const DRIFT_SMOOTH: f32 = 0.2;
const DRIFT_SMOOTH_PASSES: usize = 2;
const DRIFT_SMOOTH_MARGIN: usize = 4;
/// Snow handed in from a neighbouring monitor thins out by a factor e every
/// this many samples from the seam.
const INBOUND_SPREAD: f64 = 5.0;
/// Most rounds of Heightmap::join per call; each moves the seam to the slope
/// limit and lets both piles relax behind it.
const SEAM_ROUNDS: usize = 24;
const DUNE_AMPLITUDE: f64 = 0.35;
const JITTER: f64 = 0.6;
const CAP_VARIATION: f64 = 0.3;
/// Windows port (Nicolas, 2026-12-05: eroded slopes came out as perfectly
/// straight 35° lines): the slope limit varies along the pile, smoothly with
/// the dune pattern and a little from sample to sample, between
/// (1 - SLOPE_VARIATION) × MAX_SLOPE and MAX_SLOPE.
const SLOPE_VARIATION: f64 = 0.35;
const SLOPE_JITTER: f64 = 0.25;
const DUNE_WAVELENGTHS: [f64; 3] = [640.0, 230.0, 97.0];

/// `level` unchanged below CAP_KNEE × `max`, then bending smoothly towards
/// `max` (never reaching it): a rounded shoulder instead of a flat cut.
fn soft_cap(level: f64, max: f64) -> f64 {
    let knee = CAP_KNEE * max;
    if level <= knee {
        level
    } else {
        let room = max - knee;
        knee + room * ((level - knee) / room).tanh()
    }
}

/// `here` raised by `add` on soft_cap's curve: exactly `here + add` below
/// CAP_KNEE × `max`, then less and less, never reaching `max`. Adding a then
/// b gives the same as adding a + b.
fn fill_towards(here: f64, add: f64, max: f64) -> f64 {
    let knee = CAP_KNEE * max;
    let room = max - knee;
    let uncapped = if here <= knee {
        here
    } else if here >= max {
        return here;
    } else {
        knee + room * ((here - knee) / room).atanh()
    };
    soft_cap(uncapped + add, max).max(here)
}

/// One mass-conserving smoothing pass over `h` (each neighbour pair evens out
/// by DRIFT_SMOOTH): rounds corners, leaves straight stretches alone, and
/// moves nothing past the ends. `scratch` is as long as `h`.
fn smooth(h: &mut [f32], scratch: &mut [f32]) {
    scratch.copy_from_slice(h);
    for i in 0..h.len().saturating_sub(1) {
        let flow = DRIFT_SMOOTH * (scratch[i] - scratch[i + 1]);
        h[i] -= flow;
        h[i + 1] += flow;
    }
}

/// Clamps user-supplied parameters. Never panics.
pub fn sanitize_pile(p: PileParams) -> PileParams {
    let d = PileParams::default();
    let f = |v: f64, dv: f64, lo: f64, hi: f64| if v.is_finite() { v.clamp(lo, hi) } else { dv };
    PileParams {
        max_depth: f(p.max_depth, d.max_depth, 4.0, 400.0),
        melt_rate: f(p.melt_rate, d.melt_rate, 0.0, 60.0),
        growth: f(p.growth, d.growth, 0.0, 50.0),
        erosion: f(p.erosion, d.erosion, 0.0, 10.0),
    }
}

/// How fast snow piles up on flat ground under the given layers, px of height
/// per second (before `growth`): per layer, flakes per px² × fall speed ×
/// flake area. The flake radius scales with the cell, so the cell cancels out.
pub fn snowfall_rate(layers: &[Layer]) -> f64 {
    let r = 0.8 * RADIUS;
    let flux: f64 = layers
        .iter()
        .map(|l| l.probability * l.fall * std::f64::consts::PI * r * r)
        .sum();
    flux * PACKING
}

pub struct Heightmap {
    /// Distance between samples, px.
    pub spacing: f64,
    heights: Vec<f32>,
    drawn: Vec<f32>,
    dune: Vec<f32>,
    moved: Vec<f32>,
    capacity: Vec<f32>,
    params: PileParams,
    rng: Rng,
    edges: Edges,
    /// Columns snow can land on (true = open to the sky); empty = all open.
    mask: Vec<bool>,
    /// Slope limit between sample i and i + 1, as a share of MAX_SLOPE.
    slope: Vec<f32>,
    /// Windows port: ends (left, right) where the screen continues on another
    /// monitor. Snow blown past them is handed to that monitor's pile
    /// (`take_spill`, `receive`) instead of drifting against a wall.
    seams: [bool; 2],
    /// Snow blown out past each seam since `take_spill`.
    spill: [Spill; 2],
    /// Snow handed in at each end, used at the next step.
    inbound: [Spill; 2],
}

/// Snow blown past a seam, px², by how it travelled. Windows port
/// (2026-12-06): kept apart so the neighbour can carry on as if the two piles
/// were one, instead of heaping all of it at its end.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Spill {
    /// Rolled along the surface (step 2): lands on the neighbour's end sample.
    pub ground: f64,
    /// Lifted by the wind (step 2b): stays in the air over the neighbour.
    pub air: f64,
}

impl Spill {
    pub fn total(&self) -> f64 {
        self.ground + self.air
    }
}

impl Heightmap {
    pub fn new(width: f64, params: PileParams, mut rng: Rng, samples: usize, edges: Edges) -> Self {
        let count = samples.max(2);
        let spacing = width.max(1.0) / (count - 1) as f64;
        let phases: Vec<f64> = DUNE_WAVELENGTHS
            .iter()
            .map(|_| rng.next_f64() * std::f64::consts::TAU)
            .collect();
        let mut dune = vec![0f32; count];
        let mut peak = 0f64;
        for (i, d) in dune.iter_mut().enumerate() {
            let x = i as f64 * spacing;
            let v: f64 = DUNE_WAVELENGTHS
                .iter()
                .zip(&phases)
                .enumerate()
                .map(|(k, (w, p))| (x / w * std::f64::consts::TAU + p).sin() / (k + 1) as f64)
                .sum();
            *d = v as f32;
            peak = peak.max(v.abs());
        }
        if peak > 0.0 {
            for d in &mut dune {
                *d = (f64::from(*d) / peak) as f32;
            }
        }
        let mut m = Self {
            spacing,
            heights: vec![0.0; count],
            drawn: vec![0.0; count],
            dune,
            moved: vec![0.0; count],
            capacity: vec![0.0; count],
            params: sanitize_pile(params),
            slope: Vec::new(),
            mask: Vec::new(),
            rng,
            edges,
            seams: [false; 2],
            spill: [Spill::default(); 2],
            inbound: [Spill::default(); 2],
        };
        m.fill_capacity();
        m.slope = (0..count - 1)
            .map(|i| {
                let dune = f64::from(m.dune[i] + m.dune[i + 1]) / 2.0; // -1..1
                let jitter = m.rng.next_f64();
                let low = SLOPE_VARIATION
                    * ((1.0 - dune) / 2.0 * (1.0 - SLOPE_JITTER) + SLOPE_JITTER * jitter);
                (1.0 - low) as f32
            })
            .collect();
        m
    }

    pub fn count(&self) -> usize {
        self.heights.len()
    }

    pub fn heights(&self) -> &[f32] {
        &self.heights
    }

    pub fn max_depth(&self) -> f64 {
        self.params.max_depth
    }

    pub fn set_params(&mut self, params: PileParams) {
        self.params = sanitize_pile(params);
        let max = self.params.max_depth as f32;
        for h in &mut self.heights {
            *h = h.min(max);
        }
        self.fill_capacity();
    }

    fn fill_capacity(&mut self) {
        let max = self.params.max_depth;
        for (c, d) in self.capacity.iter_mut().zip(&self.dune) {
            *c = (max * (1.0 - CAP_VARIATION * (1.0 - f64::from(*d)) / 2.0)) as f32;
        }
    }

    /// Restores saved heights, clamped to [0, max_depth]. False, changing nothing, if the count differs.
    pub fn load(&mut self, values: &[f32]) -> bool {
        if values.len() != self.count() {
            return false;
        }
        let max = self.params.max_depth as f32;
        for (h, v) in self.heights.iter_mut().zip(values) {
            *h = if v.is_finite() {
                v.clamp(0.0, max)
            } else {
                0.0
            };
        }
        true
    }

    pub fn clear(&mut self) {
        self.heights.fill(0.0);
    }

    /// Columns snow can land on, one per sample (true = open to the sky,
    /// false = under another window: nothing lands, nothing is lifted).
    /// A slice of another length clears the mask (all open).
    pub fn set_mask(&mut self, open: &[bool]) {
        self.mask.clear();
        if open.len() == self.count() {
            self.mask.extend_from_slice(open);
        }
    }

    fn covered(&self, i: usize) -> bool {
        self.mask.get(i).is_some_and(|open| !open)
    }

    /// Marks the ends (left, right) that continue on another monitor.
    pub fn set_seams(&mut self, left: bool, right: bool) {
        self.seams = [left, right];
    }

    /// Snow blown out past the left and right seams since the last call.
    pub fn take_spill(&mut self) -> [Spill; 2] {
        std::mem::take(&mut self.spill)
    }

    /// Snow blown in from a neighbour at the left (0) or right (1) end.
    pub fn receive(&mut self, side: usize, spill: Spill) {
        if side >= 2 {
            return;
        }
        let ok = |v: f64| if v.is_finite() { v.max(0.0) } else { 0.0 };
        self.inbound[side].ground += ok(spill.ground);
        self.inbound[side].air += ok(spill.air);
    }

    /// Lays snow handed in by a neighbour: what rolled in lands on the end
    /// sample, what was still in the air thins out inwards over about
    /// INBOUND_SPREAD samples. Windows port (2026-12-06): all of it used to go
    /// down as a straight wedge cut flat at the maximum, which made a shelf
    /// and a straight slope at the seam. Both ease into the maximum
    /// (fill_towards); snow that does not fit blows away.
    fn lay_inbound(&mut self) {
        let n = self.count();
        let max = self.params.max_depth;
        let decay = (-1.0 / INBOUND_SPREAD).exp();
        // Sum of the weights over the whole pile: 1 + decay + decay² + ...
        let weights = (1.0 - decay.powi(n as i32)) / (1.0 - decay);
        for side in 0..2 {
            let Spill { ground, air } = std::mem::take(&mut self.inbound[side]);
            let end = if side == 0 { 0 } else { n - 1 };
            if ground <= 0.0 && air <= 0.0 {
                continue;
            }
            let mut add = ground / self.spacing + air / self.spacing / weights;
            for k in 0..n {
                let i = if side == 0 { k } else { n - 1 - k };
                let here = f64::from(self.heights[i]);
                self.heights[i] = fill_towards(here, add, max) as f32;
                add = if i == end {
                    air / self.spacing / weights * decay
                } else {
                    add * decay
                };
            }
        }
    }

    /// Advances by `dt` s. `rate`: snowfall, px of height per second; `wind`: px/s, + = right.
    pub fn step(&mut self, dt: f64, rate: f64, wind: f64) {
        if dt.is_nan() || dt <= 0.0 {
            return;
        }
        let n = self.count();
        let PileParams {
            max_depth,
            melt_rate,
            growth,
            ..
        } = self.params;

        // 1. Deposit, tapering to zero at the capacity.
        let amount = rate.max(0.0) * growth * dt;
        if amount > 0.0 {
            for i in 0..n {
                if self.covered(i) {
                    continue;
                }
                let jitter = JITTER * (self.rng.next_f64() * 2.0 - 1.0);
                let weight = (1.0 + DUNE_AMPLITUDE * f64::from(self.dune[i]) + jitter).max(0.0);
                let fill = f64::from(self.heights[i]) / f64::from(self.capacity[i]);
                self.heights[i] += (amount * weight * (1.0 - fill * fill).max(0.0)) as f32;
            }
        }

        // 1b. Snow blown in from the neighbouring monitors. While the wind
        // scours, what comes in upwind joins the snow it carries (step 2b),
        // as if the two piles were one; the rest is laid at its end.
        let scouring = wind.abs() > EROSION_THRESHOLD && self.params.erosion > 0.0;
        let upwind = usize::from(wind < 0.0);
        let blown_in = if scouring {
            std::mem::take(&mut self.inbound[upwind].air) / self.spacing
        } else {
            0.0
        };
        self.lay_inbound();

        // 2. Wind moves loose surface snow one sample downwind.
        let share = (WIND_TRANSPORT * wind.abs() * dt * REFERENCE_SPACING / self.spacing).min(0.5);
        if share > 0.0 {
            let dir: isize = if wind > 0.0 { 1 } else { -1 };
            let downwind = usize::from(wind > 0.0);
            let leaves = self.edges == Edges::Open || self.seams[downwind];
            for i in 0..n {
                let j = i as isize + dir;
                let inside = j >= 0 && j < n as isize;
                self.moved[i] = if inside || leaves {
                    (share * f64::from(self.heights[i]).min(LOOSE_DEPTH)) as f32
                } else {
                    0.0
                };
            }
            for i in 0..n {
                let v = self.moved[i];
                if v == 0.0 {
                    continue;
                }
                self.heights[i] -= v;
                let j = i as isize + dir;
                if j >= 0 && j < n as isize {
                    self.heights[j as usize] += v;
                } else if self.seams[downwind] {
                    self.spill[downwind].ground += f64::from(v) * self.spacing;
                }
            }
        }

        // 2b. Erosion.
        self.erode(dt, wind, blown_in);
        // 3. Slope limit.
        self.relax();
        // 4. Melt, and keep within [0, max_depth].
        let melt = (melt_rate / 60.0 * dt) as f32;
        let max = max_depth as f32;
        for h in &mut self.heights {
            *h = (*h - melt).clamp(0.0, max);
        }
    }

    /// Windows port (Nicolas, 2026-12-06: a hard drop where two monitors
    /// meet): lets snow slide across the seam between `left`'s right end and
    /// `right`'s left end, as if the two piles were one. The slope limit acts
    /// across the seam like between any two samples, then inside each pile.
    /// Mass is conserved (in px², the spacings may differ). Call after both
    /// have stepped, only when both run.
    pub fn join(left: &mut Heightmap, right: &mut Heightmap) {
        let a = left.count() - 1;
        let (sa, sb) = (left.spacing as f32, right.spacing as f32);
        let share = left.slope[a - 1].min(right.slope[0]);
        let limit = (MAX_SLOPE as f32) * (sa + sb) / 2.0 * share;
        for _ in 0..SEAM_ROUNDS {
            let d = left.heights[a] - right.heights[0];
            if d.abs() <= limit * 1.01 {
                break;
            }
            // Volume that leaves the pair exactly at the limit.
            let excess = d - limit.copysign(d);
            let volume = excess / (1.0 / sa + 1.0 / sb);
            left.heights[a] -= volume / sa;
            right.heights[0] += volume / sb;
            left.relax();
            right.relax();
        }
    }

    /// Largest change of any sample since `mark_drawn()`, px.
    pub fn max_change(&self) -> f32 {
        self.heights
            .iter()
            .zip(&self.drawn)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f32::max)
    }

    pub fn mark_drawn(&mut self) {
        self.drawn.copy_from_slice(&self.heights);
    }

    /// Total snow, px².
    pub fn total(&self) -> f64 {
        self.heights.iter().map(|&h| f64::from(h)).sum::<f64>() * self.spacing
    }

    /// Tallest sample, px.
    pub fn peak(&self) -> f32 {
        self.heights.iter().copied().fold(0.0, f32::max)
    }

    /// `carry`: snow already in the air at the upwind end, px of height.
    fn erode(&mut self, dt: f64, wind: f64, mut carry: f64) {
        let excess = wind.abs() - EROSION_THRESHOLD;
        let strength = self.params.erosion;
        if excess <= 0.0 || strength <= 0.0 {
            return;
        }
        let lift = (EROSION_RATE * excess * dt * strength).min(0.5);
        let n = self.count();
        let right = wind > 0.0;
        let spacing = self.spacing;
        let drop = SHADOW_SLOPE * spacing;
        let upwind_wall = self.edges == Edges::Walls && !self.seams[usize::from(!right)];
        let mask = &self.mask;
        let h = &mut self.heights;
        let mut shadow = f64::NEG_INFINITY;
        let mut upwind = f64::from(if right { h[0] } else { h[n - 1] });
        for k in 0..n {
            let i = if right { k } else { n - 1 - k };
            let here = f64::from(h[i]);
            if k > 0 {
                shadow = shadow.max(upwind) - drop;
            }
            let shelter = shadow - here;
            let mut v = here;
            if mask.get(i).is_some_and(|open| !open) {
                // Under another window: out of the wind, nothing lands or lifts.
            } else if shelter > 0.0 {
                let catch_share = LEE_CATCH * (shelter / SHELTER_DEPTH).min(1.0);
                let d = (carry * catch_share).min(shelter);
                v += d;
                carry -= d;
            } else {
                let rise = if k > 0 {
                    (here - upwind) / spacing
                } else {
                    0.0
                };
                let exposure = (1.0 + 2.0 * rise).clamp(0.3, 2.5);
                let edge = if upwind_wall && k < UPWIND_RAMP {
                    (k + 1) as f64 / (UPWIND_RAMP + 1) as f64
                } else {
                    1.0
                };
                let take = lift * exposure * edge * here.min(SCOUR_DEPTH);
                let settle = carry * SETTLE;
                v += settle - take;
                carry += take - settle;
            }
            upwind = here;
            h[i] = v as f32;
        }
        let downwind = usize::from(right);
        if carry > 0.0 {
            if self.seams[downwind] {
                self.spill[downwind].air += carry * spacing;
            } else if self.edges == Edges::Walls {
                self.fill_against_wall(carry, right);
            }
        }
    }

    /// Drops `amount` against the downwind wall as a drift: a rounded top at
    /// the wall, steepest a little way out, then a long tail that eases into
    /// the pile. Windows port (Nicolas, 2026-12-06): the old straight ramp at
    /// WALL_RAMP_SLOPE, cut flat at the maximum depth, read as a flat shelf
    /// and a ruler-straight 27° line. The tail decays exponentially from the
    /// wall, faster where this stretch of pile holds a steeper slope, and
    /// the top is squeezed smoothly into the maximum instead of cut.
    fn fill_against_wall(&mut self, amount: f64, right: bool) {
        let n = self.count();
        let spacing = self.spacing;
        let max = self.params.max_depth;
        let h = &mut self.heights;
        let shares = &self.slope;
        let index = |k: usize| if right { n - 1 - k } else { k };
        // Height `top` would reach at the wall without the cap; walks
        // outwards. Returns the snow it adds and the last sample it reaches.
        let fill_under = |h: &mut [f32], top: f64, apply: bool| -> (f64, usize) {
            let mut sum = 0.0;
            let mut run = 0.0;
            let mut last = 0;
            for k in 0..n {
                let i = index(k);
                if k > 0 {
                    let pair = if right { i } else { i - 1 };
                    run += spacing * f64::from(shares[pair]);
                }
                let drift = top * (-DRIFT_SLOPE * run / top).exp();
                if drift < DRIFT_TOE {
                    break;
                }
                let level = soft_cap(drift, max);
                let d = level - f64::from(h[i]);
                if d > 0.0 {
                    sum += d;
                    last = k;
                    if apply {
                        h[i] = level as f32;
                    }
                }
            }
            (sum, last)
        };
        // A drift grows no taller than DRIFT_TOP × max (before the cap);
        // snow beyond that blows away, as it did when the cap cut it off.
        let tallest = DRIFT_TOP * max;
        let reach = if fill_under(h, tallest, false).0 <= amount {
            fill_under(h, tallest, true).1
        } else {
            let (mut lo, mut hi) = (0.0, tallest);
            for _ in 0..40 {
                let mid = (lo + hi) / 2.0;
                if fill_under(h, mid, false).0 < amount {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            fill_under(h, hi, true).1
        };
        // Round off the corner where the drift meets the pile, and its top.
        let end = (reach + DRIFT_SMOOTH_MARGIN).min(n - 1);
        let (from, to) = if right {
            (n - 1 - end, n - 1)
        } else {
            (0, end)
        };
        for _ in 0..DRIFT_SMOOTH_PASSES {
            smooth(&mut self.heights[from..=to], &mut self.moved[from..=to]);
        }
    }

    fn relax(&mut self) {
        let limit = (MAX_SLOPE * self.spacing) as f32;
        let n = self.count();
        let h = &mut self.heights;
        let shares = &self.slope;
        let slide = |h: &mut [f32], a: usize, b: usize| {
            let limit = limit * shares[a.min(b)];
            let d = h[a] - h[b];
            if d > limit {
                let m = (d - limit) / 2.0;
                h[a] -= m;
                h[b] += m;
            } else if d < -limit {
                let m = (-d - limit) / 2.0;
                h[a] += m;
                h[b] -= m;
            }
        };
        for i in 0..n - 1 {
            slide(h, i, i + 1);
        }
        for i in (1..n).rev() {
            slide(h, i, i - 1);
        }
        if self.edges == Edges::Open {
            for i in [0, n - 1] {
                if h[i] > limit {
                    h[i] = limit + (h[i] - limit) / 2.0;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::snowfield::{SnowParams, build_layers};

    const STEP: f64 = 0.25;

    fn run(m: &mut Heightmap, seconds: f64, rate: f64, wind: f64) {
        let mut t = 0.0;
        while t < seconds {
            m.step(STEP, rate, wind);
            t += STEP;
        }
    }

    fn steepest(m: &Heightmap) -> f64 {
        m.heights()
            .windows(2)
            .map(|w| f64::from((w[0] - w[1]).abs()) / m.spacing)
            .fold(0.0, f64::max)
    }

    fn map(width: f64, p: PileParams, seed: u32) -> Heightmap {
        Heightmap::new(width, p, Rng::new(seed), PILE_SAMPLES, Edges::Walls)
    }

    #[test]
    fn samples_cover_the_whole_width() {
        let m = map(1920.0, PileParams::default(), 1);
        assert_eq!(m.count(), PILE_SAMPLES);
        assert!(((m.count() - 1) as f64 * m.spacing - 1920.0).abs() < 1e-9);
    }

    #[test]
    fn default_snow_grows_a_few_px_a_minute() {
        let rate = snowfall_rate(&build_layers(SnowParams::default()));
        assert!(rate * 60.0 > 4.0 && rate * 60.0 < 8.0, "{}", rate * 60.0);
        let heavy = snowfall_rate(&build_layers(SnowParams {
            density: 1.0,
            ..Default::default()
        }));
        assert!((heavy - 2.0 * rate).abs() < 1e-9);
    }

    #[test]
    fn deterministic_for_a_seed() {
        let mut a = map(800.0, PileParams::default(), 5);
        let mut b = map(800.0, PileParams::default(), 5);
        run(&mut a, 120.0, 0.1, 30.0);
        run(&mut b, 120.0, 0.1, 30.0);
        assert_eq!(a.heights(), b.heights());
    }

    #[test]
    fn grows_stays_under_max_and_keeps_slopes_natural() {
        let p = PileParams::default();
        let mut m = map(1920.0, p, 2);
        run(&mut m, 60.0, 0.1, 0.0);
        let mean = m.total() / ((m.count() - 1) as f64 * m.spacing);
        assert!(mean > 4.0 && mean < 8.0, "{mean}");
        run(&mut m, 3600.0, 0.1, 0.0);
        assert!(f64::from(m.peak()) <= p.max_depth + 1e-4);
        assert!(f64::from(m.peak()) > p.max_depth * 0.8, "{}", m.peak());
        assert!(steepest(&m) < MAX_SLOPE * 1.5, "{}", steepest(&m));
        let min = m.heights().iter().copied().fold(f32::MAX, f32::min);
        assert!(f64::from(m.peak() - min) > p.max_depth * 0.1);
    }

    #[test]
    fn wind_piles_snow_downwind_without_creating_snow() {
        let p = PileParams {
            max_depth: 400.0,
            melt_rate: 0.0,
            ..Default::default()
        };
        let mut still = map(900.0, p, 3);
        let mut windy = map(900.0, p, 3);
        run(&mut still, 300.0, 0.1, 0.0);
        run(&mut windy, 300.0, 0.1, 120.0);
        assert!((still.total() - windy.total()).abs() / still.total() < 1e-2);
        let third = windy.count() / 3;
        let avg = |m: &Heightmap, r: std::ops::Range<usize>| {
            let len = r.len() as f64;
            m.heights()[r].iter().map(|&h| f64::from(h)).sum::<f64>() / len
        };
        let left = avg(&windy, 0..third);
        let right = avg(&windy, windy.count() - third..windy.count());
        assert!(right > left * 1.2, "{left} {right}");
    }

    #[test]
    fn melts_when_snow_stops() {
        let mut m = map(
            600.0,
            PileParams {
                melt_rate: 6.0,
                ..Default::default()
            },
            4,
        );
        run(&mut m, 120.0, 0.2, 0.0);
        assert!(m.peak() > 5.0);
        run(&mut m, 1200.0, 0.0, 0.0);
        assert_eq!(m.peak(), 0.0);
    }

    #[test]
    fn open_ends_lose_snow_in_wind() {
        let p = PileParams {
            melt_rate: 0.0,
            ..Default::default()
        };
        let mut m = Heightmap::new(400.0, p, Rng::new(6), 64, Edges::Open);
        run(&mut m, 120.0, 0.2, 0.0);
        let before = m.total();
        run(&mut m, 120.0, 0.0, 150.0);
        assert!(m.total() < before * 0.95, "{} {}", m.total(), before);
    }

    #[test]
    fn load_checks_length_and_clamps() {
        let mut m = map(300.0, PileParams::default(), 7);
        assert!(!m.load(&[1.0, 2.0]));
        let mut v = vec![10.0f32; PILE_SAMPLES];
        v[0] = 1000.0;
        v[1] = f32::NAN;
        assert!(m.load(&v));
        assert_eq!(m.heights()[0], 48.0);
        assert_eq!(m.heights()[1], 0.0);
    }

    #[test]
    fn seams_pass_snow_on_instead_of_drifting_against_them() {
        let p = PileParams {
            melt_rate: 0.0,
            erosion: 3.0,
            ..Default::default()
        };
        let mut walled = map(1920.0, p, 9);
        let mut seamed = map(1920.0, p, 9);
        seamed.set_seams(false, true);
        // Snow, then a gale to the right.
        run(&mut walled, 600.0, 0.1, 0.0);
        run(&mut seamed, 600.0, 0.1, 0.0);
        run(&mut walled, 120.0, 0.0, 150.0);
        let before = seamed.total();
        run(&mut seamed, 120.0, 0.0, 150.0);
        let spill = seamed.take_spill();
        assert_eq!(spill[0].total(), 0.0);
        assert!(spill[1].air > 0.0);
        // Nothing lost: what left is what is missing.
        assert!(
            (before - seamed.total() - spill[1].total()).abs() < 1e-3 * before,
            "{before} {} {}",
            seamed.total(),
            spill[1].total()
        );
        // No ramp against the seam: the last samples stay lower than at the wall.
        let tail = |m: &Heightmap| {
            m.heights()[PILE_SAMPLES - 4..]
                .iter()
                .copied()
                .fold(0.0, f32::max)
        };
        assert!(
            tail(&seamed) < tail(&walled),
            "{} {}",
            tail(&seamed),
            tail(&walled)
        );
        // The neighbour gets it at its left end.
        let mut next = map(1920.0, p, 10);
        next.set_seams(true, false);
        // Within the depth limit near the edge.
        let handed = Spill {
            ground: spill[1].ground.min(50.0),
            air: spill[1].air.min(400.0),
        };
        next.receive(0, handed);
        next.step(STEP, 0.0, 0.0);
        assert!(
            (next.total() - handed.total()).abs() < 1e-3 * handed.total(),
            "{} {:?}",
            next.total(),
            handed
        );
        assert!(next.heights()[0] > next.heights()[PILE_SAMPLES / 2]);
    }

    #[test]
    fn eroded_slopes_are_not_ruler_straight() {
        let p = PileParams {
            melt_rate: 0.0,
            erosion: 10.0,
            ..Default::default()
        };
        let mut m = map(1920.0, p, 12);
        run(&mut m, 600.0, 0.1, 0.0);
        run(&mut m, 120.0, 0.0, 150.0);
        // Pairs at (or near) their slope limit: the limits differ along the pile.
        let steep: Vec<f64> = m
            .heights()
            .windows(2)
            .map(|w| f64::from((w[0] - w[1]).abs()) / m.spacing)
            .filter(|&s| s > 0.4 * MAX_SLOPE)
            .collect();
        assert!(steep.len() > 5, "{}", steep.len());
        let lo = steep.iter().copied().fold(f64::INFINITY, f64::min);
        let hi = steep.iter().copied().fold(0.0, f64::max);
        assert!(hi <= MAX_SLOPE + 1e-6);
        assert!(hi - lo > 0.1 * MAX_SLOPE, "{lo} {hi}");
    }

    #[test]
    fn wall_drifts_are_rounded_not_a_shelf_and_a_ramp() {
        let p = PileParams {
            max_depth: 80.0,
            melt_rate: 0.0,
            erosion: 2.0,
            ..Default::default()
        };
        let mut m = map(1920.0, p, 13);
        run(&mut m, 1200.0, 0.1, 0.0);
        let before = m.total();
        // A long gale to the left drifts snow against the left wall.
        run(&mut m, 600.0, 0.0, -150.0);
        assert!(m.total() <= before * (1.0 + 1e-3));
        let h: Vec<f64> = m.heights()[..30].iter().map(|&v| f64::from(v)).collect();
        assert!(h[0] > h[20], "{h:?}");
        // No flat shelf at the maximum.
        let at_max = h.iter().filter(|&&v| v > p.max_depth - 0.5).count();
        assert!(at_max <= 1, "{h:?}");
        // No straight ramp: the slope keeps changing down the drift.
        let straight = h
            .windows(3)
            .filter(|w| (w[0] - w[1]) > 0.5 && ((w[0] - w[1]) - (w[1] - w[2])).abs() < 0.02)
            .count();
        assert!(straight <= 2, "{h:?}");
    }

    #[test]
    fn joined_seams_have_no_hard_drop() {
        let p = PileParams {
            melt_rate: 0.0,
            ..Default::default()
        };
        let mut a = map(1920.0, p, 14);
        let mut b = Heightmap::new(1280.0, p, Rng::new(15), PILE_SAMPLES, Edges::Walls);
        a.set_seams(false, true);
        b.set_seams(true, false);
        // A deep pile meets a bare one (as after a pause).
        run(&mut a, 1200.0, 0.1, 0.0);
        let before = a.total() + b.total();
        assert!(a.heights()[PILE_SAMPLES - 1] > 20.0);
        Heightmap::join(&mut a, &mut b);
        let after = a.total() + b.total();
        assert!((after - before).abs() < 1e-3 * before, "{before} {after}");
        let drop = f64::from(a.heights()[PILE_SAMPLES - 1] - b.heights()[0]);
        let spacing = (a.spacing + b.spacing) / 2.0;
        assert!(drop <= MAX_SLOPE * spacing * 1.02, "{drop}");
        assert!(b.heights()[0] > 0.0);
    }
}
