import SwiftUI

// 05 / SPEED (28.5 to 34.5 s). The piled blocks fuse into two bars, notvm blue and Apple grey,
// that race up to 8.2 and 6.0 GB/s. On ink they swing flat into drag lanes: the blue one is gone
// before the grey one gets going, and "5×" punches in. The × spins and shatters into the nine
// honest pairs from the benchmark table (two of them lose), under "faster, mostly." The bars
// snap into a chip; a little ≠ hops across the efficiency cores and lights them. The chip tilts
// back into a white card that slides off into a layout.

enum Spd {
  static let floorY: CGFloat = 870
  static let blueX: CGFloat = 820, greyX: CGFloat = 1100
  static let barW: CGFloat = 220
  static let maxH: CGFloat = 600
  static let race = 29.0, lock = 29.5, lanes = 30.0, five = 30.5, spin = 31.0, shatter = 31.5
  static let chip = 32.5, tilt = 33.5, slide = 34.0

  /// The nine benchmark pairs, normalised so the better of each pair is 1 (times inverted).
  /// login, SHA-256, AES, Python, process starts, disk write, disk read, 4 KiB reads, flushed writes
  static let pairs: [(Double, Double)] = [
    (1, 6.9 / 7.0), (2916.0 / 2949.0, 1), (1, 27.8 / 28.0), (1, 1.28 / 1.29), (1, 0.47 / 0.48),
    (1, 1), (1, 6.0 / 8.2), (1, 23000.0 / 118000.0), (1700.0 / 6700.0, 1),
  ]

  static func field(_ t: Double) -> Field { t < lanes ? .paper : (t < chip ? .blue : .paper) }

  // the chip
  static let chipRect = CGRect(x: 960 - 330, y: 540 - 245, width: 660, height: 490)
  static var cores: [CGRect] {
    var r: [CGRect] = []
    for i in 0..<4 {
      let c = i % 2, row = i / 2
      r.append(CGRect(x: chipRect.minX + 50 + CGFloat(c) * 180, y: chipRect.minY + 70 + CGFloat(row) * 180, width: 160, height: 160))
    }
    for i in 0..<6 {
      let c = i % 2, row = i / 2
      r.append(CGRect(x: chipRect.minX + 430 + CGFloat(c) * 100, y: chipRect.minY + 70 + CGFloat(row) * 120, width: 86, height: 86))
    }
    return r
  }
  static let hops: [Double] = [32.75, 33.0, 33.125, 33.25, 33.375, 33.5]
  static let hopOrder = [4, 5, 7, 6, 8, 9]

  /// The dashboard slot the card lands in.
  static let slot = CGRect(x: 1200, y: 140, width: 580, height: 420)
}

struct Speed: View {
  let t: Double

  var body: some View {
    Canvas { ctx, _ in draw(ctx) }
      .frame(width: 1920, height: 1080)
  }

  func cam() -> Cam {
    var c = baseCam(t)
    if t < Spd.lanes {
      // a low camera, tilted, dollying right; it snaps level a little on the lock
      c.rot += -6 + 2 * spring(t - Spd.lock, f: 3, z: 0.45)
      c.x -= CGFloat(60 * (t - 28.5))
      c.zoom *= 1.04
    } else if t < Spd.chip {
      // the whip as the blue lane goes
      c.rot += 2.5 * wobble(t, Spd.lanes + 0.05, f: 1.6, decay: 5)
      c.x -= CGFloat(120 * E.expoIn(prog(t, Spd.lanes + 0.05, 0.3))) * CGFloat(1 - prog(t, Spd.lanes + 0.35, 0.4))
    }
    return c
  }

  func draw(_ ctx0: GraphicsContext) {
    var ctx = ctx0
    ctx.field(Spd.field(t), breathe: 0.5 + 0.5 * sin(2 * .pi * t))
    var w = ctx
    w.camera(cam())
    if t < Spd.lanes { race(w) }
    else if t < Spd.shatter + 0.05 { lanes(w) }
    if t >= Spd.five && t < Spd.shatter + 0.6 { fiveX(w) }
    if t >= Spd.shatter && t < Spd.chip + 0.5 { pairs(w) }
    if t >= Spd.shatter + 0.1 && t < Spd.chip + 0.3 { mostly(ctx0) }
    if t >= Spd.chip { chip(w) }
  }

  // MARK: the race (paper)

  func barHeights() -> (CGFloat, CGFloat) {
    // squashed down before the race, then up on springs; blue overshoots harder
    let pre = E.cubicInOut(prog(t, 28.55, 0.4))
    let base = CGFloat(mix(520, 110, pre))
    let b = spring(t - Spd.race, f: 3.0, z: 0.5), g = spring(t - Spd.race - 0.04, f: 3.2, z: 0.72)
    let hb = base + (Spd.maxH - base) * CGFloat(b)
    let hg = base + (Spd.maxH * CGFloat(6.0 / 8.2) - base) * CGFloat(g)
    return t < Spd.race ? (base, base) : (hb, hg)
  }

  func race(_ ctx: GraphicsContext) {
    // the 32 piled columns slide together into two bars
    let fuse = E.expoOut(prog(t, 28.5, 0.36))
    let (hb, hg) = barHeights()
    let (center, z) = Snap.gridView(28.5)
    for i in 0..<32 {
      let cellC = i / 4, c = i % 4
      let wx = Snap.g0.x + CGFloat(cellC) * Snap.spacing - Snap.gridSize / 2 + Snap.block / 2 + CGFloat(c) * (Snap.block + Snap.gap)
      let x0 = 960 + (wx - center.x) * z
      let blue = i < 16
      let k = CGFloat(i % 16)
      let target = (blue ? Spd.blueX : Spd.greyX) - Spd.barW / 2 + (k + 0.5) * Spd.barW / 16
      let x = CGFloat(mix(Double(x0), Double(target), fuse))
      let w = CGFloat(mix(Double(Snap.block * z), Double(Spd.barW / 16) + 1.2, fuse))
      let h = blue ? hb : hg
      let r = CGRect(x: x - w / 2, y: Spd.floorY - h, width: w, height: h)
      ctx.fill(Path(roundedRect: r, cornerRadius: min(w / 2, 8) * CGFloat(1 - fuse)), blue ? K.blue : K.grey)
    }
    // once fused, the bars get their rounded tops
    if fuse > 0.98 {
      for (x, h, col) in [(Spd.blueX, hb, K.blue), (Spd.greyX, hg, K.grey)] {
        ctx.fill(Path(roundedRect: CGRect(x: x - Spd.barW / 2, y: Spd.floorY - h, width: Spd.barW, height: h), cornerRadius: 26), col)
      }
    }
    // the floor line
    ctx.fill(Path(CGRect(x: 300, y: Spd.floorY, width: 1320, height: 3)), K.ink.opacity(0.2))
    // odometers
    if t >= 28.8 {
      let a = E.backOut(prog(t, 28.8, 0.2))
      // the counters never read past the real figures, and lock exactly on 29.5
      var vb = min(8.2, Double(hb / Spd.maxH) * 8.2), vg = min(6.0, Double(hg / Spd.maxH) * 8.2)
      if t >= Spd.lock { vb = 8.2; vg = 6.0 }
      odometer(ctx, value: vb, at: CGPoint(x: Spd.blueX, y: Spd.floorY - hb - 40), color: K.blue, scale: CGFloat(a))
      odometer(ctx, value: vg, at: CGPoint(x: Spd.greyX, y: Spd.floorY - hg - 40), color: K.grey, scale: CGFloat(a))
      let lbl = Words.get("GB/S", .mono(600), tracking: 0.2)
      var l = ctx
      l.opacity = a
      l.word(lbl, size: 22, at: CGPoint(x: (Spd.blueX + Spd.greyX) / 2, y: Spd.floorY + 48), anchor: .center, color: K.ink.opacity(0.6))
      l.word(Words.get("NOTVM", .mono(600), tracking: 0.2), size: 18, at: CGPoint(x: Spd.blueX, y: Spd.floorY + 48), anchor: .center, color: K.blue)
      l.word(Words.get("APPLE", .mono(600), tracking: 0.2), size: 18, at: CGPoint(x: Spd.greyX, y: Spd.floorY + 48), anchor: .center, color: K.grey)
    }
  }

  /// Rolling digits: d.d, each digit scrolling continuously, the units carrying like a meter.
  func odometer(_ ctx: GraphicsContext, value v: Double, at p: CGPoint, color: Color, scale: CGFloat) {
    let size: CGFloat = 118 * scale
    guard size > 2 else { return }
    let face = TF.compressed(900)
    let tenths = v * 10
    let dTen = Int(tenths.rounded(.down)) % 10
    let fTen = tenths - tenths.rounded(.down)
    let units = Int(v.rounded(.down))
    let fUnits = max(0, (tenths.truncatingRemainder(dividingBy: 10)) - 9)
    let dw = Words.get("0", face).width * size / Fonts.refSize
    let dot = Words.get(".", face).width * size / Fonts.refSize
    let x0 = p.x - (2 * dw + dot) / 2
    let lineH = size * 0.82
    var c = ctx
    c.clip(to: Path(CGRect(x: x0 - 10, y: p.y - size * 0.78, width: 2 * dw + dot + 20, height: size * 0.86)))
    func digit(_ d: Int, _ f: Double, _ x: CGFloat) {
      for k in 0...1 {
        let s = String((d + k) % 10)
        let y = p.y + CGFloat(Double(k) - f) * lineH
        c.word(Words.get(s, face), size: size, at: CGPoint(x: x, y: y), anchor: .left, color: color)
      }
    }
    digit(units, fUnits, x0)
    c.word(Words.get(".", face), size: size, at: CGPoint(x: x0 + dw, y: p.y), anchor: .left, color: color)
    digit(dTen, fTen, x0 + dw + dot)
  }

  // MARK: drag lanes (ink)

  func lanes(_ ctx: GraphicsContext) {
    let (hb, hg) = (Spd.maxH, Spd.maxH * CGFloat(6.0 / 8.2))
    let swing = E.backOut(prog(t, Spd.lanes, 0.22), 1.3)
    // each bar pivots on its base-left corner down onto its lane
    let lanesY: [CGFloat] = [440, 600]
    let laneX: CGFloat = 170
    let shoot = E.expoIn(prog(t, Spd.lanes + 0.08, 0.32))
    let crawl = CGFloat(prog(t, Spd.lanes + 0.08, 1.4))
    for i in 0..<2 {
      let h0 = i == 0 ? hb : hg
      var len = h0
      if i == 0 { len += CGFloat(2400 * shoot) } else { len = h0 * 0.42 + 120 * crawl }
      if i == 1 { len = CGFloat(mix(Double(h0), Double(len), swing)) }
      let from = Box(c: CGPoint(x: i == 0 ? Spd.blueX : Spd.greyX, y: Spd.floorY - h0 / 2), w: Spd.barW, h: h0, r: 26, rot: 0)
      let to = Box(c: CGPoint(x: laneX + len / 2, y: lanesY[i]), w: len, h: 96, r: 48, rot: 0)
      var b = Box.lerp(from, to, swing)
      b.rot = 90 * (1 - swing) * (i == 0 ? 1 : 1)
      if i == 0 && shoot > 0 {
        // stretch with speed, then gone off the right
        b.h = 96 * CGFloat(1 - 0.25 * shoot)
        b.c.x += CGFloat(2600 * E.expoIn(prog(t, Spd.lanes + 0.3, 0.28)))
      }
      ctx.fill(b.path, i == 0 ? K.blue : K.grey)
    }
    // lane markings
    var m = ctx
    m.opacity = 0.18 * swing
    for y in [CGFloat(360), 520, 680] {
      var p = Path()
      var x: CGFloat = -40 - CGFloat((t * 900).truncatingRemainder(dividingBy: 120))
      while x < 1960 { p.addRect(CGRect(x: x, y: y - 2, width: 60, height: 4)); x += 120 }
      m.fill(p, K.ink)
    }
  }

  // MARK: 5×

  func fiveX(_ ctx: GraphicsContext) {
    let size: CGFloat = 820
    let five = Words.get("5", .serifItalic(400)), times = Words.get("\u{00D7}", .compressed(800))
    let k = size / Fonts.refSize
    let w5 = five.width * k, wx = times.width * k * 0.9
    let x0 = 960 - (w5 + wx) / 2
    let base = 540 + size * 0.36
    let punch = prog(t, Spd.five, 0.18)
    let s = CGFloat(1 + 2 * (1 - E.expoOut(punch)))
    let out = E.expoIn(prog(t, Spd.shatter, 0.4))
    var c = ctx
    c.scale(s, s, about: CGPoint(x: 960, y: 540))
    // the 5 leans as the × spins, then flies up
    let lean = 14 * sin(.pi * prog(t, Spd.spin, 0.4)) * (1 - prog(t, Spd.spin + 0.4, 0.3))
    var f = c
    f.translateBy(x: 0, y: CGFloat(-1100 * out))
    f.word(five, size: size, at: CGPoint(x: x0, y: base), anchor: .left, color: K.coral) { _, _ in
      var l = LetterXf(); l.skew = lean; l.pivotY = 1; return l
    }
    if t < Spd.shatter {
      let spin = 360 * E.cubicInOut(prog(t, Spd.spin, 0.4))
      let cx = x0 + w5 + wx / 2
      var x = c
      x.rotate(deg: spin, about: CGPoint(x: cx, y: base - size * 0.3))
      x.word(times, size: size * 0.8, at: CGPoint(x: cx, y: base - size * 0.06), anchor: .center, color: K.coral)
    }
  }

  // MARK: the nine pairs

  func pairX(_ i: Int) -> CGFloat { 960 + CGFloat(i - 4) * 172 }

  func pairs(_ ctx: GraphicsContext) {
    let bottom: CGFloat = 900, maxH: CGFloat = 230
    let kick = CGFloat(kickEnv(t, decay: 10))
    let toChip = t >= Spd.chip ? spring(t - Spd.chip, f: 2.6, z: 0.62) : 0
    let cores = Spd.cores
    // the × the bars come from
    let size: CGFloat = 820
    let k = size / Fonts.refSize
    let five = Words.get("5", .serifItalic(400)), times = Words.get("\u{00D7}", .compressed(800))
    let w5 = five.width * k, wx = times.width * k * 0.9
    let xc = CGPoint(x: 960 - (w5 + wx) / 2 + w5 + wx / 2, y: 540 + size * 0.36 - size * 0.3)
    for i in 0..<9 {
      for j in 0..<2 {
        let n = i * 2 + j
        let v = j == 0 ? Spd.pairs[i].0 : Spd.pairs[i].1
        let st = Spd.shatter + 0.018 * Double(n)
        let u = spring(t - st, f: 2.4, z: 0.66)
        // start: a short segment on one of the ×'s strokes
        let along = CGFloat(Double(i) / 8 - 0.5) * 300
        let diag: CGFloat = j == 0 ? 1 : -1
        let from = Box(c: CGPoint(x: xc.x + along * 0.7071, y: xc.y + diag * along * 0.7071), w: 46, h: 46, r: 12, rot: Double(45 * diag))
        let hh = maxH * CGFloat(v) * (1 + 0.05 * kick * CGFloat(j == 0 ? 1 : 0.6))
        let to = Box(c: CGPoint(x: pairX(i) + (j == 0 ? -27 : 27), y: bottom - hh / 2), w: 46, h: hh, r: 12, rot: 0)
        var b = Box.lerp(from, to, u)
        if toChip > 0 {
          let core = cores[n % 10]
          b = Box.lerp(b, Box(c: CGPoint(x: core.midX, y: core.midY), w: core.width, h: core.height, r: n % 10 < 4 ? 28 : 18, rot: 0), toChip)
        }
        var col = j == 0 ? K.blue : K.grey
        if toChip > 0.6 { col = mixColorC(j == 0 ? K.blue : K.grey, K.ink, 0.5) }
        ctx.fill(b.path, col)
      }
    }
  }

  /// "faster, mostly." on a nearer plane, gliding.
  func mostly(_ ctx0: GraphicsContext) {
    var c = ctx0
    var cm = cam()
    cm.x *= 1.4; cm.y *= 1.4
    c.camera(cm)
    let a = E.expoOut(prog(t, Spd.shatter + 0.1, 0.5))
    let out = E.expoIn(prog(t, Spd.chip - 0.1, 0.3))
    let x = CGFloat(mix(1500, 960, a)) - CGFloat(40 * (t - Spd.shatter)) - CGFloat(1400 * out)
    let w = Words.get("faster, mostly.", .serifItalic(400))
    c.word(w, size: 150, at: CGPoint(x: x, y: 470), anchor: .center, color: K.ink) { i, _ in
      var l = LetterXf()
      let li = prog(t, Spd.shatter + 0.1 + 0.015 * Double(i), 0.3)
      l.dy = CGFloat(40 * (1 - E.expoOut(li)))
      l.opacity = li > 0 ? 1 : 0
      return l
    }
  }

  // MARK: the chip

  func chip(_ ctx: GraphicsContext) {
    let appear = spring(t - Spd.chip, f: 2.6, z: 0.62)
    let tiltDeg = 40 * E.cubicInOut(prog(t, Spd.tilt, 0.4)) * (1 - E.cubicInOut(prog(t, Spd.slide, 0.4)))
    let white = E.cubicInOut(prog(t, Spd.tilt + 0.1, 0.35))
    let slide = E.expoInOut(prog(t, Spd.slide, 0.5))
    let r0 = Spd.chipRect
    let r1 = Spd.slot
    let rect = CGRect(x: CGFloat(mix(Double(r0.minX), Double(r1.minX), slide)), y: CGFloat(mix(Double(r0.minY), Double(r1.minY), slide)),
                      width: CGFloat(mix(Double(r0.width), Double(r1.width), slide)), height: CGFloat(mix(Double(r0.height), Double(r1.height), slide)))
    let sx = rect.width / r0.width, sy = rect.height / r0.height
    let flip = flipX(ax: 960, ay: 540, deg: tiltDeg, d: 2200)
    func map(_ p: CGPoint) -> CGPoint {
      let q = flip(p)
      return CGPoint(x: rect.minX + (q.x - r0.minX) * sx, y: rect.minY + (q.y - r0.minY) * sy)
    }
    var c = ctx
    c.opacity = min(1, appear * 1.5)
    let body = Path(roundedRect: r0, cornerRadius: 48, style: .continuous).subdivided(maxLength: 30).mapped(map)
    var sh = c
    sh.addFilter(.shadow(color: .black.opacity(0.45 * white), radius: 40, x: 0, y: 30))
    sh.fill(body, mixColor(.ink, .paper, white * 0.98).opacity(1))
    if white < 0.5 { c.stroke(body, K.paper.opacity(0.18 * (1 - 2 * white)), 2) }
    // cores: big ones dim, small ones lit by the hopping mark
    let cores = Spd.cores
    var lit = Set<Int>()
    for (k, h) in Spd.hops.enumerated() where t >= h { lit.insert(Spd.hopOrder[k]) }
    for (i, r) in cores.enumerated() {
      let p = Path(roundedRect: r, cornerRadius: i < 4 ? 28 : 18, style: .continuous).subdivided(maxLength: 24).mapped(map)
      var col = mixColor(.ink, .paper, 0.12)
      if lit.contains(i) {
        let h = Spd.hops[Spd.hopOrder.firstIndex(of: i)!]
        col = mixColor(.paper, .blue, min(1, (t - h) / 0.08))
      }
      if white > 0 { col = mixColorC(col, K.ink.opacity(0.06), white) }
      c.fill(p, col)
    }
    // the ≠ hopping from core to core on eighths
    if t >= Spd.chip + 0.2 && t < Spd.tilt + 0.1 {
      var pos = CGPoint(x: cores[4].midX, y: cores[4].minY - 90)
      for k in 0..<Spd.hops.count {
        let h = Spd.hops[k]
        let a = k == 0 ? CGPoint(x: cores[4].midX, y: cores[4].minY - 160) : CGPoint(x: cores[Spd.hopOrder[k - 1]].midX, y: cores[Spd.hopOrder[k - 1]].midY)
        let b = CGPoint(x: cores[Spd.hopOrder[k]].midX, y: cores[Spd.hopOrder[k]].midY)
        let start = k == 0 ? Spd.chip + 0.25 : Spd.hops[k - 1]
        if t >= start && t < h {
          let u = (t - start) / (h - start)
          pos = CGPoint(x: a.x + (b.x - a.x) * CGFloat(u), y: a.y + (b.y - a.y) * CGFloat(u) - CGFloat(4 * 70 * u * (1 - u)))
        } else if t >= h { pos = b }
      }
      let land = Spd.hops.last { t >= $0 } ?? 0
      let squash = CGFloat(hit(t, land, attack: 0.01, decay: 18))
      var g = c
      g.opacity = 0.5
      g.fill(circle(map(pos), 52), K.blue.opacity(0.35))
      let geo = MarkGeom.at(map(pos), size: 66)
      var m = c
      m.scale(1 + 0.2 * squash, 1 - 0.25 * squash, about: map(pos))
      m.mark(geo, square: K.blue, bars: K.paper, slash: K.coral)
    }
    // the speed card's content fading in as it becomes a card
    if white > 0.3 {
      var d = c
      d.opacity = (white - 0.3) / 0.7
      SpeedCard.content(d, rect: rect, t: t, map: { $0 })
    }
  }

  static func fieldAt(_ t: Double, _ p: CGPoint) -> Field { Spd.field(t) }
}

func mixColorC(_ a: Color, _ b: Color, _ f: Double) -> Color {
  let ra = NSColor(a).usingColorSpace(.sRGB) ?? .black, rb = NSColor(b).usingColorSpace(.sRGB) ?? .black
  return Color(.sRGB, red: mix(Double(ra.redComponent), Double(rb.redComponent), f), green: mix(Double(ra.greenComponent), Double(rb.greenComponent), f),
               blue: mix(Double(ra.blueComponent), Double(rb.blueComponent), f), opacity: mix(Double(ra.alphaComponent), Double(rb.alphaComponent), f))
}

/// The speed card in the dashboard: the two bars and a coral line drawing itself.
enum SpeedCard {
  static func content(_ c: GraphicsContext, rect r: CGRect, t: Double, map: (CGPoint) -> CGPoint) {
    let pad: CGFloat = 36
    c.word(Words.get("+37%", .compressed(900)), size: 96, at: CGPoint(x: r.minX + pad, y: r.minY + pad + 110), anchor: .left, color: K.ink)
    // bars
    let race = spring(t - 36.5, f: 2.4, z: 0.5)
    let hb = r.height * 0.42 * CGFloat(0.85 + 0.15 * race), hg = hb * CGFloat(6.0 / 8.2)
    let bx = r.maxX - pad - 150
    c.fill(Path(roundedRect: CGRect(x: bx, y: r.maxY - pad - hb, width: 62, height: hb), cornerRadius: 14), K.blue)
    c.fill(Path(roundedRect: CGRect(x: bx + 80, y: r.maxY - pad - hg, width: 62, height: hg), cornerRadius: 14), K.grey)
    // the line chart
    let draw = E.cubicInOut(prog(t, 34.8, 0.9))
    var p = Path()
    let x0 = r.minX + pad, x1 = bx - 40, y0 = r.maxY - pad, y1 = r.minY + pad + 150
    let pts = (0...24).map { i -> CGPoint in
      let u = Double(i) / 24
      let v = 0.15 + 0.7 * u + 0.08 * sin(u * 11) + 0.05 * sin(u * 23)
      return CGPoint(x: x0 + (x1 - x0) * CGFloat(u), y: y0 - (y0 - y1) * CGFloat(v))
    }
    for (i, q) in pts.enumerated() { if i == 0 { p.move(to: q) } else { p.addLine(to: q) } }
    c.stroke(trimmed(p, 0, draw), with: .color(K.coral), style: StrokeStyle(lineWidth: 5, lineCap: .round, lineJoin: .round))
    if draw >= 1 {
      let pop = E.backOut(prog(t, 35.7, 0.25), 3)
      c.fill(circle(pts.last!, 11 * CGFloat(pop)), K.coral)
    }
  }
}
