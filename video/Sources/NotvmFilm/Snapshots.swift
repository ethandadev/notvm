import AppKit

// 18.0 - 23.0: go ahead, break it. A snapshot is of a machine that is shut down, and so is going
// back to one: shut it down, keep its disk, boot it, break it, shut it down, put the disk back,
// boot. Then clone it, shut down again.

enum Snapshots {
  static let big = CGRect(x: 384, y: 282, width: 1152, height: 720)
  // while the snapshot is out, the machine moves left so the pair stays centred
  static let aside: CGFloat = -222
  static let disk = CGRect(x: 1356, y: 452, width: 420, height: 380)

  static func draw(_ c: Canvas, _ t: Double, _ ft: Double) {
    c.background = Pal.paper
    if ft < At.powerOff { headline(c, t); return }
    if ft < At.clone { backAndForth(c, t, ft) } else { clones(c, t) }
  }

  static func headline(_ c: Canvas, _ t: Double) {
    let a = T("Go ahead.", 232), b = T("Break it.", 232)
    c.word(a, at: CGPoint(x: 960, y: 412 - rise(t, At.breakIt, -100)), Pal.ink,
           scale: pop(t, At.goAhead, from: 1.18), alpha: appear(t, At.goAhead, 0.04))
    if t >= At.breakIt {
      c.word(b, at: CGPoint(x: 960, y: 630 + rise(t, At.breakIt, 100)), .brand(b), scale: pop(t, At.breakIt, from: 1.2), alpha: appear(t, At.breakIt, 0.04))
    }
  }

  /// A machine as a card: its desktop, at full light while it runs, grey when broken, and all but
  /// dark when it is shut down.
  static func card(_ c: Canvas, _ r: CGRect, on: Double = 1, broken: Bool = false) {
    c.group {
      c.brightness = Float(mix(0.16, broken ? 0.6 : 1, on))
      c.saturation = Float(mix(0.5, broken ? 0.04 : 1, on))
      c.image(Art.linux.tex, r, radius: r.width * 0.026)
    }
  }

  /// How far the machine is powered up, 0 (shut down) to 1.
  static func power(_ t: Double) -> Double {
    if t < At.broke - 1e-6 { return 1 - E.cubicInOut(prog(t, At.powerOff + 0.04, 0.14)) }
    if t < At.boot - 1e-6 { return 1 - E.cubicInOut(prog(t, At.powerOff2, 0.14)) }
    return 1
  }

  /// The power symbol, `r` its radius.
  static func symbol(_ c: Canvas, _ p: CGPoint, _ r: CGFloat) {
    // a ring open at the top, drawn as short round strokes so that nothing has to cover the gap
    let gap = 34.0 * .pi / 180, steps = 40
    func on(_ i: Int) -> CGPoint {
      let a = -Double.pi / 2 + gap + (2 * .pi - 2 * gap) * Double(i) / Double(steps)
      return CGPoint(x: p.x + r * 0.9 * CGFloat(cos(a)), y: p.y + r * 0.9 * CGFloat(sin(a)))
    }
    for i in 0..<steps { c.capsule(on(i), on(i + 1), r * 0.12, .solid(.white)) }
    c.capsule(CGPoint(x: p.x, y: p.y - r * 1.06), CGPoint(x: p.x, y: p.y - r * 0.1), r * 0.13, .solid(.white))
  }

  /// The power symbol and "Shut down", over a dark machine.
  static func shutDown(_ c: Canvas, over m: CGRect, _ a: Double, _ k: CGFloat) {
    if a <= 0.001 { return }
    c.group {
      c.alpha(a)
      c.scale(k, about: CGPoint(x: m.midX, y: m.midY))
      symbol(c, CGPoint(x: m.midX, y: m.midY - 80), 62)
      c.word(T("Shut down", 96, .semibold), at: CGPoint(x: m.midX, y: m.midY + 90), .white)
    }
  }

  /// A copy of a machine that is shut down, as a clone is made from one and starts as one. The
  /// words go as it gets small; the dark screen and the symbol stay.
  static func off(_ c: Canvas, _ r: CGRect, shadow: Double = 1) {
    c.rect(r.offsetBy(dx: 0, dy: r.width * 0.022), radius: r.width * 0.026, .solid(.black.alpha(0.2 * shadow)), soft: r.width * 0.026)
    card(c, r, on: 0)
    let k = r.width / big.width
    let words = clamp01(Double(k - 0.5) * 4)
    c.word(T("Shut down", 96, .semibold), at: CGPoint(x: r.midX, y: r.midY + 90 * k), .white, scale: k, alpha: words)
    symbol(c, CGPoint(x: r.midX, y: r.midY - CGFloat(80 * words) * k), max(62 * k, 30))
  }

  /// The alert on a machine an update has broken.
  static func alert(_ c: Canvas, _ t: Double, over m: CGRect) {
    let s = T("Update broke it.", 68, .semibold)
    let w = s.advance + 240
    let r = CGRect(x: m.midX - w / 2, y: m.midY - 80, width: w, height: 160)
    let k = pop(t, At.broke, from: 0.7, f: 5.6, z: 0.62)
    c.group {
      c.alpha(appear(t, At.broke, 0.02))
      c.scale(k, about: CGPoint(x: r.midX, y: r.midY))
      c.rect(r.offsetBy(dx: 0, dy: 20), radius: 44, n: 2.6, .solid(.black.alpha(0.4)), soft: 30)
      c.rect(r, radius: 44, n: 2.6, .solid(.hex(0xfbfbfd)))
      let dot = CGPoint(x: r.minX + 96, y: r.midY)
      c.circle(dot, 44, .solid(.hex(0xff3b30)))
      c.capsule(CGPoint(x: dot.x, y: dot.y - 20), CGPoint(x: dot.x, y: dot.y + 5), 6, .solid(.white))
      c.circle(CGPoint(x: dot.x, y: dot.y + 23), 6.5, .solid(.white))
      c.word(s, at: CGPoint(x: r.minX + 174, y: r.midY), Pal.ink, align: .left)
    }
  }

  /// A disk, drawn: the snapshot is of the machine's disk, not of its screen.
  static func diskCard(_ c: Canvas, _ r: CGRect, alpha a: Double) {
    if a <= 0.001 { return }
    c.group {
      c.alpha(a)
      let k = r.width / disk.width
      c.rect(r.offsetBy(dx: 0, dy: 24 * k), radius: 48 * k, n: 2.6, .solid(.black.alpha(0.22)), soft: 30 * k)
      c.rect(r, radius: 48 * k, n: 2.6, .solid(.white))
      let d = CGRect(x: r.midX - 128 * k, y: r.minY + 68 * k, width: 256 * k, height: 176 * k)
      c.rect(d, radius: 30 * k, n: 2.6, .linear(CGPoint(x: d.midX, y: d.minY), CGPoint(x: d.midX, y: d.maxY), [.hex(0x8b5cf6), .hex(0xff5fa2)]))
      c.rect(CGRect(x: d.minX + 24 * k, y: d.maxY - 50 * k, width: d.width - 48 * k, height: 4 * k), radius: 2 * k, .solid(.white.alpha(0.45)))
      c.circle(CGPoint(x: d.minX + 40 * k, y: d.maxY - 25 * k), 10 * k, .solid(.white))
      c.capsule(CGPoint(x: d.maxX - 84 * k, y: d.maxY - 25 * k), CGPoint(x: d.maxX - 36 * k, y: d.maxY - 25 * k), 6 * k, .solid(.white.alpha(0.6)))
      c.word(T("The disk", 56, .semibold), at: CGPoint(x: r.midX, y: r.maxY - 70 * k), Pal.ink, scale: k)
    }
  }

  static func backAndForth(_ c: Canvas, _ t: Double, _ ft: Double) {
    // one title at a time, only where there is something to name
    if ft >= At.snapshot && ft < At.broke {
      c.word(T("Snapshot.", 168), at: CGPoint(x: 960, y: 150), Pal.ink, scale: pop(t, At.snapshot, from: 1.18, f: 6))
    } else if ft >= At.goBack {
      c.word(T("Go back.", 168), at: CGPoint(x: 960, y: 150), Pal.ink, scale: pop(t, At.goBack, from: 1.2, f: 6))
    }

    // how far out the snapshot is: 0 on the machine, 1 put aside
    let out = t >= At.snapshot ? spring(t - At.snapshot, f: 3.6, z: 0.8) : 0
    // back into the machine, arriving as `landed`
    let home = E.cubicInOut(prog(t, At.goBack, At.landed - At.goBack))
    let away = max(0, min(1, out)) * (1 - spring(t - At.landed, f: 3.6, z: 0.86))
    let base = big.offsetBy(dx: aside * CGFloat(away), dy: 0)

    // the machine
    let on = power(t)
    let bump = 0.035 * hit(t, At.boot, attack: 0.03, decay: 9) + 0.025 * hit(t, At.broke, attack: 0.02, decay: 12)
      + 0.03 * hit(t, At.landed, attack: 0.02, decay: 12)
    var r = base.scaled(pop(t, At.powerOff, from: 0.9, f: 4.4, z: 0.74) * CGFloat(1 + bump))
    let broken = ft >= At.broke && ft < At.boot ? 1.0 : 0
    r = r.offsetBy(dx: CGFloat(30 * wobble(t, At.broke, f: 9, decay: 9)), dy: 0)
    c.rect(r.offsetBy(dx: 0, dy: r.width * 0.022), radius: r.width * 0.026, .solid(.black.alpha(0.2)), soft: r.width * 0.026)
    card(c, r, on: on, broken: broken > 0)
    // the words come once the screen has gone dark, so that the two never lie over each other
    let dark = appear(t, (t < At.broke ? At.powerOff : At.powerOff2) + 0.1, 0.06) * (on < 0.5 ? 1 : 0)
    // while the disk is on its way back the label steps aside for it
    shutDown(c, over: r, dark * (t >= At.goBack ? 1 - prog(t, At.goBack, 0.12) : 1),
             pop(t, t < At.broke ? At.powerOff + 0.1 : At.powerOff2 + 0.06, from: 1.16, f: 6))
    if ft >= At.broke && ft < At.powerOff2 { alert(c, t, over: r) }

    // the snapshot: the disk, kept to one side, then put back into the machine that is off
    if t >= At.snapshot && t < At.landed {
      let start = CGRect(x: base.midX - 140, y: base.midY - 127, width: 280, height: 254)
      var d = CGRect.blend(start, disk, out)
      d = CGRect.blend(d, start, home)
      d = d.offsetBy(dx: 0, dy: CGFloat(-110 * sin(.pi * min(1, max(0, out)))) - CGFloat(150 * sin(.pi * home)))
      diskCard(c, d, alpha: appear(t, At.snapshot, 0.04))
      let label = appear(t, At.snapshot + 0.16, 0.1) * (1 - prog(t, At.goBack, 0.08))
      c.word(T("before-update", 62, .semibold), at: CGPoint(x: disk.midX, y: disk.maxY + 90), Pal.ink, alpha: label)
    }
    // the screen comes on, on the beat
    let bloom = hit(t, At.boot, attack: 0.001, decay: 12)
    if bloom > 0.01 { c.rect(r, radius: r.width * 0.026, .solid(.white.alpha(0.5 * bloom))) }
    let flash = 1 - prog(t, At.snapshot, 0.22)
    if flash > 0 && t >= At.snapshot { c.rect(r, radius: r.width * 0.026, .solid(.white.alpha(0.9 * flash))) }
    let landed = hit(t, At.landed, attack: 0.02, decay: 12)
    if landed > 0.01 { c.rect(base, radius: base.width * 0.026, .solid(.white.alpha(0.6 * landed))) }
  }

  /// One machine becomes three, then nine.
  static func clones(_ c: Canvas, _ t: Double) {
    c.word(T("Clone.", 168), at: CGPoint(x: 960, y: 150), Pal.ink, scale: pop(t, At.clone, from: 1.16, f: 6))
    func cell(_ i: Int, _ j: Int) -> CGRect {
      CGRect(x: 960 - 186 + CGFloat(i - 1) * 398, y: 628 - 116.25 + CGFloat(j - 1) * 256, width: 372, height: 232.5)
    }
    let shrink = spring(t - At.clone, f: 3.6, z: 0.84)
    let row = spring(t - At.clone3, f: 4.2, z: 0.76)
    let all = spring(t - At.clone9, f: 4.2, z: 0.76)
    if t >= At.clone9 {
      for i in 0..<3 {
        let from = cell(1, 1).blended(to: cell(i, 1), row)
        for j in [0, 2] { off(c, CGRect.blend(from, cell(i, j), all), shadow: min(1, all)) }
      }
    }
    if t >= At.clone3 {
      for i in [0, 2] { off(c, CGRect.blend(cell(1, 1), cell(i, 1), row), shadow: min(1, row)) }
    }
    off(c, CGRect.blend(big, cell(1, 1), shrink))
  }
}

extension CGRect {
  static func blend(_ a: CGRect, _ b: CGRect, _ f: Double) -> CGRect {
    CGRect(x: mixf(a.minX, b.minX, f), y: mixf(a.minY, b.minY, f), width: mixf(a.width, b.width, f), height: mixf(a.height, b.height, f))
  }
  func blended(to b: CGRect, _ f: Double) -> CGRect { .blend(self, b, f) }
  func scaled(_ k: CGFloat) -> CGRect { insetBy(dx: width * (1 - k) / 2, dy: height * (1 - k) / 2) }
}
