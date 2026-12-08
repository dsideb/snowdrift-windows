//! Realistic style: the outlines of big, sharp flakes (see ps_particle).
//!
//! A real snowflake in light snow is mostly an aggregate: a loose clump of
//! small branched ice crystals with a denser middle. Drawn as a soft round
//! spot it reads as a blob; drawn with its thin arms it reads as snow. These
//! tiles are made here at startup (our own procedural shapes, nothing
//! stored), each a coverage mask with its mip chain, and the shader picks
//! one per flake, turns and tilts it, and smears it along the flake's
//! motion streak. Small or blurred flakes keep the soft spot.

use super::rng::Rng;

/// Tile side (texels) at mip 0.
pub const TILE: usize = 128;
/// Number of tiles.
pub const COUNT: usize = 32;
/// Half the tile's side in flake diameters: the tile covers
/// [-EXTENT, EXTENT] around the flake's centre.
pub const EXTENT: f64 = 0.6;
/// Seed of the shapes the app draws.
pub const SEED: u32 = 0x5eed;

/// The tiles, mip 0 first: `levels[m]` holds all tiles of mip `m`, tile
/// after tile, each `(TILE >> m)²` bytes.
pub struct Shapes {
    pub levels: Vec<Vec<u8>>,
    /// Mean fill: the tiles' coverage over the area of a disc one diameter
    /// wide (the soft spot's light is scaled the same way).
    pub fill: f64,
}

/// One stroke of a shape: a capsule from `a` to `b` (flake diameters),
/// half `width` wide, at `level` coverage. A dot is a capsule with a == b.
#[derive(Clone, Copy)]
struct Stroke {
    a: (f64, f64),
    b: (f64, f64),
    width: f64,
    level: f64,
}

fn range(rng: &mut Rng, lo: f64, hi: f64) -> f64 {
    lo + (hi - lo) * rng.next_f64()
}

fn polar(r: f64, angle: f64) -> (f64, f64) {
    (r * angle.cos(), r * angle.sin())
}

fn add(p: (f64, f64), q: (f64, f64)) -> (f64, f64) {
    (p.0 + q.0, p.1 + q.1)
}

/// A small six-armed crystal with a few side branches.
fn crystal(
    rng: &mut Rng,
    out: &mut Vec<Stroke>,
    centre: (f64, f64),
    radius: f64,
    width: f64,
    level: f64,
) {
    let turn = range(rng, 0.0, std::f64::consts::PI / 3.0);
    for k in 0..6 {
        let angle = turn + k as f64 * std::f64::consts::PI / 3.0 + range(rng, -0.12, 0.12);
        let len = radius * range(rng, 0.55, 1.0);
        let tip = add(centre, polar(len, angle));
        out.push(Stroke {
            a: centre,
            b: tip,
            width,
            level,
        });
        // Side branches, in pairs, angled out towards the tip.
        let pairs = if radius > 0.1 {
            1 + (rng.next_f64() * 2.0) as usize
        } else {
            0
        };
        for _ in 0..pairs {
            let at = add(centre, polar(len * range(rng, 0.35, 0.75), angle));
            let side = len * range(rng, 0.25, 0.45);
            for s in [-1.0, 1.0] {
                out.push(Stroke {
                    a: at,
                    b: add(at, polar(side, angle + s * std::f64::consts::PI / 3.0)),
                    width: width * 0.8,
                    level,
                });
            }
        }
    }
}

fn dot(out: &mut Vec<Stroke>, at: (f64, f64), radius: f64, level: f64) {
    out.push(Stroke {
        a: at,
        b: at,
        width: radius,
        level,
    });
}

/// An aggregate: crystals clumped round a denser middle.
fn aggregate(rng: &mut Rng, out: &mut Vec<Stroke>) {
    let n = 5 + (rng.next_f64() * 7.0) as usize;
    for _ in 0..n {
        let at = polar(
            rng.next_f64().sqrt() * 0.27,
            range(rng, 0.0, std::f64::consts::TAU),
        );
        let radius = range(rng, 0.1, 0.23);
        let width = range(rng, 0.011, 0.018);
        let level = range(rng, 0.6, 1.0);
        crystal(rng, out, at, radius, width, level);
    }
    for _ in 0..3 + (rng.next_f64() * 4.0) as usize {
        let at = polar(
            rng.next_f64().sqrt() * 0.16,
            range(rng, 0.0, std::f64::consts::TAU),
        );
        dot(out, at, range(rng, 0.04, 0.1), range(rng, 0.2, 0.45));
    }
}

/// A rimed flake: a few crystals furred with small frozen droplets.
fn rimed(rng: &mut Rng, out: &mut Vec<Stroke>) {
    let mut arms = Vec::new();
    for _ in 0..3 + (rng.next_f64() * 3.0) as usize {
        let at = polar(
            rng.next_f64().sqrt() * 0.2,
            range(rng, 0.0, std::f64::consts::TAU),
        );
        let (radius, width, level) = (
            range(rng, 0.12, 0.25),
            range(rng, 0.014, 0.02),
            range(rng, 0.6, 0.9),
        );
        crystal(rng, &mut arms, at, radius, width, level);
    }
    for _ in 0..24 + (rng.next_f64() * 20.0) as usize {
        let s = arms[(rng.next_f64() * arms.len() as f64) as usize % arms.len()];
        let t = rng.next_f64();
        let on = (s.a.0 + (s.b.0 - s.a.0) * t, s.a.1 + (s.b.1 - s.a.1) * t);
        let jitter = (range(rng, -0.03, 0.03), range(rng, -0.03, 0.03));
        dot(
            out,
            add(on, jitter),
            range(rng, 0.015, 0.035),
            range(rng, 0.5, 0.9),
        );
    }
    out.extend(arms);
    dot(
        out,
        (0.0, 0.0),
        range(rng, 0.08, 0.14),
        range(rng, 0.3, 0.5),
    );
}

/// A graupel pellet: a lumpy ball.
fn graupel(rng: &mut Rng, out: &mut Vec<Stroke>) {
    for _ in 0..6 + (rng.next_f64() * 6.0) as usize {
        let at = polar(
            rng.next_f64().sqrt() * 0.2,
            range(rng, 0.0, std::f64::consts::TAU),
        );
        dot(out, at, range(rng, 0.12, 0.2), range(rng, 0.2, 0.45));
    }
}

/// Centres the shape and scales it to one diameter across.
fn normalize(strokes: &mut [Stroke]) {
    let n = (2 * strokes.len()) as f64;
    let c = strokes.iter().fold((0.0, 0.0), |c, s| {
        (c.0 + (s.a.0 + s.b.0) / n, c.1 + (s.a.1 + s.b.1) / n)
    });
    let reach = strokes
        .iter()
        .flat_map(|s| {
            [s.a, s.b].map(|p| ((p.0 - c.0).powi(2) + (p.1 - c.1).powi(2)).sqrt() + s.width)
        })
        .fold(1e-6, f64::max);
    let k = 0.5 / reach;
    let at = |p: (f64, f64)| ((p.0 - c.0) * k, (p.1 - c.1) * k);
    for s in strokes {
        s.a = at(s.a);
        s.b = at(s.b);
        s.width *= k;
    }
}

/// Coverage of one tile: strokes combined as layers of light (a + b - ab),
/// each anti-aliased over a texel.
fn rasterize(strokes: &[Stroke]) -> Vec<f32> {
    let texel = 2.0 * EXTENT / TILE as f64;
    let mut cover = vec![0.0f32; TILE * TILE];
    for s in strokes {
        let reach = s.width + texel;
        let lo = |v: f64| (((v - reach + EXTENT) / texel).floor().max(0.0)) as usize;
        let hi = |v: f64| (((v + reach + EXTENT) / texel).ceil().min(TILE as f64)) as usize;
        let (x0, x1) = (lo(s.a.0.min(s.b.0)), hi(s.a.0.max(s.b.0)));
        let (y0, y1) = (lo(s.a.1.min(s.b.1)), hi(s.a.1.max(s.b.1)));
        let d = (s.b.0 - s.a.0, s.b.1 - s.a.1);
        let l2 = d.0 * d.0 + d.1 * d.1;
        for y in y0..y1 {
            for x in x0..x1 {
                let p = (
                    (x as f64 + 0.5) * texel - EXTENT - s.a.0,
                    (y as f64 + 0.5) * texel - EXTENT - s.a.1,
                );
                let t = if l2 > 0.0 {
                    ((p.0 * d.0 + p.1 * d.1) / l2).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let r = ((p.0 - d.0 * t).powi(2) + (p.1 - d.1 * t).powi(2)).sqrt();
                let a = (s.level * (0.5 + (s.width - r) / texel).clamp(0.0, 1.0)) as f32;
                let c = &mut cover[y * TILE + x];
                *c = *c + a - *c * a;
            }
        }
    }
    cover
}

/// Makes the tiles. Three in four are aggregates, then rimed flakes and a
/// few graupel pellets (as in light snow).
pub fn generate(seed: u32) -> Shapes {
    let mut rng = Rng::new(seed);
    let mut tiles: Vec<Vec<f32>> = Vec::with_capacity(COUNT);
    let mut fill = 0.0;
    for i in 0..COUNT {
        let mut strokes = Vec::new();
        match i * 8 / COUNT {
            0..=5 => aggregate(&mut rng, &mut strokes),
            6 => rimed(&mut rng, &mut strokes),
            _ if i % 2 == 0 => rimed(&mut rng, &mut strokes),
            _ => graupel(&mut rng, &mut strokes),
        }
        normalize(&mut strokes);
        let tile = rasterize(&strokes);
        let texel = 2.0 * EXTENT / TILE as f64;
        let sum: f64 = tile.iter().map(|&c| f64::from(c)).sum();
        fill += sum * texel * texel / (std::f64::consts::PI / 4.0);
        tiles.push(tile);
    }
    fill /= COUNT as f64;

    // Mips: 2x2 box averages down to 1 texel.
    let mut levels = Vec::new();
    let mut side = TILE;
    loop {
        levels.push(
            tiles
                .iter()
                .flat_map(|t| t.iter().map(|&c| (c.clamp(0.0, 1.0) * 255.0 + 0.5) as u8))
                .collect(),
        );
        if side == 1 {
            break;
        }
        let half = side / 2;
        for t in &mut tiles {
            let mut next = vec![0.0f32; half * half];
            for y in 0..half {
                for x in 0..half {
                    let at = |dx: usize, dy: usize| t[(2 * y + dy) * side + 2 * x + dx];
                    next[y * half + x] = 0.25 * (at(0, 0) + at(1, 0) + at(0, 1) + at(1, 1));
                }
            }
            *t = next;
        }
        side = half;
    }
    Shapes { levels, fill }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiles_are_thin_and_fit() {
        let s = generate(7);
        assert_eq!(s.levels.len(), TILE.trailing_zeros() as usize + 1);
        assert_eq!(s.levels[0].len(), COUNT * TILE * TILE);
        assert_eq!(s.levels.last().unwrap().len(), COUNT);
        // Lacy: well under a full disc, but not empty.
        assert!(s.fill > 0.15 && s.fill < 0.45, "fill {}", s.fill);
        // Nothing reaches the tile's edge (it would be cut off).
        for t in s.levels[0].chunks(TILE * TILE) {
            for i in 0..TILE {
                for v in [
                    t[i],
                    t[(TILE - 1) * TILE + i],
                    t[i * TILE],
                    t[i * TILE + TILE - 1],
                ] {
                    assert_eq!(v, 0);
                }
            }
        }
    }

    /// Writes the tiles for the offline checks (SHAPES_OUT=path).
    #[test]
    fn dump_for_offline_checks() {
        if let Ok(path) = std::env::var("SHAPES_OUT") {
            let s = generate(SEED);
            std::fs::write(path, &s.levels[0]).unwrap();
            eprintln!("fill {}", s.fill);
        }
    }
}
