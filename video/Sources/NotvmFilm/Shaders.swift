// Metal source, compiled at start-up. One vertex/fragment pair draws everything (solid and gradient
// shapes with signed-distance edges, pictures, glyph masks, a travelling light), and two compute
// kernels average the subframes of a motion-blurred frame down to 1920x1080.

let shaderSource = """
#include <metal_stdlib>
using namespace metal;

struct Vtx { float2 pos; float2 local; float2 uv; float w; float alpha; };

struct Uni {
  float4 c0, c1, c2, c3;
  float4 stops;     // positions of the four colour stops
  float4 grad;      // linear: p0.xy p1.xy; radial: centre.xy r0 r1
  float4 box;       // centre.xy, half size.xy
  float4 shape;     // corner radius, superellipse exponent, edge softness, ring width
  int4 mode;        // paint, mask, shape, flags (1 premultiplied texture, 2 clip to quad)
  float4 params;    // opacity, number of stops, saturation, brightness
  float4 sweep;     // position along the direction (screen px), width, strength, angle
  float4 sweepColor;
  float4 fade;      // screen-space fade: y0, y1, alpha at y0, alpha at y1 (off when y0 == y1)
  float4 capsule;   // a.xy, b.xy
  float4 clipRect;  // screen px x0 y0 x1 y1 (off when x1 <= x0)
  float4 clipA;     // clip quad corners p0 p1 in screen px, clockwise as seen
  float4 clipB;     // p2 p3
};

struct V2F {
  float4 pos [[position]];
  float2 local;
  float2 uv;
  float2 screen [[center_no_perspective]];
  float alpha;
};

vertex V2F vs(uint vid [[vertex_id]], const device Vtx* v [[buffer(0)]], constant float2& frame [[buffer(1)]]) {
  Vtx i = v[vid];
  float2 ndc = float2(i.pos.x / frame.x * 2.0 - 1.0, 1.0 - i.pos.y / frame.y * 2.0);
  V2F o;
  o.pos = float4(ndc * i.w, 0.0, i.w);
  o.local = i.local;
  o.uv = i.uv;
  o.screen = i.pos;
  o.alpha = i.alpha;
  return o;
}

// Rounded box whose corners are superellipses (exponent 2 is a circle, about 2.7 is "continuous").
static float sdBox(float2 p, float2 b, float r, float n) {
  r = min(r, min(b.x, b.y));
  float2 q = abs(p) - b + r;
  if (q.x > 0.0 && q.y > 0.0 && r > 0.0) {
    float2 a = q / r;
    return (pow(pow(a.x, n) + pow(a.y, n), 1.0 / n) - 1.0) * r;
  }
  return max(q.x, q.y) - r;
}

static float sdSegment(float2 p, float2 a, float2 b) {
  float2 pa = p - a, ba = b - a;
  float h = clamp(dot(pa, ba) / max(dot(ba, ba), 1e-6), 0.0, 1.0);
  return length(pa - ba * h);
}

static float cover(float d, float soft, float fw) {
  if (soft > 0.0) return 1.0 - smoothstep(-1.7 * soft, 1.7 * soft, d);
  return clamp(0.5 - d / max(fw, 1e-5), 0.0, 1.0);
}

static float4 ramp(float t, constant Uni& u) {
  t = clamp(t, 0.0, 1.0);
  int n = int(u.params.y);
  float4 s = u.stops;
  if (n <= 1) return u.c0;
  if (t <= s.x) return u.c0;
  if (t <= s.y || n == 2) return mix(u.c0, u.c1, clamp((t - s.x) / max(s.y - s.x, 1e-5), 0.0, 1.0));
  if (t <= s.z || n == 3) return mix(u.c1, u.c2, clamp((t - s.y) / max(s.z - s.y, 1e-5), 0.0, 1.0));
  return mix(u.c2, u.c3, clamp((t - s.z) / max(s.w - s.z, 1e-5), 0.0, 1.0));
}

fragment float4 fs(V2F in [[stage_in]],
                   constant Uni& u [[buffer(0)]],
                   constant float2& frame [[buffer(1)]],
                   texture2d<float> tex [[texture(0)]],
                   texture2d<float> screenMask [[texture(1)]]) {
  constexpr sampler smp(coord::normalized, address::clamp_to_edge, filter::linear, mip_filter::linear, max_anisotropy(8));
  float4 col = u.c0;
  int paint = u.mode.x;
  if (paint == 1 || paint == 2) {
    float2 p = paint == 1 ? in.local : in.screen;
    float2 a = u.grad.xy, b = u.grad.zw;
    col = ramp(dot(p - a, b - a) / max(dot(b - a, b - a), 1e-6), u);
  } else if (paint == 5 || paint == 6) {
    float2 p = paint == 5 ? in.local : in.screen;
    float d = length(p - u.grad.xy);
    col = ramp((d - u.grad.z) / max(u.grad.w - u.grad.z, 1e-5), u);
  } else if (paint == 3) {
    float4 s = tex.sample(smp, in.uv);
    if ((u.mode.w & 1) != 0 && s.a > 1e-5) s.rgb /= s.a;
    col = float4(s.rgb * u.c0.rgb, s.a * u.c0.a);
  }
  if (u.mode.y == 1) col.a *= tex.sample(smp, in.uv).r;
  if (u.mode.y == 2 || u.mode.y == 3) col.a *= screenMask.sample(smp, in.screen / frame).r;
  // saturation and brightness (for photographs that lose their colour or dim)
  if (u.params.z != 1.0) {
    float l = dot(col.rgb, float3(0.2126, 0.7152, 0.0722));
    col.rgb = mix(float3(l), col.rgb, u.params.z);
  }
  col.rgb *= u.params.w;

  float cov = 1.0;
  if (u.mode.z == 1) {
    float d = sdBox(in.local - u.box.xy, u.box.zw, u.shape.x, u.shape.y);
    float fw = fwidth(d);
    cov = cover(d, u.shape.z, fw);
    if (u.shape.w > 0.0) cov -= cover(d + u.shape.w, u.shape.z, fw);
  } else if (u.mode.z == 2) {
    float d = sdSegment(in.local, u.capsule.xy, u.capsule.zw) - u.shape.x;
    cov = cover(d, u.shape.z, fwidth(d));
  } else if (u.mode.z == 3) {   // union of up to three capsules of one thickness: capsule, box, c3
    float d = sdSegment(in.local, u.capsule.xy, u.capsule.zw);
    d = min(d, sdSegment(in.local, u.box.xy, u.box.zw));
    d = min(d, sdSegment(in.local, u.c3.xy, u.c3.zw)) - u.shape.x;
    cov = cover(d, u.shape.z, fwidth(d));
  }
  col.a *= clamp(cov, 0.0, 1.0);

  if (u.sweep.z > 0.0) {
    float2 dir = float2(cos(u.sweep.w), sin(u.sweep.w));
    float s = (dot(in.screen, dir) - u.sweep.x) / max(u.sweep.y, 1.0);
    float band = exp(-s * s);
    col.rgb = mix(col.rgb, u.sweepColor.rgb, band * u.sweep.z * u.sweepColor.a);
  }
  if (u.clipRect.z > u.clipRect.x) {
    float2 p = in.screen;
    float2 lo = clamp((p - u.clipRect.xy) * 2.0 + 0.5, 0.0, 1.0);
    float2 hi = clamp((u.clipRect.zw - p) * 2.0 + 0.5, 0.0, 1.0);
    col.a *= lo.x * lo.y * hi.x * hi.y;
  }
  if ((u.mode.w & 2) != 0) {
    float2 q[4] = { u.clipA.xy, u.clipA.zw, u.clipB.xy, u.clipB.zw };
    float d = 1e9;
    for (int i = 0; i < 4; i++) {
      float2 a = q[i], e = q[(i + 1) % 4] - a;
      float2 r = in.screen - a;
      d = min(d, (e.x * r.y - e.y * r.x) / max(length(e), 1e-4));
    }
    col.a *= clamp(d * 2.0 + 0.5, 0.0, 1.0);
  }
  if (u.fade.x != u.fade.y) {
    float t = clamp((in.screen.y - u.fade.x) / (u.fade.y - u.fade.x), 0.0, 1.0);
    col.a *= mix(u.fade.z, u.fade.w, t);
  }
  col.a *= u.params.x * in.alpha;
  col = clamp(col, 0.0, 1.0);
  return float4(col.rgb * col.a, col.a);
}

// Adds one subframe, averaged down from the supersampled target, into the accumulator.
kernel void accumulate(texture2d<float, access::read> src [[texture(0)]],
                       device float4* acc [[buffer(0)]],
                       constant uint2& size [[buffer(1)]],
                       constant uint& ss [[buffer(2)]],
                       uint2 gid [[thread_position_in_grid]]) {
  float4 s = 0.0;
  for (uint j = 0; j < ss; j++)
    for (uint i = 0; i < ss; i++) {
      float4 c = src.read(gid * ss + uint2(i, j));
      s += float4(pow(max(c.rgb, 0.0), float3(2.2)), c.a);
    }
  acc[gid.y * size.x + gid.x] += s / float(ss * ss);
}

static float hash(uint2 p, uint seed) {
  uint h = p.x * 374761393u + p.y * 668265263u + seed * 2246822519u;
  h = (h ^ (h >> 13)) * 1274126177u;
  h ^= h >> 16;
  return float(h & 0x00ffffffu) / 16777216.0;
}

// Averages the accumulator, dithers it (so smooth fields never band) and writes BGRA.
kernel void resolve(const device float4* acc [[buffer(0)]],
                    device uchar4* out [[buffer(1)]],
                    constant uint2& size [[buffer(2)]],
                    constant float& inv [[buffer(3)]],
                    constant uint& seed [[buffer(4)]],
                    uint2 gid [[thread_position_in_grid]]) {
  uint i = gid.y * size.x + gid.x;
  float3 c = pow(max(acc[i].rgb * inv, 0.0), float3(1.0 / 2.2));
  float d = (hash(gid, seed) + hash(gid, seed + 7919u) - 1.0) / 255.0 * 0.6;
  // leave pure black and white untouched, so they stay exact
  float3 m = step(0.0015, c) * step(c, float3(0.9985));
  c = clamp(c + d * m, 0.0, 1.0);
  out[i] = uchar4(uchar(c.b * 255.0 + 0.5), uchar(c.g * 255.0 + 0.5), uchar(c.r * 255.0 + 0.5), 255);
}
"""
