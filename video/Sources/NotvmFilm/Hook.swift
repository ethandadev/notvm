import AppKit

// 0.0 - 4.0: "This" "is" "not". The strokes of "not" reshape, where they stand, into the two bars
// and the slash of the ≠ from the icon. "a laptop.", which leaves before the laptop arrives.

let mid = CGPoint(x: 960, y: 540)

enum Hook {
  static func words(_ c: Canvas, _ t: Double) {
    if t < At.isWord {
      c.background = .black
      c.word(T("This", 430), at: mid, .white, scale: pop(t, At.this, from: 1.32), alpha: appear(t, At.this, 0.035))
    } else if t < At.not {
      c.background = .white
      c.word(T("is", 430), at: mid, .black, scale: pop(t, At.isWord, from: 1.26))
    } else {
      c.background = .black
      not(c, t)
    }
  }

  static let markWidth: CGFloat = 620

  static func not(_ c: Canvas, _ t: Double) {
    let size: CGFloat = 500
    let whole = T("not", size)
    let at = c.inkAnchor(whole, mid)
    c.group {
      c.scale(pop(t, At.not, from: 1.34), about: mid)
      if t < At.strike {
        c.word(whole, at: at, .brand(from: CGPoint(x: whole.ink.minX, y: -250), to: CGPoint(x: whole.ink.maxX, y: -100)))
      } else if t < At.strike + 0.34 {
        morph(c, t, size: size, at: at)
      } else {
        c.notEqual(mid, width: markWidth, .linear(CGPoint(x: -135, y: -90), CGPoint(x: 135, y: 90), Pal.brand))
      }
    }
  }

  /// Each letter's outline travels to one stroke of the mark: n to the top bar, o to the bottom
  /// bar, t to the slash. There is only ever one shape on screen, so nothing cross-fades.
  private static func morph(_ c: Canvas, _ t: Double, size: CGFloat, at: CGPoint) {
    let spec = Type.spec(size)
    let outline = Type.outline("not", spec)
    let whole = T("not", size)
    let origin = c.spriteOrigin(whole, at, .center)
    let k = markWidth / 270
    func q(_ x: CGFloat, _ y: CGFloat) -> CGPoint { CGPoint(x: mid.x + x * k, y: mid.y + y * k) }
    // the mark's strokes, in the icon's own units (see Canvas.notEqual)
    let strokes = [(q(-111.5, -40), q(111.5, -40)), (q(-111.5, 39.75), q(111.5, 39.75)), (q(52, -98.5), q(-53, 98.5))]
    var shapes: [[[CGPoint]]] = []
    var box = CGRect.null
    for (i, glyph) in outline.glyphs.enumerated() {
      let p = CGFloat(spring(t - At.strike - 0.018 * Double(i), f: 4.4, z: 0.8))
      let contours = Polygon.contours(glyph.path).map { $0.map { CGPoint(x: $0.x + origin.x, y: $0.y + origin.y) } }
        .sorted { abs(Polygon.area($0)) > abs(Polygon.area($1)) }
      let target = Polygon.resample(Polygon.capsule(strokes[i].0, strokes[i].1, 23.5 * k), 240)
      let outer = Polygon.matched(Polygon.resample(contours[0], 240), to: target)
      var shape = [zip(outer, target).map { a, b in CGPoint(x: a.x + (b.x - a.x) * p, y: a.y + (b.y - a.y) * p) }]
      // the hole in the o closes on the way
      let centre = Polygon.centre(shape[0])
      for hole in contours.dropFirst() {
        let h = min(1, max(0, p * 1.35))
        if h < 1 { shape.append(hole.map { CGPoint(x: $0.x + (centre.x - $0.x) * h, y: $0.y + (centre.y - $0.y) * h) }) }
      }
      for point in shape[0] { box = box.union(CGRect(origin: point, size: .zero)) }
      shapes.append(shape)
    }
    box = box.insetBy(dx: -4, dy: -4).integral
    let ss = CGFloat(supersample)
    let mask = GPU.shared.mask(width: Int(box.width * ss), height: Int(box.height * ss), mipmaps: true) { ctx in
      ctx.scaleBy(x: ss, y: -ss)
      ctx.translateBy(x: -box.minX, y: -box.maxY)
      for shape in shapes {
        // one fill per stroke, so that strokes that cross add up instead of cancelling
        for contour in shape { ctx.addLines(between: contour); ctx.closePath() }
        ctx.fillPath(using: .evenOdd)
      }
    }
    let p = spring(t - At.strike, f: 4.4, z: 0.8)
    func between(_ a: CGPoint, _ b: CGPoint) -> CGPoint { CGPoint(x: mixf(a.x, b.x, p), y: mixf(a.y, b.y, p)) }
    let from = between(CGPoint(x: origin.x + whole.ink.minX, y: origin.y - 250), q(-135, -90))
    let to = between(CGPoint(x: origin.x + whole.ink.maxX, y: origin.y - 100), q(135, 90))
    c.mask(mask, box, .brand(from: from, to: to))
  }

  /// The pose that puts the screen's centre on the frame's centre, seen from the front.
  nonisolated(unsafe) static var front: Pose = {
    var p = Pose(lid: 7, pitch: -8, yaw: 0, zoom: 0.98, cx: 960, cy: 0)
    p.cy = 490 - Rig(p).screenPoint(Mac.screenW / 2, Mac.screenH / 2).y
    return p
  }()

  static func laptop(_ c: Canvas, _ t: Double, _ ft: Double) {
    let dark = E.cubicInOut(prog(t, At.lights, 0.5))
    c.background = .mix(.white, .black, dark)

    // the word, which is gone, upward, before the lid can reach it and long before the screen wakes
    let out = E.cubicIn(prog(t, At.leave, 0.2))
    if out < 1 {
      c.word(T("a laptop.", 390), at: CGPoint(x: 960, y: 540 - 760 * out), Pal.ink, scale: pop(t, At.aLaptop, from: 1.24), alpha: 1 - out * out)
    }

    guard t >= At.shrink else { return }
    let pose = Hero.pose(t)
    if dark > 0 { Hero.floorLight(c, pose, dark) }
    let on = E.cubicOut(prog(t, At.wake, 0.26))
    var state = MacState(pose: pose)
    state.shadow = 1 - dark
    state.reflection = 0.26 * dark
    state.glare = 0.09
    state.screen = { s in
      let W = CGFloat(Mac.screenW), H = CGFloat(Mac.screenH)
      if on > 0 {
        s.group {
          s.alpha(on)
          s.scale(mixf(1.08, 1, on), about: CGPoint(x: W / 2, y: H / 2))
          s.image(Art.linux.tex, CGRect(x: 0, y: 0, width: W, height: H))
        }
        let bloom = hit(t, At.wake, attack: 0.04, decay: 9)
        if bloom > 0.005 { s.fill(CGRect(x: 0, y: 0, width: W, height: H), .white.alpha(0.3 * bloom)) }
      }
    }
    c.group {
      c.alpha(appear(t, At.shrink, 0.08))
      c.laptop(state)
    }
  }
}

/// Outlines as polygons, for reshaping one into another.
enum Polygon {
  static func contours(_ p: CGPath) -> [[CGPoint]] {
    var out: [[CGPoint]] = []
    var cur: [CGPoint] = []
    func close() {
      if cur.count > 2 { out.append(cur) }
      cur = []
    }
    p.applyWithBlock { e in
      let q = e.pointee.points
      switch e.pointee.type {
      case .moveToPoint: close(); cur = [q[0]]
      case .addLineToPoint: cur.append(q[0])
      case .addQuadCurveToPoint:
        let a = cur.last ?? q[0]
        for i in 1...12 {
          let u = CGFloat(i) / 12, v = 1 - u
          cur.append(CGPoint(x: v * v * a.x + 2 * v * u * q[0].x + u * u * q[1].x, y: v * v * a.y + 2 * v * u * q[0].y + u * u * q[1].y))
        }
      case .addCurveToPoint:
        let a = cur.last ?? q[0]
        for i in 1...16 {
          let u = CGFloat(i) / 16, v = 1 - u
          let k0 = v * v * v, k1 = 3 * v * v * u, k2 = 3 * v * u * u, k3 = u * u * u
          cur.append(CGPoint(x: k0 * a.x + k1 * q[0].x + k2 * q[1].x + k3 * q[2].x, y: k0 * a.y + k1 * q[0].y + k2 * q[1].y + k3 * q[2].y))
        }
      case .closeSubpath: close()
      @unknown default: break
      }
    }
    close()
    return out
  }

  static func area(_ p: [CGPoint]) -> CGFloat {
    var a: CGFloat = 0
    for i in p.indices {
      let q = p[(i + 1) % p.count]
      a += p[i].x * q.y - q.x * p[i].y
    }
    return a / 2
  }

  static func centre(_ p: [CGPoint]) -> CGPoint {
    let s = p.reduce(CGPoint.zero) { CGPoint(x: $0.x + $1.x, y: $0.y + $1.y) }
    return CGPoint(x: s.x / CGFloat(p.count), y: s.y / CGFloat(p.count))
  }

  /// `n` points spaced evenly round a closed outline.
  static func resample(_ p: [CGPoint], _ n: Int) -> [CGPoint] {
    var length: [CGFloat] = [0]
    for i in p.indices {
      let q = p[(i + 1) % p.count]
      length.append(length[i] + hypot(q.x - p[i].x, q.y - p[i].y))
    }
    let total = length[p.count]
    var out: [CGPoint] = []
    var i = 0
    for k in 0..<n {
      let at = total * CGFloat(k) / CGFloat(n)
      while i < p.count - 1 && length[i + 1] < at { i += 1 }
      let a = p[i], b = p[(i + 1) % p.count]
      let u = (at - length[i]) / max(length[i + 1] - length[i], 1e-6)
      out.append(CGPoint(x: a.x + (b.x - a.x) * u, y: a.y + (b.y - a.y) * u))
    }
    return out
  }

  /// `p` re-ordered (same direction, best starting point) so that point i travels to target i.
  static func matched(_ p: [CGPoint], to target: [CGPoint]) -> [CGPoint] {
    let n = p.count
    let q = (area(p) > 0) == (area(target) > 0) ? p : p.reversed()
    let a = centre(q), b = centre(target)
    var best = 0
    var cost = CGFloat.greatestFiniteMagnitude
    for off in 0..<n {
      var sum: CGFloat = 0
      for i in 0..<n {
        let u = q[(i + off) % n], v = target[i]
        let dx = (u.x - a.x) - (v.x - b.x), dy = (u.y - a.y) - (v.y - b.y)
        sum += dx * dx + dy * dy
      }
      if sum < cost { cost = sum; best = off }
    }
    return (0..<n).map { q[($0 + best) % n] }
  }

  /// The outline of a line with round ends.
  static func capsule(_ a: CGPoint, _ b: CGPoint, _ r: CGFloat) -> [CGPoint] {
    let d = atan2(b.y - a.y, b.x - a.x)
    var out: [CGPoint] = []
    for (centre, from) in [(b, d - .pi / 2), (a, d + .pi / 2)] {
      for i in 0...32 {
        let t = from + .pi * CGFloat(i) / 32
        out.append(CGPoint(x: centre.x + r * cos(t), y: centre.y + r * sin(t)))
      }
    }
    return out
  }
}
