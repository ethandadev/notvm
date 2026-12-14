import AppKit

// 8.0 - 11.0: "Inside, it's a ThinkPad." and the other makers it can claim to be, then whatever
// you type.

enum Names {
  static let list = ["ThinkPad.", "Dell.", "HP.", "ASUS.", "Framework."]

  static func draw(_ c: Canvas, _ t: Double, _ ft: Double) {
    c.background = .white
    let lead = T("Inside, it’s a", 112, .semibold)
    c.word(lead, at: CGPoint(x: 960, y: 346 + rise(t, At.inside, 46)), Pal.ink, alpha: appear(t, At.inside, 0.03))
    if ft < At.custom { swap(c, t, ft) } else { field(c, t, ft) }
  }

  /// One name at a time, swapped outright on its beat with a punch four frames long.
  static func swap(_ c: Canvas, _ t: Double, _ ft: Double) {
    let i = At.names.lastIndex { $0 <= ft + 1e-9 } ?? 0
    let k = 1 + 0.12 * (1 - E.cubicOut(prog(t, At.names[i], 4.0 / 60)))
    let s = T(list[i], 300)
    c.word(s, at: CGPoint(x: 960, y: 664), .brand(s), scale: CGFloat(k))
  }

  static func field(_ c: Canvas, _ t: Double, _ ft: Double) {
    let phrase = "whatever you type."
    let spec = Type.spec(150, .semibold)
    let width = Type.outline(phrase, spec).advance
    let box = CGRect(x: 960 - (width + 190) / 2, y: 534, width: width + 190, height: 252)
    let k = pop(t, At.custom, from: 0.9, f: 5, z: 0.7)
    c.group {
      c.scale(k, about: CGPoint(x: box.midX, y: box.midY))
      c.alpha(appear(t, At.custom, 0.03))
      c.rect(box.insetBy(dx: -11, dy: -11), radius: 68, n: 2.6, .solid(Pal.blue.alpha(0.2)))
      c.rect(box, radius: 58, n: 2.6, .solid(.white))
      c.rect(box, radius: 58, n: 2.6, .solid(Pal.blue), ring: 6)
      let count = Int((prog(ft, At.typeFrom, At.typeTo - At.typeFrom) * Double(phrase.count)).rounded(.down))
      let typed = String(phrase.prefix(count))
      let origin = CGPoint(x: box.minX + 95, y: box.midY + 52)
      let letters = Type.letters(phrase, spec)
      let shown = typed.filter { $0 != " " }.count
      for g in letters.prefix(shown) {
        c.mask(g.tex, g.rect.offsetBy(dx: origin.x, dy: origin.y), .solid(Pal.ink), local: g.rect)
      }
      let caretX = origin.x + (count > 0 ? Type.outline(typed, spec).advance : 0) + 10
      let typing = ft < At.typeTo + 0.05
      if typing || (ft - At.typeTo).truncatingRemainder(dividingBy: 0.5) < 0.27 {
        c.rect(CGRect(x: caretX, y: box.midY - 80, width: 7, height: 160), radius: 3.5, .solid(Pal.blue))
      }
    }
  }
}
