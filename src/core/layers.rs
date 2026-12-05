//! Which snow layers each window draws: the topmost overlay (in front of
//! windows) or the desktop layer (behind windows and icons), and in the
//! desktop layer which go under Santa and which over him. Port of
//! snowdrift-gnome's frontMask() (snowfield.ts) and santaLayerMasks()
//! (santa.ts), split by window instead of by shader mask: Windows itself
//! hides the desktop layer behind the windows, so no window shape is guessed.

use super::santa::front_slot;
use super::snowfield::MAX_LAYERS;

/// Where the falling snow is drawn (GNOME's `snow-placement`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placement {
    /// All of it behind windows and desktop icons (default, as on GNOME).
    Desktop,
    /// The `layers-over-windows` front layers in front of windows, the others behind.
    AboveWindows,
}

/// Per-slot weights (1 = drawn, 0 = not), back layer first, as the shader
/// packs layers (x = back ... w = front).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LayerMasks {
    /// The topmost overlay, in front of windows.
    pub overlay: [f32; MAX_LAYERS],
    /// The desktop layer, under Santa.
    pub desk_under: [f32; MAX_LAYERS],
    /// The desktop layer, over Santa.
    pub desk_over: [f32; MAX_LAYERS],
}

impl LayerMasks {
    pub fn any_desk(&self) -> bool {
        self.desk_under
            .iter()
            .chain(&self.desk_over)
            .any(|&w| w > 0.0)
    }

    pub fn any_overlay(&self) -> bool {
        self.overlay.iter().any(|&w| w > 0.0)
    }
}

/// `layers` snow layers (1..4); in AboveWindows placement the front
/// `over_windows` of them go in front of windows. Santa flies under the front
/// layer and over the others when `santa_front` (santa-front-snow), else
/// over all the desktop layers.
pub fn layer_masks(
    layers: usize,
    placement: Placement,
    over_windows: usize,
    santa_front: bool,
) -> LayerMasks {
    let layers = layers.clamp(1, MAX_LAYERS);
    let over = match placement {
        Placement::Desktop => 0,
        Placement::AboveWindows => over_windows.min(layers),
    };
    let front = front_slot(layers);
    let mut m = LayerMasks::default();
    for slot in 0..layers {
        if slot >= layers - over {
            m.overlay[slot] = 1.0;
        } else if slot == front && santa_front {
            m.desk_over[slot] = 1.0;
        } else {
            m.desk_under[slot] = 1.0;
        }
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_draws_everything_behind_windows_with_santa_under_the_front() {
        let m = layer_masks(4, Placement::Desktop, 1, true);
        assert_eq!(m.overlay, [0.0; 4]);
        assert_eq!(m.desk_under, [1.0, 1.0, 1.0, 0.0]);
        assert_eq!(m.desk_over, [0.0, 0.0, 0.0, 1.0]);
        assert!(!m.any_overlay());
    }

    #[test]
    fn above_windows_puts_the_front_layers_in_the_overlay() {
        let m = layer_masks(4, Placement::AboveWindows, 1, true);
        assert_eq!(m.overlay, [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(m.desk_under, [1.0, 1.0, 1.0, 0.0]);
        assert_eq!(m.desk_over, [0.0; 4]);
        let all = layer_masks(4, Placement::AboveWindows, 4, true);
        assert_eq!(all.overlay, [1.0; 4]);
        assert!(!all.any_desk());
    }

    #[test]
    fn fewer_layers_use_the_first_slots() {
        let m = layer_masks(2, Placement::AboveWindows, 3, true);
        assert_eq!(m.overlay, [1.0, 1.0, 0.0, 0.0]);
        let one = layer_masks(1, Placement::Desktop, 0, true);
        assert_eq!(one.desk_over, [1.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn without_front_snow_santa_is_over_all_desktop_layers() {
        let m = layer_masks(4, Placement::Desktop, 0, false);
        assert_eq!(m.desk_under, [1.0; 4]);
        assert_eq!(m.desk_over, [0.0; 4]);
    }
}
