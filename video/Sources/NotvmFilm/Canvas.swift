import Foundation
import CoreGraphics
import Metal
import simd

// A display list. Each scene draws into a Canvas in 1920x1080 logical pixels (y down); the
// renderer replays it on the GPU. The current transform is a 3x3 homography, so the same calls
// draw flat on the frame or onto the tilted screen of a laptop.

struct RGBA: Sendable {
  var r, g, b, a: Float
  init(_ r: Float, _ g: Float, _ b: Float, _ a: Float = 1) { self.r = r; self.g = g; self.b = b; self.a = a }
  static func rgb(_ r: Double, _ g: Double, _ b: Double, _ a: Double = 1) -> RGBA { RGBA(Float(r / 255), Float(g / 255), Float(b / 255), Float(a)) }
  static func hex(_ v: UInt32, _ a: Double = 1) -> RGBA { rgb(Double((v >> 16) & 255), Double((v >> 8) & 255), Double(v & 255), a) }
  static func gray(_ v: Double, _ a: Double = 1) -> RGBA { RGBA(Float(v), Float(v), Float(v), Float(a)) }
  static let white = RGBA(1, 1, 1), black = RGBA(0, 0, 0), clear = RGBA(0, 0, 0, 0)
  func alpha(_ k: Double) -> RGBA { RGBA(r, g, b, a * Float(k)) }
  static func mix(_ x: RGBA, _ y: RGBA, _ t: Double) -> RGBA {
    let k = Float(t)
    return RGBA(x.r + (y.r - x.r) * k, x.g + (y.g - x.g) * k, x.b + (y.b - x.b) * k, x.a + (y.a - x.a) * k)
  }
  var simd: SIMD4<Float> { SIMD4(r, g, b, a) }
}

/// The palette of the film.
enum Pal {
  static let ink = RGBA.hex(0x1d1d1f)
  static let paper = RGBA.hex(0xf5f5f7)
  static let muted = RGBA.hex(0x86868b)
  static let mutedOnDark = RGBA.hex(0x98989d)
  static let blue = RGBA.hex(0x0071e3)
  static let blueOnDark = RGBA.hex(0x2997ff)
  static let tile = RGBA.hex(0x151517)
  static let purple = RGBA.rgb(154, 91, 255)
  static let pink = RGBA.rgb(255, 95, 162)
  static let coral = RGBA.rgb(255, 122, 89)
  static let brand = [purple, pink, coral]
}

struct Paint {
  var kind: Int32 = 0
  var colors: [RGBA] = [.white]
  var stops: [Float] = [0, 1, 1, 1]
  var a = SIMD2<Float>(0, 0), b = SIMD2<Float>(1, 0)
  var tex: MTLTexture? = nil
  var premultiplied = false

  static func solid(_ c: RGBA) -> Paint { Paint(colors: [c]) }
  /// Linear gradient between two points of the local coordinates (or of the frame).
  static func linear(_ p0: CGPoint, _ p1: CGPoint, _ colors: [RGBA], _ stops: [Float]? = nil, screen: Bool = false) -> Paint {
    var p = Paint()
    p.kind = screen ? 2 : 1
    p.colors = colors
    let n = colors.count
    p.stops = stops ?? (0..<4).map { min(1, Float($0) / Float(max(1, n - 1))) }
    while p.stops.count < 4 { p.stops.append(1) }
    p.a = SIMD2(Float(p0.x), Float(p0.y)); p.b = SIMD2(Float(p1.x), Float(p1.y))
    return p
  }
  static func radial(_ c: CGPoint, _ r0: CGFloat, _ r1: CGFloat, _ colors: [RGBA], _ stops: [Float]? = nil, screen: Bool = false) -> Paint {
    var p = linear(.zero, .zero, colors, stops, screen: screen)
    p.kind = screen ? 6 : 5
    p.a = SIMD2(Float(c.x), Float(c.y)); p.b = SIMD2(Float(r0), Float(r1))
    return p
  }
  static func texture(_ t: MTLTexture, tint: RGBA = .white, premultiplied: Bool = true) -> Paint {
    var p = Paint()
    p.kind = 3; p.colors = [tint]; p.tex = t; p.premultiplied = premultiplied
    return p
  }
}

struct Vtx {
  var pos: SIMD2<Float>
  var local: SIMD2<Float>
  var uv: SIMD2<Float>
  var w: Float
  var alpha: Float
}

struct Uni {
  var c0 = SIMD4<Float>(1, 1, 1, 1), c1 = SIMD4<Float>(), c2 = SIMD4<Float>(), c3 = SIMD4<Float>()
  var stops = SIMD4<Float>(), grad = SIMD4<Float>(), box = SIMD4<Float>(), shape = SIMD4<Float>(0, 2, 0, 0)
  var mode = SIMD4<Int32>(0, 0, 0, 0)
  var params = SIMD4<Float>(1, 1, 1, 1)
  var sweep = SIMD4<Float>(), sweepColor = SIMD4<Float>(), fade = SIMD4<Float>(), capsule = SIMD4<Float>()
  var clipRect = SIMD4<Float>(), clipA = SIMD4<Float>(), clipB = SIMD4<Float>()
}

/// A band of light moving across the frame.
struct Sweep {
  var pos: CGFloat        // along the direction, in frame px
  var width: CGFloat
  var strength: Double
  var angle: Double       // radians
  var color: RGBA = .white
}

struct DrawOp {
  var v: [Vtx]
  var u: Uni
  var tex: MTLTexture?
  var mask: MTLTexture?
  var additive: Bool
}

enum Op {
  case draw(DrawOp)
  case layer(ops: [Op], blur: Float, opacity: Float, additive: Bool)
}

enum Align { case center, left, right }

final class Canvas {
  var ops: [Op] = []
  var background = RGBA.black

  // drawing state
  var m = matrix_identity_float3x3       // local -> frame
  var opacity: Float = 1
  var sweep: Sweep? = nil
  var clipRect = SIMD4<Float>()
  var clipQuad: [SIMD2<Float>]? = nil
  var fade = SIMD4<Float>()
  var saturation: Float = 1
  var brightness: Float = 1
  var additive = false

  // MARK: state

  /// Runs `body` and then restores every piece of drawing state.
  func group(_ body: () -> Void) {
    let s = (m, opacity, sweep, clipRect, clipQuad, fade, saturation, brightness, additive)
    body()
    (m, opacity, sweep, clipRect, clipQuad, fade, saturation, brightness, additive) = s
  }
  func concat(_ h: simd_float3x3) { m = m * h }
  func translate(_ x: CGFloat, _ y: CGFloat) {
    concat(simd_float3x3(SIMD3(1, 0, 0), SIMD3(0, 1, 0), SIMD3(Float(x), Float(y), 1)))
  }
  func scale(_ sx: CGFloat, _ sy: CGFloat, about p: CGPoint = .zero) {
    translate(p.x, p.y)
    concat(simd_float3x3(SIMD3(Float(sx), 0, 0), SIMD3(0, Float(sy), 0), SIMD3(0, 0, 1)))
    translate(-p.x, -p.y)
  }
  func scale(_ s: CGFloat, about p: CGPoint = .zero) { scale(s, s, about: p) }
  func rotate(_ degrees: Double, about p: CGPoint = .zero) {
    translate(p.x, p.y)
    let a = Float(degrees * .pi / 180)
    concat(simd_float3x3(SIMD3(cos(a), sin(a), 0), SIMD3(-sin(a), cos(a), 0), SIMD3(0, 0, 1)))
    translate(-p.x, -p.y)
  }
  func alpha(_ a: Double) { opacity *= Float(clamp01(a)) }

  /// Frame position (and homogeneous w) of a local point.
  func map(_ p: SIMD2<Float>) -> (SIMD2<Float>, Float) {
    let h = m * SIMD3(p.x, p.y, 1)
    return (SIMD2(h.x / h.z, h.y / h.z), h.z)
  }
  func mapPoint(_ p: CGPoint) -> CGPoint {
    let (q, _) = map(SIMD2(Float(p.x), Float(p.y)))
    return CGPoint(x: CGFloat(q.x), y: CGFloat(q.y))
  }

  // MARK: primitives

  private func uniform(_ paint: Paint) -> Uni {
    var u = Uni()
    let c = paint.colors
    u.c0 = c[0].simd
    u.c1 = c.count > 1 ? c[1].simd : c[0].simd
    u.c2 = c.count > 2 ? c[2].simd : u.c1
    u.c3 = c.count > 3 ? c[3].simd : u.c2
    u.stops = SIMD4(paint.stops[0], paint.stops[1], paint.stops[2], paint.stops[3])
    u.grad = SIMD4(paint.a.x, paint.a.y, paint.b.x, paint.b.y)
    u.mode.x = paint.kind
    u.mode.w = (paint.premultiplied ? 1 : 0) | (clipQuad != nil ? 2 : 0)
    u.params = SIMD4(opacity, Float(c.count), saturation, brightness)
    if let s = sweep, s.strength > 0.001 {
      u.sweep = SIMD4(Float(s.pos), Float(s.width), Float(s.strength), Float(s.angle))
      u.sweepColor = s.color.simd
    }
    u.fade = fade
    u.clipRect = clipRect
    if let q = clipQuad {
      u.clipA = SIMD4(q[0].x, q[0].y, q[1].x, q[1].y)
      u.clipB = SIMD4(q[2].x, q[2].y, q[3].x, q[3].y)
    }
    return u
  }

  private func emit(_ local: [SIMD2<Float>], _ uv: [SIMD2<Float>], _ u: Uni, tex: MTLTexture?, mask: MTLTexture? = nil, alphas: [Float]? = nil) {
    var v: [Vtx] = []
    v.reserveCapacity(6)
    let h = local.map { m * SIMD3($0.x, $0.y, 1) }
    if h.contains(where: { $0.z <= 0.02 }) { return }        // behind the camera
    for i in [0, 1, 2, 0, 2, 3] {
      v.append(Vtx(pos: SIMD2(h[i].x / h[i].z, h[i].y / h[i].z), local: local[i], uv: uv[i], w: h[i].z, alpha: alphas?[i] ?? 1))
    }
    ops.append(.draw(DrawOp(v: v, u: u, tex: tex, mask: mask, additive: additive)))
  }

  /// A quad with its four local corners (clockwise from top left) and picture coordinates.
  func quad(_ pts: [CGPoint], uv: [CGPoint], _ paint: Paint, alphas: [Float]? = nil) {
    var u = uniform(paint)
    u.mode.z = 0
    emit(pts.map { SIMD2(Float($0.x), Float($0.y)) }, uv.map { SIMD2(Float($0.x), Float($0.y)) }, u, tex: paint.tex, alphas: alphas)
  }

  /// A (rounded) rectangle. `n` is the corner's superellipse exponent (2 round, 2.7 continuous),
  /// `soft` blurs the edge (for shadows and glows), `ring` draws only a border that wide.
  /// Pictures are mapped to the rectangle, or to `picture` when given.
  func rect(_ r: CGRect, radius: CGFloat = 0, n: Float = 2, _ paint: Paint, soft: CGFloat = 0, ring: CGFloat = 0,
            picture: CGRect? = nil) {
    if r.width <= 0 || r.height <= 0 { return }
    var u = uniform(paint)
    u.mode.z = 1
    u.box = SIMD4(Float(r.midX), Float(r.midY), Float(r.width / 2), Float(r.height / 2))
    u.shape = SIMD4(Float(radius), n, Float(soft), Float(ring))
    let pad = soft * 2 + 2
    let q = r.insetBy(dx: -pad, dy: -pad)
    let p = picture ?? r
    let pts = [SIMD2(Float(q.minX), Float(q.minY)), SIMD2(Float(q.maxX), Float(q.minY)), SIMD2(Float(q.maxX), Float(q.maxY)), SIMD2(Float(q.minX), Float(q.maxY))]
    let uv = pts.map { SIMD2(($0.x - Float(p.minX)) / Float(p.width), ($0.y - Float(p.minY)) / Float(p.height)) }
    emit(pts, uv, u, tex: paint.tex)
  }

  func fill(_ r: CGRect, _ c: RGBA) { rect(r, .solid(c)) }

  func circle(_ c: CGPoint, _ radius: CGFloat, _ paint: Paint, soft: CGFloat = 0, ring: CGFloat = 0) {
    rect(CGRect(x: c.x - radius, y: c.y - radius, width: 2 * radius, height: 2 * radius), radius: radius, paint, soft: soft, ring: ring)
  }

  /// A line with round ends.
  func capsule(_ a: CGPoint, _ b: CGPoint, _ radius: CGFloat, _ paint: Paint, soft: CGFloat = 0) {
    var u = uniform(paint)
    u.mode.z = 2
    u.capsule = SIMD4(Float(a.x), Float(a.y), Float(b.x), Float(b.y))
    u.shape = SIMD4(Float(radius), 2, Float(soft), 0)
    let pad = radius + soft * 2 + 2
    let q = CGRect(x: min(a.x, b.x) - pad, y: min(a.y, b.y) - pad, width: abs(a.x - b.x) + 2 * pad, height: abs(a.y - b.y) + 2 * pad)
    let pts = [SIMD2(Float(q.minX), Float(q.minY)), SIMD2(Float(q.maxX), Float(q.minY)), SIMD2(Float(q.maxX), Float(q.maxY)), SIMD2(Float(q.minX), Float(q.maxY))]
    let uv = pts.map { SIMD2(($0.x - Float(q.minX)) / Float(q.width), ($0.y - Float(q.minY)) / Float(q.height)) }
    emit(pts, uv, u, tex: paint.tex)
  }

  /// The union of three capsules of one thickness (so a translucent ≠ has no darker overlaps).
  func capsules3(_ s: [(CGPoint, CGPoint)], _ radius: CGFloat, _ paint: Paint, soft: CGFloat = 0) {
    var u = uniform(paint)
    u.mode.z = 3
    u.capsule = SIMD4(Float(s[0].0.x), Float(s[0].0.y), Float(s[0].1.x), Float(s[0].1.y))
    u.box = SIMD4(Float(s[1].0.x), Float(s[1].0.y), Float(s[1].1.x), Float(s[1].1.y))
    u.c3 = SIMD4(Float(s[2].0.x), Float(s[2].0.y), Float(s[2].1.x), Float(s[2].1.y))
    u.shape = SIMD4(Float(radius), 2, Float(soft), 0)
    let pad = radius + soft * 2 + 2
    let xs = s.flatMap { [$0.0.x, $0.1.x] }, ys = s.flatMap { [$0.0.y, $0.1.y] }
    let q = CGRect(x: xs.min()! - pad, y: ys.min()! - pad, width: xs.max()! - xs.min()! + 2 * pad, height: ys.max()! - ys.min()! + 2 * pad)
    let pts = [SIMD2(Float(q.minX), Float(q.minY)), SIMD2(Float(q.maxX), Float(q.minY)), SIMD2(Float(q.maxX), Float(q.maxY)), SIMD2(Float(q.minX), Float(q.maxY))]
    emit(pts, [.zero, .zero, .zero, .zero], u, tex: paint.tex)
  }

  /// A picture filling a rectangle with rounded corners; `crop` is in picture units 0...1.
  func image(_ t: MTLTexture, _ r: CGRect, radius: CGFloat = 0, n: Float = 2, crop: CGRect = CGRect(x: 0, y: 0, width: 1, height: 1), tint: RGBA = .white) {
    let p = CGRect(x: r.minX - crop.minX / crop.width * r.width, y: r.minY - crop.minY / crop.height * r.height,
                   width: r.width / crop.width, height: r.height / crop.height)
    rect(r, radius: radius, n: n, .texture(t, tint: tint), picture: p)
  }

  /// A coverage mask (text, outline) placed at a rectangle, painted with `paint`. The paint's
  /// local coordinates are `local` (the mask's own layout space) when given.
  func mask(_ t: MTLTexture, _ r: CGRect, _ paint: Paint, local: CGRect? = nil) {
    var u = uniform(paint)
    u.mode.y = 1
    u.mode.z = 0
    let l = local ?? r
    let pts = [CGPoint(x: r.minX, y: r.minY), CGPoint(x: r.maxX, y: r.minY), CGPoint(x: r.maxX, y: r.maxY), CGPoint(x: r.minX, y: r.maxY)]
    let lpts = [CGPoint(x: l.minX, y: l.minY), CGPoint(x: l.maxX, y: l.minY), CGPoint(x: l.maxX, y: l.maxY), CGPoint(x: l.minX, y: l.maxY)]
    var v: [Vtx] = []
    let h = pts.map { m * SIMD3(Float($0.x), Float($0.y), 1) }
    if h.contains(where: { $0.z <= 0.02 }) { return }
    let uv = [SIMD2<Float>(0, 0), SIMD2(1, 0), SIMD2(1, 1), SIMD2(0, 1)]
    for i in [0, 1, 2, 0, 2, 3] {
      v.append(Vtx(pos: SIMD2(h[i].x / h[i].z, h[i].y / h[i].z), local: SIMD2(Float(lpts[i].x), Float(lpts[i].y)), uv: uv[i], w: h[i].z, alpha: 1))
    }
    ops.append(.draw(DrawOp(v: v, u: u, tex: t, mask: nil, additive: additive)))
  }

  /// Fills the frame with `paint`, shaped by a full-frame coverage mask.
  func screenMasked(_ m: MTLTexture, _ paint: Paint) {
    var u = uniform(paint)
    u.mode.y = 2
    u.mode.z = 0
    var v: [Vtx] = []
    let pts = [SIMD2<Float>(0, 0), SIMD2(Float(frameW), 0), SIMD2(Float(frameW), Float(frameH)), SIMD2(0, Float(frameH))]
    for i in [0, 1, 2, 0, 2, 3] {
      let p = pts[i]
      v.append(Vtx(pos: p, local: p, uv: p / SIMD2(Float(frameW), Float(frameH)), w: 1, alpha: 1))
    }
    ops.append(.draw(DrawOp(v: v, u: u, tex: paint.tex, mask: m, additive: additive)))
  }

  /// A picture filling the whole frame through a full-frame coverage mask.
  func screenMasked(_ m: MTLTexture, picture t: MTLTexture, _ r: CGRect) {
    var u = uniform(.texture(t))
    u.mode.y = 2
    var v: [Vtx] = []
    let pts = [CGPoint(x: 0, y: 0), CGPoint(x: frameW, y: 0), CGPoint(x: frameW, y: frameH), CGPoint(x: 0, y: frameH)]
    for i in [0, 1, 2, 0, 2, 3] {
      let p = pts[i]
      v.append(Vtx(pos: SIMD2(Float(p.x), Float(p.y)), local: SIMD2(Float(p.x), Float(p.y)),
                   uv: SIMD2(Float((p.x - r.minX) / r.width), Float((p.y - r.minY) / r.height)), w: 1, alpha: 1))
    }
    ops.append(.draw(DrawOp(v: v, u: u, tex: t, mask: m, additive: additive)))
  }

  /// Draws `body` on its own transparent layer, optionally blurred (sigma in frame px), then lays
  /// it over the frame. The state inside starts from the current transform.
  func layer(blur: CGFloat = 0, opacity o: Double = 1, additive add: Bool = false, _ body: () -> Void) {
    let outer = ops
    let saved = (opacity, additive, clipRect, clipQuad, fade)
    ops = []
    opacity = 1; additive = false
    body()
    let inner = ops
    ops = outer
    (opacity, additive, clipRect, clipQuad, fade) = saved
    if inner.isEmpty { return }
    ops.append(.layer(ops: inner, blur: Float(blur), opacity: opacity * Float(o), additive: add))
  }

  // MARK: text

  /// The frame point where a sprite's anchor goes: x is the ink's left, centre or right edge,
  /// y the middle of the capitals.
  func spriteOrigin(_ s: TextSprite, _ p: CGPoint, _ align: Align) -> CGPoint {
    let x: CGFloat
    switch align {
    case .center: x = p.x - s.ink.midX
    case .left: x = p.x - s.ink.minX
    case .right: x = p.x - s.ink.maxX
    }
    return CGPoint(x: x, y: p.y + s.capHeight / 2)
  }

  /// Draws text with the anchor at `p` (see spriteOrigin). Gradients run in layout coordinates
  /// (origin at the baseline's start).
  func text(_ s: TextSprite, at p: CGPoint, align: Align = .center, _ paint: Paint) {
    let o = spriteOrigin(s, p, align)
    mask(s.tex, s.rect.offsetBy(dx: o.x, dy: o.y), paint, local: s.rect)
  }
  func text(_ s: TextSprite, at p: CGPoint, align: Align = .center, _ color: RGBA) {
    text(s, at: p, align: align, .solid(color))
  }
}
