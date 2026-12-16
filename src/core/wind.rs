//! The wind: a smoothed random process plus occasional gusts.
//! Started as a port of snowdrift-gnome's `src/core/wind.ts`; the two are not
//! kept in step.
//!
//! Base wind: an Ornstein-Uhlenbeck process (mean-reverting random walk), so it
//! wanders smoothly around a slowly drifting prevailing direction instead of
//! jittering. Gusts: Poisson-timed events with a sin² envelope, mostly blowing
//! the same way as the base wind.
//!
//! The result is a horizontal speed in logical px/s for the front snow layer;
//! the snow field scales it per layer. `advance_to()` takes absolute time, so
//! several monitors' frame loops can call it in any order and the wind is only
//! stepped once per instant.

use super::rng::Rng;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindParams {
    /// false: `speed()` is always 0.
    pub enabled: bool,
    /// Typical wind speed at the front layer, px/s (>= 0).
    pub strength: f64,
    /// Average number of gusts per minute (>= 0).
    pub gusts_per_minute: f64,
    /// Average gust length in seconds (> 0).
    pub gust_seconds: f64,
    /// How unpredictable the wind is, 0..2. 1 = the default wandering wind,
    /// 0 = a steady breeze from one side, above 1 wider and faster swings.
    pub randomness: f64,
}

impl Default for WindParams {
    fn default() -> Self {
        Self {
            enabled: true,
            strength: 40.0,
            gusts_per_minute: 2.0,
            gust_seconds: 4.0,
            randomness: 1.0,
        }
    }
}

pub const MAX_RANDOMNESS: f64 = 2.0;
/// Steady wind at randomness 0, in units of strength (about the RMS of the default base).
const STEADY: f64 = 0.75;
/// Seconds for the base wind to forget about half of its current value.
const BASE_HALF_LIFE: f64 = 6.0;
/// Seconds for the prevailing direction to change noticeably.
const PREVAILING_HALF_LIFE: f64 = 60.0;
/// Steps longer than this (sleep, long stall) restart smoothly instead of jumping.
const MAX_STEP: f64 = 0.25;

pub struct Wind {
    params: WindParams,
    rng: Rng,
    time: Option<f64>,
    prevailing: f64,
    base: f64,
    gust_start: f64,
    gust_length: f64,
    gust_amplitude: f64,
    current: f64,
}

impl Wind {
    pub fn new(params: WindParams, mut rng: Rng) -> Self {
        let prevailing = rng.gaussian() * 0.6;
        Self {
            params,
            rng,
            time: None,
            prevailing,
            base: prevailing,
            gust_start: 0.0,
            gust_length: 0.0,
            gust_amplitude: 0.0,
            current: 0.0,
        }
    }

    pub fn set_params(&mut self, params: WindParams) {
        self.params = params;
        if !params.enabled {
            self.current = 0.0;
        }
    }

    /// Current horizontal speed, px/s, positive to the right.
    pub fn speed(&self) -> f64 {
        self.current
    }

    /// Whether a gust is blowing at the last advanced time.
    pub fn gusting(&self) -> bool {
        self.gust_amplitude != 0.0
    }

    /// Steps the wind to absolute time `seconds`. The same or an earlier time does nothing.
    pub fn advance_to(&mut self, seconds: f64) {
        let Some(prev) = self.time else {
            self.time = Some(seconds);
            self.update(0.0);
            return;
        };
        let dt = seconds - prev;
        if dt.is_nan() || dt <= 0.0 {
            return;
        }
        self.time = Some(seconds);
        self.update(dt.min(MAX_STEP));
    }

    fn update(&mut self, dt: f64) {
        let p = self.params;
        let r = clamp_randomness(p.randomness);
        let wander = r.min(1.0);
        let time = self.time.unwrap_or(0.0);
        let side = if self.prevailing >= 0.0 { 1.0 } else { -1.0 };
        let steady = side * (1.0 - wander) * STEADY;
        self.prevailing = ou(
            self.prevailing,
            steady,
            0.6 * wander,
            PREVAILING_HALF_LIFE,
            dt,
            &mut self.rng,
        );
        self.base = ou(
            self.base,
            self.prevailing,
            0.45 * r,
            BASE_HALF_LIFE / r.max(1.0),
            dt,
            &mut self.rng,
        );

        if self.gust_amplitude != 0.0 && time - self.gust_start >= self.gust_length {
            self.gust_amplitude = 0.0;
        }
        if self.gust_amplitude == 0.0 && p.gusts_per_minute > 0.0 && dt > 0.0 {
            let chance = 1.0 - (-p.gusts_per_minute / 60.0 * dt).exp();
            if self.rng.next_f64() < chance {
                self.start_gust(time, p.gust_seconds, r);
            }
        }

        let mut gust = 0.0;
        if self.gust_amplitude != 0.0 {
            let phase = ((time - self.gust_start) / self.gust_length).clamp(0.0, 1.0);
            let envelope = (std::f64::consts::PI * phase).sin();
            gust = self.gust_amplitude * envelope * envelope;
        }
        self.current = if p.enabled {
            (self.base + gust) * p.strength.max(0.0)
        } else {
            0.0
        };
    }

    fn start_gust(&mut self, time: f64, gust_seconds: f64, r: f64) {
        let length = gust_seconds.max(0.5) * (1.0 + 0.8 * r * (self.rng.next_f64() - 0.5)).max(0.3);
        let same_way = self.rng.next_f64() < 1.0 - 0.2 * r.min(1.0);
        let side = if self.base >= 0.0 { 1.0 } else { -1.0 };
        let direction = side * if same_way { 1.0 } else { -1.0 };
        self.gust_start = time;
        self.gust_length = length;
        self.gust_amplitude = direction * (1.75 + 1.5 * r * (self.rng.next_f64() - 0.5));
    }
}

/// `randomness` clamped to 0..MAX_RANDOMNESS (1 if not a number).
pub fn clamp_randomness(r: f64) -> f64 {
    if r.is_finite() {
        r.clamp(0.0, MAX_RANDOMNESS)
    } else {
        1.0
    }
}

/// One exact step of an Ornstein-Uhlenbeck process: reverts `x` towards `mean`
/// with the given half-life, stationary standard deviation `sigma`. Exact for
/// any dt, so the frame rate does not change the wind's character.
pub fn ou(x: f64, mean: f64, sigma: f64, half_life: f64, dt: f64, rng: &mut Rng) -> f64 {
    if dt <= 0.0 {
        return x;
    }
    let decay = (-std::f64::consts::LN_2 / half_life * dt).exp();
    mean + (x - mean) * decay + sigma * (1.0 - decay * decay).sqrt() * rng.gaussian()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(params: WindParams, seconds: f64, fps: f64, seed: u32) -> Vec<f64> {
        let mut w = Wind::new(params, Rng::new(seed));
        let n = (seconds * fps) as usize;
        (0..=n)
            .map(|i| {
                w.advance_to(i as f64 / fps);
                w.speed()
            })
            .collect()
    }

    #[test]
    fn disabled_wind_is_still() {
        let p = WindParams {
            enabled: false,
            ..Default::default()
        };
        assert!(run(p, 60.0, 30.0, 1).iter().all(|&s| s == 0.0));
    }

    #[test]
    fn typical_speed_is_about_strength() {
        let p = WindParams::default();
        let xs = run(p, 3600.0, 10.0, 3);
        let rms = (xs.iter().map(|x| x * x).sum::<f64>() / xs.len() as f64).sqrt();
        assert!(rms > 0.4 * p.strength && rms < 2.5 * p.strength, "{rms}");
    }

    #[test]
    fn wind_is_smooth() {
        // At 60 fps no frame-to-frame change above a few px/s outside gusts.
        let xs = run(
            WindParams {
                gusts_per_minute: 0.0,
                ..Default::default()
            },
            120.0,
            60.0,
            5,
        );
        let worst = xs
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0, f64::max);
        assert!(worst < 5.0, "{worst}");
    }

    #[test]
    fn earlier_or_same_time_does_nothing() {
        let mut w = Wind::new(WindParams::default(), Rng::new(9));
        w.advance_to(1.0);
        w.advance_to(2.0);
        let s = w.speed();
        w.advance_to(2.0);
        w.advance_to(1.5);
        assert_eq!(s, w.speed());
    }

    #[test]
    fn gusts_happen_at_about_the_set_rate() {
        let p = WindParams {
            gusts_per_minute: 6.0,
            ..Default::default()
        };
        let mut w = Wind::new(p, Rng::new(11));
        let (mut gusts, mut was) = (0, false);
        for i in 0..(600 * 30) {
            w.advance_to(f64::from(i) / 30.0);
            if w.gusting() && !was {
                gusts += 1;
            }
            was = w.gusting();
        }
        // 10 minutes at 6/min, minus time spent inside gusts.
        assert!((25..=70).contains(&gusts), "{gusts}");
    }
}
