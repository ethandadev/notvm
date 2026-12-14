import AppKit

// 23.0 - 25.0: three keys hand the Mac over. "Immersive." and the letters become the machine's
// screen, edge to edge.

enum Immersive {
  static func draw(_ c: Canvas, _ t: Double, _ ft: Double) {
    c.background = .black
    if t < At.immersive { keys(c, t) } else { portal(c, t) }
  }

  static func keys(_ c: Canvas, _ t: Double) {
    let caps = [("⌃", "control"), ("⌥", "option"), ("⏎", "return")]
    let press = t >= At.press ? spring(t - At.press, f: 8, z: 0.9) : 0
    for (i, key) in caps.enumerated() {
      let t0 = At.keys[i]
      if t < t0 { continue }
      let x = 960 + CGFloat(i - 1) * 326
      let y = 498 - rise(t, t0, 170, f: 3.6, z: 0.66) + CGFloat(14 * press)
      let r = CGRect(x: x - 134, y: y - 134, width: 268, height: 268).scaled(CGFloat(1 - 0.05 * press))
      c.group {
        c.alpha(appear(t, t0, 0.05))
        if press > 0 {
          c.group {
            c.additive = true
            c.rect(r.insetBy(dx: -6, dy: -6), radius: 62, n: 2.6, .solid(Pal.blueOnDark.alpha(0.55 * press)), soft: 34)
          }
        }
        c.rect(r.offsetBy(dx: 0, dy: 18 - CGFloat(12 * press)), radius: 56, n: 2.6, .solid(.hex(0x0c0c0e)))
        c.rect(r, radius: 56, n: 2.6, .linear(CGPoint(x: x, y: r.minY), CGPoint(x: x, y: r.maxY),
                                             [.mix(.hex(0x3a3a3f), Pal.blue, press), .mix(.hex(0x232326), .hex(0x0057b0), press)]))
        c.rect(r, radius: 56, n: 2.6, .linear(CGPoint(x: x, y: r.minY), CGPoint(x: x, y: r.maxY), [.white.alpha(0.3), .white.alpha(0.05)]), ring: 2.5)
        let s = T(key.0, 138, .semibold)
        c.word(s, at: c.inkAnchor(s, CGPoint(x: x, y: r.midY)), .white)
        c.word(T(key.1, 36, .semibold), at: CGPoint(x: x, y: 728), Pal.mutedOnDark)
      }
    }
  }

  static func portal(_ c: Canvas, _ t: Double) {
    let full = CGRect(x: 0, y: 0, width: 1920, height: 1080)
    // the desktop keeps easing back while it is held, so the held picture still breathes
    let settle = CGFloat(1.07 - 0.07 * E.sineOut(prog(t, At.immersive, At.reads - At.immersive - 0.1)))
    let picture = full.scaled(settle)
    if t >= At.full {
      c.rect(full, .texture(Art.windowsWide.tex), picture: picture)
      pill(c, t)
      return
    }
    let spec = Type.spec(356)
    let outline = Type.outline("Immersive.", spec)
    let z = E.cubicIn(prog(t, At.zoomFrom, At.full - At.zoomFrom))
    let punch = pop(t, At.immersive, from: 1.14)
    let k = CGFloat(exp(log(95) * z)) * punch
    // zoom into the stem of the I, drifting it to the middle of the frame as it grows
    let stem = CGPoint(x: outline.glyphs[0].ink.midX, y: outline.glyphs[0].ink.midY)
    let home = CGPoint(x: 960 - outline.ink.midX, y: 540 - outline.ink.midY)
    let at = CGPoint(x: home.x + stem.x, y: home.y + stem.y)
    let lead = E.cubicInOut(prog(t, At.zoomFrom, At.full - At.zoomFrom))
    let anchor = CGPoint(x: 960 + (at.x - 960) * punch * CGFloat(1 - lead), y: 540 + (at.y - 540) * CGFloat(1 - lead))
    let path = outline.path
    let ss = CGFloat(supersample)
    let mask = GPU.shared.mask(width: 1920 * Int(ss), height: 1080 * Int(ss), mipmaps: false) { ctx in
      ctx.scaleBy(x: ss, y: -ss)
      ctx.translateBy(x: 0, y: -1080)
      ctx.translateBy(x: anchor.x, y: anchor.y)
      ctx.scaleBy(x: k, y: k)
      ctx.translateBy(x: -stem.x, y: -stem.y)
      ctx.addPath(path)
      ctx.fillPath()
    }
    c.screenMasked(mask, picture: Art.windowsWide.tex, picture)
    let white = 1 - E.sineInOut(prog(t, At.immersive + 0.04, 0.24))
    if white > 0 { c.screenMasked(mask, .solid(.white.alpha(white))) }
  }

  static func pill(_ c: Canvas, _ t: Double) {
    let s = T("Even ⌘Tab.", 72, .semibold)
    let w = s.advance + 100
    let r = CGRect(x: 960 - w / 2, y: 858 + rise(t, At.cmdTab, 60), width: w + 0, height: 136)
    c.group {
      c.alpha(appear(t, At.cmdTab, 0.06))
      c.rect(r.offsetBy(dx: 0, dy: 12), radius: 68, .solid(.black.alpha(0.35)), soft: 26)
      c.rect(r, radius: 68, .solid(.hex(0x0b0b0d, 0.86)))
      c.word(s, at: CGPoint(x: r.midX, y: r.midY), .white)
    }
  }
}
