//! Snow crumbling off a window that moved, was resized, minimised or closed.
//! Port of the timing and geometry part of snowdrift-gnome's
//! src/shell/windowPiles.ts (fall, tickFalls, measurePush, frameFall) and
//! its LEDGE_FALL constants (src/core/shaderSource.ts).
//!
//! The CPU keeps a frozen copy of the snow that let go and its age; the
//! shader (xs_falls in snow.hlsl) breaks it into clumps that drop with
//! gravity, wind and the window's push, all a closed-form function of the
//! age. So a fall costs one small upload per frame for FALL_SECONDS.

use super::spans::Rect;

/// Whole animation, s: the last clumps are gone by then.
pub const FALL_SECONDS: f64 = 1.6;
/// Room for drifting clumps on each side of the strip, px.
pub const FALL_MARGIN: f64 = 24.0;
/// Fall zone under the strip, px: clumps fade out before its bottom.
pub const FALL_DISTANCE: f64 = 200.0;
/// Snow cells per column (loop bound in the shader); cells are at least 3 px.
pub const FALL_ROWS: usize = 8;
/// px/s².
pub const FALL_GRAVITY: f64 = 200.0;
/// s: how fast the air takes the window's sideways momentum away from the snow.
pub const PUSH_TAU: f64 = 0.8;
/// Window velocity given to the snow is clamped to this, px/s, sideways and down...
pub const MAX_PUSH: f64 = 100.0;
/// ... and up.
pub const MAX_PUSH_UP: f64 = 80.0;
/// s: the window's velocity is measured on the first frame at least this long after the snow let go.
pub const PUSH_SAMPLE: f64 = 0.02;
/// Growing a window from one side crumbles this much of the heap at the old edge, px.
pub const SIDE_CRUMBLE_PX: f64 = 14.0;

/// Snow that just let go of a window (from Ledges::update).
#[derive(Clone, Debug, PartialEq)]
pub struct FallStart {
    /// The window it fell from.
    pub id: u64,
    /// The snow's strip: x and width of the part that fell, y the window's
    /// top edge it lay on, physical px.
    pub rect: Rect,
    /// Its heights, logical px, LEDGE_SAMPLES spread over `rect`.
    pub heights: Vec<f32>,
    /// Tallest height + 1 px.
    pub top: f32,
    /// How long cells hold on before letting go, x the usual: 1 for a whole
    /// ledge, 0 for the cut-off part of a side resize (it lets go at once).
    pub hold: f32,
    /// Physical px per logical px where it fell.
    pub scale: f32,
    /// Where the window went (its frame's top left, physical px), to measure
    /// the push from; None when it went nowhere (minimised, closed, resized).
    pub moved_to: Option<(i32, i32)>,
}

/// A fall in progress.
#[derive(Clone, Debug)]
pub struct Fall {
    pub start: FallStart,
    /// When it let go, s (the app's clock).
    pub time: f64,
    /// Wind when it let go, logical px/s.
    pub wind: f32,
    /// The window's velocity as the snow let go, logical px/s, y down (measured once).
    pub push: [f32; 2],
    /// A different random pattern for every fall (a live resize sends many side by side).
    pub seed: f32,
    /// Windows that were above it, top first (they hide its snow).
    pub above: Vec<u64>,
}

impl Fall {
    pub fn age(&self, now: f64) -> f64 {
        now - self.time
    }

    pub fn done(&self, now: f64) -> bool {
        self.age(now) >= FALL_SECONDS
    }

    /// The window's speed from where it went at the let-go to `pos` now, once
    /// PUSH_SAMPLE s have passed (true when measured: no need to ask again).
    pub fn measure_push(&mut self, now: f64, pos: Option<(i32, i32)>) -> bool {
        let Some(from) = self.start.moved_to else {
            return true;
        };
        let age = self.age(now);
        if age < PUSH_SAMPLE {
            return false;
        }
        self.start.moved_to = None;
        let Some(pos) = pos else {
            return true;
        };
        let s = f64::from(self.start.scale.max(0.1));
        let v = |d: i32| f64::from(d) / s / age;
        let vx = v(pos.0 - from.0).clamp(-MAX_PUSH, MAX_PUSH);
        let vy = v(pos.1 - from.1).clamp(-MAX_PUSH_UP, MAX_PUSH);
        self.push = [vx as f32, vy as f32];
        true
    }

    /// Where its clumps can be, logical px relative to the strip's left end on
    /// the window's old top edge: (left, top, right, bottom), y down. Room for
    /// the wind and the push on each side, for snow thrown up, and a longer
    /// fall zone when it is thrown down.
    pub fn bounds(&self) -> [f32; 4] {
        let [vx, vy] = self.push.map(f64::from);
        let width = f64::from(self.start.rect.width) / f64::from(self.start.scale.max(0.1));
        let reach = f64::from(self.wind).abs() * FALL_SECONDS + vx.abs() * PUSH_TAU;
        let margin = FALL_MARGIN + reach.ceil();
        // Highest rise: v² / 2g at the lightest clumps' gravity (0.5x).
        let head = if vy < 0.0 {
            (vy * vy / FALL_GRAVITY).ceil()
        } else {
            0.0
        };
        let top = f64::from(self.start.top) + head;
        [
            -margin as f32,
            -top as f32,
            (width + margin) as f32,
            self.zone(),
        ]
    }

    /// Depth of the fall zone under the edge, logical px.
    pub fn zone(&self) -> f32 {
        (FALL_DISTANCE + (f64::from(self.push[1]).max(0.0) * 0.5).ceil()) as f32
    }
}

/// Clumps from many falls at once on one monitor, the most the shader takes.
pub const MAX_FALLS: usize = 32;
/// A side fall this soon after the last one of the same window, s, joins it.
pub const MERGE_SECONDS: f64 = 0.05;

impl Fall {
    /// Takes in `next`, a side-resize fall of the same window that touches
    /// this one (a live resize sends one every frame: joined, there are fewer
    /// for the shader to look at). Its clumps start up to MERGE_SECONDS early,
    /// a few px of difference. False, changing nothing, if it does not fit.
    pub fn merge(&mut self, next: &FallStart, now: f64) -> bool {
        let a = &self.start;
        let fits = a.id == next.id
            && a.hold == 0.0
            && next.hold == 0.0
            && a.rect.y == next.rect.y
            && a.scale == next.scale
            && now - self.time < MERGE_SECONDS
            && next.rect.x <= a.rect.right()
            && a.rect.x <= next.rect.right();
        if !fits {
            return false;
        }
        let x = a.rect.x.min(next.rect.x);
        let right = a.rect.right().max(next.rect.right());
        let n = a.heights.len().max(2);
        let sample = |f: &FallStart, px: f64| -> Option<f32> {
            let (l, w) = (f64::from(f.rect.x), f64::from(f.rect.width.max(1)));
            if px < l || px > l + w {
                return None;
            }
            let m = f.heights.len();
            if m < 2 {
                return None;
            }
            let s = (px - l) / w * (m - 1) as f64;
            let i0 = (s.floor() as usize).min(m - 2);
            let t = (s - i0 as f64) as f32;
            Some(f.heights[i0] * (1.0 - t) + f.heights[i0 + 1] * t)
        };
        let heights: Vec<f32> = (0..n)
            .map(|i| {
                let px = f64::from(x) + i as f64 / (n - 1) as f64 * f64::from(right - x);
                let (p, q) = (sample(a, px), sample(next, px));
                p.unwrap_or(0.0).max(q.unwrap_or(0.0))
            })
            .collect();
        let start = &mut self.start;
        start.top = start.top.max(next.top);
        start.rect.x = x;
        start.rect.width = right - x;
        start.heights = heights;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fall(moved_to: Option<(i32, i32)>) -> Fall {
        Fall {
            start: FallStart {
                id: 1,
                rect: Rect {
                    x: 100,
                    y: 300,
                    width: 400,
                    height: 0,
                },
                heights: vec![5.0; 64],
                top: 6.0,
                hold: 1.0,
                scale: 1.0,
                moved_to,
            },
            time: 10.0,
            wind: 0.0,
            push: [0.0, 0.0],
            seed: 3.0,
            above: Vec::new(),
        }
    }

    #[test]
    fn push_is_measured_once_after_the_sample_time() {
        let mut f = fall(Some((100, 300)));
        assert!(!f.measure_push(10.01, Some((101, 300))));
        assert!(f.measure_push(10.05, Some((103, 299))));
        assert!((f.push[0] - 60.0).abs() < 1e-3, "{:?}", f.push);
        assert!((f.push[1] + 20.0).abs() < 1e-3, "{:?}", f.push);
        // Already measured.
        assert!(f.measure_push(10.1, Some((500, 300))));
        assert!((f.push[0] - 60.0).abs() < 1e-3);
    }

    #[test]
    fn push_is_clamped_and_absent_without_a_move() {
        let mut f = fall(Some((0, 0)));
        f.measure_push(10.1, Some((1000, -1000)));
        assert_eq!(f.push, [MAX_PUSH as f32, -MAX_PUSH_UP as f32]);
        let mut g = fall(None);
        assert!(g.measure_push(10.1, Some((1000, 0))));
        assert_eq!(g.push, [0.0, 0.0]);
    }

    #[test]
    fn bounds_grow_with_wind_and_push() {
        let mut f = fall(None);
        let still = f.bounds();
        assert_eq!(still, [-24.0, -6.0, 424.0, 200.0]);
        f.wind = 50.0;
        f.push = [-100.0, -80.0];
        let b = f.bounds();
        assert!(b[0] < -24.0 - 80.0 - 80.0 + 1.0, "{b:?}");
        assert!(b[1] <= -6.0 - 32.0, "{b:?}");
        f.push = [0.0, 100.0];
        assert_eq!(f.bounds()[3], 250.0);
    }

    #[test]
    fn side_falls_of_a_live_resize_join() {
        let side = |x: i32, h: f32| FallStart {
            id: 1,
            rect: Rect {
                x,
                y: 300,
                width: 10,
                height: 0,
            },
            heights: vec![h; 64],
            top: h + 1.0,
            hold: 0.0,
            scale: 1.0,
            moved_to: None,
        };
        let mut f = fall(None);
        f.start = side(490, 5.0);
        assert!(f.merge(&side(480, 7.0), 10.02));
        assert_eq!((f.start.rect.x, f.start.rect.width), (480, 20));
        assert_eq!(f.start.top, 8.0);
        assert_eq!(f.start.heights[0], 7.0);
        assert_eq!(f.start.heights[63], 5.0);
        // Too late, not touching, or a whole-ledge fall: no.
        assert!(!f.merge(&side(470, 7.0), 10.2));
        assert!(!f.merge(&side(400, 7.0), 10.02));
        let mut g = fall(None);
        assert!(!g.merge(&side(500, 7.0), 10.02));
    }

    #[test]
    fn falls_end_after_their_time() {
        let f = fall(None);
        assert!(!f.done(11.0));
        assert!(f.done(10.0 + FALL_SECONDS + 1e-9));
    }
}
