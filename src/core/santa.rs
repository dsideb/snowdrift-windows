//! Santa's sleigh: his sprite sheet, his flights and where he is at a given
//! moment of one. Port of snowdrift-gnome's `src/core/santa.ts`; keep the two
//! in step.
//!
//! A flight is a straight line across a row of monitors at a random height in
//! the upper part of the sky, with a gentle sine bob, left to right or right
//! to left. The app draws him in each monitor's desktop layer that his
//! rectangle touches (src/overlay.rs, snow.hlsl), so he crosses from one
//! monitor to the next.

use super::rng::Rng;
use super::spans::Rect;

/// `assets/santa-sleigh.png`: one horizontal strip of equal frames, as
/// snowdrift-gnome's `data/sprites/santa-sleigh.json` describes it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpriteSheet {
    pub frames: u32,
    /// Source px, at `scale` (2 = authored at the 2× size).
    pub frame_width: u32,
    pub frame_height: u32,
    pub fps: f64,
    pub scale: f64,
}

pub const SANTA_SHEET: SpriteSheet = SpriteSheet {
    frames: 8,
    frame_width: 445,
    frame_height: 132,
    fps: 10.0,
    scale: 2.0,
};

/// The sprite sheet's PNG, embedded in the exe.
pub const SANTA_PNG: &[u8] = include_bytes!("../../assets/santa-sleigh.png");

/// The sprite sheet decoded to premultiplied BGRA (the GPU texture's
/// format), with its width and height. None if the PNG cannot be read.
pub fn sheet_bgra_premultiplied() -> Option<(u32, u32, Vec<u8>)> {
    let decoder = png::Decoder::new(std::io::Cursor::new(SANTA_PNG));
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
        return None;
    }
    buf.truncate(info.buffer_size());
    for px in buf.chunks_exact_mut(4) {
        let a = u16::from(px[3]);
        let pm = |c: u8| ((u16::from(c) * a + 127) / 255) as u8;
        let (r, g, b) = (pm(px[0]), pm(px[1]), pm(px[2]));
        px[0] = b;
        px[1] = g;
        px[2] = r;
    }
    Some((info.width, info.height, buf))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SantaParams {
    /// Average minutes between flights.
    pub interval: f64,
    /// Logical px per second at size SPEED_REFERENCE_SIZE in calm air; other sizes scale linearly.
    pub speed: f64,
    /// How much the wind along his path changes his speed (0 = not at all).
    pub wind: f64,
    /// Each flight picks a size (multiplier on the sheet's 1× size) in this range.
    pub size_min: f64,
    pub size_max: f64,
}

impl Default for SantaParams {
    /// The GNOME extension's schema defaults.
    fn default() -> Self {
        Self {
            interval: 5.0,
            speed: 180.0,
            wind: 0.25,
            size_min: 1.0,
            size_max: 1.5,
        }
    }
}

/// santa-speed is the speed at this size: a smaller (farther) Santa is slower.
pub const SPEED_REFERENCE_SIZE: f64 = 2.0;

pub mod limits {
    pub const INTERVAL: (f64, f64) = (0.1, 240.0);
    pub const SPEED: (f64, f64) = (20.0, 1000.0);
    pub const WIND: (f64, f64) = (0.0, 3.0);
    pub const SIZE: (f64, f64) = (0.25, 3.0);
}

pub fn sanitize_santa(p: SantaParams) -> SantaParams {
    let clamp = |v: f64, (lo, hi): (f64, f64), d: f64| {
        if v.is_finite() { v.clamp(lo, hi) } else { d }
    };
    let a = clamp(p.size_min, limits::SIZE, 1.0);
    let b = clamp(p.size_max, limits::SIZE, 2.0);
    SantaParams {
        interval: clamp(p.interval, limits::INTERVAL, 5.0),
        speed: clamp(p.speed, limits::SPEED, 180.0),
        wind: clamp(p.wind, limits::WIND, 0.5),
        size_min: a.min(b),
        size_max: a.max(b),
    }
}

/// A size for one flight, uniform in the range, and the speed that goes with
/// it, logical px/s.
pub fn flight_scale(params: &SantaParams, rng: &mut Rng) -> (f64, f64) {
    let size = params.size_min + (params.size_max - params.size_min) * rng.next_f64();
    (size, params.speed * size / SPEED_REFERENCE_SIZE)
}

/// Size Santa is drawn at, px: the sheet's 1× frame size times `size`,
/// rounded to whole pixels.
pub fn display_size(sheet: &SpriteSheet, size: f64) -> (i32, i32) {
    (
        ((f64::from(sheet.frame_width) / sheet.scale * size).round() as i32).max(1),
        ((f64::from(sheet.frame_height) / sheet.scale * size).round() as i32).max(1),
    )
}

/// Santa flies in this band of the work area's height, from the top (0) down.
pub const SKY_BAND: (f64, f64) = (0.06, 0.4);
/// Bob: amplitude as a share of Santa's height, and period, s.
pub const BOB_SHARE: f64 = 0.07;
pub const BOB_PERIOD: f64 = 2.2;

#[derive(Clone, Debug, PartialEq)]
pub struct Flight {
    /// Left edge at the start and top edge of the path (before the bob), px.
    pub x0: f64,
    pub y0: f64,
    /// 1 = left to right, -1 = right to left (sprite mirrored).
    pub dir: f64,
    /// px/s in calm air, and total px travelled: the flight ends after `distance`.
    pub speed: f64,
    pub distance: f64,
    pub width: i32,
    pub height: i32,
    pub bob_amp: f64,
    /// Bob phase at the start, radians.
    pub bob_phase: f64,
    /// The flight's size (for the wind's effect).
    pub size: f64,
    /// The areas the path crosses (indices into the `areas` given to plan_flight).
    pub crosses: Vec<usize>,
}

/// A monitor Santa may fly over: its work area (physical px) and its scale
/// (physical px per logical px).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub rect: Rect,
    pub scale: f64,
}

/// Plans one flight across `areas`: picks one at random, a height in its sky
/// band, then extends the path over every neighbouring area that the path's
/// height fits inside, so Santa crosses side-by-side monitors in one go. His
/// size and speed in px follow the scale of the monitor he starts on. None
/// when no area is tall enough for him.
pub fn plan_flight(areas: &[Area], params: &SantaParams, rng: &mut Rng) -> Option<Flight> {
    let (size, speed) = flight_scale(params, rng);
    let (lw, lh) = display_size(&SANTA_SHEET, size);
    let sized = |a: &Area| {
        let w = (f64::from(lw) * a.scale).round() as i32;
        let h = (f64::from(lh) * a.scale).round() as i32;
        let bob = (f64::from(h) * BOB_SHARE).round();
        (w, h, bob)
    };
    let fits: Vec<usize> = (0..areas.len())
        .filter(|&i| {
            let (_, h, bob) = sized(&areas[i]);
            let r = areas[i].rect;
            f64::from(r.height) >= f64::from(h) + 2.0 * bob && r.width > 0
        })
        .collect();
    if fits.is_empty() {
        return None;
    }
    let pick = ((rng.next_f64() * fits.len() as f64) as usize).min(fits.len() - 1);
    let start_index = fits[pick];
    let start = areas[start_index];
    let (width, height, bob_amp) = sized(&start);
    let s = start.rect;

    // Top of the path: somewhere in the sky band, kept inside the area with the bob.
    let lo = f64::from(s.y) + bob_amp + f64::from(s.height) * SKY_BAND.0;
    let hi = lo.max(
        (f64::from(s.y) + f64::from(s.height) * SKY_BAND.1)
            .min(f64::from(s.y + s.height - height) - bob_amp),
    );
    let y0 = (lo + (hi - lo) * rng.next_f64()).round();

    // Grow the span sideways over areas the path fits in vertically and that touch it.
    let mut left = s.x;
    let mut right = s.right();
    let mut crosses = vec![start_index];
    let mut grown = true;
    while grown {
        grown = false;
        for &i in &fits {
            if crosses.contains(&i) {
                continue;
            }
            let a = areas[i].rect;
            let inside = f64::from(a.y) <= y0 - bob_amp
                && f64::from(a.y + a.height) >= y0 + f64::from(height) + bob_amp;
            let touches = a.x <= right + 1 && a.right() >= left - 1;
            if !inside || !touches {
                continue;
            }
            left = left.min(a.x);
            right = right.max(a.right());
            crosses.push(i);
            grown = true;
        }
    }
    crosses.sort_unstable();

    let dir = if rng.next_f64() < 0.5 { 1.0 } else { -1.0 };
    Some(Flight {
        x0: if dir > 0.0 {
            f64::from(left - width)
        } else {
            f64::from(right)
        },
        y0,
        dir,
        speed: speed * start.scale,
        distance: f64::from(right - left + width),
        width,
        height,
        bob_amp,
        bob_phase: rng.next_f64() * std::f64::consts::TAU,
        size,
        crosses,
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    /// Top-left corner, whole px.
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    /// Sprite frame to show.
    pub frame: u32,
    /// Drawn mirrored (flying right to left).
    pub mirrored: bool,
}

/// Slowest Santa goes into a head wind, as a share of his calm-air speed.
pub const MIN_SPEED_SHARE: f64 = 0.25;

/// Santa's ground speed, px/s: his calm-air `speed` plus `factor` times the
/// wind along his heading (`wind` px/s, + = blowing left to right, as for the
/// front snow layer), scaled like his speed by size / SPEED_REFERENCE_SIZE. A
/// tail wind speeds him up, a head wind slows him down, never below
/// MIN_SPEED_SHARE of `speed`.
pub fn ground_speed(speed: f64, factor: f64, wind: f64, dir: f64, size: f64) -> f64 {
    let v = speed + factor * wind * dir * (size / SPEED_REFERENCE_SIZE);
    v.max(speed * MIN_SPEED_SHARE)
}

/// Where Santa is `t` seconds and `travelled` px into `flight`, and which
/// frame he shows. None once he has left the screen.
pub fn flight_pose(flight: &Flight, sheet: &SpriteSheet, t: f64, travelled: f64) -> Option<Pose> {
    if travelled >= flight.distance {
        return None;
    }
    let bob = (std::f64::consts::TAU * t / BOB_PERIOD + flight.bob_phase).sin();
    Some(Pose {
        x: (flight.x0 + flight.dir * travelled.max(0.0)).round() as i32,
        y: (flight.y0 + flight.bob_amp * bob).round() as i32,
        width: flight.width,
        height: flight.height,
        frame: ((t.max(0.0) * sheet.fps).floor() as u32) % sheet.frames,
        mirrored: flight.dir < 0.0,
    })
}

/// Seconds until the next flight: between half and one and a half times the
/// average interval, so flights do not come like clockwork.
pub fn next_flight_delay(interval_minutes: f64, rng: &mut Rng) -> f64 {
    interval_minutes * 60.0 * (0.5 + rng.next_f64())
}

/// Switching Santa on sends him on a flight this soon, s (handy for testing).
pub const FIRST_FLIGHT_SOON_SECONDS: f64 = 3.0;
/// No monitor could take a flight (all paused or too small): try again this
/// much later, s.
pub const RETRY_SECONDS: f64 = 30.0;

/// Santa between and during flights.
pub struct Santa {
    params: SantaParams,
    rng: Rng,
    /// Seconds until the next flight starts (while not flying).
    wait: f64,
    flight: Option<(Flight, f64, f64)>,
}

impl Santa {
    /// The first flight comes after half a usual wait, or `soon`
    /// (FIRST_FLIGHT_SOON_SECONDS) when he was just switched on.
    pub fn new(params: SantaParams, seed: u32, soon: bool) -> Self {
        let params = sanitize_santa(params);
        let mut rng = Rng::new(seed);
        let wait = if soon {
            FIRST_FLIGHT_SOON_SECONDS
        } else {
            next_flight_delay(params.interval, &mut rng) / 2.0
        };
        Self {
            params,
            rng,
            wait,
            flight: None,
        }
    }

    /// New settings. A shorter interval brings the next flight closer.
    pub fn set_params(&mut self, params: SantaParams) {
        let params = sanitize_santa(params);
        if self.flight.is_none() && params.interval < self.params.interval {
            self.wait = self
                .wait
                .min(next_flight_delay(params.interval, &mut self.rng) / 2.0);
        }
        self.params = params;
    }

    pub fn flying(&self) -> bool {
        self.flight.is_some()
    }

    /// Seconds until the next flight, while not flying.
    pub fn wait(&self) -> f64 {
        if self.flight.is_some() {
            0.0
        } else {
            self.wait
        }
    }

    /// The current flight, if any.
    pub fn flight(&self) -> Option<&Flight> {
        self.flight.as_ref().map(|f| &f.0)
    }

    /// Ends the flight in progress (the next one is scheduled as usual).
    pub fn land(&mut self) {
        if self.flight.take().is_some() {
            self.wait = next_flight_delay(self.params.interval, &mut self.rng);
        }
    }

    /// Advances `dt` seconds with the wind at `wind` px/s (logical, + = to the
    /// right). Between flights, starts one over `areas` when the wait is over.
    /// Returns where he is, or None when he is not in the sky.
    pub fn step(&mut self, dt: f64, wind: f64, areas: &[Area]) -> Option<Pose> {
        let dt = dt.max(0.0);
        if self.flight.is_none() {
            self.wait -= dt;
            if self.wait > 0.0 {
                return None;
            }
            match plan_flight(areas, &self.params, &mut self.rng) {
                Some(f) => self.flight = Some((f, 0.0, 0.0)),
                None => {
                    self.wait = RETRY_SECONDS;
                    return None;
                }
            }
            // The flight starts now: no time has passed in it yet.
            let (f, t, d) = self.flight.as_ref()?;
            return flight_pose(f, &SANTA_SHEET, *t, *d);
        }
        let (f, t, d) = self.flight.as_mut()?;
        // Wind px are logical; his speed is in the px of his start monitor.
        let scale = f.speed / (self.params.speed * f.size / SPEED_REFERENCE_SIZE).max(1e-9);
        let v = ground_speed(f.speed, self.params.wind * scale, wind, f.dir, f.size);
        *t += dt;
        *d += v * dt;
        let pose = flight_pose(f, &SANTA_SHEET, *t, *d);
        if pose.is_none() {
            self.land();
        }
        pose
    }
}

/// Which snow layer slots go over Santa: the front (nearest) one, slot
/// `layers - 1`, as in snowdrift-gnome's santaLayerMasks().
pub fn front_slot(layers: usize) -> usize {
    layers.clamp(1, 4) - 1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(x: i32, y: i32, w: i32, h: i32) -> Area {
        Area {
            rect: Rect {
                x,
                y,
                width: w,
                height: h,
            },
            scale: 1.0,
        }
    }

    #[test]
    fn png_matches_the_sheet() {
        // IHDR: width and height, big-endian, at bytes 16..24.
        let w = u32::from_be_bytes(SANTA_PNG[16..20].try_into().unwrap());
        let h = u32::from_be_bytes(SANTA_PNG[20..24].try_into().unwrap());
        assert_eq!(w, SANTA_SHEET.frames * SANTA_SHEET.frame_width);
        assert_eq!(h, SANTA_SHEET.frame_height);
    }

    #[test]
    fn sheet_decodes_premultiplied() {
        let (w, h, px) = sheet_bgra_premultiplied().expect("decodes");
        assert_eq!((w, h), (3560, 132));
        assert_eq!(px.len(), (w * h * 4) as usize);
        assert!(
            px.chunks_exact(4)
                .all(|p| p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3])
        );
        assert!(px.chunks_exact(4).any(|p| p[3] == 255));
    }

    #[test]
    fn display_size_rounds_the_half_pixel() {
        assert_eq!(display_size(&SANTA_SHEET, 1.0), (223, 66));
        assert_eq!(display_size(&SANTA_SHEET, 2.0), (445, 132));
    }

    #[test]
    fn sanitize_orders_and_clamps() {
        let p = sanitize_santa(SantaParams {
            interval: 0.0,
            speed: f64::NAN,
            wind: 9.0,
            size_min: 2.5,
            size_max: 0.1,
        });
        assert_eq!(p.interval, 0.1);
        assert_eq!(p.speed, 180.0);
        assert_eq!(p.wind, 3.0);
        assert_eq!((p.size_min, p.size_max), (0.25, 2.5));
    }

    #[test]
    fn flight_crosses_side_by_side_monitors() {
        let areas = [area(0, 0, 1920, 1160), area(1920, 0, 1920, 1160)];
        let mut rng = Rng::new(3);
        for _ in 0..50 {
            let f = plan_flight(&areas, &SantaParams::default(), &mut rng).unwrap();
            assert_eq!(f.crosses, vec![0, 1]);
            assert_eq!(f.distance, f64::from(3840 + f.width));
            let top = f.y0 - f.bob_amp;
            assert!(top >= 0.0 && f.y0 + f64::from(f.height) + f.bob_amp <= 1160.0 * 0.4 + 200.0);
        }
    }

    #[test]
    fn flight_skips_monitors_stacked_above() {
        let areas = [area(0, 0, 1920, 1080), area(0, 1080, 1920, 1080)];
        let mut rng = Rng::new(9);
        for _ in 0..20 {
            let f = plan_flight(&areas, &SantaParams::default(), &mut rng).unwrap();
            assert_eq!(f.crosses.len(), 1);
        }
    }

    #[test]
    fn no_flight_without_room() {
        let mut rng = Rng::new(1);
        assert!(plan_flight(&[area(0, 0, 800, 50)], &SantaParams::default(), &mut rng).is_none());
        assert!(plan_flight(&[], &SantaParams::default(), &mut rng).is_none());
    }

    #[test]
    fn wind_changes_his_pace_but_never_stops_him() {
        assert_eq!(ground_speed(180.0, 0.5, 120.0, 1.0, 2.0), 240.0);
        assert_eq!(ground_speed(180.0, 0.5, 120.0, -1.0, 2.0), 120.0);
        assert_eq!(ground_speed(180.0, 3.0, 1000.0, -1.0, 2.0), 45.0);
    }

    #[test]
    fn a_flight_starts_ends_and_the_next_is_scheduled() {
        let areas = [area(0, 0, 1000, 800)];
        let mut s = Santa::new(SantaParams::default(), 5, true);
        assert!(s.step(2.9, 0.0, &areas).is_none());
        let first = s.step(0.2, 0.0, &areas).expect("flying");
        assert!(s.flying());
        let f = s.flight().unwrap().clone();
        assert_eq!(first.mirrored, f.dir < 0.0);
        let mut last = first;
        let mut n = 0;
        while let Some(p) = s.step(1.0 / 30.0, 0.0, &areas) {
            assert!((p.x - last.x).abs() <= 10, "smooth: {} -> {}", last.x, p.x);
            last = p;
            n += 1;
            assert!(n < 30 * 60, "never lands");
        }
        assert!(!s.flying());
        let w = s.wait();
        assert!((150.0..=450.0).contains(&w), "{w}");
        // He crossed the whole span at about his calm-air speed.
        let secs = f64::from(n) / 30.0;
        assert!((secs - f.distance / f.speed).abs() < 0.2, "{secs}");
    }

    #[test]
    fn frames_cycle_at_the_sheet_rate() {
        let f = Flight {
            x0: 0.0,
            y0: 0.0,
            dir: 1.0,
            speed: 100.0,
            distance: 1e6,
            width: 10,
            height: 10,
            bob_amp: 0.0,
            bob_phase: 0.0,
            size: 1.0,
            crosses: vec![0],
        };
        assert_eq!(flight_pose(&f, &SANTA_SHEET, 0.05, 0.0).unwrap().frame, 0);
        assert_eq!(flight_pose(&f, &SANTA_SHEET, 0.15, 0.0).unwrap().frame, 1);
        assert_eq!(flight_pose(&f, &SANTA_SHEET, 0.85, 0.0).unwrap().frame, 0);
    }

    #[test]
    fn front_slot_is_the_nearest_layer() {
        assert_eq!(front_slot(4), 3);
        assert_eq!(front_slot(1), 0);
        assert_eq!(front_slot(0), 0);
    }
}
