//! What happens to the snow on a window's top edge when only one side of the
//! window moves (a resize from the left or right edge, the top edge staying
//! where it is). Port of snowdrift-gnome's src/core/sideResize.ts.
//!
//! - Shrinking: the snow over the part of the edge that is gone falls; the
//!   rest stays where it is on screen.
//! - Growing: a little of the heap at the old moving edge crumbles, then the
//!   end of the pile slumps out a little and flattens; the pile stays put.
//!
//! The falling part comes back as its own small edge, so the animation only
//! covers that part (a live resize sends many small steps).

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Edge {
    /// Left of the top edge, px.
    pub x: f64,
    pub width: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

/// Which side moved, or None if this is not a one-sided resize (moved, or both sides changed).
pub fn moved_side(from: Edge, to: Edge) -> Option<Side> {
    if to.width == from.width {
        None
    } else if to.x == from.x {
        Some(Side::Right)
    } else if to.x + to.width == from.x + from.width {
        Some(Side::Left)
    } else {
        None
    }
}

/// A fixed random value in [0, 1) per (seed, k): the `rough` function for split.
pub fn roughness(seed: u32) -> impl Fn(i64) -> f64 {
    move |x: i64| {
        let mut t = (x as i32 as u32).wrapping_mul(0x9e37_79b1) ^ seed.wrapping_mul(0x85eb_ca6b);
        t = (t ^ (t >> 15)).wrapping_mul(t | 1);
        t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 61));
        f64::from(t ^ (t >> 14)) / 4_294_967_296.0
    }
}

/// Height at x of a heightmap with `heights` spread evenly over `edge` (0 outside it).
fn sample_at(heights: &[f32], edge: Edge, x: f64) -> f64 {
    let n = heights.len();
    if n < 2 || x < edge.x || x > edge.x + edge.width {
        return 0.0;
    }
    let s = (x - edge.x) / edge.width.max(1.0) * (n - 1) as f64;
    let i0 = (s.floor() as usize).min(n - 2);
    let f = s - i0 as f64;
    f64::from(heights[i0]) * (1.0 - f) + f64::from(heights[i0 + 1]) * f
}

/// The snow a ledge had before a run of side resizes, kept so each step
/// resamples from it (no blur).
#[derive(Clone, Debug)]
pub struct SideSource {
    heights: Vec<f32>,
    edge: Edge,
    /// The side that moves in this run (set by its first step).
    side: Option<Side>,
    /// How much of `edge`, px from its fixed side, still has its snow on the window.
    keep: f64,
    /// The narrowest the window has been since the last cut, px.
    narrowest: f64,
    /// How far the end of the pile has slumped out past `keep` (widening), px; never pulled back.
    slump: f64,
    /// Some of the snow at the moving end fell in this run (the end is a cut).
    cut: bool,
}

impl SideSource {
    pub fn new(heights: &[f32], edge: Edge) -> Self {
        Self {
            heights: round_ends(heights, edge.width),
            edge,
            side: None,
            keep: edge.width,
            narrowest: edge.width,
            slump: 0.0,
            cut: false,
        }
    }

    pub fn side(&self) -> Option<Side> {
        self.side
    }
}

/// The heights as drawn: the shader rounds both ends of the snow into convex
/// quarter ellipses (xs_ledge_shaped in snow.hlsl, same numbers) over the
/// simulated ramp. Baked in, so a cut or a stretch starts from the shape on
/// screen, not from the low ramp under it.
pub fn round_ends(heights: &[f32], width: f64) -> Vec<f32> {
    let n = heights.len();
    let mut out = heights.to_vec();
    if n < 2 || width <= 0.0 {
        return out;
    }
    let top = heights.iter().fold(0f32, |a, &b| a.max(b));
    if top <= 0.0 {
        return out;
    }
    let edge = Edge { x: 0.0, width };
    let reach = (4.0 + 1.2 * (f64::from(top) + 1.0)).min(0.3 * width);
    for left in [true, false] {
        let at = |d: f64| sample_at(heights, edge, if left { d } else { width - d });
        let hr = at(reach);
        let on = (at(0.35 * reach) / (0.15 * hr + 0.01)).clamp(0.0, 1.0);
        for (i, o) in out.iter_mut().enumerate() {
            let x = i as f64 / (n - 1) as f64 * width;
            let d = if left { x } else { width - x };
            if d >= reach {
                continue;
            }
            let e = 1.0 - d / reach;
            *o = o.max((on * hr * (1.0 - e * e).max(0.0).sqrt()) as f32);
        }
    }
    out
}

pub struct SideSplit {
    /// New heights for the resized edge (`count` samples over `to`).
    pub kept: Vec<f32>,
    /// The part of the old edge whose snow falls (width 0: none).
    pub falling_edge: Edge,
    /// Its snow: `count` samples spread over `falling_edge`.
    pub falling: Vec<f32>,
}

/// The end of the snow at a cut is convex, a quarter ellipse: it reaches full
/// height ROUND_BASE + ROUND_PER_PX x height px from the cut, that length
/// varied by +-ROUND_VARY.
const ROUND_BASE: f64 = 4.0;
const ROUND_PER_PX: f64 = 1.5;
const ROUND_VARY: f64 = 0.25;
/// Lumps on the rounded end: height x (1 +- this).
const LUMP: f64 = 0.08;
/// Lumpiness wavelength, px: smooth in x, so the end does not flicker during a drag.
const NOISE_PX: f64 = 9.0;
/// Widening: the end of the pile slumps out a little towards the border that
/// moved away, stretching the last STRETCH x the width of the pile; it goes
/// out at most SLUMP x that stretch (px bounds), easing in.
const STRETCH: f64 = 0.12;
const SLUMP: f64 = 0.3;
const SLUMP_MIN_PX: f64 = 6.0;
const SLUMP_MAX_PX: f64 = 30.0;
/// Snow thinner than this, px, does not count as the pile reaching somewhere.
const BARE: f64 = 0.05;

/// Splits the snow for a one-sided resize from `from` to `to` (see
/// moved_side). `source` holds the snow from before the first step of this
/// run of resizes and is updated; every step samples from it, so a live
/// resize does not blur the pile.
/// - Shrinking: the snow past the new border falls; the rest stays where it
///   is on screen, with a convex, slightly uneven end at the cut. A pile that
///   stops short of the border is not touched until the border reaches it.
/// - Growing: `band` px of the heap at the border crumble (when the pile ran
///   up to it), then the end of the pile slumps out a little and flattens.
pub fn split(
    source: &mut SideSource,
    from: Edge,
    to: Edge,
    count: usize,
    band: f64,
    rough: &impl Fn(i64) -> f64,
) -> SideSplit {
    let side = moved_side(from, to).or(source.side).unwrap_or(Side::Right);
    source.side.get_or_insert(side);
    // u: px from the side of the window that stays put, in the old and new edge alike.
    let dir = if side == Side::Right { 1.0 } else { -1.0 };
    let fixed_x = if side == Side::Right {
        from.x
    } else {
        from.x + from.width
    };
    let to_x = |u: f64| fixed_x + dir * u;
    let to_u = |x: f64| (x - fixed_x) * dir;
    let raw = |s: &SideSource, u: f64| {
        if u < 0.0 || u > s.keep {
            0.0
        } else {
            sample_at(&s.heights, s.edge, to_x(u))
        }
    };
    // Whether the snow runs on to the end of what is still kept.
    let reaches = |s: &SideSource| {
        let gap = s.edge.width / (s.heights.len().max(2) - 1) as f64;
        raw(s, (s.keep - gap - 1.0).max(0.0)) > BARE || raw(s, s.keep) > BARE
    };
    // The pile as it lies: `raw`, its last STRETCH stretched out by the slump.
    let lying = |s: &SideSource, u: f64| {
        let (keep, slump) = (s.keep, s.slump);
        let z = (keep - STRETCH * s.edge.width).max(0.0);
        let ls = keep - z;
        let ln = ls + slump;
        let q = if ln > 0.0 { ls / ln } else { 1.0 };
        let p = (2.0 / q.max(1e-3)).max(2.0);
        let k = (q * (p + 1.0) - 1.0) / p;
        if u < 0.0 || u > keep + slump {
            return 0.0;
        }
        if slump <= 0.0 || u <= z || ln <= 0.0 {
            return raw(s, u.min(keep));
        }
        // ds/du is 1 where the stretch starts and eases down: no crease.
        let t = ((u - z) / ln).min(1.0);
        let eased = k * t + (1.0 - k) * (1.0 - (1.0 - t).powf(p + 1.0)) / (p + 1.0);
        raw(s, keep.min(z + ln * eased))
    };

    let noise = |x: f64, salt: i64| {
        let v = x / NOISE_PX;
        let i = v.floor();
        let f = v - i;
        let t = f * f * (3.0 - 2.0 * f);
        let i = i as i64;
        rough(i + salt) * (1.0 - t) + rough(i + 1 + salt) * t
    };
    // The snow as drawn: `lying`, with a convex, lumpy end where it was cut.
    let shaped = |s: &SideSource, u: f64| {
        let end = s.keep + s.slump;
        if u < 0.0 || u > end + 1e-6 {
            return 0.0;
        }
        let mut h = lying(s, u);
        if (s.cut || s.slump > 0.0) && s.keep > 0.0 && reaches(s) {
            // The rounded end: its lumps are fixed relative to it as it slumps.
            let nx = to_x(u - s.slump);
            let d = end - u;
            let reach = (ROUND_BASE + ROUND_PER_PX * h)
                * (1.0 + ROUND_VARY * (2.0 * noise(nx, 7919) - 1.0));
            if d < reach {
                let e = 1.0 - d / reach;
                h *=
                    (1.0 - e * e).max(0.0).sqrt() * (1.0 + LUMP * (2.0 * noise(nx, 104_729) - 1.0));
            }
        }
        h
    };

    // What falls now, as a range of u: the cut runs from fall_lo to fall_hi;
    // a shrink also takes the snow its new rounded end gives up, from draw_lo.
    let (mut fall_lo, mut fall_hi, mut draw_lo) = (0.0, 0.0, 0.0);
    let shrink = to.width < from.width;
    if shrink {
        let end = source.keep + source.slump;
        if end > to.width {
            fall_lo = to.width;
            fall_hi = end;
            let top = source.heights.iter().fold(0f32, |a, &b| a.max(b));
            let inward = (ROUND_BASE + ROUND_PER_PX * f64::from(top)) * (1.0 + ROUND_VARY);
            draw_lo = (to.width - inward).max(0.0);
        }
    } else if source.slump <= 0.0 && source.keep >= from.width - 1.0 && reaches(source) {
        fall_lo = (source.keep - band).max(0.0);
        fall_hi = source.keep;
        draw_lo = fall_lo;
    }
    let falling_edge = Edge {
        x: if dir > 0.0 {
            to_x(draw_lo)
        } else {
            to_x(fall_hi)
        },
        width: fall_hi - draw_lo,
    };
    let fall_step = falling_edge.width / (count.max(2) - 1) as f64;
    let fall_u: Vec<f64> = (0..count)
        .map(|i| to_u(falling_edge.x + i as f64 * fall_step))
        .collect();
    let mut falling: Vec<f32> = fall_u
        .iter()
        .map(|&u| if shrink { shaped(source, u) } else { lying(source, u) } as f32)
        .collect();
    if fall_hi > fall_lo {
        if source.slump > 0.0 {
            // Cut into a slumped end: what lies becomes the new source.
            let n = source.heights.len();
            let edge = Edge {
                x: to_x(0.0).min(to_x(fall_lo)),
                width: fall_lo,
            };
            let heights: Vec<f32> = (0..n)
                .map(|j| {
                    let x = edge.x + j as f64 / (n.max(2) - 1) as f64 * edge.width;
                    lying(source, to_u(x)) as f32
                })
                .collect();
            source.heights = heights;
            source.edge = edge;
            source.slump = 0.0;
        }
        source.keep = fall_lo;
        source.cut = true;
        source.narrowest = from.width.min(to.width);
    }
    source.narrowest = source.narrowest.min(to.width);

    // Widening: the end slumps out a little (never back in: shrinking makes it fall).
    let attached = source.keep > 0.0 && reaches(source);
    if attached && to.width > source.narrowest {
        let cap = (SLUMP * STRETCH * source.edge.width).clamp(SLUMP_MIN_PX, SLUMP_MAX_PX);
        let extra = to.width - source.narrowest;
        let slump = cap * (1.0 - (-extra / cap).exp());
        if slump > source.slump {
            source.slump = slump;
        }
    }

    if shrink {
        // Inside the window only what the new end lost falls: the snow drops
        // from under the rounded end, not from the border.
        for (f, &u) in falling.iter_mut().zip(&fall_u) {
            *f = (f64::from(*f) - shaped(source, u)).max(0.0) as f32;
        }
    }
    let new_step = to.width / (count.max(2) - 1) as f64;
    let kept = (0..count)
        .map(|i| shaped(source, to_u(to.x + i as f64 * new_step)) as f32)
        .collect();
    SideSplit {
        kept,
        falling_edge,
        falling,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn half(_: i64) -> f64 {
        0.5
    }

    fn edge(x: f64, width: f64) -> Edge {
        Edge { x, width }
    }

    fn close(a: f32, b: f64, msg: &str) {
        assert!((f64::from(a) - b).abs() < 1e-3, "{msg}: {a} != {b}");
    }

    fn lerp_at(h: &[f32], s: f64) -> f64 {
        let i0 = s.floor() as usize;
        let f = s - i0 as f64;
        f64::from(h[i0]) * (1.0 - f) + f64::from(h[i0 + 1]) * f
    }

    #[test]
    fn moved_side_tells_one_sided_resizes_from_moves() {
        assert_eq!(
            moved_side(edge(100.0, 600.0), edge(100.0, 400.0)),
            Some(Side::Right)
        );
        assert_eq!(
            moved_side(edge(100.0, 600.0), edge(300.0, 400.0)),
            Some(Side::Left)
        );
        assert_eq!(moved_side(edge(100.0, 600.0), edge(150.0, 600.0)), None);
        assert_eq!(moved_side(edge(100.0, 600.0), edge(150.0, 500.0)), None);
    }

    #[test]
    fn shrinking_from_the_right_drops_the_cut_part() {
        let h: Vec<f32> = (0..61).map(|i| i as f32).collect();
        let from = edge(100.0, 600.0);
        let mut src = SideSource::new(&h, from);
        let s = split(&mut src, from, edge(100.0, 300.0), 31, 12.0, &half);
        let fe = s.falling_edge;
        assert!(fe.x < 390.0, "starts inside the window: {fe:?}");
        assert!(
            (fe.x + fe.width - 700.0).abs() < 1e-6,
            "ends at the old border"
        );
        let step = fe.width / 30.0;
        for (i, &v) in s.falling.iter().enumerate() {
            let x = fe.x + i as f64 * step;
            if x >= 400.0 {
                close(v, (x - 100.0) / 10.0, "the cut part falls whole");
            } else if x < 300.0 {
                assert_eq!(v, 0.0, "deep inside nothing falls");
            }
        }
        let inside = |i: usize| fe.x + i as f64 * step < 400.0;
        assert!(
            (0..31).any(|i| inside(i) && s.falling[i] > 5.0),
            "the rounded end gives up snow: {:?}",
            s.falling
        );
        for (i, &h) in s.kept.iter().enumerate().take(21).skip(8) {
            close(h, i as f64, "kept");
        }
        assert!(s.kept[30] < 15.0, "the cut end is low");
        assert!(s.kept[29] < 29.0, "and slopes up from it");
    }

    #[test]
    fn shrinking_from_the_left_keeps_the_right_part() {
        let from = edge(100.0, 600.0);
        let mut src = SideSource::new(&[5.0; 61], from);
        let s = split(&mut src, from, edge(400.0, 300.0), 31, 12.0, &half);
        let fe = s.falling_edge;
        assert_eq!(fe.x, 100.0);
        assert!(fe.width > 310.0, "reaches in past the cut: {fe:?}");
        let step = fe.width / 30.0;
        for (i, &v) in s.falling.iter().enumerate() {
            if fe.x + i as f64 * step <= 400.0 {
                close(v, 5.0, "the cut part falls whole");
            }
        }
        assert!(s.falling[30] < 5.0, "inside, only what the end lost");
        assert_eq!(s.kept[30], 5.0);
        assert!(s.kept[0] < 3.0);
    }

    #[test]
    fn growing_crumbles_a_band_and_keeps_the_rest() {
        let h: Vec<f32> = (0..61).map(|i| 5.0 + (i % 3) as f32).collect();
        let from = edge(100.0, 600.0);
        let mut src = SideSource::new(&h, from);
        let s = split(&mut src, from, edge(100.0, 900.0), 91, 12.0, &half);
        assert_eq!(s.falling_edge, edge(688.0, 12.0));
        for (k, v) in s.kept.iter().zip(&h).take(41).skip(2) {
            close(*k, f64::from(*v), "kept");
        }
        assert!(s.kept[60] > 0.5, "slumped out to x 700: {}", s.kept[60]);
        assert_eq!(s.kept[64], 0.0);
        assert_eq!(s.kept[90], 0.0);
    }

    #[test]
    fn a_live_resize_resamples_from_the_source() {
        let h: Vec<f32> = (0..64)
            .map(|i| if i % 2 == 1 { 10.0 } else { 2.0 })
            .collect();
        let mut e = edge(0.0, 630.0);
        let mut src = SideSource::new(&h, e);
        let mut last = Vec::new();
        for w in (640..=900).step_by(20) {
            let to = edge(0.0, f64::from(w));
            last = split(&mut src, e, to, 64, 12.0, &half).kept;
            e = to;
        }
        let step = 900.0 / 63.0;
        for (i, &v) in last.iter().enumerate().take(25) {
            close(v, lerp_at(&h, i as f64 * step / 10.0), "sample");
        }
        let again = split(&mut src, e, edge(0.0, 920.0), 64, 12.0, &half);
        assert_eq!(again.falling_edge.width, 0.0);
    }

    #[test]
    fn cut_ends_are_convex() {
        let from = edge(0.0, 630.0);
        let mut src = SideSource::new(&[10.0; 64], from);
        let s = split(&mut src, from, edge(0.0, 300.0), 64, 12.0, &half);
        let step = 300.0 / 63.0;
        for (i, &v) in s.kept.iter().enumerate() {
            let d = 300.0 - i as f64 * step;
            if d >= 19.0 || d <= 0.0 {
                continue;
            }
            assert!(
                f64::from(v) >= 10.0 * d / 19.0 - 1e-3,
                "convex at {d:.1}: {v}"
            );
        }
    }

    #[test]
    fn widening_slumps_the_end_and_shrinking_back_drops_it() {
        let h: Vec<f32> = (0..64).map(|i| 10.0 + 3.0 * (i as f32).sin()).collect();
        let from = edge(0.0, 630.0);
        let mut src = SideSource::new(&h, from);
        let mut e = from;
        let mut g = split(&mut src, e, e, 64, 12.0, &half);
        for w in (640..=830).step_by(10) {
            let to = edge(0.0, f64::from(w));
            g = split(&mut src, e, to, 64, 12.0, &half);
            e = to;
        }
        let step = 830.0 / 63.0;
        let mut i = 0;
        while (i as f64) * step < 540.0 {
            close(g.kept[i], lerp_at(&h, i as f64 * step / 10.0), "unchanged");
            i += 1;
        }
        assert!(
            g.kept[(625.0 / step) as usize] > 0.5,
            "snow out past the cut"
        );
        for (i, &h) in (g.kept.iter().enumerate()).skip((642.0 / step).ceil() as usize) {
            assert_eq!(h, 0.0, "bare at {i}");
        }
        for i in (540.0 / step).ceil() as usize..(620.0 / step) as usize {
            assert!((g.kept[i + 1] - g.kept[i]).abs() < 3.5, "smooth at {i}");
        }
        let back = split(&mut src, e, edge(0.0, 600.0), 64, 12.0, &half);
        let fe = back.falling_edge;
        assert!(fe.x < 590.0 && fe.x > 540.0, "starts inside: {fe:?}");
        let w = fe.x + fe.width - 600.0;
        assert!(w > 25.0 && w < 45.0, "falls {w} past the border");
        assert!(back.falling.iter().any(|&v| v > 1.0), "with snow in it");
        let bs = 600.0 / 63.0;
        let mut i = 0;
        while (i as f64) * bs < 540.0 {
            close(back.kept[i], lerp_at(&h, i as f64 * bs / 10.0), "still");
            i += 1;
        }
    }

    #[test]
    fn a_pile_short_of_the_border_is_left_alone() {
        let h: Vec<f32> = (0..64).map(|i| if i < 50 { 8.0 } else { 0.0 }).collect();
        let from = edge(0.0, 630.0);
        let mut src = SideSource::new(&h, from);
        let s = split(&mut src, from, edge(0.0, 560.0), 64, 12.0, &half);
        let g = split(
            &mut src,
            edge(0.0, 560.0),
            edge(0.0, 700.0),
            64,
            12.0,
            &half,
        );
        assert!(s.falling.iter().all(|&v| v == 0.0), "nothing falls");
        let step = 560.0 / 63.0;
        let mut i = 0;
        while (i as f64) * step < 480.0 {
            close(s.kept[i], 8.0, "shrink keeps");
            i += 1;
        }
        let gs = 700.0 / 63.0;
        let mut i = 0;
        while (i as f64) * gs < 480.0 {
            close(g.kept[i], 8.0, "grow keeps");
            i += 1;
        }
        assert_eq!(
            g.kept[(510.0 / gs).ceil() as usize],
            0.0,
            "and does not stretch it"
        );
    }

    #[test]
    fn round_ends_raises_a_low_ramp_and_leaves_a_bare_end() {
        let ramp: Vec<f32> = (0..61).map(|i| (5.0 * i as f32).min(10.0)).collect();
        let r = round_ends(&ramp, 600.0);
        assert!(r[1] > 5.0, "raised near the end: {}", r[1]);
        assert_eq!(r[30], 10.0);
        let bare: Vec<f32> = (0..61).map(|i| if i < 6 { 0.0 } else { 10.0 }).collect();
        assert_eq!(round_ends(&bare, 600.0), bare);
    }
}
