//! Snow lying on top of windows: which windows get a ledge, and each ledge's
//! pile. Port of the layout part of snowdrift-gnome's
//! src/shell/windowPiles.ts (layoutChanged, create, reshape, remove).
//!
//! The topmost MAX_LEDGES windows that hold snow get a ledge: a heightmap
//! with open ends (snow falls off the sides) that only collects where the
//! window's top edge is open to the sky (spans.rs). When a window moves or
//! changes width its snow falls off (a FallStart for falls.rs) and the ledge
//! starts bare; minimised, maximised or closed, the ledge goes and its snow
//! falls too, and the window comes back bare.
//! Resized from one side only, just the snow over the part that is gone falls
//! (side_resize.rs). A window that is still there but off screen (another
//! virtual desktop) keeps its snow, parked, until it is back.

use super::bottom_pile::BottomPile;
use super::falls::{FallStart, SIDE_CRUMBLE_PX};
use super::heightmap::PileParams;
use super::rng::Rng;
use super::side_resize::{Edge, SideSource, moved_side, roughness, split};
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
    /// Physical px per logical px of the window's monitor.
    pub scale: f32,
    /// The snow from before a run of side resizes; None once the pile steps again.
    side: Option<SideSource>,
    /// Fixes the roughness of cut ends.
    seed: u32,
}

impl Ledge {
    /// Its snow as it lets go: all of it, from the window's old top edge.
    fn fall(&self, moved_to: Option<(i32, i32)>) -> FallStart {
        let heights = self.pile.target().to_vec();
        FallStart {
            id: self.id,
            rect: self.rect,
            top: self.pile.peak() + 1.0,
            heights,
            hold: 1.0,
            scale: self.scale,
            moved_to,
        }
    }

    fn has_snow(&self) -> bool {
        !self.parked && self.pile.peak() > EMPTY
    }
}

pub struct Ledges {
    ledges: Vec<Ledge>,
    params: PileParams,
    seed: u32,
    /// Snow that let go since the last take_falls.
    falls: Vec<FallStart>,
    /// A moved window keeps its snow (crumbling off: the snow goes with the window).
    follow: bool,
    /// Snow saved by the last run, by window: it comes back when the window's
    /// ledge is laid out, if the window is still where it was.
    pending: Vec<(u64, Rect, Vec<f32>)>,
}

impl Ledges {
    pub fn new(params: PileParams, seed: u32) -> Self {
        Self {
            ledges: Vec::new(),
            params,
            seed,
            falls: Vec::new(),
            follow: false,
            pending: Vec::new(),
        }
    }

    /// Saved snow not put back yet (windows on another desktop).
    pub fn pending(&self) -> &[(u64, Rect, Vec<f32>)] {
        &self.pending
    }

    /// Snow to put back on windows (id, frame then, heights) as their ledges
    /// appear; see `pending`.
    pub fn restore(&mut self, saved: Vec<(u64, Rect, Vec<f32>)>) {
        self.pending = saved;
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
        self.falls.clear();
        self.pending.clear();
    }

    /// Whether a moved window keeps its snow instead of dropping it.
    pub fn set_follow(&mut self, follow: bool) {
        self.follow = follow;
    }

    /// Snow that let go of its window since the last call.
    pub fn take_falls(&mut self) -> Vec<FallStart> {
        std::mem::take(&mut self.falls)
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
            let id = windows[i].id;
            let has_snow = self.find(id).is_some_and(|l| l.pile.peak() > EMPTY)
                || self.pending.iter().any(|p| p.0 == id);
            if !spans[i].is_empty() || has_snow {
                keep.push(i);
            }
        }
        let kept = |id: u64| keep.iter().any(|&i| windows[i].id == id);
        let on_screen = |id: u64| windows.iter().any(|w| w.id == id);
        // Saved snow waits for windows on another desktop; it is gone for
        // closed or minimised windows and those that hold no snow now.
        self.pending
            .retain(|p| match windows.iter().find(|w| w.id == p.0) {
                Some(w) => w.holds_snow,
                None => exists(p.0),
            });
        let mut parked = 0;
        let falls = &mut self.falls;
        self.ledges.retain_mut(|l| {
            if kept(l.id) {
                return true;
            }
            let gone = !exists(l.id);
            if on_screen(l.id) || gone || l.pile.peak() <= EMPTY || parked >= MAX_PARKED {
                // Still on screen (maximised, too small, too many) or gone
                // (minimised, closed): its snow falls off where it was.
                if (on_screen(l.id) || gone) && l.has_snow() {
                    falls.push(l.fall(None));
                }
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
                    let mut pile = BottomPile::ledge(width, self.params, Rng::new(self.seed));
                    if let Some(k) = self.pending.iter().position(|p| p.0 == w.id) {
                        let (_, rect, heights) = self.pending.swap_remove(k);
                        // Moved or resized while the app was not running: it would have fallen.
                        if rect == w.rect {
                            pile.load(&heights);
                        }
                    }
                    let n = pile.target().len();
                    self.ledges.push(Ledge {
                        id: w.id,
                        rect: w.rect,
                        pile,
                        mask: vec![true; n],
                        open: n,
                        parked: false,
                        scale: w.scale,
                        side: None,
                        seed: self.seed,
                    });
                    self.ledges.len() - 1
                }
            };
            let l = &mut self.ledges[index];
            let r = l.rect;
            l.scale = w.scale;
            if r.x != w.rect.x || r.y != w.rect.y || r.width != w.rect.width {
                let from = Edge {
                    x: f64::from(r.x),
                    width: f64::from(r.width),
                };
                let to = Edge {
                    x: f64::from(w.rect.x),
                    width: f64::from(w.rect.width),
                };
                let moved = moved_side(from, to);
                if r.y == w.rect.y && moved.is_some() && !l.parked {
                    // Resized from one side: only the snow over the part that is gone falls.
                    if l.side
                        .as_ref()
                        .is_none_or(|s| s.side().is_some_and(|d| Some(d) != moved))
                    {
                        l.side = Some(SideSource::new(l.pile.target(), from));
                    }
                    let source = l.side.as_mut().expect("side source");
                    let n = l.pile.target().len();
                    let band = SIDE_CRUMBLE_PX * f64::from(w.scale);
                    let cut = split(source, from, to, n, band, &roughness(l.seed));
                    let peak = cut.falling.iter().fold(0f32, |a, &b| a.max(b));
                    let edge = cut.falling_edge;
                    if peak > EMPTY && edge.width >= 1.0 {
                        self.falls.push(FallStart {
                            id: l.id,
                            rect: Rect {
                                x: edge.x.round() as i32,
                                y: r.y,
                                width: (edge.width.round() as i32).max(1),
                                height: r.height,
                            },
                            heights: cut.falling,
                            top: peak + 1.0,
                            hold: 0.0,
                            scale: w.scale,
                            moved_to: None,
                        });
                    }
                    if r.width != w.rect.width {
                        self.seed = self.seed.wrapping_add(0x9e37_79b9);
                        l.pile = BottomPile::ledge(width, self.params, Rng::new(self.seed));
                    }
                    l.pile.load(&cut.kept);
                } else if self.follow && !l.parked {
                    // Moved, crumbling off: the snow rides along (stretched
                    // over a new width: same sample count).
                    l.side = None;
                    if r.width != w.rect.width {
                        let heights = l.pile.target().to_vec();
                        self.seed = self.seed.wrapping_add(0x9e37_79b9);
                        l.pile = BottomPile::ledge(width, self.params, Rng::new(self.seed));
                        l.pile.load(&heights);
                    }
                } else {
                    // Moved: all its snow crumbles off, the ledge starts bare.
                    if l.has_snow() {
                        self.falls.push(l.fall(Some((w.rect.x, w.rect.y))));
                    }
                    l.side = None;
                    if r.width != w.rect.width {
                        self.seed = self.seed.wrapping_add(0x9e37_79b9);
                        l.pile = BottomPile::ledge(width, self.params, Rng::new(self.seed));
                    } else {
                        l.pile.clear();
                    }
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

    /// Steps every ledge on screen by `dt` s (the pile clock). `grabbed`: the
    /// window being moved or resized with the mouse gets no new snow until it
    /// is let go (or every pause in the drag would grow snow the next move drops).
    pub fn step(&mut self, dt: f64, rate: f64, wind: f64, time: f32, grabbed: Option<u64>) {
        for l in &mut self.ledges {
            if !l.parked && Some(l.id) != grabbed {
                l.pile.step(dt, rate, wind, time);
                l.side = None;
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
    use crate::core::heightmap::LEDGE_SAMPLES;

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
            l.step(2.0, 0.5, 0.0, i as f32, None);
        }
    }

    #[test]
    fn saved_snow_comes_back_only_where_the_window_still_is() {
        let mut l = ledges();
        let saved = vec![5.0f32; LEDGE_SAMPLES];
        let a = win(1, 100, 100, 600);
        let b = win(2, 800, 100, 600);
        l.restore(vec![
            (1, a.rect, saved.clone()),
            (2, b.rect, saved.clone()),
            (3, a.rect, saved.clone()),
            (4, a.rect, saved.clone()),
        ]);
        let moved = win(2, 820, 100, 600);
        // 3 is on another desktop, 4 is gone.
        l.update(&[a, moved], &SKY, |id| id == 3);
        assert!(l.find(1).unwrap().pile.peak() > 4.0);
        assert!(l.find(2).unwrap().pile.peak() <= EMPTY);
        assert_eq!(l.pending().len(), 1);
        assert_eq!(l.pending()[0].0, 3);
        assert!(l.take_falls().is_empty());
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
    fn moving_a_window_drops_its_snow() {
        let mut l = ledges();
        l.update(&[win(1, 100, 200, 400)], &SKY, |_| true);
        snow(&mut l);
        let peak = l.iter().next().unwrap().pile.peak();
        l.update(&[win(1, 120, 200, 400)], &SKY, |_| true);
        assert_eq!(l.iter().next().unwrap().pile.peak(), 0.0);
        let falls = l.take_falls();
        assert_eq!(falls.len(), 1);
        let f = &falls[0];
        assert_eq!((f.rect.x, f.rect.y, f.rect.width), (100, 200, 400));
        assert_eq!(f.moved_to, Some((120, 200)));
        assert_eq!(f.hold, 1.0);
        assert!((f.top - peak - 1.0).abs() < 1e-4);
        // Moved and a new width: a new heightmap, bare too.
        snow(&mut l);
        l.update(&[win(1, 140, 200, 500)], &SKY, |_| true);
        assert_eq!(l.iter().next().unwrap().pile.peak(), 0.0);
        assert_eq!(l.take_falls().len(), 1);
        // Nothing on it: nothing falls.
        l.update(&[win(1, 300, 300, 500)], &SKY, |_| true);
        assert!(l.take_falls().is_empty());
    }

    #[test]
    fn resizing_one_side_drops_only_the_cut_part() {
        let mut l = ledges();
        l.update(&[win(1, 100, 200, 600)], &SKY, |_| true);
        snow(&mut l);
        l.update(&[win(1, 100, 200, 300)], &SKY, |_| true);
        let ledge = l.iter().next().unwrap();
        let h = ledge.pile.target();
        assert!(h[h.len() / 3] > 1.0, "the rest stays");
        let falls = l.take_falls();
        assert_eq!(falls.len(), 1);
        let f = &falls[0];
        assert!(
            f.rect.x < 395,
            "starts inside, under the rounded end: {}",
            f.rect.x
        );
        assert_eq!(f.rect.x + f.rect.width, 700);
        assert_eq!(f.hold, 0.0);
        assert_eq!(f.moved_to, None);
        assert!(f.heights.iter().any(|&v| v > 1.0));
        // Growing back: a band at the old edge crumbles, the pile stays.
        l.update(&[win(1, 100, 200, 500)], &SKY, |_| true);
        assert!(l.iter().next().unwrap().pile.peak() > 1.0);
    }

    #[test]
    fn closed_and_minimised_windows_drop_their_snow() {
        let mut l = ledges();
        l.update(&[win(1, 100, 200, 400)], &SKY, |_| true);
        snow(&mut l);
        l.update(&[], &SKY, |_| false);
        assert!(l.is_empty());
        let falls = l.take_falls();
        assert_eq!(falls.len(), 1);
        assert_eq!(falls[0].moved_to, None);
    }

    #[test]
    fn with_follow_a_moved_window_keeps_its_snow() {
        let mut l = ledges();
        l.set_follow(true);
        l.update(&[win(1, 100, 200, 400)], &SKY, |_| true);
        snow(&mut l);
        let before = l.iter().next().unwrap().pile.target().to_vec();
        l.update(&[win(1, 300, 400, 400)], &SKY, |_| true);
        assert_eq!(l.iter().next().unwrap().pile.target(), &before[..]);
        assert!(l.take_falls().is_empty());
        // Moved and resized: stretched over the new width.
        l.update(&[win(1, 50, 300, 600)], &SKY, |_| true);
        assert!(l.iter().next().unwrap().pile.peak() > 1.0);
    }

    #[test]
    fn the_grabbed_window_gets_no_snow() {
        let mut l = ledges();
        l.update(&[win(1, 100, 200, 400)], &SKY, |_| true);
        for i in 0..30 {
            l.step(2.0, 0.5, 0.0, i as f32, Some(1));
        }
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
        assert_eq!(l.take_falls().len(), 1, "only the closed one's snow falls");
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
