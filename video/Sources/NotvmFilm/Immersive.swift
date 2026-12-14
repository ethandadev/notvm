import AppKit

// 23.0 - 25.5: three keys hand the Mac over. "Immersive." and the letters become the machine's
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
      let x = 960 + CGFloat(i - 1) * 552
      let y = 540 - rise(t, t0, 200, f: 4.0, z: 0.66) + CGFloat(18 * press)
      let r = CGRect(x: x - 242, y: y - 242, width: 484, height: 484).scaled(CGFloat(1 - 0.05 * press))
      c.group {
        c.alpha(appear(t, t0, 0.05))
        if press > 0 {
          c.group {
            c.additive = true
            c.rect(r.insetBy(dx: -8, dy: -8), radius: 108, n: 2.6, .solid(Pal.blueOnDark.alpha(0.55 * press)), soft: 46)
          }
        }
        c.rect(r.offsetBy(dx: 0, dy: 30 - CGFloat(20 * press)), radius: 100, n: 2.6, .solid(.hex(0x141417)))
        c.rect(r, radius: 100, n: 2.6, .linear(CGPoint(x: x, y: r.minY), CGPoint(x: x, y: r.maxY),
                                              [.mix(.hex(0x46464d), Pal.blue, press), .mix(.hex(0x28282c), .hex(0x0057b0), press)]))
        c.rect(r, radius: 100, n: 2.6, .linear(CGPoint(x: x, y: r.minY), CGPoint(x: x, y: r.maxY), [.white.alpha(0.42), .white.alpha(0.07)]), ring: 3.5)
        let s = T(key.0, 230, .semibold)
        c.word(s, at: c.inkAnchor(s, CGPoint(x: x, y: r.midY - 50)), .white)
        c.word(T(key.1, 72, .semibold), at: CGPoint(x: x, y: r.maxY - 82), .white)
      }
    }
  }

  static func portal(_ c: Canvas, _ t: Double) {
    let full = CGRect(x: 0, y: 0, width: 1920, height: 1080)
    // the desktop keeps easing back while it is held, so the held picture still breathes
    let settle = CGFloat(1.07 - 0.07 * E.sineOut(prog(t, At.immersive, At.app - At.immersive)))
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
    let s = T("Even ⌘Tab.", 96, .semibold)
    let w = s.advance + 130
    let r = CGRect(x: 960 - w / 2, y: 830 + rise(t, At.cmdTab, 60), width: w + 0, height: 176)
    c.group {
      c.alpha(appear(t, At.cmdTab, 0.06))
      c.rect(r.offsetBy(dx: 0, dy: 12), radius: 88, .solid(.black.alpha(0.35)), soft: 26)
      c.rect(r, radius: 88, .solid(.hex(0x0b0b0d, 0.9)))
      c.word(s, at: CGPoint(x: r.midX, y: r.midY), .white)
    }
  }
}
