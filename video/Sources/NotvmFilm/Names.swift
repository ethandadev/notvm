import AppKit

// 8.0 - 11.0: "Inside, it's a ThinkPad." and the other makers it can claim to be, then whatever
// you type.

enum Names {
  static let list = ["ThinkPad.", "Dell.", "HP.", "ASUS.", "Framework."]

  static func draw(_ c: Canvas, _ t: Double, _ ft: Double) {
    c.background = .white
    let lead = T("Inside, it’s a", 104, .semibold)
    c.word(lead, at: CGPoint(x: 960, y: 356 + rise(t, At.inside, 46)), Pal.ink, alpha: appear(t, At.inside, 0.03))
    if t < At.custom { rolling(c, t) } else { field(c, t, ft) }
  }

  /// The names turn over like a slot.
  static func rolling(_ c: Canvas, _ t: Double) {
    c.group {
      c.clipRect = SIMD4(0, 468, 1920, 852)
      for (i, name) in list.enumerated() {
        // each roll sets off a little early so the new name has landed by its beat; the first one is
        // already almost in place on the cut's own frame
        let start = At.names[i] - (i == 0 ? 0.14 : 0.075), end = i + 1 < list.count ? At.names[i + 1] - 0.075 : At.custom + 1
        if t < start || t > end + 0.2 { continue }
        let enter = spring(t - start, f: 5.2, z: 0.82)
        let leave = spring(t - end, f: 5.6, z: 1)
        let s = T(name, 300)
        let y = 660 + 260 * (1 - enter) - 260 * leave
        c.word(s, at: CGPoint(x: 960, y: y), .brand(s), alpha: min(1, enter * 1.5) * (1 - prog(t, end, 0.1)))
      }
    }
  }

  static func field(_ c: Canvas, _ t: Double, _ ft: Double) {
    let phrase = "whatever you type."
    let spec = Type.spec(132, .semibold)
    let width = Type.outline(phrase, spec).advance
    let box = CGRect(x: 960 - (width + 190) / 2, y: 548, width: width + 190, height: 224)
    let k = pop(t, At.custom, from: 0.9, f: 4.2, z: 0.7)
    c.group {
      c.scale(k, about: CGPoint(x: box.midX, y: box.midY))
      c.alpha(appear(t, At.custom, 0.03))
      c.rect(box.insetBy(dx: -11, dy: -11), radius: 62, n: 2.6, .solid(Pal.blue.alpha(0.2)))
      c.rect(box, radius: 52, n: 2.6, .solid(.white))
      c.rect(box, radius: 52, n: 2.6, .solid(Pal.blue), ring: 6)
      let count = Int((prog(ft, At.typeFrom, At.typeTo - At.typeFrom) * Double(phrase.count)).rounded(.down))
      let typed = String(phrase.prefix(count))
      let origin = CGPoint(x: box.minX + 95, y: box.midY + 46)
      let letters = Type.letters(phrase, spec)
      let shown = typed.filter { $0 != " " }.count
      for g in letters.prefix(shown) {
        c.mask(g.tex, g.rect.offsetBy(dx: origin.x, dy: origin.y), .solid(Pal.ink), local: g.rect)
      }
      let caretX = origin.x + (count > 0 ? Type.outline(typed, spec).advance : 0) + 10
      let typing = ft < At.typeTo + 0.05
      if typing || (ft - At.typeTo).truncatingRemainder(dividingBy: 0.5) < 0.27 {
        c.rect(CGRect(x: caretX, y: box.midY - 70, width: 7, height: 140), radius: 3.5, .solid(Pal.blue))
      }
    }
  }
}
