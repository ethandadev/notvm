import AppKit

// 40.0 - 44.5: the icon, the name, how to get it.

enum EndCard {
  static let brew = "$ brew install --cask ethandadev/tap/notvm"

  static func draw(_ c: Canvas, _ t: Double, _ ft: Double) {
    c.background = .white
    icon(c, t)
    name(c, t)
    command(c, t, ft)
    c.word(T("notvm.ethandadev.com", 56, .semibold), at: CGPoint(x: 960, y: 906 + rise(t, At.url, 30)), Pal.blue,
           alpha: appear(t, At.url, 0.15))
  }

  static func icon(_ c: Canvas, _ t: Double) {
    let s = spring(t - At.end, f: 2.7, z: 0.66)
    let r = CGRect(x: 810, y: 158, width: 300, height: 300)
    let radius = 300 * 0.2247 as CGFloat
    c.group {
      c.alpha(appear(t, At.end, 0.03))
      c.scale(CGFloat(1.55 - 0.55 * s), about: CGPoint(x: r.midX, y: r.midY))
      c.rotate(-9 * (1 - s), about: CGPoint(x: r.midX, y: r.midY))
      c.rect(r.offsetBy(dx: 0, dy: 30).insetBy(dx: 12, dy: 12), radius: radius, n: 2.7, .solid(.rgb(30, 16, 80, 0.34)), soft: 30)
      // a quick glint as it lands, and a slow one while the card is held
      for (from, length) in [(At.end + 0.4, 0.7), (At.iconSweep, 1.25)] {
        let sw = prog(t, from, length)
        if sw > 0 && sw < 1 {
          c.sweep = Sweep(pos: mixf(690, 1460, E.sineInOut(sw)), width: 46, strength: 0.66 * pow(sin(.pi * sw), 0.6), angle: 0.55)
        }
      }
      c.image(Art.icon.tex, r)
    }
  }

  static func name(_ c: Canvas, _ t: Double) {
    let spec = Type.spec(184, tracking: -0.028)
    let whole = Type.sprite("notvm", spec)
    let letters = Type.letters("notvm", spec)
    let o = c.spriteOrigin(whole, CGPoint(x: 960, y: 592), .center)
    for (i, g) in letters.enumerated() {
      let t0 = At.wordmark + 0.045 * Double(i)
      let a = appear(t, t0, 0.1)
      if a <= 0 { continue }
      c.group {
        c.alpha(a)
        c.mask(g.tex, g.rect.offsetBy(dx: o.x, dy: o.y + rise(t, t0, 70, f: 3.0, z: 0.68)), .solid(Pal.ink), local: g.rect)
      }
    }
  }

  static func command(_ c: Canvas, _ t: Double, _ ft: Double) {
    let spec = Type.spec(42, .medium, mono: true)
    let width = Type.outline(brew, spec).advance
    let box = CGRect(x: 960 - (width + 96) / 2, y: 716, width: width + 96, height: 100)
    c.group {
      c.alpha(appear(t, At.brew, 0.08))
      c.scale(pop(t, At.brew, from: 0.9, f: 4, z: 0.7), about: CGPoint(x: box.midX, y: box.midY))
      c.rect(box, radius: 50, .solid(Pal.paper))
      c.rect(box, radius: 50, .solid(.hex(0xe3e3e8)), ring: 1.5)
      let count = Int((prog(ft, At.brewFrom, At.brewTo - At.brewFrom) * Double(brew.count)).rounded(.down))
      let origin = CGPoint(x: box.minX + 48, y: box.midY + Type.outline(brew, spec).capHeight / 2)
      let letters = Type.letters(brew, spec)
      let shown = brew.prefix(count).filter { $0 != " " }.count
      for (i, g) in letters.prefix(shown).enumerated() {
        c.mask(g.tex, g.rect.offsetBy(dx: origin.x, dy: origin.y), .solid(i == 0 ? Pal.muted : Pal.ink), local: g.rect)
      }
      if ft < At.brewTo + 0.05 && count < brew.count {
        let x = origin.x + (count > 0 ? Type.outline(String(brew.prefix(count)), spec).advance : 0)
        c.rect(CGRect(x: x + 2, y: box.midY - 24, width: 18, height: 48), .solid(Pal.ink.alpha(0.8)))
      }
    }
  }
}
