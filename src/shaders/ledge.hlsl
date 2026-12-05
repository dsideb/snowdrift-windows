// SPDX-License-Identifier: GPL-3.0-or-later
//
// Snow lying on top of one window, drawn in its own small window stacked
// right above that window (src/ledge_window.rs), so windows above it hide it
// exactly. Port of the lying mode of snowdrift-gnome's ledge.frag.glsl.
// The app prepends XS_LEDGE_SAMPLES (float) and XS_LEDGE_VECS (int).

cbuffer Ledge : register(b0) {
  float4 u_geom;  // window width, snow height above its top edge (logical px), physical px per logical px, tallest sample + 1 px
  float4 u_blend; // x: 0..1 from u_prev to u_h (a pile step eases in)
  float4 u_pad;   // room left and right of the window, below its top edge (logical px), time (s), random seed
  float4 u_h[XS_LEDGE_VECS];    // heights, 4 samples per float4, left to right
  float4 u_prev[XS_LEDGE_VECS]; // the heights before the last step
};

// Full-screen triangle, no vertex buffer.
float4 vs_main(uint id : SV_VertexID) : SV_Position {
  float2 uv = float2((id << 1) & 2, id & 2);
  return float4(uv * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);
}

float xs_sample(float i) {
  float v = floor(i * 0.25);
  float4 pick = float4(i - v * 4.0 == float4(0.0, 1.0, 2.0, 3.0));
  int k = (int)v;
  return dot(lerp(u_prev[k], u_h[k], u_blend.x), pick);
}

float xs_height(float x, float width) {
  float s = saturate(x / width) * (XS_LEDGE_SAMPLES - 1.0);
  float i0 = min(floor(s), XS_LEDGE_SAMPLES - 2.0);
  return lerp(xs_sample(i0), xs_sample(i0 + 1.0), s - i0);
}

// "Hash without sine" (Dave Hoskins, MIT).
float xs_hash(float2 p) {
  float3 p3 = frac(p.xyx * 0.1031);
  p3 += dot(p3, p3.yzx + 33.33);
  return frac((p3.x + p3.y) * p3.z);
}

// Smooth value noise, 0..1.
float xs_noise(float2 p) {
  float2 c = floor(p);
  float2 f = p - c;
  f = f * f * (3.0 - 2.0 * f);
  float a = xs_hash(c);
  float b = xs_hash(c + float2(1.0, 0.0));
  float d = xs_hash(c + float2(0.0, 1.0));
  float e = xs_hash(c + float2(1.0, 1.0));
  return lerp(lerp(a, b, f.x), lerp(d, e, f.x), f.y);
}

// Slowly changing 0..1 at x px along the window (changes over ~20 s).
float xs_vary(float x, float salt) {
  return xs_noise(float2(x / 17.0 + salt, u_pad.z * 0.05 + u_pad.w + salt));
}

// Snow overhanging the window's left and right ends, px: up to
// XS_SIDE_OVERHANG, at most half the snow's height there, varying slowly.
float xs_side(float h_end, float salt) {
  return min(XS_SIDE_OVERHANG, 0.5 * h_end) * (0.5 + 0.5 * xs_noise(float2(salt, u_pad.z * 0.05 + u_pad.w)));
}

// Height at x px from the window's left end, with convex, rounded ends that
// overhang the ends by `el` and `er` px: the snow has no wall to lean on, so
// within `reach` px of either end it rounds off like a quarter ellipse from
// the height at `reach`. Only where the snow runs on to the end.
float xs_shaped(float x, float width, float top, float el, float er) {
  float xc = clamp(x, 0.0, width);
  float h = (x < 0.0 || x > width) ? 0.0 : xs_height(xc, width);
  float reach = min(4.0 + 1.2 * top, 0.3 * width);
  bool left = x < 0.5 * width;
  float d = left ? x + el : width + er - x; // px from the (overhanging) end
  if (d <= 0.0) return 0.0;
  if (d < reach) {
    float hr = xs_height(clamp(left ? reach - el : width - reach + er, 0.0, width), width);
    float hn = xs_height(left ? min(0.35 * reach, width) : max(width - 0.35 * reach, 0.0), width);
    float on = saturate(hn / (0.15 * hr + 0.01));
    float e = 1.0 - d / reach;
    h = max(h, on * hr * sqrt(max(1.0 - e * e, 0.0)));
  }
  return h;
}

// Premultiplied output: bluish body, lit band under the surface, a slightly
// darker line where the snow touches the window.
float4 ps_main(float4 pos : SV_Position) : SV_Target {
  float2 p = pos.xy / u_geom.z;
  float w = u_geom.x;
  float x = p.x - u_pad.x;    // px from the window's left end
  float up = u_geom.y - p.y;  // px above the window's top edge (< 0: over the window)
  if (up >= u_geom.w) return float4(0.0, 0.0, 0.0, 0.0);
  float el = xs_side(xs_height(0.0, w), 3.7);
  float er = xs_side(xs_height(w, w), 9.1);
  float h = xs_shaped(x, w, u_geom.w, el, er);
  if (h <= 0.0) return float4(0.0, 0.0, 0.0, 0.0);
  float a;
  float3 c;
  if (up >= 0.0) {
    float depth = h - up;
    a = smoothstep(-0.5, 0.5, depth);
    float lit = 1.0 - smoothstep(1.0, 5.0, depth);
    c = lerp(float3(0.85, 0.89, 0.96), float3(1.0, 1.0, 1.0), 0.85 * lit);
    c *= lerp(0.94, 1.0, smoothstep(0.0, 1.5, up));
  } else {
    // The lip hanging over the window's edge: up to XS_LIP px, at most a
    // third of the snow above, varying slowly along the edge; shaded underneath.
    float lip = min(XS_LIP, 0.3 * h) * (0.35 + 0.65 * xs_vary(x, 0.0));
    float depth = lip + up;
    a = smoothstep(-0.5, 0.5, depth);
    c = lerp(float3(0.74, 0.79, 0.88), float3(0.85, 0.89, 0.96), saturate(depth / max(lip, 0.5)));
  }
  return float4(c * a, a);
}
