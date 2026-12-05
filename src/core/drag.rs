//! The window being dragged, and the area it may be shown in while the
//! overlay's frame is on screen.
//!
//! The overlay draws from the last window scan, and Windows shows a dragged
//! window at a slightly different moment than the overlay's frame (ahead or
//! behind it, depending on the app and DWM). Left alone, snow on the window
//! below shows over the dragged window's edges for a moment. So, as an
//! occluder, the dragged window covers everywhere it was in the last TRAIL s
//! and where it is about to be, LEAD s ahead at its current speed. Hiding a
//! little too much snow next to a moving window is not noticeable; snow over
//! it is. (GNOME has no such lag: the shell draws the snow with the windows.)

use super::spans::Rect;

/// How far ahead to cover, s: about two frames at 30 fps.
pub const LEAD: f64 = 0.06;
/// How far back to cover, s.
pub const TRAIL: f64 = 0.1;
/// No move for this long, s: the window is held still.
const STILL: f64 = 0.08;
/// Furthest it is covered ahead, px.
const MAX_LEAD_PX: f64 = 160.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Drag {
    pub id: u64,
    rect: Rect,
    time: f64,
    /// Smoothed velocity, px/s.
    v: [f64; 2],
    /// Where it was lately, oldest first, with when it left there.
    trail: Vec<(f64, Rect)>,
}

impl Drag {
    pub fn new(id: u64, rect: Rect, now: f64) -> Self {
        Self {
            id,
            rect,
            time: now,
            v: [0.0, 0.0],
            trail: Vec::new(),
        }
    }

    /// The window was seen at `rect` at `now` (s).
    pub fn seen(&mut self, rect: Rect, now: f64) {
        if rect == self.rect {
            return;
        }
        self.trail.retain(|(t, _)| now - t < TRAIL);
        self.trail.push((now, self.rect));
        let resized = rect.width != self.rect.width || rect.height != self.rect.height;
        let dt = now - self.time;
        let inst = if !resized && dt > 0.001 && dt < STILL {
            [
                f64::from(rect.x - self.rect.x) / dt,
                f64::from(rect.y - self.rect.y) / dt,
            ]
        } else {
            [0.0, 0.0]
        };
        // Light smoothing: scans come once a frame, mouse moves are uneven.
        self.v = if resized || dt >= STILL {
            inst
        } else {
            [0.5 * (self.v[0] + inst[0]), 0.5 * (self.v[1] + inst[1])]
        };
        self.rect = rect;
        self.time = now;
    }

    /// Everywhere it may be shown at `now`: its last TRAIL s, where it was
    /// scanned, and LEAD s ahead.
    pub fn cover(&self, now: f64) -> Rect {
        let mut r = self.rect;
        if now - self.time < STILL {
            let d = |v: f64| (v * LEAD).clamp(-MAX_LEAD_PX, MAX_LEAD_PX).round() as i32;
            r = union(
                r,
                Rect {
                    x: r.x + d(self.v[0]),
                    y: r.y + d(self.v[1]),
                    ..r
                },
            );
        }
        for (t, old) in &self.trail {
            if now - t < TRAIL {
                r = union(r, *old);
            }
        }
        r
    }
}

pub fn union(a: Rect, b: Rect) -> Rect {
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    Rect {
        x,
        y,
        width: a.right().max(b.right()) - x,
        height: a.bottom().max(b.bottom()) - y,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: i32, y: i32) -> Rect {
        Rect {
            x,
            y,
            width: 400,
            height: 300,
        }
    }

    #[test]
    fn covers_behind_and_ahead_of_a_drag() {
        let mut d = Drag::new(1, at(0, 0), 0.0);
        for i in 1..=10 {
            d.seen(at(i * 10, 0), f64::from(i) / 60.0);
        }
        let c = d.cover(10.0 / 60.0 + 0.005);
        // Ahead: 600 px/s x 60 ms = 36 px past x 100.
        assert!((c.right() - (500 + 36)).abs() <= 1, "{c:?}");
        // Behind: where it was 0.1 s ago (x 40 at 4/60 s).
        assert!(c.x <= 50 && c.x >= 30, "{c:?}");
        assert_eq!((c.y, c.height), (0, 300));
    }

    #[test]
    fn a_still_window_covers_only_itself() {
        let mut d = Drag::new(1, at(0, 0), 0.0);
        d.seen(at(10, 0), 1.0 / 60.0);
        d.seen(at(20, 0), 2.0 / 60.0);
        assert_eq!(d.cover(1.0), at(20, 0));
    }

    #[test]
    fn a_resize_gets_no_lead() {
        let mut d = Drag::new(1, at(0, 0), 0.0);
        let r = Rect {
            x: 10,
            y: 0,
            width: 390,
            height: 300,
        };
        d.seen(r, 1.0 / 60.0);
        assert_eq!(d.cover(1.0), r);
    }

    #[test]
    fn lead_is_bounded() {
        let mut d = Drag::new(1, at(0, 0), 0.0);
        d.seen(at(5000, 0), 0.01);
        d.seen(at(10000, 0), 0.02);
        assert_eq!(d.cover(0.02).right(), 10000 + 400 + MAX_LEAD_PX as i32);
    }
}
