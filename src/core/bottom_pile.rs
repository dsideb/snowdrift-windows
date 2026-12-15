//! One monitor's bottom snow pile as the shader sees it: the heightmap plus
//! the two rows of heights the GPU blends between, so a pile step eases in
//! over PILE_STEP_SECONDS instead of jumping. Port of the upload part of
//! snowdrift-gnome's src/shell/monitor.ts (uploadPile, pileBlendProgress).
//! Window tops use the same, with fewer samples and open ends (ledges.rs).

use super::heightmap::{
    Edges, Heightmap, LEDGE_SAMPLES, PILE_SAMPLES, PILE_STEP_SECONDS, PileParams, Spill,
};
use super::rng::Rng;
use super::snowfield::{TIME_PERIOD, wrap};

/// Send the pile to the GPU once any sample moved this much, px. Below it a
/// step changes nothing on screen worth an upload.
pub const UPLOAD_THRESHOLD: f32 = 0.5;

pub struct BottomPile {
    map: Heightmap,
    /// Monitor width the pile spans, logical px.
    width: f64,
    /// Heights the shader blends to, px.
    target: Vec<f32>,
    /// Heights it blends from, px.
    prev: Vec<f32>,
    /// Snow always there under the heightmap's, px (see PileSettings::min_depth).
    floor: f32,
    /// Shader time (wrapped like SnowField's) when the blend started; None: no blend.
    blend_start: Option<f32>,
    /// Tallest sample of `target` and `prev` + 1 px for the soft edge; 0 = no snow.
    top: f32,
    /// The GPU copy is out of date.
    dirty: bool,
}

impl BottomPile {
    /// `params.max_depth` is the whole depth, `floor` included.
    pub fn new(width: f64, params: PileParams, floor: f64, rng: Rng) -> Self {
        let (params, floor) = split(params, floor);
        let map = Heightmap::new(width, params, rng, PILE_SAMPLES, Edges::Walls);
        Self::with_map(map, width, floor)
    }

    /// Snow on a window top `width` logical px wide: open ends, no floor.
    pub fn ledge(width: f64, params: PileParams, rng: Rng) -> Self {
        let map = Heightmap::new(width, params, rng, LEDGE_SAMPLES, Edges::Open);
        Self::with_map(map, width, 0.0)
    }

    fn with_map(map: Heightmap, width: f64, floor: f32) -> Self {
        let n = map.count();
        let mut p = Self {
            map,
            width,
            floor,
            target: vec![0.0; n],
            prev: vec![0.0; n],
            blend_start: None,
            top: 0.0,
            dirty: true,
        };
        p.show_now();
        p
    }

    pub fn width(&self) -> f64 {
        self.width
    }

    /// New limits apply at once (a lower maximum cuts the pile down).
    pub fn set_params(&mut self, params: PileParams, floor: f64) {
        let (params, floor) = split(params, floor);
        self.map.set_params(params);
        self.floor = floor;
        self.show_now();
    }

    /// Advances the heightmap by `dt` s and, if it changed enough, starts a
    /// blend to the new heights at shader time `time`.
    pub fn step(&mut self, dt: f64, rate: f64, wind: f64, time: f32) {
        self.map.step(dt, rate, wind);
        if self.map.max_change() >= UPLOAD_THRESHOLD {
            self.show_blended(time);
        }
    }

    /// Ends (left, right) that continue on another monitor: see Heightmap::set_seams.
    pub fn set_seams(&mut self, left: bool, right: bool) {
        self.map.set_seams(left, right);
    }

    /// Snow blown out past the left and right seams.
    pub fn take_spill(&mut self) -> [Spill; 2] {
        self.map.take_spill()
    }

    /// Lets snow slide across the seam where `left`'s right end meets
    /// `right`'s left end (Heightmap::join). Shows at their next step.
    pub fn join(left: &mut BottomPile, right: &mut BottomPile) {
        Heightmap::join(&mut left.map, &mut right.map);
    }

    /// Snow blown in at the left (0) or right (1) end.
    pub fn receive(&mut self, side: usize, spill: Spill) {
        self.map.receive(side, spill);
    }

    /// Columns snow can land on (see Heightmap::set_mask).
    pub fn set_mask(&mut self, open: &[bool]) {
        self.map.set_mask(open);
    }

    /// Tallest sample of the heightmap itself, px (floor not included).
    pub fn peak(&self) -> f32 {
        self.map.peak()
    }

    pub fn clear(&mut self) {
        self.map.clear();
        self.show_now();
    }

    /// Empties the heightmap and lets what is on screen melt down to the
    /// floor over one blend (PILE_STEP_SECONDS) from shader time `time`.
    pub fn melt_away(&mut self, time: f32) {
        self.map.clear();
        self.show_blended(time);
    }

    /// Takes over another pile's snow (same sample count), e.g. after the
    /// monitors were re-read.
    pub fn load(&mut self, heights: &[f32]) -> bool {
        let ok = self.map.load(heights);
        if ok {
            self.show_now();
        }
        ok
    }

    /// The heightmap's heights, px (the floor not included): what `load` takes.
    pub fn heights(&self) -> &[f32] {
        self.map.heights()
    }

    pub fn target(&self) -> &[f32] {
        &self.target
    }

    pub fn prev(&self) -> &[f32] {
        &self.prev
    }

    /// Shader time the blend started, or -1 when there is none.
    pub fn blend_start(&self) -> f32 {
        self.blend_start.unwrap_or(-1.0)
    }

    pub fn top(&self) -> f32 {
        self.top
    }

    /// Asks for an upload of what is shown now (the GPU buffer was recreated).
    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    /// True once per change: the caller uploads `target` and `prev` then.
    pub fn take_dirty(&mut self) -> bool {
        std::mem::take(&mut self.dirty)
    }

    /// How far the current blend has got at shader time `time`, 0..1.
    pub fn blend_progress(&self, time: f32) -> f32 {
        match self.blend_start {
            None => 1.0,
            Some(start) => {
                let elapsed = wrap(f64::from(time - start), TIME_PERIOD);
                (elapsed / PILE_STEP_SECONDS).min(1.0) as f32
            }
        }
    }

    /// The new heights show at once (new pile, new settings).
    fn show_now(&mut self) {
        let floor = self.floor;
        for ((t, p), h) in self
            .target
            .iter_mut()
            .zip(self.prev.iter_mut())
            .zip(self.map.heights())
        {
            *t = h + floor;
            *p = h + floor;
        }
        self.blend_start = None;
        self.finish(self.map.peak() + floor);
    }

    /// Eases from what is on screen now (mid-blend included) to the new heights.
    fn show_blended(&mut self, time: f32) {
        let t = self.blend_progress(time);
        let mut prev_peak = 0f32;
        for ((p, u), h) in self
            .prev
            .iter_mut()
            .zip(self.target.iter_mut())
            .zip(self.map.heights())
        {
            let shown = *p + (*u - *p) * t;
            *p = shown;
            prev_peak = prev_peak.max(shown);
            *u = *h + self.floor;
        }
        self.blend_start = Some(time);
        self.finish((self.map.peak() + self.floor).max(prev_peak));
    }

    fn finish(&mut self, peak: f32) {
        self.top = if peak > 0.0 { peak + 1.0 } else { 0.0 };
        self.map.mark_drawn();
        self.dirty = true;
    }
}

/// The heightmap's parameters and the floor: the heightmap grows on top of
/// the floor, so it gets what is left of the maximum.
fn split(params: PileParams, floor: f64) -> (PileParams, f32) {
    let floor = if floor.is_finite() {
        floor.clamp(0.0, params.max_depth)
    } else {
        0.0
    };
    let rest = PileParams {
        max_depth: params.max_depth - floor,
        ..params
    };
    (rest, floor as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pile() -> BottomPile {
        let params = PileParams {
            max_depth: 48.0,
            melt_rate: 0.0,
            growth: 1.0,
            erosion: 0.0,
        };
        BottomPile::new(1920.0, params, 0.0, Rng::new(7))
    }

    #[test]
    fn starts_empty_and_dirty() {
        let mut p = pile();
        assert_eq!(p.top(), 0.0);
        assert!(p.take_dirty());
        assert!(!p.take_dirty());
        assert_eq!(p.blend_start(), -1.0);
    }

    #[test]
    fn small_changes_wait_and_large_ones_blend() {
        let mut p = pile();
        p.take_dirty();
        // 0.01 px/s for 2 s: well under the threshold.
        p.step(2.0, 0.01, 0.0, 10.0);
        assert!(!p.take_dirty());
        assert!(p.target().iter().all(|&h| h == 0.0));
        // Heavy snow: uploaded, blending from what was shown (nothing).
        p.step(2.0, 2.0, 0.0, 12.0);
        assert!(p.take_dirty());
        assert_eq!(p.blend_start(), 12.0);
        assert!(p.prev().iter().all(|&h| h == 0.0));
        assert!(p.target().iter().any(|&h| h > 0.5));
        assert!(p.top() > 1.0);
    }

    #[test]
    fn a_new_blend_starts_from_what_is_on_screen() {
        let mut p = pile();
        p.step(2.0, 2.0, 0.0, 10.0);
        let first = p.target().to_vec();
        // Halfway through the first blend.
        p.step(2.0, 2.0, 0.0, 11.0);
        for (prev, f) in p.prev().iter().zip(&first) {
            assert!((prev - f * 0.5).abs() < 1e-4);
        }
    }

    #[test]
    fn blend_progress_wraps_with_the_shader_clock() {
        let mut p = pile();
        p.step(2.0, 2.0, 0.0, TIME_PERIOD as f32 - 0.5);
        assert!((p.blend_progress(0.5) - 0.5).abs() < 1e-4);
        assert_eq!(p.blend_progress(10.0), 1.0);
    }

    #[test]
    fn settings_show_at_once() {
        let mut p = pile();
        for _ in 0..20 {
            p.step(2.0, 2.0, 0.0, 1.0);
        }
        p.set_params(
            PileParams {
                max_depth: 4.0,
                melt_rate: 0.0,
                growth: 1.0,
                erosion: 0.0,
            },
            0.0,
        );
        assert_eq!(p.blend_start(), -1.0);
        assert!(p.target().iter().all(|&h| h <= 4.0));
        assert_eq!(p.target(), p.prev());
        assert!(p.top() <= 5.0);
    }

    #[test]
    fn melt_away_eases_down_to_the_floor() {
        let params = PileParams {
            max_depth: 60.0,
            melt_rate: 0.0,
            growth: 1.0,
            erosion: 0.0,
        };
        let mut p = BottomPile::new(1920.0, params, 10.0, Rng::new(5));
        for i in 0..20 {
            p.step(2.0, 2.0, 0.0, i as f32);
        }
        let shown_before = p.target().to_vec();
        assert!(shown_before.iter().any(|&h| h > 20.0));
        p.take_dirty();
        // Long after the last blend ended: it starts from the full pile.
        p.melt_away(50.0);
        assert!(p.take_dirty());
        assert_eq!(p.blend_start(), 50.0);
        assert_eq!(p.prev(), &shown_before[..]);
        assert!(p.target().iter().all(|&h| h == 10.0));
        assert!(p.heights().iter().all(|&h| h == 0.0));
        // Still tall enough to draw the old pile while it melts.
        assert!(p.top() > 20.0);
        assert_eq!(p.blend_progress(52.0), 1.0);
        // Snow lands on the cleared pile as usual.
        p.step(2.0, 2.0, 0.0, 53.0);
        assert!(p.heights().iter().any(|&h| h > 0.0));
    }

    #[test]
    fn the_floor_lifts_everything() {
        let params = PileParams {
            max_depth: 60.0,
            melt_rate: 60.0,
            growth: 1.0,
            erosion: 0.0,
        };
        let mut p = BottomPile::new(1920.0, params, 40.0, Rng::new(3));
        assert!(p.target().iter().all(|&h| h == 40.0));
        assert_eq!(p.top(), 41.0);
        // Melting never goes below it; heavy snow stops at the maximum.
        p.step(2.0, 0.0, 0.0, 1.0);
        assert!(p.target().iter().all(|&h| h == 40.0));
        for i in 0..200 {
            p.step(2.0, 5.0, 0.0, i as f32 % 60.0);
        }
        assert!(p.target().iter().all(|&h| (40.0..=64.0).contains(&h)));
        assert!(p.target().iter().any(|&h| h > 50.0));
    }
}
