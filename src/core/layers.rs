//! Which falling snow each window draws: the topmost overlay (in front of
//! windows) or the desktop layer (behind windows and icons), and in the
//! desktop layer which goes under Santa and which over him. Port of
//! snowdrift-gnome's frontMask() (snowfield.ts) and santaLayerMasks()
//! (santa.ts), split by window instead of by shader mask: Windows itself
//! hides the desktop layer behind the windows, so no window shape is guessed.
//!
//! The split is by depth (0 = farthest flake, 1 = nearest; core::particles
//! gives every flake one): the nearest `coverage` of it can go in front of
//! windows, and the nearest `santa_front` of it in front of Santa (the
//! desktop layer already draws its snow in two ranges, under and over Santa,
//! so moving the split costs nothing).

/// Where the falling snow is drawn (GNOME's `snow-placement`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placement {
    /// All of it behind windows and desktop icons (default, as on GNOME).
    Desktop,
    /// The nearest `coverage` of the depth in front of windows, the rest behind.
    AboveWindows,
}

/// Default share of the depth, nearest first, that flies in front of Santa:
/// GNOME's front layer of four.
pub const SANTA_FRONT: f32 = 0.25;

/// Depth ranges [from, to) drawn by a pass: `lo` and, in the desktop
/// layer, `hi` over Santa. An empty range has from >= to.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Split {
    pub lo: [f32; 2],
    pub hi: [f32; 2],
}

impl Split {
    pub const NONE: Split = Split {
        lo: [1.0, 0.0],
        hi: [1.0, 0.0],
    };

    pub fn any(&self) -> bool {
        self.lo[0] < self.lo[1] || self.hi[0] < self.hi[1]
    }

    /// As the shader reads it: lo from, lo to, hi from, hi to.
    pub fn uniform(&self) -> [f32; 4] {
        [self.lo[0], self.lo[1], self.hi[0], self.hi[1]]
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayerMasks {
    /// The topmost overlay, in front of windows (only `lo` is used).
    pub overlay: Split,
    /// The desktop layer: `lo` under Santa, `hi` over him.
    pub desk: Split,
}

impl Default for LayerMasks {
    fn default() -> Self {
        Self {
            overlay: Split::NONE,
            desk: Split::NONE,
        }
    }
}

impl LayerMasks {
    pub fn any_desk(&self) -> bool {
        self.desk.any()
    }

    pub fn any_overlay(&self) -> bool {
        self.overlay.any()
    }
}

/// Past the nearest depth, so a range "to the front" holds depth 1 too.
const END: f32 = 1.5;

/// In AboveWindows placement the nearest `coverage` (0..1) of the depth goes
/// in front of windows (and so of Santa). Santa flies under the nearest
/// `santa_front` (0..1, santa-snow-in-front) of the depth: 0 = over all of
/// the desktop layer's snow, 1 = under all of it.
pub fn layer_masks(placement: Placement, coverage: f64, santa_front: f64) -> LayerMasks {
    let over = match placement {
        Placement::Desktop => 0.0,
        Placement::AboveWindows => coverage.clamp(0.0, 1.0) as f32,
    };
    let split = 1.0 - over;
    let front = santa_front.clamp(0.0, 1.0) as f32;
    // Nothing in front: past the nearest flake, so `hi` is empty.
    let santa = if front > 0.0 { 1.0 - front } else { END };
    let overlay = Split {
        lo: if over > 0.0 { [split, END] } else { [1.0, 0.0] },
        hi: [1.0, 0.0],
    };
    let desk = Split {
        lo: [0.0, santa.min(split)],
        hi: [santa, split],
    };
    LayerMasks { overlay, desk }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_draws_everything_behind_windows_with_santa_under_the_front() {
        let m = layer_masks(Placement::Desktop, 0.25, 0.25);
        assert!(!m.any_overlay());
        assert_eq!(m.desk.lo, [0.0, 0.75]);
        assert_eq!(m.desk.hi, [0.75, 1.0]);
    }

    #[test]
    fn above_windows_puts_the_nearest_depth_in_the_overlay() {
        let m = layer_masks(Placement::AboveWindows, 0.25, 0.25);
        assert_eq!(m.overlay.lo, [0.75, END]);
        assert_eq!(m.desk.lo, [0.0, 0.75]);
        assert!(m.desk.hi[0] >= m.desk.hi[1]);
        let all = layer_masks(Placement::AboveWindows, 1.0, 0.25);
        assert_eq!(all.overlay.lo, [0.0, END]);
        assert!(!all.any_desk());
        let none = layer_masks(Placement::AboveWindows, 0.0, 0.25);
        assert!(!none.any_overlay());
        assert_eq!(none.desk.hi, [0.75, 1.0]);
    }

    #[test]
    fn without_front_snow_santa_is_over_all_desktop_snow() {
        let m = layer_masks(Placement::Desktop, 0.25, 0.0);
        assert_eq!(m.desk.lo, [0.0, 1.0]);
        assert!(m.desk.hi[0] >= m.desk.hi[1]);
    }

    #[test]
    fn santa_behind_all_falling_snow() {
        let m = layer_masks(Placement::Desktop, 0.25, 1.0);
        assert!(m.desk.lo[0] >= m.desk.lo[1]);
        assert_eq!(m.desk.hi, [0.0, 1.0]);
        let a = layer_masks(Placement::AboveWindows, 0.25, 1.0);
        assert!(a.desk.lo[0] >= a.desk.lo[1]);
        assert_eq!(a.desk.hi, [0.0, 0.75]);
    }
}
