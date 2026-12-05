//! The window being dragged, and the area it may be shown in while the
//! overlay's frame is on screen.
//!
//! The overlay draws from the last window scan, and Windows shows a dragged
//! window ahead of the overlay's frame: recordings on the test PC showed the
//! snow on the window below reaching ~10 px into the dragged window's leading
//! edge at 150-300 px/s, about 40-70 ms of lag (never behind it). So, as an
//! occluder, the dragged window covers where it was scanned and where it is
//! about to be, LEAD s ahead at its current speed, plus MARGIN px. (0.5.2
//! also covered the last 0.1 s of its path: that hid a wide band of snow
//! behind it. GNOME has no such lag: the shell draws the snow with the windows.)

use super::spans::Rect;

/// How far ahead to cover, s: about two frames at 30 fps.
pub const LEAD: f64 = 0.06;
/// Extra px around a dragged window.
const MARGIN: i32 = 3;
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
}

impl Drag {
    pub fn new(id: u64, rect: Rect, now: f64) -> Self {
        Self {
            id,
            rect,
            time: now,
            v: [0.0, 0.0],
        }
    }

    /// The window was seen at `rect` at `now` (s).
    pub fn seen(&mut self, rect: Rect, now: f64) {
        if rect == self.rect {
            return;
        }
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

    /// Everywhere it may be shown at `now`: where it was scanned and LEAD s
    /// ahead, MARGIN px around.
    pub fn cover(&self, now: f64) -> Rect {
        let mut r = Rect {
            x: self.rect.x - MARGIN,
            y: self.rect.y - MARGIN,
            width: self.rect.width + 2 * MARGIN,
            height: self.rect.height + 2 * MARGIN,
        };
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

    fn grown(r: Rect) -> Rect {
        Rect {
            x: r.x - MARGIN,
            y: r.y - MARGIN,
            width: r.width + 2 * MARGIN,
            height: r.height + 2 * MARGIN,
        }
    }

    #[test]
    fn covers_ahead_of_a_drag_not_behind() {
        let mut d = Drag::new(1, at(0, 0), 0.0);
        for i in 1..=10 {
            d.seen(at(i * 10, 0), f64::from(i) / 60.0);
        }
        let c = d.cover(10.0 / 60.0 + 0.005);
        // Ahead: 600 px/s x 60 ms = 36 px past x 100.
        assert!((c.right() - (500 + 36 + MARGIN)).abs() <= 1, "{c:?}");
        // Behind: only the margin.
        assert_eq!(c.x, 100 - MARGIN);
        assert_eq!((c.y, c.height), (-MARGIN, 300 + 2 * MARGIN));
    }

    #[test]
    fn a_still_window_covers_only_itself() {
        let mut d = Drag::new(1, at(0, 0), 0.0);
        d.seen(at(10, 0), 1.0 / 60.0);
        d.seen(at(20, 0), 2.0 / 60.0);
        assert_eq!(d.cover(1.0), grown(at(20, 0)));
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
        assert_eq!(d.cover(1.0), grown(r));
    }

    #[test]
    fn lead_is_bounded() {
        let mut d = Drag::new(1, at(0, 0), 0.0);
        d.seen(at(5000, 0), 0.01);
        d.seen(at(10000, 0), 0.02);
        assert_eq!(
            d.cover(0.02).right(),
            10000 + 400 + MAX_LEAD_PX as i32 + MARGIN
        );
    }
}
