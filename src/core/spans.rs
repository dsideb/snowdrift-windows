//! Which parts of each window's top edge snow can reach. Port of
//! snowdrift-gnome's src/core/spans.ts.
//!
//! Input: the visible windows in stacking order, bottom first, with their
//! frame rectangles. A window's top edge is open to the sky where no window
//! stacked above it covers the strip of `band` px just above the edge (where
//! its snow sits) and where it is inside the sky (the monitors' work areas,
//! so nothing sits above the screen or under a taskbar at the top). Windows
//! that do not hold snow (maximised, tool windows, ...) still cover the ones
//! below them.

/// Rectangle, px (virtual-screen coordinates on Windows).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Rect {
    pub fn right(&self) -> i32 {
        self.x + self.width
    }

    pub fn bottom(&self) -> i32 {
        self.y + self.height
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StackedWindow {
    pub rect: Rect,
    /// Whether snow collects on this window's top edge.
    pub holds_snow: bool,
}

/// Half-open x interval [x0, x1), px.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub x0: i32,
    pub x1: i32,
}

/// Height of the strip above a top edge that has to be clear for snow to land, px.
pub const OPEN_BAND: i32 = 3;

/// `spans` minus [x0, x1). `spans` is sorted and disjoint; so is the result.
pub fn cut_span(spans: &[Span], x0: i32, x1: i32) -> Vec<Span> {
    if x1 <= x0 {
        return spans.to_vec();
    }
    let mut out = Vec::with_capacity(spans.len() + 1);
    for s in spans {
        if x1 <= s.x0 || x0 >= s.x1 {
            out.push(*s);
            continue;
        }
        if x0 > s.x0 {
            out.push(Span { x0: s.x0, x1: x0 });
        }
        if x1 < s.x1 {
            out.push(Span { x0: x1, x1: s.x1 });
        }
    }
    out
}

/// Visible top-edge spans for every window, in the input order (empty for
/// windows that do not hold snow or are fully covered).
pub fn visible_top_spans(windows: &[StackedWindow], sky: &[Rect], band: i32) -> Vec<Vec<Span>> {
    let mut result = Vec::with_capacity(windows.len());
    for (i, w) in windows.iter().enumerate() {
        if !w.holds_snow || w.rect.width <= 0 {
            result.push(Vec::new());
            continue;
        }
        let top = w.rect.y;
        let (x0, x1) = (w.rect.x, w.rect.right());
        let mut spans: Vec<Span> = sky
            .iter()
            .filter(|s| top - band >= s.y && top <= s.bottom())
            .filter_map(|s| {
                let a = x0.max(s.x);
                let b = x1.min(s.right());
                (b > a).then_some(Span { x0: a, x1: b })
            })
            .collect();
        spans = merge(spans);
        for above in &windows[i + 1..] {
            if spans.is_empty() {
                break;
            }
            let r = above.rect;
            if r.y >= top || r.bottom() <= top - band {
                continue;
            }
            spans = cut_span(&spans, r.x, r.right());
        }
        result.push(spans);
    }
    result
}

/// Fills `out` (one value per heightmap sample, samples evenly spaced from
/// `x` to `x + width`) with true where the sample is inside a span. Returns
/// how many samples are open.
pub fn fill_mask(spans: &[Span], x: i32, width: i32, out: &mut [bool]) -> usize {
    let n = out.len();
    let step = if n > 1 {
        f64::from(width) / (n - 1) as f64
    } else {
        0.0
    };
    let mut open = 0;
    for (i, o) in out.iter_mut().enumerate() {
        let sx = f64::from(x) + i as f64 * step;
        // The last sample sits on the right edge itself; it counts with the span that ends there.
        *o = spans.iter().any(|s| {
            sx >= f64::from(s.x0) && (sx < f64::from(s.x1) || (i == n - 1 && sx <= f64::from(s.x1)))
        });
        open += usize::from(*o);
    }
    open
}

fn merge(mut spans: Vec<Span>) -> Vec<Span> {
    if spans.len() < 2 {
        return spans;
    }
    spans.sort_by_key(|s| s.x0);
    let mut out: Vec<Span> = vec![spans[0]];
    for s in &spans[1..] {
        let last = out.last_mut().expect("not empty");
        if s.x0 <= last.x1 {
            last.x1 = last.x1.max(s.x1);
        } else {
            out.push(*s);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(x: i32, y: i32, width: i32, height: i32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    fn win(rect: Rect) -> StackedWindow {
        StackedWindow {
            rect,
            holds_snow: true,
        }
    }

    const SKY: [Rect; 1] = [Rect {
        x: 0,
        y: 0,
        width: 1920,
        height: 1160,
    }];

    #[test]
    fn a_lone_window_is_open_along_its_whole_top() {
        let s = visible_top_spans(&[win(r(100, 200, 400, 300))], &SKY, OPEN_BAND);
        assert_eq!(s, vec![vec![Span { x0: 100, x1: 500 }]]);
    }

    #[test]
    fn a_window_above_cuts_the_edge() {
        let s = visible_top_spans(
            &[win(r(100, 200, 400, 300)), win(r(250, 150, 100, 100))],
            &SKY,
            OPEN_BAND,
        );
        assert_eq!(
            s[0],
            vec![Span { x0: 100, x1: 250 }, Span { x0: 350, x1: 500 }]
        );
        assert_eq!(s[1], vec![Span { x0: 250, x1: 350 }]);
    }

    #[test]
    fn windows_below_or_clear_of_the_band_do_not_cut() {
        // Below the edge (y >= top) and entirely above the band.
        let s = visible_top_spans(
            &[
                win(r(100, 200, 400, 300)),
                win(r(150, 210, 50, 50)),
                win(r(300, 100, 50, 90)),
            ],
            &SKY,
            OPEN_BAND,
        );
        assert_eq!(s[0], vec![Span { x0: 100, x1: 500 }]);
    }

    #[test]
    fn non_holders_cover_but_hold_nothing() {
        let mut top = win(r(0, 0, 1920, 1160));
        top.holds_snow = false;
        let s = visible_top_spans(&[win(r(100, 200, 400, 300)), top], &SKY, OPEN_BAND);
        assert!(s[0].is_empty() && s[1].is_empty());
    }

    #[test]
    fn outside_the_sky_holds_nothing() {
        let s = visible_top_spans(
            &[win(r(100, 1, 400, 300)), win(r(1800, 300, 400, 300))],
            &SKY,
            OPEN_BAND,
        );
        assert!(s[0].is_empty());
        assert_eq!(s[1], vec![Span { x0: 1800, x1: 1920 }]);
    }

    #[test]
    fn mask_marks_open_samples() {
        let mut out = [false; 5];
        let n = fill_mask(&[Span { x0: 0, x1: 50 }], 0, 100, &mut out);
        assert_eq!(out, [true, true, false, false, false]);
        assert_eq!(n, 2);
        let n = fill_mask(&[Span { x0: 50, x1: 100 }], 0, 100, &mut out);
        assert_eq!(out, [false, false, true, true, true]);
        assert_eq!(n, 3);
    }
}
