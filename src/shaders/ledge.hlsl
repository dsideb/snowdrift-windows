// SPDX-License-Identifier: GPL-3.0-or-later
//
// Snow lying on top of one window, drawn in its own small window stacked
// right above that window (src/ledge_window.rs), so windows above it hide it
// exactly. Port of the lying mode of snowdrift-gnome's ledge.frag.glsl.
// The app prepends XS_LEDGE_SAMPLES (float) and XS_LEDGE_VECS (int).

cbuffer Ledge : register(b0) {
  float4 u_geom;  // strip width, strip height (logical px), physical px per logical px, tallest sample + 1 px
  float4 u_blend; // x: 0..1 from u_prev to u_h (a pile step eases in)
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

// Height with convex, rounded ends: a window top has no wall to lean on, so
// within `reach` px of either end the snow rounds off like a quarter ellipse
// from the height at `reach`. Only where the snow runs on to the end.
float xs_shaped(float x, float width, float top) {
  float h = xs_height(x, width);
  float reach = min(4.0 + 1.2 * top, 0.3 * width);
  float d = min(x, width - x);
  if (d < reach) {
    bool left = x < 0.5 * width;
    float hr = xs_height(left ? reach : width - reach, width);
    float hn = xs_height(left ? 0.35 * reach : width - 0.35 * reach, width);
    float on = saturate(hn / (0.15 * hr + 0.01));
    float e = 1.0 - max(d, 0.0) / reach;
    h = max(h, on * hr * sqrt(max(1.0 - e * e, 0.0)));
  }
  return h;
}

// Premultiplied output: bluish body, lit band under the surface, a slightly
// darker line where the snow touches the window.
float4 ps_main(float4 pos : SV_Position) : SV_Target {
  float2 p = pos.xy / u_geom.z;
  float up = u_geom.y - p.y; // px above the window's top edge
  if (up >= u_geom.w) return float4(0.0, 0.0, 0.0, 0.0);
  float depth = xs_shaped(p.x, u_geom.x, u_geom.w) - up;
  float a = smoothstep(-0.5, 0.5, depth);
  float lit = 1.0 - smoothstep(1.0, 5.0, depth);
  float3 c = lerp(float3(0.85, 0.89, 0.96), float3(1.0, 1.0, 1.0), 0.85 * lit);
  c *= lerp(0.9, 1.0, smoothstep(0.0, 1.5, up));
  return float4(c * a, a);
}
