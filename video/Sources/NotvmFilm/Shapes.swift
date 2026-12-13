import SwiftUI

// Surfaces: inset shadows (the site's rims), outer shadows with spread, liquid glass, and a
// small SVG path reader for the site's feature icons.

/// A CSS inset box-shadow inside a shape: offset, blur radius and spread like CSS.
struct InsetShadow<S: Shape>: View {
  let shape: S
  let color: Color
  var x: CGFloat = 0
  var y: CGFloat = 0
  var blur: CGFloat = 0
  var spread: CGFloat = 0

  var body: some View {
    GeometryReader { g in
      let r = CGRect(origin: .zero, size: g.size)
      let hole = r.insetBy(dx: spread, dy: spread)
      Path { p in
        p.addRect(r.insetBy(dx: -abs(x) - blur * 3 - 40, dy: -abs(y) - blur * 3 - 40))
        if hole.width > 0 && hole.height > 0 { p.addPath(shape.path(in: hole)) }
      }
      .fill(color, style: FillStyle(eoFill: true))
      .offset(x: x, y: y)
      .blur(radius: blur / 2)
      .mask(shape)
    }
    .allowsHitTesting(false)
  }
}

/// A CSS outer box-shadow behind a shape (drawn behind its content).
struct OuterShadow<S: Shape>: View {
  let shape: S
  let color: Color
  var x: CGFloat = 0
  var y: CGFloat = 0
  var blur: CGFloat = 0
  var spread: CGFloat = 0

  var body: some View {
    GeometryReader { g in
      let r = CGRect(origin: .zero, size: g.size).insetBy(dx: -spread, dy: -spread)
      if r.width > 0 && r.height > 0 {
        shape.path(in: r).fill(color).offset(x: x, y: y).blur(radius: blur / 2)
      }
    }
  }
}

extension View {
  func outerShadow<S: Shape>(_ shape: S, _ color: Color, x: CGFloat = 0, y: CGFloat = 0, blur: CGFloat, spread: CGFloat = 0) -> some View {
    self.background(OuterShadow(shape: shape, color: color, x: x, y: y, blur: blur, spread: spread))
  }
  func insetShadow<S: Shape>(_ shape: S, _ color: Color, x: CGFloat = 0, y: CGFloat = 0, blur: CGFloat, spread: CGFloat = 0) -> some View {
    self.overlay(InsetShadow(shape: shape, color: color, x: x, y: y, blur: blur, spread: spread))
  }
}

/// The site's .glass: a translucent fill, a bright rim, an inner glow and a soft drop shadow,
/// with a highlight that can travel across it. `backdrop` is what shows through, already blurred.
struct Glass<S: Shape>: View {
  let shape: S
  var fill: Color = .white.opacity(0.42)
  var highlightX: CGFloat? = nil     // 0...1 across, or nil
  var highlightY: CGFloat = 0.3
  var highlightSize: CGFloat = 180
  var highlightAlpha: Double = 0.38
  var shadow = true
  var dark = false

  var body: some View {
    GeometryReader { g in
      ZStack {
        shape.fill(fill)
        if let hx = highlightX {
          RadialGradient(colors: [.white.opacity(highlightAlpha), .white.opacity(0)], center: UnitPoint(x: hx, y: highlightY),
                         startRadius: 0, endRadius: highlightSize * 0.65)
            .clipShape(shape)
        }
        InsetShadow(shape: shape, color: .white.opacity(dark ? 0.55 : 0.9), y: 1, blur: 1)
        InsetShadow(shape: shape, color: .white.opacity(dark ? 0.3 : 0.55), y: -1, blur: 1)
        InsetShadow(shape: shape, color: .white.opacity(dark ? 0.16 : 0.35), blur: 14)
      }
      .frame(width: g.size.width, height: g.size.height)
      .background {
        if shadow { OuterShadow(shape: shape, color: .black.opacity(0.45), y: 12, blur: 34, spread: -18) }
      }
    }
  }
}

// MARK: - SVG paths (M L H V A Z, absolute and relative)

enum SVG {
  static func path(_ d: String) -> Path {
    var p = Path()
    var tokens: [String] = []
    var cur = ""
    func flush() { if !cur.isEmpty { tokens.append(cur); cur = "" } }
    for ch in d {
      if ch.isLetter && ch != "e" { flush(); tokens.append(String(ch)) }
      else if ch == "," || ch == " " { flush() }
      else if ch == "-" { if let l = cur.last, l != "e" { flush() }; cur.append(ch) }
      else if ch == "." && cur.contains(".") { flush(); cur.append(ch) }
      else { cur.append(ch) }
    }
    flush()
    var i = 0
    var cmd: Character = "M"
    var pt = CGPoint.zero, start = CGPoint.zero
    func num() -> CGFloat { let v = CGFloat(Double(tokens[i]) ?? 0); i += 1; return v }
    func flag() -> Bool {
      // Arc flags can be packed without separators ("0 1 0" or "01").
      var s = tokens[i]
      let f = s.first == "1"
      s.removeFirst()
      if s.isEmpty { i += 1 } else { tokens[i] = s }
      return f
    }
    while i < tokens.count {
      if let c = tokens[i].first, c.isLetter { cmd = c; i += 1; if c == "Z" || c == "z" { p.closeSubpath(); pt = start; continue } }
      let rel = cmd.isLowercase
      switch cmd.uppercased() {
      case "M":
        let x = num(), y = num()
        pt = rel ? CGPoint(x: pt.x + x, y: pt.y + y) : CGPoint(x: x, y: y)
        p.move(to: pt); start = pt
        cmd = rel ? "l" : "L"
      case "L":
        let x = num(), y = num()
        pt = rel ? CGPoint(x: pt.x + x, y: pt.y + y) : CGPoint(x: x, y: y)
        p.addLine(to: pt)
      case "H":
        let x = num(); pt = CGPoint(x: rel ? pt.x + x : x, y: pt.y); p.addLine(to: pt)
      case "V":
        let y = num(); pt = CGPoint(x: pt.x, y: rel ? pt.y + y : y); p.addLine(to: pt)
      case "A":
        let rx = num(), ry = num(), rotDeg = num()
        let large = flag(), sweep = flag()
        let x = num(), y = num()
        let end = rel ? CGPoint(x: pt.x + x, y: pt.y + y) : CGPoint(x: x, y: y)
        arc(&p, from: pt, to: end, rx: rx, ry: ry, phi: rotDeg, large: large, sweep: sweep)
        pt = end
      default:
        i += 1
      }
    }
    return p
  }

  /// SVG endpoint arc to cubic Béziers.
  static func arc(_ p: inout Path, from: CGPoint, to: CGPoint, rx rxIn: CGFloat, ry ryIn: CGFloat, phi: CGFloat, large: Bool, sweep: Bool) {
    var rx = abs(Double(rxIn)), ry = abs(Double(ryIn))
    let x1 = Double(from.x), y1 = Double(from.y), x2 = Double(to.x), y2 = Double(to.y)
    if rx == 0 || ry == 0 { p.addLine(to: to); return }
    let ph = Double(phi) * .pi / 180, cp = cos(ph), sp = sin(ph)
    let dx = (x1 - x2) / 2, dy = (y1 - y2) / 2
    let x1p = cp * dx + sp * dy, y1p = -sp * dx + cp * dy
    let lam = x1p * x1p / (rx * rx) + y1p * y1p / (ry * ry)
    if lam > 1 { rx *= sqrt(lam); ry *= sqrt(lam) }
    let num = rx * rx * ry * ry - rx * rx * y1p * y1p - ry * ry * x1p * x1p
    let den = rx * rx * y1p * y1p + ry * ry * x1p * x1p
    var co = sqrt(max(0, num / den))
    if large == sweep { co = -co }
    let cxp = co * rx * y1p / ry, cyp = -co * ry * x1p / rx
    let cx = cp * cxp - sp * cyp + (x1 + x2) / 2, cy = sp * cxp + cp * cyp + (y1 + y2) / 2
    func ang(_ ux: Double, _ uy: Double, _ vx: Double, _ vy: Double) -> Double {
      let a = atan2(ux * vy - uy * vx, ux * vx + uy * vy); return a
    }
    let th1 = ang(1, 0, (x1p - cxp) / rx, (y1p - cyp) / ry)
    var dth = ang((x1p - cxp) / rx, (y1p - cyp) / ry, (-x1p - cxp) / rx, (-y1p - cyp) / ry)
    if !sweep && dth > 0 { dth -= 2 * .pi } else if sweep && dth < 0 { dth += 2 * .pi }
    let segs = max(1, Int(ceil(abs(dth) / (.pi / 2))))
    let delta = dth / Double(segs)
    let k = 4.0 / 3.0 * tan(delta / 4)
    var th = th1
    for _ in 0..<segs {
      let c1 = cos(th), s1 = sin(th), c2 = cos(th + delta), s2 = sin(th + delta)
      func map(_ x: Double, _ y: Double) -> CGPoint { CGPoint(x: cx + rx * x * cp - ry * y * sp, y: cy + rx * x * sp + ry * y * cp) }
      p.addCurve(to: map(c2, s2), control1: map(c1 - k * s1, s1 + k * c1), control2: map(c2 + k * s2, s2 - k * c2))
      th += delta
    }
  }
}

/// A rounded rectangle with separate corner radii for top and bottom (the lid's 2.3%/3.6% top
/// and .5%/.8% bottom elliptical corners).
struct LidShape: Shape {
  var top: CGSize
  var bottom: CGSize
  func path(in r: CGRect) -> Path {
    var p = Path()
    let k: CGFloat = 0.5523
    p.move(to: CGPoint(x: r.minX + top.width, y: r.minY))
    p.addLine(to: CGPoint(x: r.maxX - top.width, y: r.minY))
    p.addCurve(to: CGPoint(x: r.maxX, y: r.minY + top.height),
               control1: CGPoint(x: r.maxX - top.width * (1 - k), y: r.minY), control2: CGPoint(x: r.maxX, y: r.minY + top.height * (1 - k)))
    p.addLine(to: CGPoint(x: r.maxX, y: r.maxY - bottom.height))
    p.addCurve(to: CGPoint(x: r.maxX - bottom.width, y: r.maxY),
               control1: CGPoint(x: r.maxX, y: r.maxY - bottom.height * (1 - k)), control2: CGPoint(x: r.maxX - bottom.width * (1 - k), y: r.maxY))
    p.addLine(to: CGPoint(x: r.minX + bottom.width, y: r.maxY))
    p.addCurve(to: CGPoint(x: r.minX, y: r.maxY - bottom.height),
               control1: CGPoint(x: r.minX + bottom.width * (1 - k), y: r.maxY), control2: CGPoint(x: r.minX, y: r.maxY - bottom.height * (1 - k)))
    p.addLine(to: CGPoint(x: r.minX, y: r.minY + top.height))
    p.addCurve(to: CGPoint(x: r.minX + top.width, y: r.minY),
               control1: CGPoint(x: r.minX, y: r.minY + top.height * (1 - k)), control2: CGPoint(x: r.minX + top.width * (1 - k), y: r.minY))
    p.closeSubpath()
    return p
  }
}

/// A circle used as a clip, centred anywhere in a w×h box (the site's pour).
struct CircleClip: Shape {
  var cx: CGFloat, cy: CGFloat, r: CGFloat
  func path(in rect: CGRect) -> Path { Path(ellipseIn: CGRect(x: cx - r, y: cy - r, width: 2 * r, height: 2 * r)) }
}

struct EllipseAt: Shape {
  var cx: CGFloat, cy: CGFloat, rx: CGFloat, ry: CGFloat
  func path(in rect: CGRect) -> Path { Path(ellipseIn: CGRect(x: cx - rx, y: cy - ry, width: 2 * rx, height: 2 * ry)) }
}

struct RectAt: Shape {
  var r: CGRect
  var radius: CGFloat
  func path(in rect: CGRect) -> Path { Path(roundedRect: r, cornerRadius: radius, style: .continuous) }
}
