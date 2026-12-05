//! Snow lying on top of windows: which windows get a ledge, and each ledge's
//! pile. Port of the layout part of snowdrift-gnome's
//! src/shell/windowPiles.ts (layoutChanged, create, reshape, remove).
//!
//! The topmost MAX_LEDGES windows that hold snow get a ledge: a heightmap
//! with open ends (snow falls off the sides) that only collects where the
//! window's top edge is open to the sky (spans.rs). When a window moves or
//! changes width its snow goes and the ledge starts bare; minimised or closed,
//! the ledge goes. A window that is still there but off screen (another
//! virtual desktop) keeps its snow, parked, until it is back.
//!
//! Not ported yet: the snow crumbling off (GNOME's falling clumps) and side
//! resizes keeping the snow; here it just goes.

use super::bottom_pile::BottomPile;
use super::heightmap::PileParams;
use super::rng::Rng;
use super::spans::{OPEN_BAND, Rect, StackedWindow, fill_mask, visible_top_spans};

/// Most windows that hold snow at once (the topmost ones).
pub const MAX_LEDGES: usize = 16;
/// Parked ledges (windows on other desktops) kept at most.
const MAX_PARKED: usize = 48;
/// Below this, a ledge has no visible snow, px.
pub const EMPTY: f32 = 0.05;

/// A window on screen, as the window tracker sees it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindowInfo {
    /// Stable id (the window handle).
    pub id: u64,
    /// Frame rectangle, physical px.
    pub rect: Rect,
    /// Whether snow collects on its top edge (normal, not maximised, big enough).
    pub holds_snow: bool,
    /// Physical px per logical px on its monitor.
    pub scale: f32,
}

pub struct Ledge {
    pub id: u64,
    /// The window's frame when the ledge was laid out, physical px.
    pub rect: Rect,
    pub pile: BottomPile,
    mask: Vec<bool>,
    /// Samples open to the sky.
    pub open: usize,
    /// Off screen (another desktop): hidden, not stepped, snow kept.
    pub parked: bool,
}

pub struct Ledges {
    ledges: Vec<Ledge>,
    params: PileParams,
    seed: u32,
}

impl Ledges {
    pub fn new(params: PileParams, seed: u32) -> Self {
        Self {
            ledges: Vec::new(),
            params,
            seed,
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = &Ledge> {
        self.ledges.iter()
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut Ledge> {
        self.ledges.iter_mut()
    }

    pub fn len(&self) -> usize {
        self.ledges.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ledges.is_empty()
    }

    pub fn set_params(&mut self, params: PileParams) {
        self.params = params;
        for l in &mut self.ledges {
            l.pile.set_params(params, 0.0);
        }
    }

    pub fn clear(&mut self) {
        self.ledges.clear();
    }

    /// Lays the ledges out again. `windows`: the windows on screen, bottom
    /// first (holders or not: they all cover what is below them). `sky`: where
    /// snow can be (the monitors' work areas). `exists(id)`: the window is
    /// still there and not minimised, though not on screen.
    pub fn update(&mut self, windows: &[WindowInfo], sky: &[Rect], exists: impl Fn(u64) -> bool) {
        let stacked: Vec<StackedWindow> = windows
            .iter()
            .map(|w| StackedWindow {
                rect: w.rect,
                holds_snow: w.holds_snow,
            })
            .collect();
        let spans = visible_top_spans(&stacked, sky, OPEN_BAND);

        // The topmost holders get a ledge; a covered window keeps its snow while it has some.
        let mut keep: Vec<usize> = Vec::new();
        for i in (0..windows.len()).rev() {
            if keep.len() >= MAX_LEDGES {
                break;
            }
            if !windows[i].holds_snow {
                continue;
            }
            let has_snow = self
                .find(windows[i].id)
                .is_some_and(|l| l.pile.peak() > EMPTY);
            if !spans[i].is_empty() || has_snow {
                keep.push(i);
            }
        }
        let kept = |id: u64| keep.iter().any(|&i| windows[i].id == id);
        let on_screen = |id: u64| windows.iter().any(|w| w.id == id);
        let mut parked = 0;
        self.ledges.retain_mut(|l| {
            if kept(l.id) {
                return true;
            }
            if on_screen(l.id) || !exists(l.id) || l.pile.peak() <= EMPTY || parked >= MAX_PARKED {
                return false;
            }
            l.parked = true;
            parked += 1;
            true
        });

        for &i in keep.iter().rev() {
            let w = windows[i];
            let width = f64::from(w.rect.width) / f64::from(w.scale.max(0.1));
            let index = match self.ledges.iter().position(|l| l.id == w.id) {
                Some(k) => k,
                None => {
                    self.seed = self.seed.wrapping_add(0x9e37_79b9);
                    let pile = BottomPile::ledge(width, self.params, Rng::new(self.seed));
                    let n = pile.target().len();
                    self.ledges.push(Ledge {
                        id: w.id,
                        rect: w.rect,
                        pile,
                        mask: vec![true; n],
                        open: n,
                        parked: false,
                    });
                    self.ledges.len() - 1
                }
            };
            let l = &mut self.ledges[index];
            let r = l.rect;
            if r.x != w.rect.x || r.y != w.rect.y || r.width != w.rect.width {
                // Moved or new width: the snow goes, the ledge starts bare.
                if r.width != w.rect.width {
                    self.seed = self.seed.wrapping_add(0x9e37_79b9);
                    l.pile = BottomPile::ledge(width, self.params, Rng::new(self.seed));
                } else {
                    l.pile.clear();
                }
            }
            l.rect = w.rect;
            if l.parked {
                l.parked = false;
                l.pile.mark_dirty();
            }
            l.open = fill_mask(&spans[i], w.rect.x, w.rect.width, &mut l.mask);
            l.pile.set_mask(&l.mask);
        }
    }

    /// Steps every ledge on screen by `dt` s (the pile clock).
    pub fn step(&mut self, dt: f64, rate: f64, wind: f64, time: f32) {
        for l in &mut self.ledges {
            if !l.parked {
                l.pile.step(dt, rate, wind, time);
            }
        }
    }

    fn find(&self, id: u64) -> Option<&Ledge> {
        self.ledges.iter().find(|l| l.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SKY: [Rect; 1] = [Rect {
        x: 0,
        y: 0,
        width: 1920,
        height: 1160,
    }];

    fn win(id: u64, x: i32, y: i32, width: i32) -> WindowInfo {
        WindowInfo {
            id,
            rect: Rect {
                x,
                y,
                width,
                height: 300,
            },
            holds_snow: true,
            scale: 1.0,
        }
    }

    fn ledges() -> Ledges {
        let params = PileParams {
            melt_rate: 0.0,
            ..Default::default()
        };
        Ledges::new(params, 1)
    }

    fn snow(l: &mut Ledges) {
        for i in 0..30 {
            l.step(2.0, 0.5, 0.0, i as f32);
        }
    }

    #[test]
    fn holders_get_ledges_and_collect_snow() {
        let mut l = ledges();
        let ws = [win(1, 100, 200, 400), win(2, 700, 300, 300)];
        l.update(&ws, &SKY, |_| true);
        assert_eq!(l.len(), 2);
        snow(&mut l);
        assert!(l.iter().all(|x| x.pile.peak() > 1.0));
    }

    #[test]
    fn covered_columns_collect_nothing() {
        let mut l = ledges();
        // Window 2 lies over the right half of window 1's top edge.
        let ws = [win(1, 0, 400, 640), win(2, 320, 300, 640)];
        l.update(&ws, &SKY, |_| true);
        snow(&mut l);
        let one = l.iter().find(|x| x.id == 1).unwrap();
        let h = one.pile.target();
        assert!(h[5] > 1.0);
        assert!(h[h.len() - 5] < EMPTY, "{}", h[h.len() - 5]);
    }

    #[test]
    fn moving_a_window_clears_its_snow() {
        let mut l = ledges();
        l.update(&[win(1, 100, 200, 400)], &SKY, |_| true);
        snow(&mut l);
        l.update(&[win(1, 120, 200, 400)], &SKY, |_| true);
        assert_eq!(l.iter().next().unwrap().pile.peak(), 0.0);
        // A new width: a new heightmap, bare too.
        snow(&mut l);
        l.update(&[win(1, 120, 200, 500)], &SKY, |_| true);
        assert_eq!(l.iter().next().unwrap().pile.peak(), 0.0);
    }

    #[test]
    fn closed_windows_lose_their_ledge_hidden_ones_park() {
        let mut l = ledges();
        l.update(
            &[win(1, 100, 200, 400), win(2, 700, 200, 400)],
            &SKY,
            |_| true,
        );
        snow(&mut l);
        // 1 closed, 2 on another desktop.
        l.update(&[], &SKY, |id| id == 2);
        assert_eq!(l.len(), 1);
        assert!(l.iter().next().unwrap().parked);
        let before = l.iter().next().unwrap().pile.peak();
        snow(&mut l);
        assert_eq!(
            l.iter().next().unwrap().pile.peak(),
            before,
            "parked ledges do not step"
        );
        l.update(&[win(2, 700, 200, 400)], &SKY, |_| true);
        assert!(!l.iter().next().unwrap().parked);
        assert_eq!(l.iter().next().unwrap().pile.peak(), before);
    }

    #[test]
    fn at_most_max_ledges_the_topmost_ones() {
        let mut l = ledges();
        let ws: Vec<WindowInfo> = (0..40)
            .map(|i| win(i, (i as i32 % 8) * 200, 100 + (i as i32) * 20, 150))
            .collect();
        l.update(&ws, &SKY, |_| true);
        assert_eq!(l.len(), MAX_LEDGES);
        assert!(l.iter().all(|x| x.id >= 40 - MAX_LEDGES as u64));
    }

    #[test]
    fn non_holders_get_nothing() {
        let mut l = ledges();
        let mut w = win(1, 100, 200, 400);
        w.holds_snow = false;
        l.update(&[w], &SKY, |_| true);
        assert!(l.is_empty());
    }
}
