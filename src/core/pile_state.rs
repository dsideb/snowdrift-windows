//! Pile heights kept across restarts: the bottom pile of each monitor and the
//! snow on each window top, as plain data and the text they are saved as. The
//! app side (`piles_file.rs`) reads and writes the file and decides what
//! still applies: a monitor pile comes back on the same display at the same
//! width, a window's snow on the same window, still open at the same place,
//! since the same Windows start.
//!
//! The file is small (256 values per monitor, 64 per window top, 0.1 px
//! steps, empty piles left out) and rewritten whole, never appended.

use super::ledges::EMPTY;
use super::spans::Rect;

const HEADER: &str = "snowdrift-piles 1";

#[derive(Clone, Debug, PartialEq, Default)]
pub struct SavedPiles {
    /// When Windows started, Unix seconds: window handles and process ids
    /// only mean something until the next restart.
    pub boot: i64,
    pub monitors: Vec<SavedMonitor>,
    pub windows: Vec<SavedWindow>,
}

/// A monitor's bottom pile.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedMonitor {
    /// The n of its `\\.\DISPLAYn` device name.
    pub number: u32,
    /// Its width, logical px (rounded).
    pub width: u32,
    /// The heightmap's heights, px (the floor not included).
    pub heights: Vec<f32>,
}

/// The snow on a window top.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedWindow {
    /// The window handle.
    pub id: u64,
    /// Its process id.
    pub pid: u32,
    /// Its frame, physical px.
    pub rect: Rect,
    pub heights: Vec<f32>,
}

/// Two boot times this close are the same Windows session, s (the boot time
/// is worked out from the clock and the uptime, so it wobbles a little).
pub const SAME_BOOT: i64 = 60;

impl SavedPiles {
    /// The monitor pile saved for display `number` at `width` logical px.
    pub fn monitor(&self, number: u32, width: f64) -> Option<&[f32]> {
        self.monitors
            .iter()
            .find(|m| m.number == number && f64::from(m.width) == width.round())
            .map(|m| m.heights.as_slice())
    }

    pub fn same_boot(&self, boot: i64) -> bool {
        (self.boot - boot).abs() <= SAME_BOOT
    }

    pub fn to_text(&self) -> String {
        let mut out = format!("{HEADER}\nboot {}\n", self.boot);
        for m in &self.monitors {
            out.push_str(&format!("monitor {} {}", m.number, m.width));
            push_heights(&mut out, &m.heights);
        }
        for w in &self.windows {
            let r = w.rect;
            out.push_str(&format!(
                "window {} {} {} {} {} {}",
                w.id, w.pid, r.x, r.y, r.width, r.height
            ));
            push_heights(&mut out, &w.heights);
        }
        out
    }

    /// Reads `to_text`'s output; None if it is not that (another version,
    /// damaged). Lines it cannot read are skipped.
    pub fn from_text(text: &str) -> Option<SavedPiles> {
        let mut lines = text.lines();
        if lines.next()?.trim() != HEADER {
            return None;
        }
        let mut saved = SavedPiles::default();
        for line in lines {
            let mut words = line.split_ascii_whitespace();
            match words.next() {
                Some("boot") => saved.boot = words.next()?.parse().ok()?,
                Some("monitor") => {
                    let (Some(number), Some(width)) = (num(words.next()), num(words.next())) else {
                        continue;
                    };
                    if let Some(heights) = heights(words) {
                        saved.monitors.push(SavedMonitor {
                            number,
                            width,
                            heights,
                        });
                    }
                }
                Some("window") => {
                    let head: Vec<Option<i64>> = (0..6).map(|_| num(words.next())).collect();
                    let [
                        Some(id),
                        Some(pid),
                        Some(x),
                        Some(y),
                        Some(width),
                        Some(height),
                    ] = head[..]
                    else {
                        continue;
                    };
                    let (Ok(id), Ok(pid), Ok(x), Ok(y), Ok(width), Ok(height)) = (
                        u64::try_from(id),
                        u32::try_from(pid),
                        i32::try_from(x),
                        i32::try_from(y),
                        i32::try_from(width),
                        i32::try_from(height),
                    ) else {
                        continue;
                    };
                    if let Some(heights) = heights(words) {
                        saved.windows.push(SavedWindow {
                            id,
                            pid,
                            rect: Rect {
                                x,
                                y,
                                width,
                                height,
                            },
                            heights,
                        });
                    }
                }
                _ => {}
            }
        }
        Some(saved)
    }
}

/// Whether a pile has snow worth saving.
pub fn worth_saving(heights: &[f32]) -> bool {
    heights.iter().any(|&h| h > EMPTY)
}

fn push_heights(out: &mut String, heights: &[f32]) {
    for &h in heights {
        let h = if h.is_finite() { h.max(0.0) } else { 0.0 };
        // 0.1 px steps; "0" rather than "0.0" for the many empty samples.
        let r = (h * 10.0).round() / 10.0;
        if r == 0.0 {
            out.push_str(" 0");
        } else {
            out.push_str(&format!(" {r}"));
        }
    }
    out.push('\n');
}

fn num<T: std::str::FromStr>(word: Option<&str>) -> Option<T> {
    word?.parse().ok()
}

/// The rest of a line as heights; None if any is not a finite number >= 0.
fn heights<'a>(words: impl Iterator<Item = &'a str>) -> Option<Vec<f32>> {
    let v: Vec<f32> = words
        .map(|w| w.parse::<f32>().ok().filter(|h| h.is_finite() && *h >= 0.0))
        .collect::<Option<_>>()?;
    (!v.is_empty()).then_some(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> SavedPiles {
        SavedPiles {
            boot: 1_765_000_000,
            monitors: vec![SavedMonitor {
                number: 2,
                width: 1920,
                heights: vec![0.0, 1.25, 40.0],
            }],
            windows: vec![SavedWindow {
                id: 0x0001_02a4,
                pid: 4242,
                rect: Rect {
                    x: -1900,
                    y: 30,
                    width: 800,
                    height: 600,
                },
                heights: vec![3.0, 0.0],
            }],
        }
    }

    #[test]
    fn round_trips_at_a_tenth_of_a_pixel() {
        let back = SavedPiles::from_text(&sample().to_text()).unwrap();
        let mut want = sample();
        want.monitors[0].heights[1] = 1.3;
        assert_eq!(back, want);
    }

    #[test]
    fn finds_a_monitor_by_display_and_width() {
        let s = sample();
        assert!(s.monitor(2, 1920.2).is_some());
        assert!(s.monitor(2, 1600.0).is_none());
        assert!(s.monitor(1, 1920.0).is_none());
    }

    #[test]
    fn same_boot_allows_clock_wobble() {
        let s = sample();
        assert!(s.same_boot(s.boot + 20));
        assert!(!s.same_boot(s.boot + 3600));
    }

    #[test]
    fn rejects_other_files_and_skips_bad_lines() {
        assert!(SavedPiles::from_text("snowdrift-piles 2\n").is_none());
        assert!(SavedPiles::from_text("").is_none());
        let s = SavedPiles::from_text(
            "snowdrift-piles 1\nboot 5\nmonitor 1 1920 1 NaN 2\nmonitor x\nwindow 1 2 3\nmonitor 1 1920 4 5\n",
        )
        .unwrap();
        assert_eq!(s.boot, 5);
        assert_eq!(s.monitors.len(), 1);
        assert_eq!(s.monitors[0].heights, vec![4.0, 5.0]);
        assert!(s.windows.is_empty());
    }

    #[test]
    fn empty_piles_are_not_worth_saving() {
        assert!(!worth_saving(&[0.0, 0.01]));
        assert!(worth_saving(&[0.0, 2.0]));
    }
}
