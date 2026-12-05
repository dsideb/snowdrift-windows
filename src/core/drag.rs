//! The window being dragged, and where it will be when the frame being drawn
//! reaches the screen.
//!
//! Windows moves a dragged window on screen at once, while the overlay draws
//! from the last window scan and its frame shows a frame or two later. Left
//! alone, snow on the window below shows over the dragged window's leading
//! edge, and snow riding on it trails behind. So the dragged window's speed
//! is measured from the scans and its position extrapolated by LEAD s.
//! (GNOME has no such lag: the shell draws the snow with the windows.)

/// How far ahead to place the dragged window, s: about two frames at 60 Hz
/// (the overlay draws at full rate while a window is dragged).
pub const LEAD: f64 = 0.035;
/// No move for this long, s: the window is held still.
const STILL: f64 = 0.08;
/// Furthest it is placed ahead, px.
const MAX_LEAD_PX: f64 = 160.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Drag {
    pub id: u64,
    pos: (i32, i32),
    size: (i32, i32),
    time: f64,
    /// Smoothed velocity, px/s.
    v: [f64; 2],
}

impl Drag {
    pub fn new(id: u64, pos: (i32, i32), size: (i32, i32), now: f64) -> Self {
        Self {
            id,
            pos,
            size,
            time: now,
            v: [0.0, 0.0],
        }
    }

    /// The window was seen at `pos`, `size` big, at `now` (s). A resize, not
    /// a move: no lead (its snow stays where it is on screen).
    pub fn seen(&mut self, pos: (i32, i32), size: (i32, i32), now: f64) {
        if size != self.size {
            self.size = size;
            self.pos = pos;
            self.time = now;
            self.v = [0.0, 0.0];
            return;
        }
        if pos == self.pos {
            return;
        }
        let dt = now - self.time;
        let inst = if dt > 0.001 && dt < STILL {
            [
                f64::from(pos.0 - self.pos.0) / dt,
                f64::from(pos.1 - self.pos.1) / dt,
            ]
        } else {
            [0.0, 0.0]
        };
        // Light smoothing: scans come once a frame, mouse moves are uneven.
        self.v = if dt >= STILL {
            inst
        } else {
            [
                0.5 * self.v[0] + 0.5 * inst[0],
                0.5 * self.v[1] + 0.5 * inst[1],
            ]
        };
        self.pos = pos;
        self.time = now;
    }

    /// How far ahead of its last scanned position to draw it at `now`, px.
    pub fn lead(&self, now: f64) -> (i32, i32) {
        if now - self.time >= STILL {
            return (0, 0);
        }
        let d = |v: f64| (v * LEAD).clamp(-MAX_LEAD_PX, MAX_LEAD_PX).round() as i32;
        (d(self.v[0]), d(self.v[1]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: (i32, i32) = (400, 300);

    #[test]
    fn leads_a_steady_drag() {
        let mut d = Drag::new(1, (0, 0), S, 0.0);
        for i in 1..=10 {
            d.seen((i * 10, 0), S, f64::from(i) / 60.0);
        }
        let (x, y) = d.lead(10.0 / 60.0 + 0.005);
        assert!((x - 21).abs() <= 1, "{x}");
        assert_eq!(y, 0);
    }

    #[test]
    fn a_held_window_has_no_lead() {
        let mut d = Drag::new(1, (0, 0), S, 0.0);
        d.seen((10, 0), S, 1.0 / 60.0);
        d.seen((20, 0), S, 2.0 / 60.0);
        assert_eq!(d.lead(2.0 / 60.0 + STILL), (0, 0));
        // Moving again after a pause starts from rest, not from the old speed.
        d.seen((21, 0), S, 1.0);
        assert_eq!(d.lead(1.0), (0, 0));
    }

    #[test]
    fn a_resize_has_no_lead() {
        let mut d = Drag::new(1, (0, 0), S, 0.0);
        d.seen((10, 0), (390, 300), 1.0 / 60.0);
        d.seen((20, 0), (380, 300), 2.0 / 60.0);
        assert_eq!(d.lead(2.0 / 60.0), (0, 0));
    }

    #[test]
    fn lead_is_bounded() {
        let mut d = Drag::new(1, (0, 0), S, 0.0);
        d.seen((5000, 0), S, 0.01);
        d.seen((10000, 0), S, 0.02);
        assert_eq!(d.lead(0.02).0, MAX_LEAD_PX as i32);
    }
}
