import SwiftUI

// The reel's palette and the drawing kit every scene uses: shapes that morph (bar to square to
// disc to window), trimmed strokes, perspective flips of flat drawings, directional smears.

enum K {
  static let blue = Color(red: 0, green: 113 / 255, blue: 227 / 255)
  static let paper = Color(red: 245 / 255, green: 245 / 255, blue: 247 / 255)
  static let ink = Color(red: 29 / 255, green: 29 / 255, blue: 31 / 255)
  static let purple = Color(red: 154 / 255, green: 91 / 255, blue: 1)
  static let coral = Color(red: 1, green: 122 / 255, blue: 89 / 255)
  static let pink = Color(red: 1, green: 95 / 255, blue: 162 / 255)
  static let grey = Color(red: 142 / 255, green: 142 / 255, blue: 147 / 255)
  static let white = Color.white
  static let black = Color.black
}

/// The full-bleed fields. Each knows its colour and whether ink or paper reads on it.
enum Field: Int, CaseIterable {
  case blue, ink, paper, coral, purple, pink, black, bluePop, indigo

  var rgb: RGB {
    switch self {
    case .blue: return srgb(0, 113, 227)
    case .ink: return srgb(29, 29, 31)
    case .paper: return srgb(245, 245, 247)
    case .coral: return srgb(255, 122, 89)
    case .purple: return srgb(154, 91, 255)
    case .pink: return srgb(255, 95, 162)
    case .black: return srgb(0, 0, 0)
    case .bluePop: return srgb(0, 113, 227)
    case .indigo: return srgb(23, 18, 63)
    }
  }
  var color: Color { let c = rgb; return Color(red: Double(c.0), green: Double(c.1), blue: Double(c.2)) }
  /// Ink text reads on it (else paper).
  var light: Bool {
    switch self {
    case .paper, .coral, .pink, .blue, .purple: return true
    default: return false
    }
  }
  var hud: Color { light ? K.ink : K.paper }
}

@inline(__always) func pt(_ x: Double, _ y: Double) -> CGPoint { CGPoint(x: x, y: y) }
@inline(__always) func lerpPt(_ a: CGPoint, _ b: CGPoint, _ t: Double) -> CGPoint {
  CGPoint(x: a.x + (b.x - a.x) * t, y: a.y + (b.y - a.y) * t)
}
@inline(__always) func dist(_ a: CGPoint, _ b: CGPoint) -> Double { hypot(a.x - b.x, a.y - b.y) }

/// Quadratic Bezier point.
@inline(__always) func bez2(_ a: CGPoint, _ c: CGPoint, _ b: CGPoint, _ t: Double) -> CGPoint {
  let u = 1 - t
  return CGPoint(x: u * u * a.x + 2 * u * t * c.x + t * t * b.x, y: u * u * a.y + 2 * u * t * c.y + t * t * b.y)
}

/// Cubic Bezier point.
@inline(__always) func bez3(_ a: CGPoint, _ c1: CGPoint, _ c2: CGPoint, _ b: CGPoint, _ t: Double) -> CGPoint {
  let u = 1 - t
  let w0 = u * u * u, w1 = 3 * u * u * t, w2 = 3 * u * t * t, w3 = t * t * t
  return CGPoint(x: w0 * a.x + w1 * c1.x + w2 * c2.x + w3 * b.x, y: w0 * a.y + w1 * c1.y + w2 * c2.y + w3 * b.y)
}

/// Colour mix in sRGB.
func mixColor(_ a: Field, _ b: Field, _ t: Double) -> Color {
  let x = lerp3(a.rgb, b.rgb, Float(clamp01(t)))
  return Color(red: Double(x.0), green: Double(x.1), blue: Double(x.2))
}
func mixRGB(_ a: RGB, _ b: RGB, _ t: Double) -> Color {
  let x = lerp3(a, b, Float(clamp01(t)))
  return Color(red: Double(x.0), green: Double(x.1), blue: Double(x.2))
}
@inline(__always) func rgbColor(_ c: RGB, _ a: Double = 1) -> Color {
  Color(red: Double(c.0), green: Double(c.1), blue: Double(c.2)).opacity(a)
}

// MARK: - Shapes

/// A rounded rectangle centred on c, w×h, corner radius r (clamped), turned `rot` degrees.
/// Covers bar, square, disc, window and chip: everything in the reel that morphs.
struct Box {
  var c: CGPoint
  var w: CGFloat
  var h: CGFloat
  var r: CGFloat
  var rot: Double = 0

  var path: Path {
    let rr = min(r, min(w, h) / 2)
    var p = Path(roundedRect: CGRect(x: -w / 2, y: -h / 2, width: max(0, w), height: max(0, h)), cornerRadius: max(0, rr), style: .continuous)
    p = p.applying(CGAffineTransform(rotationAngle: rot * .pi / 180))
    return p.applying(CGAffineTransform(translationX: c.x, y: c.y))
  }

  static func lerp(_ a: Box, _ b: Box, _ t: Double) -> Box {
    Box(c: lerpPt(a.c, b.c, t), w: mixf(a.w, b.w, t), h: mixf(a.h, b.h, t), r: mixf(a.r, b.r, t), rot: mix(a.rot, b.rot, t))
  }
}

/// A capsule from a to b, `w` thick.
func capsule(_ a: CGPoint, _ b: CGPoint, _ w: CGFloat) -> Path {
  let len = dist(a, b)
  let ang = atan2(b.y - a.y, b.x - a.x)
  var p = Path(roundedRect: CGRect(x: -w / 2, y: -w / 2, width: len + w, height: w), cornerRadius: w / 2, style: .circular)
  p = p.applying(CGAffineTransform(rotationAngle: ang))
  return p.applying(CGAffineTransform(translationX: a.x, y: a.y))
}

func circle(_ c: CGPoint, _ r: CGFloat) -> Path { Path(ellipseIn: CGRect(x: c.x - r, y: c.y - r, width: 2 * r, height: 2 * r)) }

/// A diamond (a square turned 45 degrees) of half-diagonal s.
func diamond(_ c: CGPoint, _ s: CGFloat) -> Path {
  var p = Path()
  p.move(to: CGPoint(x: c.x, y: c.y - s)); p.addLine(to: CGPoint(x: c.x + s, y: c.y))
  p.addLine(to: CGPoint(x: c.x, y: c.y + s)); p.addLine(to: CGPoint(x: c.x - s, y: c.y)); p.closeSubpath()
  return p
}

/// A half-plane as a big polygon: everything on the left of the directed line a→b.
func halfPlane(_ a: CGPoint, _ b: CGPoint, size: CGFloat = 20000) -> Path {
  let dx = b.x - a.x, dy = b.y - a.y
  let l = max(1e-6, hypot(dx, dy))
  let ux = dx / l, uy = dy / l
  let nx = uy, ny = -ux     // left normal (y down)
  var p = Path()
  p.move(to: CGPoint(x: a.x - ux * size, y: a.y - uy * size))
  p.addLine(to: CGPoint(x: a.x + ux * size, y: a.y + uy * size))
  p.addLine(to: CGPoint(x: a.x + ux * size + nx * size, y: a.y + uy * size + ny * size))
  p.addLine(to: CGPoint(x: a.x - ux * size + nx * size, y: a.y - uy * size + ny * size))
  p.closeSubpath()
  return p
}

extension Path {
  /// Maps every point of the path (curves keep their control points mapped too).
  func mapped(_ f: (CGPoint) -> CGPoint) -> Path {
    var out = Path()
    self.forEach { el in
      switch el {
      case .move(let p): out.move(to: f(p))
      case .line(let p): out.addLine(to: f(p))
      case .quadCurve(let p, let c): out.addQuadCurve(to: f(p), control: f(c))
      case .curve(let p, let c1, let c2): out.addCurve(to: f(p), control1: f(c1), control2: f(c2))
      case .closeSubpath: out.closeSubpath()
      }
    }
    return out
  }

  /// The path with long straight segments split, so a non-affine map bends them.
  func subdivided(maxLength: CGFloat) -> Path {
    var out = Path()
    var cur = CGPoint.zero
    self.forEach { el in
      switch el {
      case .move(let p): out.move(to: p); cur = p
      case .line(let p):
        let n = max(1, Int(ceil(dist(cur, p) / maxLength)))
        for i in 1...n { out.addLine(to: lerpPt(cur, p, Double(i) / Double(n))) }
        cur = p
      case .quadCurve(let p, let c): out.addQuadCurve(to: p, control: c); cur = p
      case .curve(let p, let c1, let c2): out.addCurve(to: p, control1: c1, control2: c2); cur = p
      case .closeSubpath: out.closeSubpath()
      }
    }
    return out
  }
}

/// A perspective flip about a vertical axis through x = ax (frame px): `deg` of rotation about
/// Y, seen from distance d. Returns the map for Path.mapped.
func flipY(ax: CGFloat, ay: CGFloat, deg: Double, d: Double = 2400) -> (CGPoint) -> CGPoint {
  let a = deg * .pi / 180, c = cos(a), s = sin(a)
  return { p in
    let x = p.x - ax, y = p.y - ay
    let X = x * c, Z = x * s
    let k = d / (d + Z)
    return CGPoint(x: ax + X * k, y: ay + y * k)
  }
}

/// The same about a horizontal axis (rotation about X).
func flipX(ax: CGFloat, ay: CGFloat, deg: Double, d: Double = 2400) -> (CGPoint) -> CGPoint {
  let a = deg * .pi / 180, c = cos(a), s = sin(a)
  return { p in
    let x = p.x - ax, y = p.y - ay
    let Y = y * c, Z = y * s
    let k = d / (d + Z)
    return CGPoint(x: ax + x * k, y: ay + Y * k)
  }
}

// MARK: - Polygons, for morphing one outline into another

/// Flattens the first closed contour of a path into points.
func flatten(_ p: Path, tolerance: CGFloat = 1) -> [[CGPoint]] {
  var contours: [[CGPoint]] = []
  var cur: [CGPoint] = []
  var last = CGPoint.zero
  p.forEach { el in
    switch el {
    case .move(let q):
      if cur.count > 2 { contours.append(cur) }
      cur = [q]; last = q
    case .line(let q): cur.append(q); last = q
    case .quadCurve(let q, let c):
      let n = max(2, Int(ceil((dist(last, c) + dist(c, q)) / (6 * tolerance))))
      for i in 1...n { cur.append(bez2(last, c, q, Double(i) / Double(n))) }
      last = q
    case .curve(let q, let c1, let c2):
      let n = max(2, Int(ceil((dist(last, c1) + dist(c1, c2) + dist(c2, q)) / (6 * tolerance))))
      for i in 1...n { cur.append(bez3(last, c1, c2, q, Double(i) / Double(n))) }
      last = q
    case .closeSubpath:
      if cur.count > 2 { contours.append(cur) }
      cur = []
    }
  }
  if cur.count > 2 { contours.append(cur) }
  return contours
}

func signedArea(_ pts: [CGPoint]) -> Double {
  var a = 0.0
  for i in 0..<pts.count {
    let p = pts[i], q = pts[(i + 1) % pts.count]
    a += p.x * q.y - q.x * p.y
  }
  return a / 2
}

/// `n` points evenly spaced along a closed polygon.
func resample(_ pts: [CGPoint], _ n: Int) -> [CGPoint] {
  var lens = [0.0]
  for i in 0..<pts.count { lens.append(lens.last! + dist(pts[i], pts[(i + 1) % pts.count])) }
  let total = lens.last!
  var out: [CGPoint] = []
  var j = 0
  for k in 0..<n {
    let s = total * Double(k) / Double(n)
    while j < pts.count - 1 && lens[j + 1] < s { j += 1 }
    let seg = max(1e-9, lens[j + 1] - lens[j])
    out.append(lerpPt(pts[j], pts[(j + 1) % pts.count], (s - lens[j]) / seg))
  }
  return out
}

/// Two outlines prepared for morphing: same count, same winding, best rotation.
struct Morph {
  let a: [CGPoint]
  let b: [CGPoint]

  init(_ pa: [CGPoint], _ pb: [CGPoint], n: Int = 160) {
    var A = resample(pa, n), B = resample(pb, n)
    if (signedArea(A) > 0) != (signedArea(B) > 0) { B.reverse() }
    if signedArea(A) < 0 { A.reverse(); B.reverse() }
    // choose the rotation of B that keeps points closest
    var best = 0, bestD = Double.infinity
    let step = max(1, n / 80)
    for off in stride(from: 0, to: n, by: step) {
      var d = 0.0
      for i in stride(from: 0, to: n, by: 4) { let q = B[(i + off) % n]; let p = A[i]; d += (p.x - q.x) * (p.x - q.x) + (p.y - q.y) * (p.y - q.y) }
      if d < bestD { bestD = d; best = off }
    }
    a = A
    b = (0..<n).map { B[($0 + best) % n] }
  }

  func path(_ t: Double, transformA: CGAffineTransform = .identity, transformB: CGAffineTransform = .identity) -> Path {
    var p = Path()
    for i in 0..<a.count {
      let q = lerpPt(a[i].applying(transformA), b[i].applying(transformB), t)
      if i == 0 { p.move(to: q) } else { p.addLine(to: q) }
    }
    p.closeSubpath()
    return p
  }
}

/// The outline of a rounded rect as a polygon (for Morph).
func boxPolygon(_ b: Box) -> [CGPoint] { flatten(b.path, tolerance: 0.5).first ?? [] }

// MARK: - Drawing helpers

extension GraphicsContext {
  /// A copy to draw into with its own transform, clip and opacity.
  func scoped(_ body: (inout GraphicsContext) -> Void) {
    var c = self
    body(&c)
  }

  mutating func rotate(deg: Double, about p: CGPoint) {
    translateBy(x: p.x, y: p.y)
    rotate(by: .degrees(deg))
    translateBy(x: -p.x, y: -p.y)
  }

  mutating func scale(_ sx: CGFloat, _ sy: CGFloat, about p: CGPoint) {
    translateBy(x: p.x, y: p.y)
    scaleBy(x: sx, y: sy)
    translateBy(x: -p.x, y: -p.y)
  }

  mutating func skewX(deg: Double, about p: CGPoint) {
    translateBy(x: p.x, y: p.y)
    concatenate(CGAffineTransform(a: 1, b: 0, c: -tan(deg * .pi / 180), d: 1, tx: 0, ty: 0))
    translateBy(x: -p.x, y: -p.y)
  }

  func fill(_ p: Path, _ c: Color) { fill(p, with: .color(c)) }

  func stroke(_ p: Path, _ c: Color, _ w: CGFloat, cap: CGLineCap = .round) {
    stroke(p, with: .color(c), style: StrokeStyle(lineWidth: w, lineCap: cap, lineJoin: .round))
  }

  /// Draws `body` n times spread along (dx, dy) at 1/n opacity each: a directional smear for
  /// things moving faster than the shutter can show.
  func smear(dx: CGFloat, dy: CGFloat, n: Int = 6, _ body: (inout GraphicsContext) -> Void) {
    if n <= 1 || (abs(dx) < 0.5 && abs(dy) < 0.5) { var c = self; body(&c); return }
    drawLayer { layer in
      for i in 0..<n {
        var c = layer
        let f = (Double(i) / Double(n - 1)) - 0.5
        c.translateBy(x: dx * f, y: dy * f)
        c.opacity = 1.0 / Double(n) * 1.25
        body(&c)
      }
    }
  }
}

/// A trimmed polyline/path: the part of `p` from fraction a to b of its length (flattened).
func trimmed(_ p: Path, _ a: Double, _ b: Double) -> Path {
  p.trimmedPath(from: CGFloat(clamp01(a)), to: CGFloat(clamp01(b)))
}
