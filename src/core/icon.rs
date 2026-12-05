//! The app icon, drawn in code: a six-armed snowflake. The tray and the
//! settings window make it at whatever size Windows asks for, and the
//! packaging script writes it out as `snowdrift.ico` for the installer, so
//! there is one source for every size and no binary asset to keep in step.

/// Outline colour, so the white flake also shows on a light taskbar.
const OUTLINE: [u8; 3] = [28, 58, 108];

/// Premultiplied BGRA pixels, row by row from the top, `size × size`:
/// a `rgb` flake with a dark blue outline.
pub fn snowflake(size: u32, rgb: [u8; 3]) -> Vec<u8> {
    let n = size as usize;
    let mut out = vec![0u8; n * n * 4];
    let s = size as f64;
    let c = s / 2.0;
    // Stroke half-width and outline width, in px; small sizes keep about a pixel each.
    let hw = (s * 0.032).max(0.7);
    let ow = (s * 0.025).max(0.8);
    let arm = s * 0.5 - hw - ow - 0.3;
    let segments = segments(arm, size < 24);
    let (hw, ow) = if size < 24 { (0.5, 0.7) } else { (hw, ow) };
    for y in 0..n {
        for x in 0..n {
            // 4x4 supersampling for smooth edges.
            let (mut fill, mut any) = (0.0, 0.0);
            for sy in 0..4 {
                for sx in 0..4 {
                    let px = x as f64 + (sx as f64 + 0.5) / 4.0 - c;
                    let py = y as f64 + (sy as f64 + 0.5) / 4.0 - c;
                    let d = distance(px, py, &segments);
                    if d <= hw {
                        fill += 1.0 / 16.0;
                    }
                    if d <= hw + ow {
                        any += 1.0 / 16.0;
                    }
                }
            }
            // Flake over its outline, premultiplied.
            let i = (y * n + x) * 4;
            for (k, ch) in [2usize, 1, 0].into_iter().enumerate() {
                let v = f64::from(rgb[ch]) * fill + f64::from(OUTLINE[ch]) * (any - fill);
                out[i + k] = v.round().clamp(0.0, 255.0) as u8;
            }
            out[i + 3] = (any * 255.0f64).round() as u8;
        }
    }
    out
}

/// One arm pointing up: the spine and two pairs of side branches.
/// `simple`: one pair of branches, for small icons where two pairs blur together.
fn segments(arm: f64, simple: bool) -> Vec<[f64; 4]> {
    let b = |at: f64, len: f64| {
        let (sx, sy) = (0.0, -arm * at);
        let (dx, dy) = (len * arm * 0.866, -len * arm * 0.5);
        [[sx, sy, sx + dx, sy + dy], [sx, sy, sx - dx, sy + dy]]
    };
    let mut v = vec![[0.0, 0.0, 0.0, -arm]];
    if simple {
        // Small icons: a short fork at the tip only; inner branches blur into a disc.
        v.extend(b(0.7, 0.3));
    } else {
        v.extend(b(0.45, 0.32));
        v.extend(b(0.72, 0.22));
    }
    v
}

/// Distance from the point to the nearest stroke of the six arms.
fn distance(px: f64, py: f64, segments: &[[f64; 4]]) -> f64 {
    let mut best = f64::MAX;
    for k in 0..6 {
        let a = std::f64::consts::PI / 3.0 * k as f64;
        let (sin, cos) = a.sin_cos();
        let x = px * cos + py * sin;
        let y = -px * sin + py * cos;
        for seg in segments {
            best = best.min(dist_to_segment(x, y, seg));
        }
    }
    best
}

fn dist_to_segment(x: f64, y: f64, s: &[f64; 4]) -> f64 {
    let (ax, ay, bx, by) = (s[0], s[1], s[2], s[3]);
    let (dx, dy) = (bx - ax, by - ay);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 {
        (((x - ax) * dx + (y - ay) * dy) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (qx, qy) = (ax + t * dx - x, ay + t * dy - y);
    (qx * qx + qy * qy).sqrt()
}

/// A Windows `.ico` file holding the snowflake at each size (32-bit BMP entries).
pub fn ico(sizes: &[u32], rgb: [u8; 3]) -> Vec<u8> {
    let images: Vec<Vec<u8>> = sizes.iter().map(|&s| bmp_entry(s, rgb)).collect();
    let mut out = Vec::new();
    out.extend_from_slice(&[0, 0, 1, 0]);
    out.extend_from_slice(&(sizes.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * sizes.len() as u32;
    for (&s, img) in sizes.iter().zip(&images) {
        let dim = if s >= 256 { 0 } else { s as u8 };
        out.extend_from_slice(&[dim, dim, 0, 0]);
        out.extend_from_slice(&1u16.to_le_bytes()); // planes
        out.extend_from_slice(&32u16.to_le_bytes()); // bits per pixel
        out.extend_from_slice(&(img.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += img.len() as u32;
    }
    for img in images {
        out.extend_from_slice(&img);
    }
    out
}

/// BITMAPINFOHEADER + bottom-up straight-alpha BGRA + AND mask.
fn bmp_entry(size: u32, rgb: [u8; 3]) -> Vec<u8> {
    let px = snowflake(size, rgb);
    let n = size as usize;
    let mut out = Vec::new();
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(size as i32).to_le_bytes());
    out.extend_from_slice(&(2 * size as i32).to_le_bytes()); // colour + mask
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&[0u8; 24]); // compression, sizes, resolution, palette: 0
    for y in (0..n).rev() {
        for x in 0..n {
            let i = (y * n + x) * 4;
            let a = px[i + 3];
            // ICO colour data is not premultiplied.
            let un = |v: u8| {
                if a == 0 {
                    0
                } else {
                    ((u32::from(v) * 255 + u32::from(a) / 2) / u32::from(a)).min(255) as u8
                }
            };
            out.extend_from_slice(&[un(px[i]), un(px[i + 1]), un(px[i + 2]), a]);
        }
    }
    let mask_row = n.div_ceil(32) * 4;
    out.extend(std::iter::repeat_n(0u8, mask_row * n));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centre_is_filled_and_corners_are_empty() {
        let n = 32usize;
        let px = snowflake(32, [255, 255, 255]);
        let alpha = |x: usize, y: usize| px[(y * n + x) * 4 + 3];
        assert_eq!(alpha(16, 16), 255);
        assert!(px[(16 * n + 16) * 4] > 200, "centre is the flake colour");
        assert_eq!(alpha(0, 0), 0);
        assert_eq!(alpha(31, 31), 0);
        // Top arm reaches near the top edge.
        assert!(alpha(16, 3) > 0);
    }

    #[test]
    fn covers_a_reasonable_share() {
        let px = snowflake(64, [255, 255, 255]);
        let filled = px.chunks(4).filter(|p| p[3] > 128).count();
        assert!(filled > 400 && filled < 64 * 64 * 6 / 10, "{filled}");
    }

    #[test]
    fn ico_header_is_valid() {
        let f = ico(&[16, 32, 256], [255, 255, 255]);
        assert_eq!(&f[0..6], &[0, 0, 1, 0, 3, 0]);
        // Third entry: 256 is written as 0.
        assert_eq!(f[6 + 32], 0);
        let off = u32::from_le_bytes(f[6 + 12..6 + 16].try_into().unwrap()) as usize;
        assert_eq!(u32::from_le_bytes(f[off..off + 4].try_into().unwrap()), 40);
    }
}
