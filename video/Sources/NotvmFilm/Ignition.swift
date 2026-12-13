import SwiftUI

// 00 / IGNITION (0 to 4 s). A serif countdown that never stops moving: the 3 drops in on blue,
// flips over to show a 2 as the field cuts to ink, spins and unwinds into a 1 on coral, tips over
// into a bar on paper; a second bar makes =, a coral slash strikes it into the not-equal sign, a
// rounded square draws itself around it and floods blue, the name pops up beside it, and the
// camera dives into the blue square.

enum Ign {
  static let size: CGFloat = 900
  static let face = TF.serifItalic(520)
  static let baseline: CGFloat = 862
  /// The mark's centre in the world (the camera pans to it as the 1 tips over).
  static let M = CGPoint(x: 1150, y: 952)
  static let S: CGFloat = 720
  /// Where the lockup puts the mark and the name.
  static let S2: CGFloat = 360
  static let markX2: CGFloat = M.x - 470
  static let nameSize: CGFloat = 372
  static var nameLeft: CGFloat { M.x - 470 + S2 / 2 + 70 }
  static var nameBaseline: CGFloat { M.y + 0.5 * 0.534 * nameSize }

  static func field(_ t: Double) -> Field {
    if t < 0.5 { return .blue }
    if t < 1.0 { return .ink }
    if t < 1.5 { return .coral }
    if t < 3.5 { return .paper }
    return t < 3.9 ? .paper : .blue
  }

  /// The numeral glyph's outline, centred on x = 0, baseline at y = 0, at the reel's size.
  static func numeral(_ s: String) -> Path {
    let w = Words.get(s, face)
    let g = w.glyphs[0]
    let k = size / Fonts.refSize
    return g.path.applying(CGAffineTransform(a: k, b: 0, c: 0, d: k, tx: -g.bounds.midX * k, ty: 0))
  }

  nonisolated(unsafe) static var spinMorph: Morph = {
    // the 2 (centred on its middle) into a 1 turned upside down, so that after half a turn it stands
    let two = numeral("2"), one = numeral("1")
    let b2 = two.boundingRect, b1 = one.boundingRect
    let a = flatten(two.applying(CGAffineTransform(translationX: -b2.midX, y: -b2.midY)), tolerance: 0.6).first!
    let b = flatten(one.applying(CGAffineTransform(translationX: -b1.midX, y: -b1.midY)).applying(CGAffineTransform(rotationAngle: .pi)), tolerance: 0.6).first!
    return Morph(a, b, n: 360)
  }()

  nonisolated(unsafe) static var tipMorph: Morph = {
    // the 1 standing on its foot into a vertical rounded bar of the mark's bar length
    let one = numeral("1")
    let b1 = one.boundingRect
    let a = flatten(one.applying(CGAffineTransform(translationX: -b1.midX, y: -b1.maxY)), tolerance: 0.6).first!
    let g = MarkGeom.at(.zero, size: S)
    let len = g.bar1.w, th = g.bar1.h
    let bar = Box(c: CGPoint(x: 0, y: -len / 2), w: th, h: len, r: th / 2)
    return Morph(a, boxPolygon(bar), n: 360)
  }()
}

struct Ignition: View {
  let t: Double

  var body: some View {
    Canvas { ctx, _ in draw(ctx) }
      .frame(width: 1920, height: 1080)
  }

  /// The camera: a push and roll through the countdown, a whip on the flip, the pan that follows
  /// the falling 1 to the mark, a zoom on the square, and the dive.
  func cam() -> Cam {
    var c = baseCam(t)
    c.zoom *= CGFloat(1 + 0.04 * E.sineInOut(t / 1.5))
    c.rot += 0.6 * E.sineInOut(t / 4)
    c.rot += 3 * wobble(t, 0.5, f: 2.2, decay: 5) * (t >= 0.5 ? 1 : 0) * E.smooth(prog(t, 0.5, 0.04))
    c.zoom *= CGFloat(1 + 0.04 * E.cubicOut(prog(t, 1.0, 0.4)))
    // follow the 1 as it tips over, to the mark's centre
    let pan = E.cubicInOut(prog(t, 1.48, 0.62))
    c.x -= CGFloat(Ign.M.x - 960) * CGFloat(pan)
    c.y -= CGFloat(Ign.M.y - 540) * CGFloat(pan)
    c.zoom *= CGFloat(1 - 0.04 * pan)
    // the zoom onto the square as it floods
    c.zoom *= CGFloat(1 + 0.15 * E.cubicInOut(prog(t, 2.5, 0.75)) - 0.08 * E.cubicInOut(prog(t, 3.0, 0.5)))
    return c
  }

  func draw(_ ctx0: GraphicsContext) {
    var ctx = ctx0
    let f = Ign.field(t)
    ctx.field(f, breathe: 0.5 + 0.5 * sin(2 * .pi * t))
    let c = cam()
    if t < 3.5 {
      ctx.camera(c)
      if t < 1.5 { countdown(ctx) } else { assemble(ctx, c) }
    } else {
      dive(ctx0, c)
    }
  }

  // MARK: 3, 2, 1

  func countdown(_ ctx: GraphicsContext) {
    let cx: CGFloat = 960, base = Ign.baseline
    if t < 0.5 && !(t >= 0.4) {
      // the 3 drops in and lands at 0.12 s, squashing
      let land = 0.12
      var dy: CGFloat = 0, sy: CGFloat = 1
      if t < land {
        let u = t / land
        dy = -760 * CGFloat(1 - u * u)
        sy = 1 + 0.10 * CGFloat(1 - u)
      } else {
        let w = wobble(t, land, f: 4.2, decay: 9)
        sy = 1 - 0.06 * CGFloat(w)
      }
      let sx = 1 + 0.55 * (1 - sy)
      var c = ctx
      c.translateBy(x: cx, y: base + dy)
      c.scaleBy(x: sx, y: sy)
      c.fill(Ign.numeral("3"), K.ink)
      return
    }
    if t < 0.86 {
      // the flip: the 3 turns away on blue, the 2 turns toward us on ink, edge-on on the beat
      let p = E.cubicInOut(prog(t, 0.4, 0.2))
      var th = 180 * p
      if t > 0.6 { th += 11 * exp(-9 * (t - 0.6)) * sin(2 * .pi * 3.2 * (t - 0.6)) }
      let front = th < 90
      let glyph = front ? Ign.numeral("3") : Ign.numeral("2")
      let path = glyph.applying(CGAffineTransform(translationX: cx, y: base)).subdivided(maxLength: 18)
        .mapped(flipY(ax: cx, ay: 540, deg: front ? th : th - 180, d: 2000))
      ctx.fill(path, front ? K.ink : K.paper)
      return
    }
    // the spin: the 2 unwinds into a 1 over half a turn, fastest on the cut to coral
    let p = prog(t, 0.86, 0.3)
    let e = E.expoInOut(p)
    let th = 180 * e + (t > 1.16 ? -6 * exp(-10 * (t - 1.16)) * sin(2 * .pi * 3 * (t - 1.16)) : 0)
    let m = E.smoother(clamp01((p - 0.2) / 0.6))
    let stretch = 1 + 0.28 * sin(Double.pi * e)
    let b1 = Ign.numeral("1").boundingRect
    let path = Ign.spinMorph.path(m)
      .applying(CGAffineTransform(scaleX: CGFloat(stretch), y: CGFloat(1 / (0.5 + 0.5 * stretch))))
      .applying(CGAffineTransform(rotationAngle: th * .pi / 180))
      .applying(CGAffineTransform(translationX: cx, y: base - b1.height / 2))
    ctx.fill(path, t < 1.0 ? K.paper : K.ink)
  }

  // MARK: = and the slash

  func assemble(_ ctx: GraphicsContext, _ c: Cam) {
    // the mark's geometry: canonical until the name needs room, then sliding left and shrinking
    let g = t < 3.0 ? MarkGeom.at(Ign.M, size: Ign.S) : Ignition.lockMark(t)
    let k = g.square.w / Ign.S
    // the 1 tips over around its foot into the top bar; its foot walks to the bar's left end
    let foot0 = CGPoint(x: 960, y: Ign.baseline)
    let barLeft = CGPoint(x: g.bar1.c.x - g.bar1.w / 2, y: g.bar1.c.y)
    let tp = prog(t, 1.5, 0.24)
    let ang = 90 * E.backOut(tp, 1.1)
    let foot = lerpPt(foot0, barLeft, E.cubicInOut(prog(t, 1.5, 0.3)))
    let melt = E.smoother(clamp01(tp * 1.4))
    // recoil away from the slash after it strikes
    let rec = CGFloat(8 * wobble(t, 2.04, f: 5, decay: 9)) * (t >= 2.04 ? 1 : 0)
    let fill = squareFill()
    let ink = K.ink
    let sq = g.square
    // the outline traces itself clockwise from the top, then the blue floods from the middle
    let outline = E.cubicInOut(prog(t, 2.5, 0.36))
    if outline > 0 && fill < 1 {
      ctx.stroke(trimmedRoundRect(sq, outline), ink, 7 * k)
    }
    let floodR = CGFloat(fill) * sq.w * 0.75
    if fill > 0 {
      var cc = ctx
      cc.clip(to: sq.path)
      cc.fill(circle(sq.c, floodR), K.blue)
    }
    // bars: ink outside the flood, paper inside it
    func drawBar(_ b: Box) {
      if fill < 1 { ctx.fill(b.path, ink) }
      if fill > 0 {
        var cc = ctx
        cc.clip(to: circle(sq.c, floodR))
        cc.fill(b.path, K.paper)
      }
    }
    if t < 1.5 + 0.24 {
      let path = Ign.tipMorph.path(melt)
        .applying(CGAffineTransform(rotationAngle: ang * .pi / 180))
        .applying(CGAffineTransform(translationX: foot.x, y: foot.y))
      ctx.fill(path, ink)
    } else {
      var b1 = g.bar1
      // the backOut overshoot settles as a small rock
      let rock = t < 1.9 ? 6 * exp(-14 * (t - 1.74)) * sin(2 * .pi * 3 * (t - 1.74)) : 0
      b1.rot += rock * 0.4
      b1.c.y -= rec
      drawBar(b1)
    }
    // the second bar shoots in from the right
    if t >= 1.62 {
      var b2 = g.bar2
      let p = E.expoOut(prog(t, 1.62, 0.2))
      b2.c.x += CGFloat(1500 * (1 - p))
      b2.w *= CGFloat(1 + 0.6 * (1 - p))      // stretched by its own speed
      b2.h *= CGFloat(1 - 0.25 * (1 - p))
      b2.c.y += rec
      drawBar(b2)
    }
    // the slash strikes on 2.0 in 0.12 s
    if t >= 1.92 {
      let s = E.expoOut(prog(t, 1.92, 0.12))
      let a = g.slashB, b = g.slashA
      ctx.fill(capsule(a, lerpPt(a, b, s), g.thick), K.coral)
    }
    // the impact frame: one frame inverted
    if t >= 2.0 && t < 2.0 + 1.0 / 60 {
      var cc = ctx
      cc.fill(circle(g.square.c, 2600), K.ink)
      cc.fill(g.bar1.path, K.paper); cc.fill(g.bar2.path, K.paper)
      cc.fill(g.slashPath, K.coral)
    }
    if t >= 3.0 { drawName(ctx) }
  }

  func squareFill() -> Double { E.cubicInOut(prog(t, 2.86, 0.3)) }

  /// The rounded square traced from its top middle, clockwise, to `p` of its length.
  func trimmedRoundRect(_ b: Box, _ p: Double) -> Path {
    let r = b.r, x0 = b.c.x - b.w / 2, y0 = b.c.y - b.h / 2, x1 = b.c.x + b.w / 2, y1 = b.c.y + b.h / 2
    var path = Path()
    path.move(to: CGPoint(x: b.c.x, y: y0))
    path.addLine(to: CGPoint(x: x1 - r, y: y0))
    path.addArc(center: CGPoint(x: x1 - r, y: y0 + r), radius: r, startAngle: .degrees(-90), endAngle: .degrees(0), clockwise: false)
    path.addLine(to: CGPoint(x: x1, y: y1 - r))
    path.addArc(center: CGPoint(x: x1 - r, y: y1 - r), radius: r, startAngle: .degrees(0), endAngle: .degrees(90), clockwise: false)
    path.addLine(to: CGPoint(x: x0 + r, y: y1))
    path.addArc(center: CGPoint(x: x0 + r, y: y1 - r), radius: r, startAngle: .degrees(90), endAngle: .degrees(180), clockwise: false)
    path.addLine(to: CGPoint(x: x0, y: y0 + r))
    path.addArc(center: CGPoint(x: x0 + r, y: y0 + r), radius: r, startAngle: .degrees(180), endAngle: .degrees(270), clockwise: false)
    path.closeSubpath()
    return path.trimmedPath(from: 0, to: CGFloat(p))
  }

  // MARK: the name

  /// Mark position and size during the lockup (it slides left on a spring to make room).
  static func lockMark(_ t: Double) -> MarkGeom {
    let s = spring(t - 3.0, f: 2.3, z: 0.62)
    let x = mix(Ign.M.x, Ign.markX2, s)
    let size = mix(Ign.S, Ign.S2, s)
    return MarkGeom.at(CGPoint(x: x, y: Ign.M.y), size: CGFloat(size))
  }

  func drawName(_ ctx: GraphicsContext) {
    let name = Words.get("notvm", .compressed(900))
    let base = CGPoint(x: Ign.nameLeft, y: Ign.nameBaseline)
    var cc = ctx
    cc.clip(to: Path(CGRect(x: base.x - 200, y: base.y - 1400, width: 2400, height: 1400 + 6)))
    cc.word(name, size: Ign.nameSize, at: base, anchor: .left, color: K.ink) { i, _ in
      let t0 = 3.02 + 0.04 * Double(i)
      let s = spring(t - t0, f: 2.6, z: 0.55)
      var l = LetterXf()
      l.dy = CGFloat(1 - s) * Ign.nameSize * 0.9
      l.rot = -12 * (1 - s)
      l.sy = CGFloat(0.72 + 0.28 * s)
      l.sx = CGFloat(1.12 - 0.12 * s)
      l.pivotY = 1
      if t < t0 { l.hidden = true }
      return l
    }
  }

  // MARK: the dive

  func dive(_ ctx0: GraphicsContext, _ c0: Cam) {
    var ctx = ctx0
    let g = Ignition.lockMark(t)
    let p = prog(t, 3.5, 0.5)
    let z = pow(14.0, E.expoIn(p))
    // the square's centre slides to the frame's centre as the zoom takes it
    let sc = c0.project(g.square.c)
    let target = CGPoint(x: 960, y: 540)
    let aim = lerpPt(sc, target, E.cubicInOut(p))
    var m = CGAffineTransform(translationX: aim.x, y: aim.y)
    m = m.scaledBy(x: CGFloat(z), y: CGFloat(z))
    m = m.translatedBy(x: -sc.x, y: -sc.y)
    ctx.concatenate(m)
    ctx.camera(c0)
    ctx.mark(g, square: K.blue, bars: K.paper, slash: .clear)
    drawName(ctx)
    // the slash rides the zoom as a thin diagonal through the frame
    let ang = 28.0 * .pi / 180
    let centre = aim
    let len = CGFloat(mix(Double(dist(g.slashA, g.slashB)) * Double(c0.zoom), 2600, E.cubicIn(p)))
    let th = CGFloat(mix(Double(g.thick * c0.zoom), 16, E.cubicInOut(p)))
    let dx = CGFloat(sin(ang)) * len / 2, dy = CGFloat(cos(ang)) * len / 2
    ctx0.fill(capsule(CGPoint(x: centre.x - dx, y: centre.y + dy), CGPoint(x: centre.x + dx, y: centre.y - dy), th), K.coral)
  }
}

extension Ignition {
  static func fieldAt(_ t: Double, _ p: CGPoint) -> Field {
    if t >= 3.5 {
      // inside the dive the square's blue takes the frame from the middle out
      return t > 3.86 ? .blue : .paper
    }
    return Ign.field(t)
  }
}
