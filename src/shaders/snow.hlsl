// SPDX-License-Identifier: GPL-3.0-or-later
//
// Falling snow, drawn procedurally: no textures, no per-flake data.
// Port of the flake part of snowdrift-gnome's src/shaders/snow.frag.glsl;
// keep the two in step. Shader model 4.0 (feature level 10_0 and up).
//
// The app prepends #defines from src/core/snowfield.rs (XS_CELL_PERIOD,
// XS_TIME_PERIOD, XS_RADIUS, XS_WOBBLE, XS_WOBBLE_TURNS_MIN/MAX) and XS_REACH
// (0 = own cell only, 1 = the 2x2 cells nearest the pixel).
//
// Up to four depth layers. Each layer is a grid of square cells with at most
// one flake per cell; a pixel only looks at nearby cells, so the cost does not
// depend on how many flakes there are. Per-layer values are packed in float4s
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
  float u_scale;   // physical px per logical px (monitor DPI / 96)
  float u_pad;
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

// Coverage (0..1) of the flake in cell c + n, if any, at in-cell position f.
float xs_flake(float2 c, float2 n, float2 f, float prob, float seed) {
  float2 id = xs_mod(c + n, XS_CELL_PERIOD) + float2(seed, seed * 1.7);
  if (xs_hash12(id) >= prob) return 0.0;
  float3 h = xs_hash32(id + 19.19);
  float turns = floor(lerp(XS_WOBBLE_TURNS_MIN, XS_WOBBLE_TURNS_MAX + 0.999, h.z));
  float wobble = XS_WOBBLE * sin(u_time * turns * (XS_TAU / XS_TIME_PERIOD) + h.x * XS_TAU);
  float2 centre = n + XS_MARGIN + (1.0 - 2.0 * XS_MARGIN) * h.xy;
  centre.x += wobble;
  float radius = XS_RADIUS * lerp(0.6, 1.0, h.y);
  float d = length(f - centre);
  return 1.0 - smoothstep(radius * 0.35, radius, d);
}

// Coverage (0..1) of one layer at logical pixel `px`.
float xs_layer(float2 px, float cell, float prob, float2 off, float seed) {
  if (cell <= 0.0) return 0.0;
  float2 p = px / cell - off;
  float2 c = floor(p);
  float2 f = p - c;
  float cover = 0.0;
#if XS_REACH == 0
  cover = xs_flake(c, float2(0.0, 0.0), f, prob, seed);
#else
  // A flake reaches at most XS_RADIUS + XS_WOBBLE (0.28 cell) past its own
  // cell, so only the neighbours on the side of the pixel's nearer edges can
  // cover it: a 2x2 block gives exactly the 3x3 result with 4 cells, not 9.
  float2 s = f < 0.5 ? -1.0 : 1.0;
  cover = max(max(xs_flake(c, float2(0.0, 0.0), f, prob, seed), xs_flake(c, float2(s.x, 0.0), f, prob, seed)),
              max(xs_flake(c, float2(0.0, s.y), f, prob, seed), xs_flake(c, s, f, prob, seed)));
#endif
  return cover;
}

// Premultiplied output; the swap chain is composed with premultiplied alpha.
float4 ps_main(float4 pos : SV_Position) : SV_Target {
  float2 px = u_origin + pos.xy / u_scale;
  float clear = 1.0;
  clear *= 1.0 - u_alpha.x * xs_layer(px, u_cell.x, u_prob.x, float2(u_offx.x, u_offy.x), 11.0);
  clear *= 1.0 - u_alpha.y * xs_layer(px, u_cell.y, u_prob.y, float2(u_offx.y, u_offy.y), 37.0);
  clear *= 1.0 - u_alpha.z * xs_layer(px, u_cell.z, u_prob.z, float2(u_offx.z, u_offy.z), 71.0);
  clear *= 1.0 - u_alpha.w * xs_layer(px, u_cell.w, u_prob.w, float2(u_offx.w, u_offy.w), 113.0);
  float a = 1.0 - clear;
  return float4(u_color * a, a);
}
