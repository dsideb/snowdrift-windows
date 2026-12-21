// SPDX-License-Identifier: GPL-3.0-or-later
//
// Falling snow and the bottom pile. The pile, spindrift and crumbling parts
// are ports of snowdrift-gnome's src/shaders/snow.frag.glsl and
// ledge.frag.glsl; the falling flakes are this port's own (particles).
// Shader model 4.0 (feature level 10_0 and up); cs_flakes and vs_flake
// (#ifdef XS_SM5) are shader model 5.0, used from feature level 11_0.
//
// The app prepends #defines from src/core/snowfield.rs (XS_TIME_PERIOD,
// XS_FALL_BAND), src/core/particles.rs (XS_BINS ...) and, from
// src/core/heightmap.rs, XS_PILE_SAMPLES, XS_PILE_VECS (samples / 4) and
// XS_PILE_STEP_SECONDS.
//
// Per window: a clear, then ps_main, a full-screen triangle scissored to
// where it can draw something (gpu.rs main_regions), draws the snow pile
// at the bottom of the monitor (heights from src/core/heightmap.rs in a
// second constant buffer, uploaded only when the pile changed), Santa and,
// in strong wind, spindrift: streaks of snow blown off the pile's crests
// (the pile's erosion itself is CPU work in the heightmap; this is only its
// visible part, src/core/spindrift.rs), and in the overlay the snow
// crumbling off windows. Then the falling flakes, one small quad each, both
// styles (Classic round dots, Realistic camera flakes): cs_flakes places
// every flake once and keeps the ones on this window, vs_flake / ps_particle
// draw those (without compute shaders vs_particle places each flake per
// vertex instead); flakes end where they reach the pile and go behind Santa.

cbuffer Snow : register(b0) {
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
  float4 u_split;   // depths this pass draws (0 far .. 1 near, src/core/layers.rs): [x, y)
                    // (desktop pass: under Santa) and, desktop pass only, [z, w) over Santa
  float4 u_santa_rect;  // Santa in this window, logical px: x, y, width, height (0: none)
  float4 u_santa_frame; // frame, frames in the sheet, mirrored (0/1), texture LOD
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
// but in its own windows, each stacked right above its window
// (src/ledge_window.rs, ledge.hlsl), as GNOME stacks an actor above each
// window: so windows above it hide it exactly.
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
  // No holes: a gradient from grey (20 %) to white.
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
    // Santa, then the pile over him (Santa flies behind the piles, as on
    // GNOME). The flakes come after, in ps_particle: the ones under Santa
    // and the pile leave him and it be.
    float4 col = xs_santa(local);
    col = float4(pc * pa, pa) + col * (1.0 - pa);
    // The spindrift is added light (premultiplied, no alpha of its own), so
    // it has no border against the pile.
    col.rgb += u_color * da;
    return col;
  }
  // Snow falling off windows. (Snow lying on windows is drawn in its own
  // windows, stacked above theirs; the flakes in ps_particle.)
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
  return float4(lc * la, la);
}

// ---------------------------------------------------------------------------
// Falling flakes (src/core/particles.rs): one small quad per flake, drawn
// after ps_main with premultiplied blending. No per-flake data: instance
// number -> hashes -> the flake's size, depth, place and sway; per depth bin
// the CPU gives the drift and fall offsets (wrapped to the repeating area),
// screen velocity and fall-in fronts.
//
// Classic: solid round dots, depth uniform, size and opacity per depth bin
// from the CPU (u_pt_look), each swaying at its own pace (XS_SWAY_*).
//
// Realistic: a camera's look: flakes uniform in 3D, image size XS_FOCAL x
// size / depth, thin-lens blur (circle of confusion), a streak over the
// exposure, and each flake keeps its light however much it spreads, so
// small and blurred flakes are faint.

cbuffer Particles : register(b4) {
  float4 u_pt_bin[XS_BINS];  // x, y offset (logical px)
  float4 u_pt_vel[XS_BINS];  // velocity px/s (x, y down), depth m (Classic: the depth it falls like), depth 0 far .. 1 near
  float4 u_pt_look[XS_BINS]; // Classic: diameter px, opacity, Sway setting
  float4 u_pt_area;          // repeating area: left, top, width, height (logical px)
  float4 u_pt_count;         // spawn history: newest slot, its age (s at fall speed 100 %), area in million px, fall speed
  float4 u_pt_size[XS_SIZE_VECS]; // diameter quantiles, m
  float4 u_pt_cam;           // smallest flake drawn (px), farthest depth (m), Classic (1), size multiplier
  float4 u_pt_hist[XS_HISTORY / 4]; // spawn history ring: flakes per million px that entered in each slot
  float4 u_pt_motion;        // Classic sway clock (s, wrapped at XS_SWAY_PERIOD), Snow opacity (0..1),
                             // flakes drawn (instances, set by gpu.rs), Realistic's
                             // faint-flake cut (peak opacity; core::particles::far_limits)
  float4 u_pt_range;         // Realistic's farthest depth (m, 0 = none), share of it fading out,
                             // nearest depth (m, Near distance), depth with no near thinning (m)
  float4 u_pt_spin;          // Flake rotation setting (0..2)
};

// Outlines of big, sharp flakes (core::flake_shapes): coverage tiles with
// mips, each covering XS_SHAPE_EXTENT diameters either side of the centre.
Texture2DArray u_shapes : register(t1);

struct XsParticle {
  float4 pos : SV_Position;
  float2 q : TEXCOORD0;                   // px from the streak's centre (logical)
  nointerpolation float4 geo : TEXCOORD1; // streak (px), image size dpx, blur coc (px)
  nointerpolation float4 prm : TEXCOORD2; // light, turn, tilt, mip level
  nointerpolation float4 sel : TEXCOORD3; // shape tile, shape weight (-1: Classic dot), soft disc weight, under Santa
};

float xs_pt_size(float u) {
  float k = u * XS_SIZE_STEPS;
  uint i = min((uint)k, (uint)(XS_SIZE_STEPS - 1));
  float a = u_pt_size[i / 4u][i % 4u];
  uint j = i + 1u;
  float b = u_pt_size[j / 4u][j % 4u];
  return lerp(a, b, k - (float)i);
}

// One flake as placed for this window (core::particles): its quad's centre
// in this window's logical px, the streak's direction, the quad's half
// length along it and half width across, and what the pixel shader needs.
// The quad's corners are centre +- e * half_len +- (-e.y, e.x) * half_width.
struct XsFlake {
  float4 ce;  // centre xy (logical px in this window), direction e xy (unit)
  float4 ext; // half length along e, half width across, unused x2
  float4 geo; // as XsParticle
  float4 prm;
  float4 sel;
};

// True when the flake's quad reaches into this window.
bool xs_on_window(XsFlake f) {
  float2 e = abs(f.ce.zw);
  float2 half_box = e * f.ext.x + e.yx * f.ext.y;
  return all(f.ce.xy + half_box >= 0.0) && all(f.ce.xy - half_box <= u_view);
}

// Places flake `iid` for this window. False when it is not drawn: not
// falling now, not in this pass's depths, too faint, or off this window.
bool xs_flake(uint iid, out XsFlake f) {
  f.ce = float4(0.0, 0.0, 1.0, 0.0);
  f.ext = float4(0.0, 0.0, 0.0, 0.0);
  f.geo = float4(0.0, 0.0, 1.0, 0.0);
  f.prm = float4(0.0, 0.0, 1.0, 0.0);
  f.sel = float4(0.0, 0.0, 0.0, 0.0);
  float2 id = float2((float)(iid & 4095u), (float)(iid >> 12));
  float3 h1 = xs_hash32(id + float2(0.37, 211.0));
  float3 h2 = xs_hash32(id + float2(57.1, 419.0));
  float3 h3 = xs_hash32(id + float2(131.7, 17.0));

  bool classic = u_pt_cam.z > 0.5;
  float d = 0.0;
  int b;
  if (classic) {
    // Depth uniform from far to near, as GNOME's layers had equal counts.
    b = min((int)(h1.y * XS_BINS), XS_BINS - 1);
  } else {
    // Size, then depth: uniform in the volume out to where it looks
    // u_pt_cam.x px (so small flakes stay near, big ones are seen far).
    d = xs_pt_size(h1.x);
    float zmax = min(d * XS_FOCAL / u_pt_cam.x, u_pt_cam.y);
    float znp = pow(XS_Z_MIN, XS_DEPTH_POWER);
    float zp = znp + h1.y * max(pow(max(zmax, XS_Z_MIN), XS_DEPTH_POWER) - znp, 0.0);
    float zr = pow(max(zp, znp), 1.0 / XS_DEPTH_POWER);
    float t = (1.0 / zr - 1.0 / u_pt_cam.y) / (1.0 / XS_Z_MIN - 1.0 / u_pt_cam.y);
    b = clamp((int)(t * XS_BINS), 0, XS_BINS - 1);
  }
  float4 bin = u_pt_bin[b];
  float4 vel = u_pt_vel[b];
  float z = vel.z;
  // Near distance: no flake nearer than u_pt_range.z, and near flakes are
  // rarer, so big ones in front only pass now and then.
  if (!classic) {
    if (z < u_pt_range.z) return false;
    float keep = lerp(XS_NEAR_KEEP, 1.0, saturate((z - u_pt_range.z) / max(u_pt_range.w - u_pt_range.z, 1e-3)));
    if (frac(h3.z * 31.7 + h2.x * 5.3) >= keep) return false;
  }
  d *= u_pt_cam.w; // the Snow size setting

  // Which pass draws it (core::layers): by depth, 0 far .. 1 near.
  float w_lo = (vel.w >= u_split.x && vel.w < u_split.y) ? 1.0 : 0.0;
  float w_hi = (u_pass > 0.5 && vel.w >= u_split.z && vel.w < u_split.w) ? 1.0 : 0.0;
  if (w_lo + w_hi <= 0.0) return false;

  float2 wp = h2.xy * u_pt_area.zw + bin.xy;
  float2 p = u_pt_area.xy + wp - u_pt_area.zw * floor(wp / u_pt_area.zw);

  // Spawn history (core::particles HISTORY): the flake entered the area's
  // top `age` s ago (a little later for some, so a change arrives as a
  // loose band); it exists if the snow that entered then had this many.
  // Ages are in s of fall at fall speed 100 %, so the Fall speed setting
  // does not change them.
  float age = (p.y - u_pt_area.y - h1.z * XS_FALL_BAND) * u_pt_count.w / max(vel.y, 1e-3);
  float after = age - u_pt_count.y;
  uint back = after <= 0.0 ? 0u : (uint)min(floor(after / XS_SLOT) + 1.0, (float)XS_HISTORY - 1.0);
  uint slot = ((uint)u_pt_count.x + (uint)XS_HISTORY - back) % (uint)XS_HISTORY;
  float count = min(u_pt_hist[slot / 4u][slot % 4u] * u_pt_count.z, XS_MAX_FLAKES);
  if ((float)iid >= count) return false;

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
  float2 eddy = float2(0.65 * sin(a1) + 0.35 * sin(a2), 0.2 * sin(a3));
  if (classic) {
    // A solid round dot: 0.6..1 of its depth's diameter, opaque in the
    // middle, soft at the rim (as GNOME's). It sways from side to side at
    // its own slow pace, A px/s at most, its fall speed pulsing a little:
    // the offsets are the integrals of those speeds (core::particles).
    float4 look = u_pt_look[b];
    float hs = frac(h3.z * 17.3 + h1.x * 3.1);
    float ha = frac(h2.x * 11.7 + h3.y * 5.9);
    float turns = floor(lerp(XS_SWAY_RATE_MIN, XS_SWAY_RATE_MAX, hs) * XS_SWAY_PERIOD / (10.0 * XS_TAU) + 0.5);
    float rate = max(turns, 1.0) * 10.0 * XS_TAU / XS_SWAY_PERIOD; // rad/s
    float phi = rate * u_pt_motion.x + h3.y * XS_TAU;
    float A = look.z * (lerp(XS_SWAY_FAR_MIN, XS_SWAY_FAR_MAX, ha) + XS_SWAY_DEPTH * vel.w);
    p.x += A / rate * (sin(phi) + XS_SWAY_HARMONIC_WEIGHT / XS_SWAY_HARMONIC * sin(XS_SWAY_HARMONIC * phi));
    p.y -= vel.y * XS_SWAY_FLUTTER / (XS_SWAY_FLUTTER_RATE * rate) * cos(XS_SWAY_FLUTTER_RATE * phi);
    float r = 0.5 * look.x * lerp(0.6, 1.0, h2.z);
    f.ce = float4(p - u_origin, 1.0, 0.0);
    f.ext = float4(r + 1.0, r + 1.0, 0.0, 0.0);
    f.geo = float4(0.0, 0.0, r, 0.0);
    f.prm = float4(look.y, 0.0, 1.0, 0.0);
    f.sel = float4(0.0, -1.0, 0.0, w_hi > 0.0 ? 0.0 : 1.0);
    return xs_on_window(f);
  }
  float wamp = min(XS_WANDER * XS_FOCAL / z, XS_WANDER_PX); // px
  p += amp * float2(sin(phase), -0.25 * sin(2.0 * phase)) + wamp * eddy;
  float2 v = vel.xy + amp * omega * float2(cos(phase), -0.5 * cos(2.0 * phase)) +
             wamp * float2(0.65 * cos(a1) * (kw * vym + w1) + 0.35 * cos(a2) * (2.9 * kw * vym - w2),
                           0.2 * cos(a3) * (0.7 * kw * vym + w1));

  float dpx = d * XS_FOCAL / z;
  float coc = XS_APERTURE * XS_FOCAL * abs(1.0 / XS_FOCUS - 1.0 / z);
  float sigma2 = (dpx * dpx + coc * coc) / 8.0 + XS_MIN_SIGMA * XS_MIN_SIGMA;
  float sigma = sqrt(sigma2);
  float2 L = v * XS_EXPOSURE;
  float len = length(L);

  float fog = 1.0 - exp(-max(z - XS_Z_NEAR, 0.0) / XS_FOG_DIST);
  float energy = XS_OPACITY * (0.72 + 0.28 * frac(h3.z * 7.13 + h1.x * 3.7)) * (1.0 - XS_FOG_LOSS * fog);
  // Far distance below the cut's reach: flakes end at a depth, fading out.
  if (u_pt_range.x > 0.0) {
    float fade = saturate((u_pt_range.x - z) / (u_pt_range.y * u_pt_range.x));
    if (fade <= 0.0) return false;
    energy *= fade;
  }
  // Blurred near flakes keep more light (bright bokeh).
  float spread = (coc + 0.5 * len) / max(dpx, 0.5);
  float fore = saturate((XS_FOCUS - z) / XS_FOCUS * 2.5);
  energy *= lerp(1.0, XS_RADIANCE, saturate((spread - 0.5) / 1.5) * fore);
  // Tiny bright dots look bigger and brighter than they are (irradiation).
  energy *= lerp(XS_SMALL_BOOST, 1.0, saturate((dpx - 1.0) / 3.0));
  // A big, sharp, slow flake shows its outline (thin arms, lacy edge); the
  // rest are soft spots that fill XS_FILL of their disc, and near ones far
  // out of focus become a soft, slightly uneven disc.
  float shape = saturate((dpx - 4.0) / 8.0) * saturate(1.6 - coc / max(dpx, 0.1)) *
                saturate(1.6 - len / max(dpx * 1.5, 1.0));
  float disc = saturate((coc - 6.0) / 10.0) * (z < XS_FOCUS ? 1.0 : 0.0);
  // Its light spread over the blur and along the streak.
  float peak = energy * XS_FILL * min(1.0, dpx * dpx / (8.0 * sigma2)) * (2.5066 * sigma / (2.5066 * sigma + len));
  if (max(peak, energy * shape) < u_pt_motion.w) return false; // Far distance

  float ext = 2.5 * sigma + 1.0;
  if (shape > 0.0) ext = max(ext, 0.5 * dpx + 1.5);
  if (disc > 0.0) ext = max(ext, 0.57 * (coc + dpx) + 1.0);
  float2 e = len > 1e-3 ? L / len : float2(0.0, 1.0);
  f.ce = float4(p - u_origin, e);
  f.ext = float4(0.5 * len + ext, ext, 0.0, 0.0);
  f.geo = float4(L, dpx, coc);
  // The outline: turned at random, rocking and tilting a little as it
  // sways; the mip level softens it to its size and blur.
  float texels = XS_SHAPE_TEXELS / max(dpx, 0.5);
  float lod = max(log2(max(1.0, texels)) + lerp(1.4, 0.6, saturate((dpx - 6.0) / 14.0)),
                  log2(1.0 + coc * texels));
  // Flake rotation: a steady spin on its own axis, either way, a whole
  // number of turns per XS_TIME_PERIOD (core::particles SPIN_*).
  float spin_hz = u_pt_spin.x * XS_SPIN_TURNS * lerp(XS_SPIN_LOW, 1.0, frac(h1.z * 19.3 + h2.y * 7.1));
  float spin_turns = floor(spin_hz * XS_TIME_PERIOD + 0.5) * (frac(h3.x * 23.9 + h1.y * 3.3) < 0.5 ? -1.0 : 1.0);
  float spin = spin_turns * (XS_TAU / XS_TIME_PERIOD) * u_time;
  f.prm = float4(energy, h2.z * XS_TAU + 0.3 * sin(phase) + spin, 0.82 + 0.18 * abs(cos(0.5 * phase)),
                 min(lod, XS_SHAPE_LODS - 4.0));
  f.sel = float4(floor(frac(h3.x * 13.1 + h2.z * 7.7) * XS_SHAPES), shape, disc, w_hi > 0.0 ? 0.0 : 1.0);
  return xs_on_window(f);
}

// A quad corner (k: -1 or 1 on each axis) of a placed flake.
XsParticle xs_corner(XsFlake f, float2 k) {
  XsParticle o;
  float2 e = f.ce.zw;
  float2 off = e * k.x * f.ext.x + float2(-e.y, e.x) * k.y * f.ext.y;
  float2 local = f.ce.xy + off;
  o.pos = float4(local / u_view * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);
  o.q = off;
  o.geo = f.geo;
  o.prm = f.prm;
  o.sel = f.sel;
  return o;
}

static const float2 xs_corners[6] = {
  float2(-1.0, -1.0), float2(1.0, -1.0), float2(-1.0, 1.0),
  float2(-1.0, 1.0), float2(1.0, -1.0), float2(1.0, 1.0)
};

// Fallback without compute shaders (feature level 10): each of a flake's 6
// vertices places the flake again.
XsParticle vs_particle(uint vid : SV_VertexID, uint iid : SV_InstanceID) {
  XsFlake f;
  if (!xs_flake(iid, f)) {
    XsParticle o;
    o.pos = float4(-2.0, -2.0, 0.0, 1.0); // culled
    o.q = float2(0.0, 0.0);
    o.geo = f.geo;
    o.prm = f.prm;
    o.sel = f.sel;
    return o;
  }
  return xs_corner(f, xs_corners[vid]);
}

#ifdef XS_SM5
// cs_flakes places every flake once per draw and keeps the ones on this
// window; vs_flake draws those, 4 vertices each (a triangle strip), and
// DrawInstancedIndirect takes their count from the append buffer.
AppendStructuredBuffer<XsFlake> u_placed : register(u0);
StructuredBuffer<XsFlake> u_flakes : register(t2);

[numthreads(64, 1, 1)]
void cs_flakes(uint3 id : SV_DispatchThreadID) {
  if ((float)id.x >= u_pt_motion.z) return; // the last group's spare threads
  XsFlake f;
  if (xs_flake(id.x, f)) u_placed.Append(f);
}

XsParticle vs_flake(uint vid : SV_VertexID, uint iid : SV_InstanceID) {
  return xs_corner(u_flakes[iid], float2((vid & 1u) ? 1.0 : -1.0, (vid & 2u) ? 1.0 : -1.0));
}
#endif

// Realistic flake's opacity at this pixel.
float xs_camera_flake(XsParticle i) {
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
    // Turned with the flake (its rim shape is fixed per shape tile).
    float ang = atan2(r.y, r.x) - i.prm.y;
    float seed = i.sel.x * 1.37;
    float rim = 0.5 + 0.5 * sin(3.0 * ang + seed) * cos(2.0 * ang + 2.3 * seed);
    float R = 0.5 * (coc + dpx) * (0.86 + 0.28 * rim);
    float disc = pow(saturate(1.0 - d / R), 1.6) * dpx * dpx / max(R * R * 1.68, 1e-3) * (2.0 * R / (2.0 * R + len));
    soft = lerp(soft, disc, i.sel.z);
  }
  float tex = 0.0;
  [branch] if (i.sel.y > 0.001) {
    // Sharp: the outline, averaged over its path during the exposure.
    float sn = sin(i.prm.y), cs = cos(i.prm.y);
    // One tap per 0.8 px of streak, at most XS_MAX_TAPS (8; 24 cost a lot in
    // wind for no visible gain); taps spaced wider than 2 px read a slightly
    // softer mip so the copies along the streak still merge.
    float ntaps = clamp(ceil(len / 0.8), 1.0, XS_MAX_TAPS);
    int taps = (int)ntaps;
    float lod = i.prm.w + max(0.0, log2(len / ntaps * 0.5));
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
        tex += edge * u_shapes.SampleLevel(u_santa_smp, float3(uv, i.sel.x), lod).r;
    }
    tex /= (float)taps;
  }
  return min(i.prm.x * lerp(soft * XS_FILL, tex, i.sel.y), XS_MAX_OPACITY);
}

float4 ps_particle(XsParticle i) : SV_Target {
  float a;
  [branch] if (i.sel.y < -0.5) {
    float r = i.geo.z;
    a = i.prm.x * (1.0 - smoothstep(r * 0.35, r, length(i.q)));
  } else {
    a = xs_camera_flake(i);
  }
  a *= u_pt_motion.y; // the Snow opacity setting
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
