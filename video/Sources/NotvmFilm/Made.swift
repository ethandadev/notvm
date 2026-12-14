import AppKit

// 31.0 - 34.0: "Written from scratch." draws itself. "In Rust." "Free." "Open source."

enum Made {
  static func draw(_ c: Canvas, _ t: Double, _ ft: Double) {
    if ft < At.rust {
      c.background = .black
      scratch(c, t)
    } else if ft < At.free {
      c.background = .white
      c.word(T("In Rust.", 340), at: mid, Pal.ink, scale: pop(t, At.rust, from: 1.24) * drift(t, At.rust, 0.04), alpha: appear(t, At.rust, 0.03))
    } else if ft < At.openSource {
      c.background = .black
      let s = T("Free.", 400)
      c.word(s, at: mid, .brand(s), scale: pop(t, At.free, from: 1.26) * drift(t, At.free, 0.04), alpha: appear(t, At.free, 0.03))
    } else {
      doors(c, t)
    }
  }

  /// The words are first drawn as outlines, stroke by stroke, then they fill.
  static func scratch(_ c: Canvas, _ t: Double) {
    let phrase = "Written from scratch."
    let spec = Type.spec(178)
    let o = Type.outline(phrase, spec)
    let size = CGSize(width: o.ink.width + 24, height: o.ink.height + 24)
    let box = CGRect(x: 960 - size.width / 2, y: 540 - size.height / 2, width: size.width, height: size.height)
    let ss = CGFloat(supersample)
    let fill = E.sineInOut(prog(t, At.scratch + 0.42, 0.2))
    let k = pop(t, At.scratch, from: 1.08) * drift(t, At.scratch, 0.03)
    c.group {
      c.scale(k, about: mid)
      if fill < 1 {
        let mask = GPU.shared.mask(width: Int(size.width * ss), height: Int(size.height * ss), mipmaps: true) { ctx in
          ctx.scaleBy(x: ss, y: -ss)
          ctx.translateBy(x: 12 - o.ink.minX, y: -(size.height - 12 + o.ink.minY))
          ctx.translateBy(x: 0, y: 0)
          ctx.setLineWidth(3.2)
          ctx.setLineCap(.round)
          ctx.setLineJoin(.round)
          for (i, g) in o.glyphs.enumerated() {
            // under way on the cut's own frame
            let p = E.cubicInOut(prog(t, At.scratch - 0.18 + 0.018 * Double(i), 0.3))
            if p <= 0 { continue }
            for (sub, length) in Made.subpaths(g.path) {
              ctx.saveGState()
              ctx.addPath(sub)
              if p < 1 { ctx.setLineDash(phase: 0, lengths: [length * CGFloat(p), length * 2]) }
              ctx.strokePath()
              ctx.restoreGState()
            }
          }
        }
        c.mask(mask, box, .solid(.white.alpha(1 - fill * 0.6)))
      }
      if fill > 0 {
        let whole = T(phrase, 178)
        c.word(whole, at: CGPoint(x: box.minX + 12 - o.ink.minX + whole.ink.midX, y: box.minY + 12 - o.ink.minY - whole.capHeight / 2),
               .solid(.white), alpha: fill)
      }
    }
  }

  /// Each closed contour of an outline, with its length.
  static func subpaths(_ p: CGPath) -> [(CGPath, CGFloat)] {
    var out: [(CGPath, CGFloat)] = []
    var path = CGMutablePath(), length: CGFloat = 0
    var start = CGPoint.zero, cur = CGPoint.zero
    func close() {
      if !path.isEmpty { out.append((path, length)) }
      path = CGMutablePath(); length = 0
    }
    func far(_ a: CGPoint, _ b: CGPoint) -> CGFloat { hypot(a.x - b.x, a.y - b.y) }
    p.applyWithBlock { e in
      let q = e.pointee.points
      switch e.pointee.type {
      case .moveToPoint:
        close(); start = q[0]; cur = q[0]; path.move(to: q[0])
      case .addLineToPoint:
        length += far(cur, q[0]); cur = q[0]; path.addLine(to: q[0])
      case .addQuadCurveToPoint:
        var last = cur
        for i in 1...10 {
          let u = CGFloat(i) / 10, v = 1 - u
          let pt = CGPoint(x: v * v * cur.x + 2 * v * u * q[0].x + u * u * q[1].x, y: v * v * cur.y + 2 * v * u * q[0].y + u * u * q[1].y)
          length += far(last, pt); last = pt
        }
        path.addQuadCurve(to: q[1], control: q[0]); cur = q[1]
      case .addCurveToPoint:
        var last = cur
        for i in 1...14 {
          let u = CGFloat(i) / 14, v = 1 - u
          let a = v * v * v, b = 3 * v * v * u, cc = 3 * v * u * u, d = u * u * u
          let pt = CGPoint(x: a * cur.x + b * q[0].x + cc * q[1].x + d * q[2].x, y: a * cur.y + b * q[0].y + cc * q[1].y + d * q[2].y)
          length += far(last, pt); last = pt
        }
        path.addCurve(to: q[2], control1: q[0], control2: q[1]); cur = q[2]
      case .closeSubpath:
        length += far(cur, start); cur = start; path.closeSubpath()
      @unknown default:
        break
      }
    }
    close()
    return out
  }

  /// "Open source." and then the two words part like doors onto what comes next.
  static func doors(_ c: Canvas, _ t: Double) {
    let part = E.expoIn(prog(t, At.doors, At.bento - At.doors))
    c.background = .mix(.white, .black, E.cubicInOut(prog(t, At.doors + 0.06, At.bento - At.doors - 0.06)))
    let spec = Type.spec(262)
    let whole = Type.sprite("Open source.", spec)
    let glyphs = Type.letters("Open source.", spec)
    let o = c.spriteOrigin(whole, mid, .center)
    c.group {
      c.scale(pop(t, At.openSource, from: 1.2) * drift(t, At.openSource, 0.03), about: mid)
      c.alpha(appear(t, At.openSource, 0.03))
      for (i, g) in glyphs.enumerated() {
        let side: CGFloat = i < 4 ? -1 : 1
        let ink = RGBA.mix(Pal.ink, .white, E.cubicInOut(prog(t, At.doors + 0.06, At.bento - At.doors - 0.06)))
        c.mask(g.tex, g.rect.offsetBy(dx: o.x + side * CGFloat(part) * 1500, dy: o.y), .solid(ink), local: g.rect)
      }
    }
  }
}
