import AppKit

// 18.0 - 23.0: go ahead, break it. Snapshot the disk, go back to it, clone the machine.

enum Snapshots {
  static let big = CGRect(x: 384, y: 282, width: 1152, height: 720)
  // while the snapshot is out, the machine moves left so the pair stays centred
  static let aside: CGFloat = -174
  static let thumb = CGRect(x: 1410, y: 548, width: 300, height: 187.5)

  static func draw(_ c: Canvas, _ t: Double, _ ft: Double) {
    c.background = Pal.paper
    if t < At.snapshot { headline(c, t); return }
    if t < At.clone { backAndForth(c, t, ft) } else { clones(c, t) }
  }

  static func headline(_ c: Canvas, _ t: Double) {
    let a = T("Go ahead.", 232), b = T("Break it.", 232)
    c.word(a, at: CGPoint(x: 960, y: 412 - rise(t, At.breakIt, -100)), Pal.ink,
           scale: pop(t, At.goAhead, from: 1.18), alpha: appear(t, At.goAhead, 0.04))
    if t >= At.breakIt {
      c.word(b, at: CGPoint(x: 960, y: 630 + rise(t, At.breakIt, 100)), .brand(b), scale: pop(t, At.breakIt, from: 1.2), alpha: appear(t, At.breakIt, 0.04))
    }
  }

  /// A machine as a card: its desktop, on a soft shadow.
  static func card(_ c: Canvas, _ r: CGRect, shadow: Double = 1, border: CGFloat = 0, dim: Float = 1, colour: Float = 1) {
    let radius = r.width * 0.026
    c.rect(r.offsetBy(dx: 0, dy: r.width * 0.022), radius: radius, .solid(.black.alpha(0.2 * shadow)), soft: r.width * 0.026)
    if border > 0 { c.rect(r.insetBy(dx: -border, dy: -border), radius: radius + border, .solid(.white)) }
    c.group {
      c.brightness = dim
      c.saturation = colour
      c.image(Art.linux.tex, r, radius: radius)
    }
  }

  /// The alert on a machine an update has broken.
  static func alert(_ c: Canvas, _ t: Double, over m: CGRect) {
    let s = T("Update broke it.", 46, .semibold)
    let w = s.advance + 190
    let r = CGRect(x: m.midX - w / 2, y: m.midY - 62, width: w, height: 124)
    let k = pop(t, At.goBack + 0.08, from: 0.72, f: 4.6, z: 0.62)
    c.group {
      c.alpha(appear(t, At.goBack + 0.08, 0.05) * (1 - prog(t, At.restore + 0.1, 0.1)))
      c.scale(k, about: CGPoint(x: r.midX, y: r.midY))
      c.rect(r.offsetBy(dx: 0, dy: 20), radius: 34, n: 2.6, .solid(.black.alpha(0.4)), soft: 30)
      c.rect(r, radius: 34, n: 2.6, .solid(.hex(0xfbfbfd)))
      let dot = CGPoint(x: r.minX + 74, y: r.midY)
      c.circle(dot, 34, .solid(.hex(0xff3b30)))
      c.capsule(CGPoint(x: dot.x, y: dot.y - 16), CGPoint(x: dot.x, y: dot.y + 4), 4.5, .solid(.white))
      c.circle(CGPoint(x: dot.x, y: dot.y + 18), 5, .solid(.white))
      c.word(s, at: CGPoint(x: r.minX + 134, y: r.midY), Pal.ink, align: .left)
    }
  }

  static func backAndForth(_ c: Canvas, _ t: Double, _ ft: Double) {
    let title = t < At.goBack ? "Snapshot." : "Go back."
    let when = t < At.goBack ? At.snapshot : At.goBack
    c.word(T(title, 150), at: CGPoint(x: 960, y: 152), Pal.ink, scale: pop(t, when, from: 1.16), alpha: appear(t, when, 0.04))

    // how far out the snapshot is: 0 on the machine, 1 put aside
    let out = t >= At.peel ? spring(t - At.peel, f: 3.0, z: 0.82) : 0
    let home = t >= At.restore ? spring(t - At.restore, f: 3.6, z: 0.86) : 0
    let away = max(0, min(1, out - home))
    let base = big.offsetBy(dx: aside * CGFloat(away), dy: 0)

    // the machine
    let grow = CGFloat(0.93 + 0.07 * spring(t - At.snapshot, f: 3.6, z: 0.7))
    var r = base.scaled(grow)
    let broken = prog(t, At.goBack + 0.02, 0.1) * (1 - prog(t, At.restore + 0.24, 0.02))
    r = r.offsetBy(dx: CGFloat(22 * wobble(t, At.goBack, f: 9, decay: 9)), dy: 0)
    card(c, r, dim: Float(1 - 0.42 * broken), colour: Float(1 - 0.96 * broken))
    if t >= At.goBack { alert(c, t, over: r) }

    // the shutter
    let flash = 1 - prog(t, At.snapshot, 0.26)
    if flash > 0 && t >= At.snapshot { c.rect(r, radius: r.width * 0.026, .solid(.white.alpha(0.96 * flash))) }

    // the snapshot peels off to the side ... and comes back over the broken one
    if t >= At.peel {
      var s = CGRect.blend(base, thumb, out)
      s = CGRect.blend(s, base, home)
      s = s.offsetBy(dx: 0, dy: CGFloat(-90 * sin(.pi * min(1, out))))
      card(c, s, shadow: away, border: CGFloat(7 * away))
      let label = appear(t, At.peel + 0.2, 0.15) * (1 - prog(t, At.restore - 0.05, 0.1))
      c.word(T("before-update", 34, .semibold), at: CGPoint(x: thumb.midX, y: thumb.maxY + 46), Pal.ink, alpha: label)
      c.word(T("Snapshot", 26, .semibold), at: CGPoint(x: thumb.midX, y: thumb.maxY + 90), Pal.muted, alpha: label)
    }
    let landed = hit(t, At.restore + 0.24, attack: 0.02, decay: 12)
    if landed > 0.01 { c.rect(base, radius: base.width * 0.026, .solid(.white.alpha(0.5 * landed))) }
  }

  /// One machine becomes three, then nine.
  static func clones(_ c: Canvas, _ t: Double) {
    c.word(T("Clone.", 150), at: CGPoint(x: 960, y: 152), Pal.ink, scale: pop(t, At.clone, from: 1.16), alpha: appear(t, At.clone, 0.04))
    func cell(_ i: Int, _ j: Int) -> CGRect {
      CGRect(x: 960 - 186 + CGFloat(i - 1) * 398, y: 628 - 116.25 + CGFloat(j - 1) * 256, width: 372, height: 232.5)
    }
    let shrink = spring(t - At.clone, f: 3.4, z: 0.84)
    let row = spring(t - At.clone3, f: 3.8, z: 0.76)
    let all = spring(t - At.clone9, f: 3.8, z: 0.76)
    c.group {
      c.scale(1 - 0.025 * CGFloat(max(0, t - At.clone9)) / 1.5, about: CGPoint(x: 960, y: 628))
      if t >= At.clone9 {
        for i in 0..<3 {
          let from = cell(1, 1).blended(to: cell(i, 1), row)
          for j in [0, 2] { card(c, CGRect.blend(from, cell(i, j), all), shadow: min(1, all)) }
        }
      }
      if t >= At.clone3 {
        for i in [0, 2] { card(c, CGRect.blend(cell(1, 1), cell(i, 1), row), shadow: min(1, row)) }
      }
      card(c, CGRect.blend(big, cell(1, 1), shrink))
    }
  }
}

extension CGRect {
  static func blend(_ a: CGRect, _ b: CGRect, _ f: Double) -> CGRect {
    CGRect(x: mixf(a.minX, b.minX, f), y: mixf(a.minY, b.minY, f), width: mixf(a.width, b.width, f), height: mixf(a.height, b.height, f))
  }
  func blended(to b: CGRect, _ f: Double) -> CGRect { .blend(self, b, f) }
  func scaled(_ k: CGFloat) -> CGRect { insetBy(dx: width * (1 - k) / 2, dy: height * (1 - k) / 2) }
}
