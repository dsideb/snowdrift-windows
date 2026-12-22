//! When to try again after an error that may pass, such as a graphics driver
//! that is being replaced: soon at first, then less often, and not for ever.

/// The first wait, s; each failure in a row doubles it.
const FIRST_WAIT: f64 = 0.25;
/// The longest wait, s.
const LONGEST_WAIT: f64 = 5.0;
/// Failures that go on for this long are not going to pass, s.
const GIVE_UP: f64 = 120.0;
/// A failure this long after the last one starts a new series, s.
const CALM: f64 = 60.0;

#[derive(Clone, Copy, Debug, Default)]
pub struct Retry {
    /// The current series: its first and last failure (s) and the next wait.
    series: Option<(f64, f64, f64)>,
}

impl Retry {
    /// Something failed at `now` (s): how long to wait before the next try,
    /// or None once the failures have gone on for too long.
    pub fn failed(&mut self, now: f64) -> Option<f64> {
        let (first, wait) = match self.series {
            Some((first, last, wait)) if now - last < CALM => (first, wait),
            _ => (now, FIRST_WAIT),
        };
        self.series = Some((first, now, (wait * 2.0).min(LONGEST_WAIT)));
        (now - first < GIVE_UP).then_some(wait)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_longer_each_time_then_gives_up() {
        let mut r = Retry::default();
        let mut now = 10.0;
        let mut waits = Vec::new();
        while let Some(w) = r.failed(now) {
            waits.push(w);
            now += w;
        }
        assert_eq!(waits[..6], [0.25, 0.5, 1.0, 2.0, 4.0, 5.0]);
        assert!(waits[5..].iter().all(|&w| w == LONGEST_WAIT));
        assert!((GIVE_UP..GIVE_UP + LONGEST_WAIT).contains(&(now - 10.0)));
    }

    #[test]
    fn a_calm_spell_starts_over() {
        let mut r = Retry::default();
        for t in 0..5 {
            r.failed(f64::from(t));
        }
        assert_eq!(r.failed(4.0 + CALM), Some(FIRST_WAIT));
        // Hours apart, it never gives up.
        assert_eq!(r.failed(10_000.0), Some(FIRST_WAIT));
    }

    #[test]
    fn an_error_on_every_frame_gives_up_too() {
        // Each rebuild works but the first frame after it fails.
        let mut r = Retry::default();
        let mut now = 0.0;
        while let Some(w) = r.failed(now) {
            now += w + 0.03;
            assert!(now < 2.0 * GIVE_UP);
        }
    }
}
