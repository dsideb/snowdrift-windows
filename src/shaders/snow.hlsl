// SPDX-License-Identifier: GPL-3.0-or-later
//
// Falling snow, drawn procedurally: no textures, no per-flake data.
// Port of the flake and bottom-pile parts of snowdrift-gnome's
// src/shaders/snow.frag.glsl; keep the two in step. Shader model 4.0
// (feature level 10_0 and up).
//
// The app prepends #defines from src/core/snowfield.rs (XS_CELL_PERIOD,
// XS_TIME_PERIOD, XS_RADIUS, XS_WOBBLE, XS_WOBBLE_TURNS_MIN/MAX,
// XS_SPACING_RANDOM, XS_FALL_BAND), XS_REACH
// (0 = own cell only, 1 = the 2x2 cells nearest the pixel) and, from
// src/core/heightmap.rs, XS_PILE_SAMPLES, XS_PILE_VECS (samples / 4) and
// XS_PILE_STEP_SECONDS.
//
// The same pass draws the snow pile at the bottom of the monitor (heights
// from src/core/heightmap.rs in a second constant buffer, uploaded only when
// the pile changed): flakes disappear where they reach the pile, and the pile
// costs no extra draw. In strong wind it also draws spindrift: streaks of
// snow blown off the pile's crests (the pile's erosion itself is CPU work in
// the heightmap; this is only its visible part, src/core/spindrift.rs).
//
// Up to four depth layers. Each layer is a grid of square cells with at most
// one flake per cell; a pixel only looks at nearby cells, so the cost does not
// depend on how many flakes there are. Which cells hold a flake follows an
// ordered-dither pattern (xs_threshold), so flakes are evenly spread, and
// each row of cells is shifted sideways at random so they do not line up. Per-layer values are packed in float4s
// (x = back layer ... w = front layer).

cbuffer Snow : register(b0) {
  float4 u_cell;   // cell size, logical px; 0 = layer off
  float4 u_prob;   // probability that a cell has a flake
  float4 u_alpha;  // layer opacity
  float4 u_offx;   // grid offset, cells, wrapped at XS_CELL_PERIOD
  float4 u_offy;
  float3 u_color;  // flake colour, not premultiplied
  float u_time;    // seconds, wrapped at XS_TIME_PERIOD
  float2 u_origin; // this monitor's top-left in logical px (keeps the pattern continuous across monitors)
  float u_scale;   // render px per logical px (monitor DPI / 96 x render scale)
  float u_pass;    // 0: the overlay, in front of windows (flakes, falls); 1: the desktop
                   // layer, behind windows and icons (flakes, Santa, pile, spindrift)
  float4 u_pile_geom; // x: ground, logical px above the monitor's bottom edge (0: the pile
                      // rests on the screen bottom, behind the taskbar);
                      // y: tallest sample + 1 px, 0 = no pile;
                      // z: u_time when the last pile step arrived (< 0: no blend). The shader
                      // blends u_pile_prev to u_pile over XS_PILE_STEP_SECONDS from then, so
                      // steps do not jump, with no upload per frame
  float2 u_res;    // monitor size, logical px
  float2 u_view;   // this draw's viewport, logical px (set by gpu.rs)
  float4 u_drift;  // spindrift: x = signed strength -1..1 (0 = none), y/z = stream offsets near the
                   // surface / higher up, in XS_DRIFT_CELL units, wrapped at XS_DRIFT_PERIOD,
                   // w = height gain (1 = default; opacity gain is w*w)
  float4 u_stream; // bright streams: opacity, height at the threshold, height at full gale (px), noise row height (px)
  float4 u_haze;   // diffuse haze: same layout
  float u_haze_size; // haze height, 0..1 like |u_drift.x| but shrinking more slowly than it fades
  float3 u_pad3;
  float4 u_lay_lo;  // weights of the layers this pass draws (desktop pass: under Santa)
  float4 u_lay_hi;  // desktop pass: the layers over Santa (the front one)
  float4 u_santa_rect;  // Santa in this window, logical px: x, y, width, height (0: none)
  float4 u_santa_frame; // frame, frames in the sheet, mirrored (0/1), texture LOD
  // Fall-in (src/core/snowfield.rs, SnowField): per layer, the desktop y
  // (logical px) of the older and newer fronts of snow falling in, and the
  // probability of the rows below each (1e9: no front). Rows above both
  // fronts use u_prob.
  float4 u_mark_a;
  float4 u_mark_b;
  float4 u_prob_a;
  float4 u_prob_b;
};

// Santa's sprite sheet: one horizontal strip of frames, premultiplied, with mips.
Texture2D u_santa_tex : register(t0);
SamplerState u_santa_smp : register(s0);

cbuffer Pile : register(b1) {
  float4 u_pile[XS_PILE_VECS];      // pile heights, logical px, 4 samples per float4, left to right
  float4 u_pile_prev[XS_PILE_VECS]; // the heights shown before the last pile step
};

// The windows that can hide snow crumbling off windows and the bottom pile,
// in this overlay's logical px. The snow lying on windows is not drawn here
// but in its own windows, each
// stacked right above its window (src/ledge_window.rs, ledge.hlsl), as GNOME
// stacks an actor above each window: so windows above it hide it exactly.
cbuffer Ledges : register(b2) {
  float4 u_occ[XS_MAX_OCCLUDERS];     // window rectangles, top first: x, y, width, height
  float4 u_ledge_count;               // y: rectangles in u_occ
};

// Snow crumbling off windows (src/core/falls.rs), in this overlay's logical
// px; uploaded every frame while anything falls.
cbuffer Falls : register(b3) {
  float4 u_fall_geom[XS_MAX_FALLS];   // strip's left end, the window's old top edge, strip width, tallest height + 1 px
  float4 u_fall_motion[XS_MAX_FALLS]; // seconds since it let go, wind px/s, the window's push px/s (x right, y down)
  float4 u_fall_info[XS_MAX_FALLS];   // hold, random seed, windows above it in u_occ, fall zone px
  float4 u_fall_box[XS_MAX_FALLS];    // where its clumps can be, from (left end, edge): left, top, right, bottom
  float4 u_fall_h[XS_MAX_FALLS * XS_LEDGE_VECS]; // heights, 4 samples per float4
  float4 u_fall_count;                // x: falls
};

#define XS_TAU 6.28318530718

#if XS_REACH == 0
#define XS_MARGIN (XS_RADIUS + XS_WOBBLE + 0.02)
#else
#define XS_MARGIN 0.0
#endif

// Full-screen triangle, no vertex buffer.
float4 vs_main(uint id : SV_VertexID) : SV_Position {
  float2 uv = float2((id << 1) & 2, id & 2);
  return float4(uv * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);
}

// "Hash without sine" (Dave Hoskins, MIT): float-only, stable across GPUs.
float xs_hash12(float2 p) {
  float3 p3 = frac(p.xyx * 0.1031);
  p3 += dot(p3, p3.yzx + 33.33);
  return frac((p3.x + p3.y) * p3.z);
}

float3 xs_hash32(float2 p) {
  float3 p3 = frac(p.xyx * float3(0.1031, 0.1030, 0.0973));
  p3 += dot(p3, p3.yxz + 33.33);
  return frac((p3.xxy + p3.yzz) * p3.zyx);
}

// GLSL mod(): result has the sign of y.
float2 xs_mod(float2 x, float y) {
  return x - y * floor(x / y);
}

// Rank (0..255) of cell g in a 16x16 ordered-dither (Bayer) matrix: cells
// with a low rank are spread evenly, so filling the cells whose rank is
// under a threshold gives evenly spaced flakes at any density.
uint xs_bayer16(uint2 g) {
  uint v = 0;
  [unroll] for (uint i = 0; i < 4; i++) {
    uint2 b = (g >> i) & 1;
    v |= ((b.x ^ b.y) * 2 + b.y) << (6 - 2 * i);
  }
  return v;
}

// Threshold (0..1) for the flake of cell g (wrapped id): the cell has a
// flake when the layer's probability is above it. Most cells take it from
// the dither matrix, shifted at random per 16x16 tile so no pattern shows;
// a share XS_SPACING_RANDOM takes a plain random value, which keeps a little
// natural clumping. Both are uniform, so a layer still holds `prob` flakes
// per cell on average, and a higher probability keeps every flake a lower
// one had. `lag` (0..1, random) is how far behind the front of snow falling
// in the flake joins, in XS_FALL_BAND units.
float xs_threshold(float2 g, float seed, out float lag) {
  float3 r = xs_hash32(g + float2(seed, seed * 1.7));
  lag = r.z;
  if (r.y < XS_SPACING_RANDOM) return r.x;
  float3 t = xs_hash32(floor(g / 16.0) + float2(seed + 3.1, 7.7));
  float2 shift = floor(t.xy * 16.0);
  return ((float)xs_bayer16((uint2)(g + shift)) + 0.5) / 256.0;
}

// Sideways shift (0..1 cell) of grid row `row`: rows of cells do not line
// up, so flakes do not stack in columns.
float xs_row_shift(float row, float seed) {
  float r = row - XS_CELL_PERIOD * floor(row / XS_CELL_PERIOD);
  return xs_hash12(float2(r + seed * 0.37, seed + 5.1));
}

// One layer's fall-in fronts and the probabilities below them (see u_mark_a).
struct XsFallIn {
  float mark_a;
  float mark_b;
  float prob_a;
  float prob_b;
};

// Coverage (0..1) of the flake in cell c + n, if any, at in-cell position f
// (f is relative to cell c, in the shifted frame of the row of c + n).
float xs_flake(float2 c, float2 n, float2 f, float prob, float seed, float cell, float offy, XsFallIn fi) {
  float2 g = xs_mod(c + n, XS_CELL_PERIOD);
  float lag;
  float t = xs_threshold(g, seed, lag);
  // Snow falling in: a row below a front still has the density from before
  // it. Each flake joins once the front is up to XS_FALL_BAND px past it,
  // so the front is a loose band and no flake appears ahead of it. The row's desktop y is exact however the grid
  // offset wrapped, as c.y wraps with it.
  float y = (c.y + n.y + offy) * cell + lag * XS_FALL_BAND;
  prob = y >= fi.mark_a ? fi.prob_a : (y >= fi.mark_b ? fi.prob_b : prob);
  if (t >= prob) return 0.0;
  float3 h = xs_hash32(g + float2(seed, seed * 1.7) + 19.19);
  float turns = floor(lerp(XS_WOBBLE_TURNS_MIN, XS_WOBBLE_TURNS_MAX + 0.999, h.z));
  float wobble = XS_WOBBLE * sin(u_time * turns * (XS_TAU / XS_TIME_PERIOD) + h.x * XS_TAU);
  float2 centre = n + XS_MARGIN + (1.0 - 2.0 * XS_MARGIN) * h.xy;
  centre.x += wobble;
  float radius = XS_RADIUS * lerp(0.6, 1.0, h.y);
  float d = length(f - centre);
  return 1.0 - smoothstep(radius * 0.35, radius, d);
}

// Coverage (0..1) of one layer at desktop pixel `px` (logical px).
float xs_layer(float2 px, float cell, float prob, float2 off, float seed, XsFallIn fi) {
  if (cell <= 0.0) return 0.0;
  float2 p = px / cell - off;
  float row = floor(p.y);
  float fy = p.y - row;
#if XS_REACH == 0
  float x = p.x - xs_row_shift(row, seed);
  float cx = floor(x);
  return xs_flake(float2(cx, row), float2(0.0, 0.0), float2(x - cx, fy), prob, seed, cell, off.y, fi);
#else
  // A flake reaches at most XS_RADIUS + XS_WOBBLE (0.28 cell) past its own
  // cell, so only the neighbours on the side of the pixel's nearer edges can
  // cover it: in this row and the nearer neighbouring row (each with its own
  // shift), the cell under the pixel and its nearer neighbour: 4 cells.
  float sy = fy < 0.5 ? -1.0 : 1.0;
  float cover = 0.0;
  [unroll] for (int k = 0; k < 2; k++) {
    float ny = sy * (float)k;
    float x = p.x - xs_row_shift(row + ny, seed);
    float cx = floor(x);
    float fx = x - cx;
    float sx = fx < 0.5 ? -1.0 : 1.0;
    float2 c = float2(cx, row);
    float2 f = float2(fx, fy);
    cover = max(cover, max(xs_flake(c, float2(0.0, ny), f, prob, seed, cell, off.y, fi),
                           xs_flake(c, float2(sx, ny), f, prob, seed, cell, off.y, fi)));
  }
  return cover;
#endif
}

XsFallIn xs_fall_in(int i) {
  XsFallIn fi;
  fi.mark_a = u_mark_a[i];
  fi.mark_b = u_mark_b[i];
  fi.prob_a = u_prob_a[i];
  fi.prob_b = u_prob_b[i];
  return fi;
}

// Coverage (0..1) of the layers weighted by `w` at logical pixel `px`.
// Layers with weight 0 cost nothing (cell size 0: xs_layer returns at once).
float xs_cover(float2 px, float4 w) {
  float4 cell = u_cell * float4(w > 0.0);
  float clear = 1.0;
  clear *= 1.0 - w.x * u_alpha.x * xs_layer(px, cell.x, u_prob.x, float2(u_offx.x, u_offy.x), 11.0, xs_fall_in(0));
  clear *= 1.0 - w.y * u_alpha.y * xs_layer(px, cell.y, u_prob.y, float2(u_offx.y, u_offy.y), 37.0, xs_fall_in(1));
  clear *= 1.0 - w.z * u_alpha.z * xs_layer(px, cell.z, u_prob.z, float2(u_offx.z, u_offy.z), 71.0, xs_fall_in(2));
  clear *= 1.0 - w.w * u_alpha.w * xs_layer(px, cell.w, u_prob.w, float2(u_offx.w, u_offy.w), 113.0, xs_fall_in(3));
  return 1.0 - clear;
}

// Santa at `local` (logical px in this window), premultiplied; transparent
// outside his rectangle. The sample stays inside his frame (by half a texel
// of the mip level used), so the next frame of the strip never bleeds in.
float4 xs_santa(float2 local) {
  float4 r = u_santa_rect;
  if (r.z <= 0.0) return float4(0.0, 0.0, 0.0, 0.0);
  float2 s = (local - r.xy) / r.zw;
  if (s.x < 0.0 || s.y < 0.0 || s.x >= 1.0 || s.y >= 1.0) return float4(0.0, 0.0, 0.0, 0.0);
  if (u_santa_frame.z > 0.5) s.x = 1.0 - s.x;
  float2 size;
  u_santa_tex.GetDimensions(size.x, size.y);
  float fw = size.x / u_santa_frame.y;
  float lod = u_santa_frame.w;
  float inset = 0.5 * exp2(lod);
  float x = clamp(s.x * fw, inset, fw - inset);
  float y = clamp(s.y * size.y, inset, size.y - inset);
  float2 uv = float2((u_santa_frame.x * fw + x) / size.x, y / size.y);
  return u_santa_tex.SampleLevel(u_santa_smp, uv, lod);
}

// 0..1 through a pile step that started at u_time `start` (< 0: done).
float xs_blend(float start) {
  float elapsed = u_time - start;
  elapsed += elapsed < 0.0 ? XS_TIME_PERIOD : 0.0; // u_time wrapped since
  return start < 0.0 ? 1.0 : saturate(elapsed / XS_PILE_STEP_SECONDS);
}

// Pile height sample i (0 .. XS_PILE_SAMPLES - 1), blended from the previous step.
float xs_pile_sample(float i) {
  float v = floor(i * 0.25);
  float4 pick = float4(i - v * 4.0 == float4(0.0, 1.0, 2.0, 3.0));
  int k = (int)v;
  float t = xs_blend(u_pile_geom.z);
  return dot(lerp(u_pile_prev[k], u_pile[k], t), pick);
}

// Pile height at x logical px from the monitor's left edge, linearly interpolated.
float xs_pile_height(float x) {
  float s = saturate(x / u_res.x) * (XS_PILE_SAMPLES - 1.0);
  float i0 = min(floor(s), XS_PILE_SAMPLES - 2.0);
  return lerp(xs_pile_sample(i0), xs_pile_sample(i0 + 1.0), s - i0);
}

// Colour of lying snow `depth` px under its surface, `up` px above the window:
// bluish body, lit band under the surface, a slightly darker line where the
// snow touches the window.
float3 xs_ledge_body(float depth, float up) {
  float lit = 1.0 - smoothstep(1.0, 5.0, depth);
  float3 c = lerp(float3(0.85, 0.89, 0.96), float3(1.0, 1.0, 1.0), 0.85 * lit);
  return c * lerp(0.9, 1.0, smoothstep(0.0, 1.5, up));
}

// True when one of the first `above` rectangles in u_occ covers `p`.
bool xs_occluded(float2 p, int above) {
  [loop] for (int j = 0; j < XS_MAX_OCCLUDERS; j++) {
    if (j >= above) break;
    float4 r = u_occ[j];
    float2 d = p - r.xy;
    if (d.x >= 0.0 && d.y >= 0.0 && d.x < r.z && d.y < r.w) return true;
  }
  return false;
}

// Falling snow: port of the crumbling mode of snowdrift-gnome's
// ledge.frag.glsl. The snow that let go is cut into square cells; each cell
// stays in place until its own random moment, then drops as a soft clump:
// random push, gravity, wind, shrinking and fading as it goes. Positions are
// a closed-form function of the age, so the CPU only sends the age each
// frame for XS_FALL_SECONDS. A pixel finds the clumps that can cover it by
// looking at the cells in its column (and two columns on each side, the most
// a clump drifts) of every row, once for powder and once for chunks (they
// ride the wind at different speeds): 2 x 5 x XS_FALL_ROWS cells.

float xs_fall_sample(int f, float i) {
  float v = floor(i * 0.25);
  float4 pick = float4(i - v * 4.0 == float4(0.0, 1.0, 2.0, 3.0));
  return dot(u_fall_h[f * XS_LEDGE_VECS + (int)v], pick);
}

float xs_fall_height(int f, float x, float width) {
  float s = saturate(x / width) * (XS_LEDGE_SAMPLES - 1.0);
  float i0 = min(floor(s), XS_LEDGE_SAMPLES - 2.0);
  return lerp(xs_fall_sample(f, i0), xs_fall_sample(f, i0 + 1.0), s - i0);
}

// As xs_shaped in ledge.hlsl; `shape` 0 turns the rounded ends off (side-resize
// slices: their ends are cuts, not ends).
float xs_fall_shaped(int f, float x, float width, float top, float shape) {
  float h = xs_fall_height(f, x, width);
  float reach = min(4.0 + 1.2 * top, 0.3 * width);
  float d = min(x, width - x);
  if (shape > 0.0 && d < reach) {
    bool left = x < 0.5 * width;
    float hr = xs_fall_height(f, left ? reach : width - reach, width);
    float hn = xs_fall_height(f, left ? 0.35 * reach : width - 0.35 * reach, width);
    float on = saturate(hn / (0.15 * hr + 0.01));
    float e = 1.0 - max(d, 0.0) / reach;
    h = max(h, on * hr * sqrt(max(1.0 - e * e, 0.0)));
  }
  return h;
}

// Moment (s) the cell in row r lets go: random, upper rows a bit later.
float xs_fall_delay(float3 h, float r, float hold) {
  return (0.25 * h.z + 0.03 * r) * hold;
}

// Coverage of fall `f` at `p` (logical px), and its colour.
float xs_fall(int f, float2 p, out float3 colour) {
  colour = float3(0.93, 0.95, 0.99);
  float4 g = u_fall_geom[f];
  float4 m = u_fall_motion[f];
  float4 info = u_fall_info[f];
  float t = m.x;
  float top = g.w;
  float w = g.z;
  float x = p.x - g.x;      // px from the strip's left end
  float up = g.y - p.y;     // px above the window's old top edge
  float hold = info.x;
  float seed = info.y;
  float shape = step(0.5, hold); // whole-ledge falls keep the rounded ends
  float s = max(3.0, ceil(top / (float)XS_FALL_ROWS)); // cell size
  // The wind (from when the snow let go) carries the loose snow with it: the
  // cloud speeds up to the wind's speed in about 0.4 s.
  float drift = m.y * (t - 0.4 * (1.0 - exp(-t / 0.4)));
  // The snow keeps the window's sideways momentum, which the air takes away
  // in about XS_PUSH_TAU s (the same for all clumps: they move as a cloud).
  float pushx = m.z * XS_PUSH_TAU * (1.0 - exp(-t / XS_PUSH_TAU));
  // A window that stands still (minimised, closed, resized) gives no push:
  // then a small push down so nothing hangs still.
  float still = 1.0 - smoothstep(20.0, 60.0, length(m.zw));

  float pa = 0.0;
  // Cells that have not let go yet are drawn as lying snow.
  if (up >= 0.0 && up < top && x >= 0.0 && x <= w) {
    float c = floor(x / s);
    float r = floor(up / s);
    if (t < xs_fall_delay(xs_hash32(float2(c + seed, r) + 7.31), r, hold)) {
      float depth = xs_fall_shaped(f, x, w, top, shape) - up;
      pa = smoothstep(-0.5, 0.5, depth);
      colour = xs_ledge_body(depth, up);
    }
  }

  // Loose clumps.
  float life = 1.0 - smoothstep(0.75 * XS_FALL_SECONDS, XS_FALL_SECONDS, t);
  float ground = 1.0 - smoothstep(0.4, 1.0, -up / max(info.w, 1.0));
  float ca = 0.0;
  // Two passes: powder (mode 0) rides the wind fully, chunks (mode 1) at
  // 0.55 of it. Each pass looks at the 5 columns around where its class of
  // clump would have come from, and skips the other class.
  [loop] for (int mode = 0; mode < 2; mode++) {
    bool chunks = mode == 1;
    float wd = drift * (chunks ? 0.55 : 1.0) + pushx;
    float c0 = floor((x - wd) / s);
    [loop] for (int i = -2; i <= 2; i++) {
      float c = c0 + (float)i;
      float cx = (c + 0.5) * s;
      if (cx < 0.0 || cx > w) continue;
      float h = xs_fall_shaped(f, cx, w, top, shape);
      [loop] for (int j = 0; j < XS_FALL_ROWS; j++) {
        float r = (float)j;
        float fill = saturate(h / s - r);
        if (fill < 0.1) break; // this row and the ones above are empty
        float3 rnd = xs_hash32(float2(c + seed, r) + 7.31);
        // Size: mostly powder, a few chunks (cube of a uniform random); a chunk is k > 0.25.
        float k = frac(rnd.y * 13.71 + rnd.x * 5.37);
        k = k * k * k;
        if ((k > 0.25) != chunks) continue;
        float age = t - xs_fall_delay(rnd, r, hold);
        if (age <= 0.0) continue;
        // Random sideways spread of at most 1 cell over the whole fall.
        float vx = (rnd.x - 0.5) * 2.0 * s / XS_FALL_SECONDS;
        // Vertically each clump keeps 70-100 % of the window's speed (up or
        // down), then gravity takes over.
        float vy = lerp(-m.w * (0.7 + 0.3 * rnd.z), -(25.0 + 35.0 * rnd.y), still);
        // Powder floats, chunks drop: gravity from 0.5x (random) up to 1.4x (big).
        float gr = XS_FALL_GRAVITY * (0.5 + 0.4 * frac(rnd.x * 7.13 + rnd.z * 3.71) + 0.5 * k);
        float2 cp = float2(cx + vx * age + wd,
                           (r + 0.5 * fill) * s + vy * age - 0.5 * gr * age * age);
        // Radius 0.35 to 1.4 cells, shrinking as it falls; the bigger ones also last longer.
        float rad = lerp(0.35, 1.4, k) * s * sqrt(fill) * lerp(1.0, 0.45, age / XS_FALL_SECONDS);
        float d = length(float2(x, up) - cp);
        // Each clump starts fading soon after it lets go and is gone ~1.1 s later (chunks ~1.4 s).
        float fade = 1.0 - smoothstep(0.1, (0.7 + 0.2 * k) * XS_FALL_SECONDS, age);
        ca = max(ca, fade * (1.0 - smoothstep(rad - 0.7, rad + 0.5, d)));
      }
    }
  }
  ca *= life * ground;
  if (ca > pa) {
    colour = float3(0.93, 0.95, 0.99);
    return ca;
  }
  return pa;
}

// Coverage of all the falling snow at `p`, and its colour.
float xs_falls(float2 p, out float3 colour) {
  colour = float3(0.0, 0.0, 0.0);
  float cover = 0.0;
  int n = (int)u_fall_count.x;
  [loop] for (int f = 0; f < XS_MAX_FALLS; f++) {
    if (f >= n) break;
    float4 b = u_fall_box[f];
    float2 rel = p - u_fall_geom[f].xy;
    if (rel.x < b.x || rel.x > b.z || rel.y < b.y || rel.y > b.w) continue;
    if (xs_occluded(p, (int)u_fall_info[f].z)) continue;
    float3 c;
    float a = xs_fall(f, p, c);
    if (a > cover) {
      cover = a;
      colour = c;
    }
  }
  return cover;
}

// Smooth value noise, 0..1, repeating every XS_DRIFT_PERIOD cells along x.
float xs_noise(float2 p) {
  float2 c = floor(p);
  float2 f = p - c;
  f = f * f * (3.0 - 2.0 * f);
  float x0 = xs_mod(float2(c.x, 0.0), XS_DRIFT_PERIOD).x;
  float x1 = xs_mod(float2(c.x + 1.0, 0.0), XS_DRIFT_PERIOD).x;
  float a = xs_hash12(float2(x0, c.y) + 5.3);
  float b = xs_hash12(float2(x1, c.y) + 5.3);
  float d = xs_hash12(float2(x0, c.y + 1.0) + 5.3);
  float e = xs_hash12(float2(x1, c.y + 1.0) + 5.3);
  return lerp(lerp(a, b, f.x), lerp(d, e, f.x), f.y);
}

// How much snow the wind lifts off the surface at xu px: more on crests and
// windward slopes (dir = wind direction), smooth in the slope so the sheared
// streams do not show its knees as straight lines.
float xs_drift_source(float xu, float dir) {
  float hu = xs_pile_height(xu);
  float rise = (hu - xs_pile_height(xu - dir * 12.0)) / 12.0; // > 0 on windward slopes
  return saturate(hu * 0.33) * (0.2 + 1.4 * smoothstep(-0.16, 0.4, rise));
}

// Spindrift coverage (0..1) at x px (monitor) / gx px (desktop, for the noise),
// `up` px above the ground, over a pile `h` px high there. Snow leaves from
// upwind of here, more from crests and windward slopes, and rises the further
// it travels. Port of xs_spindrift in snowdrift-gnome's snow.frag.glsl.
float xs_spindrift(float x, float gx, float up, float h) {
  float s = abs(u_drift.x);
  float dir = u_drift.x > 0.0 ? 1.0 : -1.0;
  float z0 = max(up - h, 0.0);
  float xu = x - dir * (6.0 + 1.0 * z0);       // where this snow left the surface
  float hu = xs_pile_height(xu);
  // The source spreads out as the snow rises (3 taps, wider higher up), so the
  // pile's slope pattern is not sheared into sharp oblique lines.
  float sw = 3.0 + 0.6 * z0;
  float source = 0.25 * xs_drift_source(xu - dir * sw, dir) + 0.5 * xs_drift_source(xu, dir)
               + 0.25 * xs_drift_source(xu + dir * sw, dir);
  // Past a crest the stream keeps the crest's height for a while: a plume over the lee.
  float z = up - max(h, hu - 2.0);
  float g = u_drift.w;
  float ztop = lerp(u_stream.y, u_stream.z, s) * g; // where the streams have faded out
  float lift = ztop * 0.5;                           // e-folding height of the streams
  float zr = saturate(z / ztop);
  float fade = exp(-max(z, 0.0) / lift) * smoothstep(-lift, 0.0, up - h) * (1.0 - smoothstep(0.3, 1.0, zr));
  float row = max(z, 0.0) / u_stream.w;
  float cx = gx / XS_DRIFT_CELL;
  float low = xs_noise(float2(cx - u_drift.y, row));
  float high = xs_noise(float2(cx - u_drift.z, row + 17.0));
  float n = lerp(low, high, saturate(z / lift));
  // No holes (Nicolas, 2026-12-01): a gradient from grey (20 %) to white.
  float dense = lerp(0.2, 1.0, smoothstep(0.1, 0.9, n));
  float streams = min(1.0, sqrt(s) * g * g * source * fade * dense * u_stream.x);

  // Haze: the fine snow under and around the streams, rising from the surface
  // right here, higher than the streams and soft.
  float zh = max(up - h, 0.0);
  float top = lerp(u_haze.y, u_haze.z, u_haze_size) * g;
  float hlift = top * 0.55;
  float hfade = exp(-zh / hlift) * (1.0 - smoothstep(0.55, 1.0, zh / top));
  float hrow = zh / u_haze.w;
  float hn = 0.5 * (xs_noise(float2(cx * 0.5 - u_drift.y, hrow + 41.0)) +
                    xs_noise(float2(cx - u_drift.z + 0.5, hrow + 73.0)));
  float hsource = saturate(0.25 + hu * 0.05);
  float haze = min(1.0, sqrt(s) * g * hsource * hfade * (0.35 + 0.65 * hn) * u_haze.x);
  return 1.0 - (1.0 - streams) * (1.0 - haze);
}

// Premultiplied output; the swap chain is composed with premultiplied alpha.
float4 ps_main(float4 pos : SV_Position) : SV_Target {
  float2 local = pos.xy / u_scale; // logical px within the monitor
  float2 px = u_origin + local;
  bool pile_pass = u_pass > 0.5;
  float a = xs_cover(px, u_lay_lo);

  // Pile: only near the bottom, so most pixels skip the lookups.
  float pa = 0.0;
  float3 pc = float3(0.0, 0.0, 0.0);
  float da = 0.0;
  float up = u_res.y - u_pile_geom.x - local.y; // px above the ground
  float top = u_pile_geom.y;
  if (top > 0.0 && u_drift.x != 0.0) {
    top += max(lerp(u_stream.y, u_stream.z, abs(u_drift.x)), lerp(u_haze.y, u_haze.z, u_haze_size)) * u_drift.w;
  }
  // The pile and its spindrift are drawn in the desktop layer, under all
  // windows. The overlay only needs the pile to end the flakes that reach
  // it, and not over windows, where the flakes fall on in front.
  if (up >= 0.0 && up < top && (pile_pass || !xs_occluded(local, (int)u_ledge_count.y))) {
    float h = xs_pile_height(local.x);
    // px below the surface, measured across the slope (not straight down) so
    // steep faces get the same 1 px soft edge as flat ones
    float slope = xs_pile_height(local.x + 1.0) - h;
    float depth = (h - up) * rsqrt(1.0 + slope * slope);
    pa = smoothstep(-0.5, 0.5, depth);
    // Bluish white in the body, a lit band just under the surface.
    float lit = 1.0 - smoothstep(1.0, 7.0, depth);
    pc = lerp(float3(0.87, 0.91, 0.97), float3(1.0, 1.0, 1.0), 0.85 * lit);
    // Over the first px of the pile too, fading out with depth, so the
    // spindrift meets the surface without an edge of its own.
    if (pile_pass && u_drift.x != 0.0 && depth < 3.0)
      da = (1.0 - smoothstep(0.0, 3.0, depth)) * xs_spindrift(local.x, px.x, up, h);
  }

  if (pile_pass) {
    // Back to front: the layers under Santa, Santa, the front layer, the
    // pile (Santa flies behind the piles, as on GNOME).
    float4 col = float4(u_color * a, a);
    float4 sa = xs_santa(local);
    col = sa + col * (1.0 - sa.a);
    float ah = xs_cover(px, u_lay_hi);
    col = float4(u_color * ah, ah) + col * (1.0 - ah);
    col = float4(pc * pa, pa) + col * (1.0 - pa);
    // The spindrift is added light (premultiplied, no alpha of its own), so
    // it has no border against the pile.
    col.rgb += u_color * da;
    return col;
  }
  // Flakes end where they reach the pile.
  float fa = a * (1.0 - pa);
  float4 under = float4(u_color * fa, fa);
  // Snow falling off windows, over the flakes and the pile. (Snow lying on
  // windows is drawn in its own windows, stacked above theirs.)
  float3 lc = float3(0.0, 0.0, 0.0);
  float la = 0.0;
  // Snow crumbling off windows.
  if (u_fall_count.x > 0.0) {
    float3 fc;
    float fa2 = xs_falls(local, fc);
    if (fa2 > la) {
      la = fa2;
      lc = fc;
    }
  }
  return float4(lc * la, la) + under * (1.0 - la);
}

// ---------------------------------------------------------------------------
// Realistic style (src/core/particles.rs): one small quad per flake, drawn
// after ps_main with premultiplied blending. No per-flake data: instance
// number -> hashes -> the flake's size, depth, place and sway; per depth bin
// the CPU gives the drift and fall offsets (wrapped to the repeating area),
// screen velocity and fall-in fronts. The look is a camera's: flakes uniform
// in 3D, image size XS_FOCAL x size / depth, thin-lens blur (circle of
// confusion), a streak over the exposure, and each flake keeps its light
// however much it spreads, so small and blurred flakes are faint.

cbuffer Particles : register(b4) {
  float4 u_pt_bin[XS_BINS];  // x, y offset (logical px), desktop y of fronts a and b
  float4 u_pt_vel[XS_BINS];  // velocity px/s (x, y down), depth m, depth slot 0 far .. 1 near
  float4 u_pt_area;          // repeating area: left, top, width, height (logical px)
  float4 u_pt_count;         // flakes drawn: now, below front a, below front b; layers
  float4 u_pt_size[XS_SIZE_VECS]; // diameter quantiles, m
  float4 u_pt_cam;           // smallest flake drawn (px), farthest depth (m)
};

// Outlines of big, sharp flakes (core::flake_shapes): coverage tiles with
// mips, each covering XS_SHAPE_EXTENT diameters either side of the centre.
Texture2DArray u_shapes : register(t1);

struct XsParticle {
  float4 pos : SV_Position;
  float2 q : TEXCOORD0;                   // px from the streak's centre (logical)
  nointerpolation float4 geo : TEXCOORD1; // streak (px), image size dpx, blur coc (px)
  nointerpolation float4 prm : TEXCOORD2; // light, turn, tilt, mip level
  nointerpolation float4 sel : TEXCOORD3; // shape tile, shape weight, soft disc weight, under Santa
};

float xs_pt_size(float u) {
  float k = u * XS_SIZE_STEPS;
  uint i = min((uint)k, (uint)(XS_SIZE_STEPS - 1));
  float a = u_pt_size[i / 4u][i % 4u];
  uint j = i + 1u;
  float b = u_pt_size[j / 4u][j % 4u];
  return lerp(a, b, k - (float)i);
}

static const float2 xs_corners[6] = {
  float2(-1.0, -1.0), float2(1.0, -1.0), float2(-1.0, 1.0),
  float2(-1.0, 1.0), float2(1.0, -1.0), float2(1.0, 1.0)
};

XsParticle vs_particle(uint vid : SV_VertexID, uint iid : SV_InstanceID) {
  XsParticle o;
  o.pos = float4(-2.0, -2.0, 0.0, 1.0); // culled
  o.q = float2(0.0, 0.0);
  o.geo = float4(0.0, 0.0, 1.0, 0.0);
  o.prm = float4(0.0, 0.0, 1.0, 0.0);
  o.sel = float4(0.0, 0.0, 0.0, 0.0);
  float2 id = float2((float)(iid & 4095u), (float)(iid >> 12));
  float3 h1 = xs_hash32(id + float2(0.37, 211.0));
  float3 h2 = xs_hash32(id + float2(57.1, 419.0));
  float3 h3 = xs_hash32(id + float2(131.7, 17.0));

  // Size, then depth: uniform in the volume out to where it looks
  // u_pt_cam.x px (so small flakes stay near, big ones are seen far).
  float d = xs_pt_size(h1.x);
  float zmax = min(d * XS_FOCAL / u_pt_cam.x, u_pt_cam.y);
  float znp = pow(XS_Z_NEAR, XS_DEPTH_POWER);
  float zp = znp + h1.y * max(pow(max(zmax, XS_Z_NEAR), XS_DEPTH_POWER) - znp, 0.0);
  float z = pow(max(zp, znp), 1.0 / XS_DEPTH_POWER);
  float t = (1.0 / z - 1.0 / u_pt_cam.y) / (1.0 / XS_Z_NEAR - 1.0 / u_pt_cam.y);
  int b = clamp((int)(t * XS_BINS), 0, XS_BINS - 1);
  float4 bin = u_pt_bin[b];
  float4 vel = u_pt_vel[b];
  z = vel.z;
  // Near flakes are rarer, so big ones in front only pass now and then.
  float keep = lerp(XS_NEAR_KEEP, 1.0, saturate((z - XS_Z_NEAR) / (XS_NEAR_FULL - XS_Z_NEAR)));
  if (frac(h3.z * 31.7 + h2.x * 5.3) >= keep) return o;

  // Which layer's weight it takes (core::layers): depth slots, near last.
  int slot = min((int)(vel.w * u_pt_count.w), (int)u_pt_count.w - 1);
  float w_lo = u_lay_lo[slot];
  float w_hi = u_pass > 0.5 ? u_lay_hi[slot] : 0.0;
  if (w_lo + w_hi <= 0.0) return o;

  float2 wp = h2.xy * u_pt_area.zw + bin.xy;
  float2 p = u_pt_area.xy + wp - u_pt_area.zw * floor(wp / u_pt_area.zw);

  // Fall-in: below a front, the count from before it (see xs_flake).
  float y = p.y + h1.z * XS_FALL_BAND;
  float count = y >= bin.z ? u_pt_count.y : (y >= bin.w ? u_pt_count.z : u_pt_count.x);
  if ((float)iid >= count) return o;

  // Sway: XS_FLUTTER diameters wide, about XS_FLUTTER_HZ turns a second
  // (slower for big flakes), a whole number of turns per XS_TIME_PERIOD.
  float hz = XS_FLUTTER_HZ * (0.75 + 0.5 * h3.x) * pow(saturate(0.004 / d), 0.25);
  float turns = max(1.0, floor(hz * XS_TIME_PERIOD + 0.5));
  float omega = turns * (XS_TAU / XS_TIME_PERIOD);
  float phase = u_time * omega + h3.y * XS_TAU;
  float amp = XS_FLUTTER * d * XS_FOCAL / z; // px
  // Eddies: a slow sideways wander as it falls through them (two scales,
  // the pattern also drifting a little with time), a little up and down.
  float kw = XS_TAU / XS_WANDER_SCALE;   // per m of fall
  float ym = p.y * z / XS_FOCAL;         // its height in the air, m
  float vym = vel.y * z / XS_FOCAL;      // its fall, m/s
  float w1 = XS_TAU / XS_TIME_PERIOD * (5.0 + floor(h2.y * 4.0));
  float w2 = XS_TAU / XS_TIME_PERIOD * (9.0 + floor(h1.z * 5.0));
  float a1 = kw * ym + w1 * u_time + h2.y * 41.0;
  float a2 = 2.9 * kw * ym - w2 * u_time + h1.z * 53.0;
  float a3 = 0.7 * kw * ym + w1 * u_time + h3.x * 29.0;
  float wamp = min(XS_WANDER * XS_FOCAL / z, XS_WANDER_PX); // px
  p += amp * float2(sin(phase), -0.25 * sin(2.0 * phase)) +
       wamp * float2(0.65 * sin(a1) + 0.35 * sin(a2), 0.2 * sin(a3));
  float2 v = vel.xy + amp * omega * float2(cos(phase), -0.5 * cos(2.0 * phase)) +
             wamp * float2(0.65 * cos(a1) * (kw * vym + w1) + 0.35 * cos(a2) * (2.9 * kw * vym - w2),
                           0.2 * cos(a3) * (0.7 * kw * vym + w1));

  float dpx = d * XS_FOCAL / z;
  float coc = XS_APERTURE * XS_FOCAL * abs(1.0 / XS_FOCUS - 1.0 / z);
  float sigma2 = (dpx * dpx + coc * coc) / 8.0 + XS_MIN_SIGMA * XS_MIN_SIGMA;
  float sigma = sqrt(sigma2);
  float2 L = v * XS_EXPOSURE;
  float len = length(L);

  float fog = 1.0 - exp(-(z - XS_Z_NEAR) / XS_FOG_DIST);
  float energy = XS_OPACITY * (0.72 + 0.28 * frac(h3.z * 7.13 + h1.x * 3.7)) * (1.0 - XS_FOG_LOSS * fog);
  // Blurred near flakes keep more light (bright bokeh).
  float spread = (coc + 0.5 * len) / max(dpx, 0.5);
  float fore = saturate((XS_FOCUS - z) / XS_FOCUS * 2.5);
  energy *= lerp(1.0, XS_RADIANCE, saturate((spread - 0.5) / 1.5) * fore);
  // Tiny bright dots look bigger and brighter than they are (irradiation).
  energy *= lerp(XS_SMALL_BOOST, 1.0, saturate((dpx - 1.0) / 3.0));
  energy *= w_lo + w_hi;
  // A big, sharp, slow flake shows its outline (thin arms, lacy edge); the
  // rest are soft spots that fill XS_FILL of their disc, and near ones far
  // out of focus become a soft, slightly uneven disc.
  float shape = saturate((dpx - 4.0) / 8.0) * saturate(1.6 - coc / max(dpx, 0.1)) *
                saturate(1.6 - len / max(dpx * 1.5, 1.0));
  float disc = saturate((coc - 6.0) / 10.0) * (z < XS_FOCUS ? 1.0 : 0.0);
  // Its light spread over the blur and along the streak.
  float peak = energy * XS_FILL * min(1.0, dpx * dpx / (8.0 * sigma2)) * (2.5066 * sigma / (2.5066 * sigma + len));
  if (max(peak, energy * shape) < 0.003) return o;

  float ext = 2.5 * sigma + 1.0;
  if (shape > 0.0) ext = max(ext, 0.5 * dpx + 1.5);
  if (disc > 0.0) ext = max(ext, 0.57 * (coc + dpx) + 1.0);
  float2 e = len > 1e-3 ? L / len : float2(0.0, 1.0);
  float2 n = float2(-e.y, e.x);
  float2 k = xs_corners[vid];
  float2 off = e * k.x * (0.5 * len + ext) + n * k.y * ext;
  float2 local = p + off - u_origin;
  o.pos = float4(local / u_view * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);
  o.q = off;
  o.geo = float4(L, dpx, coc);
  // The outline: turned at random, rocking and tilting a little as it
  // sways; the mip level softens it to its size and blur.
  float texels = XS_SHAPE_TEXELS / max(dpx, 0.5);
  float lod = max(log2(max(1.0, texels)) + lerp(1.4, 0.6, saturate((dpx - 6.0) / 14.0)),
                  log2(1.0 + coc * texels));
  o.prm = float4(energy, h2.z * XS_TAU + 0.3 * sin(phase), 0.82 + 0.18 * abs(cos(0.5 * phase)),
                 min(lod, XS_SHAPE_LODS - 4.0));
  o.sel = float4(floor(frac(h3.x * 13.1 + h2.z * 7.7) * XS_SHAPES), shape, disc, w_hi > 0.0 ? 0.0 : 1.0);
  return o;
}

float4 ps_particle(XsParticle i) : SV_Target {
  float2 L = i.geo.xy;
  float dpx = i.geo.z;
  float coc = i.geo.w;
  float sigma2 = (dpx * dpx + coc * coc) / 8.0 + XS_MIN_SIGMA * XS_MIN_SIGMA;
  float sigma = sqrt(sigma2);
  float len = length(L);
  float l2 = len * len;
  float s = l2 > 1e-6 ? clamp(dot(i.q, L) / l2, -0.5, 0.5) : 0.0;
  float2 r = i.q - L * s;
  float d = length(r);
  // Soft spot: a Gaussian, its light kept along the streak.
  float soft = min(1.0, dpx * dpx / (8.0 * sigma2)) * exp(-d * d / (2.0 * sigma2)) *
               (2.5066 * sigma / (2.5066 * sigma + len));
  [branch] if (i.sel.z > 0.001) {
    // Far out of focus: a soft disc with an uneven rim, brightest inside.
    float ang = atan2(r.y, r.x);
    float seed = i.sel.x * 1.37 + i.prm.y;
    float rim = 0.5 + 0.5 * sin(3.0 * ang + seed) * cos(2.0 * ang + 2.3 * seed);
    float R = 0.5 * (coc + dpx) * (0.86 + 0.28 * rim);
    float disc = pow(saturate(1.0 - d / R), 1.6) * dpx * dpx / max(R * R * 1.68, 1e-3) * (2.0 * R / (2.0 * R + len));
    soft = lerp(soft, disc, i.sel.z);
  }
  float tex = 0.0;
  [branch] if (i.sel.y > 0.001) {
    // Sharp: the outline, averaged over its path during the exposure.
    float sn = sin(i.prm.y), cs = cos(i.prm.y);
    int taps = (int)clamp(ceil(len / 0.8), 1.0, 24.0);
    float scale = 0.5 / (XS_SHAPE_EXTENT * max(dpx, 0.5));
    [loop] for (int k = 0; k < taps; k++) {
      float2 qk = i.q - L * (((float)k + 0.5) / (float)taps - 0.5);
      float2 t = float2(cs * qk.x + sn * qk.y, (cs * qk.y - sn * qk.x) / i.prm.z);
      float2 uv = t * scale + 0.5;
      // Faded out past the outline's reach (a shape is one diameter
      // across, the tile 1.2): the clamped sampler repeats the edge texel,
      // which in the small mips is not empty, and the tile is square.
      float edge = saturate((0.5 - length(uv - 0.5)) * 12.0);
      [branch] if (edge > 0.0)
        tex += edge * u_shapes.SampleLevel(u_santa_smp, float3(uv, i.sel.x), i.prm.w).r;
    }
    tex /= (float)taps;
  }
  float a = min(i.prm.x * lerp(soft * XS_FILL, tex, i.sel.y), XS_MAX_OPACITY);
  float2 local = i.pos.xy / u_scale;
  bool pile_pass = u_pass > 0.5;
  // Behind the pile (ps_main draws the pile over the flakes in the desktop
  // layer and ends them there in the overlay, except over windows).
  float up = u_res.y - u_pile_geom.x - local.y;
  if (u_pile_geom.y > 0.0 && up < u_pile_geom.y &&
      (pile_pass || !xs_occluded(local, (int)u_ledge_count.y))) {
    float h = xs_pile_height(local.x);
    a *= 1.0 - smoothstep(-0.5, 0.5, h - up);
  }
  // Desktop pass: flakes under Santa go behind him.
  if (pile_pass && i.sel.w > 0.5 && u_santa_rect.z > 0.0)
    a *= 1.0 - xs_santa(local).a;
  if (a < 0.002) discard;
  return float4(u_color * a, a);
}
